import { HOST_ROLE_NAME } from "./i18n/team_role_names";
import type { StringKey } from "./i18n";
import type { CreateRole } from "./protocol";

export const CUSTOM_ROLE_CAP = 8;
export type RoleDraft = { id: string; name: string; duty: string; guidance: string; count: string; open: boolean };
/** A draft row in the member dialog can also be marked for removal; the
 * creation dialog never sets it. */
export type RemovableDraft = RoleDraft & { remove?: boolean };
const reserved = new Set([...Object.keys(HOST_ROLE_NAME), ...Object.values(HOST_ROLE_NAME)].map((name) => name.toLowerCase()));
const control = /\p{Cc}/u;

/** Only deterministic draft errors. The Host validates prompt delimiters and
 * remains authoritative even for errors we can catch here. */
export function roleProblems(rows: readonly RoleDraft[]) {
  const seen = new Set<string>();
  let dutyBytes = 0;
  return rows.map((row): Partial<Record<"name" | "duty" | "count", StringKey>> => {
    const name = row.name.trim();
    const key = name.toLowerCase();
    const duty = row.duty.trim();
    const nameError = !name ? "teamEdit.roleNameRequired"
      : Array.from(name).length > 24 || control.test(row.name) ? "teamEdit.roleNameInvalid"
      : reserved.has(key) ? "teamEdit.roleReserved" : seen.has(key) ? "teamEdit.roleDuplicate" : undefined;
    seen.add(key);
    dutyBytes += new TextEncoder().encode(duty).length;
    const dutyError = !duty ? "teamEdit.dutyRequired"
      : new TextEncoder().encode(duty).length > 200 || control.test(row.duty) ? "teamEdit.dutyInvalid"
      : dutyBytes > 1024 ? "teamEdit.dutiesTotal" : undefined;
    const countError = !/^\d{1,3}$/.test(row.count) || Number(row.count) < 1 ? "teamEdit.roleCountInvalid" : undefined;
    return { name: nameError, duty: dutyError, count: countError };
  });
}

export function rolesForCommand(rows: readonly RoleDraft[]): CreateRole[] {
  return rows.map(({ name, duty, count, guidance }) => ({
    name: name.trim(), duty: duty.trim(), count: Number(count), ...(guidance ? { guidance } : {}),
  }));
}
