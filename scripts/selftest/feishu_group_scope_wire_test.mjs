// Offline self-test of the driver's wire bodies against the frozen Host contract
// (external_access.rs, W2 backend freeze): strict FeishuScope (deny_unknown_
// fields), complete ordered `previous.feishu_scopes` derived from the GET
// projection (never from top-level fields that do not exist), confirm_group
// only on a group edit, exact recovery Start fields, ordinary PUT for the
// initial private binding. Run: node <this file>.
import assert from "node:assert/strict";
import { MAX_GROUP_IDS, addsGroupId, draftScope, groupsScope, previousOf, sameAuthority, scopeEditsPutBody, scopeIds, scopePutBody, privatePutBody, startBody, wireScope } from "../feishu_group_scope_wire.mjs";

// Mirror of the frozen handler's accept rules (strict side).
const WIRE_SCOPE_KEYS = { private_only: ["mode"], private_and_group: ["mode", "chat_id"], private_and_groups: ["mode", "chat_ids"] };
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

// ---- 6. multi-group wire (frozen contract: feishu_multi_group_supported Hosts)
// A GET projection after a {A,B} save: Host-owned group_names map on the binding scope, IDs as the Host lists them.
const GET_MULTI = { mem_epoch: 9, general_enabled: false, general_attachments_enabled: false, feishu_profile: "smoke-profile", feishu_running: false,
  feishu_bindings: [{ profile: "smoke-profile", app_id: "cli_a", running: false, scope: { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"], group_names: { oc_group_b: "B", oc_group_a: "A" } }, error: null }],
  feishu_scopes_supported: true, feishu_multi_group_supported: true };
// 6a. wireScope: multi → sorted ASCII IDs, no names; order-invariant output
assert.deepEqual(wireScope(GET_MULTI.feishu_bindings[0].scope), { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, "multi wire scope: sorted IDs only");
assert.deepEqual(wireScope({ mode: "private_and_groups", chat_ids: ["oc_b", "oc_a"] }), { mode: "private_and_groups", chat_ids: ["oc_a", "oc_b"] }, "chat_ids sorted by ASCII");
assert.ok(!JSON.stringify(wireScope(GET_MULTI.feishu_bindings[0].scope)).includes("group_names"), "group_names never on the wire");
assert.deepEqual(wireScope({ mode: "private_and_group", chat_id: "oc_a", group_names: { oc_a: "X" } }), { mode: "private_and_group", chat_id: "oc_a" }, "legacy scalar keeps its shape and drops names");
// 6b. previous of a multi projection = complete ordered wire entries, names stripped
const prev = previousOf(GET_MULTI);
assert.deepEqual(prev.feishu_scopes, [{ profile: "smoke-profile", scope: { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] } }], "previous multi scope wire-only");
// 6c. private → {A,B}: adds IDs ⇒ confirm_group; sorted IDs; no names
const toMulti = scopePutBody(GET_PRIVATE, "smoke-profile", "private_and_groups", ["oc_group_b", "oc_group_a"]);
assertScopeEdit(toMulti.feishu_scopes[0], "private→multi edit");
assert.deepEqual(toMulti.feishu_scopes[0].scope, { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, "edit scope sorted");
assert.equal(toMulti.feishu_scopes[0].confirm_group, true, "adding IDs requires confirm_group");
assert.deepEqual(toMulti.previous.feishu_scopes, [{ profile: "smoke-profile", scope: { mode: "private_only" } }], "previous from GET (private)");
// 6d. {A,B} → {A}: narrowing ⇒ NO confirm_group
const narrowA = scopeEditsPutBody(GET_MULTI, [["smoke-profile", draftScope(["oc_group_a"])]]);
assertScopeEdit(narrowA.feishu_scopes[0], "multi→{A} edit"); assert.ok(!("confirm_group" in narrowA.feishu_scopes[0]), "narrowing carries no confirm_group");
assert.deepEqual(narrowA.feishu_scopes[0].scope, { mode: "private_and_group", chat_id: "oc_group_a" }, "one remaining ID is sent as the legacy scalar: the canonical form of one group (never a one-ID private_and_groups)");
// 6e. {A,B} → {B,C}: adds C (B kept, A dropped) ⇒ confirm_group (any added ID broadens the audience)
const swap = scopeEditsPutBody(GET_MULTI, [["smoke-profile", groupsScope(["oc_group_c", "oc_group_b"])]]);
assert.equal(swap.feishu_scopes[0].confirm_group, true, "adding C requires confirm_group even though A is dropped");
assert.deepEqual(swap.feishu_scopes[0].scope.chat_ids, ["oc_group_b", "oc_group_c"], "sorted after swap");
// 6f. {A,B} → {A} as the legacy scalar shape: same authority? No — the Host's canonical form of one ID is the scalar, so {A} multi and scalar A are the same audience.
assert.equal(sameAuthority({ mode: "private_and_groups", chat_ids: ["oc_group_a"] }, { mode: "private_and_group", chat_id: "oc_group_a" }), false, "driver compares by wire mode: a one-ID multi draft and the scalar are different wire shapes (the Host decides canonical form; the driver never relies on this equivalence)");
assert.equal(sameAuthority({ mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, { mode: "private_and_groups", chat_ids: ["oc_group_b", "oc_group_a"], group_names: { oc_group_a: "A" } }), true, "order and names are not authority");
assert.equal(sameAuthority({ mode: "private_and_group", chat_id: "oc_group_a" }, { mode: "private_and_group", chat_id: "oc_group_b" }), false, "different single ID is a change");
// 6g. pure reorder {A,B}→{B,A} adds nothing ⇒ no confirm (and the UI never sends it: sameAuthority)
assert.equal(addsGroupId(GET_MULTI.feishu_bindings[0].scope, groupsScope(["oc_group_b", "oc_group_a"])), false, "reorder adds no ID");
// 6h. Start carries the exact canonical multi scope, no names
const sm = startBody("sess", "smoke-profile", "ticket", 9, GET_MULTI.feishu_bindings[0].scope);
assert.deepEqual(Object.keys(sm).sort(), ["feishu_scope", "mem_epoch", "profile", "session_id", "ticket"], "Start keys (multi)");
assert.deepEqual(sm.feishu_scope, { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, "Start multi scope sorted, no names");
// 6i. limits the driver may exercise: 200 IDs is the maximum, 201 is feishu_group_limit; scopeIds reads both shapes
assert.equal(MAX_GROUP_IDS, 200, "contract: max 200 selected per binding");
const many = Array.from({ length: MAX_GROUP_IDS }, (_, i) => `oc_limit_${String(i).padStart(3, "0")}`);
assert.deepEqual(scopeIds(groupsScope(many)).length, MAX_GROUP_IDS, "200 IDs accepted by the builder");
assert.deepEqual(scopeIds({ mode: "private_and_group", chat_id: "oc_x" }), ["oc_x"], "scopeIds scalar");
assert.deepEqual(scopeIds({ mode: "private_only" }), [], "scopeIds private");
console.log("SAMPLE scope PUT private→multi:", JSON.stringify(toMulti));
console.log("SAMPLE scope PUT multi→{A} (narrowing):", JSON.stringify(narrowA));
console.log("SAMPLE recovery Start (multi):", JSON.stringify(sm));
console.log("WIRE ENVELOPE SELF-TEST PASS: strict scopes (scalar + multi), ordered previous from GET bindings, confirm only on added IDs, exact Start, limits");
