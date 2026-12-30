// Wire bodies for the managed Feishu group-scope driver, mirroring the frozen
// Host contract (applications/timem/src/server/external_access.rs, W2 backend
// freeze). Shared by the driver and the offline envelope self-test so the test
// validates exactly the bodies the driver sends.
//
// - GET projects `feishu_bindings:[{profile, app_id, running, scope, error}]`
//   (plus the legacy singular fields); a binding `scope` may carry an optional
//   Host-owned `group_name`.
// - `previous` must echo the saved picture: `general_enabled` (three-state),
//   `general_attachments_enabled` (compared only when present), the ordered
//   `feishu_profiles`, and — for any scope edit — the complete ordered
//   `feishu_scopes` as wire-only `{profile, scope:{mode[,chat_id]}}` entries.
// - `FeishuScope` is deny_unknown_fields: wire scope is
//   {mode:"private_only"} | {mode:"private_and_group", chat_id}, never
//   group_name. `confirm_group` is sent only on an edit that names a group.
// - Multi-group (frozen contract, Host advertises
//   `feishu_multi_group_supported:true`): 2+ groups are
//   {mode:"private_and_groups", chat_ids:[...]} with ASCII-sorted IDs; the
//   Host-owned `group_names` map is presentation only and never travels on
//   the wire (PUT, `previous`, Start). One group stays the legacy
//   `private_and_group` scalar; clearing is `private_only`. Authority is the
//   canonical ID set: an edit that only reorders IDs is no change, so the
//   driver never sends one. `confirm_group` is required only when the edit
//   ADDS an ID the binding did not already have (narrowing, and a pure
//   reorder, never need it).
// - The initial private binding uses the ordinary settings PUT (no
//   `feishu_scopes` at all). The recovery Start carries exactly
//   {session_id, profile, ticket, mem_epoch[, feishu_scope]}.
// - Limits are the Host's: at most 200 IDs per binding (422
//   feishu_group_limit above), the whole saved settings bounded to 16 KiB
//   (413 feishu_bindings_limit), invalid/duplicate IDs refused (422
//   feishu_group_invalid) before any membership proof.
export const MULTI_GROUP_MODE = "private_and_groups";
export const MAX_GROUP_IDS = 200;
// A canonical multi-group draft: IDs sorted by ASCII (code-unit order, which
// is the Host's `sorted()`), so the same selection always produces the same
// wire scope whatever order the user ticked the boxes in.
// `draftScope` is the canonical wire shape of a selection: 0 IDs → private,
// 1 ID → the legacy scalar (the Host's form for one group), 2+ → multi with
// ASCII-sorted IDs. The driver never sends a one-ID `private_and_groups`.
export const groupsScope = (chatIds) => ({ mode: MULTI_GROUP_MODE, chat_ids: [...chatIds].sort() });
export const draftScope = (chatIds) => { const ids = [...chatIds].sort(); return ids.length === 0 ? { mode: "private_only" } : ids.length === 1 ? { mode: "private_and_group", chat_id: ids[0] } : groupsScope(ids); };
export const scopeIds = (scope) => (scope?.mode === "private_and_group" ? [scope.chat_id] : scope?.mode === MULTI_GROUP_MODE ? [...(scope.chat_ids ?? [])] : []);
// The wire shape of a projected scope (GET binding scope or claim item
// scope): mode and IDs only — never group_name / group_names.
export const wireScope = (scope) => {
  if (scope?.mode === "private_and_group") return { mode: "private_and_group", chat_id: scope.chat_id };
  if (scope?.mode === MULTI_GROUP_MODE) return groupsScope(scope.chat_ids ?? []);
  return { mode: "private_only" };
};
// Canonical authority comparison: same mode and the same ID set (order
// irrelevant for multi; the single-group scalar compares its one ID).
export const sameAuthority = (a, b) => {
  const x = wireScope(a), y = wireScope(b);
  if (x.mode !== y.mode) return false;
  if (x.mode === "private_only") return true;
  if (x.mode === "private_and_group") return x.chat_id === y.chat_id;
  return x.chat_ids.length === y.chat_ids.length && x.chat_ids.every((id, i) => id === y.chat_ids[i]);
};
// Whether an edit needs the user's explicit confirmation: only when it names
// an ID the binding did not already have. A pure removal or a no-op reorder
// does not broaden the audience, so it carries no confirm flag.
export const addsGroupId = (saved, edit) => { const have = new Set(scopeIds(saved)); return scopeIds(edit).some((id) => !have.has(id)); };
export const bindingsOf = (body) => (body.feishu_bindings ?? []).filter((b) => b && typeof b.profile === "string");
export const previousOf = (body) => ({ general_enabled: body.general_enabled, general_attachments_enabled: body.general_attachments_enabled, feishu_profiles: bindingsOf(body).map((b) => b.profile), feishu_scopes: bindingsOf(body).map((b) => ({ profile: b.profile, scope: wireScope(b.scope) })) });
export const scopeEditsPutBody = (current, edits) => {
  const saved = new Map(bindingsOf(current).map((b) => [b.profile, b.scope]));
  const feishu_scopes = edits.map(([profile, scope]) => {
    const edit = { profile, scope: wireScope(scope) };
    if (addsGroupId(saved.get(profile), scope)) edit.confirm_group = true;
    return edit;
  });
  return { mem_epoch: current.mem_epoch, previous: previousOf(current), general_enabled: current.general_enabled, feishu_profiles: bindingsOf(current).map((b) => b.profile), feishu_scopes };
};
// Single-binding convenience over scopeEditsPutBody: the legacy scalar
// (`private_and_group` + one chat) or `private_only`.
export const scopePutBody = (current, profile, mode, chat) => scopeEditsPutBody(current, [[profile, mode === "private_only" ? { mode: "private_only" } : mode === MULTI_GROUP_MODE ? draftScope(chat) : { mode: "private_and_group", chat_id: chat }]]);
export const privatePutBody = (current, profile) => {
  const profiles = bindingsOf(current).map((b) => b.profile);
  return { mem_epoch: current.mem_epoch, previous: { general_enabled: current.general_enabled, general_attachments_enabled: current.general_attachments_enabled, feishu_profiles: profiles }, general_enabled: current.general_enabled, feishu_profiles: profiles.includes(profile) ? profiles : [...profiles, profile] };
};
export const startBody = (id, profile, ticket, memEpoch, scope) => ({ session_id: id, profile, ticket, mem_epoch: memEpoch, ...(scope ? { feishu_scope: wireScope(scope) } : {}) });
