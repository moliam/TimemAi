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
// - The initial private binding uses the ordinary settings PUT (no
//   `feishu_scopes` at all). The recovery Start carries exactly
//   {session_id, profile, ticket, mem_epoch[, feishu_scope]}.
export const wireScope = (scope) => (scope?.mode === "private_and_group" ? { mode: "private_and_group", chat_id: scope.chat_id } : { mode: "private_only" });
export const bindingsOf = (body) => (body.feishu_bindings ?? []).filter((b) => b && typeof b.profile === "string");
export const previousOf = (body) => ({ general_enabled: body.general_enabled, general_attachments_enabled: body.general_attachments_enabled, feishu_profiles: bindingsOf(body).map((b) => b.profile), feishu_scopes: bindingsOf(body).map((b) => ({ profile: b.profile, scope: wireScope(b.scope) })) });
export const scopePutBody = (current, profile, mode, chat) => {
  const edit = { profile, scope: mode === "private_only" ? { mode: "private_only" } : { mode: "private_and_group", chat_id: chat } };
  if (mode !== "private_only") edit.confirm_group = true;
  return { mem_epoch: current.mem_epoch, previous: previousOf(current), general_enabled: current.general_enabled, feishu_profiles: bindingsOf(current).map((b) => b.profile), feishu_scopes: [edit] };
};
export const privatePutBody = (current, profile) => {
  const profiles = bindingsOf(current).map((b) => b.profile);
  return { mem_epoch: current.mem_epoch, previous: { general_enabled: current.general_enabled, general_attachments_enabled: current.general_attachments_enabled, feishu_profiles: profiles }, general_enabled: current.general_enabled, feishu_profiles: profiles.includes(profile) ? profiles : [...profiles, profile] };
};
export const startBody = (id, profile, ticket, memEpoch, scope) => ({ session_id: id, profile, ticket, mem_epoch: memEpoch, ...(scope ? { feishu_scope: wireScope(scope) } : {}) });
