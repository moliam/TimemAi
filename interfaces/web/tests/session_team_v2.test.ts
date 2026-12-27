import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
import { HOST_ROLE_NAME } from "../src/i18n/team_role_names";
import { draftProblem, preselectRoles, previewNames, roleLabel } from "../src/session_team_roles_confirm";
import { DEFAULT_MEMBER_COUNTS, TEAM_ACTIVE_MEMBER_CAP, splitRoster } from "../src/session_team_create";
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
    // A swap at a full roster is allowed; a pure removal always is.
    expect(create).toContain("const projected = active.length - remove.size + adding;");
    expect(create).toContain("const over = adding > 0 && projected > TEAM_ACTIVE_MEMBER_CAP;");
    // Members are added by role only: the command never names an existing Agent.
    expect(create).toMatch(/type: "session_group_member_update"[\s\S]*?\.\.\.\(adding > 0 \? \{ add \} : \{\}\)/);
    expect(main).not.toContain("moveSessionToTeam");
    expect(main).not.toContain('type: "session_group_move"');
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
