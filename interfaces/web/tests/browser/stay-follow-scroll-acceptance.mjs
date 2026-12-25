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
    const bodyText = () => browser.evaluate("document.body.innerText");
    let eventSeq = 0;
    const semantic = (event) => ({ type: "semantic_event", event_seq: ++eventSeq, event });
    // "Latest content" excludes the reserved bottom gap (a layout anchor the
    // follower may legitimately sit inside while a run folds).
    const viewportGeometry = () => browser.evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); const gap = document.querySelector('.chat-scroll-shrink-gap')?.getBoundingClientRect().height ?? 0; const height = v.scrollHeight; const client = v.clientHeight; const top = Math.round(v.scrollTop); return { top, height, client, gap: Math.round(gap), distance: Math.round(height - gap - top - client) }; })()`);
    // "Rests at the latest content" is a settled state, not an instant one: a
    // fold commits through a height animation of up to 700ms whose completion
    // hands the final layout back to the follower, and a loaded runner (macOS)
    // advances those frames late. Wait for the rest instead of sampling once
    // after a fixed delay; the bound is still strict, only the timing is not
    // assumed.
    const expectFollowing = async (label) => {
      let geometry = await viewportGeometry();
      if (geometry.distance > 2) {
        try {
          await waitFor(async () => (await viewportGeometry()).distance <= 2, label, 2500);
        } catch {}
        geometry = await viewportGeometry();
      }
      if (geometry.distance > 2) {
        const trace = await browser.evaluate(`({
          writes: window.__writes.slice(-10), scrolls: window.__scrolls.slice(-16),
          layouts: window.__layouts.slice(-16),
        })`);
        console.log(`${label}: recent viewport changes ${JSON.stringify(trace)}`);
      }
      assert(geometry.distance <= 2, `${label}: the view must rest at the latest content (distance=${geometry.distance}, geometry=${JSON.stringify(geometry)})`);
      return geometry;
    };
    await waitFor(async () => (await bodyText()).includes("old task b"), "restored history should render");
    await sleep(500);
    // Instrument every programmatic scrollTop write on the viewport with the
    // writer's stack, so a jump can be attributed instead of guessed.
    await browser.evaluate(`(() => {
      const proto = Element.prototype;
      const d = Object.getOwnPropertyDescriptor(proto, "scrollTop");
      const viewport = document.querySelector(".aui-thread-viewport");
      const gap = viewport.querySelector(".chat-scroll-shrink-gap");
      const sample = () => ({
        ms: Math.round(performance.now()), top: Math.round(viewport.scrollTop),
        h: viewport.scrollHeight, c: viewport.clientHeight, gap: gap?.style.height,
      });
      const record = (list, entry) => {
        if (list.length >= 400) list.splice(0, 200);
        list.push(entry);
      };
      window.__layouts = [];
      const sizes = new ResizeObserver(() => record(window.__layouts, sample()));
      sizes.observe(viewport);
      if (gap) sizes.observe(gap);
      const pane = viewport.querySelector('[data-session-timeline-active="true"]');
      if (pane) sizes.observe(pane);
      window.__writes = [];
      Object.defineProperty(proto, "scrollTop", {
        configurable: true,
        get: d.get,
        set(v) {
          if (this.classList && this.classList.contains("aui-thread-viewport")) {
            const stack = (new Error().stack || "").split("\\n").slice(2, 7)
              .map((s) => s.trim().replace(/^at /, "").slice(0, 90)).join(" <- ");
            record(window.__writes, { ...sample(), v: Math.round(v), stack });
          }
          return d.set.call(this, v);
        },
      });
      window.__scrolls = [];
      document.addEventListener("scroll", (e) => {
        const t = e.target;
        if (t.classList && t.classList.contains("aui-thread-viewport"))
          record(window.__scrolls, sample());
      }, true);
    })()`);
    await browser.evaluate(`window.__writes.length = 0; window.__scrolls.length = 0;`);

    let seq = 0;
    const toolStart = (n) => ({
      event_id: `ev-${++seq}`, source: "core_topic", created_at_ms: 10 + seq, timeline_seq: seq,
      payload: { session_id: "session-1", context_id: "context-1", worker_id: "worker-1", topic: { name: "core.action", attributes: { action_id: `act-${n}` } }, state: { name: "active" },
        payload: { action: "run_bash", action_id: `act-${n}`, event: "start", status: "running", input: { cmd: `echo step ${n} ${"y".repeat(400)}` }, kind: { mode: "poll", command: `echo step ${n}` } } },
    });
    const toolExec = (n) => ({ ...toolStart(n), event_id: `ev-${++seq}`, timeline_seq: seq, payload: { ...toolStart(n).payload, payload: { ...toolStart(n).payload.payload, event: "execution_start", status: "running" } } });
    const toolFinish = (n) => ({ ...toolStart(n), event_id: `ev-${++seq}`, timeline_seq: seq, payload: { ...toolStart(n).payload, payload: { ...toolStart(n).payload.payload, event: "finish", status: "completed", elapsed_ms: 1200, tool_output_preview: `output ${n}\n`.repeat(20) } } });
    const talk = (text, n) => ({ event_id: `ev-${++seq}`, source: "core_topic", created_at_ms: 10 + seq, timeline_seq: seq,
      payload: { session_id: "session-1", context_id: "context-1", worker_id: "worker-1", topic: { name: "core.model.response" }, state: { name: "info" }, payload: { free_talk: text, progress: "" } } });
    let previewRevision = 0;
    const liveTurnWith = (events, text) => ({ turn_id: "turn-live", state: "working", created_at_ms: 2, user_entries: [{ kind: "task", text: "long task", created_at_ms: 2 }], events, final_answer: null, completion: null, preview: { revision: ++previewRevision, response: { text } } });
    const send = async (event, marker) => {
      peer.send(semantic(event));
      if (marker) await waitFor(async () => (await bodyText()).includes(marker), `render: ${marker}`);
    };
    await send({ type: "turn_started", session_id: "session-1", context_id: "context-1", worker_id: "worker-1", turn: liveTurnWith([], "") }, "long task");
    await sleep(300);
    await expectFollowing("turn start");
    let events = [];
    const text0 = "after viewport shrink " + "w".repeat(400);
    // Replay the macOS ordering: a queued pin scroll is delivered after the
    // composer grows but before ResizeObserver can re-pin the shorter viewport.
    const beforeResize = await viewportGeometry();
    const shorter = await browser.evaluate(`(() => {
      const viewport = document.querySelector('.aui-thread-viewport');
      document.querySelector('.composer-wrap').style.setProperty('padding-bottom', '240px');
      viewport.dispatchEvent(new Event('scroll'));
      return viewport.clientHeight;
    })()`);
    assert(beforeResize.client - shorter > 72, "composer must shrink the viewport beyond the near-bottom band");
    await expectFollowing("viewport-only resize with a delayed pin scroll");
    await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, text0) }, "after viewport shrink");
    await sleep(450);
    await expectFollowing("after the viewport got shorter");
    // A small scrollbar drag inside the near-bottom band must still detach.
    // Observe real resize delivery and let the coalesced correction run.
    const reading = await browser.evaluate(`(async () => {
      const viewport = document.querySelector('.aui-thread-viewport');
      viewport.scrollTop -= 12;
      viewport.dispatchEvent(new Event('scroll'));
      const start = viewport.scrollTop;
      const height = viewport.clientHeight;
      document.querySelector('.composer-wrap').style.setProperty('padding-bottom', '300px');
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return { start, end: viewport.scrollTop, height, resized: viewport.clientHeight };
    })()`);
    assert(reading.resized < reading.height && Math.abs(reading.end - reading.start) <= 1,
      `a resize must not pull a detached reader to the bottom: ${JSON.stringify(reading)}`);
    await browser.evaluate(`(() => {
      const viewport = document.querySelector('.aui-thread-viewport');
      viewport.scrollTop = viewport.scrollHeight;
      viewport.dispatchEvent(new Event('scroll'));
      document.querySelector('.composer-wrap').style.removeProperty('padding-bottom');
    })()`);
    await sleep(300);

    // Phase 1: long streaming answer, many chunks, no interaction.
    for (let i = 1; i <= 12; i += 1) {
      const text = Array.from({ length: 3 }, (_, k) => `stream ${i}.${k} ${"z".repeat(80)}`).join("\n\n");
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, text) }, `stream ${i}.2`);
      await sleep(450);
      await expectFollowing(`stream chunk ${i}`);
    }
    // Phase 1b: a commit whose rendered content gets SHORTER in the throttled
    // (version-less) render — the live preview replaced by a shorter text
    // (model repair), or markdown/diagram re-render collapsing height. The
    // browser clamps scrollTop to the new maximum: the view jumps UP to older
    // content and nothing re-pins it until the next version change.
    await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, "short repair\n\n" + "s".repeat(80)) }, "short repair");
    await sleep(450);
    await expectFollowing("after a shorter preview lands");

    // Phase 2: serial tool calls that fold as the next call / reply arrives.
    for (let n = 1; n <= 4; n += 1) {
      events = [...events, toolStart(n)];
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, "") }, `step ${n} `);
      await sleep(150);
      await expectFollowing(`tool start ${n}`);
      events = [...events, toolExec(n)];
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, "") });
      await sleep(120);
      await expectFollowing(`tool exec ${n}`);
      events = [...events, toolFinish(n)];
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, "") }, `step ${n} `);
      await sleep(150);
      await expectFollowing(`tool finish ${n}`);
      // A preview chunk lands <200ms before the fold commit, so the fold runs
      // while the rendered text is still one chunk behind (the real cadence:
      // tool finish + next call + reply arrive between preview renders).
      // A long tail right before the fold leaves the follower resting deep
      // inside the reserved gap (the macOS glyph metrics do this naturally);
      // the fold must still land the view on the newest content.
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, `tail before fold ${n} ${"t".repeat(900)}`) }, `tail before fold ${n}`);
      await sleep(60);
      const beforeFold = await viewportGeometry();
      events = [...events, talk(`Progress note ${n} ${"n".repeat(200)}`, n)];
      await send({ type: "turn_updated", session_id: "session-1", turn: liveTurnWith(events, "") }, `Progress note ${n}`);
      // The previous run folds in this commit. The reserved gap must absorb
      // the whole collapse even though the view was a few dozen pixels short,
      // so the view must not be dragged toward older content. When the folded
      // block is taller than the note that replaces it, the newest content
      // itself moves up by the difference; a view still resting on the newest
      // content (distance ≈ 0) moved with it legitimately and is not a drag.
      await sleep(60);
      const clamped = await viewportGeometry();
      assert(
        clamped.top >= beforeFold.top - 2 || Math.abs(clamped.distance) <= 2,
        `fold ${n} must not pull the view up to older content (before=${JSON.stringify(beforeFold)}, after=${JSON.stringify(clamped)})`,
      );
      await sleep(450);
      await expectFollowing(`after fold ${n}`);
    }
    // Phase 3: final answer lands (archive fold + stats line in later commits).
    peer.send(semantic({ type: "turn_finished", session_id: "session-1", turn_id: "turn-live", outcome: { text: `Final answer\n\n${"f".repeat(3000)}`, completion: { stop_reason: "TurnComplete" } } }));
    await waitFor(async () => !/\bworking\b/.test((await browser.evaluate(`document.querySelector('.session-row.active')?.className`)) ?? ""), "session should leave the working state after turn_finished");
    await sleep(900);
    await expectFollowing("after turn_finished");
    const writes = await browser.evaluate("window.__writes.length");
    const scrolls = await browser.evaluate("window.__scrolls.length");
    assert(browser.exceptions.length === 0, `page threw: ${browser.exceptions.join(" | ")}`);
    console.log(`stay-follow-scroll-acceptance: passed (scrollTop writes=${writes}, scroll events=${scrolls})`);
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error.stack ?? error); process.exit(1); });
