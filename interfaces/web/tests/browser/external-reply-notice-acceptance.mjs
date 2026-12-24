// External-reply notice acceptance: a successful external reply registration
// (core.external.reply.recorded) must render as its own system row in the live
// stream while the work panel is collapsed: same shell and mark size as other
// system notices, readable channel/phase text, no request key or reply body, and
// never folded into the tool group. A snapshot replay (refresh/reconnect) must
// restore the same rows. Runs against the built dist through an in-process
// scripted host (never the development instance).
import { createStartupDiagnostics } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distDir = process.env.TIMEM_WEB_DIST ? resolve(process.env.TIMEM_WEB_DIST) : resolve(root, "dist");
const chromeCandidates = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) throw new Error(`Chrome/Chromium not found; checked: ${chromeCandidates.join(", ")}`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  let last;
  while (Date.now() < deadline) {
    try { last = await check(); if (last) return last; } catch (error) { last = error.message; }
    await sleep(100);
  }
  throw new Error(`timed out: ${message} (last ${JSON.stringify(last)})`);
}

const now = Date.now();
const SESSION = "session-1";
const TURN = "turn-1";
const REQUEST_ID = "req-1";
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null };
const runningAction = {
  event_id: "ev-2", source: "core_topic", created_at_ms: now - 2_000,
  payload: { session_id: SESSION, topic: { name: "core.action", attributes: { event: "start", action_id: "act-1" } }, state: { name: "running" },
    payload: { action: "run_bash", input: { cmd: "cargo test -p timem --locked" }, event: "start", status: "running", action_id: "act-1" } },
};
function makeSnapshot() {
  const turn = {
    turn_id: TURN, state: "working", created_at_ms: now - 20_000,
    user_entries: [{ kind: "task", text: "跑一下测试", created_at_ms: now - 20_000 }],
    events: [
      { event_id: "ev-1", source: "core_topic", created_at_ms: now - 10_000, payload: { session_id: SESSION, topic: { name: "core.model.response", attributes: {} }, state: { name: "waiting_model" }, payload: { turn_id: TURN, attempt: 1, round: 1, free_talk: "先查一下状态。" } } },
      runningAction,
      { event_id: "ev-3", source: "core_topic", created_at_ms: now - 1_000, payload: { session_id: SESSION, topic: { name: "core.action", attributes: {} }, state: { name: "completed" }, payload: { action: "run_bash", input: { cmd: "cargo test -p timem --locked" }, event: "end", status: "completed", action_id: "act-1" } } },
      { event_id: "ev-4", source: "core_topic", created_at_ms: now - 500, payload: { session_id: SESSION, topic: { name: "core.external.reply.recorded", attributes: {} }, state: { name: "recorded" }, payload: { channel: "feishu", phase: "progress" } } },
      { event_id: "ev-ref", source: "core_topic", created_at_ms: now - 400, payload: { session_id: SESSION, topic: { name: "core.context.compact", attributes: {} }, state: { name: "requested" }, payload: { phase: "requested", estimated_prompt_tokens: 120000 } } },
    ],
    final_answer: null, completion: null,
  };
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, claude_codex_tool_discovery: false, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [{
      session_id: SESSION, display_name: "External reply", ordinal: 0, group_id: null, state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
      tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }], workers: [worker], active_context_id: "context-1", primary_worker_id: "worker-1",
      attachments: [], roles: [], messages: [], turns: [turn], history_before_cursor: null, history_has_more: false, active_turn_id: TURN, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    }],
    role_library: { roles: [], groups: [] }, session_groups: [],
  };
}

function encodeFrame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  const header = Buffer.alloc(4);
  header[0] = 0x81; header[1] = 126; header.writeUInt16BE(payload.length, 2);
  return Buffer.concat([header, payload]);
}
function makePeer(socket, onJson) {
  let buffer = Buffer.alloc(0);
  socket.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    while (buffer.length >= 2) {
      const opcode = buffer[0] & 0x0f;
      let length = buffer[1] & 0x7f;
      let offset = 2;
      if (length === 126) { if (buffer.length < 4) return; length = buffer.readUInt16BE(2); offset = 4; }
      else if (length === 127) { if (buffer.length < 10) return; length = Number(buffer.readBigUInt64BE(2)); offset = 10; }
      const masked = Boolean(buffer[1] & 0x80);
      const mask = masked ? buffer.subarray(offset, offset + 4) : null;
      if (masked) offset += 4;
      if (buffer.length < offset + length) return;
      const payload = Buffer.from(buffer.subarray(offset, offset + length));
      buffer = buffer.subarray(offset + length);
      if (mask) for (let i = 0; i < payload.length; i += 1) payload[i] ^= mask[i % 4];
      if (opcode === 0x8) { socket.end(); return; }
      if (opcode === 0x1) { try { onJson(JSON.parse(payload.toString("utf8"))); } catch {} }
    }
  });
  return { send: (event) => socket.write(encodeFrame(event)) };
}

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(distDir, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(distDir + "/"), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch { response.writeHead(404); response.end("not found"); }
  });
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => commands.push(command));
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    // The client requires contiguous event_seq after the hello cursor.
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands,
    send(event) { const seq = ++eventSeq; for (const peer of peers) peer.send({ type: "semantic_event", event_seq: seq, event }); },
    close() { return new Promise((resolve) => server.close(resolve)); },
  };
}

async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}
async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-external-reply-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
    "--lang=zh-CN", "--accept-lang=zh-CN",
    "--no-first-run", "--no-default-browser-check",
    "--disable-background-networking", "--disable-component-update", "--disable-sync",
    "--window-size=1280,900", "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const startup = createStartupDiagnostics(child, chrome);
  try {
    let port = null;
    await waitFor(async () => {
      if (startup.stopped()) return false;
      port = await readDevToolsPort(profile);
      startup.port(port);
      if (port === null) return false;
      return startup.probe(`http://127.0.0.1:${port}/json/version`);
    }, () => startup.failure(), 30000);
    const target = await (await fetch(
      `http://127.0.0.1:${port}/json/new?${encodeURIComponent(url)}`,
      { method: "PUT" },
    )).json();
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      socket.addEventListener("open", resolve, { once: true });
      socket.addEventListener("error", reject, { once: true });
    });
    let sequence = 0;
    const requests = new Map();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (!message.id || !requests.has(message.id)) return;
      const { resolve, reject } = requests.get(message.id);
      requests.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result);
    });
    const call = (method, params = {}) => new Promise((resolve, reject) => {
      const id = ++sequence;
      requests.set(id, { resolve, reject });
      socket.send(JSON.stringify({ id, method, params }));
    });
    await call("Runtime.enable"); await call("Page.enable");
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate,
      async close() { socket.close(); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }); },
    };
  } catch (error) {
    if (child.exitCode === null) child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true }).catch(() => {});
    throw error;
  }
}


const noticeState = `(() => {
  const rows = [...document.querySelectorAll('.turn-interaction.active .external-reply-notice')];
  const marks = rows.map((row) => row.querySelector('.activity-mark svg'));
  const reference = document.querySelector('.turn-interaction.active .system-notice:not(.external-reply-notice) .activity-mark svg');
  return {
    count: rows.length,
    texts: rows.map((row) => row.textContent.trim()),
    roles: rows.map((row) => row.getAttribute('role')),
    visible: rows.map((row) => { const r = row.getBoundingClientRect(); return r.width > 0 && r.height > 0; }),
    markSizes: marks.map((mark) => mark ? [mark.getAttribute('width'), mark.getAttribute('height')] : null),
    markClasses: marks.map((mark) => mark ? mark.getAttribute('class') : null),
    referenceSize: reference ? [reference.getAttribute('width'), reference.getAttribute('height')] : null,
    referenceClass: reference ? reference.getAttribute('class') : null,
    inToolFold: rows.map((row) => !!row.closest('.stream-tool-run')),
    toolFoldCount: document.querySelectorAll('.turn-interaction.active .stream-tool-run').length,
    inWorkPanel: rows.map((row) => !!row.closest('.work-panel, .turn-work-panel')),
    toggle: document.querySelector('.turn-interaction.active .work-collapse-toggle')?.getAttribute('aria-expanded') ?? null,
    overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;
const pushNotice = (host, id, channel, phase) => host.send({
  type: "core_topic", session_id: SESSION, turn_id: TURN, turn_event_id: id,
  event: { session_id: SESSION, worker_id: "worker-1", context_id: "context-1", topic: { name: "core.external.reply.recorded", attributes: {} }, state: { name: "recorded" }, payload: { channel, phase } },
});

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    await waitFor(() => browser.evaluate(`!!document.querySelector('.turn-interaction.active .stream-continuous-process')`), "live stream renders for the working turn");
    // 1. Snapshot replay: the recorded progress notice restores as one system row.
    const restored = await waitFor(async () => { const s = await browser.evaluate(noticeState); return s.count === 1 && s; }, "snapshot notice restored");
    assert(restored.toggle === null || restored.toggle === "false", `work panel not expanded ${JSON.stringify(restored.toggle)}`);
    assert(restored.texts[0].includes("已登记飞书进度回复"), `restored text ${JSON.stringify(restored.texts)}`);
    assert(!/secret|req_|request_id/.test(restored.texts.join(" ")), `no key or body leaks ${JSON.stringify(restored.texts)}`);
    assert(restored.visible.every(Boolean) && restored.roles.every((r) => r === "status"), `visible status rows ${JSON.stringify(restored)}`);

    // 2. Live notices (remaining channel/phase pairs) render as separate rows outside the tool fold.
    pushNotice(host, "tev-5", "feishu", "final");
    pushNotice(host, "tev-6", "http", "progress");
    pushNotice(host, "tev-7", "http", "final");
    const live = await waitFor(async () => { const s = await browser.evaluate(noticeState); return s.count === 4 && s; }, "four notice rows");
    assert(live.texts[1].includes("已登记飞书最终回复") && live.texts[2].includes("已登记外部 API 进度回复") && live.texts[3].includes("已登记外部 API 最终回复"), `live texts ${JSON.stringify(live.texts)}`);
    assert(live.inToolFold.every((v) => !v), `notices must not be folded into the tool group ${JSON.stringify(live.inToolFold)}`);
    assert(live.toggle === null || live.toggle === "false", `work panel not expanded ${JSON.stringify(live.toggle)}`);
    assert(live.toolFoldCount === 1, `the scenario really has a tool fold to hide in ${live.toolFoldCount}`);
    const foldText = await browser.evaluate(`document.querySelector('.turn-interaction.active .stream-tool-run')?.textContent ?? ''`);
    assert(!foldText.includes("已登记"), `notice text must not appear inside the tool fold ${JSON.stringify(foldText)}`);
    assert(!live.overflow, "no horizontal overflow");

    // 3. The mark matches the system-notice icon language (same Lucide class and 13px box).
    const reference = await browser.evaluate(`(() => { const el = document.querySelector('.turn-interaction.active .system-notice:not(.external-reply-notice) .activity-mark svg'); return el ? { size: [el.getAttribute('width'), el.getAttribute('height')], cls: el.getAttribute('class') } : null; })()`);
    const expectedSize = reference?.size ?? ["13", "13"];
    assert(reference, "the scenario has another system notice (free talk/reasoning) to compare the mark against");
    assert(reference.cls.startsWith("lucide "), `reference mark is a Lucide icon ${reference.cls}`);
    assert(live.markSizes.every((s) => s && s[0] === expectedSize[0] && s[1] === expectedSize[1]), `mark size ${JSON.stringify(live.markSizes)} vs ${JSON.stringify(expectedSize)}`);
    assert(live.markClasses.every((c) => c === "lucide lucide-send"), `mark is the Lucide Send icon ${JSON.stringify(live.markClasses)}`);

    // 4. Geometry: dark/light at 1280/390, inside the column, visible.
    for (const width of [1280, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      for (const theme of ["dark", "light"]) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        const s = await browser.evaluate(noticeState);
        assert(s.count === 4 && s.visible.every(Boolean) && !s.overflow && s.inToolFold.every((v) => !v), `geometry ${width} ${theme} ${JSON.stringify(s)}`);
      }
    }
    assert(host.commands.filter((c) => c.type === "topic_reply").length === 0, "notices need no reply");

    console.log("PASS external-reply notice acceptance: snapshot replay restores the row, live notices render as separate system rows (icon matches system notices, zh text), never inside the tool fold, dark/light 1280/390 geometry");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
