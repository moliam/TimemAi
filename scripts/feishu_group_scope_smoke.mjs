// Standalone acceptance driver for the managed Feishu *group scope* feature.
// Node >= 22. From any directory, never inside the source tree:
//   node scripts/feishu_group_scope_smoke.mjs /abs/copied/timem /abs/evidence.jsonl [port]
// Real installed-style binary in a fresh space, a faithful fake `lark-cli`
// (scripts/agent_api_smoke_lark_mock.py copied onto PATH), a loopback model
// provider, real settings/Connect HTTP and real event handling. No cloud calls.
// Stable outcomes are asserted, never a particular ordering or wall-clock gap.
// The group-scope feature is REQUIRED: the driver fails when the Host does not
// advertise feishu_scopes_supported, unless W3_FEISHU_DRIVER_ALLOW_BASELINE=1
// selects the legacy baseline plumbing mode explicitly (phases 2-4 reported
// "unsupported on base" instead of failing).
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { once } from "node:events";
import { appendFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { privatePutBody, scopePutBody, startBody, wireScope } from "./feishu_group_scope_wire.mjs";

const binary = resolve(process.argv[2]);
const evidencePath = resolve(process.argv[3]);
const PORT = Number(process.argv[4] ?? 19065);
assert.ok(Number.isInteger(PORT) && PORT >= 12345 && PORT <= 23456, `port ${PORT} outside 12345..=23456`);
const here = dirname(fileURLToPath(import.meta.url));
const larkMock = join(here, "agent_api_smoke_lark_mock.py");
const base = `http://127.0.0.1:${PORT}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const evidence = [];
let phase = "startup";
const record = (event, fields = {}) => {
  const line = JSON.stringify({ phase, event, ...fields });
  assert.ok(Buffer.byteLength(line) < 8192);
  evidence.push(line);
};
const flush = async () => { if (evidence.length) { await appendFile(evidencePath, `${evidence.join("\n")}\n`); evidence.length = 0; } };
await writeFile(evidencePath, "", { flag: "wx", mode: 0o600 });

// ---------------------------------------------------------------- model provider
// Every admitted external request reaches the model as
// `EXTERNAL_REQUEST_WHILE_WORKING request_id=req_…` with its text. The driver
// holds or releases individual keys and answers each with its own keyed
// `external_reply` carrying text that appears in no other message, then ends
// the Turn with `task_finished`.
const model = createServer(async (req, res) => {
  let body = ""; for await (const chunk of req) body += chunk;
  let parsed;
  try { parsed = JSON.parse(body); } catch (e) {
    record("model_parse_error", { head: body.slice(0, 120) }); await flush();
    res.writeHead(400, { "Content-Type": "application/json" }); res.end(JSON.stringify({ error: { message: `bad json: ${e.message}` } })); return;
  }
  const sse = (delta, finish = "stop") => { res.write(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`); res.end(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: finish }] })}\n\ndata: [DONE]\n\n`); };
  if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
  if (!parsed.tools?.some((t) => t.function?.name === "task_finished")) {
    return sse({ content: "<ASSISTANT><final_answer>GENERIC_FINAL_MUST_NOT_LEAK</final_answer></ASSISTANT>" });
  }
  const frames = JSON.stringify(parsed.messages);
  const keys = [...new Set(Array.from(frames.matchAll(/EXTERNAL_REQUEST_WHILE_WORKING request_id=(req_[0-9a-f]{32})/g), (m) => m[1]))];
  const keyText = (id) => (frames.split(`request_id=${id}`)[1] ?? "").split("EXTERNAL_REQUEST_WHILE_WORKING")[0];
  const tagOf = (id) => keyText(id).match(/w3-(dm-plain|hold-dm|hold-after|comb-dm|group-a|thread|group-b|stranger|noment|nomention-false|cmd-status|live-group|live-after|sentinel|live-sentinel|generic)\b/)?.[0] ?? null;
  // Admission is observed from the model's own input, never from what the
  // mock chooses to answer.
  for (const id of keys) if (!modelSaw.has(id)) { modelSaw.add(id); admittedKeys.set(tagOf(id), id); record("admitted", { key: id.slice(0, 12), tag: tagOf(id) }); }
  // Structured, key-correlated revoked receipt: the native protocol returns
  // tool results as {role:"tool", tool_call_id, content}. The mock's final
  // attempt on a held key carries tool call id `call_<key>_final`; when Core
  // refuses it on a pruned (revoked) key the content is
  // `Action result: external_reply\n{"status":"unknown_request_id",…}`.
  // Match on the parsed content string (never on JSON.stringify(messages),
  // where the embedded quotes are escaped), and record the key it belongs to.
  for (const m of parsed.messages ?? []) {
    if (m?.role !== "tool" || typeof m.content !== "string") continue;
    const mt = /^call_(req_[0-9a-f]{32})_final$/.exec(String(m.tool_call_id ?? ""));
    if (mt && m.content.includes("Action result: external_reply") && m.content.includes("unknown_request_id")) {
      if (!revokedKeys.has(mt[1])) { revokedKeys.set(mt[1], tagOf(mt[1])); answered.add(`${mt[1]}:final`); record("revoked_receipt", { key: mt[1].slice(0, 12), tag: tagOf(mt[1]) }); }
    }
  }
  record("model_round", { keys: keys.map((k) => [k.slice(0, 12), tagOf(k)]) });
  await flush();
  const rounds = (id) => roundCount.get(id) ?? 0; const bump = (id) => roundCount.set(id, rounds(id) + 1);
  // The Turn's model loop is serial: a response that never returns blocks the
  // next request. A "held" key therefore gets a progress reply (the Turn goes
  // on) and the gate holds exactly one SUBSEQUENT response instead.
  const heldNow = keys.find((id) => { const g = holds.get(tagOf(id)); return g && !g.used && !g.released; });
  if (heldNow) {
    const g = holds.get(tagOf(heldNow)); g.used = true; bump(heldNow); answered.add(`${heldNow}:progress`);
    record("held", { key: heldNow.slice(0, 12), tag: tagOf(heldNow), note: "progress sent; next response is held" });
    await flush();
    return sse({ tool_calls: [{ index: 0, id: `call_${heldNow}_progress`, type: "function", function: { name: "external_reply",
      arguments: JSON.stringify({ request_id: heldNow, reply: `RECEIPT[${tagOf(heldNow)}]`, final: false }) } }] }, "tool_call");
  }
  const gateNow = [...holds.values()].find((g) => g.used && !g.released);
  if (gateNow) { record("gate", { note: "subsequent response held until release" }); await flush(); await gateNow.promise; }
  // Generic terminal case: the model ends the Turn with task_finished only.
  // Only while that generic request is still unanswered: its key stays in
  // every later frame of the Agent's history, so a later round (e.g. the
  // phase-3 sentinel) must not be hijacked into another task_finished.
  if (keys.some((id) => tagOf(id) === "w3-generic" && !answered.has(`${id}:generic`))) {
    // The terminal IS that request's answer: mark it final too, so no later
    // round ever sends an external_reply for the generic message.
    keys.filter((id) => tagOf(id) === "w3-generic" && !answered.has(`${id}:generic`)).forEach((id) => { answered.add(`${id}:generic`); answered.add(`${id}:final`); });
    genericSent = true; record("generic_sent_by_model", { summary: GENERIC });
    return sse({ tool_calls: [{ index: 0, id: "call_generic_finish", type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: GENERIC }) } }] }, "tool_call");
  }
  const open = keys.filter((id) => !answered.has(`${id}:final`) && tagOf(id));
  if (open.length) {
    const id = open[0]; const tag = tagOf(id);
    answered.add(`${id}:final`); bump(id);
    return sse({ tool_calls: [{ index: 0, id: `call_${id}_final`, type: "function", function: { name: "external_reply",
      arguments: JSON.stringify({ request_id: id, reply: `REPLY[${tag}]`, final: true }) } }] }, "tool_call");
  }
  return sse({ tool_calls: [{ index: 0, id: "call_finish", type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: "done" }) } }] }, "tool_call");
});
await new Promise((r) => model.listen(0, "127.0.0.1", r));
const modelPort = model.address().port;
const holds = new Map(); const answered = new Set(); const modelSaw = new Set(); const roundCount = new Map();
const revokedKeys = new Map(); // full request key → tag (compared in memory; evidence keeps 12-char prefixes)
const admittedKeys = new Map(); // tag → full request key (first model admission)
let genericSent = false; const GENERIC = "GENERIC_TERMINAL_w3_MUST_NOT_REACH_FEISHU";
const hold = (tag) => { let release; const promise = new Promise((r) => { release = r; }); holds.set(tag, { promise, release, released: false, used: false }); return () => { holds.get(tag).released = true; release(); }; };
const admittedRows = async () => (await readFile(evidencePath, "utf8")).split("\n").filter((l) => l.includes('"event":"admitted"')).map((l) => JSON.parse(l));
const admittedTags = async () => (await admittedRows()).map((r) => r.tag);
// Exact-key evidence: a tag is unique to one injected message, so the first
// model-admitted row carrying it names that message's request key; every
// later check about that message uses the key, never the tag alone.
// Full ids live in memory (shared with the model handler); the evidence file
// only ever shows 12-char prefixes. Correlations compare the FULL ids.
const keyOfTag = (tag) => admittedKeys.get(tag) ?? null;
const admitted = async (tag) => { const k = await waitFor(() => keyOfTag(tag), `${tag} admitted (seen in model input)`); return k; };
const revokedFor = (key) => revokedKeys.has(key);
// The Host's authoritative Turn terminal for this Agent, never a wall clock
// and never a stale terminal: a Turn that became `active` AFTER `since` and
// then `finished`, with the same turn_id (the WebUI's own signal). A finished
// projection for a Turn that was already running before `since` does not
// satisfy the barrier.
let inboxRef = [];
const mark = () => inboxRef.length;
const settled = (since) => waitFor(() => {
  const active = new Set();
  for (const e of inboxRef.slice(since)) {
    if (e.session_id !== SESSION) continue;
    const p = e.type === "turn_projection" ? e.projection?.projection : null;
    const turnId = p?.token?.turn_id;
    if (p?.state === "active" && turnId) active.add(turnId);
    if (p?.state === "finished" && turnId && active.has(turnId)) return true;
    // `turn_finished` is accepted only when it names a Turn seen active.
    if (e.type === "turn_finished" && e.turn_id && active.has(e.turn_id)) return true;
  }
  return false;
}, "Turn terminal projection (active→finished since mark)", 30000);

// ---------------------------------------------------------------- host + fake lark-cli
const mem = await mkdtemp(join(tmpdir(), "timem-feishu-group-"));
assert.ok(!mem.startsWith(here), "fresh space must be outside the source tree");
await mkdir(join(mem, "bin"), { recursive: true });
await writeFile(join(mem, "bin", "lark-cli"), readFileSync(larkMock), { mode: 0o700 });
const repliesPath = join(mem, "managed-replies.ndjson");
const liveEvents = join(mem, "live-events.ndjson");
const groupList = join(mem, "groups.json");
await writeFile(liveEvents, "");
const GROUPS = [{ chat_id: "oc_group_a", name: "A", chat_mode: "group" }, { chat_id: "oc_group_b", name: "B", chat_mode: "group" }, { chat_id: "oc_topic", name: "T", chat_mode: "topic" }];
await writeFile(groupList, JSON.stringify(GROUPS));
const env = { PATH: `${join(mem, "bin")}:/usr/bin:/bin`, HOME: mem, USERPROFILE: mem, XDG_RUNTIME_DIR: mem, TMPDIR: mem,
  LARK_MOCK_REPLIES: repliesPath, LARK_MOCK_MANAGED_STOP: `${repliesPath}.stop`, LARK_MOCK_MANAGED_EVENTS_LIVE: liveEvents, LARK_MOCK_GROUP_LIST: groupList,
  TIMEM_NO_INDEPENDENT_SCOPE: "1", TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native",
  TIMEM_BASE_URL: `http://127.0.0.1:${modelPort}/v1`, TIMEM_MODEL: "w3-feishu-group", TIMEM_WORK_INSTRUCTIONS: "off", TIMEM_FEISHU_CLI_PATH: join(mem, "bin", "lark-cli") };
const host = spawn(binary, ["--no-open", "--space", mem, "--port", String(PORT)], { cwd: mem, env, stdio: ["ignore", "pipe", "pipe"] });
let logs = ""; for (const s of [host.stdout, host.stderr]) s.on("data", (c) => { logs = (logs + c).slice(-80000); });
const closed = new Promise((r) => host.once("close", r));
const tail = () => logs.split("\n").filter((l) => !/resource_caps|config_error|scope_isolation/.test(l)).slice(-8).join("\n");
let ws; const inbox = []; let SESSION = null;
const waitFor = async (check, what, ms = 30000) => { const end = Date.now() + ms; let last; while (Date.now() < end) { try { const v = await check(); if (v) return v; } catch (e) { last = e; } await sleep(100); } throw new Error(`timeout: ${what}\n${tail()}\n${last ?? ""}`); };
const stop = async () => { try { ws?.close(); } catch {} host.kill("SIGTERM"); const k = setTimeout(() => host.kill("SIGKILL"), 5000); await closed; clearTimeout(k); model.close(); await rm(mem, { recursive: true, force: true }); };

const api = async (path, init = {}) => { const r = await fetch(`${base}${path}`, { signal: AbortSignal.timeout(15000), ...init, headers: { "content-type": "application/json", ...(init.headers ?? {}) } }); return { status: r.status, body: r.headers.get("content-type")?.includes("json") ? await r.json() : await r.text() }; };
const settingsPath = (id) => `/api/external-access/${id}`;
const settings = (id) => api(settingsPath(id));
// Like the WebUI: the recovery claim carries the page origin (CSRF check).
const claim = (body = {}) => api("/api/external-access-recovery", { method: "POST", headers: { origin: base }, body: JSON.stringify(body) });
const readReplies = () => existsSync(repliesPath) ? readFileSync(repliesPath, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : [];
const readReactions = () => existsSync(`${repliesPath}.reactions`) ? readFileSync(`${repliesPath}.reactions`, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : [];
const event = (fields) => appendFile(liveEvents, `${JSON.stringify({ type: "im.message.receive_v1", message_type: "text", sender_type: "user", ...fields })}\n`);
// Before every Connect (a fresh mock consumer): remove the previous
// consumer's readiness marker so the barrier cannot be satisfied by old
// state. The stream position is the mock's own durable `<live>.offset`
// (persisted after every emitted batch), so a fresh consumer resumes exactly
// where the previous one stopped: consumed events are never replayed, and
// events appended between consumers are still delivered.
const armFreshConsumer = async () => { await rm(`${repliesPath}.listener`, { force: true }); };
const OWNER = "ou_owner", BOT = "ou_bot";
// The flattened mention lark-cli emits; the official renderer may print `@Fixture Bot`.
const mention = () => [{ id: BOT, key: "@_user_1", name: "Fixture Bot" }];
const pid0 = host.pid;

const scopePut = async (id, current, mode, chat) => { const body = scopePutBody(current, "smoke-profile", mode, chat); record("scope_put_command", { body }); return api(settingsPath(id), { method: "PUT", body: JSON.stringify(body) }); };
// The initial private binding goes through the ordinary settings PUT (the
// legacy, W2-tested path): profiles list only, no `feishu_scopes` at all.
const privatePut = async (id, current) => api(settingsPath(id), { method: "PUT", body: JSON.stringify(privatePutBody(current, "smoke-profile")) });
async function connect(id, scopeForStart) {
  await armFreshConsumer();
  const offer = await claim(); const { items, ticket, mem_epoch } = offer.body;
  const item = items?.find((i) => i.session_id === id && i.profile === "smoke-profile" && i.feishu);
  assert(offer.status === 200 && ticket && item, `saved binding offered: ${offer.status} ${JSON.stringify(offer.body).slice(0, 300)}`);
  record("claim_item", { scope: item.scope ?? null });
  const start = await claim(startBody(id, "smoke-profile", ticket, mem_epoch, scopeForStart));
  record("start_command", { body: startBody(id, "REDACTED-SESSION", "REDACTED-TICKET", mem_epoch, scopeForStart) });
  const body = start.body;
  assert(start.status === 200 && body.feishu_running === true, `connect: ${start.status} ${JSON.stringify(body).slice(0, 300)}`);
  await waitFor(() => existsSync(`${repliesPath}.listener`), "listener ready");
}

const summary = {};
try {
  await waitFor(async () => (await fetch(`${base}/api/health`)).ok, "host did not start");
  ws = new WebSocket(`ws://127.0.0.1:${PORT}/ws`);
  ws.addEventListener("message", async ({ data }) => {
    const buf = Buffer.from(typeof data === "string" ? data : await data.arrayBuffer());
    const text = buf.subarray(0, 4).toString("latin1") === "GZ1\n" ? Buffer.from(await new Response(new Blob([buf.subarray(4)]).stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer()).toString("utf8") : buf.toString("utf8");
    const e = JSON.parse(text); inbox.push(e.type === "semantic_event" ? e.event : e);
  });
  await new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", rej, { once: true }); });
  inboxRef = inbox;
  await waitFor(() => inbox.some((e) => e.type === "hello" && e.snapshot?.server?.restoring !== true), "restore");
  ws.send(JSON.stringify({ type: "model_endpoint_upsert", command_id: "endpoint", endpoint: { id: "e2e", name: "e2e", model: "w3-feishu-group", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${modelPort}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } }));
  await waitFor(() => inbox.some((e) => e.type === "command_ack" && e.command_id === "endpoint" && e.status !== "rejected"), "endpoint ack");
  ws.send(JSON.stringify({ type: "session_create", command_id: "create", display_name: "w3-group", workspace_dir: mem, model_endpoint_id: "e2e" }));
  const id = await waitFor(() => inbox.find((e) => e.type === "session_created" && e.session?.display_name === "w3-group")?.session?.session_id, "session_create");
  SESSION = id;

  const initial = await settings(id);
  record("capability", { status: initial.status, feishu_scopes_supported: initial.body.feishu_scopes_supported ?? null, body_keys: Object.keys(initial.body) });
  const supported = initial.body.feishu_scopes_supported === true;
  // Final gate: the feature is REQUIRED. Only an explicit opt-in
  // (W3_FEISHU_DRIVER_ALLOW_BASELINE=1) keeps the legacy baseline mode where
  // phases 2-4 are reported "unsupported on base" instead of failing.
  const allowBaseline = process.env.W3_FEISHU_DRIVER_ALLOW_BASELINE === "1";
  if (!supported && !allowBaseline) throw new Error(`feishu_scopes_supported is not advertised by this Host (GET ${settingsPath(id)}); the group-scope feature is required. Set W3_FEISHU_DRIVER_ALLOW_BASELINE=1 only for a legacy baseline plumbing run.`);

  // ---------------------------------------------------------------- 1. default DM (private only)
  phase = "1 default DM";
  const savedPrivate = await privatePut(id, initial.body);
  assert(savedPrivate.status === 200 && savedPrivate.body.feishu_profile === "smoke-profile", `save private: ${savedPrivate.status} ${JSON.stringify(savedPrivate.body).slice(0, 200)}`);
  await connect(id);
  assert.equal(host.pid, pid0, "same Host PID");
  const since1 = mark();
  await event({ message_id: "om_dm_plain", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-dm-plain please" });
  await admitted("w3-dm-plain");
  await waitFor(() => readReplies().some((r) => r.message_id === "om_dm_plain" && r.text === "REPLY[w3-dm-plain]"), "default DM keyed reply");
  await settled(since1);
  assert(readReplies().every((r) => r.profile === "smoke-profile"), "every reply goes out through the bound bot");
  assert.deepEqual(readReplies().map((r) => r.message_id), ["om_dm_plain"], "exactly one reply, on the DM");
  summary.defaultDm = "admitted (seen in model input), keyed reply to om_dm_plain only, Turn terminal observed";
  record("phase_done", { ...summary });

  // ---------------------------------------------------------------- 1b. harness control flow (runs on base too)
  // The hold/gate mechanics the scope phases rely on, exercised through the
  // real serial Turn loop on a private-only binding: the held key gets a
  // progress receipt, the NEXT response is held, and after release the final
  // reaches the same message. Proves the barrier design without any group scope.
  phase = "1b hold/gate control flow";
  hold("w3-hold-dm");
  const sinceH = mark();
  await event({ message_id: "om_hold_dm", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-hold-dm please" });
  await admitted("w3-hold-dm");
  await waitFor(() => readReplies().some((r) => r.message_id === "om_hold_dm" && r.text === "RECEIPT[w3-hold-dm]"), "held key: progress receipt only");
  assert(!readReplies().some((r) => r.message_id === "om_hold_dm" && r.text === "REPLY[w3-hold-dm]"), "no final while the response is held");
  // While held, a second private message is consumed by the same listener and
  // queued (admitted only after the held response returns).
  await event({ message_id: "om_dm_after", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-hold-after please" });
  holds.get("w3-hold-dm").released = true; holds.get("w3-hold-dm").release();
  await waitFor(() => readReplies().some((r) => r.message_id === "om_hold_dm" && r.text === "REPLY[w3-hold-dm]"), "final after release on the same message");
  await admitted("w3-hold-after");
  await waitFor(() => readReplies().some((r) => r.message_id === "om_dm_after" && r.text === "REPLY[w3-hold-after]"), "queued message answered after the held one");
  await settled(sinceH);
  assert.equal(readReplies().filter((r) => r.message_id === "om_hold_dm").length, 2, "exactly progress + final on the held message");
  summary.holdGate = "held key: progress receipt, next response held, queued message admitted after release, final routed exactly";
  record("phase_done", { ...summary });

  // ---------------------------------------------------------------- 2. combined: verified DM held + valid @ in group A
  phase = "2 combined DM held + group @";
  if (!supported) { record("skipped", { reason: "feishu_scopes_supported absent on this Host" }); summary.combined = "unsupported on base"; }
  else {
    const cur = await settings(id);
    // Narrowing/expanding on a running binding is the live-edit scenario (phase 4);
    // here the binding is re-saved combined and explicitly re-Connected.
    const put = await scopePut(id, cur.body, "private_and_group", "oc_group_a");
    assert(put.status === 200, `save combined: ${put.status} ${JSON.stringify(put.body).slice(0, 300)}`);
    const shown = put.body.feishu_bindings?.find((b) => b.profile === "smoke-profile");
    // The GET scope is Host-owned and may carry an optional group_name; the
    // authority is mode + chat_id, and the name is confirmed only against
    // what the mock actually lists for that chat.
    assert.equal(shown?.scope?.mode, "private_and_group", `binding scope mode: ${JSON.stringify(shown?.scope)}`);
    assert.equal(shown?.scope?.chat_id, "oc_group_a", `binding scope chat_id: ${JSON.stringify(shown?.scope)}`);
    if (shown?.scope?.group_name !== undefined) assert.equal(shown.scope.group_name, "A", "optional Host-owned group_name matches the listed name");
    // On-demand listing route (not a CLI counter on save): POST .../feishu/groups
    // The frozen handler fails closed without an Origin whose authority == Host.
    const listed = await api(`${settingsPath(id)}/feishu/groups`, { method: "POST", headers: { origin: base }, body: JSON.stringify({ profile: "smoke-profile" }) });
    record("groups_route", { status: listed.status, body: listed.body });
    assert.equal(listed.status, 200, `groups route: ${JSON.stringify(listed.body).slice(0, 300)}`);
    assert(Array.isArray(listed.body.groups) && listed.body.groups.some((g) => g.chat_id === "oc_group_a" && g.name === "A"), `groups route lists A: ${JSON.stringify(listed.body)}`);
    summary.groupsRoute = "listed";
    // Explicit re-Connect with the exact claimed scope (combined Start requires it).
    await connect(id, { mode: "private_and_group", chat_id: "oc_group_a" });
    assert.equal(host.pid, pid0, "same Host PID after re-Connect");
    // DM first: the mock answers it with a progress receipt and holds the NEXT
    // response, so the serial Turn loop goes on to the group request.
    hold("w3-comb-dm");
    const since2 = mark(); const repliesBefore2 = readReplies().length;
    await event({ message_id: "om_comb_dm", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-comb-dm please" });
    await admitted("w3-comb-dm");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_comb_dm" && r.text === "RECEIPT[w3-comb-dm]"), "DM progress receipt on the DM message");
    // Inject the group @ while the DM's next response is held. Barrier before
    // release = the group receipt reaction: on the combined Host it is put on
    // the message only after submit_scoped succeeds (W2-confirmed), i.e. it is
    // an authoritative Host-side admission marker. (The p2p receipt reaction
    // is pre-admission and is NOT used as a barrier anywhere.) Then release
    // and prove the group key reached the model input and both keyed replies
    // route to their own messages.
    const reactionsBefore2 = readReactions().length;
    await event({ message_id: "om_group_a_1", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-group-a please", mentions: mention() });
    await waitFor(() => readReactions().slice(reactionsBefore2).some((r) => r.message_id === "om_group_a_1" && r.profile === "smoke-profile"), "group @ admitted while DM held (post-submit receipt reaction)");
    assert(!holds.get("w3-comb-dm").released, "DM response still held when the group was admitted");
    holds.get("w3-comb-dm").released = true; holds.get("w3-comb-dm").release();
    await admitted("w3-group-a");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_group_a_1" && r.text === "REPLY[w3-group-a]"), "group reply reaches its originating message");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_comb_dm" && r.text === "REPLY[w3-comb-dm]"), "DM final reply reaches its DM message");
    await settled(since2);
    const r2 = readReplies().slice(repliesBefore2);
    assert.deepEqual(r2.map((r) => [r.message_id, r.text]).sort(), [["om_comb_dm", "RECEIPT[w3-comb-dm]"], ["om_comb_dm", "REPLY[w3-comb-dm]"], ["om_group_a_1", "REPLY[w3-group-a]"]], `phase-2 outbound exactly DM progress + DM final + group final: ${JSON.stringify(r2.map((r) => [r.message_id, r.text]))}`);
    assert(r2.every((r) => r.profile === "smoke-profile"), "all replies through the bound bot");
    assert(!r2.some((r) => r.in_thread), "a root-level group @ replies in the conversation, not forced into a thread");
    assert(!r2.some((r) => r.text.includes(GENERIC)), "no generic terminal text in phase-2 outbound");
    assert.equal(readReactions().slice(reactionsBefore2).filter((r) => r.message_id === "om_group_a_1").length, 1, "exactly one receipt reaction on the admitted group @");
    summary.combined = "group @ admitted (post-submit receipt reaction) while the DM next response was still held, then released; group key reached the model input; outbound exactly DM progress + DM final + group final, each keyed reply only to its own message";
    // Thread reply: a group @ inside a thread answers with --reply-in-thread on that message.
    const sinceT = mark();
    await event({ message_id: "om_group_a_t1", root_id: "om_group_a_root", thread_id: "omt_a", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-thread please", mentions: mention() });
    await waitFor(() => readReplies().some((r) => r.message_id === "om_group_a_t1" && r.in_thread === true && r.text === "REPLY[w3-thread]"), "thread @ replies in thread on its own message");
    await settled(sinceT);
    summary.thread = "thread @ answered on its own message with --reply-in-thread";
    // Generic terminal on a GROUP request: the model really ends the Turn
    // with task_finished only (configured native protocol); the Host must not
    // forward that terminal marker to the group, nor any reply at all.
    const sinceG = mark(); const repliesBeforeG = readReplies().length;
    await event({ message_id: "om_generic", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-generic please", mentions: mention() });
    await admitted("w3-generic");
    await waitFor(() => genericSent, "model sent the generic terminal through the configured protocol");
    await settled(sinceG);
    assert(!readReplies().slice(repliesBeforeG).some((r) => r.text.includes(GENERIC)), "generic terminal never reaches the group");
    assert(!readReplies().slice(repliesBeforeG).some((r) => r.message_id === "om_generic"), "no reply at all for a group Turn without a keyed answer");
    summary.genericTerminal = "group request: model task_finished marker proven sent; absent from every Feishu outbound message; no reply for that message id";
  }
  record("phase_done", { ...summary });

  // ---------------------------------------------------------------- 3. negatives (combined scope only)
  phase = "3 negatives";
  if (!supported) { summary.negatives = "unsupported on base"; }
  else {
    const admittedBefore = (await admittedTags()).length; const repliesBefore = readReplies().length; const reactionsBefore = readReactions().length;
    await event({ message_id: "om_group_b", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_b", content: "@Fixture Bot w3-group-b please", mentions: mention() });
    await event({ message_id: "om_stranger", sender_id: "ou_stranger", chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-stranger please", mentions: mention() });
    await event({ message_id: "om_noment", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "w3-noment please" });
    await event({ message_id: "om_nomention_false", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "w3-nomention-false please", mentions: [{ id: "ou_other", key: "@_user_9", name: "Other" }] });
    // W2-confirmed: in a scoped group even a genuine `@Bot /status` from the
    // allowed sender is silent (no admit/reaction/reply) — it is never
    // model-admitted and produces no row at all.
    await event({ message_id: "om_cmd_status", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot /status", mentions: mention() });
    await event({ message_id: "om_dm_stranger", sender_id: "ou_stranger", chat_type: "p2p", chat_id: "oc_dm2", content: "w3-stranger dm" });
    // Window end = a later VALID sentinel through the same consumer: once the
    // sentinel is admitted and answered and its Turn ended, every earlier
    // event has been consumed by the same listener. Refused events never
    // appear in the model input, so "admitted set unchanged except the
    // sentinel" is the stable outcome, not a clock.
    const sinceN = mark();
    await event({ message_id: "om_sentinel", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-sentinel please" });
    await admitted("w3-sentinel");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_sentinel" && r.text === "REPLY[w3-sentinel]"), "sentinel reply");
    await settled(sinceN);
    const tags = await admittedTags();
    const refused = tags.slice(admittedBefore);
    assert.deepEqual(refused, ["w3-sentinel"], `only the sentinel was admitted: ${JSON.stringify(refused)}`);
    const since = readReplies().slice(repliesBefore);
    assert.deepEqual(since.map((r) => r.message_id), ["om_sentinel"], `no outward reply for refused events (incl. @/status): ${JSON.stringify(since.map((r) => [r.message_id, r.text]))}`);
    const reactionsSince = readReactions().slice(reactionsBefore);
    assert.deepEqual(reactionsSince.map((r) => r.message_id), ["om_sentinel"], `reaction only for the sentinel: ${JSON.stringify(reactionsSince)}`);
    summary.negatives = "wrong group/sender, no or false mention, group command, stranger DM: not admitted (model input), no reply, no reaction; window closed by a sentinel";
  }
  record("phase_done", { ...summary });

  // ---------------------------------------------------------------- 4. live narrowing on the same PID
  phase = "4 live narrowing";
  if (!supported) { summary.liveNarrowing = "unsupported on base"; }
  else {
    // Admit a group @ (seen in model input); the mock holds the NEXT response.
    hold("w3-live-group");
    const sinceL = mark();
    await event({ message_id: "om_live_group", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-live-group please", mentions: mention() });
    await admitted("w3-live-group");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_live_group" && r.text === "RECEIPT[w3-live-group]"), "group progress receipt (admitted, response held)");
    const live = await settings(id);
    const liveScope = live.body.feishu_bindings?.find((b) => b.profile === "smoke-profile")?.scope;
    assert.equal(liveScope?.mode, "private_and_group", `live scope mode: ${JSON.stringify(liveScope)}`);
    assert.equal(liveScope?.chat_id, "oc_group_a", `live scope chat_id: ${JSON.stringify(liveScope)}`);
    const narrowed = await scopePut(id, live.body, "private_only");
    assert(narrowed.status === 200, `narrowing save: ${narrowed.status} ${JSON.stringify(narrowed.body).slice(0, 300)}`);
    const narrowedScope = narrowed.body.feishu_bindings?.find((b) => b.profile === "smoke-profile");
    assert.equal(narrowedScope?.scope?.mode, "private_only", "saved binding now private_only");
    assert.equal(host.pid, pid0, "same Host PID across the narrowing save");
    // The successful scope save is the new authority: the old listener is
    // stopped before any Connect — the Host reports nothing running.
    assert.equal(narrowed.body.feishu_running, false, `scope save must stop the binding: feishu_running=${narrowed.body.feishu_running} err=${JSON.stringify(narrowed.body.feishu_error ?? null)}`);
    assert.equal(narrowedScope?.running, false, `binding must report not running after the scope save: ${JSON.stringify(narrowedScope)}`);
    record("narrowed", { running: narrowed.body.feishu_running, error: narrowed.body.feishu_error ?? null, binding_running: narrowedScope?.running ?? null });
    summary.narrowingSave = "scope save reports feishu_running=false and binding running=false (same PID), before Connect";
    // Old in-flight request: release the held response. Authority-correlated
    // barrier = the Core/Host tool receipt for the revoked key seen in a later
    // model frame (external_reply on a pruned key → unknown_request_id), not
    // a global terminal from another phase.
    const progressRows = readReplies().filter((r) => r.message_id === "om_live_group" && r.text === "RECEIPT[w3-live-group]").length;
    assert.equal(progressRows, 1, "exactly the one progress receipt on the old message before release");
    const liveKey = await keyOfTag("w3-live-group");
    assert(liveKey, "held group request key known from model admission");
    holds.get("w3-live-group").released = true; holds.get("w3-live-group").release();
    await waitFor(() => revokedFor(liveKey), `revoked tool receipt (unknown_request_id) for the held key ${liveKey} observed as its own tool result`);
    record("revoked_confirmed", { key: liveKey.slice(0, 12), tag: "w3-live-group" });
    await settled(sinceL);
    const afterRelease = readReplies().filter((r) => r.message_id === "om_live_group");
    assert.equal(afterRelease.length, progressRows, `any new outbound row to the old message after the scope save is a leak: ${JSON.stringify(afterRelease.slice(progressRows))}`);
    // Explicit re-Connect (scoped binding; private needs no feishu_scope).
    await connect(id); assert.equal(host.pid, pid0, "same Host PID after narrowing re-Connect");
    // Post-reconnect: the narrowed (private_only) scope admits no group @.
    const admittedBefore2 = (await admittedTags()).length;
    await event({ message_id: "om_live_after", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-live-after please", mentions: mention() });
    // Private sentinel through the same consumer closes the window; the group
    // event injected before it must not have been admitted meanwhile. The
    // sentinel carries a tag used nowhere else, so "admitted" is a fresh key.
    const sinceP = mark();
    await event({ message_id: "om_live_dm", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-live-sentinel after narrowing" });
    await admitted("w3-live-sentinel");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_live_dm" && r.text === "REPLY[w3-live-sentinel]"), "private DM works after narrowing");
    await settled(sinceP);
    assert.deepEqual((await admittedTags()).slice(admittedBefore2), ["w3-live-sentinel"], `only the private sentinel admitted after narrowing: ${JSON.stringify((await admittedTags()).slice(admittedBefore2))}`);
    assert(!readReplies().some((r) => r.message_id === "om_live_after"), "no reply for the refused post-narrowing group @");
    // End of phase 4: still no row on the old message beyond its one progress receipt.
    assert.equal(readReplies().filter((r) => r.message_id === "om_live_group").length, progressRows, "no late row to the old message through the end of the phase");
    summary.liveNarrowing = "narrowed on a live binding: save disconnects, released old request has no group send, old scope admits nothing across reconnect, same-PID private sentinel works";
  }
  record("phase_done", { ...summary });
  console.log(`PASS feishu group scope smoke ${JSON.stringify(summary)}`);
} catch (error) {
  record("failure", { message: String(error?.message ?? error).slice(0, 3000) });
  throw error;
} finally {
  await flush();
  await stop();
}
