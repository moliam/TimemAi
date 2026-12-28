// Team-defined role editing inside the member dialog. Pure draft → command
// derivation so the dialog renders and the tests assert the same rules.
//
// One draft row per team-defined role the Host already has, plus the rows the
// user added in this dialog and not yet submitted. A row the user marks for
// removal is not a command on its own: the whole submission is judged by the
// Host (a role with active members refuses with `session_group_role_in_use`),
// so the draft keeps everything and the dialog keeps the draft on refusal.
import type { CreateRole, SessionGroup } from "./protocol";
import { CUSTOM_ROLE_CAP, roleProblems, type RemovableDraft } from "./session_custom_roles";

export type ExistingRoleRow = RemovableDraft & { roleId: string; original: { name: string; duty: string } };
export type RoleEditRow = ExistingRoleRow | (RemovableDraft & { roleId?: undefined; original?: undefined });

export type RoleEditCommand = NonNullable<Extract<import("./protocol").ClientCommand, { type: "session_group_member_update" }>["roles"]>;

/** Rows for the roles the Host has, in the Host's order. */
export function rowsFromGroup(group: SessionGroup, prefix: string): RoleEditRow[] {
  return (group.roles ?? []).map(({ id, name, duty }) => ({
    id: `${prefix}-${id}`, roleId: id, original: { name, duty },
    name, duty, guidance: "", count: "0", open: false,
  }));
}

export function isExisting(row: RoleEditRow): row is ExistingRoleRow {
  return row.roleId !== undefined && row.original !== undefined;
}

/** Active members of a role after this submission: the members the user
 * archives in the same `session_group_member_update` no longer count, so
 * archiving the last active member and removing its role is one valid edit. */
export function activeMembersOfRole(group: SessionGroup, roleId: string, archiving: ReadonlySet<string> = new Set()): number {
  return (group.members ?? []).filter((member) => member.role === `custom:${roleId}` && !member.archived && !archiving.has(member.session_id)).length;
}

export type RoleEditProblems = {
  /** Deterministic field problems per row, from the creation rules. */
  rows: ReturnType<typeof roleProblems>;
  /** Roles (existing) the user marked for removal that still have active members after this submission (members archived in the same submission do not count): the Host would refuse with `session_group_role_in_use`; the dialog blocks earlier with the same reason. */
  inUse: string[];
  /** The new roles plus the kept existing ones exceed the role cap. */
  overCap: boolean;
  /** Uniqueness across the submission: a create name clashing with another create or a renamed existing role (case-insensitive after trim). */
  duplicates: string[];
};

export function roleEditProblems(rows: readonly RoleEditRow[], group: SessionGroup, archiving: ReadonlySet<string> = new Set()): RoleEditProblems {
  const kept = rows.filter((row) => !row.remove);
  const originalNames = new Set((group.roles ?? []).map(({ name }) => name.trim().toLowerCase()));
  const errors = new Map(kept.map((row, index) => [row.id, index]));
  const keptProblems = roleProblems(kept.map((row) => ({ ...row, count: isExisting(row) ? "1" : row.count })));
  const fieldProblems = rows.map((row) => {
    const index = errors.get(row.id);
    const problems = index === undefined ? {} : keptProblems[index];
    if (!row.remove && !isExisting(row) && originalNames.has(row.name.trim().toLowerCase())) {
      return { ...problems, name: "teamEdit.roleDuplicate" as const };
    }
    return problems;
  });
  const inUse = rows.filter((row) => isExisting(row) && row.remove && activeMembersOfRole(group, row.roleId, archiving) > 0).map((row) => row.id);
  const overCap = kept.length > CUSTOM_ROLE_CAP;
  const seen = new Map<string, number>();
  const duplicates: string[] = [];
  for (const row of kept) {
    const key = row.name.trim().toLowerCase();
    if (!key) continue;
    seen.set(key, (seen.get(key) ?? 0) + 1);
  }
  for (const row of kept) {
    const key = row.name.trim().toLowerCase();
    if (key && (seen.get(key) ?? 0) > 1) duplicates.push(row.id);
  }
  return { rows: fieldProblems, inUse, overCap, duplicates };
}

/** The `roles` part of one `session_group_member_update`. Existing rows that
 * the user did not change produce nothing; a removed row produces a remove
 * unless it is brand-new in this dialog (then it was never on the Host). */
export function roleEditsForCommand(rows: readonly RoleEditRow[]): RoleEditCommand {
  const create: CreateRole[] = [];
  const update: Array<{ id: string; name?: string; duty?: string }> = [];
  const remove: string[] = [];
  for (const row of rows) {
    if (!isExisting(row)) {
      if (row.remove) continue;
      create.push({ name: row.name.trim(), duty: row.duty.trim(), count: Number(row.count), ...(row.guidance.trim() ? { guidance: row.guidance } : {}) });
      continue;
    }
    if (row.remove) { remove.push(row.roleId); continue; }
    const name = row.name.trim() !== row.original.name ? row.name.trim() : undefined;
    const duty = row.duty.trim() !== row.original.duty ? row.duty.trim() : undefined;
    if (name !== undefined || duty !== undefined) update.push({ id: row.roleId, ...(name !== undefined ? { name } : {}), ...(duty !== undefined ? { duty } : {}) });
  }
  return (create.length || update.length || remove.length) ? { ...(create.length ? { create } : {}), ...(update.length ? { update } : {}), ...(remove.length ? { remove } : {}) } : {};
}

/** Whether the roles part would send anything. */
export function hasRoleEdits(rows: readonly RoleEditRow[]): boolean {
  return Object.keys(roleEditsForCommand(rows)).length > 0;
}
