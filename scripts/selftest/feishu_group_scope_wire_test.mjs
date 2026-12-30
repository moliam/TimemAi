// Offline self-test of the driver's wire bodies against the frozen Host contract
// (external_access.rs, W2 backend freeze): strict FeishuScope (deny_unknown_
// fields), complete ordered `previous.feishu_scopes` derived from the GET
// projection (never from top-level fields that do not exist), confirm_group
// only on a group edit, exact recovery Start fields, ordinary PUT for the
// initial private binding. Run: node <this file>.
import assert from "node:assert/strict";
import { MAX_CONNECT_TARGETS, MAX_GROUP_IDS, addsGroupId, connectFlagWithoutBindings, connectPutBody, connectTargets, displayedAppIds, draftScope, expectedAppIds, groupsScope, previousOf, sameAuthority, scopeEditsPutBody, scopeIds, scopePutBody, privatePutBody, startBody, wireScope } from "../feishu_group_scope_wire.mjs";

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
// ---- 7. save-and-connect (frozen contract: feishu_save_and_connect_supported Hosts)
// A real-shaped GET after a legacy private save + Connect, with the local
// profile list the panel renders (name + app_id) — the client's displayed
// identity, the only source the echo may come from.
const GET_RUNNING = { mem_epoch: 11, general_enabled: false, general_attachments_enabled: false, feishu_profile: "smoke-profile", feishu_running: true,
  feishu_bindings: [{ profile: "smoke-profile", app_id: "cli_smoke", running: true, scope: { mode: "private_only" }, error: null }],
  profiles: [{ name: "smoke-profile", app_id: "cli_smoke", ready: true, token_status: "valid" }, { name: "w3-second", app_id: "cli_second", ready: true, token_status: "valid" }],
  feishu_scopes_supported: true, feishu_multi_group_supported: true, feishu_save_and_connect_supported: true };
const PUT_KEYS_LEGACY = ["feishu_profiles", "general_enabled", "mem_epoch", "previous"];
const PUT_KEYS_CONNECT = [...PUT_KEYS_LEGACY, "expected_app_ids", "save_and_connect"].sort();
const assertConnectPut = (body, what) => {
  assert.deepEqual(Object.keys(body).sort(), PUT_KEYS_CONNECT, `${what}: save-and-connect PUT keys (no feishu_scopes when there is no scope edit)`);
  assert.equal(body.save_and_connect, true, `${what}: the opt-in flag`);
};
// 7a. displayedAppIds: both sources, saved binding wins for a name in both (same ID here), never a name-only entry
const shown = displayedAppIds(GET_RUNNING);
assert.equal(shown.get("smoke-profile"), "cli_smoke", "saved binding App ID is displayed for an existing binding");
assert.equal(shown.get("w3-second"), "cli_second", "local profile App ID is displayed for a new binding");
assert.equal(displayedAppIds({ feishu_bindings: [{ profile: "x" }], profiles: [{ name: "y" }] }).size, 0, "an entry without an App ID is not a displayed identity");
// 7b. connectTargets: newly added only; an unchanged kept binding is NOT a target
assert.deepEqual(connectTargets(GET_RUNNING, ["smoke-profile", "w3-second"]), ["w3-second"], "newly added profile is the only start target");
assert.deepEqual(connectTargets(GET_RUNNING, ["smoke-profile"]), [], "the same list again names no target: nothing is started");
assert.deepEqual(connectTargets(GET_RUNNING, ["w3-second"]), ["w3-second"], "remove-only + add: the removed one is not a target (it is revoked)");
// 7c. positive new bot: profiles list + flag + identity echo for the new target ONLY; the sibling needs no entry
const addNew = connectPutBody(GET_RUNNING, ["smoke-profile", "w3-second"]);
assertConnectPut(addNew, "new bot");
assert.deepEqual(addNew.feishu_profiles, ["smoke-profile", "w3-second"], "complete ordered list");
assert.deepEqual(addNew.previous.feishu_profiles, ["smoke-profile"], "previous = saved list");
assert.deepEqual(addNew.expected_app_ids, { "w3-second": "cli_second" }, "echo exactly the start target's displayed App ID, never the sibling");
assert.ok(!("feishu_scopes" in addNew) && !("feishu_scopes" in addNew.previous), "a list-only PUT carries no scope fields (legacy ordinary PUT shape + flag + echo)");
console.log("SAMPLE save-and-connect PUT (new bot):", JSON.stringify(addNew));
// 7d. scope-changed existing target: echo the SAVED binding's App ID; the confirm flag stays on the group edit
const expandC = connectPutBody(GET_RUNNING, ["smoke-profile"], [["smoke-profile", draftScope(["oc_group_a"])]]);
assert.deepEqual(Object.keys(expandC).sort(), [...PUT_KEYS_CONNECT, "feishu_scopes"].sort(), "scope edit keys");
assert.deepEqual(expandC.expected_app_ids, { "smoke-profile": "cli_smoke" }, "existing changed target echoes its displayed (saved) App ID");
assert.equal(expandC.feishu_scopes[0].confirm_group, true, "group consent stays in the same PUT");
assertScopeEdit(expandC.feishu_scopes[0], "connect edit");
console.log("SAMPLE save-and-connect PUT (scope changed):", JSON.stringify(expandC));
// 7e. new bot + group selection in ONE PUT (direct new-bot setup): two identities when both are targets
const both = connectPutBody(GET_RUNNING, ["smoke-profile", "w3-second"], [["w3-second", draftScope(["oc_group_a"])]]);
assert.deepEqual(connectTargets(GET_RUNNING, ["smoke-profile", "w3-second"], [["w3-second", draftScope(["oc_group_a"])]]), ["w3-second"], "an unsaved profile's scope edit is a new binding, named once");
assert.deepEqual(both.expected_app_ids, { "w3-second": "cli_second" }, "echo for the new target (its displayed local-profile App ID)");
assert.deepEqual(both.feishu_scopes, [{ profile: "w3-second", scope: { mode: "private_and_group", chat_id: "oc_group_a" }, confirm_group: true }], "new binding's group selection with consent");
// 7f. pure narrowing is a scope change ⇒ a target ⇒ echo; reordering is not a change ⇒ no target
const GET_MULTI_RUNNING = { ...GET_RUNNING, feishu_bindings: [{ profile: "smoke-profile", app_id: "cli_smoke", running: true, scope: { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"], group_names: { oc_group_a: "A", oc_group_b: "B" } }, error: null }] };
assert.deepEqual(connectTargets(GET_MULTI_RUNNING, ["smoke-profile"], [["smoke-profile", draftScope(["oc_group_a"])]]), ["smoke-profile"], "narrowing changes the audience ⇒ start target");
assert.deepEqual(connectTargets(GET_MULTI_RUNNING, ["smoke-profile"], [["smoke-profile", groupsScope(["oc_group_b", "oc_group_a"])]]), [], "a pure reorder is no change ⇒ not a target (the UI never sends it)");
// 7g. no displayed ID for a target ⇒ no echo field at all (the Host refuses feishu_app_id_expected; the driver never invents one)
const blind = connectPutBody({ ...GET_RUNNING, profiles: [] }, ["smoke-profile", "w3-second"]);
assert.ok(!("expected_app_ids" in blind), "a target without a displayed App ID produces no echo (never a guessed ID)");
assert.equal(expectedAppIds({ profiles: [] }, ["w3-second"]), null, "expectedAppIds reports the gap instead of guessing");
assert.equal(expectedAppIds(GET_RUNNING, []), undefined, "no target ⇒ no echo (the field is for every target)");
const sameAgain = connectPutBody(GET_RUNNING, ["smoke-profile"]);
assert.ok(!("expected_app_ids" in sameAgain) && !("feishu_scopes" in sameAgain), "the saved list again + flag: no echo field, no scope field (nothing to start, nothing to pin)");
// 7h. the two refusals the driver must be able to produce: flag without binding content; more than four targets
const flagOnly = connectFlagWithoutBindings(GET_RUNNING);
assert.deepEqual(Object.keys(flagOnly).sort(), ["general_enabled", "mem_epoch", "previous", "save_and_connect"], "a general-flags-only PUT with the flag");
assert.ok(!("feishu_profiles" in flagOnly) && !("feishu_scopes" in flagOnly), "names no binding: the Host answers save_and_connect_without_bindings");
assert.equal(MAX_CONNECT_TARGETS, 4, "contract: at most four start targets per PUT (feishu_connect_limit above)");
const five = ["p1", "p2", "p3", "p4", "p5"].map((n) => ({ name: n, app_id: `cli_${n}` }));
const GET_FIVE = { ...GET_RUNNING, profiles: [...GET_RUNNING.profiles, ...five] };
assert.deepEqual(connectTargets(GET_FIVE, ["smoke-profile", ...five.map((p) => p.name)]), five.map((p) => p.name), "five new profiles are five start targets");
assert.deepEqual(expectedAppIds(GET_FIVE, five.map((p) => p.name)), Object.fromEntries(five.map((p) => [p.name, p.app_id])), "the driver can echo all five (the Host refuses the count before persist)");
// 7i. a stale tab's echo: the tab displays App A for a saved binding; the Host compares against what it is about to persist
//     (the saved row). The driver echoes what it saw — it never refreshes the ID behind the user's back.
const staleView = JSON.parse(JSON.stringify(GET_RUNNING)); staleView.feishu_bindings[0].app_id = "cli_OLD";
assert.deepEqual(connectPutBody(staleView, ["smoke-profile"], [["smoke-profile", draftScope(["oc_group_a"])]]).expected_app_ids, { "smoke-profile": "cli_OLD" }, "the echo is the displayed ID, exactly (the Host answers feishu_profile_mismatch on drift)");
// 7j. the legacy bodies never carry the flag or the echo (byte-for-byte legacy save)
for (const legacy of [privatePutBody(GET_RUNNING, "smoke-profile"), scopePutBody(GET_RUNNING, "smoke-profile", "private_only"), scopeEditsPutBody(GET_MULTI_RUNNING, [["smoke-profile", draftScope(["oc_group_a"])]])]) {
  assert.ok(!("save_and_connect" in legacy) && !("expected_app_ids" in legacy), "legacy PUT carries neither the flag nor an echo");
}
console.log("WIRE ENVELOPE SELF-TEST PASS: strict scopes (scalar + multi), ordered previous from GET bindings, confirm only on added IDs, exact Start, limits; save-and-connect: flag + identity echo for exactly the start targets (new and scope-changed), no echo without a displayed ID, five targets derivable, legacy bodies untouched");
