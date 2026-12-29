// Offline self-test of feishu_group_scope_smoke.mjs pure logic (same bodies as
// the driver): settled() rejects stale terminals, admission uses exact keys,
// and the revoked tool receipt is matched structurally, not on escaped JSON.
// Run: node <this file>.
// Offline self-test of the driver's pure logic: settled(), keyOfTag exact-key
// admission, revoked-receipt structured matching (incl. escaped-JSON pitfall).
import assert from "node:assert/strict";
// --- settled(): active→finished with same turn_id, both after `since`
const settledP = (inbox, since, SESSION) => {
  const active = new Set();
  for (const e of inbox.slice(since)) {
    if (e.session_id !== SESSION) continue;
    const p = e.type === "turn_projection" ? e.projection?.projection : null;
    const turnId = p?.token?.turn_id;
    if (p?.state === "active" && turnId) active.add(turnId);
    if (p?.state === "finished" && turnId && active.has(turnId)) return true;
    if (e.type === "turn_finished" && e.turn_id && active.has(e.turn_id)) return true;
  }
  return false;
};
const S = "sess";
const proj = (id, state) => ({ type: "turn_projection", session_id: S, projection: { revision: 1, projection: { state, token: { turn_id: id } } } });
const inbox = [proj("t1", "active"), proj("t1", "finished"), proj("t2", "active"), proj("t2", "finished")];
assert.equal(settledP(inbox, 0, S), true, "t1 active→finished");
assert.equal(settledP(inbox, 1, S), true, "t2 still gives true (t1 finished alone, then t2 active→finished)");
// stale terminal: finished of a Turn whose active was BEFORE `since` must not satisfy
const stale = [proj("t1", "active"), proj("t1", "finished"), proj("t3", "finished")];
assert.equal(settledP(stale, 1, S), false, "stale finished (active before since) rejected");
assert.equal(settledP([proj("t4", "finished")], 0, S), false, "finished without active rejected");
assert.equal(settledP([proj("t5", "active"), { type: "turn_finished", session_id: "other", turn_id: "t5" }], 0, S), false, "other session ignored");
assert.equal(settledP([proj("t5", "active"), { type: "turn_finished", session_id: S, turn_id: "t5" }], 0, S), true, "turn_finished for an active turn accepted");
// --- keyOfTag: exact-key admission from evidence rows (tags unique per message)
const rows = [{ event: "admitted", key: "req_aaaaaaaabbbbccccddddeeeeffff11112", tag: "w3-dm-plain" }, { event: "admitted", key: "req_bbbbbbbbccccddddeeeeffff00001111", tag: "w3-hold-dm" }];
const keyOfTag = (tag) => rows.find((r) => r.tag === tag)?.key ?? null;
assert.equal(keyOfTag("w3-hold-dm"), "req_bbbbbbbbccccddddeeeeffff00001111");
assert.equal(keyOfTag("w3-nope"), null);
// --- revoked receipt: structured content match vs JSON.stringify pitfall
const content = 'Action result: external_reply\n{"status":"unknown_request_id","closed":false}\n`recorded` only means ...';
const messages = [{ role: "tool", tool_call_id: "call_req_bbbbbbbbccccddddeeeeffff00001111_final", content }];
assert.ok(!JSON.stringify(messages).includes('"status":"unknown_request_id"'), "stringify path must NOT match (escaped) — proves the old matcher was wrong");
let hit = null;
for (const m of messages) {
  if (m?.role !== "tool" || typeof m.content !== "string") continue;
  const mt = /^call_(req_[0-9a-f]{32})_final$/.exec(String(m.tool_call_id ?? ""));
  if (mt && m.content.includes("Action result: external_reply") && m.content.includes("unknown_request_id")) hit = mt[1];
}
assert.equal(hit, "req_bbbbbbbbccccddddeeeeffff00001111", "structured matcher correlates to the exact key");
// negative: recorded status on a live key is not a revoked receipt
const live = [{ role: "tool", tool_call_id: "call_req_ccccccccddddeeeeffff000011112222_final", content: 'Action result: external_reply\n{"status":"recorded","closed":true}' }];
hit = null; for (const m of live) { const mt = /^call_(req_[0-9a-f]{32})_final$/.exec(String(m.tool_call_id ?? "")); if (mt && m.content.includes("Action result: external_reply") && m.content.includes("unknown_request_id")) hit = mt[1]; }
assert.equal(hit, null);
console.log("DRIVER LOGIC SELF-TEST PASS: settled stale-terminal rejection, exact-key admission, structured revoked receipt");

// --- model mock decision: a generic-terminal request is answered ONCE ---------
// Reproduces feature-v2 phase 3: the sentinel round still carries the already
// answered `w3-generic` key in the Agent's history; the mock must not hijack it.
const answered = new Set(["req_e39432f111111111111111111111111:generic", "req_e39432f111111111111111111111111:final"]); // the terminal is that request's answer
const tagOf = (id) => ({ req_e39432f111111111111111111111111: "w3-generic", req_4b5c276122222222222222222222222: "w3-sentinel" })[id] ?? null;
const decide = (keys) => {
  if (keys.some((id) => tagOf(id) === "w3-generic" && !answered.has(`${id}:generic`))) return "generic";
  const open = keys.filter((id) => !answered.has(`${id}:final`) && tagOf(id));
  return open.length ? `final:${tagOf(open[0])}` : "finish";
};
assert.equal(decide(["req_e39432f111111111111111111111111", "req_4b5c276122222222222222222222222"]), "final:w3-sentinel", "sentinel round must answer the sentinel, not re-fire the generic terminal");
assert.equal(decide(["req_e39432f111111111111111111111111"]), "finish", "nothing open → task_finished");
const unanswered = new Set(); const answered2 = unanswered;
// when the generic key is still unanswered it IS the generic round
{ const a = new Set(); const d = (keys) => keys.some((id) => tagOf(id) === "w3-generic" && !a.has(`${id}:generic`)) ? "generic" : "other"; assert.equal(d(["req_e39432f111111111111111111111111"]), "generic"); }
console.log("MODEL MOCK DECISION PASS: generic terminal fires once; later rounds answer their own open key");
