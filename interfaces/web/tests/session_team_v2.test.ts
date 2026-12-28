import { roleProblems, rolesForCommand } from "../src/session_custom_roles";
import { projectedRoleLabel } from "../src/session_team_roles_confirm";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
import { HOST_ROLE_NAME } from "../src/i18n/team_role_names";
import { draftProblem, preselectRoles, previewNames, roleLabel } from "../src/session_team_roles_confirm";
import { DEFAULT_MEMBER_COUNTS, PROMPT_ITEM_MAX_BYTES, PROMPTS_TOTAL_MAX_BYTES, TEAM_ACTIVE_MEMBER_CAP, promptsForCommand, promptFields, splitRoster, utf8Bytes } from "../src/session_team_create";
import type { SessionGroup, SessionGroupMember, TeamRole } from "../src/protocol";

const read = (name: string) => readFileSync(new URL(`../src/${name}`, import.meta.url), "utf8");
const main = read("main.tsx");
const request = read("session_team_request.ts");
const roles = read("session_team_roles_confirm.tsx");
const create = read("session_team_create.tsx");
const history = read("user_message_history.ts");
const protocol = read("protocol.ts");

const member = (id: string, role?: TeamRole, archived = false): SessionGroupMember =>
  ({ session_id: id, display_name: `旧名-${id}`, ...(role ? { role, index: 1 } : {}), archived });

describe("team roles confirmation (old teams)", () => {
  it("preselects the Host's preselected admin and workers otherwise; archived members take no role", () => {
    const group: SessionGroup = { id: "g", name: "旧队", version: 1, migration_required: true, lead_session_id: "s-lead",
      members: [member("s-a"), member("s-lead"), member("s-b"), member("s-old", undefined, true)] } as SessionGroup;
    const draft = preselectRoles(group);
    expect([...draft]).toEqual([["s-a", "worker"], ["s-lead", "admin"], ["s-b", "worker"], ["s-old", "worker"]]);
  });

  it("preselects no admin when the Host names none, so the user must choose exactly one", () => {
    const group: SessionGroup = { id: "g", name: "旧队", version: 1, migration_required: true,
      members: [member("s-a"), member("s-b")] } as SessionGroup;
    const draft = preselectRoles(group);
    const active = group.members!;
    expect(draftProblem(draft, active)).toBe("noAdmin");
    draft.set("s-a", "admin");
    expect(draftProblem(draft, active)).toBeNull();
    draft.set("s-b", "admin");
    expect(draftProblem(draft, active)).toBe("twoAdmins");
    draft.set("s-b", undefined);
    expect(draftProblem(draft, active)).toBe("unassigned");
  });

  it("previews the Host's own names whatever the client language: role literal plus per-role index", () => {
    const draft = new Map<string, TeamRole | undefined>([["s-a", "quality"], ["s-b", "worker"], ["s-c", "worker"], ["s-d", "aesthetic"]]);
    const members = [member("s-a"), member("s-b"), member("s-c"), member("s-d")];
    const names = previewNames(draft, members, (role) => HOST_ROLE_NAME[role]);
    expect([...names]).toEqual([
      ["s-a", "质安员-1"], ["s-b", "Worker-1"], ["s-c", "Worker-2"], ["s-d", "审美家-1"],
    ]);
    // The Host's literals are fixed product data, not UI wording: they equal
    // the zh role labels and never follow the en catalog.
    expect(HOST_ROLE_NAME.admin).toBe(zh.teamRoles.roleAdmin);
    expect(HOST_ROLE_NAME.worker).toBe(en.teamRoles.roleWorker);
    expect(roleLabel("quality")).toBe("teamRoles.roleQuality");
  });
});

describe("team roster edit and creation", () => {
  it("splits the Host's roster into active and archived without reordering", () => {
    const group: SessionGroup = { id: "g", name: "队", version: 2,
      members: [member("s-a", "admin"), member("s-x", "worker", true), member("s-b", "worker"), member("s-y", "quality", true)] } as SessionGroup;
    const { active, archived } = splitRoster(group);
    expect(active.map((m) => m.session_id)).toEqual(["s-a", "s-b"]);
    expect(archived.map((m) => m.session_id)).toEqual(["s-x", "s-y"]);
  });

  it("creates a team with one admin and the default counts 0/2/1 under the Host's cap", () => {
    expect(DEFAULT_MEMBER_COUNTS).toEqual({ aesthetic: 0, worker: 2, quality: 1 });
    expect(1 + DEFAULT_MEMBER_COUNTS.aesthetic + DEFAULT_MEMBER_COUNTS.worker + DEFAULT_MEMBER_COUNTS.quality)
      .toBeLessThan(TEAM_ACTIVE_MEMBER_CAP);
  });

  it("bounds only an addition, by the roster as it will be after the one submission", () => {
    // A swap at a full roster is allowed; a pure removal always is. Members a
    // new role brings in this submission count as an addition too.
    expect(create).toContain("const projected = active.length - remove.size + adding + roleAdding;");
    expect(create).toContain("const over = (adding > 0 || roleAdding > 0) && projected > TEAM_ACTIVE_MEMBER_CAP;");
    // Members are added by role only: the command never names an existing Agent.
    expect(create).toMatch(/type: "session_group_member_update"[\s\S]*?\.\.\.\(adding > 0 \? \{ add \} : \{\}\)/);
    expect(main).not.toContain("moveSessionToTeam");
    expect(main).not.toContain('type: "session_group_move"');
  });
});

describe("creation prompts: sent as typed, only for the roles created, within the Host's limits", () => {
  const drafts = (teamSystem: string, roles: Partial<Record<TeamRole, { userSystem: string; roleSystem: string }>>) => ({
    teamSystem, roles: { admin: { userSystem: "", roleSystem: "" }, aesthetic: { userSystem: "", roleSystem: "" }, worker: { userSystem: "", roleSystem: "" }, quality: { userSystem: "", roleSystem: "" }, ...roles },
  });
  it("omits empty texts, roles whose count is 0, and the whole prompts object when nothing is filled", () => {
    expect(promptsForCommand(drafts("", {}), { aesthetic: 0, worker: 2, quality: 1 })).toBeUndefined();
    expect(promptsForCommand(drafts("", { quality: { userSystem: "  keep my spaces  ", roleSystem: "" } }), { aesthetic: 0, worker: 2, quality: 1 }))
      .toEqual({ roles: { quality: { user_system: "  keep my spaces  " } } });
    // A role with count 0 keeps its draft but sends nothing, even when the count is not a whole number.
    // aesthetic (count 0) and quality (count not a whole number) send nothing;
    // the admin is always created.
    expect(promptsForCommand(drafts("team", { aesthetic: { userSystem: "a", roleSystem: "b" }, worker: { userSystem: "", roleSystem: "w" } }), { aesthetic: 0, worker: 2, quality: undefined }))
      .toEqual({ team_system: "team", roles: { worker: { role_system: "w" } } });
  });
  it("omits an unparsable count's role too (only a positive whole number is created)", () => {
    expect(promptsForCommand(drafts("", { worker: { userSystem: "w", roleSystem: "" } }), { worker: undefined, quality: 0 })).toBeUndefined();
  });
  it("counts the submitted texts only, in UTF-8 bytes, against 8 KiB each and 32 KiB together", () => {
    const cjk = "字".repeat(3000); // 9000 bytes: over one item, under the total
    const fields = promptFields(drafts("", { worker: { userSystem: cjk, roleSystem: "" }, quality: { userSystem: "kept", roleSystem: "" } }), { aesthetic: 0, worker: 0, quality: 1 });
    expect(utf8Bytes(cjk)).toBe(9000);
    expect(utf8Bytes("kept")).toBe(4);
    // worker's count is 0: its text is kept in the draft but counted as not submitted.
    expect(fields.filter((f) => f.submitted && f.text !== "").map((f) => f.key)).toEqual(["quality.user_system"]);
    expect(PROMPT_ITEM_MAX_BYTES).toBe(8192);
    expect(PROMPTS_TOTAL_MAX_BYTES).toBe(32768);
    const five = "x".repeat(7000);
    expect(promptFields(drafts(five, { admin: { userSystem: five, roleSystem: five }, worker: { userSystem: five, roleSystem: "" } }), { worker: 1, quality: 0 }).filter((f) => f.submitted).reduce((sum, f) => sum + utf8Bytes(f.text), 0)).toBe(28000);
  });
  it("declares the role prompt creation-only in both languages and adds no read-back command or projection", () => {
    // Contract, not implementation: the wire has no role-prompt read-back and
    // the projection carries no such field (the role prompt is set once here).
    expect(zh.teamEdit.roleSystemHint).toContain("创建后不可修改");
    expect(en.teamEdit.roleSystemHint).toContain("Not editable after creation");
    expect(zh.teamEdit.userSystemHint).toContain("同角色成员各得一份");
    expect(en.teamEdit.userSystemHint).toContain("gets a copy");
    expect(protocol).not.toContain("session_role_system_prompt");
    expect(protocol).not.toContain("role_system_prompt");
    // Every refusal code the Host defines for the creation prompts has a label.
    for (const code of ["session_group_create_prompt_too_large", "session_group_create_prompt_total_too_large", "session_group_create_prompt_for_absent_role", "session_group_create_prompt_content_invalid", "session_group_create_prompt_invalid", "session_group_store_too_large"]) {
      expect(create).toContain(code);
    }
    expect(zh.teamEdit.errorStoreTooLarge).toBeTruthy();
    expect(en.teamEdit.errorStoreTooLarge).toBeTruthy();
  });
});

describe("team dialogs share one request hook; the Host's typed result is the only receipt", () => {
  it("reads a rejection before a result and the done-callback at receive time", () => {
    expect(request).toMatch(/const rejected = response && typeof response === "object" && "error" in \(response as object\)/);
    expect(request.indexOf("if (rejected) {")).toBeLessThan(request.indexOf("if (!accept(response)) return false;"));
    expect(request).toContain("onDone.current?.(ok);");
  });

  it("routes every team command result and an accepted ACK to the reply consumer; ACK alone releases only a delete", () => {
    expect(main).toMatch(/event\.type === "session_group_roles_confirmed" \|\| event\.type === "session_group_created"\s*\|\| event\.type === "session_group_member_result"/);
    expect(main).toMatch(/if \(\(!?event\.status === "accepted" \|\| event\.status === "committed"\)\s*&& systemPromptReply\.current\.get\(event\.command_id\)\?\.\(\{ request_id: event\.command_id, accepted: true \}\)\)/);
    expect(roles).toContain('deletion.submit({ type: "session_group_delete", group_id: group.id })');
  });

  it("enters the admin the Host named after a creation, and reports an unnotified admin without repeating the command", () => {
    expect(main).toMatch(/onCreated=\{\(groupId, adminSessionId\) => \{[\s\S]*?setActiveSessionId\(adminSessionId\);/);
    expect(main).toContain('if (result.notified === false) setTeamNotifyFailure(');
  });

  it("renders the roster change the Host reports to the admin as a system entry, not a user bubble", () => {
    expect(history).toContain('entry.kind === "team_notice"');
    expect(main).toContain('systemKind === "team_notice"');
  });

  it("an archived-disclosure toggle reads the event before the state updater runs", () => {
    // The updater runs after React released the event: `currentTarget` is null by then.
    const toggle = main.match(/onToggle=\{\(event\) => \{\s*\/\/[^\n]*\n\s*const open = event\.currentTarget\.open;\s*setExpandedArchivedTeamIds\(\(current\) => \{[\s\S]*?if \(open\) next\.add\(group\.id\); else next\.delete\(group\.id\);/);
    expect(toggle).not.toBeNull();
    const updater = main.slice(main.indexOf("setExpandedArchivedTeamIds((current) => {"));
    expect(updater.slice(0, updater.indexOf("})"))).not.toContain("currentTarget");
  });

  it("a committed mapping with members not started is a notice, never a failure or a re-mapping", () => {
    expect(protocol).toContain("members_not_started?: number;");
    expect(roles).toContain('if ("type" in reply) onConfirmed(reply);');
    expect(main).toContain("if (notStarted > 0) setTeamMembersNotStarted(");
    expect(main).toContain("onConfirm={() => setTeamMembersNotStarted(null)}");
    expect(zh.teamRoles.notStartedDetail).toContain("{count}");
    expect(en.teamRoles.notStartedDetail).toContain("{count}");
  });

  it("an archived or frozen member keeps its timers, usage and queue readable but not writable", () => {
    expect(main).toContain("readOnly={sessionWorkLocked}");
    expect(main).toContain("activeSession && !sessionWorkLocked");
    expect(main).toMatch(/aria-checked=\{!queuedMessagesPaused\}\s*disabled=\{sessionInteractionLocked\}/);
    const panel = main.slice(main.indexOf("function TimerPanel("), main.indexOf("function ToolRepoPanel("));
    for (const needle of ["if (readOnly || !canEditSave", "if (readOnly || !canCreate", "if (readOnly || !session) return;",
      'className="timer-edit"\n                    disabled={readOnly}', 'className="timer-delete"\n                  disabled={readOnly}',
      'className="timer-create-toggle"\n          disabled={readOnly}']) {
      expect(panel).toContain(needle);
    }
    expect(panel.match(/disabled=\{readOnly\}/g)?.length).toBe(4);
  });

  it("no lead UI and no first-Agent guidance remain; members are not renamed by the client", () => {
    expect(main).not.toContain("TeamLeadPanel");
    expect(main).not.toContain("firstAgentTeam");
    expect(main).not.toContain('page: "teams"');
    expect(main).toMatch(/!teamMember &&\s*renamingSessionId !==/);
    expect(main).not.toMatch(/groupId=\{newSessionTarget\.groupId\}/);
    expect(protocol).toContain("notified?: false");
  });
});

describe("custom team role drafts", () => {
  const row = { id: "draft-1", open: true, name: " Writer ", count: "2", duty: " Write ", guidance: " only me " };
  it("checks required values, builtin aliases, duplicates, character and UTF-8 budgets", () => {
    for (const name of [...Object.values(HOST_ROLE_NAME), "aEsThEtIc", "WORKER", "ADMIN", " quality "]) {
      expect(roleProblems([{ ...row, name }])[0].name).toBe("teamEdit.roleReserved");
    }
    expect(roleProblems([row, { ...row, name: "writer" }])[1].name).toBe("teamEdit.roleDuplicate");
    expect(roleProblems([{ ...row, name: " ", duty: "", count: "0" }])[0]).toMatchObject({ name: "teamEdit.roleNameRequired", duty: "teamEdit.dutyRequired", count: "teamEdit.roleCountInvalid" });
    expect(roleProblems([{ ...row, name: "📝".repeat(24), duty: "字".repeat(66) + "ab" }])[0]).toEqual({});
    expect(roleProblems([{ ...row, name: "📝".repeat(25), duty: "字".repeat(67) }])[0]).toMatchObject({ name: "teamEdit.roleNameInvalid", duty: "teamEdit.dutyInvalid" });
    expect(roleProblems(Array.from({ length: 6 }, (_, n) => ({ ...row, name: `Role ${n}`, duty: "x".repeat(200) })))[5].duty).toBe("teamEdit.dutiesTotal");
  });
  it("sends one guidance per role without UI state; resolves active and archived members by Host ID only", () => {
    expect(rolesForCommand([row, { ...row, name: "Editor", guidance: "" }])).toEqual([
      { name: "Writer", count: 2, duty: "Write", guidance: " only me " }, { name: "Editor", count: 2, duty: "Write" },
    ]);
    const group: SessionGroup = { id: "g", name: "Team", version: 3, roles: [{ id: "r", name: "Writer", duty: "Write" }],
      members: [false, true].map((archived) => ({ ...member(String(archived), undefined, archived), role: "custom:r" })) };
    const roster = splitRoster(group);
    for (const rows of [roster.active, roster.archived]) expect(projectedRoleLabel(group, rows[0].role!, String)).toBe("Writer");
    expect(projectedRoleLabel(group, "custom:unknown", String)).toBeUndefined();
  });
});
