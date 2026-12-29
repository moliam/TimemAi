import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createStartupDiagnostics } from "./browser-startup.mjs";

// 用户反馈：不切换会话、一直停留在正在工作的活跃会话上，长时间任务期间
// 视口偶尔会跳回一个旧位置（而不是停在最新内容）。
// 场景：单会话长流式输出 + 串行工具调用折叠（工具完成后随下一个 call /
// 回复到来收起，预留底部空槽再被新内容吃掉）+ 最终答案落地。除主动上翻反例外，
// 每个事件之后视口都必须停在最新内容（distance<=2）。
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
  session_id: "session-1", display_name: "Long running", ordinal: 0, group_id: null,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker()], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages,
  // A restored history taller than the viewport, so a jump to an "old
  // position" is measurable (and distinct from the first turn top).
  turns: [
    { ...finishedTurn(["old task a"]), turn_id: "turn-1", final_answer: longAnswer(30) },
    { ...finishedTurn(["old task b"]), turn_id: "turn-2", final_answer: longAnswer(30) },
  ],
  turns_omitted: false,
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 0, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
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
  const profile = await mkdtemp(join(tmpdir(), "timem-stay-follow-"));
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
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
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
    let eventSeq = 0;
    const semantic = (event) => ({ type: "semantic_event", event_seq: ++eventSeq, event });
    const send = (event, label) => { peer.send(semantic(event)); return event; };
    const viewportGeometry = () => browser.evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); const gap = document.querySelector('.chat-scroll-shrink-gap')?.getBoundingClientRect().height ?? 0; return { top: Math.round(v.scrollTop), height: v.scrollHeight, client: v.clientHeight, gap: Math.round(gap), distance: Math.round(v.scrollHeight - gap - v.scrollTop - v.clientHeight) }; })()`);
    const expectFollowing = async (label) => {
      let geometry = await viewportGeometry();
      if (geometry.distance > 2) {
        try { await waitFor(async () => (await viewportGeometry()).distance <= 2, label, 2500); } catch {}
        geometry = await viewportGeometry();
      }
      assert(geometry.distance <= 2, `${label}: viewport rests ${geometry.distance}px above the latest content ${JSON.stringify(geometry)}`);
    };
    // The page must be loaded before the instrumentation: the harness opens
    // the URL in a fresh tab and the first navigation would drop the patch.
    await waitFor(() => browser.evaluate(`document.readyState === "complete" && !!document.querySelector(".aui-thread-viewport")`), "page did not load");
    // Instrument every scrollHeight read on the viewport with the caller's
    // stack. A "pure timer update" is a 1 s tick that changes text only;
    // the contract says such a tick must not make the follow watch read
    // geometry at all.
    await browser.evaluate(`(() => {
      const proto = Element.prototype;
      const d = Object.getOwnPropertyDescriptor(proto, "scrollHeight");
      const viewport = document.querySelector(".aui-thread-viewport");
      window.__h = [];
      Object.defineProperty(proto, "scrollHeight", {
        configurable: true,
        get() {
          if (this === viewport) {
            const stack = (new Error().stack || "").split("\\n").slice(2, 8).map((s) => s.trim().replace(/^at /, "").slice(0, 110));
            window.__h.push({ ms: Math.round(performance.now()), stack });
          }
          return d.get.call(this);
        },
      });
      return true;
    })()`);
    await browser.evaluate(`window.__h.length = 0;`);

    await waitFor(() => browser.evaluate(`document.querySelectorAll('article[data-turn-id]').length === 2`), "restored turns did not render");
    await browser.evaluate(`document.querySelector(".aui-thread-viewport").scrollTop = document.querySelector(".aui-thread-viewport").scrollHeight`);
    await sleep(400);

    // 1. Start a working turn so the elapsed timer ticks; the follower sits at the bottom.
    let previewRevision = 0;
    const live = (text) => ({ ...liveTurn("geometry check"), state: "working", created_at_ms: Date.now(), ...(text === undefined ? {} : { preview: { revision: ++previewRevision, response: { text } } }) });
    send({ type: "turn_started", session_id: "session-1", context_id: "context-1", worker_id: "worker-1", turn: live() }, "turn_started");
    await waitFor(() => browser.evaluate(`!!document.querySelector('article.turn-interaction.active, article.turn-interaction[data-turn-id="turn-live"]')`), "live turn did not render");
    await browser.evaluate(`document.querySelector(".aui-thread-viewport").scrollTop = document.querySelector(".aui-thread-viewport").scrollHeight`);
    await expectFollowing("after the live turn started");
    await sleep(900); // let the activation settle window (600ms) end; the working watch stays armed
    await browser.evaluate(`window.__h.length = 0;`);
    const timerTicks = 3;
    const tickStart = Date.now();
    await sleep(1000 * timerTicks + 150);
    const elapsedTexts = await browser.evaluate(`[...document.querySelectorAll('.time-flip')].map((n) => n.textContent).join("|")`);
    const readsDuringTicks = await browser.evaluate(`window.__h.slice()`);
    // Stack names are minified in the production dist, so the contract is
    // stated on totals: a pure timer tick must cause no viewport geometry
    // read at all (the follow watch is the only idle-time reader by design),
    // while real growth must reach the watch.
    assert(/\d/.test(elapsedTexts), `elapsed timer did not render digits: ${JSON.stringify(elapsedTexts)}`);
    assert(readsDuringTicks.length === 0, `a pure timer tick drove ${readsDuringTicks.length} viewport scrollHeight reads: ${JSON.stringify(readsDuringTicks.slice(0, 3))}`);
    await expectFollowing("after idle timer ticks");
    console.log(`- idle ${timerTicks}s with the elapsed timer ticking (${elapsedTexts.slice(0, 24)}…): viewport scrollHeight reads = 0, follower still at the latest content`);

    // 2. Streaming growth: every preview must leave the follower at the latest
    //    content, and the growth must reach the follow watch (geometry reads
    //    happen only because the content box actually grew).
    const bodyText = () => browser.evaluate("document.body.innerText");
    const sendRendered = async (event, marker, label) => {
      send(event, label);
      await waitFor(async () => (await bodyText()).includes(marker), `render: ${marker}`, 10000);
    };
    // The live preview renders one growing text (as the working script
    // does): each commit replaces the previous text with a longer one.
    let previewText = "";
    let previewMarker = "";
    const grownTurn = (paragraphs) => {
      previewText = Array.from({ length: paragraphs }, (_, k) => `growth ${paragraphs}.${k} ${"g".repeat(80)}`).join("\n\n");
      previewMarker = `growth ${paragraphs}.0`;
      return live(previewText);
    };
    const geometryBefore = await viewportGeometry();
    await browser.evaluate(`window.__h.length = 0;`);
    for (const paragraphs of [6, 12, 18, 24]) {
      await sendRendered({ type: "turn_updated", session_id: "session-1", turn: grownTurn(paragraphs) }, previewMarker, `growth ${paragraphs}`);
      await sleep(450);
      await expectFollowing(`after growth to ${paragraphs} paragraphs`);
    }
    const growthReads = await browser.evaluate(`window.__h.length`);
    const geometryAfter = await viewportGeometry();
    assert(geometryAfter.height > geometryBefore.height + 200, `streaming did not grow the content: ${geometryBefore.height} -> ${geometryAfter.height}`);
    assert(growthReads > 0, "streaming growth never reached the follow watch (no geometry check)");
    console.log(`- streaming growth: content ${geometryBefore.height} -> ${geometryAfter.height}px, ${growthReads} viewport geometry reads, follower at the latest content after every commit`);

    // 3. A reader who scrolled up is never pulled back; returning to the bottom resumes following.
    await browser.evaluate(`const v = document.querySelector(".aui-thread-viewport"); v.scrollTop = Math.max(0, v.scrollHeight - v.clientHeight - 400);`);
    await sleep(300);
    const detached = await viewportGeometry();
    assert(detached.distance > 100, `reader did not detach: ${JSON.stringify(detached)}`);
    await sendRendered({ type: "turn_updated", session_id: "session-1", turn: grownTurn(30) }, previewMarker, "late chunk");
    await sleep(500);
    const stillDetached = await viewportGeometry();
    assert(stillDetached.top === detached.top, `detached reader was moved: ${detached.top} -> ${stillDetached.top}`);
    assert(stillDetached.distance > 100, `detached reader was pulled to the bottom: ${JSON.stringify(stillDetached)}`);
    await browser.evaluate(`document.querySelector(".aui-thread-viewport").scrollTop = document.querySelector(".aui-thread-viewport").scrollHeight`);
    await sleep(200);
    await sendRendered({ type: "turn_updated", session_id: "session-1", turn: grownTurn(36) }, previewMarker, "resume chunk");
    await expectFollowing("after returning to the bottom and a new chunk");
    console.log("- detached reader stayed put through a late chunk; returning to the bottom resumed following");

    // 4. Turn end: the bounded settling window re-pins through the archive fold and final answer.
    send({ type: "turn_finished", session_id: "session-1", turn_id: "turn-live", created_at_ms: Date.now(), outcome: { text: "final answer " + "f".repeat(400), message_id: null, completion: { stop_reason: "TurnFinished", elapsed_ms: 4000 } } }, "turn_finished");
    await waitFor(async () => !/\bworking\b/.test((await browser.evaluate(`document.querySelector('.session-row.active')?.className`)) ?? ""), "session should leave the working state after turn_finished");
    await sleep(900);
    await expectFollowing("after turn_finished");
    console.log("- turn end: the bounded settling window re-pinned through the fold and the final answer");

    console.log("PASS follow-scroll geometry acceptance (pure timer ticks: 0 follow-watch geometry reads; growth follows; reader detach/return; turn end settles)");
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => {
  console.error(error.stack || String(error));
  process.exit(1);
});
