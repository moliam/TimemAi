// Pure settings logic for the external-access panel (no React), so the App ID
// resolution and probe-result rules are unit-tested without a DOM.
import type { StringKey } from "./i18n";
export type ExternalAccessProfile = { name: string; app_id: string; user_name?: string; ready: boolean; token_status?: string | null };
/** One saved binding as the Host projects it: `running` is the gateway child, `error` a machine code. */
export type ExternalAccessBinding = { profile: string; app_id?: string | null; running: boolean; error?: string | null };
/** The draft: the complete ordered list of profile names to save (empty = none). */
export type ExternalAccessSettings = { general_enabled: boolean | null; feishu_profiles: string[] };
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
  profiles: ExternalAccessProfile[];
  mem_epoch?: number;
};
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

export function generalConnection(projection: ExternalAccessProjection, origin: string) {
  const { api_path, agent_id, auth_mode, scoped } = projection;
  if (!(projection.general_enabled ?? projection.api_available) || api_path !== "/api/agent/v1"
    || !agent_id || (auth_mode !== "loopback" && auth_mode !== "webui_token") || typeof scoped !== "boolean") return null;
  const base = new URL(api_path, origin).href;
  return { base, agent_id, auth_mode, scoped, requests: `${base}/sessions/${encodeURIComponent(agent_id)}/requests` };
}
