import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createStartupDiagnostics } from "./browser-startup.mjs";

// 用户反馈：不得让 session 因 turns 加载优化看起来"停了/空了"。
// 场景：快照把会话 turns 省略（预算），用户切过去时它正在流式输出。
//  - live turn 先于 session_turns 响应到达：时间线显示最新输出 + 顶部
//    "正在加载更早的记录…"横幅，而不是在输出下方挂一个居中 spinner。
//  - session_turns 响应（Host 发送时刻的旧 live 副本）后到：正在阅读的流式
//    文本不得倒退；历史 turns 填入，横幅消失。
const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const chromeCandidates = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) {
  throw new Error(
    `Chrome/Chromium not found; checked: ${chromeCandidates.join(", ")}`,
  );
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 15000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const worker = () => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state: "ready", parent_worker_id: null,
});
// Real restored turns materialize every history user record (task plus
// same-millisecond supplements) as user entries; the snapshot messages array
// mirrors them for the client message repository.
const finishedTurn = (entryTexts) => ({
  turn_id: "turn-history",
  state: "finished",
  created_at_ms: 1,
  user_entries: entryTexts.map((text, index) => ({
    kind: index === 0 ? "task" : "supplement",
    text,
    created_at_ms: 1,
  })),
  events: [],
  final_answer: null,
  completion: { stop_reason: "TurnComplete" },
});
const longAnswer = (n) => Array.from({ length: n }, (_, i) => `line ${i} ${"x".repeat(60)}`).join("\n\n");
const liveTurn = (marker) => ({ turn_id: "turn-live", state: "working", created_at_ms: 2, user_entries: [{ kind: "task", text: marker, created_at_ms: 2 }], events: [], final_answer: null, completion: null });
const makeSession = (messages, entryTexts) => ({
  session_id: "session-1", display_name: "Duplicate history", ordinal: 0,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker()], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages, turns: [], turns_omitted: true, state: "working", active_turn_id: "turn-live",
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" },
    dispatching_command_id: null,
  },
});
const otherSession = () => ({
  session_id: "session-2", display_name: "Other session", ordinal: 1, group_id: null,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [],
  contexts: [{ context_id: "context-2", current_dir: "/work", worker_ids: ["worker-2"] }],
  workers: [{ ...worker(), worker_id: "worker-2", context_id: "context-2" }],
  active_context_id: "context-2", primary_worker_id: "worker-2",
  attachments: [], roles: [], messages: [], turns: [finishedTurn(["hello"])],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 0, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
});
const makeSnapshot = (session) => ({
  server: {
    version: "ui-acceptance", protocol_version: 1, port: 0,
    bind_host: "127.0.0.1", public_access: false, debug_mode: false,
    performance_trace: false,
    mem: {
      space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test",
      memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5,
      temporary_capacity_bytes: null, conversation_capacity_bytes: null,
    },
    runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"],
    mcp_servers: [],
    model_endpoints: [{
      id: "endpoint-1", name: "Acceptance endpoint", model: "test-model",
      api_protocol: "openai-compatible", response_protocol: "xml",
      base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000,
      max_llm_output_tokens: 4096, stream: true, api_key_configured: true,
      http_headers: {},
    }],
  },
  sessions: [session, otherSession()], role_library: { roles: [], groups: [] }, session_groups: [],
});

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
      if (length === 126) {
        if (buffer.length < 4) return;
        length = buffer.readUInt16BE(2); offset = 4;
      } else if (length === 127) {
        if (buffer.length < 10) return;
        length = Number(buffer.readBigUInt64BE(2)); offset = 10;
      }
      const masked = Boolean(buffer[1] & 0x80);
      const mask = masked ? buffer.subarray(offset, offset + 4) : null;
      if (masked) offset += 4;
      if (buffer.length < offset + length) return;
      const payload = Buffer.from(buffer.subarray(offset, offset + length));
      buffer = buffer.subarray(offset + length);
      if (mask) for (let i = 0; i < payload.length; i += 1) payload[i] ^= mask[i % 4];
      if (opcode === 0x8) { socket.end(); return; }
      if (opcode === 0x1) onJson(JSON.parse(payload.toString("utf8")));
    }
  });
  return { send: (event) => socket.write(encodeFrame(event)) };
}

async function startHost(messages, entryTexts, script = {}) {
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(root, "dist", pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(resolve(root, "dist")), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch {
      response.writeHead(404); response.end("not found");
    }
  });
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    const peer = makePeer(socket, (json) => script.onCommand?.(json));
    socket.on("error", () => {});
    peer.send({ type: "hello", snapshot: makeSnapshot(makeSession(messages, entryTexts)), event_cursor: 0, event_replay_floor: 0 });
    script.onPeer?.(peer);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}

async function waitForProcessExit(child, timeoutMs) {
  if (child.exitCode !== null) return true;
  return Promise.race([
    new Promise((resolve) => child.once("exit", () => resolve(true))),
    sleep(timeoutMs).then(() => false),
  ]);
}
async function removeBrowserProfile(profile) {
  const deadline = Date.now() + 5000;
  while (true) {
    try {
      await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
      return;
    } catch (error) {
      if (Date.now() >= deadline || !["EBUSY", "ENOTEMPTY", "EPERM"].includes(error?.code)) throw error;
    }
    await sleep(100);
  }
}
async function stopBrowserProcess(child, profile) {
  if (child.exitCode === null) child.kill("SIGTERM");
  if (!(await waitForProcessExit(child, 2500)) && child.exitCode === null) {
    child.kill("SIGKILL");
    await waitForProcessExit(child, 2500);
  }
  await removeBrowserProfile(profile);
}
async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-dup-history-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",  "--no-sandbox", "--disable-dev-shm-usage",
    "--lang=zh-CN", "--accept-lang=zh-CN",
    "--no-first-run", "--no-default-browser-check",
    "--disable-background-networking", "--disable-component-update", "--disable-sync",
    "--window-size=1440,1000", "about:blank",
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
    const exceptions = [];
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.exceptionThrown") {
        const detail = message.params.exceptionDetails;
        exceptions.push(detail.text ?? detail.exception?.description ?? "unknown exception");
        return;
      }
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
      evaluate, exceptions,
      async close() {
        socket.close();
        await stopBrowserProcess(child, profile);
      },
    };
  } catch (error) {
    await stopBrowserProcess(child, profile);
    throw error;
  }
}

async function main() {
  const commands = [];
  let peer = null;
  const host = await startHost([], [], {
    onCommand: (json) => { commands.push(json); },
    onPeer: (p) => { peer = p; },
  });
  const browser = await startBrowser(host.url);
  try {
    const bodyText = () => browser.evaluate("document.body.innerText");
    let eventSeq = 0;
    const semantic = (event) => ({ type: "semantic_event", event_seq: ++eventSeq, event });
    const viewportGeometry = () => browser.evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); return { top: Math.round(v.scrollTop), height: v.scrollHeight, client: v.clientHeight, distance: Math.round(v.scrollHeight - v.scrollTop - v.clientHeight) }; })()`);
    const clickSession = (id) => browser.evaluate(`document.querySelector('[data-session-id="${id}"] .session')?.click()`);
    await waitFor(async () => (await bodyText()).includes("正在加载会话内容"), "omitted session should show the loading placeholder");
    await waitFor(() => commands.some((c) => c.type === "session_turns_load"), "client should request omitted turns on selection");
    peer.send(semantic({ type: "turn_started", session_id: "session-1", context_id: "context-1", worker_id: "worker-1", turn: liveTurn("first chunk") }));
    await waitFor(async () => (await bodyText()).includes("first chunk"), "live output should render while turns are still omitted");
    // A long-running task: the live turn keeps producing while the user is
    // away, and the history the host sends on re-activation is long.
    await sleep(700);
    for (const marker of ["second chunk", "third chunk"]) {
      peer.send(semantic({ type: "turn_updated", session_id: "session-1", turn: liveTurn(`first chunk ${marker}`) }));
      await waitFor(async () => (await bodyText()).includes(marker), `stream should advance (${marker})`);
    }
    await sleep(200);
    const beforeSwitch = await viewportGeometry();
    assert(beforeSwitch.distance <= 2, `follower must be at the bottom before switching: ${JSON.stringify(beforeSwitch)}`);
    // Switch away, let the task keep running in the background.
    await clickSession("session-2");
    await waitFor(async () => (await bodyText()).includes("Other session") && (await bodyText()).includes("hello"), "other session should be active");
    await sleep(400);
    peer.send(semantic({ type: "turn_updated", session_id: "session-1", turn: liveTurn("first chunk second chunk third chunk background chunk") }));
    await sleep(300);
    // Switch back: the session is omitted (history never loaded), working, and
    // longer than one screen.
    await clickSession("session-1");
    await waitFor(async () => (await bodyText()).includes("background chunk"), "working session should be active again with the background output");
    // The first session_turns_load is still in flight, so re-activation does
    // not issue a second one; the single late reply below serves both.
    await sleep(250);
    const afterReturn = await viewportGeometry();
    // The history response lands after the activation settle window (600ms).
    peer.send({ type: "session_turns", session_id: "session-1", turns: [
      { ...finishedTurn(["old task a"]), turn_id: "turn-1", final_answer: longAnswer(40) },
      { ...finishedTurn(["old task b"]), turn_id: "turn-2", final_answer: longAnswer(40) },
      liveTurn("first chunk second chunk third chunk background chunk"),
    ] });
    await waitFor(async () => (await bodyText()).includes("old task b"), "loaded history should render");
    await waitFor(async () => (await browser.evaluate(`document.querySelectorAll('.timeline-history-loading').length`)) === 0, "banner should clear once turns are loaded");
    await sleep(1200);
    const afterHistory = await viewportGeometry();
    assert(afterReturn.distance <= 2, `on return, the working session must rest at the latest content (distance=${afterReturn.distance}, before=${JSON.stringify(beforeSwitch)}, after=${JSON.stringify(afterReturn)})`);
    assert(afterHistory.distance <= 2, `after late history, the working session must stay at the latest content (distance=${afterHistory.distance}, return=${JSON.stringify(afterReturn)}, after=${JSON.stringify(afterHistory)})`);
    // More output arrives while active: still follows.
    peer.send(semantic({ type: "turn_updated", session_id: "session-1", turn: liveTurn("first chunk second chunk third chunk background chunk fifth chunk") }));
    await waitFor(async () => (await bodyText()).includes("fifth chunk"), "stream should continue after switching back");
    await sleep(200);
    const afterMore = await viewportGeometry();
    assert(afterMore.distance <= 2, `still following after switching back: ${JSON.stringify(afterMore)}`);
    // The task finishes: the reserved bottom gap is cleared and the archived
    // frame changes height in later commits; the browser clamps scrollTop when
    // the content shrinks before the final frame lands. The view must still
    // end at the latest content (regression: it rested ~22px short).
    peer.send(semantic({ type: "turn_finished", session_id: "session-1", turn_id: "turn-live", outcome: { text: "done", completion: { stop_reason: "TurnComplete" } } }));
    await waitFor(async () => !/\bworking\b/.test((await browser.evaluate(`document.querySelector('.session-row.active')?.className`)) ?? ""), "session should leave the working state after turn_finished");
    await sleep(900);
    const afterFinish = await viewportGeometry();
    assert(afterFinish.distance <= 2, `after the task finishes, the view must end at the latest content: ${JSON.stringify(afterFinish)}`);
    assert(browser.exceptions.length === 0, `page threw: ${browser.exceptions.join(" | ")}`);
    console.log("working-session-switch-scroll-acceptance: passed");
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error.stack ?? error); process.exit(1); });
