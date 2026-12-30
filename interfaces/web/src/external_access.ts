// Pure settings logic for the external-access panel (no React), so the App ID
// resolution and probe-result rules are unit-tested without a DOM.
import type { StringKey } from "./i18n";
export type ExternalAccessProfile = { name: string; app_id: string; user_name?: string; ready: boolean; token_status?: string | null };
/** The Host projects display names separately from the approved ID set. */
export type FeishuScopeWire =
  | { mode: "private_only" }
  | { mode: "private_and_group"; chat_id: string }
  | { mode: "private_and_groups"; chat_ids: string[] };
export type FeishuScope =
  | { mode: "private_only" }
  | { mode: "private_and_group"; chat_id: string; group_name?: string | null }
  | { mode: "private_and_groups"; chat_ids: string[]; group_names?: Record<string, string> | null };
export const FEISHU_GROUP_LIMIT = 200;
export const FEISHU_GROUP_PAGE_LIMIT = 20;
export const FEISHU_GROUP_SCAN_PAGE_LIMIT = 20;
export const FEISHU_GROUP_SCAN_MS = 45_000;
export function validFeishuGroupId(id: unknown): id is string {
  return typeof id === "string" && /^oc_[A-Za-z0-9_-]{1,128}$/.test(id) && id.trim() === id;
}
/** One saved binding as the Host projects it: `running` is the gateway child, `error` a machine code. */
export type ExternalAccessBinding = { profile: string; app_id?: string | null; running: boolean; error?: string | null; scope?: FeishuScope | null };
/** The draft: the complete ordered list of profile names to save (empty = none). */
export type ExternalAccessSettings = { general_enabled: boolean | null; feishu_profiles: string[] };
/** The scope a save asks for, per profile whose scope changes in this save.
 * `confirm_group` is the user's explicit in-panel confirmation of the group
 * audience; the Host refuses a broadening without it (422). The wire shape
 * carries only mode/chat_id, never the display name. */
export type FeishuScopeChange = { profile: string; scope: FeishuScopeWire; confirm_group?: true };
export type ExternalAccessProjection = {
  api_available: boolean;
  api_path?: string | null;
  agent_id?: string | null;
  auth_mode?: "loopback" | "webui_token" | null;
  scoped?: boolean | null;
  general_enabled: boolean | null;
  /** Legacy single-value fields: the first binding, for older clients. */
  feishu_profile: string | null;
  feishu_running: boolean;
  feishu_error?: string;
  /** Every saved binding with its own status; absent on an older Host. */
  feishu_bindings?: ExternalAccessBinding[];
  /** The Host accepts Feishu group scopes (scope commands and group listing
   * ship together). Absent on an older Host: the client then shows no scope
   * control and never sends `feishu_scopes`. */
  feishu_save_and_connect_supported?: boolean;
  feishu_scopes_supported?: boolean;
  feishu_multi_group_supported?: boolean;
  profiles: ExternalAccessProfile[];
  mem_epoch?: number;
};
/** The complete saved scope list for `previous.feishu_scopes` on an explicit
 * scope edit: every saved binding, private rows included, wire shape only. */
export function savedScopes(projection: ExternalAccessProjection): Array<{ profile: string; scope: FeishuScopeWire }> {
  return projectedBindings(projection).map(binding => ({ profile: binding.profile, scope: wireScope(bindingScope(binding)) }));
}
export function scopeIds(scope?: FeishuScope | null): string[] {
  if (scope?.mode === "private_and_group") return [scope.chat_id];
  if (scope?.mode === "private_and_groups") return [...scope.chat_ids].sort();
  return [];
}
export function scopeGroupName(scope: FeishuScope, id: string): string | undefined {
  if (scope.mode === "private_and_group" && id === scope.chat_id) return scope.group_name || undefined;
  if (scope.mode === "private_and_groups" && Object.hasOwn(scope.group_names ?? {}, id)) return scope.group_names?.[id] || undefined;
  return undefined;
}
/** The ID-set encoding is canonical (ASCII sort), and never carries names. */
export function wireScope(scope: FeishuScope): FeishuScopeWire {
  if (scope.mode === "private_and_group") return { mode: scope.mode, chat_id: scope.chat_id };
  if (scope.mode === "private_and_groups") return { mode: scope.mode, chat_ids: scopeIds(scope) };
  return { mode: "private_only" };
}
export function scopeFromSelection(groups: ReadonlyMap<string, string>): FeishuScope {
  const ids = [...groups.keys()].sort();
  if (ids.length === 0) return { mode: "private_only" };
  if (ids.length === 1) return { mode: "private_and_group", chat_id: ids[0], group_name: groups.get(ids[0]) };
  return { mode: "private_and_groups", chat_ids: ids, group_names: Object.fromEntries(groups) };
}
export function sameScope(a: FeishuScope | null | undefined, b: FeishuScope | null | undefined): boolean {
  const x = scopeIds(a), y = scopeIds(b);
  return x.length === y.length && x.every((id, index) => id === y[index]);
}
export function addsScopeIds(next: FeishuScope, saved?: FeishuScope): boolean {
  const old = new Set(scopeIds(saved));
  return scopeIds(next).some(id => !old.has(id));
}
/** The binding's scope; a binding without one (older Host) is private only. */
export function bindingScope(binding: ExternalAccessBinding): FeishuScope {
  return binding.scope ?? { mode: "private_only" };
}
/** One verified group as the on-demand listing returns it. */
export type FeishuGroup = { chat_id: string; name: string };
export type FeishuGroupPage = { groups: FeishuGroup[]; next_page_token?: string | null };
/** A group listing failure as a machine code; the message key is chosen here. */
export type FeishuGroupListFailure = "feishu_profile_not_authenticated" | "feishu_bot_not_in_group" | "feishu_group_list_unavailable" | "feishu_cli_unavailable" | "feishu_profile_mismatch" | "feishu_group_invalid" | "external_access_busy" | "network" | "http" | "malformed";
export type ExternalAccessError = { error: string };

/** The binding list of a projection, also on an older Host that only sends the single fields. */
export function projectedBindings(projection: ExternalAccessProjection): ExternalAccessBinding[] {
  if (projection.feishu_bindings) return projection.feishu_bindings;
  if (projection.feishu_profile === null) return [];
  return [{ profile: projection.feishu_profile, running: projection.feishu_running, error: projection.feishu_error }];
}

/** Saved profile names in order; the draft shape the PUT sends. */
export function draftFrom(projection: ExternalAccessProjection): ExternalAccessSettings {
  return { general_enabled: projection.general_enabled, feishu_profiles: projectedBindings(projection).map(b => b.profile) };
}

export function sameProfiles(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((profile, index) => profile === b[index]);
}

export function feishuState(projection: ExternalAccessProjection): "off" | "saved" | "listening" {
  const bindings = projectedBindings(projection);
  if (bindings.length === 0) return "off";
  if (bindings.some(b => b.running)) return "listening";
  return "saved";
}

/** Which bindings run after a save, so the notice can say exactly what happened. */
/** The saved-binding counts behind the panel's save notice. `notRunning` is
 * the number a user would still have to connect, derived here so the copy can
 * never bind the total where it means "saved but not running". */
export function runningSplit(projection: ExternalAccessProjection): { saved: number; running: number; notRunning: number } {
  const bindings = projectedBindings(projection);
  const running = bindings.filter(b => b.running).length;
  return { saved: bindings.length, running, notRunning: bindings.length - running };
}

/** Unchanged settings never imply a request to reconnect. */
export function canSubmit(draft: ExternalAccessSettings, projection: ExternalAccessProjection): { edited: boolean } {
  const saved = draftFrom(projection);
  return { edited: draft.general_enabled !== saved.general_enabled || !sameProfiles(draft.feishu_profiles, saved.feishu_profiles) };
}

/** Toggle one profile in an ordered draft list; the Host validates the result. */
export function toggleProfile(list: readonly string[], profile: string, on: boolean): string[] {
  const next = list.filter(name => name !== profile);
  if (on) next.push(profile);
  return next;
}

export type AppIdResolution =
  | { kind: "profile"; name: string }
  | { kind: "ambiguous"; names: string[] }
  | { kind: "unknown" };

// A typed `cli_…` App ID names one local profile: exactly one match selects it,
// several matches need an explicit profile choice, none means the profile must be
// configured first. Matching is exact after trimming; App IDs are case-sensitive.
export function resolveAppId(input: string, profiles: ExternalAccessProfile[]): AppIdResolution | null {
  const value = input.trim();
  if (!value) return null;
  const matches = profiles.filter(profile => profile.app_id === value);
  if (matches.length === 1) return { kind: "profile", name: matches[0].name };
  if (matches.length > 1) return { kind: "ambiguous", names: matches.map(match => match.name) };
  return { kind: "unknown" };
}

export function isAppIdShape(value: string): boolean {
  return /^cli_[A-Za-z0-9]+$/.test(value.trim());
}

export type FeishuProbeResult =
  | { status: "ready"; profile: ExternalAccessProfile }
  | { status: "unauthenticated" | "unavailable" | "not_found" | "ambiguous" | "failed"; reason: string; hint: string; profile?: { name: string; app_id: string; ready: boolean } };

type ProbeWire = { status?: string; reason?: string; hint?: string; profile?: { name: string; app_id: string; ready: boolean } };

// Under the document's no-referrer policy WebKit can serialize a same-origin
// mutation's Origin as null. Send at most the origin, never a page path or
// query, and refuse cross-origin requests and redirects. GET stays unchanged.
export const externalAccessWrite = {
  mode: "same-origin", redirect: "error", cache: "no-store", referrerPolicy: "strict-origin",
} as const;

export async function probeFeishuAppId(sessionId: string, appId: string): Promise<FeishuProbeResult> {
  const response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}/feishu/probe`, {
    method: "POST", ...externalAccessWrite,
    headers: { "Content-Type": "application/json" }, body: JSON.stringify({ app_id: appId.trim() }),
  });
  let body: ProbeWire = {};
  try { body = (await response.json()) as ProbeWire; } catch { body = {}; }
  if (response.status === 422 || body.reason === "feishu_app_id_invalid") return { status: "failed", reason: "feishu_app_id_invalid", hint: "invalid" };
  if (response.ok && body.status === "ready" && body.profile) {
    return { status: "ready", profile: { name: body.profile.name, app_id: body.profile.app_id, ready: true } };
  }
  if (response.ok && (body.status === "unauthenticated" || body.status === "unavailable" || body.status === "not_found" || body.status === "ambiguous")) {
    return { status: body.status, reason: body.reason ?? "", hint: body.hint ?? "none", profile: body.profile };
  }
  // 503 (CLI missing/timeout/incompatible) and anything unexpected: the CLI could not answer.
  return { status: "failed", reason: body.reason ?? `http_${response.status}`, hint: body.hint ?? "cli" };
}

// The i18n key for a probe result. The Host answers with machine codes only.
export function probeMessageKey(result: FeishuProbeResult): StringKey {
  switch (result.status) {
    case "ready": return "externalAccess.feishuProbeReady";
    case "unauthenticated": return "externalAccess.feishuProbeUnauthenticated";
    case "unavailable": return result.reason === "feishu_profile_mismatch" ? "externalAccess.feishuProbeMismatch" : "externalAccess.feishuProbeUnavailable";
    case "not_found": return "externalAccess.feishuProbeNotFound";
    case "ambiguous": return "externalAccess.feishuProbeAmbiguous";
    default: return result.reason === "feishu_app_id_invalid" ? "externalAccess.feishuProbeInvalid"
      : result.reason === "feishu_cli_unavailable" ? "externalAccess.feishuProbeCliUnavailable" : "externalAccess.feishuProbeFailed";
  }
}

// Why a discovered bot cannot be selected. The Host already tried to refresh a
// lapsed sign-in once per list; "needs_refresh" is what remains when that
// refresh did not succeed, anything else means there is no usable sign-in.
export function notReadyMessageKey(profile: ExternalAccessProfile): StringKey {
  return profile.token_status === "needs_refresh"
    ? "externalAccess.feishuNotReadyRefreshFailed"
    : "externalAccess.feishuNotReadyLoginRequired";
}

/** A failed group listing: the machine code the Host answered, or `network`
 * when nothing came back. The message key carries the recovery step. */
export type FeishuGroupListResult = { status: "ok"; page: FeishuGroupPage } | { status: "failed"; code: FeishuGroupListFailure };

export async function listFeishuGroups(sessionId: string, profile: string, pageToken: string | null, signal: AbortSignal): Promise<FeishuGroupListResult> {
  let response: Response;
  try {
    response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}/feishu/groups`, {
      method: "POST", ...externalAccessWrite, signal,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(pageToken ? { profile, page_token: pageToken } : { profile }),
    });
  } catch { return { status: "failed", code: "network" }; }
  let body: { groups?: FeishuGroup[]; next_page_token?: string | null; error?: string } = {};
  try { body = (await response.json()) as typeof body; } catch { body = {}; }
  if (!response.ok) {
    const code = body.error;
    return { status: "failed", code: isGroupListFailure(code) ? code : "http" };
  }
  const page = readFeishuGroupPage(body);
  return page ? { status: "ok", page } : { status: "failed", code: "malformed" };
}
/** Never treat syntax errors or discarded rows as the end of a complete list. */
export function readFeishuGroupPage(body: unknown): FeishuGroupPage | null {
  if (!body || typeof body !== "object" || !("groups" in body) || !Array.isArray(body.groups) || body.groups.length > FEISHU_GROUP_PAGE_LIMIT) return null;
  const ids = new Set<string>();
  for (const group of body.groups) {
    if (!group || !validFeishuGroupId(group.chat_id) || typeof group.name !== "string" || ids.has(group.chat_id)) return null;
    ids.add(group.chat_id);
  }
  const next = "next_page_token" in body ? body.next_page_token : null;
  if (next != null && (typeof next !== "string" || next.length > 1024 || !/^[!-~]+$/.test(next) || next.trim() !== next)) return null;
  return { groups: body.groups, next_page_token: next ?? null };
}
const GROUP_LIST_FAILURES: readonly FeishuGroupListFailure[] = ["feishu_profile_not_authenticated", "feishu_profile_mismatch", "feishu_cli_unavailable", "feishu_group_list_unavailable", "feishu_bot_not_in_group", "feishu_group_invalid", "external_access_busy"];
export function isGroupListFailure(code: unknown): code is FeishuGroupListFailure {
  return typeof code === "string" && (GROUP_LIST_FAILURES as readonly string[]).includes(code);
}
/** The i18n key for a listing failure: each code names its own recovery step. */
export function groupListMessageKey(code: FeishuGroupListFailure): StringKey {
  switch (code) {
    case "feishu_profile_not_authenticated": return "externalAccess.feishuGroupNotAuthenticated";
    case "feishu_profile_mismatch": return "externalAccess.feishuProbeMismatch";
    case "feishu_cli_unavailable": return "externalAccess.feishuProbeCliUnavailable";
    case "feishu_group_list_unavailable": return "externalAccess.feishuGroupListUnavailable";
    case "feishu_bot_not_in_group": return "externalAccess.feishuGroupBotNotInGroup";
    case "feishu_group_invalid": return "externalAccess.feishuGroupInvalid";
    case "external_access_busy": return "externalAccess.feishuGroupBusy";
    case "malformed": return "externalAccess.feishuGroupScanIncomplete";
    default: return "externalAccess.feishuGroupListFailed";
  }
}
/** The save-time scope errors: the Host refused the group, not the draft. */
export function groupSaveMessageKey(code: string | undefined): StringKey | null {
  switch (code) {
    case "feishu_app_id_expected": return "externalAccess.feishuProbeMismatch";
    case "feishu_connect_limit": return "externalAccess.feishuConnectLimit";
    case "feishu_group_limit": return "externalAccess.feishuGroupLimit";
    case "feishu_bindings_limit": return "externalAccess.feishuGroupSettingsLimit";
    case "external_access_busy": return "externalAccess.feishuGroupBusy";
    case "feishu_cli_unavailable": return "externalAccess.feishuProbeCliUnavailable";
    case "feishu_group_confirm_required": return "externalAccess.feishuGroupConfirmRequired";
    case "feishu_bot_not_in_group": return "externalAccess.feishuGroupBotNotInGroup";
    case "feishu_group_invalid": return "externalAccess.feishuGroupInvalid";
    case "feishu_group_list_unavailable": return "externalAccess.feishuGroupListUnavailable";
    case "feishu_profile_not_authenticated": return "externalAccess.feishuGroupNotAuthenticated";
    case "feishu_profile_mismatch": return "externalAccess.feishuProbeMismatch";
    default: return null;
  }
}

/** The scope drafts of the panel: per saved binding, what the user is asking
 * for. Kept separate from the profile list so an unchanged scope is simply
 * absent and the Host preserves the saved authority. */
export type ScopeDrafts = Record<string, { scope: FeishuScope; confirmed: boolean }>;
/** Only retained, changed bindings take part. A narrowing never needs discovery
 * or consent; only the addition of at least one ID needs confirmation. */
export function scopeChanges(drafts: ScopeDrafts, projection: ExternalAccessProjection, retained?: readonly string[]): { changes: FeishuScopeChange[]; blocked: boolean } {
  const saved = new Map(projectedBindings(projection).map(binding => [binding.profile, bindingScope(binding)]));
  const changes: FeishuScopeChange[] = [];
  let blocked = false;
  for (const [profile, { scope, confirmed }] of Object.entries(drafts)) {
    if (retained && !retained.includes(profile)) continue;
    const old = saved.get(profile);
    const ids = scopeIds(scope);
    const valid = scope.mode === "private_only" || (ids.length >= (scope.mode === "private_and_groups" ? 2 : 1) && ids.length <= FEISHU_GROUP_LIMIT && ids.every(validFeishuGroupId) && new Set(ids).size === ids.length);
    if (!valid) { blocked = true; continue; }
    if (sameScope(scope, old)) continue;
    const adding = addsScopeIds(scope, old);
    if (adding && !confirmed) { blocked = true; continue; }
    changes.push({ profile, scope: wireScope(scope), ...(adding ? { confirm_group: true as const } : {}) });
  }
  return { changes, blocked };
}

/** All is evaluated against the complete discovered cohort, not query results.
 * Adding that cohort keeps selected IDs the list did not return. Clearing from
 * checked is an explicit request to clear the entire draft. */
export function groupSelectionState(selected: ReadonlyMap<string, string>, discovered: ReadonlyMap<string, string>, complete: boolean) {
  const matched = [...discovered.keys()].filter(id => selected.has(id)).length;
  const all = complete && discovered.size !== 0 && matched === discovered.size;
  const wouldSelect = selected.size + discovered.size - matched;
  return { all, mixed: !all && selected.size > 0, canToggle: complete && discovered.size !== 0 && (all || wouldSelect <= FEISHU_GROUP_LIMIT), wouldSelect };
}

export function generalConnection(projection: ExternalAccessProjection, origin: string) {
  const { api_path, agent_id, auth_mode, scoped } = projection;
  if (!(projection.general_enabled ?? projection.api_available) || api_path !== "/api/agent/v1"
    || !agent_id || (auth_mode !== "loopback" && auth_mode !== "webui_token") || typeof scoped !== "boolean") return null;
  const base = new URL(api_path, origin).href;
  return { base, agent_id, auth_mode, scoped, requests: `${base}/sessions/${encodeURIComponent(agent_id)}/requests` };
}

export type GroupSelection = { profile: string; scope: FeishuScope; confirmed: boolean };
type SettingsWrite = ExternalAccessSettings & {
  previous: ExternalAccessSettings & { feishu_scopes?: ReturnType<typeof savedScopes> };
  feishu_scopes?: FeishuScopeChange[];
  mem_epoch?: number;
  save_and_connect?: true;
  expected_app_ids?: Record<string, string>;
};

/** PUT replaces settings. Only overlay the fields of the action being taken;
 * editing groups must never submit a sibling checkbox or a General change. */
export function planAccessSave(projection: ExternalAccessProjection, draft: ExternalAccessSettings, action: "general" | "feishu" | GroupSelection) {
  const previous = draftFrom(projection);
  const payload: SettingsWrite = { ...previous, previous };
  if (projection.mem_epoch !== undefined) payload.mem_epoch = projection.mem_epoch;
  if (action === "general") payload.general_enabled = draft.general_enabled;
  else if (action === "feishu") payload.feishu_profiles = draft.feishu_profiles;
  else {
    if (!draft.feishu_profiles.includes(action.profile)) return;
    if (!previous.feishu_profiles.includes(action.profile)) {
      if (!projection.feishu_save_and_connect_supported || !projection.profiles.some(p => p.name === action.profile && p.ready)) return;
      payload.feishu_profiles = [...previous.feishu_profiles, action.profile];
    }
    if (!projection.feishu_multi_group_supported && (!projection.feishu_scopes_supported || action.scope.mode === "private_and_groups")) return;
    const delta = scopeChanges({ [action.profile]: action }, projection, payload.feishu_profiles);
    if (delta.blocked) return;
    if (delta.changes.length) {
      payload.feishu_scopes = delta.changes;
      payload.previous = { ...previous, feishu_scopes: savedScopes(projection) };
    }
  }
  if (!payload.feishu_scopes && !canSubmit(payload, projection).edited) return;
  const targets = payload.feishu_profiles.filter(name => !previous.feishu_profiles.includes(name) || payload.feishu_scopes?.some(change => change.profile === name));
  if (projection.feishu_save_and_connect_supported && targets.length) {
    const bindings = projectedBindings(projection);
    const identities: [string, string][] = [];
    for (const name of targets) {
      const saved = bindings.find(row => row.profile === name);
      const discovered = projection.profiles.find(row => row.name === name && row.ready);
      const id = saved ? saved.app_id : discovered?.app_id;
      if (!id) return;
      identities.push([name, id]);
    }
    payload.expected_app_ids = Object.fromEntries(identities);
    payload.save_and_connect = true;
  }
  return { payload, targets };
}

/** Keep unsent edits across a targeted save or a same-MEM refresh. Do not
 * reapply an old list wholesale over another client's newly saved bindings. */
export function rebaseAccessDraft(before: ExternalAccessSettings, draft: ExternalAccessSettings, next: ExternalAccessSettings): ExternalAccessSettings {
  const retained = next.feishu_profiles.filter(name => !before.feishu_profiles.includes(name) || draft.feishu_profiles.includes(name));
  const additions = draft.feishu_profiles.filter(name => !before.feishu_profiles.includes(name) && !next.feishu_profiles.includes(name));
  return {
    general_enabled: before.general_enabled === draft.general_enabled ? next.general_enabled : draft.general_enabled,
    feishu_profiles: [...retained, ...additions],
  };
}
