// Pure settings logic for the external-access panel (no React), so the App ID
// resolution and probe-result rules are unit-tested without a DOM.
import type { StringKey } from "./i18n";
export type ExternalAccessProfile = { name: string; app_id: string; user_name?: string; ready: boolean; token_status?: string | null };
/** Who a Feishu binding accepts requests from. `private_only` is the existing
 * behaviour and the default; `private_and_group` adds exactly one group the
 * user confirmed, by the Host-verified stable chat ID. The group name is
 * display metadata the Host resolved for that ID; the browser never supplies
 * it and never uses it as identity. */
export type FeishuScope =
  | { mode: "private_only" }
  | { mode: "private_and_group"; chat_id: string; group_name?: string | null };
/** One saved binding as the Host projects it: `running` is the gateway child, `error` a machine code. */
export type ExternalAccessBinding = { profile: string; app_id?: string | null; running: boolean; error?: string | null; scope?: FeishuScope | null };
/** The draft: the complete ordered list of profile names to save (empty = none). */
export type ExternalAccessSettings = { general_enabled: boolean | null; feishu_profiles: string[] };
/** The scope a save asks for, per profile whose scope changes in this save.
 * `confirm_group` is the user's explicit in-panel confirmation of the group
 * audience; the Host refuses a broadening without it (422). The wire shape
 * carries only mode/chat_id, never the display name. */
export type FeishuScopeChange = { profile: string; scope: FeishuScope; confirm_group?: true };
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
  feishu_scopes_supported?: boolean;
  profiles: ExternalAccessProfile[];
  mem_epoch?: number;
};
/** The complete saved scope list for `previous.feishu_scopes` on an explicit
 * scope edit: every saved binding, private rows included, wire shape only. */
export function savedScopes(projection: ExternalAccessProjection): Array<{ profile: string; scope: FeishuScope }> {
  return projectedBindings(projection).map(binding => ({ profile: binding.profile, scope: wireScope(bindingScope(binding)) }));
}
/** The scope as the wire compares it: mode and chat ID only, never the name. */
export function wireScope(scope: FeishuScope): FeishuScope {
  return scope.mode === "private_and_group" ? { mode: scope.mode, chat_id: scope.chat_id } : { mode: "private_only" };
}
export function sameScope(a: FeishuScope | null | undefined, b: FeishuScope | null | undefined): boolean {
  const x = a ? wireScope(a) : { mode: "private_only" as const }, y = b ? wireScope(b) : { mode: "private_only" as const };
  return x.mode === "private_only" && y.mode === "private_only" || (x.mode === "private_and_group" && y.mode === "private_and_group" && x.chat_id === y.chat_id);
}
/** The binding's scope; a binding without one (older Host) is private only. */
export function bindingScope(binding: ExternalAccessBinding): FeishuScope {
  return binding.scope ?? { mode: "private_only" };
}
/** One verified group as the on-demand listing returns it. */
export type FeishuGroup = { chat_id: string; name: string };
export type FeishuGroupPage = { groups: FeishuGroup[]; next_page_token?: string | null };
/** A group listing failure as a machine code; the message key is chosen here. */
export type FeishuGroupListFailure = "feishu_profile_not_authenticated" | "feishu_bot_not_in_group" | "feishu_group_list_unavailable" | "feishu_cli_unavailable" | "feishu_profile_mismatch" | "feishu_group_invalid" | "network" | "http";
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

// The panel may submit when the draft differs from the Host projection, or when
// a saved binding is not running and the same settings re-activate it.
/** Whether the draft differs from the saved settings. Saving never starts a
 * connection (that is the explicit Connect action), so an unchanged draft has
 * nothing to submit. */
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

export async function probeFeishuAppId(sessionId: string, appId: string): Promise<FeishuProbeResult> {
  const response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}/feishu/probe`, {
    method: "POST", cache: "no-store", mode: "same-origin", redirect: "error",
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

export async function listFeishuGroups(sessionId: string, profile: string, pageToken?: string | null): Promise<FeishuGroupListResult> {
  let response: Response;
  try {
    response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}/feishu/groups`, {
      method: "POST", cache: "no-store", mode: "same-origin", redirect: "error", signal: AbortSignal.timeout(20000),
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
  // Only well-formed entries with a stable ID are shown; the UI never
  // reconstructs a group from a name.
  const groups = (Array.isArray(body.groups) ? body.groups : []).filter((g): g is FeishuGroup => !!g && typeof g.chat_id === "string" && g.chat_id.length > 0 && typeof g.name === "string");
  return { status: "ok", page: { groups, next_page_token: typeof body.next_page_token === "string" && body.next_page_token ? body.next_page_token : null } };
}
const GROUP_LIST_FAILURES: readonly FeishuGroupListFailure[] = ["feishu_profile_not_authenticated", "feishu_profile_mismatch", "feishu_cli_unavailable", "feishu_group_list_unavailable", "feishu_bot_not_in_group", "feishu_group_invalid"];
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
    default: return "externalAccess.feishuGroupListFailed";
  }
}
/** The save-time scope errors: the Host refused the group, not the draft. */
export function groupSaveMessageKey(code: string | undefined): StringKey | null {
  switch (code) {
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
/** Scope changes to send: only profiles whose requested scope differs from
 * the saved one AND that the draft still retains (`retained` = the profile
 * list of the current settings draft; a binding the user unticked cannot
 * carry a scope edit). A group broadening or change needs a real selected
 * chat and the user's confirmation; narrowing to private only never needs
 * one. Returns `blocked` when a retained change lacks either, so the UI
 * keeps Save disabled; nothing invalid is ever emitted. */
export function scopeChanges(drafts: ScopeDrafts, projection: ExternalAccessProjection, retained?: readonly string[]): { changes: FeishuScopeChange[]; blocked: boolean } {
  const saved = new Map(projectedBindings(projection).map(binding => [binding.profile, bindingScope(binding)]));
  const changes: FeishuScopeChange[] = [];
  let blocked = false;
  for (const [profile, { scope, confirmed }] of Object.entries(drafts)) {
    if (retained && !retained.includes(profile)) continue;
    if (sameScope(scope, saved.get(profile))) continue;
    if (scope.mode === "private_only") { changes.push({ profile, scope: wireScope(scope) }); continue; }
    if (!groupSelected(scope) || !confirmed) { blocked = true; continue; }
    changes.push({ profile, scope: wireScope(scope), confirm_group: true });
  }
  return { changes, blocked };
}
/** A group scope names a real chat: a non-empty chat_id made of visible
 * characters. The name is display metadata and never makes a scope valid. */
export function groupSelected(scope: FeishuScope): boolean {
  return scope.mode === "private_and_group" && typeof scope.chat_id === "string" && scope.chat_id.trim().length > 0 && !/[\u0000-\u001f\u007f]/.test(scope.chat_id);
}
/** Whether the draft asks for any group scope at all (to show the risk block). */
/** Whether the draft asks for any group scope at all (to show the risk block). */
export function draftHasGroup(drafts: ScopeDrafts): boolean {
  return Object.values(drafts).some(({ scope }) => scope.mode === "private_and_group");
}

export function generalConnection(projection: ExternalAccessProjection, origin: string) {
  const { api_path, agent_id, auth_mode, scoped } = projection;
  if (!(projection.general_enabled ?? projection.api_available) || api_path !== "/api/agent/v1"
    || !agent_id || (auth_mode !== "loopback" && auth_mode !== "webui_token") || typeof scoped !== "boolean") return null;
  const base = new URL(api_path, origin).href;
  return { base, agent_id, auth_mode, scoped, requests: `${base}/sessions/${encodeURIComponent(agent_id)}/requests` };
}
