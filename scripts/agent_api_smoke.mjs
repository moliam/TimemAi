// End-to-end smoke for `timem --agent-api` against the real binary.
//  1. API part  : fake OpenAI-compatible model, real WebUI protocol for Session
//     creation, Agent API for status / submit / duplicate / busy / outputs /
//     bounded wait / final answer, and the distributable Skill CLI.
//  2. Feishu part: the gateway script with a mock `lark-cli` on a fresh Host
//     (allow-list, idempotent redelivery, final answer as the chat reply).
//  3. Optional public TCP: web token policy, concurrent admission, reconnect,
//     and independent final answers across Sessions in an isolated network namespace.
// Usage: node scripts/agent_api_smoke.mjs <path-to-timem> (see docs/agent-api.md)
import { createServer } from "node:http";
import { mkdtemp, rm } from "node:fs/promises";
import { mkdirSync, writeFileSync, readFileSync, existsSync } from "node:fs";
import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const binary = process.argv[2] && resolve(process.argv[2]);
if (!binary) { console.error("usage: node scripts/agent_api_smoke.mjs <path-to-timem>"); process.exit(2); }
const PORT = 18471;
const localBase = `http://127.0.0.1:${PORT}`;
const publicHost = process.env.TIMEM_SMOKE_PUBLIC_HOST;
const remoteBase = `http://${publicHost}:${PORT}`;
if (publicHost && !/^192\.0\.2\.(?:[1-9]|[1-9][0-9]|1[0-9]{2}|2[0-4][0-9]|25[0-4])$/.test(publicHost)) {
  throw new Error("TIMEM_SMOKE_PUBLIC_HOST must be an isolated TEST-NET-1 address (see docs/agent-api.md)");
}
const here = (rel) => fileURLToPath(new URL(rel, import.meta.url));
const skill = here("../docs/agent-api/skill/timem_agent_api.py");
const gatewaySrc = here("../docs/agent-api/feishu_gateway.py");
const larkMock = here("./agent_api_smoke_lark_mock.py");
const finished = "api-final-42";
const confirm = "Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Yes.";

// One handler for the whole run (same shape as the team e2e). The very first
// model response is held so the first Turn is observably busy; later ones are
// answered immediately.
let holdFirst = true;
let release = () => {};
const gate = new Promise((r) => (release = r));
const probes = new Map();
const feishuPrompts = [];
const model = createServer(async (req, res) => {
  let body = ""; for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
  const parsed = JSON.parse(body);
  const sse = (delta, finish = "stop") => { res.write(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`); res.end(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: finish }] })}\n\ndata: [DONE]\n\n`); };
  if (parsed.tools?.some((t) => t.function?.name === "task_finished")) {
    if (holdFirst) { holdFirst = false; await gate; }
    if (body.includes("hello from feishu") || body.includes("follow-up from feishu")) {
      feishuPrompts.push(JSON.stringify(parsed.messages));
    }
    const key = Array.from(body.matchAll(/agent-api-probe-[a-z]+/g)).at(-1)?.[0];
    const probe = probes.get(key);
    if (probe) {
      probe.calls++;
      await probe.gate;
    }
    return sse({ tool_calls: [{ index: 0, id: "call_finish", type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: probe?.answer ?? finished }) } }] }, "tool_call");
  }
  return sse({ content: `<ASSISTANT><finish_confirm>${confirm}</finish_confirm><final_answer>fallback</final_answer></ASSISTANT>` });
});
await new Promise((r) => model.listen(0, "127.0.0.1", r));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(`assert: ${m}`); };
const api = async (path, init = {}, base = localBase) => {
  const r = await fetch(`${base}/api/agent/v1${path}`, {
    signal: AbortSignal.timeout(10000), ...init,
    headers: { "content-type": "application/json", ...(init.headers ?? {}) },
  });
  return { status: r.status, body: r.headers.get("content-type")?.includes("json") ? await r.json() : await r.text() };
};
const exec = promisify(execFile);
const run = async (args, base = localBase, token) => {
  const { stdout } = await exec("python3", [skill, ...args], {
    env: { PATH: process.env.PATH, TIMEM_BASE: base, ...(token ? { TIMEM_TOKEN: token } : {}) }, timeout: 35000,
  });
  return JSON.parse(stdout);
};
const endpoint = (id) => ({ id, name: id, model: "agent-api-smoke", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true });

async function startHost({ publicMode = false, enabled = true, sessionCount = 1 } = {}) {
  const mem = await mkdtemp(join(tmpdir(), "timem-agent-api-"));
  const args = ["--no-open", "--space", mem, "--port", String(PORT)];
  if (enabled) args.push("--agent-api");
  if (publicMode) args.push("--public", "--public-host", publicHost);
  const host = spawn(binary, args, {
    cwd: mem,
    env: { PATH: process.env.PATH, HOME: mem, USERPROFILE: mem, XDG_RUNTIME_DIR: mem, TIMEM_NO_INDEPENDENT_SCOPE: "1", TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "agent-api-smoke", TIMEM_WORK_INSTRUCTIONS: "off" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let logs = "";
  const record = (chunk) => { logs = (logs + chunk).slice(-65536); };
  host.stdout.on("data", record);
  host.stderr.on("data", record);
  const redact = (text) => text.replaceAll(/\?token=[0-9a-f]+/gi, "?token=[redacted]");
  const waitFor = async (check, what, ms = 30000) => { const end = Date.now() + ms; let last; while (Date.now() < end) { try { const v = await check(); if (v) return v; } catch (e) { last = e; } await sleep(100); } throw new Error(`timeout: ${what}\n${redact(logs).split("\n").filter((l) => !/resource_caps|config_error|scope_isolation/.test(l)).slice(-8).join("\n")}\n${last ?? ""}`); };
  const closed = new Promise((resolve) => host.once("close", resolve));
  host.on("error", (error) => { logs += String(error); });
  const stop = async () => {
    host.kill("SIGTERM");
    const killer = setTimeout(() => host.kill("SIGKILL"), 5000);
    try { await closed; } finally { clearTimeout(killer); }
    await rm(mem, { recursive: true, force: true });
  };
  let ws;
  try {
    await waitFor(async () => (await fetch(`http://127.0.0.1:${PORT}/api/health`)).ok, `host did not start\n${redact(logs).slice(-400)}`);
    const readyUrl = logs.match(/http:\/\/127\.0\.0\.1:(\d+)\//)?.[1];
    if (readyUrl !== String(PORT)) throw new Error(`host bound ${readyUrl} instead of ${PORT}:\n${redact(logs).split("\n").slice(-6).join("\n")}`);
    // Session creation and model binding stay on the WebUI protocol: the API only
    // converses with Sessions the user already has.
    ws = new WebSocket(`ws://127.0.0.1:${PORT}/ws`);
    const inbox = [];
    ws.addEventListener("message", async ({ data }) => {
      const buf = Buffer.from(typeof data === "string" ? data : await data.arrayBuffer());
      const text = buf.subarray(0, 4).toString("latin1") === "GZ1\n"
        ? Buffer.from(await new Response(new Blob([buf.subarray(4)]).stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer()).toString("utf8")
        : buf.toString("utf8");
      const e = JSON.parse(text); inbox.push(e.type === "semantic_event" ? e.event : e);
    });
    await new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", rej, { once: true }); });
    const send = (command) => ws.send(JSON.stringify(command));
    await waitFor(() => inbox.some((e) => e.type === "hello" && e.snapshot?.server?.restoring !== true), "restore");
    send({ type: "model_endpoint_upsert", command_id: "endpoint", endpoint: endpoint("e2e") });
    await waitFor(() => inbox.some((e) => e.type === "command_ack" && e.command_id === "endpoint" && e.status !== "rejected"), `endpoint ack ${JSON.stringify(inbox.filter((e) => ["command_ack", "host_error"].includes(e.type)).slice(-2))}`);
    const sessionIds = [];
    for (let i = 0; i < sessionCount; i++) {
      const display_name = `api-smoke-${i}`;
      send({ type: "session_create", command_id: `create-${i}`, display_name, workspace_dir: mem, model_endpoint_id: "e2e" });
      sessionIds.push(await waitFor(() => inbox.find((e) => e.type === "session_created" && e.session?.display_name === display_name)?.session?.session_id, "session_create"));
    }
    const token = publicMode ? await waitFor(() => logs.match(/\?token=([0-9a-f]+)/)?.[1], "public startup token") : undefined;
    return { mem, sessionId: sessionIds[0], sessionIds, token, waitFor, stop };
  } catch (error) {
    await stop();
    throw error;
  } finally {
    ws?.close();
  }
}

const summary = {};
try {
  // ======================= Agent API + Skill CLI ==========================
  {
    const { sessionId, waitFor, stop } = await startHost();
    try {
      const health = await api(`/sessions/${sessionId}/status`);
      assert(health.status === 200 && health.body.busy === false, `status ${JSON.stringify(health)}`);
      const missing = await api(`/sessions/nope/status`); assert(missing.status === 404, "unknown session must 404");
      const first = await api(`/sessions/${sessionId}/requests`, { method: "POST", body: JSON.stringify({ request_id: "req_smoke_1", text: "hello from api" }) });
      assert(first.status === 202 && first.body.turn_id, `submit ${JSON.stringify(first)}`);
      const dup = await api(`/sessions/${sessionId}/requests`, { method: "POST", body: JSON.stringify({ request_id: "req_smoke_1", text: "hello from api" }) });
      assert(dup.status === 200 && dup.body.duplicate === true && dup.body.turn_id === first.body.turn_id, `duplicate ${JSON.stringify(dup)}`);
      const busy = await api(`/sessions/${sessionId}/requests`, { method: "POST", body: JSON.stringify({ request_id: "req_smoke_2", text: "second" }) });
      assert(busy.status === 409 && busy.body.error === "session_busy", `busy ${JSON.stringify(busy)}`);
      const outputs = await api(`/sessions/${sessionId}/outputs`); assert(outputs.status === 200 && outputs.body.busy === true && outputs.body.turn?.request_id === "req_smoke_1", `outputs ${JSON.stringify(outputs)}`);
      const waited = await api(`/sessions/${sessionId}/requests/req_smoke_1?wait_ms=300`); assert(waited.status === 200 && waited.body.outcome === null, `bounded wait must return while busy ${JSON.stringify(waited)}`);

      // Skill CLI against the same host: busy exit code, bounded wait while busy.
      assert((await run(["status", sessionId])).busy === true, "skill status busy");
      const skillOutputsBusy = await run(["outputs", sessionId]); assert(skillOutputsBusy.busy === true && skillOutputsBusy.turn?.request_id === "req_smoke_1", `skill outputs busy ${JSON.stringify(skillOutputsBusy)}`);
      let busyRc = 0; try { await run(["ask", sessionId, "skill second", "--request-id", "req_skill_2"]); } catch (e) { busyRc = e.code; }
      assert(busyRc === 2, `skill busy exit code ${busyRc}`);
      const skillWaitBusy = await run(["wait", sessionId, "req_smoke_1", "--timeout", "1"]); assert(!skillWaitBusy.outcome && skillWaitBusy.state !== "finished", `skill wait must respect timeout ${JSON.stringify(skillWaitBusy)}`);

      release();
      const done = await waitFor(async () => { const r = await api(`/sessions/${sessionId}/requests/req_smoke_1?wait_ms=1000`); return r.body.outcome ? r : null; }, "turn did not finish");
      assert(done.body.outcome === "completed" && done.body.state === "finished", `outcome ${JSON.stringify(done.body)}`);
      assert(done.body.final_answer === finished, `final_answer ${JSON.stringify(done.body)}`);
      const after = await api(`/sessions/${sessionId}/status`); assert(after.body.busy === false, "session must be idle again");
      assert((await run(["status", sessionId])).busy === false, "skill status idle");
      const skillOutputs = await run(["outputs", sessionId]); assert(skillOutputs.final_answer === finished, `skill outputs ${JSON.stringify(skillOutputs)}`);
      const skillWait = await run(["wait", sessionId, "req_smoke_1", "--timeout", "30"]); assert(skillWait.outcome === "completed" && skillWait.final_answer === finished, `skill wait ${JSON.stringify(skillWait)}`);
      const followup = await run(["ask", sessionId, "follow-up from skill", "--request-id", "req_followup", "--wait", "15"]);
      assert(followup.outcome === "completed" && followup.final_answer === finished && followup.turn_id !== first.body.turn_id,
        `second question must finish its own Turn: ${JSON.stringify(followup)}`);
      Object.assign(summary, { submit: first.status, duplicate: dup.status, busy: busy.status, outcome: done.body.outcome, skill: ["status", "outputs", "ask(busy=2)", "wait"] });
    } finally { await stop(); }
  }

  // A finite event stream lets us check all events, including the redelivery
  // after the first reply, without killing the consumer mid-test.
  {
    const { sessionId, mem, stop } = await startHost();
    try {
      const gw = join(mem, "gw");
      const larkBin = join(gw, "bin");
      mkdirSync(larkBin, { recursive: true });
      const mock = "'" + larkMock.replaceAll("'", "'\\''") + "'";
      writeFileSync(join(larkBin, "lark-cli"), `#!/bin/sh\nexec python3 ${mock} "$@"\n`, { mode: 0o755 });
      const events = join(gw, "events.ndjson"), replies = join(gw, "replies.jsonl");
      const feishu = (message_id, sender_id, content, chat_type = "p2p", message_type = "text") => ({
        type: "im.message.receive_v1", message_id, chat_id: "oc_1", chat_type, sender_id, message_type, content,
      });
      const owner = feishu("om_owner_1", "ou_owner", "hello from feishu");
      const followup = feishu("om_owner_2", "ou_owner", "follow-up from feishu");
      const statusMessage = feishu("om_status", "ou_owner", "/status");
      const outputsMessage = feishu("om_outputs", "ou_owner", "/outputs");
      writeFileSync(events, [
        feishu("om_stranger", "ou_stranger", "ignore me"),
        feishu("om_group", "ou_owner", "ignore group", "group"),
        feishu("om_image", "ou_owner", "ignore image", "p2p", "image"), statusMessage, owner, owner, followup, outputsMessage,
      ].map((event) => JSON.stringify(event)).join("\n") + "\n");
      const env = { PATH: `${larkBin}:${process.env.PATH}`, HOME: mem, LARK_MOCK_EVENTS: events, LARK_MOCK_REPLIES: replies };
      await exec("python3", [gatewaySrc, "--base", `http://127.0.0.1:${PORT}`, "--session", sessionId, "--allow", "ou_owner", "--sender-name", "ou_owner=测试发送者", "--wait", "30"], { env, timeout: 45000 });
      const received = existsSync(replies) ? readFileSync(replies, "utf8").trim().split("\n").map(JSON.parse) : [];
      assert(received.map((r) => r.message_id).join(",") === [statusMessage, owner, followup, outputsMessage].map((e) => e.message_id).join(","),
        `expected replies only for authorized status, question and outputs; got ${JSON.stringify(received)}`);
      assert(received[0].text === `Agent ${sessionId}：空闲`, "/status reports the target Agent is idle before the question");
      assert(received.slice(1).every((r) => r.text === finished), "question reply and /outputs show the final answer");
      const result = await api(`/sessions/${sessionId}/requests/feishu_owner_1`);
      assert(result.status === 200 && result.body.outcome === "completed" && result.body.final_answer === finished, "gateway reply must match its completed Turn");
      const nextResult = await api(`/sessions/${sessionId}/requests/feishu_owner_2`);
      assert(nextResult.body.outcome === "completed" && nextResult.body.turn_id !== result.body.turn_id,
        "Feishu follow-up uses a fresh Turn in the same Session");
      assert(feishuPrompts.length === 2 && feishuPrompts[0].includes("[飞书私聊 · 测试发送者]\\n\\nhello from feishu"),
        "the first question reaches Timem with its configured sender name");
      assert(["hello from feishu", "follow-up from feishu", "[飞书私聊 · 测试发送者]"].every((value) => feishuPrompts[1].includes(value)),
        "the follow-up model input includes the previous message and sender label");
      const commandResults = await Promise.all(["status", "outputs"].map((command) => api(`/sessions/${sessionId}/requests/feishu_${command}`)));
      assert(commandResults.every((r) => r.status === 404), "Feishu read-only commands start no Turn");
      summary.feishu = ["private-text-allow-list", "idempotent", "sender-name", "follow-up-context", "/status", "final_answer", "/outputs"];
    } finally { await stop(); }
  }
  // Opt-in, inside an isolated network namespace. A non-loopback socket peer
  // must authenticate exactly as the WebUI does, even on the same machine.
  if (publicHost) {
    const disabled = await startHost({ enabled: false });
    try {
      assert((await api(`/sessions/${disabled.sessionId}/status`)).status === 404, "disabled API must not serve status");
      assert((await api(`/sessions/${disabled.sessionId}/requests`, {
        method: "POST", body: JSON.stringify({ text: "disabled" }),
      })).status === 404, "disabled API must not accept submissions");
    } finally { await disabled.stop(); }

    const { sessionIds: [a, b], token, waitFor, stop } = await startHost({ publicMode: true, sessionCount: 2 });
    let releaseA;
    const probeA = { calls: 0, answer: "final-for-agent-a", gate: new Promise((r) => (releaseA = r)) };
    const probeB = { calls: 0, answer: "final-for-agent-b" };
    const blocked = { calls: 0, answer: "must-not-run" };
    probes.set("agent-api-probe-alpha", probeA);
    probes.set("agent-api-probe-beta", probeB);
    probes.set("agent-api-probe-blocked", blocked);
    const auth = { authorization: `Bearer ${token}` };
    const remote = (path, init = {}, headers = auth) => api(path, {
      ...init, headers: { connection: "close", ...headers },
    }, remoteBase);
    const status = (id, headers) => remote(`/sessions/${id}/status`, {}, headers);
    const submit = (id, request_id, text, headers) => remote(`/sessions/${id}/requests`, {
      method: "POST", body: JSON.stringify({ request_id, text }),
    }, headers);
    const waitResult = (id, rid, wait = 0) => remote(`/sessions/${id}/requests/${rid}?wait_ms=${wait}`);
    try {
      assert((await api(`/sessions/${a}/status`)).status === 200, "public Host allows loopback without token");
      assert((await status(a, {})).status === 401, "remote status without token");
      assert((await status(a, { authorization: "Bearer invalid" })).status === 401, "remote status with wrong token");
      assert((await status(a, { ...auth, origin: "https://example.invalid" })).status === 401, "remote API reuses WebUI origin policy");
      assert((await submit(a, "rejected_auth", "agent-api-probe-blocked", {})).status === 401, "remote submit without token");
      assert((await status(a)).body.busy === false && (await run(["status", a], remoteBase, token)).busy === false, "valid WebUI token works across the non-loopback socket and in the Skill CLI");
      assert((await submit(a, "too_large", "x".repeat(16 * 1024 + 1))).status === 413, "question byte limit");
      assert((await submit(a, "body_too_large", "x".repeat(64 * 1024))).status === 413, "transport body limit");

      const races = await Promise.all(Array.from({ length: 8 }, () => submit(a, "same_key", "agent-api-probe-alpha")));
      const accepted = races.find((r) => r.status === 202);
      const turn = accepted?.body.turn_id;
      assert(turn && races.every((r) => [200, 202].includes(r.status) && r.body.turn_id === turn), "all concurrent retries must reference the same admitted Turn");
      await waitFor(() => probeA.calls === 1, "model received the admitted A request");
      const conflicts = await Promise.all(Array.from({ length: 4 }, (_, i) => submit(a, `conflict_${i}`, "agent-api-probe-blocked")));
      assert(conflicts.every((r) => r.status === 409 && r.body.error === "session_busy"), "distinct IDs cannot queue behind A");
      assert((await waitResult(b, "same_key")).status === 404, "a request ID does not select another Session's Turn");

      const bDone = await run(["ask", b, "agent-api-probe-beta", "--request-id", "same_key", "--wait", "15"], remoteBase, token);
      assert(bDone.outcome === "completed" && bDone.session_id === b && bDone.turn_id !== turn && bDone.final_answer === probeB.answer,
        "independent Session B returns its answer while A is blocked, even with the same request ID");
      const aPending = await waitResult(a, "same_key", 300);
      assert(aPending.status === 200 && aPending.body.turn_id === turn && aPending.body.outcome === null, "bounded wait returns A pending, never B's answer");
      releaseA();
      const aDone = await waitResult(a, "same_key", 5000);
      assert(aDone.status === 200 && aDone.body.session_id === a && aDone.body.request_id === "same_key" && aDone.body.turn_id === turn &&
        aDone.body.outcome === "completed" && aDone.body.final_answer === probeA.answer, "A returns its own final answer and matching identifiers");
      const replay = await submit(a, "same_key", "agent-api-probe-alpha");
      assert(replay.status === 200 && replay.body.duplicate === true && replay.body.turn_id === turn && replay.body.terminal === true,
        "completed requests remain idempotent on a new connection");
      const rejected = await Promise.all(["rejected_auth", "conflict_0", "conflict_1", "conflict_2", "conflict_3"].map((id) => waitResult(a, id)));
      assert(rejected.every((r) => r.status === 404) && (await status(a)).body.busy === false, "rejected submissions left no visible Turn or busy work");
      assert(probeA.calls === 1 && probeB.calls === 1 && blocked.calls === 0, "exactly one model request per accepted probe, none for rejected probes");
      let releaseRace;
      const idleRace = { calls: 0, answer: "final-for-idle-winner", gate: new Promise((r) => (releaseRace = r)) };
      probes.set("agent-api-probe-race", idleRace);
      let contenders;
      try {
        contenders = await Promise.all(Array.from({ length: 4 }, (_, i) => submit(a, `contender_${i}`, "agent-api-probe-race")));
        const winners = contenders.filter((r) => r.status === 202);
        assert(winners.length === 1 && contenders.filter((r) => r.status === 409 && r.body.error === "session_busy").length === 3,
          "one idle Session admits only one of four competing request IDs");
        await waitFor(() => idleRace.calls === 1, "model received the idle winner");
        releaseRace();
        const winner = winners[0].body;
        // POST sockets are already closed. A new process can recover the answer
        // using only the Session and request IDs, with no original connection.
        const recovered = await run(["wait", a, winner.request_id, "--timeout", "15"], remoteBase, token);
        assert(recovered.turn_id === winner.turn_id && recovered.outcome === "completed" && recovered.final_answer === idleRace.answer,
          "winner result is recoverable on a separate connection after submit");
        const losers = await Promise.all(contenders.map((r, i) => r.status === 409 ? waitResult(a, `contender_${i}`) : null));
        assert(losers.every((r) => r === null || r.status === 404) && idleRace.calls === 1 && (await status(a)).body.busy === false,
          "the losing idle submissions never execute or enter the queue");
      } finally { releaseRace(); }
      summary.publicTcp = {
        disabled: 404, noToken: 401, wrongToken: 401, crossOrigin: 401, oversized: 413,
        distinctKeyIdleRace: contenders.map((r) => r.status),
        concurrentSameKey: { replies: races.map((r) => r.status), distinctTurns: 1 }, distinctKeyBusy: conflicts.map((r) => r.status),
        modelCalls: { a: probeA.calls, b: probeB.calls, idleWinner: idleRace.calls, rejected: blocked.calls }, outcomes: [aDone.body.outcome, bDone.outcome],
      };
    } finally { releaseA(); await stop(); }
  }
  console.log("agent-api smoke ok:", JSON.stringify(summary));
} finally {
  release();
  model.closeAllConnections();
  model.close();
}
