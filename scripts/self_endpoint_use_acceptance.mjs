// Real-Host acceptance for self and cross-Agent `self endpoint use`.
//
// Runs the real `timem` binary (an isolated MEM and port, two model endpoints
// that both point at an in-process fake OpenAI-compatible model), drives the
// Agent through the WebUI WebSocket protocol, and proves:
//   S1 read      : `self get` reports the active endpoint, effective reasoning
//                  level, the Agent's override and the allowed levels, and
//                  never leaks the endpoint secret / base URL.
//   S2 decline   : a cross-Agent switch asks for exactly one confirmation; declining
//                  leaves the active endpoint and override untouched.
//   S3 self      : direct self-switch switches to the target in one step, applies the
//                  requested reasoning override, and the returned `current`
//                  read-back names the target and the override (no secrets).
//   S4 effective : the very next model request is sent with the target
//                  endpoint's model and the requested reasoning effort.
//   S5 restart   : after a Host restart on the same MEM the switch and the
//                  override are still in effect.
//   S6 list pages: `self endpoint list` is paged and does not grow `self get`.
//   S7 bystander : a second Agent bound to the same source endpoint keeps
//                  its route, override and reasoning after the switch.
//   S8 approve   : accepting a cross-Agent change updates only its target.
//   A1 bearer    : every real model request carries the secret of the endpoint
//                  that owns the requested model (both share one URL).
//
// Usage: node scripts/self_endpoint_use_acceptance.mjs <path-to-timem>
import { createServer } from "node:http";
import { mkdtemp, rm, readFile } from "node:fs/promises";
import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = process.argv[2] && resolve(process.argv[2]);
if (!binary) { console.error("usage: node scripts/self_endpoint_use_acceptance.mjs <path-to-timem>"); process.exit(2); }

const PORT = Number(process.env.TIMEM_ENDPOINT_TEST_PORT ?? 18531);
const localBase = `http://127.0.0.1:${PORT}`;
const ENDPOINT_CONFIRM = "core.user.endpoint.request";
const SECRET_A = "SECRET_KEY_A_7f3a";
const SECRET_B = "SECRET_KEY_B_9c1e";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(`assert: ${m}`); };
const exec = promisify(execFile);

// ---------------------------------------------------------------- fake model
// Native tool calling. Each scenario is selected by a marker in the latest
// user message; the model runs exactly one CLI command per turn, then the
// next turn finishes. Every CLI output is parsed and recorded so the driver
// can assert on what the Agent actually saw.
const seen = { lastRequestBody: null, cliOutputs: [], toolTexts: [], requestsByModel: new Map() };
let revisionsBefore = {}; // shared definition revisions captured before the switch (S6)
let scenarioState = {};
const parseCli = (text) => {
  // Tool results arrive as {"action_result":{"tool_output":{"stdout":"<json>"}}}
  // (the JSON string is escaped inside). Unwrap one level, then parse the
  // last {...} object on the payload; non-JSON CLI output is kept as text.
  let candidate = text;
  try {
    const outer = JSON.parse(text);
    // run_bash reports JSON on stdout when the CLI exits 0 and on stderr when
    // it exits non-zero (a declined confirmation is such a case).
    const out = outer?.action_result?.tool_output;
    const stream = typeof out?.stdout === "string" && out.stdout.trim() ? out.stdout : out?.stderr;
    if (typeof stream === "string") candidate = stream;
    else if (outer && typeof outer === "object") return outer;
  } catch { /* plain text */ }
  for (const line of candidate.split("\n").map((l) => l.trim()).filter(Boolean).reverse()) {
    const start = line.indexOf("{");
    if (start >= 0) { try { return JSON.parse(line.slice(start)); } catch { /* keep looking */ } }
  }
  const m = candidate.match(/\{[\s\S]*\}/);
  if (m) { try { return JSON.parse(m[0]); } catch { /* not json */ } }
  return null;
};
const model = createServer(async (req, res) => {
  if (req.url === "/releases/latest") { res.writeHead(404).end(); return; }
  let body = ""; for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
  const parsed = JSON.parse(body);
  // Same URL serves both endpoints: the bearer must be the secret of the
  // endpoint that owns this model (model-a → ep-a, model-b → ep-b). Only a
  // mismatch label is recorded; the secret itself is never logged.
  const expectedKey = parsed.model === "model-a" ? SECRET_A : parsed.model === "model-b" ? SECRET_B : null;
  const authorization = String(req.headers.authorization ?? "");
  if (expectedKey === null || authorization !== `Bearer ${expectedKey}`) {
    seen.authMismatch = seen.authMismatch ?? [];
    seen.authMismatch.push({ n: (seen.requestCount ?? 0) + 1, model: parsed.model, expected: expectedKey === null ? "unknown-model" : expectedKey === SECRET_A ? "ep-a" : "ep-b", got: authorization.startsWith("Bearer ") ? "bearer-of-other-endpoint" : authorization === "" ? "none" : "non-bearer" });
  }
  seen.lastRequestBody = parsed;
  seen.requestCount = (seen.requestCount ?? 0) + 1;
  // One ledger row per real outbound request so the driver can prove WHICH
  // request first carried the new endpoint (tool continuation included).
  seen.requests = seen.requests ?? [];
  seen.requests.push({
    n: seen.requestCount, model: parsed.model, effort: parsed.reasoning_effort ?? null,
  });
  const messages = parsed.messages ?? [];
  seen.requestsByModel.set(parsed.model, (seen.requestsByModel.get(parsed.model) ?? 0) + 1);
  const toolCall = (name, args, id) => ({ id, type: "function", function: { name, arguments: JSON.stringify(args) } });
  // The driver's submit is the anchor. After an accepted endpoint switch the
  // runtime appends a "runtime config changed" user notice after the tool
  // result, so the LAST user message is not the turn's input.
  const lastUser = [...messages].reverse().find((m) => m.role === "user" && (typeof m.content === "string" ? m.content : JSON.stringify(m.content ?? "")).includes("SELF_ENDPOINT_USE"));
  const userText = typeof lastUser?.content === "string" ? lastUser.content : JSON.stringify(lastUser?.content ?? "");
  // Tool results of THIS turn only (after the latest user message): the
  // history carries every earlier turn's tool messages too, and re-recording
  // them would misattribute outputs to the current scenario.
  const userIdx = messages.lastIndexOf(lastUser);
  const toolMsgs = messages.slice(userIdx + 1).filter((m) => m.role === "tool");
  seen.requests.at(-1).hasToolResult = toolMsgs.length > 0;
  for (const t of toolMsgs) {
    const text = typeof t.content === "string" ? t.content : JSON.stringify(t.content);
    let raw = text;
    try { const o = JSON.parse(text); const out = o?.action_result?.tool_output; const so = typeof out?.stdout === "string" && out.stdout.trim() ? out.stdout : out?.stderr; if (typeof so === "string") raw = so; } catch { /* plain */ }
    if (!seen.toolTexts.some((x) => x === raw)) seen.toolTexts.push(raw);
    const json = parseCli(text);
    if (json && typeof json === "object") seen.cliOutputs.push({ scenario: scenarioState.name, json, raw });
  }
  const turnHasToolResult = toolMsgs.length > 0;
  const marker = (name) => userText.includes(`SELF_ENDPOINT_USE ${name}`);
  let call;
  if (turnHasToolResult) {
    // Turn is done: a final assistant message closes it (the reference fake
    // server always ends with task_finished; here the plain-text answer is
    // enough because no further tool result is required).
    call = toolCall("task_finished", { summary: `${scenarioState.name ?? "done"}:done` }, "call_fin");
  } else if (marker("read")) call = toolCall("run_bash", { cmd: '"$TIMEM_CLI" self get', timeout_ms: 20000 }, "call_get");
  else if (marker("list")) call = toolCall("run_bash", { cmd: '"$TIMEM_CLI" self endpoint list', timeout_ms: 20000 }, "call_list");
  else if (marker("use")) {
    const target = userText.match(/SELF_ENDPOINT_USE use (\S+)/)?.[1] ?? "ep-b";
    const level = userText.match(/level=(\S+)/)?.[1];
    const reasoning = level ? ` reasoning_effort ${level}` : "";
    const agent = userText.match(/agent=(id_[a-z0-9]+)\b/)?.[1];
    call = toolCall("run_bash", { cmd: `"$TIMEM_CLI" self endpoint use ${target}${reasoning}${agent ? ` --agent ${agent}` : ""}`, timeout_ms: 20000 }, "call_use");
  } else call = toolCall("task_finished", { summary: "SELF_ENDPOINT_USE_OK" }, "call_fin");
  const payload = {
    choices: [{ message: { role: "assistant", content: null, tool_calls: [call] }, finish_reason: "tool_calls" }],
    usage: { prompt_tokens: Math.max(1, Math.floor(body.length / 4)), completion_tokens: 8, total_tokens: Math.max(2, Math.floor(body.length / 4) + 8) },
  };
  res.writeHead(200, { "Content-Type": "application/json" });
  res.end(JSON.stringify(payload));
});

await new Promise((resolve_) => model.listen(0, "127.0.0.1", resolve_));

// ------------------------------------------------------------------- helpers
const endpoint = (id, modelId) => ({
  id, name: id, model: modelId, api_protocol: "openai-compatible", response_protocol: "xml",
  base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: id === "ep-a" ? SECRET_A : SECRET_B,
  max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true,
  // Shared default level per endpoint; the Agent's override (self endpoint use
  // ... reasoning_effort <level>) must be one of the allowed levels.
  reasoning_effort: id === "ep-a" ? "medium" : "low",
  requirements: { version: 1, allowed_reasoning: ["low", "medium", "high"] },
});

async function startHost(mem) {
  const args = ["--no-open", "--space", mem, "--port", String(PORT)];
  const host = spawn(binary, args, {
    cwd: mem,
    env: { PATH: process.env.PATH, HOME: mem, USERPROFILE: mem, XDG_RUNTIME_DIR: mem, TIMEM_NO_INDEPENDENT_SCOPE: "1", TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_UPGRADE_BASE_URL: `http://127.0.0.1:${model.address().port}`, TIMEM_MODEL: "model-a", TIMEM_WORK_INSTRUCTIONS: "off" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let logs = "";
  const record = (chunk) => { logs = (logs + chunk).slice(-65536); };
  host.stdout.on("data", record); host.stderr.on("data", record);
  const redact = (t) => t.replaceAll(/\?token=[0-9a-f]+/gi, "?token=[redacted]");
  const waitFor = async (check, what, ms = 30000) => { const end = Date.now() + ms; let last; while (Date.now() < end) { try { const v = await check(); if (v) return v; } catch (e) { last = e; } await sleep(100); } throw new Error(`timeout: ${what}\n${redact(logs).split("\n").filter((l) => !/resource_caps|config_error|scope_isolation/.test(l)).slice(-8).join("\n")}\n${last ?? ""}`); };
  const closed = new Promise((resolve_) => host.once("close", resolve_));
  host.on("error", (error) => { logs += String(error); });
  const stop = async () => {
    ws?.close(); host.kill("SIGTERM");
    const killer = setTimeout(() => host.kill("SIGKILL"), 5000);
    try { await closed; } finally { clearTimeout(killer); }
  };
  let ws; let inbox = [];
  try {
    const ownPort = await waitFor(() => logs.match(/http:\/\/127\.0\.0\.1:(\d+)\//)?.[1], 'own Host URL');
    assert(ownPort === String(PORT), 'isolated Host port mismatch');
    await waitFor(async () => (await fetch(`${localBase}/api/health`, { signal: AbortSignal.timeout(2000) })).ok, 'Host health');
    ws = new WebSocket(`ws://127.0.0.1:${PORT}/ws`);
    ws.addEventListener("message", async ({ data }) => {
      const buf = Buffer.from(typeof data === "string" ? data : await data.arrayBuffer());
      const text = buf.subarray(0, 4).toString("latin1") === "GZ1\n"
        ? Buffer.from(await new Response(new Blob([buf.subarray(4)]).stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer()).toString("utf8")
        : buf.toString("utf8");
      const e = JSON.parse(text); const ev = e.type === "semantic_event" ? e.event : e; inbox.push(ev);
    });
    await new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", rej, { once: true }); });
    const send = (command) => ws.send(JSON.stringify(command));
    await waitFor(() => inbox.some((e) => e.type === "hello" && e.snapshot?.server?.restoring !== true), "restore");
    return { host, logs: () => logs, redact, waitFor, stop, send, inbox: () => inbox };
  } catch (error) { await stop(); throw error; }
}

// Wait for the one endpoint confirmation topic and answer it once.
const eventsDump = (h) => JSON.stringify(h.inbox()
  .filter((e) => /turn_|command_ack|session_|host_error/.test(e.type))
  .map((e) => [e.type, e.status ?? null, e.turn?.state ?? e.state ?? null, e.turn?.user_entries?.map((u) => u.delivery_state) ?? null, e.error ?? e.message ?? e.session?.state ?? null])
  .slice(0, 14));
const topicsDump = (h) => JSON.stringify(h.inbox()
  .filter((e) => /topic|decision|confirm|approval/i.test(e.type) || JSON.stringify(e).includes("endpoint.request"))
  .map((e) => ({ type: e.type, topic: e.event?.topic?.name ?? e.payload?.topic?.name ?? e.topic_name, payload_keys: e.event?.payload ? Object.keys(e.event.payload) : e.payload ? Object.keys(e.payload) : undefined }))
  .slice(0, 6));
async function answerConfirmation(h, decision, sessionId, beforeReply, since) {
  // The confirmation must arrive before the turn ends; a CLI error before the
  // confirmation (unknown target, unsupported level, no active Agent) ends the
  // turn without any topic and is reported with the CLI text.
  let cliAtTimeout = "";
  const request = await h.waitFor(() => {
    const topic = h.inbox().slice(since).find((e) => e.session_id === sessionId && e.type === "core_topic" && e.event?.topic?.name === ENDPOINT_CONFIRM);
    if (topic) {
      return {
        session_id: topic.session_id, worker_id: topic.event.worker_id,
        request_id: topic.event.payload?.request_id,
        message: topic.event.payload?.request?.message ?? "", attributes: topic.event.topic.attributes,
      };
    }
    if (h.inbox().slice(since).some((e) => e.type === "turn_finished" && e.session_id === sessionId)) {
      cliAtTimeout = seen.toolTexts.slice(-1).join("\n");
      throw new Error(`turn finished before any endpoint confirmation; last CLI output:\n${cliAtTimeout}`);
    }
    return null;
  }, `endpoint confirmation topic; topics seen: ${topicsDump(h)}; turn/ack events: ${eventsDump(h)}`, 45000);
  assert(request.attributes?.expects_reply === true, "confirmation topic must expect a reply");
  assert(typeof request.request_id === "string" && request.request_id.length > 0, "confirmation carries a request id");
  await beforeReply?.();
  h.send({ type: "topic_reply", session_id: request.session_id, worker_id: request.worker_id, topic_name: ENDPOINT_CONFIRM, request_id: request.request_id, decision, payload: {} });
  // Any second confirmation request for the same write is a defect: one write,
  // one confirmation. Observe briefly after the turn completes.
  return request;
}

// Newest turn state for `sessionId` from the inbox: "none" before the first
// turn, "working" after turn_started, "pending" when queued, and the
// turn_updated state / "finished" otherwise.
const newestTurnState = (h, sessionId) => {
  for (let i = h.inbox().length - 1; i >= 0; i -= 1) {
    const e = h.inbox()[i];
    if (e.session_id !== sessionId) continue;
    if (e.type === "turn_finished") return "finished";
    if (e.type === "turn_started") return "working";
    if (e.type === "turn_updated") return e.turn?.state ?? e.state ?? "?";
  }
  return "none";
};
// Newest Session projection state for `sessionId` ("none" if no event carried one).
const newestSessionState = (h, sessionId) => {
  for (let i = h.inbox().length - 1; i >= 0; i -= 1) {
    const e = h.inbox()[i];
    if (e.session?.session_id === sessionId) return e.session.state ?? "?";
    const restored = e.snapshot?.sessions?.find(s => s.session_id === sessionId);
    if (restored) return restored.state;
  }
  return "none";
};
// A turn that finished still counts as "in progress" until the Host clears the
// Session's active turn; a submit sent before that is queued instead of
// started. After a turn the Host does not re-proclaim the Session state, so
// idle means: the newest turn event is terminal (not working/pending), or,
// before any turn, the Session projection is not working.
const sessionIdle = (h, sessionId) => {
  const turn = newestTurnState(h, sessionId);
  if (turn === "working" || turn === "pending") return false;
  if (turn !== "none") return true;
  const state = newestSessionState(h, sessionId);
  return state !== "none" && state !== "working";
};
async function waitSessionIdle(h, sessionId) {
  if (sessionIdle(h, sessionId)) return;
  await h.waitFor(() => sessionIdle(h, sessionId), `session idle for ${sessionId}`, 20000);
}
async function driveTurn(h, sessionId, text, { decide, beforeReply } = {}) {
  await waitSessionIdle(h, sessionId);
  const since = h.inbox().length;
  scenarioState = { name: text.replace(/^.*SELF_ENDPOINT_USE /, "").trim(), plan: text };
  const cliBefore = seen.cliOutputs.length;
  const command_id = `in-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  h.send({ type: "turn_submit", command_id, session_id: sessionId, text });
  // The submit must be accepted: a rejected ack (busy / admission closed /
  // unknown session) means the turn never started, and waiting for its
  // confirmation or completion would only time out.
  const ack = await h.waitFor(() => h.inbox().find((e) => e.type === "command_ack" && e.command_id === command_id), `submit ack for "${text}"`, 15000);
  if (ack.status === "rejected") throw new Error(`turn_submit rejected for "${text}": ${JSON.stringify(ack)}\n${h.redact(h.logs()).split("\n").slice(-6).join("\n")}`);
  let confirmed = null;
  if (decide) {
    confirmed = await answerConfirmation(h, decide, sessionId, beforeReply, since);
  }
  await h.waitFor(() => h.inbox().slice(since).some((e) => e.type === "turn_finished" && e.session_id === sessionId), `turn completion for "${text}"`, 90000);
  await sleep(500); // let the task_finished tool result and trailing projections land
  try { await waitSessionIdle(h, sessionId); } catch { /* best effort; the next driveTurn waits again */ }
  const outputs = seen.cliOutputs.slice(cliBefore);
  const confirmations = h.inbox().slice(since).filter((e) => e.session_id === sessionId && e.type === "core_topic" && e.event?.topic?.name === ENDPOINT_CONFIRM).length;
  return { outputs, confirmed, confirmations };
}

const selfGet = (outputs) => { const o = outputs.filter((x) => x.json && ("endpoint_id" in x.json)).map((x) => x.json); return o[o.length - 1]; };
const selfUse = (outputs) => outputs.find((x) => x.json && ("current" in x.json || "error" in x.json || "switched" in x.json))?.json ?? null;

const assertNoSecrets = (label, text) => {
  for (const s of [SECRET_A, SECRET_B]) assert(!text.includes(s), `${label}: leaked endpoint secret`);
  assert(!/"base_url"\s*:/i.test(text), `${label}: leaked base_url field`);
  assert(!/"api_key"\s*:/i.test(text), `${label}: leaked api_key field`);
};
const rawOf = (outputs) => outputs.map((o) => o.raw).join("\n");

// ---------------------------------------------------------------------- main
const mem = await mkdtemp(join(tmpdir(), "timem-self-endpoint-use-"));
let h;
const results = [];
const pass = (name, detail = "") => { results.push(name); console.log(`ok   ${name}${detail ? ` — ${detail}` : ""}`); };
try {
  h = await startHost(mem);
  const { send, waitFor } = h;
  send({ type: "model_endpoint_upsert", command_id: "ep-a", endpoint: endpoint("ep-a", "model-a") });
  send({ type: "model_endpoint_upsert", command_id: "ep-b", endpoint: endpoint("ep-b", "model-b") });
  await waitFor(() => ["ep-a", "ep-b"].every((id) => h.inbox().some((e) => e.type === "command_ack" && e.command_id === id && e.status !== "rejected")), `endpoint upserts ${JSON.stringify(h.inbox().filter((e) => ["command_ack", "host_error"].includes(e.type)).slice(0, 6))}`);
  send({ type: "session_create", command_id: "create", display_name: "self-endpoint-use", workspace_dir: mem, model_endpoint_id: "ep-a" });
  const sessionId = await waitFor(() => h.inbox().find((e) => e.type === "session_created" && e.session?.display_name === "self-endpoint-use")?.session?.session_id, "session_create");

  send({ type: "session_create", command_id: "control", display_name: "control", workspace_dir: mem, model_endpoint_id: "ep-a" });
  const other = await waitFor(() => h.inbox().find((e) => e.type === "session_created" && e.session?.display_name === "control")?.session?.session_id, "control");
  // S1 read
  {
    const { outputs } = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE read");
    const get = selfGet(outputs);
    assert(get, `self get output parsed (requests=${seen.requestCount ?? 0})\n${rawOf(outputs)}\n--- tool texts ---\n${seen.toolTexts.join("\n====\n").slice(0, 4000)}\n--- turn events ---\n${JSON.stringify(h.inbox().filter((e) => /turn|error|worker_activity/.test(e.type)).slice(0, 8)).slice(0, 3000)}`);
    assert(get.endpoint_id === "ep-a", `S1 active endpoint is ep-a, got ${get.endpoint_id}`);
    assert(get.model === "model-a", `S1 model is model-a, got ${get.model}`);
    assert(Array.isArray(get.allowed_reasoning) && get.allowed_reasoning.length > 0, "S1 allowed_reasoning is a non-empty list");
    assert(get.reasoning_effort === "medium", `S1 effective reasoning is the shared default medium, got ${get.reasoning_effort}`);
    assert(get.reasoning_override === null || get.reasoning_override === undefined, `S1 no override yet, got ${get.reasoning_override}`);
    assertNoSecrets("S1 self get", rawOf(outputs));
    pass("S1 self get reports endpoint/model/effective+override/allowed levels without secrets", `endpoint=${get.endpoint_id} effective=${get.reasoning_effort} override=${get.reasoning_override}`);
  }
  // S6 list is paged and self get stays small
  {
    const { outputs } = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE list");
    const list = outputs.find((x) => x.json && Array.isArray(x.json.endpoints))?.json;
    assert(list, `S6 self endpoint list parsed\n${rawOf(outputs)}`);
    assert(list.endpoints.length >= 2 && list.endpoints.every((e) => e.id && e.model && !("api_key" in e) && !("base_url" in e)), "S6 list entries are summaries without secrets");
    assert(("next_offset" in list), "S6 list carries a pagination cursor");
    assertNoSecrets("S6 list", rawOf(outputs));
    revisionsBefore = Object.fromEntries(list.endpoints.map((e) => [e.id, e.revision]));
    assert(revisionsBefore["ep-a"] && revisionsBefore["ep-b"], `S6 both shared definitions carry a revision, got ${JSON.stringify(revisionsBefore)}`);
    pass("S6 self endpoint list is paged summaries without secrets", `count=${list.endpoints.length} next_offset=${list.next_offset ?? null}`);
  }
  // S2 decline keeps everything
  {
    const { outputs, confirmed } = await driveTurn(h, sessionId, `SELF_ENDPOINT_USE use ep-b level=high agent=id_${other}`, { decide: "decline" });
    assert(confirmed, "S2 a confirmation was requested");
    assert(confirmed.message.includes("ep-a") && confirmed.message.includes("ep-b") && confirmed.message.includes(`id_${other}`), `S2 confirmation names current and target\n${confirmed.message}`);
    const use = selfUse(outputs);
    assert(use, `S2 use output parsed\n${rawOf(outputs)}`);
    assert(use.error === "endpoint_not_approved" && use.ok === false, `S2 declined write reports endpoint_not_approved\n${rawOf(outputs)}`);
    // read back
    const r = await driveTurn(h, other, "SELF_ENDPOINT_USE read");
    const get = selfGet(r.outputs);
    assert(get.endpoint_id === "ep-a" && get.reasoning_override == null, `S2 after decline still ep-a without override, got ${JSON.stringify(get)}`);
    pass("S2 declined confirmation leaves endpoint and override untouched");
  }
  // Freeze approval until the Host projects the intervening edit, not just ACK.
  {
    const original = endpoint("ep-b", "model-b");
    const replace = async (command_id, name) => {
      const start = h.inbox().length;
      h.send({ type: "model_endpoint_upsert", command_id, endpoint: { ...original, name } });
      await h.waitFor(() => h.inbox().slice(start).some(e => e.type === "model_endpoints_updated"
        && e.endpoints.some(ep => ep.id === original.id && ep.name === name)), command_id);
    };
    const { outputs } = await driveTurn(h, sessionId, `SELF_ENDPOINT_USE use ep-b level=high agent=id_${other}`, {
      decide: "accept", beforeReply: () => replace("edit-pending", "edited-during-confirmation"),
    });
    assert(selfUse(outputs)?.error === "endpoint_revision_conflict", "S2a stale confirmation rejected");
    const current = selfGet((await driveTurn(h, other, "SELF_ENDPOINT_USE read")).outputs);
    assert(current.endpoint_id === "ep-a" && current.reasoning_override == null, "S2a route unchanged");
    await replace("restore-target", original.name);
    pass("S2a intervening target edit invalidates approval");
  }
  // S3 self switches in one step with the override
  {
    const reqBeforeSwitch = seen.requestCount ?? 0;
    const { outputs, confirmations } = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE use ep-b level=high");
    assert(confirmations === 0, "S3 self switch does not ask for endpoint confirmation");
    const use = selfUse(outputs);
    assert(use, `S3 use output parsed\n${rawOf(outputs)}`);
    assert(use.error === undefined, `S3 accepted write reports no error\n${rawOf(outputs)}`);
    assert(use.switched === true, `S3 result reports switched:true, got ${JSON.stringify(use)}`);
    assert(Array.isArray(use.model_endpoint_ids) && use.model_endpoint_ids.length === 1 && use.model_endpoint_ids[0] === "ep-b", `S3 the chain is replaced by exactly the target, got ${JSON.stringify(use.model_endpoint_ids)}`);
    const cur = use.current ?? use;
    assert(cur.endpoint_id === "ep-b", `S3 read-back names ep-b, got ${JSON.stringify(cur)}`);
    assert(cur.reasoning_override === "high", `S3 read-back carries the override high, got ${JSON.stringify(cur)}`);
    assert(cur.reasoning_effort === "high", `S3 effective level is high, got ${cur.reasoning_effort}`);
    assert(cur.model === "model-b", `S3 model is model-b, got ${cur.model}`);
    assertNoSecrets("S3 use read-back", rawOf(outputs));
    const [start, continuation] = seen.requests.slice(reqBeforeSwitch);
    assert(start?.model === "model-a" && start.effort === "medium" && !start.hasToolResult, "switch starts on A without a new result");
    assert(continuation?.hasToolResult && continuation.model === "model-b" && continuation.effort === "high", "first tool continuation uses B/high");
    pass("S3 direct self switch and read-back", `#${start.n} A/medium → #${continuation.n} B/high`);
    // "不改共享接入点定义": the two shared definitions keep their revisions.
    const l = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE list");
    const listAfter = l.outputs.find((x) => x.json?.endpoints)?.json;
    assert(listAfter, `S3 list after switch parsed\n${rawOf(l.outputs)}`);
    const revisionsAfter = Object.fromEntries(listAfter.endpoints.map((e) => [e.id, e.revision]));
    assert(revisionsAfter["ep-a"] === revisionsBefore["ep-a"] && revisionsAfter["ep-b"] === revisionsBefore["ep-b"], `S3 shared definitions unchanged after the switch, before=${JSON.stringify(revisionsBefore)} after=${JSON.stringify(revisionsAfter)}`);
    assert(listAfter.endpoints.find((e) => e.id === "ep-b")?.reasoning_shared_default === "low", "S3 ep-b shared default is still low (the Agent's override is not written into the definition)");
    pass("S3 the switch leaves both shared endpoint definitions unchanged", `ep-a rev ${revisionsAfter["ep-a"].slice(0, 8)} ep-b rev ${revisionsAfter["ep-b"].slice(0, 8)}`);
  }
  // S3b unsupported level is refused without a confirmation and without switching
  {
    const { outputs, confirmations } = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE use ep-a level=ultra");
    assert(confirmations === 0, `S3b an unsupported level must not reach a confirmation (saw ${confirmations})`);
    assert(rawOf(outputs).includes("session_reasoning_effort_unsupported"), `S3b refused with session_reasoning_effort_unsupported\n${rawOf(outputs)}`);
    const r = await driveTurn(h, sessionId, "SELF_ENDPOINT_USE read");
    const get = selfGet(r.outputs);
    assert(get.endpoint_id === "ep-b" && get.reasoning_override === "high", `S3b still ep-b/high after a refused level, got ${JSON.stringify(get)}`);
    pass("S3b an unsupported reasoning level is refused before confirmation and changes nothing");
  }
  // S4 the next request really goes out on the target
  {
    const before = seen.requestsByModel.get("model-b") ?? 0;
    await driveTurn(h, sessionId, "SELF_ENDPOINT_USE finish");
    const body = seen.lastRequestBody;
    assert(body?.model === "model-b", `S4 next request uses model-b, got ${body?.model}`);
    assert((seen.requestsByModel.get("model-b") ?? 0) > before, "S4 a request was served by the target endpoint");
    const effort = body?.reasoning_effort ?? null;
    assert(effort === "high", `S4 request carries reasoning effort high, got ${effort}`);
    pass("S4 next model request uses the target endpoint and the requested reasoning effort", `model=${body?.model} effort=${effort}`);
  }
  // S5 restart keeps the switch
  {
    await h.stop();
    h = await startHost(mem);
    // The Session id is MEM-stable: it must be the same Agent after restart.
    const restored = sessionIdFromSnapshot(h, sessionId);
    assert(restored === sessionId, `S5 the same Agent is restored after restart (expected ${sessionId}, got ${restored})`);
    const s = restored;
    const reqBeforeRestart = seen.requestCount ?? 0;
    const { outputs } = await driveTurn(h, s, "SELF_ENDPOINT_USE read");
    const get = selfGet(outputs);
    assert(get?.endpoint_id === "ep-b" && get?.reasoning_override === "high" && get?.reasoning_effort === "high", `S5 after restart still ep-b/high, got ${JSON.stringify(get)}`);
    assertNoSecrets("S5 self get after restart", rawOf(outputs));
    // Both real requests of the restarted Agent's first turn (the tool call
    // and its continuation) leave on the restored endpoint/effort.
    const after = seen.requests.filter((r) => r.n > reqBeforeRestart);
    assert(after.length >= 2 && after.every((r) => r.model === "model-b" && r.effort === "high"), `S5 every request after restart is model-b/high, got ${JSON.stringify(after)}`);
    pass("S5 Host restart on the same MEM keeps the switched endpoint and override", `requests after restart: ${after.map((r) => `#${r.n} ${r.model}/${r.effort}`).join(", ")}`);
  }
  await h.stop();
  h = await startHost(mem);
  assert(other !== sessionId && sessionIdFromSnapshot(h, other) === other, "restored control Agent");
  const beforeControl = seen.requests.length;
  const control = selfGet((await driveTurn(h, other, "SELF_ENDPOINT_USE read")).outputs);
  const routes = seen.requests.slice(beforeControl);
  assert(control?.endpoint_id === "ep-a" && control.reasoning_override == null && control.reasoning_effort === "medium", "S7 control settings");
  assert(routes.length >= 2 && routes.every(r => r.model === "model-a" && r.effort === "medium"), "S7 control route");
  pass("S7 control Agent still uses A/medium without override");
  // A matching acceptance must still authorize the independent operation.
  const approved = await driveTurn(h, sessionId, `SELF_ENDPOINT_USE use ep-b level=medium agent=id_${other}`, { decide: "accept" });
  assert(approved.confirmations === 1 && selfUse(approved.outputs)?.switched === true, `S8 accepted cross-Agent write: ${rawOf(approved.outputs)}`);
  const target = selfGet((await driveTurn(h, other, "SELF_ENDPOINT_USE read")).outputs);
  const caller = selfGet((await driveTurn(h, sessionId, "SELF_ENDPOINT_USE read")).outputs);
  assert(target?.endpoint_id === "ep-b" && target.reasoning_override === "medium", "S8 acceptance changes the target");
  assert(caller?.endpoint_id === "ep-b" && caller.reasoning_override === "high", "S8 the caller keeps its own settings");
  pass("S8 matching approval switches only the independent target");
  // Every non-probe request carried the bearer of the endpoint that owns the
  // requested model (both endpoints share one URL, so only the secret tells).
  assert(!seen.authMismatch?.length, `authorization bearer mismatch on ${seen.authMismatch?.length ?? 0} request(s): ${JSON.stringify(seen.authMismatch ?? [])}`);
  pass("A1 every model request carries the bearer of the endpoint that owns the requested model", `requests checked=${seen.requests?.length ?? 0}`);
  console.log("self endpoint use acceptance: ok");
} catch (error) {
  console.error(String(error?.stack ?? error));
  try { if (h) console.error(h.redact(h.logs()).split("\n").slice(-12).join("\n")); } catch {}
  process.exitCode = 1;
} finally {
  try { await h?.stop(); } catch {}
  model.close();
  await rm(mem, { recursive: true, force: true });
}
// The Agent id from the newest Host hello (the first hello may be sent while
// `restoring` is still true and carries no sessions yet).
function sessionIdFromSnapshot(h, id) {
  const hello = h.inbox().findLast(e => e.type === "hello" && e.snapshot?.server?.restoring === false);
  return hello?.snapshot.sessions.find(s => s.session_id === id)?.session_id;
}
