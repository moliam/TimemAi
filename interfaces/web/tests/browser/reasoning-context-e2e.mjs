// End-to-end acceptance for the "thinking chain in context" system setting:
// a real Host process talks to a generic streaming OpenAI-compatible mock
// provider, and the second model request body of a turn must carry the first
// response's reasoning only while the setting is on. The switch is driven
// explicitly: a fresh Agent starts off, on replays, off again stops replaying
// new reasoning while the history that entered while on stays.
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { hostRestored } from "./browser-startup.mjs";
import assert from "node:assert";
import { createServer } from "node:http";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const sleep = (ms) => new Promise((settle) => setTimeout(settle, ms));
async function waitFor(check, message, timeout = 20000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(50);
  }
  throw new Error("TIMEOUT: " + message);
}

const MARKER_ON = "REASONING_CONTEXT_MARKER_ON";
const MARKER_OFF = "REASONING_CONTEXT_MARKER_OFF";
const PORT = 18989;
// A port already in use would make this script talk to somebody else's Host
// and pass or fail for the wrong reason: refuse before anything starts.
// This probe only narrows the window: it is not a Host identity proof, and
// another process could still bind between the probe closing and the Host
// binding. Never run two copies of this script on the same port.
{
  const probe = createServer();
  await new Promise((done, fail) => { probe.once("error", fail); probe.listen(PORT, "127.0.0.1", done); });
  await new Promise((done) => probe.close(done));
}

// Mock provider: a generic streaming OpenAI-compatible endpoint (no provider,
// no wire requirement). Every turn streams one reasoning delta and one native
// tool call, so the turn really continues to a second request and ends with
// task_finished: the reasoning replay is observed on that second request.
const modelInputs = [];
let reasoningForTurn = MARKER_ON;
const model = createServer(async (req, res) => {
  let body = "";
  for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) {
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] }));
    return;
  }
  modelInputs.push(body);
  res.writeHead(200, { "Content-Type": "text/event-stream" });
  const write = (payload) => res.write(`data: ${JSON.stringify(payload)}\n\n`);
  write({ choices: [{ delta: { reasoning_content: reasoningForTurn } }] });
  const turn = modelInputs.length;
  const action = (name, args) => write({ choices: [{ delta: { tool_calls: [{ index: 0, id: `call_${turn}`, type: "function", function: { name, arguments: JSON.stringify(args) } }] } }] });
  if (turn % 2 === 1) {
    // The first request of every turn asks for a real read; the second ends it.
    action("readfile", { path: FIXTURE, ender: { byte_nr: 199 } });
  } else {
    action("task_finished", { summary: "reasoning context check done" });
  }
  res.write("data: [DONE]\n\n");
  res.end();
});

const mem = await mkdtemp(join(tmpdir(), "timem-reasoning-context-"));
// The read fixture lives in the fresh space, never in a source tree.
const FIXTURE = "reasoning-fixture.txt";
await writeFile(join(mem, FIXTURE), "reasoning context read fixture: only in the isolated space\n".repeat(6));
// The binary may be supplied from outside the repository (delivery acceptance).
const hostBinary = process.env.TIMEM_STREAM_TEST_BINARY || resolve(root, "../../target/debug/timem");
let child;
let socket;
const received = [];
const toolFinishes = () => received.flatMap((e) => e.event?.topic?.name === "core.action" && e.event.payload.action === "readfile" && e.event.payload.event === "finish" ? [e.event.payload] : []);
let logs = "";
try {
  await new Promise((done) => model.listen(0, "127.0.0.1", done));
  child = spawn(hostBinary, ["--no-open", "--space", mem, "--port", String(PORT)], {
    env: { PATH: process.env.PATH, HOME: mem, TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "reasoning-test", TIMEM_WORK_INSTRUCTIONS: "off" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (x) => { logs += x; });
  child.stderr.on("data", (x) => { logs += x; });
  await waitFor(async () => { try { return (await fetch(`http://127.0.0.1:${PORT}/`)).ok; } catch { return false; } }, "host did not start", 40000);

  socket = new WebSocket(`ws://127.0.0.1:${PORT}/ws`);
  let sessionId;
  socket.addEventListener("message", ({ data }) => {
    let event = JSON.parse(String(data));
    if (event.type === "semantic_event") event = event.event;
    received.push(event);
    if (event.type === "session_created") sessionId = event.session.session_id;
  });
  await new Promise((done, fail) => {
    socket.addEventListener("open", done, { once: true });
    socket.addEventListener("error", fail, { once: true });
  });
  const send = (command) => socket.send(JSON.stringify(command));
  const ack = (commandId) => received.some((e) => e.type === "command_ack" && e.command_id === commandId && e.status === "committed");
  const finishedTurns = () => received.filter((e) => e.type === "turn_finished").length;
  const runTurn = async (commandId, text, label) => {
    const before = finishedTurns();
    const readsBefore = toolFinishes().length;
    const requestsBefore = modelInputs.length;
    send({ type: "turn_submit", command_id: commandId, session_id: sessionId, text });
    await waitFor(() => finishedTurns() > before, `${label} turn never finished`, 60000);
    await waitFor(() => toolFinishes().length > readsBefore, `${label}: the readfile finish event never arrived`, 10000);
    const terminal = received.filter((e) => e.type === "turn_finished").at(-1);
    const calls = terminal?.outcome?.completion?.stats?.llm_calls;
    assert.equal(calls, 2, `${label}: one read plus one finish, not a retry loop (${modelInputs.length - requestsBefore} requests)`);
    assert.equal(toolFinishes().length - readsBefore, 1, `${label}: exactly one real readfile ran`);
    const read = toolFinishes().at(-1);
    assert.equal(read.status, "completed", `${label}: the readfile completed: ${read.tool_output_preview ?? ""}`);
    return modelInputs.slice(requestsBefore);
  };

  // The Host rejects session_create during a progressive restore; its fresh
  // `hello` with `server.restoring === false` is the readiness signal.
  await waitFor(() => hostRestored(received), "Host restore did not finish", 30000);
  send({ type: "session_create", command_id: "rc-session", display_name: "Reasoning context", workspace_dir: mem });
  // A cold Host's first create can take longer than the default window; the
  // session_created projection is the success signal, and a rejected ACK with
  // its reason fails fast instead of waiting out the timeout.
  let createRejection = null;
  const createTracker = (event) => { if (event.type === "command_ack" && event.command_id === "rc-session" && (event.status === "rejected" || event.status === "failed")) createRejection = `${event.status}: ${event.error ?? ""}`; };
  socket.addEventListener("message", ({ data }) => { let event = JSON.parse(String(data)); if (event.type === "semantic_event") event = event.event; createTracker(event); });
  // This script's waitFor swallows checker exceptions and stringifies its
  // message, so fail-fast is a polling loop and the diagnostics are built
  // when the wait is over.
  const createDeadline = Date.now() + 30000;
  while (!sessionId && !createRejection && Date.now() < createDeadline) await new Promise((r) => setTimeout(r, 50));
  assert(sessionId, `session creation failed: ${createRejection ?? "no session_created"} acks=${JSON.stringify(received.filter((e) => e.command_id === "rc-session").map((e) => `${e.type}:${e.status ?? ""}`))}\n${logs.slice(-1500)}`);
  // A generic endpoint: no provider and no wire requirement. The replay below
  // is therefore produced by the ordinary streaming path, not by a provider
  // specific field.
  send({ type: "model_endpoint_upsert", command_id: "rc-endpoint", endpoint: { id: "rc-endpoint", name: "Reasoning mock", model: "reasoning-test", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 10000, stream: true } });
  await waitFor(() => ack("rc-endpoint"), "endpoint creation failed");
  send({ type: "model_endpoint_apply", command_id: "rc-apply", session_id: sessionId, endpoint_id: "rc-endpoint" });
  await waitFor(() => ack("rc-apply"), "endpoint apply failed");

  // The switch is explicit: a fresh installation starts OFF
  // (docs/install-and-configuration.md), so nothing here relies on a default.
  const setSwitch = async (on, commandId) => {
    send({ type: "system_include_reasoning_in_context_update", command_id: commandId, enabled: on });
    await waitFor(() => received.some((e) => e.type === "mem_settings_updated" && e.include_reasoning_in_context === on), `system setting did not persist ${on}`);
  };
  const fresh = received.find((e) => e.type === "session_created")?.session?.runtime_profile?.include_reasoning_in_context;
  assert.equal(fresh, false, "a fresh Agent starts with the reasoning switch off");

  // OFF: the streaming reasoning is shown but never replayed into the next
  // request of the same turn.
  reasoningForTurn = MARKER_ON;
  const offRequests = await runTurn("rc-turn-fresh-off", "verify reasoning context fresh off", "fresh off");
  assert.equal(offRequests.length, 2, "the fresh-off turn is one read plus one finish");
  assert(!offRequests[1].includes(MARKER_ON), "a fresh (off) Agent must not replay the streamed reasoning");

  // ON: the second request of the same turn replays the streamed reasoning.
  await setSwitch(true, "rc-on");
  reasoningForTurn = MARKER_ON;
  const onRequests = await runTurn("rc-turn-on", "verify reasoning context on", "on");
  assert.equal(onRequests.length, 2, "the on turn is one read plus one finish");
  assert(onRequests[1].includes(MARKER_ON), "with the switch on the streamed reasoning is replayed into the next request");
  assert(onRequests[1].includes("verify reasoning context on"), "reasoning request lost the user input");
  const onWire = JSON.parse(onRequests[1]);
  assert(onWire.stream === true, "the replay happens on the ordinary streaming path");
  assert(!JSON.stringify(onWire).includes('"reasoning_content"'), "the generic endpoint replays reasoning as a model_reasoning slice, never as the provider specific field");

  // OFF again: the new reasoning is not replayed; the history that entered
  // while on stays (turning it off never rewrites history).
  await setSwitch(false, "rc-off");
  reasoningForTurn = MARKER_OFF;
  const offAgain = await runTurn("rc-turn-off", "verify reasoning context off", "off again");
  assert.equal(offAgain.length, 2, "the off turn is one read plus one finish");
  assert(!offAgain[1].includes(MARKER_OFF), "with the switch off the new streamed reasoning is not replayed");
  assert(offAgain[1].includes(MARKER_ON), "history from the enabled turn must stay in context");

  console.log("PASS reasoning context e2e: a generic streaming endpoint replays the thinking chain only while the system switch is on; fresh and re-switched off never replay; history is kept");
} catch (error) {
  console.error(logs);
  console.error("model requests", modelInputs.length);
  console.error("event types", received.map((e) => e.type));
  console.error("acked", received.filter((e) => e.command_id).map((e) => `${e.type}:${e.command_id}:${e.status ?? ""}`));
  throw error;
} finally {
  try { socket?.close(); } catch {}
  if (child) { child.kill("SIGTERM"); await sleep(500); try { child.kill("SIGKILL"); } catch {} }
  model.closeAllConnections();
  await new Promise((done) => model.close(done));
  await rm(mem, { recursive: true, force: true }).catch(() => {});
}
