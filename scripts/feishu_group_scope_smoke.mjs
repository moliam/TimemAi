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
//
// Multi-group (frozen contract) is likewise REQUIRED through
// `feishu_multi_group_supported:true` on the same GET (same opt-out, phases
// 1c/4m/5 "unsupported on base"). Wire: 1 group = the legacy scalar
// `private_and_group{chat_id}`, 2+ = `private_and_groups{chat_ids}` sorted by
// ASCII, names never on the wire; `confirm_group` only when an edit ADDS an
// ID. Proved here on a fake CLI whose joined list is paged (20/page, the
// target on page 2), can be made unavailable at runtime, and logs every
// group call: the Host must prove membership from a FRESH `--as bot --types
// group` listing with bounded pagination (no per-ID probe), refuse invalid /
// duplicate / >200 IDs (422) and settings over 16 KiB (413, early refusal
// or bounded work) keeping the last settings, refuse an addition while the
// listing is down (503 feishu_group_list_unavailable), and narrow without it. Runtime: >1 authorized real @ (A and B) answered on their own messages,
// the joined-but-unselected C silent, and no stale permit for B after a
// narrowing save on the same PID.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { once } from "node:events";
import { appendFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { MAX_CONNECT_TARGETS, MAX_GROUP_IDS, bindingsOf, connectFlagWithoutBindings, connectPutBody, connectTargets, draftScope, groupsScope, privatePutBody, scopeIds, sameAuthority, scopeEditsPutBody, scopePutBody, startBody, wireScope } from "./feishu_group_scope_wire.mjs";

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
  const tagOf = (id) => keyText(id).match(/w3-(dm-plain|hold-dm|hold-after|comb-dm|group-a|thread|group-b|stranger|noment|nomention-false|cmd-status|live-group|live-after|sentinel|live-sentinel|multi-a2|multi-a|multi-b2|multi-b|multi-c|multi-sentinel|s1-second|s2-sentinel|s3-group|s3b-group|s3b-dm|s7-second|generic)\b/)?.[0] ?? null;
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
// Realistic joined list of the bot, paged 20 per page by the fake CLI:
// page 1 = A + 19 pads, page 2 = B, C (joined, never selected), the topic
// chat T and pads, then a block of 200 long-ID groups (85 chars each) the
// 16 KiB limit probe selects in full. A on page 1 keeps the legacy phases
// unchanged; B on page 2 proves the Host's membership proof walks pages.
const pad = (n, from) => Array.from({ length: n }, (_, i) => ({ chat_id: `oc_pad_${String(from + i).padStart(3, "0")}`, name: `pad${from + i}`, chat_mode: "group" }));
const LONG_ID = (i) => `oc_long_${String(i).padStart(3, "0")}_` + "x".repeat(85 - `oc_long_${String(i).padStart(3, "0")}_`.length);
const LONG_GROUPS = Array.from({ length: MAX_GROUP_IDS }, (_, i) => ({ chat_id: LONG_ID(i), name: `long${i}`, chat_mode: "group" }));
const GROUPS = [{ chat_id: "oc_group_a", name: "A", chat_mode: "group" }, ...pad(19, 0),
  { chat_id: "oc_group_b", name: "B", chat_mode: "group" }, { chat_id: "oc_group_c", name: "C", chat_mode: "group" }, { chat_id: "oc_topic", name: "T", chat_mode: "topic" }, ...pad(16, 100), ...LONG_GROUPS];
await writeFile(groupList, JSON.stringify(GROUPS));
// The fake CLI reads `<list>.down` on every `im +chat-list`: present = the
// listing is unavailable (non-zero exit) while every other call still works.
const listingDown = async (down) => down ? writeFile(`${groupList}.down`, "") : rm(`${groupList}.down`, { force: true });
// One JSON line per group-related fake CLI call ({kind,args,...}), as written
// since the first call; the proof bound is read from here, never from clocks.
const groupCalls = async () => existsSync(`${repliesPath}.groups-argv`) ? (await readFile(`${repliesPath}.groups-argv`, "utf8")).split("\n").filter(Boolean).map((l) => JSON.parse(l)) : [];
// Save-and-connect phases (S1-S7) use a second local bot, a per-consumer
// ledger the fake CLI appends to on every `event consume` start, and a
// per-profile failure knob (the named profile's consumer exits before its
// ready marker). All three are opt-in on the mock side; the legacy phases
// never read them.
const SECOND = "w3-second", SECOND_APP = "cli_second";
const consumerLog = join(mem, "consumers.ndjson");
// Five more valid local bots (name → App ID), read by the fake CLI per call,
// so the connect-limit refusal is reached with names the Host can resolve.
const EXTRA = Object.fromEntries(Array.from({ length: 5 }, (_, i) => [`w3-p${i + 1}`, `cli_w3_p${i + 1}`]));
const extraProfiles = join(mem, "extra-profiles.json");
await writeFile(extraProfiles, JSON.stringify(EXTRA));
// Per-target ready gate: while the file names a profile, that profile's new
// consumer stays alive without its ready marker (a start held in flight).
const readyGate = async (profile) => profile ? writeFile(`${repliesPath}.ready-gate`, profile) : rm(`${repliesPath}.ready-gate`, { force: true });
const consumers = async () => existsSync(consumerLog) ? (await readFile(consumerLog, "utf8")).split("\n").filter(Boolean).map((l) => JSON.parse(l)) : [];
const consumerFail = async (profile) => profile ? writeFile(`${repliesPath}.consumer-fail`, profile) : rm(`${repliesPath}.consumer-fail`, { force: true });
const env = { PATH: `${join(mem, "bin")}:/usr/bin:/bin`, HOME: mem, USERPROFILE: mem, XDG_RUNTIME_DIR: mem, TMPDIR: mem,
  LARK_MOCK_REPLIES: repliesPath, LARK_MOCK_MANAGED_STOP: `${repliesPath}.stop`, LARK_MOCK_MANAGED_EVENTS_LIVE: liveEvents, LARK_MOCK_GROUP_LIST: groupList,
  LARK_MOCK_SECOND_PROFILE: SECOND, LARK_MOCK_EXTRA_PROFILES: extraProfiles, LARK_MOCK_CONSUMER_LOG: consumerLog,
  LARK_MOCK_CONSUMER_FAIL_FILE: `${repliesPath}.consumer-fail`, LARK_MOCK_READY_GATE_FILE: `${repliesPath}.ready-gate`,
  TIMEM_NO_INDEPENDENT_SCOPE: "1", TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native",
  TIMEM_BASE_URL: `http://127.0.0.1:${modelPort}/v1`, TIMEM_MODEL: "w3-feishu-group", TIMEM_WORK_INSTRUCTIONS: "off", TIMEM_FEISHU_CLI_PATH: join(mem, "bin", "lark-cli") };
// `--debug` only so the bounded runtime log exists (the Host prints its path
// on stdout); it changes no product behaviour the driver asserts on.
const host = spawn(binary, ["--no-open", "--debug", "--space", mem, "--port", String(PORT)], { cwd: mem, env, stdio: ["ignore", "pipe", "pipe"] });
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
// A scope edit with an arbitrary (already wire-shaped) scope, e.g. the strict
// negatives (duplicate, invalid, >200 IDs) the UI never produces.
const rawScopePut = async (id, current, scope) => { const body = scopeEditsPutBody(current, [["smoke-profile", scope]]); record("scope_put_command", { body: { ...body, feishu_scopes: body.feishu_scopes.map((e) => ({ ...e, scope: { ...e.scope, chat_ids: e.scope.chat_ids ? `${e.scope.chat_ids.length} ids` : undefined } })) } }); return api(settingsPath(id), { method: "PUT", body: JSON.stringify(body) }); };
const savedScope = (body) => body.feishu_bindings?.find((b) => b.profile === "smoke-profile")?.scope ?? null;
// The initial private binding goes through the ordinary settings PUT (the
// legacy, W2-tested path): profiles list only, no `feishu_scopes` at all.
const privatePut = async (id, current) => api(settingsPath(id), { method: "PUT", body: JSON.stringify(privatePutBody(current, "smoke-profile")) });
// Save-and-connect: the same settings PUT with the opt-in flag and the identity
// echo for exactly the start targets, built by the shared wire helper (the
// offline envelope self-test validates these bodies). Recorded without
// secrets (the bodies carry profile names and App IDs only — test fixtures).
const connectPut = async (id, current, profiles, edits = []) => {
  const body = connectPutBody(current, profiles, edits);
  record("connect_put_command", { body });
  return api(settingsPath(id), { method: "PUT", body: JSON.stringify(body) });
};
const connectPutRaw = async (id, current, body) => { record("connect_put_command", { body }); return api(settingsPath(id), { method: "PUT", body: JSON.stringify(body) }); };
const bindingOf = (body, profile) => body.feishu_bindings?.find((b) => b.profile === profile) ?? null;
// Per-profile consumer starts from the CLI's own ledger.
const consumersFor = async (profile) => (await consumers()).filter((c) => c.profile === profile);
// The Host's bounded runtime log (one JSON line per diagnostic, the route as
// its key) exists only under `--debug`; the Host announces its path on stdout
// ("Timem Web runtime log: <path>"). The path is taken from that line, never
// guessed from a directory layout.
let runtimeLogPath = null;
const runtimeLogLines = async (route) => {
  const m = logs.match(/Timem Web runtime log: (\S+)/); if (m) runtimeLogPath = m[1];
  if (!runtimeLogPath || !existsSync(runtimeLogPath)) return [];
  return (await readFile(runtimeLogPath, "utf8")).split("\n").filter(Boolean).filter((l) => l.includes(`"${route}"`));
};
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
  const multiSupported = initial.body.feishu_multi_group_supported === true;
  record("capability_multi", { feishu_multi_group_supported: initial.body.feishu_multi_group_supported ?? null });
  // Final gate: the feature is REQUIRED. Only an explicit opt-in
  // (W3_FEISHU_DRIVER_ALLOW_BASELINE=1) keeps the legacy baseline mode where
  // phases 2-4 are reported "unsupported on base" instead of failing. The
  // multi-group contract is required the same way (phases 1c/5/4m).
  const allowBaseline = process.env.W3_FEISHU_DRIVER_ALLOW_BASELINE === "1";
  if (!supported && !allowBaseline) throw new Error(`feishu_scopes_supported is not advertised by this Host (GET ${settingsPath(id)}); the group-scope feature is required. Set W3_FEISHU_DRIVER_ALLOW_BASELINE=1 only for a legacy baseline plumbing run.`);
  // The multi-group contract is required the same way: a Host that advertises
  // only the single-group shape fails the strict run here (phases 1c/5/4m
  // are what prove it), and is reported "unsupported on base" only under the
  // explicit legacy opt-out.
  if (!multiSupported && !allowBaseline) throw new Error(`feishu_multi_group_supported is not advertised by this Host (GET ${settingsPath(id)}); the multi-group contract is required. Set W3_FEISHU_DRIVER_ALLOW_BASELINE=1 only for a legacy single-group baseline run.`);
  // Save-and-connect (frozen contract) is REQUIRED the same way: a Host that
  // does not advertise it fails the strict run at the S phases (which are
  // what prove it), and reports them "unsupported on base" only under the
  // explicit legacy opt-out.
  const connectSupported = initial.body.feishu_save_and_connect_supported === true;
  record("capability_save_and_connect", { feishu_save_and_connect_supported: initial.body.feishu_save_and_connect_supported ?? null });
  if (!connectSupported && !allowBaseline) throw new Error(`feishu_save_and_connect_supported is not advertised by this Host (GET ${settingsPath(id)}); the save-and-connect contract is required. Set W3_FEISHU_DRIVER_ALLOW_BASELINE=1 only for a legacy save-only baseline run.`);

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

  // ---------------------------------------------------------------- 1c. strict shape and limits (multi-group contract; no runtime effect)
  phase = "1c shape and limits";
  if (!multiSupported) { summary.shapeLimits = "unsupported on base"; record("skipped", { reason: "feishu_multi_group_supported absent on this Host" }); }
  else {
    const before = await settings(id);
    assert.equal(savedScope(before.body)?.mode, "private_only", "1c starts from the saved private binding");
    const runningBefore = before.body.feishu_running;
    const callsBefore = (await groupCalls()).length;
    // Refused before any membership proof: the listing is never consulted for
    // a scope the Host rejects by shape, and the running listener is kept.
    const shapeCases = [
      ["duplicate IDs", groupsScope(["oc_group_a", "oc_group_a"])],
      ["invalid ID shape (space)", groupsScope(["oc_group_a", "oc_bad id"])],
      ["non-chat ID prefix", groupsScope(["oc_group_a", "ou_owner"])],
      ["empty ID", { mode: "private_and_groups", chat_ids: ["oc_group_a", ""] }],
      ["zero IDs in multi shape", { mode: "private_and_groups", chat_ids: [] }],
    ];
    for (const [what, scope] of shapeCases) {
      const refused = await rawScopePut(id, before.body, scope);
      record("shape_refused", { what, status: refused.status, code: refused.body?.error ?? null });
      assert.equal(refused.status, 422, `${what}: 422, got ${refused.status} ${JSON.stringify(refused.body).slice(0, 200)}`);
      assert.equal(refused.body?.error, "feishu_group_invalid", `${what}: feishu_group_invalid, got ${JSON.stringify(refused.body)}`);
    }
    // (A one-ID `private_and_groups` is not probed: the UI never produces it —
    // the form of one group is the scalar — and the contract only fixes that
    // 2+ IDs are the multi shape.)
    const shapeBase = before.body;
    // 201 IDs: above the per-binding maximum, refused as feishu_group_limit
    // (422) — not as a shape error and not a payload error.
    const overLimit = Array.from({ length: MAX_GROUP_IDS + 1 }, (_, i) => `oc_limit_${String(i).padStart(3, "0")}`);
    const limited = await rawScopePut(id, shapeBase, groupsScope(overLimit));
    record("limit_refused", { what: "201 IDs", status: limited.status, code: limited.body?.error ?? null });
    assert.equal(limited.status, 422, `201 IDs: 422 feishu_group_limit, got ${limited.status} ${JSON.stringify(limited.body).slice(0, 200)}`);
    assert.equal(limited.body?.error, "feishu_group_limit", `201 IDs: feishu_group_limit, got ${JSON.stringify(limited.body)}`);
    const callsAfterShape = await groupCalls();
    assert.equal(callsAfterShape.length, callsBefore, `shape/limit refusals consult no CLI listing: ${JSON.stringify(callsAfterShape.slice(callsBefore).map((c) => c.kind))}`);
    // 200 valid joined IDs are within the count limit but the saved settings
    // exceed 16 KiB: 413 feishu_bindings_limit. An early refusal (before any
    // membership work) is the correct behaviour; a proof-then-refuse is
    // tolerated only when its work is bounded to one walk of the joined list
    // (pages + 1 calls) with no probe per ID. Either way the scope is
    // unchanged and the last settings are kept (private, listener untouched).
    const twoHundred = Array.from({ length: MAX_GROUP_IDS }, (_, i) => LONG_ID(i));
    const bulk = await rawScopePut(id, limited.status === 200 ? limited.body : shapeBase, groupsScope(twoHundred));
    record("bulk_refused", { what: "200 long IDs (>16 KiB)", status: bulk.status, code: bulk.body?.error ?? null });
    assert.equal(bulk.status, 413, `200 long IDs: 413 feishu_bindings_limit, got ${bulk.status} ${JSON.stringify(bulk.body).slice(0, 200)}`);
    assert.equal(bulk.body?.error, "feishu_bindings_limit", `200 long IDs: feishu_bindings_limit, got ${JSON.stringify(bulk.body)}`);
    const proofCalls = (await groupCalls()).slice(callsAfterShape.length);
    const listings = proofCalls.filter((c) => c.kind === "chat-list");
    const perId = proofCalls.filter((c) => c.kind === "is_in_chat").length;
    const listPages = Math.ceil(GROUPS.length / 20);
    record("bulk_proof", { chat_list_calls: listings.length, list_pages: listPages, is_in_chat_calls: perId, chats_get: proofCalls.filter((c) => c.kind === "chats-get").length });
    assert(listings.length <= listPages + 1, `oversize refusal does bounded work (0 early, or at most one walk of ${listPages + 1} listing calls), got ${listings.length}`);
    assert(perId <= 1, `no per-ID membership probe: ${perId} is_in_chat calls`);
    const after = await settings(id);
    assert.equal(savedScope(after.body)?.mode, "private_only", "every refused save kept the last settings (private)");
    assert.deepEqual(scopeIds(savedScope(after.body)), [], `kept exactly the previous selection: ${JSON.stringify(savedScope(after.body))}`);
    assert.equal(after.body.feishu_running, runningBefore, "refused saves never touch the running listener");
    assert.equal(host.pid, pid0, "same Host PID through the refused saves");
    summary.shapeLimits = "duplicate/invalid/empty/0-ID multi shapes → 422 feishu_group_invalid and 201 IDs → 422 feishu_group_limit with no listing call; 200 joined long IDs (>16 KiB) → 413 feishu_bindings_limit with bounded work (no per-ID probe); last settings and the running listener kept";
  }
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

  // ---------------------------------------------------------------- 5. multi-group: {A,B} authorized, C (joined, unselected) silent
  phase = "5 multi-group admission";
  if (!multiSupported) { summary.multiAdmission = "unsupported on base"; }
  else {
    const cur = await settings(id);
    assert.equal(savedScope(cur.body)?.mode, "private_and_group", "phase 5 starts from the single-group binding");
    const callsBefore5 = (await groupCalls()).length;
    // Expansion {A} → {A,B}: B is added (confirm required) and sits on page 2
    // of the joined list, so the membership proof must have walked pages.
    const put = await scopePut(id, cur.body, "private_and_groups", ["oc_group_b", "oc_group_a"]);
    assert(put.status === 200, `save {A,B}: ${put.status} ${JSON.stringify(put.body).slice(0, 300)}`);
    const shown = savedScope(put.body);
    record("multi_saved", { mode: shown?.mode, count: shown?.chat_ids?.length, names: shown?.group_names ?? null });
    assert.equal(shown?.mode, "private_and_groups", `saved mode: ${JSON.stringify(shown)}`);
    // Canonical order is part of the contract: compare the emitted IDs as
    // they are (never sorted by the driver), so a non-canonical save fails.
    assert.deepEqual(shown?.chat_ids, ["oc_group_a", "oc_group_b"], `saved IDs (ASCII-sorted, as emitted): ${JSON.stringify(shown)}`);
    // Presentation names are Host-owned and bounded; where present they must
    // be the names the listing shows for exactly those IDs.
    if (shown?.group_names !== undefined) assert.deepEqual(shown.group_names, { oc_group_a: "A", oc_group_b: "B" }, `group_names: ${JSON.stringify(shown.group_names)}`);
    const proof5 = (await groupCalls()).slice(callsBefore5);
    const listings5 = proof5.filter((c) => c.kind === "chat-list").length;
    const listPages5 = Math.ceil(GROUPS.length / 20);
    const perId5 = proof5.filter((c) => c.kind === "is_in_chat").length;
    const chatsGet5 = proof5.filter((c) => c.kind === "chats-get").length;
    record("multi_proof", { chat_list_calls: listings5, list_pages: listPages5, is_in_chat_calls: perId5, chats_get: chatsGet5 });
    assert(listings5 >= 2 && listings5 <= listPages5 + 1, `membership proof reached page 2 (B) with a bounded walk: ${listings5} listing calls`);
    // The proof is the joined list alone: no per-ID membership probe and no
    // per-ID metadata fetch for the saved selection.
    assert.equal(perId5, 0, `successful multi proof uses no is_in_chat probe: ${perId5}`);
    assert.equal(chatsGet5, 0, `successful multi proof uses no per-ID chats get: ${chatsGet5}`);
    // Saved, not running: the explicit reconnect is the user's action.
    assert.equal(put.body.feishu_running, false, "a scope save reports nothing running before the explicit Connect");
    // The claim row shows the exact saved authority; the Start confirms it
    // canonically (sorted IDs, no names).
    await armFreshConsumer();
    const offer = await claim();
    const item5 = offer.body.items?.find((i) => i.session_id === id && i.profile === "smoke-profile" && i.feishu);
    assert.equal(offer.status, 200, `multi claim: ${offer.status} ${JSON.stringify(offer.body).slice(0, 300)}`);
    assert(item5, `multi binding offered: ${JSON.stringify(offer.body).slice(0, 300)}`);
    assert.deepEqual(wireScope(item5.scope), { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, `claim item scope: ${JSON.stringify(item5.scope)}`);
    const start = await claim(startBody(id, "smoke-profile", offer.body.ticket, offer.body.mem_epoch, item5.scope));
    assert(start.status === 200 && start.body.feishu_running === true, `connect {A,B}: ${start.status} ${JSON.stringify(start.body).slice(0, 300)}`);
    record("multi_start", { ok: true });
    await waitFor(() => existsSync(`${repliesPath}.listener`), "listener ready (multi)");
    assert.equal(host.pid, pid0, "same Host PID after the multi Connect");
    // Both authorized groups get a REAL @ from the owner; each is admitted
    // (seen in model input) and answered only on its own message.
    const since5 = mark(); const repliesBefore5 = readReplies().length; const admittedBefore5 = (await admittedTags()).length;
    await event({ message_id: "om_multi_a", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-multi-a please", mentions: mention() });
    await admitted("w3-multi-a");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_multi_a" && r.text === "REPLY[w3-multi-a]"), "group A answered on its own message");
    await event({ message_id: "om_multi_b", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_b", content: "@Fixture Bot w3-multi-b please", mentions: mention() });
    await admitted("w3-multi-b");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_multi_b" && r.text === "REPLY[w3-multi-b]"), "group B answered on its own message");
    // C is joined (page 2) but not selected: a real @ there is silent — never
    // admitted, no reply, no reaction.
    await event({ message_id: "om_multi_c", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_c", content: "@Fixture Bot w3-multi-c please", mentions: mention() });
    // Private sentinel through the same consumer closes the window.
    const sinceC = mark();
    await event({ message_id: "om_multi_dm", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-multi-sentinel please" });
    await admitted("w3-multi-sentinel");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_multi_dm" && r.text === "REPLY[w3-multi-sentinel]"), "private DM still admitted under the multi scope");
    await settled(sinceC);
    const tags5 = (await admittedTags()).slice(admittedBefore5);
    assert.deepEqual(tags5.sort(), ["w3-multi-a", "w3-multi-b", "w3-multi-sentinel"], `A, B and the private sentinel admitted; C not: ${JSON.stringify(tags5)}`);
    await settled(since5);
    const out5 = readReplies().slice(repliesBefore5);
    assert.deepEqual(out5.map((r) => [r.message_id, r.text]).sort(), [["om_multi_a", "REPLY[w3-multi-a]"], ["om_multi_b", "REPLY[w3-multi-b]"], ["om_multi_dm", "REPLY[w3-multi-sentinel]"]], `outbound exactly A, B and the sentinel: ${JSON.stringify(out5.map((r) => [r.message_id, r.text]))}`);
    assert(out5.every((r) => r.profile === "smoke-profile"), "all replies through the bound bot");
    assert(!readReactions().some((r) => r.message_id === "om_multi_c"), "no receipt reaction on the unselected group C");
    summary.multiAdmission = "{A,B} saved with confirm (B added, found on page 2: bounded listing walk), Start confirmed the canonical scope; real @ in A and in B each admitted and answered on its own message; joined-but-unselected C silent; private DM still admitted";
  }
  record("phase_done", { ...summary });

  // ---------------------------------------------------------------- 4m. multi narrowing: no stale permit for B
  phase = "4m multi narrowing";
  if (!multiSupported) { summary.multiNarrowing = "unsupported on base"; }
  else {
    // Admit a real @ in B; the mock holds the NEXT response.
    hold("w3-multi-b2");
    const sinceM = mark();
    await event({ message_id: "om_multi_b2", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_b", content: "@Fixture Bot w3-multi-b2 please", mentions: mention() });
    await admitted("w3-multi-b2");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_multi_b2" && r.text === "RECEIPT[w3-multi-b2]"), "B progress receipt (admitted, response held)");
    const live = await settings(id);
    assert.equal(sameAuthority(savedScope(live.body), { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }), true, `live scope still {A,B}: ${JSON.stringify(savedScope(live.body))}`);
    // Listing unavailable: an ADDITION cannot be proven and is refused; the
    // last settings and the running listener are kept.
    await listingDown(true);
    const addD = await rawScopePut(id, live.body, groupsScope(["oc_group_a", "oc_group_b", "oc_topic"]));
    record("add_while_down", { status: addD.status, code: addD.body?.error ?? null });
    // Frozen code: the listing's own failure reaches the user as
    // 503 feishu_group_list_unavailable (actionable in the panel).
    assert.equal(addD.status, 503, `addition while the listing is unavailable: 503, got ${addD.status} ${JSON.stringify(addD.body).slice(0, 200)}`);
    assert.equal(addD.body?.error, "feishu_group_list_unavailable", `addition while down: feishu_group_list_unavailable, got ${JSON.stringify(addD.body)}`);
    const kept = await settings(id);
    assert.equal(sameAuthority(savedScope(kept.body), { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }), true, "refused addition kept the last settings");
    assert.equal(kept.body.feishu_running, true, `refused addition kept the running listener: feishu_running=${kept.body.feishu_running} err=${JSON.stringify(kept.body.feishu_error ?? null)}`);
    // Narrowing {A,B} → {A} needs no proof (nothing added): accepted while the
    // listing is still unavailable, without confirm_group.
    const narrowed = await scopePut(id, kept.body, "private_and_group", "oc_group_a");
    assert(narrowed.status === 200, `narrowing {A,B}→{A} with the listing down: ${narrowed.status} ${JSON.stringify(narrowed.body).slice(0, 300)}`);
    const narrowedScope = savedScope(narrowed.body);
    assert.equal(narrowedScope?.mode, "private_and_group", `narrowed to the scalar: ${JSON.stringify(narrowedScope)}`);
    assert.equal(narrowedScope?.chat_id, "oc_group_a", `narrowed to A: ${JSON.stringify(narrowedScope)}`);
    assert.equal(narrowed.body.feishu_running, false, `scope save must stop the binding: feishu_running=${narrowed.body.feishu_running}`);
    await listingDown(false);
    // The old in-flight request for B: release the held response; the permit
    // for B is gone, so its final external_reply is refused by Core and seen
    // as a revoked tool receipt, and nothing new reaches the B message.
    const progressRows = readReplies().filter((r) => r.message_id === "om_multi_b2" && r.text === "RECEIPT[w3-multi-b2]").length;
    assert.equal(progressRows, 1, "exactly the one progress receipt on the B message before release");
    const heldKey = await keyOfTag("w3-multi-b2"); assert(heldKey, "held B request key known from model admission");
    holds.get("w3-multi-b2").released = true; holds.get("w3-multi-b2").release();
    await waitFor(() => revokedFor(heldKey), "revoked tool receipt (unknown_request_id) for the held B key");
    record("revoked_confirmed", { key: heldKey.slice(0, 12), tag: "w3-multi-b2" });
    await settled(sinceM);
    assert.equal(readReplies().filter((r) => r.message_id === "om_multi_b2").length, progressRows, "no new outbound row to the B message after the narrowing save");
    // Explicit re-Connect with the exact narrowed authority; B is silent, A answers.
    await connect(id, { mode: "private_and_group", chat_id: "oc_group_a" }); assert.equal(host.pid, pid0, "same Host PID after the narrowing re-Connect");
    const admittedBeforeM = (await admittedTags()).length; const repliesBeforeM = readReplies().length;
    const sinceM2 = mark();
    await event({ message_id: "om_multi_b_after", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_b", content: "@Fixture Bot w3-multi-after-b please", mentions: mention() });
    await event({ message_id: "om_multi_a2", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-multi-a2 please", mentions: mention() });
    await admitted("w3-multi-a2");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_multi_a2" && r.text === "REPLY[w3-multi-a2]"), "A still answered after narrowing");
    await settled(sinceM2);
    assert.deepEqual((await admittedTags()).slice(admittedBeforeM), ["w3-multi-a2"], `only A admitted after narrowing (B not): ${JSON.stringify((await admittedTags()).slice(admittedBeforeM))}`);
    assert.deepEqual(readReplies().slice(repliesBeforeM).map((r) => r.message_id), ["om_multi_a2"], `no reply for the narrowed-out B: ${JSON.stringify(readReplies().slice(repliesBeforeM).map((r) => [r.message_id, r.text]))}`);
    // The claim/Start of the narrowed binding confirmed exactly {A}.
    summary.multiNarrowing = "addition refused with 503 feishu_group_list_unavailable while the listing is unavailable (settings and listener kept); {A,B}→{A} accepted without proof and without confirm; released in-flight B request got the revoked receipt and no outbound row; after re-Connect B is silent and A answers";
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
  // ================================================================ S. save-and-connect (frozen contract)
  // Start state (end of phase 4): `smoke-profile` saved private_only, running
  // through an explicit Connect; `w3-second` not saved yet.
  if (!connectSupported) { summary.saveAndConnect = "unsupported on base"; record("skipped", { reason: "feishu_save_and_connect_supported absent on this Host" }); }
  else {
    const S0 = await settings(id);
    assert.equal(bindingOf(S0.body, "smoke-profile")?.scope?.mode, "private_only", "S starts from the saved private binding");
    assert.equal(bindingOf(S0.body, "smoke-profile")?.running, true, "S starts with smoke-profile running (explicit Connect from phase 4)");
    assert.equal(bindingOf(S0.body, SECOND), null, "S starts without the second bot");
    const secondShown = S0.body.profiles?.find((p) => p.name === SECOND);
    record("second_profile", { shown: secondShown ?? null });
    assert(secondShown && secondShown.app_id === SECOND_APP, `GET profiles lists the second bot with its App ID (the identity the user sees): ${JSON.stringify(secondShown)}`);

    // ---------------------------------------------------------------- S1. positive: new bot saved AND connected in one PUT
    phase = "S1 new bot saved and connected";
    const ledgerBeforeS1 = await consumers();
    // The sibling's live consumer child: its last start in the ledger. (The
    // mock's `.stop.pid` file names the NEWEST consumer, whichever profile
    // started last, so it can never identify the sibling once a second bot
    // connects.) "Not restarted" = no new start for the sibling AND this
    // very child still alive after the PUT.
    const siblingPidS1 = (await consumersFor("smoke-profile")).at(-1)?.pid ?? null;
    assert(siblingPidS1 && process.kill(siblingPidS1, 0), `S1: the sibling's consumer child is alive before the PUT (pid ${siblingPidS1})`);
    const s1 = await connectPut(id, S0.body, ["smoke-profile", SECOND]);
    record("connect_put_result", { status: s1.status, bindings: s1.body.feishu_bindings, error: s1.body.error ?? null });
    assert.equal(s1.status, 200, `S1 PUT: ${s1.status} ${JSON.stringify(s1.body).slice(0, 300)}`);
    assert.equal(s1.body.feishu_save_and_connect_supported, true, "PUT projection advertises the capability too");
    // The projection is the ONLY result surface: no summary arrays.
    for (const k of ["save_and_connect", "connected", "skipped", "failed", "connect_results"]) assert.ok(!(k in s1.body), `no ${k} summary on the wire`);
    const s1b = bindingOf(s1.body, SECOND);
    assert(s1b, `second bot saved: ${JSON.stringify(s1.body.feishu_bindings)}`);
    assert.equal(s1b.app_id, SECOND_APP, "new binding saved with the App ID resolved (and echoed) in this PUT");
    assert.equal(s1b.scope?.mode, "private_only", "a new bot starts private-only");
    assert.equal(s1b.running, true, `S1: new bot is running in the PUT response: ${JSON.stringify(s1b)}`);
    assert.equal(s1b.error, null, `S1: no error on the new bot: ${JSON.stringify(s1b)}`);
    // The unchanged sibling was not touched: still running, and its consumer
    // was not restarted (no new consumer start for it in the ledger).
    const s1a = bindingOf(s1.body, "smoke-profile");
    assert.equal(s1a?.running, true, "unchanged sibling keeps running");
    assert.equal(s1a?.scope?.mode, "private_only", "unchanged sibling keeps its scope");
    assert.equal(host.pid, pid0, "same Host PID");
    // Consumer ledger: exactly one new consumer, for the new bot; none for the sibling.
    await waitFor(async () => (await consumers()).length === ledgerBeforeS1.length + 1, "exactly one new consumer started (for the new bot)");
    const started = (await consumers()).slice(ledgerBeforeS1.length);
    assert.deepEqual(started.map((c) => [c.profile, c.fail]), [[SECOND, false]], `only the new bot's consumer was started: ${JSON.stringify(started)}`);
    assert.deepEqual((await consumersFor("smoke-profile")).map((c) => c.pid), ledgerBeforeS1.filter((c) => c.profile === "smoke-profile").map((c) => c.pid), "S1: no new consumer start for the sibling");
    assert(process.kill(siblingPidS1, 0), `S1: the sibling's consumer child is the SAME live process after the PUT (pid ${siblingPidS1})`);
    // Real traffic through the new bot's own listener: its owner's DM is
    // admitted and answered through w3-second (profile recorded per reply).
    const sinceS1 = mark(); const repliesBeforeS1 = readReplies().length;
    await event({ message_id: "om_s1_second", sender_id: "ou_owner2", chat_type: "p2p", chat_id: "oc_second", content: "w3-s1-second please" });
    await admitted("w3-s1-second");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s1_second" && r.text === "REPLY[w3-s1-second]"), "S1: reply on the second bot's own message");
    await settled(sinceS1);
    assert.equal(readReplies().slice(repliesBeforeS1).find((r) => r.message_id === "om_s1_second")?.profile, SECOND, "S1: the reply went out through the second bot");
    summary.saveAndConnectNew = "one PUT (list + flag + identity echo) saved AND connected a new bot (running:true, error:null, App ID as displayed); unchanged sibling kept running with the same consumer child; a real DM answered through the new bot";

    // ---------------------------------------------------------------- S2. unchanged stays untouched: the same list again + flag
    phase = "S2 unchanged list + flag starts nothing";
    const ledgerBeforeS2 = await consumers();
    const s2 = await connectPut(id, s1.body, ["smoke-profile", SECOND]);
    record("connect_put_result", { status: s2.status, bindings: s2.body.feishu_bindings });
    assert.equal(s2.status, 200, `S2 PUT: ${s2.status} ${JSON.stringify(s2.body).slice(0, 300)}`);
    assert.deepEqual(bindingOf(s2.body, SECOND) && [bindingOf(s2.body, SECOND).running, bindingOf(s2.body, SECOND).error], [true, null], "S2: second bot still running, no error");
    assert.deepEqual([bindingOf(s2.body, "smoke-profile").running, bindingOf(s2.body, "smoke-profile").error], [true, null], "S2: sibling still running, no error");
    assert.deepEqual(connectTargets(s1.body, ["smoke-profile", SECOND]), [], "S2: the same list names no start target");
    assert.ok(!("expected_app_ids" in connectPutBody(s1.body, ["smoke-profile", SECOND])), "S2: no echo when there is no target");
    // No new consumer at all: the window is closed by a sentinel through the
    // running listener (the Host had every chance to restart before it).
    const sinceS2 = mark();
    await event({ message_id: "om_s2_dm", sender_id: OWNER, chat_type: "p2p", chat_id: "oc_dm", content: "w3-s2-sentinel please" });
    await admitted("w3-s2-sentinel");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s2_dm" && r.text === "REPLY[w3-s2-sentinel]"), "S2: sentinel answered through the untouched listener");
    await settled(sinceS2);
    assert.deepEqual(await consumers(), ledgerBeforeS2, "S2: no consumer was started for an unchanged list");
    assert.equal(host.pid, pid0, "same Host PID");
    summary.saveAndConnectUnchanged = "the same list + flag again: 200, every binding keeps running/error, zero new consumers (ledger unchanged across a sentinel window)";

    // ---------------------------------------------------------------- S3. scope-changed existing bot (offline) connects in one PUT
    // Lead: "incl previously offline". Take the existing bot offline the way a
    // user leaves it: a LEGACY scope save (no flag) — the successful save
    // stops the binding and nothing connects it (the panel shows
    // saved/disconnected). Then change its scope WITH the flag: one action.
    phase = "S3 scope-changed offline bot connects";
    const s3setup = await scopePut(id, (await settings(id)).body, "private_and_group", "oc_group_b");
    assert.equal(s3setup.status, 200, `S3 legacy save (expand to B): ${s3setup.status} ${JSON.stringify(s3setup.body).slice(0, 300)}`);
    const s3off = bindingOf(s3setup.body, "smoke-profile");
    assert.deepEqual([s3off?.scope?.mode, s3off?.scope?.chat_id, s3off?.running], ["private_and_group", "oc_group_b", false], `S3: the legacy save left the bot saved but offline: ${JSON.stringify(s3off)}`);
    assert.equal(bindingOf(s3setup.body, SECOND)?.running, true, "S3: the other bot keeps running through the legacy save");
    const S3 = await settings(id);
    assert.equal(bindingOf(S3.body, "smoke-profile")?.running, false, "S3: GET confirms offline");
    const ledgerBeforeS3 = await consumers();
    const s3edit = await connectPut(id, S3.body, ["smoke-profile", SECOND], [["smoke-profile", draftScope(["oc_group_b", "oc_group_a"])]]);
    record("connect_put_result", { status: s3edit.status, bindings: s3edit.body.feishu_bindings });
    assert.equal(s3edit.status, 200, `S3 PUT: ${s3edit.status} ${JSON.stringify(s3edit.body).slice(0, 300)}`);
    const s3a = bindingOf(s3edit.body, "smoke-profile");
    assert.deepEqual(wireScope(s3a?.scope), { mode: "private_and_groups", chat_ids: ["oc_group_a", "oc_group_b"] }, `S3: scope changed and saved: ${JSON.stringify(s3a?.scope)}`);
    assert.equal(s3a?.running, true, `S3: the offline, scope-changed bot connected in the same PUT: ${JSON.stringify(s3a)}`);
    assert.equal(s3a?.error, null, `S3: no error: ${JSON.stringify(s3a)}`);
    assert.equal(bindingOf(s3edit.body, SECOND)?.running, true, "S3: the untouched sibling keeps running (not restarted, below)");
    assert.equal(host.pid, pid0, "same Host PID");
    // The echo named exactly the changed target with its displayed (saved) App ID; the sibling needed no entry.
    const s3body = connectPutBody(S3.body, ["smoke-profile", SECOND], [["smoke-profile", draftScope(["oc_group_b", "oc_group_a"])]]);
    assert.deepEqual(s3body.expected_app_ids, { "smoke-profile": "cli_smoke" }, "S3: identity echo for the scope-changed target only");
    assert.equal(s3body.feishu_scopes[0].confirm_group, true, "S3: adding A keeps the group consent in the same PUT");
    // Consumer ledger: one new consumer for the changed bot, none for the sibling.
    await waitFor(async () => (await consumers()).length === ledgerBeforeS3.length + 1, "S3: exactly one new consumer");
    assert.deepEqual((await consumers()).slice(ledgerBeforeS3.length).map((c) => [c.profile, c.fail]), [["smoke-profile", false]], "S3: the consumer started for the changed bot only");
    // Real @ in the newly authorized group A (added by this PUT) is admitted and answered; nothing else.
    const sinceS3 = mark(); const repliesBeforeS3 = readReplies().length;
    await event({ message_id: "om_s3_group", sender_id: OWNER, chat_type: "group", chat_id: "oc_group_a", content: "@Fixture Bot w3-s3-group please", mentions: mention() });
    await admitted("w3-s3-group");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s3_group" && r.text === "REPLY[w3-s3-group]"), "S3: group @ answered under the scope connected in the same PUT");
    await settled(sinceS3);
    assert.deepEqual(readReplies().slice(repliesBeforeS3).map((r) => [r.message_id, r.profile]), [["om_s3_group", "smoke-profile"]], "S3: exactly one reply, on the group message, through the changed bot");
    summary.saveAndConnectScopeChanged = "a previously OFFLINE binding (legacy scope save ⇒ saved, not running) whose scope changed was connected by the same PUT (running:true under the new authority, identity echo = displayed saved App ID, consent in the same PUT, one new consumer); a real @ in the added group answered; sibling untouched";

    // ---------------------------------------------------------------- S3b. new bot + group selection in ONE PUT (direct new-bot setup)
    // Lead: "new binding + groups same PUT for direct new-bot setup". The new
    // bot must be RUNNING under the selected group (not merely saved with
    // it): the activation must use the settled group scope, and a real @ in
    // the selected group is answered. Remove the second bot first so this is
    // a genuinely new binding.
    phase = "S3b new bot + group in one PUT";
    const s3bRm = await connectPut(id, (await settings(id)).body, ["smoke-profile"]);
    assert.equal(bindingOf(s3bRm.body, SECOND), null, `S3b: second bot removed for a fresh add: ${JSON.stringify(s3bRm.body.feishu_bindings)}`);
    const S3b = await settings(id);
    assert.equal(bindingOf(S3b.body, SECOND), null, "S3b: GET confirms it is not saved");
    const ledgerBeforeS3b = await consumers();
    const s3bBody = connectPutBody(S3b.body, ["smoke-profile", SECOND], [[SECOND, draftScope(["oc_group_b"])]]);
    assert.deepEqual(s3bBody.expected_app_ids, { [SECOND]: SECOND_APP }, "S3b: identity echo for the new target (its displayed local-profile App ID)");
    assert.equal(s3bBody.feishu_scopes[0].confirm_group, true, "S3b: the group selection carries its consent in the same PUT");
    const s3b = await connectPut(id, S3b.body, ["smoke-profile", SECOND], [[SECOND, draftScope(["oc_group_b"])]]);
    record("connect_put_result", { status: s3b.status, bindings: s3b.body.feishu_bindings });
    assert.equal(s3b.status, 200, `S3b PUT: ${s3b.status} ${JSON.stringify(s3b.body).slice(0, 300)}`);
    const s3bb = bindingOf(s3b.body, SECOND);
    assert.deepEqual([s3bb?.app_id, wireScope(s3bb?.scope)], [SECOND_APP, { mode: "private_and_group", chat_id: "oc_group_b" }], `S3b: saved with its App ID and the selected group: ${JSON.stringify(s3bb)}`);
    assert.equal(s3bb?.running, true, `S3b: the new bot is RUNNING under the selected group (activation used the settled scope, not private-only): ${JSON.stringify(s3bb)}`);
    assert.equal(s3bb?.error, null, `S3b: no error: ${JSON.stringify(s3bb)}`);
    assert.equal(bindingOf(s3b.body, "smoke-profile")?.running, true, "S3b: sibling untouched");
    assert.equal(host.pid, pid0, "same Host PID");
    await waitFor(async () => (await consumers()).length === ledgerBeforeS3b.length + 1, "S3b: exactly one new consumer");
    assert.deepEqual((await consumers()).slice(ledgerBeforeS3b.length).map((c) => [c.profile, c.fail]), [[SECOND, false]], "S3b: the consumer started for the new bot only");
    // The new audience WORKS: the second bot's owner @-mentions it in the
    // selected group B and gets the reply on that message, through w3-second.
    // (The mock lists B as joined, so the same-save proof passes; C is joined
    // but unselected and stays silent.)
    const sinceS3b = mark(); const repliesBeforeS3b = readReplies().length; const admittedBeforeS3b = (await admittedTags()).length;
    await event({ message_id: "om_s3b_group", sender_id: "ou_owner2", chat_type: "group", chat_id: "oc_group_b", content: "@Fixture Bot w3-s3b-group please", mentions: [{ id: "ou_bot2", key: "@_user_1", name: "Second Bot" }] });
    await event({ message_id: "om_s3b_c", sender_id: "ou_owner2", chat_type: "group", chat_id: "oc_group_c", content: "@Fixture Bot w3-s3b-c please", mentions: [{ id: "ou_bot2", key: "@_user_1", name: "Second Bot" }] });
    await event({ message_id: "om_s3b_dm", sender_id: "ou_owner2", chat_type: "p2p", chat_id: "oc_second", content: "w3-s3b-dm please" });
    await admitted("w3-s3b-dm");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s3b_group" && r.text === "REPLY[w3-s3b-group]"), "S3b: @ in the SELECTED group answered through the new bot");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s3b_dm" && r.text === "REPLY[w3-s3b-dm]"), "S3b: DM to the new bot answered (window closed)");
    await settled(sinceS3b);
    assert.deepEqual((await admittedTags()).slice(admittedBeforeS3b).sort(), ["w3-s3b-dm", "w3-s3b-group"], `S3b: selected group admitted, unselected C not: ${JSON.stringify((await admittedTags()).slice(admittedBeforeS3b))}`);
    assert.deepEqual(readReplies().slice(repliesBeforeS3b).map((r) => [r.message_id, r.profile]).sort(), [["om_s3b_dm", SECOND], ["om_s3b_group", SECOND]], "S3b: replies only on the two admitted messages, through the new bot");
    assert(!readReplies().slice(repliesBeforeS3b).some((r) => r.message_id === "om_s3b_c"), "S3b: nothing for the unselected group");
    summary.saveAndConnectNewWithGroup = "one PUT added a new bot WITH a selected group (consent in the same PUT, echo = displayed App ID): saved with that scope AND running (activation under the settled scope); the owner's @ in the selected group answered through the new bot, the joined-but-unselected group silent, DM works";

    // ---------------------------------------------------------------- S4. explicit failure projection: saved, not running, code shown
    phase = "S4 failed start projected per binding";
    await consumerFail(SECOND);
    // Remove the second bot (legacy save → revoked), then re-add it WITH the flag while its consumer dies at startup.
    const S4 = await settings(id);
    const s4rm = await connectPut(id, S4.body, ["smoke-profile"]);
    assert.equal(s4rm.status, 200, `S4 remove: ${s4rm.status}`);
    assert.equal(bindingOf(s4rm.body, SECOND), null, "S4: second bot removed (remove-only PUT with the flag starts nothing)");
    await consumerFail(SECOND);
    const ledgerBeforeS4 = await consumers();
    const connectLinesBeforeS4 = (await runtimeLogLines("external_access_connect")).length;
    const s4 = await connectPut(id, s4rm.body, ["smoke-profile", SECOND]);
    record("connect_put_result", { status: s4.status, bindings: s4.body.feishu_bindings });
    assert.equal(s4.status, 200, `S4 PUT (persist succeeded; the START failed): ${s4.status} ${JSON.stringify(s4.body).slice(0, 300)}`);
    const s4b = bindingOf(s4.body, SECOND);
    assert(s4b, "S4: the failed binding is SAVED");
    assert.equal(s4b.app_id, SECOND_APP, "S4: saved with its App ID");
    assert.equal(s4b.running, false, `S4: saved but NOT running: ${JSON.stringify(s4b)}`);
    assert(typeof s4b.error === "string" && s4b.error.startsWith("feishu_"), `S4: the activation code is shown on the binding: ${JSON.stringify(s4b)}`);
    record("s4_failure_code", { error: s4b.error });
    // The sibling keeps running; the Host did not restart it; same PID.
    assert.equal(bindingOf(s4.body, "smoke-profile")?.running, true, "S4: the sibling keeps running through the failed start");
    assert.equal(host.pid, pid0, "same Host PID");
    await waitFor(async () => (await consumersFor(SECOND)).some((c) => c.fail && !ledgerBeforeS4.some((o) => o.pid === c.pid)), "S4: the failing consumer start is in the ledger");
    // GET (not the PUT body) is the truth after the fact: still saved, still not running, same code.
    const s4get = await settings(id);
    assert.deepEqual([bindingOf(s4get.body, SECOND)?.running, bindingOf(s4get.body, SECOND)?.error], [false, s4b.error], "S4: GET shows the same saved-but-disconnected state");
    // The Host's own per-start record: one fresh `external_access_connect` line whose outcome is the SAME code the row shows (no identities on the line).
    const connectFresh = await waitFor(async () => { const now = await runtimeLogLines("external_access_connect"); return now.length > connectLinesBeforeS4 ? now.slice(connectLinesBeforeS4) : null; }, "S4: one external_access_connect line for the failed start", 15000);
    record("s4_connect_log", { fresh: connectFresh });
    assert.equal(connectFresh.length, 1, `S4: exactly one start was attempted: ${JSON.stringify(connectFresh)}`);
    assert(connectFresh[0].includes(`"outcome":"${s4b.error}"`), `S4: the start's outcome equals the binding's error (${s4b.error}): ${connectFresh[0]}`);
    await consumerFail(null);
    summary.saveAndConnectFailure = `a start that fails leaves the binding saved (App ID kept), running:false, error:${s4b.error}; sibling untouched; GET agrees with the PUT projection`;

    // ---------------------------------------------------------------- S5. retry = the existing targeted Connect (never a replayed PUT)
    phase = "S5 retry via existing Connect";
    await armFreshConsumer();
    const offer5 = await claim();
    const item5s = offer5.body.items?.find((i) => i.session_id === id && i.profile === SECOND && i.feishu);
    assert(offer5.status === 200 && item5s, `S5: the failed binding is offered for recovery: ${offer5.status} ${JSON.stringify(offer5.body.items ?? offer5.body).slice(0, 300)}`);
    const start5 = await claim(startBody(id, SECOND, offer5.body.ticket, offer5.body.mem_epoch, item5s.scope));
    record("start_command", { body: startBody(id, "REDACTED-SESSION", "REDACTED-TICKET", offer5.body.mem_epoch, item5s.scope), profile: SECOND });
    assert(start5.status === 200 && start5.body.feishu_running === true, `S5: retry Start connects the failed binding: ${start5.status} ${JSON.stringify(start5.body).slice(0, 200)}`);
    const s5 = await settings(id);
    assert.deepEqual([bindingOf(s5.body, SECOND)?.running, bindingOf(s5.body, SECOND)?.error], [true, null], `S5: connected, error cleared: ${JSON.stringify(bindingOf(s5.body, SECOND))}`);
    assert.equal(bindingOf(s5.body, "smoke-profile")?.running, true, "S5: sibling untouched by the retry");
    assert.equal(host.pid, pid0, "same Host PID");
    // A replayed identical PUT (the saved list AND the saved scope) names no
    // target: nothing is started, nothing refused. The scope comes from the
    // GET projection (the client's picture of what is saved).
    const ledgerBeforeS5 = await consumers();
    const savedScopes = (body) => bindingsOf(body).map((b) => [b.profile, wireScope(b.scope)]);
    const replayBody = connectPutBody(s5.body, ["smoke-profile", SECOND], savedScopes(s5.body));
    assert.deepEqual(connectTargets(s5.body, ["smoke-profile", SECOND], savedScopes(s5.body)), [], "S5: the replay names no start target (same list, same scopes)");
    assert.ok(!("expected_app_ids" in replayBody), "S5: the replay carries no echo (no target)");
    const s5replay = await connectPutRaw(id, s5.body, replayBody);
    assert.equal(s5replay.status, 200, `S5: a replayed PUT is not an error: ${s5replay.status} ${JSON.stringify(s5replay.body).slice(0, 200)}`);
    assert.deepEqual(savedScopes(s5replay.body), savedScopes(s5.body), "S5: the replay changed no scope");
    assert.deepEqual(await consumers(), ledgerBeforeS5, "S5: the replay started nothing");
    summary.saveAndConnectRetry = "retry = existing claim/Start on the failed binding (offered, connected, error cleared); a replayed identical PUT names no target and starts nothing";

    // ---------------------------------------------------------------- S6. refusals before persist
    phase = "S6 refusals";
    const S6 = await settings(id);
    const ledgerBeforeS6 = await consumers();
    // Flag with no binding content.
    const r1 = await connectPutRaw(id, S6.body, connectFlagWithoutBindings(S6.body));
    record("connect_refused", { what: "flag without bindings", status: r1.status, code: r1.body?.error ?? null });
    assert.equal(r1.status, 422, `flag without bindings: 422, got ${r1.status} ${JSON.stringify(r1.body).slice(0, 200)}`);
    assert.equal(r1.body?.error, "save_and_connect_without_bindings", `flag without bindings code: ${JSON.stringify(r1.body)}`);
    // Missing identity echo for a scope-changed target (sibling scope change on smoke-profile: group A → private).
    const noEcho = connectPutBody(S6.body, ["smoke-profile", SECOND], [["smoke-profile", draftScope([])]]);
    delete noEcho.expected_app_ids;
    const r2 = await connectPutRaw(id, S6.body, noEcho);
    record("connect_refused", { what: "missing expected_app_ids", status: r2.status, code: r2.body?.error ?? null });
    assert.equal(r2.status, 422, `missing echo: 422, got ${r2.status} ${JSON.stringify(r2.body).slice(0, 200)}`);
    assert.equal(r2.body?.error, "feishu_app_id_expected", `missing echo code: ${JSON.stringify(r2.body)}`);
    // A stale tab's echo (displays App A, the saved row is App B): refused, nothing saved.
    const stale = connectPutBody(S6.body, ["smoke-profile", SECOND], [["smoke-profile", draftScope([])]]);
    stale.expected_app_ids = { "smoke-profile": "cli_stale_tab" };
    const r3 = await connectPutRaw(id, S6.body, stale);
    record("connect_refused", { what: "stale tab identity", status: r3.status, code: r3.body?.error ?? null });
    assert.equal(r3.status, 409, `stale identity: 409, got ${r3.status} ${JSON.stringify(r3.body).slice(0, 200)}`);
    assert.equal(r3.body?.error, "feishu_profile_mismatch", `stale identity code: ${JSON.stringify(r3.body)}`);
    // More than four start targets: five VALID local bots in one PUT (the fake
    // CLI lists them, so name resolution cannot be what refuses). The count
    // check runs BEFORE the persist: nothing saved, nothing started.
    const fiveNames = Object.keys(EXTRA);
    const S6five = await settings(id);
    assert.deepEqual(S6five.body.profiles?.filter((p) => fiveNames.includes(p.name)).map((p) => p.app_id), fiveNames.map((n) => EXTRA[n]), "S6: GET lists the five extra bots with their App IDs (resolvable names)");
    const fiveBody = connectPutBody(S6five.body, ["smoke-profile", SECOND, ...fiveNames]);
    assert.equal(connectTargets(S6five.body, ["smoke-profile", SECOND, ...fiveNames]).length, MAX_CONNECT_TARGETS + 1, "five new names are five start targets (one over the bound)");
    assert.deepEqual(fiveBody.expected_app_ids, EXTRA, "S6: the client echoes all five displayed App IDs (nothing else is missing)");
    const r4 = await connectPutRaw(id, S6five.body, fiveBody);
    record("connect_refused", { what: "five start targets", status: r4.status, code: r4.body?.error ?? null });
    assert.equal(r4.status, 422, `five targets: 422, got ${r4.status} ${JSON.stringify(r4.body).slice(0, 200)}`);
    assert.equal(r4.body?.error, "feishu_connect_limit", `five targets: feishu_connect_limit, got ${JSON.stringify(r4.body)}`);
    // Every refusal: nothing persisted, nothing started, listeners untouched.
    const S6after = await settings(id);
    assert.deepEqual(S6after.body.feishu_bindings.map((b) => [b.profile, b.app_id, b.running, b.error]), S6.body.feishu_bindings.map((b) => [b.profile, b.app_id, b.running, b.error]), "S6: refusals changed no binding (saved list, App IDs, running, error)");
    assert.deepEqual(await consumers(), ledgerBeforeS6, "S6: refusals started no consumer");
    assert.equal(host.pid, pid0, "same Host PID");
    summary.saveAndConnectRefusals = `flag without bindings → 422 save_and_connect_without_bindings; missing echo → 422 feishu_app_id_expected; stale identity → 409 feishu_profile_mismatch; five VALID start targets → 422 feishu_connect_limit; nothing persisted or started`;

    // ---------------------------------------------------------------- S7. dropped client: accepted work still finishes
    // Hold the new consumer's readiness (per-target gate) so the activation is
    // provably in flight; abort the HTTP request; the transport must report the
    // cancel (the promise rejects) while the gate is still held; release the
    // gate and watch the OWNED task finish: GET shows running with exactly one
    // consumer, and the runtime log gains a fresh `ok_detached` PUT line after
    // a checkpoint taken before the abort (an older line can never satisfy it).
    phase = "S7 dropped client";
    const S7 = await settings(id);
    const s7rm = await connectPut(id, S7.body, ["smoke-profile"]);
    assert.equal(bindingOf(s7rm.body, SECOND), null, "S7: second bot removed for a fresh add");
    await readyGate(SECOND);
    const ledgerBeforeS7 = (await consumers()).length;
    const putLinesBefore = (await runtimeLogLines("external_access_put")).length;
    const controller = new AbortController();
    const body7 = connectPutBody(s7rm.body, ["smoke-profile", SECOND]);
    assert.deepEqual(body7.expected_app_ids, { [SECOND]: SECOND_APP }, "S7: echo for the one start target");
    record("connect_put_command", { body: body7, drop: true });
    let put7settled = false;
    const put7 = fetch(`${base}${settingsPath(id)}`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify(body7), signal: controller.signal })
      .then((r) => r.status, (e) => `rejected:${e.name}`).finally(() => { put7settled = true; });
    // Activation in flight = the consumer child exists (the Host spawned it
    // under the gate); the request is still open.
    await waitFor(async () => (await consumers()).length > ledgerBeforeS7, "S7: activation started (consumer child exists) while the client is attached");
    const started7 = (await consumers()).slice(ledgerBeforeS7);
    assert.deepEqual(started7.map((c) => [c.profile, c.fail]), [[SECOND, false]], `S7: the held start is the new bot's consumer: ${JSON.stringify(started7)}`);
    assert.equal(put7settled, false, "S7: the PUT is still pending while the gate holds the start");
    controller.abort();
    const put7result = await put7;
    record("dropped_put", { result: put7result });
    assert.equal(put7result, "rejected:AbortError", `S7: the transport reported the cancelled request: ${put7result}`);
    // Checkpoint AFTER the cancel: any ok_detached line must be newer than this.
    const putLinesAtAbort = (await runtimeLogLines("external_access_put"));
    await readyGate(null);
    const s7 = await waitFor(async () => { const g = await settings(id); return bindingOf(g.body, SECOND)?.running === true ? g : null; }, "S7: GET shows the second bot running after the client dropped and the gate released", 30000);
    assert.equal(bindingOf(s7.body, SECOND)?.error, null, "S7: no error on the detached activation");
    assert.equal(bindingOf(s7.body, "smoke-profile")?.running, true, "S7: sibling untouched");
    assert.equal(host.pid, pid0, "same Host PID");
    assert.equal((await consumers()).length, ledgerBeforeS7 + 1, `S7: exactly one consumer for the detached add: ${JSON.stringify((await consumers()).slice(ledgerBeforeS7))}`);
    // The owned task's own record, and the Host-side proof that the HTTP
    // future was gone while the task finished: a FRESH `external_access_put`
    // line with outcome `ok_detached`, newer than the checkpoint taken after
    // the transport reported the cancel (an older line can never satisfy it).
    const fresh = await waitFor(async () => { const now = await runtimeLogLines("external_access_put"); return now.length > putLinesAtAbort.length ? now.slice(putLinesAtAbort.length) : null; }, "S7: the owned task wrote its external_access_put line after the abort", 15000);
    record("s7_put_log", { fresh });
    const detached = fresh.find((l) => l.includes('"ok_detached"'));
    // `ok` here would mean the Host's HTTP stack completed the handler before
    // the cancel reached it: the accepted work still finished (GET + one
    // consumer above), but the detached path itself was not exercised — a
    // harness limitation to consult QA about, never silently passed.
    assert(detached, `S7: the PUT line after the cancel must be ok_detached (got ${JSON.stringify(fresh)}); if the transport does not cancel the handler on this stack, consult QA before changing this assertion`);
    summary.saveAndConnectDroppedClient = "gate-held start, client aborted (transport rejected AbortError while the gate still held), released: owned task finished (GET running, exactly one consumer, a fresh external_access_put ok_detached after the checkpoint), DM answered";
    // The detached binding really works: its owner's DM is answered.
    const sinceS7 = mark();
    await event({ message_id: "om_s7_second", sender_id: "ou_owner2", chat_type: "p2p", chat_id: "oc_second", content: "w3-s7-second please" });
    await admitted("w3-s7-second");
    await waitFor(() => readReplies().some((r) => r.message_id === "om_s7_second" && r.text === "REPLY[w3-s7-second]"), "S7: DM answered through the detached binding");
    await settled(sinceS7);
    record("phase_done", { ...summary });
  }
  console.log(`PASS feishu group scope smoke ${JSON.stringify(summary)}`);
} catch (error) {
  record("failure", { message: String(error?.message ?? error).slice(0, 3000) });
  throw error;
} finally {
  await flush();
  await stop();
}
