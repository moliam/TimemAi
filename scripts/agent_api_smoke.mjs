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
import { readdirSync, statSync, mkdirSync, writeFileSync, readFileSync, existsSync } from "node:fs";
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
const sentScoped = new Set();
const scopedPrompts = [];
let legacyHttpMessages;
let localUserMessages;
let unblockFirstScoped;
const holdFirstScoped = new Promise((done) => { unblockFirstScoped = done; });
let release = () => {};
const gate = new Promise((r) => (release = r));
const probes = new Map();
const feishuPrompts = [];
const groupPrompts = [];
const model = createServer(async (req, res) => {
  let body = ""; for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
  const parsed = JSON.parse(body);
  const sse = (delta, finish = "stop") => { res.write(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`); res.end(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: finish }] })}\n\ndata: [DONE]\n\n`); };
  if (parsed.tools?.some((t) => t.function?.name === "task_finished")) {
    if (body.includes("hello from api")) legacyHttpMessages ??= parsed.messages;
    if (body.includes("local-input-origin-marker")) localUserMessages ??= parsed.messages;
    if (holdFirst) { holdFirst = false; await gate; }
    if (body.includes("hello from feishu") || body.includes("follow-up from feishu")) {
      feishuPrompts.push(JSON.stringify(parsed.messages));
    }
    if (parsed.tools.some((t) => t.function?.name === "external_reply")) {
      const frames = JSON.stringify(parsed.messages);
      scopedPrompts.push(frames);
      const keys = [...new Set(Array.from(frames.matchAll(/EXTERNAL_REQUEST_WHILE_WORKING request_id=(req_[0-9a-f]{32})/g), (m) => m[1]))];
      if (frames.includes("first-scoped-marker") && keys.length === 1 && !sentScoped.has(keys[0] + ":final")) {
        await holdFirstScoped;
      }
      const key = keys.find((id) => !sentScoped.has(id + ":final"));
      if (key) {
        const part = frames.split(`request_id=${key}`)[1];
        const tag = part.split("EXTERNAL_REQUEST_WHILE_WORKING")[0].match(/first-scoped-marker|second-scoped-marker|hello from managed feishu/)?.[0];
        assert(tag, `expected known scoped text for ${key}`);
        const final = tag !== "first-scoped-marker" || sentScoped.has(key + ":progress");
        sentScoped.add(key + (final ? ":final" : ":progress"));
        const reply = tag === "hello from managed feishu" ? finished : `${tag}:${final ? "answer" : "receipt"}`;
        return sse({ tool_calls: [{ index: 0, id: `call_${key}_${final}`, type: "function", function: { name: "external_reply", arguments: JSON.stringify({ request_id: key, reply, final }) } }] }, "tool_call");
      }
    }
    if (body.includes("group verification question")) groupPrompts.push(JSON.stringify(parsed.messages));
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

async function startHost({ reuseMem, publicMode = false, enabled = true, sessionCount = 1, managed = false, advertisedHost = publicHost } = {}) {
  const mem = reuseMem ?? await mkdtemp(join(tmpdir(), "timem-agent-api-"));
  const args = ["--no-open", "--space", mem, "--port", String(PORT)];
  if (enabled) args.push("--agent-api");
  if (publicMode) args.push("--public", "--public-host", advertisedHost);
  const managedReplies = join(mem, "managed-replies.ndjson");
  if (managed && !reuseMem) {
    mkdirSync(join(mem, "bin"));
    writeFileSync(join(mem, "bin", "lark-cli"), readFileSync(larkMock), { mode: 0o700 });
  }
  const host = spawn(binary, args, {
    cwd: mem,
    env: { PATH: managed ? `${join(mem, "bin")}:${process.env.PATH}` : process.env.PATH, ...(managed ? { LARK_MOCK_REPLIES: managedReplies, LARK_MOCK_MANAGED_STOP: `${managedReplies}.stop` } : {}), HOME: mem, USERPROFILE: mem, XDG_RUNTIME_DIR: mem, TIMEM_NO_INDEPENDENT_SCOPE: "1", TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "agent-api-smoke", TIMEM_WORK_INSTRUCTIONS: "off" },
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
  const stop = async (keepMem = false) => {
    ws?.close();
    host.kill("SIGTERM");
    const killer = setTimeout(() => host.kill("SIGKILL"), 5000);
    try { await closed; } finally { clearTimeout(killer); }
    if (!keepMem) await rm(mem, { recursive: true, force: true });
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
    for (const id of sessionIds) {
      const created = inbox.find(e => e.type === "session_created" && e.session.session_id === id).session;
      assert(created.accepts_external_input === enabled, "new Agent inherits the Host's external access policy");
    }
    const inputEvents = id => inbox.filter(e => e.type === "session_external_input_changed" && e.session_id === id);
    return { pid: host.pid, mem, sessionId: sessionIds[0], sessionIds, token, waitFor, stop, managedReplies, send, inputEvents, topics: () => inbox.filter((e) => e.type === "core_topic") };
  } catch (error) {
    await stop();
    throw error;
  }
}

const summary = {};
try {
  // ======================= Agent API + Skill CLI ==========================
  {
    const { sessionId, waitFor, stop, pid, mem } = await startHost();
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

      // Keep all waiters live until the excess request is refused. Abort the
      // connections, then verify a new wait can enter before the Turn finishes.
      const cancel = new AbortController();
      const route = `/sessions/${sessionId}/requests/req_smoke_1`;
      const waiting = Array.from({ length: 65 }, () => api(`${route}?wait_ms=15000`, {
        signal: AbortSignal.any([cancel.signal, AbortSignal.timeout(5000)]),
      }));
      try {
        const excess = await Promise.race(waiting);
        assert(excess.status === 429 && excess.body.error === "api_busy", "waiters must reject overload");
      } finally {
        cancel.abort();
        await Promise.allSettled(waiting);
      }
      await waitFor(async () => (await api(route)).status === 200, "aborted waits leaked slots", 3000);

      // Skill CLI against the same host: busy exit code, bounded wait while busy.
      assert((await run(["status", sessionId])).busy === true, "skill status busy");
      const skillOutputsBusy = await run(["outputs", sessionId]); assert(skillOutputsBusy.busy === true && skillOutputsBusy.turn?.request_id === "req_smoke_1", `skill outputs busy ${JSON.stringify(skillOutputsBusy)}`);
      let busyRc = 0; try { await run(["ask", sessionId, "skill second", "--request-id", "req_skill_2"]); } catch (e) { busyRc = e.code; }
      assert(busyRc === 2, `skill busy exit code ${busyRc}`);
      const skillWaitBusy = await run(["wait", sessionId, "req_smoke_1", "--timeout", "1"]); assert(!skillWaitBusy.outcome && skillWaitBusy.state !== "finished", `skill wait must respect timeout ${JSON.stringify(skillWaitBusy)}`);

      release();
  unblockFirstScoped();
      const done = await waitFor(async () => { const r = await api(`/sessions/${sessionId}/requests/req_smoke_1?wait_ms=1000`); return r.body.outcome ? r : null; }, "turn did not finish");
      assert(done.body.outcome === "completed" && done.body.state === "finished", `outcome ${JSON.stringify(done.body)}`);
      assert(done.body.final_answer === finished, `final_answer ${JSON.stringify(done.body)}`);
      // Retry storms must return the original terminal Turn, never spawn work.
      const rounds = Number(process.env.TIMEM_API_SOAK_ROUNDS ?? 1);
      assert(Number.isInteger(rounds) && rounds >= 1 && rounds <= 10000, "invalid soak rounds");
      for (let round = 0; round < rounds; round++) {
        const start = performance.now();
        for (let wave = 0; wave < (rounds === 1 ? 2 : 100); wave++) {
          await Promise.all(Array.from({ length: 16 }, async (_, i) => {
            const route = ["status", "outputs", "requests/req_smoke_1", "requests"][i % 4];
            const result = await api(`/sessions/${sessionId}/${route}`, route === "requests" ? {
              method: "POST", body: JSON.stringify({ request_id: "req_smoke_1", text: "hello from api" }),
            } : {});
            assert(result.status === 200, `retry burst ${route}: ${result.status}`);
            if (route === "requests") assert(result.body.duplicate && result.body.turn_id === first.body.turn_id,
              "terminal retry must resolve to the same Turn");
            if (route === "requests/req_smoke_1") assert(result.body.outcome === "completed", "stable terminal state");
          }));
        }
        if (rounds > 1 && process.platform === "linux") {
          const status = readFileSync(`/proc/${pid}/status`, "utf8");
          const files = readdirSync(mem, { recursive: true }).map(name =>
            statSync(join(mem, name), { throwIfNoEntry: false })).filter(file => file?.isFile());
          console.log(JSON.stringify({ round, ms: Math.round(performance.now() - start),
            rssKiB: Number(status.match(/VmRSS:\s+(\d+)/)[1]), fds: readdirSync(`/proc/${pid}/fd`).length,
            files: files.length, bytes: files.reduce((sum, file) => sum + file.size, 0) }));
        }
      }
      const legacyBody = legacyHttpMessages?.map((m) => m.content).find((text) => typeof text === "string" && text.includes("hello from api"));
      assert(/(?:^|\n)EXTERNAL_REQUEST_NO_KEY\nAn external request[\s\S]*?Request body follows on the next line, verbatim:\nhello from api(?:\s|$)/.test(legacyBody ?? "") && !legacyBody.includes("EXTERNAL_REQUEST_WHILE_WORKING request_id="), "legacy HTTP body has the runtime source header with no scoped key");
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
    const { sessionIds: [sessionId, groupSession], mem, stop } = await startHost({ sessionCount: 2 });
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
      await exec(binary, ["feishu", "--base", localBase, "--session", sessionId, "--allow", "ou_owner", "--allowed-only", "--sender-name", "ou_owner=测试发送者", "--wait", "30"], { cwd: mem, env: { ...env, FEISHU_ALLOW: "ou_stranger" }, timeout: 45000 });
      const reactionsFor = (path) => readFileSync(`${path}.reactions`, "utf8").trim().split("\n").map(JSON.parse);
      assert(reactionsFor(replies).map((r) => r.message_id).sort().join(",") === "om_owner_1,om_owner_2",
        "only authorized private requests receive one reaction each, even on redelivery");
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
      const hasSourceFields = (prompt, values) => values.every((value) => prompt.includes(value));
      assert(feishuPrompts.length === 2 && hasSourceFields(feishuPrompts[0],
        ["飞书请求来源", "Mock Bot", "ou_bot", "cli_smoke", "测试发送者", "ou_owner", "p2p", "oc_1", "om_owner_1", "hello from feishu"]),
        "the first question reaches Timem with its bot, sender, private conversation and message ID");
      assert(hasSourceFields(feishuPrompts[1], ["hello from feishu", "follow-up from feishu", "测试发送者"]),
        "the follow-up model input includes the previous message and sender label");
      const commandResults = await Promise.all(["status", "outputs"].map((command) => api(`/sessions/${sessionId}/requests/feishu_${command}`)));
      assert(commandResults.every((r) => r.status === 404), "Feishu read-only commands start no Turn");
      const group = { ...feishu("om_group_question", "ou_owner", "@_user_1 group verification question", "group"),
        sender_type: "user", chat_id: "oc_allowed", thread_id: "omt_topic", root_id: "om_root", reply_to: "om_parent",
        mentions: [{ id: "ou_bot", key: "@_user_1" }] };
      writeFileSync(events, [
        { ...group, message_id: "om_wrong_group", chat_id: "oc_other" },
        { ...group, message_id: "om_wrong_sender", sender_id: "ou_stranger" },
        { ...group, message_id: "om_bot_sender", sender_type: "bot" },
        { ...group, message_id: "om_fake_mention", mentions: [] },
        { ...group, message_id: "om_other_mention", mentions: [{ id: "ou_other", key: "@_user_1" }] },
        { ...owner, message_id: "om_private_into_group" }, group, group,
        { ...group, message_id: "om_group_outputs", content: "@_user_1 /outputs" },
      ].map((event) => JSON.stringify(event)).join("\n") + "\n");
      writeFileSync(replies, "");
      writeFileSync(`${replies}.reactions`, "");
      await exec("python3", [gatewaySrc, "--base", localBase, "--session", groupSession, "--allow", "ou_owner",
        "--sender-name", "ou_owner=测试发送者", "--group", "oc_allowed", "--group-name", "测试群", "--bot-open-id", "ou_bot", "--wait", "30"], { env, timeout: 45000 });
      assert(reactionsFor(replies).map((r) => r.message_id).join(",") === group.message_id,
        "only the authorized group mention gets a reaction on the original message");
      const groupReplies = readFileSync(replies, "utf8").trim().split("\n").map(JSON.parse);
      assert(groupReplies.length === 2 && groupReplies[0].message_id === group.message_id && groupReplies[0].in_thread &&
        groupReplies[0].text === finished && groupReplies[1].message_id === "om_group_outputs" && groupReplies[1].in_thread &&
        groupReplies[1].text.includes("群聊不提供 /outputs"), "only authorized mentioned group requests get replies, within the originating thread");
      assert(groupPrompts.length === 1 && hasSourceFields(groupPrompts[0], ["Mock Bot", "ou_bot", "测试群", "测试发送者", "oc_allowed", "omt_topic", "om_root", "om_parent", "om_group_question"]) &&
        !groupPrompts[0].includes("@_user_1") && !groupPrompts[0].includes("hello from feishu"),
        "group prompt contains validated source and no other route's conversation");
      summary.feishu = ["private-text-allow-list", "idempotent", "sender-name", "follow-up-context", "group-mention-and-thread", "/status", "final_answer", "/outputs"];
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
  {
    const { sessionId, token, stop } = await startHost({ publicMode: true, advertisedHost: "192.0.2.42" });
    try {
      const endpoint = `${localBase}/api/external-access/${sessionId}`;
      const projection = await (await fetch(endpoint)).json();
      assert(projection.auth_mode === "webui_token" && projection.scoped === false && !JSON.stringify(projection).includes(token), "normal projection omits the credential");
      const request = (origin) => fetch(endpoint, { method: "POST", headers: origin ? { origin } : {} });
      assert((await request()).status === 401 && (await request("https://other.test")).status === 401, "credential export rejects missing or cross-origin requests");
      const exported = await request(localBase);
      const data = await exported.json();
      assert(exported.ok && exported.headers.get("cache-control") === "no-store" && data.token === token && data.advertised_origin === `http://192.0.2.42:${PORT}`, "explicit same-origin export returns the current token and a credential-free advertised origin");
      const disabled = await fetch(endpoint, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ mem_epoch: projection.mem_epoch, previous: { general_enabled: null, feishu_profile: null }, general_enabled: false, feishu_profile: null }) });
      assert(disabled.ok && (await request(localBase)).status === 404, "disabled Agent cannot export");
    } finally { await stop(); }
  }
  // Real Host (no --agent-api) + a mock lark-cli; no real Feishu subscription.
  {
    const { sessionIds: [a, b], managedReplies, waitFor, stop, send, inputEvents, topics } = await startHost({ enabled: false, sessionCount: 2, managed: true });
    const settings = async (id, changes, headers) => {
      const r = await fetch(`${localBase}/api/external-access/${id}`, {
        signal: AbortSignal.timeout(25000), headers: { "content-type": "application/json", ...headers },
        ...(changes ? { method: "PUT", body: JSON.stringify(changes) } : {}),
      });
      return { status: r.status, body: await r.json() };
    };
    const changes = (old, general_enabled, feishu_profile) => ({ mem_epoch: old.mem_epoch, previous: {
      general_enabled: old.general_enabled, feishu_profile: old.feishu_profile,
    }, general_enabled, feishu_profile });
    try {
      const initial = await settings(a);
      assert(initial.status === 200 && initial.body.general_enabled === null && !initial.body.api_available && initial.body.feishu_profile === null, "default settings inherit disabled flag");
      const [profile] = initial.body.profiles;
      assert(initial.body.profiles.length === 1 && profile.name === "smoke-profile" && profile.app_id === "cli_smoke" && profile.ready && profile.token_status === "valid" && Object.keys(profile).sort().join(",") === "app_id,name,ready,token_status", `discovery exposes only non-secret profile fields: ${JSON.stringify(initial.body)}`);
      assert((await settings(a, changes(initial.body, true, null), { origin: "https://example.invalid" })).status === 401, "cross-origin settings write refused");
      const general = await settings(a, changes(initial.body, true, null));
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === true, "ordinary API enables the sidebar indicator");
      assert(general.status === 200 && (await api(`/sessions/${a}/status`)).status === 200 && (await api(`/sessions/${b}/status`)).status === 404, "general activation is per-Agent without launch flag");
      assert((await settings(a, changes(initial.body, false, null))).status === 409, "stale settings write refused");
      assert((await settings(a, changes(general.body, true, "unconfigured"))).status === 422, "unknown profile does not save");
      const submitScoped = (request_id, text) => api(`/sessions/${a}/requests`, { method: "POST", body: JSON.stringify({ request_id, text }) });
      const first = await submitScoped("scoped1", "first-scoped-marker");
      assert(first.status === 202 && first.body.scoped === true && first.body.parallel_waits === true, `scoped admission ${JSON.stringify(first)}`);
      await waitFor(() => scopedPrompts.some((frame) => frame.includes("first-scoped-marker")), "first scoped dispatch");
      const beforeSecond = await api(`/sessions/${a}/status`);
      const second = await submitScoped("scoped2", "second-scoped-marker");
      assert(second.status === 202 && first.body.turn_id === second.body.turn_id && second.body.scoped === true, `busy scoped admission ${JSON.stringify({ first, beforeSecond, second, keyCount: Array.from(scopedPrompts[0].matchAll(/request_id=req_[0-9a-f]{32}/g)).length })}`);
      assert((await submitScoped("scoped2", "ignored duplicate")).status === 200, "scoped duplicates are not enqueued");
      const projection = await api(`/sessions/${a}/outputs`);
      assert(projection.body.final_answer === null && projection.body.partial_output === null, "scoped Turn not exposed by /outputs");
      unblockFirstScoped();
      const getScoped = (id, seq) => api(`/sessions/${a}/requests/${id}?wait_ms=6000&after_reply_seq=${seq}`);
      const receipt = await getScoped("scoped1", 0);
      assert(receipt.body.replies[0]?.text === "first-scoped-marker:receipt" && receipt.body.replies[0]?.final === false, `scoped receipt ${JSON.stringify({receipt, sent: [...sentScoped], diagnostic: scopedPrompts.at(-1)?.match(/.{0,100}(?:unknown_request_id|request_closed|host_unavailable|recorded|external_reply_final_invalid).{0,100}/g)?.slice(-12) })}`);
      const answers = await Promise.all([getScoped("scoped1", 1), getScoped("scoped2", 0)]);
      for (const [i, marker] of ["first", "second"].entries()) {
        const v = answers[i].body;
        assert(v.outcome === "completed" && v.replies.length === 1 && v.replies[0].text === `${marker}-scoped-marker:answer` && v.replies[0].final === true && v.final_answer === undefined && v.partial_output === undefined, `isolated scoped answer ${JSON.stringify(v)}`);
      }
      await waitFor(async () => (await api(`/sessions/${a}/status`)).body.busy === false, "scoped Turn finished");
      // Registration notices reach the WebUI timeline as sanitized system rows: channel + phase only,
      // never the request key or the reply body, and the private topic / tool row stay suppressed.
      const recordedNotices = topics().filter((e) => e.event?.topic?.name === "core.external.reply.recorded").map((e) => e.event.payload);
      assert(recordedNotices.length === 3 && recordedNotices.filter((p) => p.channel === "http" && p.phase === "progress").length === 1 && recordedNotices.filter((p) => p.channel === "http" && p.phase === "final").length === 2 && recordedNotices.every((p) => Object.keys(p).sort().join() === "channel,phase"), `sanitized recorded notices ${JSON.stringify(recordedNotices)}`);
      const recordedRows = topics().filter((e) => e.event?.topic?.name === "core.external.reply.recorded");
      assert(recordedRows.length === 3 && recordedRows.every((e) => e.turn_id === first.body.turn_id), `recorded notices attach to the scoped turn ${JSON.stringify(recordedRows.map((e) => e.turn_id))}`);
      assert(!topics().some((e) => e.type === "core_topic" && e.event?.topic?.name === "core.external.reply"), "private external reply topic is not broadcast");
      assert(!topics().some((e) => e.type === "core_topic" && e.event?.topic?.name === "core.action" && e.event?.payload?.action === "external_reply"), "external_reply tool row is not broadcast");
      assert(!JSON.stringify(topics().filter((e) => e.type === "core_topic" && e.event?.topic?.name === "core.external.reply.recorded")).includes("scoped-marker:answer"), "recorded notice carries no reply body");
      send({ type: "turn_submit", command_id: "local-input-origin", session_id: a, text: "local-input-origin-marker", attachment_ids: [] });
      await waitFor(() => localUserMessages, "local WebUI input reached model");
      assert(localUserMessages.some((m) => m.role === "user" && JSON.stringify(m.content).includes("local-input-origin-marker")), "WebUI input retains the local user role even while HTTP access is enabled");
      await waitFor(async () => (await api(`/sessions/${a}/status`)).body.busy === false, "local Turn finished");
      const connected = await settings(a, changes(general.body, false, "cli_smoke"));
      assert(connected.status === 200 && connected.body.feishu_profile === "smoke-profile" && connected.body.feishu_running, `app ID resolves to running profile: ${JSON.stringify(connected)}`);
      assert((await api(`/sessions/${a}/status`)).status === 404, "Feishu-only does not open general access");
      const bDefault = (await settings(b)).body;
      const conflict = await settings(b, changes(bDefault, false, "smoke-profile"));
      assert(conflict.status === 200 && !conflict.body.feishu_running && conflict.body.feishu_error === "feishu_app_in_use", "same app cannot listen twice in one Host");
      const snapshot = await (await fetch(`${localBase}/api/snapshot`)).json();
      const row = id => snapshot.sessions.find(s => s.session_id === id);
      assert(row(a).accepts_external_input && !row(b).accepts_external_input && !inputEvents(b).length, "only running Feishu bindings appear enabled on reconnect");
      assert(!("external_access" in row(a)), "sidebar projections omit private external settings");
      const replies = await waitFor(() => {
        if (!existsSync(managedReplies)) return;
        const rows = readFileSync(managedReplies, "utf8").trim().split("\n").map(JSON.parse);
        return rows.length >= 2 && rows;
      }, "managed Feishu replies");
      assert(replies.length === 2 && replies.some((r) => r.message_id === "om_managed_owner" && r.text === finished && r.key.endsWith(":seq1")) && replies.some((r) => r.message_id === "om_managed_outputs" && r.text.includes("不提供")) && replies.every((r) => r.profile === "smoke-profile"), `owner-only managed Feishu replies without shared outputs: ${JSON.stringify(replies)}`);
      const reactions = await waitFor(() => {
        if (!existsSync(`${managedReplies}.reactions`)) return;
        const contents = readFileSync(`${managedReplies}.reactions`, "utf8").trim();
        return contents && contents.split("\n").map(JSON.parse);
      }, "managed Feishu reaction");
      assert(reactions.length === 1 && reactions[0].message_id === "om_managed_owner" && reactions[0].profile === "smoke-profile",
        "managed Feishu reacts only to the owner request with the bound bot profile");
      assert(scopedPrompts.some((p) => ["hello from managed feishu", "format Feishu renders well", "Mock Bot", "ou_bot", "cli_smoke", "Mock Owner", "ou_owner", "oc_managed", "om_managed_owner"].every((value) => p.includes(value))), "managed Feishu model input contains guidance, bot, peer, conversation and message identity");
      assert(scopedPrompts.some((p) => p.includes("first-scoped-marker") && !p.includes("format Feishu renders well")), "API-only guidance does not include Feishu formatting");
      assert(scopedPrompts.some((p) => p.includes("first-scoped-marker") && p.includes("whose own input keeps its user role")), "runtime system guidance distinguishes external traffic from local user input");
      summary.scoped = ["idle", "busy", "duplicate", "reply-cursor", "own-reply-only", "Feishu-guidance", "recorded-notice"];
      const reread = (await settings(a)).body;
      assert(reread.general_enabled === false && reread.feishu_profile === "smoke-profile" && reread.feishu_running, "settings read back from Host");
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === true, "Feishu-only indicator");
      const beforeDisable = inputEvents(a).length;
      const disabled = await settings(a, changes(reread, false, null));
      await waitFor(() => inputEvents(a).length > beforeDisable && inputEvents(a).at(-1)?.accepts_external_input === false, "disable clears the indicator");
      assert(disabled.status === 200 && !disabled.body.feishu_running && disabled.body.feishu_profile === null && (await api(`/sessions/${a}/status`)).status === 404, "disable revokes the binding and leaves ordinary API closed");
      await rm(`${managedReplies}.stop.pid`, { force: true });
      const restarted = await settings(a, changes(disabled.body, false, "smoke-profile"));
      assert(restarted.body.feishu_running, "restart managed listener for exit test");
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === true, "reconnected indicator");
      const gatewayPid = await waitFor(() => {
        const pid = Number(readFileSync(`${managedReplies}.stop.pid`, "utf8"));
        return Number.isInteger(pid) && pid > 1 && pid;
      }, "isolated mock reports its managed gateway PID");
      process.kill(gatewayPid, "SIGKILL");
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === false, "killed gateway clears indicator without a settings read");
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === true, "Host automatically restarts the listener without a PUT");
      assert((await settings(a)).body.feishu_running, "recovered listener is reported running");
      assert(Number(readFileSync(`${managedReplies}.stop.pid`, "utf8")) !== gatewayPid, "recovery starts a new gateway process");
      writeFileSync(`${managedReplies}.stop`, "stop");
      await waitFor(() => inputEvents(a).at(-1)?.accepts_external_input === false, "second exit");
      const down = (await settings(a)).body;
      assert(down.feishu_error === "feishu_gateway_reconnecting", "pending retry is visible");
      assert((await settings(a, changes(down, false, null))).body.feishu_profile === null, "disable cancels pending recovery");
      await rm(`${managedReplies}.stop`);
      await sleep(3500);
      assert(inputEvents(a).at(-1)?.accepts_external_input === false && !(await settings(a)).body.feishu_running, "explicit disable does not resurrect listener");
      summary.externalAccess = ["sidebar-events", "listener-auto-restart", "disable-cancels-restart", "default-off", "general-per-Agent", "cross-origin", "stale-conflict", "app-id-resolution", "Feishu-only", "duplicate-app-refused", "owner-only", "no-shared-output", "readback", "disable"];
    } finally { await stop(); }
  }
  // A fresh Host must not start saved listeners until a Web client opts in.
  {
    let host = await startHost({ enabled: false, managed: true, sessionCount: 2 });
    const [a, b] = host.sessionIds;
    const claim = (body = {}, origin = localBase) => fetch(`${localBase}/api/external-access-recovery`, {
      method: "POST", headers: { origin, "content-type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(25000),
    });
    const settings = id => `${localBase}/api/external-access/${id}`;
    try {
      for (const id of [a, b]) {
        const previous = await (await fetch(settings(id))).json();
        const saved = await fetch(settings(id), { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({
          mem_epoch: previous.mem_epoch, previous: { general_enabled: null, feishu_profile: null },
          general_enabled: id === b, feishu_profile: id === a ? "smoke-profile" : null,
        }) });
        assert(saved.ok, "persist startup fixture");
      }
      await host.stop(true);
      host = await startHost({ reuseMem: host.mem, enabled: false, managed: true, sessionCount: 0 });
      assert((await claim({}, "https://other.test")).status === 401, "cross-origin cannot consume prompt");
      const offers = await Promise.all([claim(), claim()].map(async r => (await r).json()));
      const { items, ticket, mem_epoch } = offers.find(o => o.items.length);
      assert(offers.filter(o => !o.items.length).length === 1 && items.length === 2, "only one browser receives recovery");
      assert(items.some(i => i.session_id === a && i.feishu && !i.general) && items.some(i => i.session_id === b && i.general && !i.feishu), "distinguish saved listener and live API");
      assert(!(await (await fetch(settings(a))).json()).feishu_running, "claim does not connect");
      const start = { session_id: a, ticket, mem_epoch };
      for (const invalid of [{ ticket: "invalid" }, { mem_epoch: mem_epoch + 1 }, { session_id: b }]) {
        assert((await claim({ ...start, ...invalid })).status === 409, "only listed, current Feishu bindings can start");
      }
      assert((await (await claim(start)).json()).feishu_running, "selected gateway starts");
      assert((await claim(start)).status === 409, "replay rejected");
      assert((await (await fetch(settings(a))).json()).feishu_running, "Host reports listener");
      summary.startupRecovery = "passed";
    } finally { await host.stop(); }
  }
  console.log("agent-api smoke ok:", JSON.stringify(summary));
} finally {
  release();
  unblockFirstScoped();
  model.closeAllConnections();
  model.close();
}
