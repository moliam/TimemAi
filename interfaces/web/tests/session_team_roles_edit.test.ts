import { describe, expect, it } from "vitest";
import type { SessionGroup } from "../src/protocol";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
import { activeMembersOfRole, hasRoleEdits, roleEditProblems, roleEditsForCommand, rowsFromGroup, type RoleEditRow } from "../src/session_team_roles_edit";

const group = (overrides: Partial<SessionGroup> = {}): SessionGroup => ({
  id: "g1", name: "Team", version: 3,
  roles: [{ id: "r_a", name: "审阅者", duty: "审代码" }, { id: "r_b", name: "记录员", duty: "写纪要" }],
  members: [
    { session_id: "s1", display_name: "审阅者-1", role: "custom:r_a", archived: false },
    { session_id: "s2", display_name: "记录员-1", role: "custom:r_b", archived: true },
  ],
  ...overrides,
} as SessionGroup);

describe("team role editing draft", () => {
  it("starts from the Host's roles in its order, with nothing to send", () => {
    const rows = rowsFromGroup(group(), "d");
    expect(rows.map((row) => row.name)).toEqual(["审阅者", "记录员"]);
    expect(roleEditsForCommand(rows)).toEqual({});
    expect(hasRoleEdits(rows)).toBe(false);
  });

  it("a new role carries count and guidance; an existing row only sends the field that changed", () => {
    const rows: RoleEditRow[] = [
      ...rowsFromGroup(group(), "d"),
      { id: "n1", name: " 发布员 ", duty: "发版", guidance: "注意灰度", count: "2", open: true },
    ];
    rows[0].name = "审阅官";
    rows[1].duty = "写纪要并归档";
    expect(roleEditsForCommand(rows)).toEqual({
      create: [{ name: "发布员", duty: "发版", count: 2, guidance: "注意灰度" }],
      update: [{ id: "r_a", name: "审阅官" }, { id: "r_b", duty: "写纪要并归档" }],
    });
  });

  it("removing a role with active members is blocked before submission with the same reason the Host gives", () => {
    const rows = rowsFromGroup(group(), "d");
    rows[0].remove = true;
    expect(activeMembersOfRole(group(), "r_a")).toBe(1);
    expect(roleEditProblems(rows, group()).inUse).toEqual([rows[0].id]);
    rows[1].remove = true;
    expect(roleEditProblems(rows, group()).inUse).toEqual([rows[0].id]);
    // The command mirrors the user's marks; the dialog blocks on `inUse` before it.
    expect(roleEditsForCommand(rows)).toEqual({ remove: ["r_a", "r_b"] });
    // With the active one restored the removal of the archived-only role goes alone.
    rows[0].remove = false;
    expect(roleEditProblems(rows, group()).inUse).toEqual([]);
    expect(roleEditsForCommand(rows)).toEqual({ remove: ["r_b"] });
  });

  it("archiving the last active member and removing its role in one submission is allowed (judged after the submission)", () => {
    const rows = rowsFromGroup(group(), "d");
    rows[0].remove = true;
    expect(roleEditProblems(rows, group()).inUse).toEqual([rows[0].id]);
    expect(roleEditProblems(rows, group(), new Set(["s1"])).inUse).toEqual([]);
    expect(activeMembersOfRole(group(), "r_a", new Set(["s1"]))).toBe(0);
    // An unrelated archive does not help.
    expect(roleEditProblems(rows, group(), new Set(["s2"])).inUse).toEqual([rows[0].id]);
  });

  it("a brand-new row marked for removal was never on the Host and sends nothing", () => {
    const rows: RoleEditRow[] = [{ id: "n1", name: "x", duty: "y", guidance: "", count: "1", open: false, remove: true }];
    expect(roleEditsForCommand(rows)).toEqual({});
  });

  it("judges a rename like a create: reserved, duplicate and too-long names are refused locally", () => {
    const rows = rowsFromGroup(group(), "d");
    rows[0].name = "worker";
    rows[1].name = "审阅者";
    const problems = roleEditProblems(rows, group());
    expect(problems.rows[0].name).toBe("teamEdit.roleReserved");
    // `审阅者` is still the original of row 0 only after trim; once row 0 is renamed away, row 1 taking it is not a duplicate.
    expect(problems.rows[1].name).toBeUndefined();
    expect(problems.duplicates).toEqual([]);
  });

  it("two kept rows sharing a name are a duplicate across create and rename", () => {
    const rows: RoleEditRow[] = [
      { id: "n1", name: "发布员", duty: "发版", guidance: "", count: "1", open: false },
      ...rowsFromGroup(group(), "d"),
    ];
    rows[1].name = "发布员";
    expect(roleEditProblems(rows, group()).duplicates).toEqual(["n1", rows[1].id]);
  });

  it("the role cap counts the roles kept after this submission", () => {
    const rows = rowsFromGroup(group(), "d");
    for (let i = 0; i < 7; i += 1) rows.push({ id: `n${i}`, name: `角色${i}`, duty: "职责", guidance: "", count: "1", open: false });
    expect(roleEditProblems(rows, group()).overCap).toBe(true);
    rows[0].remove = true;
    expect(roleEditProblems(rows, group()).overCap).toBe(false);
  });
});

describe("removed-from-team wording", () => {
  // The internal `archived` flag, protocol and commands keep their names; only
  // what a user reads says "removed from team", in both languages.
  it("names the action, the state and the consequence for the removed members", () => {
    expect(zh.teamEdit.remove).toBe("移出团队");
    expect(zh.teamEdit.removeMember).toBe("将 {name} 移出团队");
    expect(zh.teamEdit.archivedShort).toBe("已移出团队");
    expect(zh.teamEdit.archivedMark).toBe("已移出团队，聊天记录只读");
    expect(zh.teamEdit.openArchived).toBe("查看 {name} 的聊天记录");
    expect(zh.teamEdit.archiveEffect).toContain("停止所选 Agent 的工作");
    expect(zh.teamEdit.archiveEffect).toContain("不能继续向这些 Agent 发送消息");
    expect(en.teamEdit.remove).toBe("Remove from team");
    expect(en.teamEdit.removeMember).toBe("Remove {name} from the team");
    expect(en.teamEdit.archivedShort).toBe("Removed from team");
    expect(en.teamEdit.archiveEffect).toContain("stops their work");
    expect(en.teamEdit.archiveEffect).toContain("no longer send them messages");
    for (const catalog of [zh.teamEdit, en.teamEdit]) {
      for (const key of ["remove", "removeMember", "archivedMembers", "archivedMark", "openArchived", "archivedShort", "archiveEffect", "rolesEditHint", "roleInUse"] as const) {
        expect(catalog[key], key).not.toMatch(/归档|\bArchive\b|\bArchived\b/);
      }
    }
  });

  it("tells the user to remove a role's members from the team before deleting the role", () => {
    expect(zh.teamEdit.roleInUse).toBe("删除角色前，请先将该角色的成员移出团队。");
    expect(zh.teamEdit.rolesEditHint).toContain("删除角色前，请先将该角色的成员移出团队。");
    expect(en.teamEdit.roleInUse).toBe("Before deleting this role, remove its members from the team.");
    expect(en.teamEdit.rolesEditHint).toContain("Before deleting this role, remove its members from the team.");
    expect(zh.timer.readOnlyHint).toBe("已移出团队或待确认团队的成员：定时任务只读");
    expect(en.timer.readOnlyHint).toBe("Timers are read-only for a member removed from the team or a team awaiting confirmation");
  });
});
