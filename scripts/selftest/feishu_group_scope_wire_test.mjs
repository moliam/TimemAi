// Offline self-test of the driver's wire bodies against the frozen Host contract
// (external_access.rs, W2 backend freeze): strict FeishuScope (deny_unknown_
// fields), complete ordered `previous.feishu_scopes` derived from the GET
// projection (never from top-level fields that do not exist), confirm_group
// only on a group edit, exact recovery Start fields, ordinary PUT for the
// initial private binding. Run: node <this file>.
import assert from "node:assert/strict";
import { privatePutBody, scopePutBody, startBody, wireScope } from "../feishu_group_scope_wire.mjs";

// Mirror of the frozen handler's accept rules (strict side).
const WIRE_SCOPE_KEYS = { private_only: ["mode"], private_and_group: ["mode", "chat_id"] };
const assertStrictScope = (scope, what) => {
  assert.deepEqual(Object.keys(scope).sort(), [...WIRE_SCOPE_KEYS[scope.mode]].sort(), `${what}: strict FeishuScope keys (${scope.mode})`);
};
const assertScopeEdit = (edit, what) => {
  const expected = ["profile", "scope", ...("confirm_group" in edit ? ["confirm_group"] : [])].sort();
  assert.deepEqual(Object.keys(edit).sort(), expected, `${what}: ScopeEdit keys`);
  assertStrictScope(edit.scope, what);
};
// A real-shaped GET projection after a combined save (Host-owned group_name on the binding scope).
const GET_COMBINED = { mem_epoch: 7, general_enabled: false, general_attachments_enabled: true, feishu_profile: "smoke-profile", feishu_running: false,
  feishu_bindings: [{ profile: "smoke-profile", app_id: "cli_a", running: false, scope: { mode: "private_and_group", chat_id: "oc_group_a", group_name: "A" }, error: null }], feishu_scopes_supported: true };
const GET_PRIVATE = { mem_epoch: 8, general_enabled: false, general_attachments_enabled: true, feishu_profile: "smoke-profile", feishu_running: true,
  feishu_bindings: [{ profile: "smoke-profile", app_id: "cli_a", running: true, scope: { mode: "private_only" }, error: null }], feishu_scopes_supported: true };
const GET_NONE = { mem_epoch: 1, general_enabled: false, general_attachments_enabled: true, feishu_profile: null, feishu_running: false, feishu_bindings: [], feishu_scopes_supported: true };

// 1. initial private binding: ordinary PUT, no feishu_scopes anywhere
const priv = privatePutBody(GET_NONE, "smoke-profile");
assert.deepEqual(Object.keys(priv).sort(), ["feishu_profiles", "general_enabled", "mem_epoch", "previous"], "ordinary PUT keys");
assert.ok(!("feishu_scopes" in priv) && !("feishu_scopes" in priv.previous), "ordinary PUT carries no scope fields");
assert.deepEqual(priv.feishu_profiles, ["smoke-profile"]); assert.deepEqual(priv.previous.feishu_profiles, [], "previous profiles = saved (empty)");

// 2. private → combined (expansion): previous = the GET binding's wire scope; command confirms the group; no group_name anywhere
const expand = scopePutBody(GET_PRIVATE, "smoke-profile", "private_and_group", "oc_group_a");
assert.deepEqual(expand.previous.feishu_scopes, [{ profile: "smoke-profile", scope: { mode: "private_only" } }], "previous scopes from GET bindings");
assert.equal(expand.mem_epoch, 8); assert.equal(expand.general_enabled, false);
assertScopeEdit(expand.feishu_scopes[0], "expand edit"); assert.equal(expand.feishu_scopes[0].confirm_group, true);
assert.ok(!JSON.stringify(expand).includes("group_name"), "group_name never on the wire");
console.log("SAMPLE scope PUT private→combined:", JSON.stringify(expand));

// 3. combined → private (narrowing): previous scope carries chat_id but NOT the Host-owned group_name; no confirm on a private edit
const narrow = scopePutBody(GET_COMBINED, "smoke-profile", "private_only");
assert.deepEqual(narrow.previous.feishu_scopes, [{ profile: "smoke-profile", scope: { mode: "private_and_group", chat_id: "oc_group_a" } }], "previous scope is wire-only");
assertScopeEdit(narrow.feishu_scopes[0], "narrow edit"); assert.ok(!("confirm_group" in narrow.feishu_scopes[0]), "no confirm_group on a private edit");
assert.ok(!JSON.stringify(narrow).includes("group_name"), "no group_name on narrowing");
console.log("SAMPLE scope PUT combined→private:", JSON.stringify(narrow));

// 4. recovery Start: exact fields; feishu_scope only when given; strict scope
const s1 = startBody("sess", "smoke-profile", "ticket", 8, { mode: "private_and_group", chat_id: "oc_group_a" });
assert.deepEqual(Object.keys(s1).sort(), ["feishu_scope", "mem_epoch", "profile", "session_id", "ticket"], "Start keys with scope"); assertStrictScope(s1.feishu_scope, "Start");
const s0 = startBody("sess", "smoke-profile", "ticket", 8, undefined);
assert.deepEqual(Object.keys(s0).sort(), ["mem_epoch", "profile", "session_id", "ticket"], "Start keys without scope");
console.log("SAMPLE recovery Start (combined):", JSON.stringify(startBody("<session>", "smoke-profile", "<ticket>", 8, { mode: "private_and_group", chat_id: "oc_group_a" })));

// 5. wireScope strips unknown keys (a projection with group_name → wire without)
assert.deepEqual(wireScope(GET_COMBINED.feishu_bindings[0].scope), { mode: "private_and_group", chat_id: "oc_group_a" });
assert.deepEqual(wireScope(undefined), { mode: "private_only" });
console.log("WIRE ENVELOPE SELF-TEST PASS: strict scopes, ordered previous from GET bindings, confirm only on group edits, exact Start");
