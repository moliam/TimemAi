// 用户反馈：点击「收藏的回答」里的条目跳转不过去。
// 场景：收藏属于另一个会话，且该会话在快照里省略了 turns（预算），切换后由
// session_turns_load 异步回填。切换瞬间目标 Turn 不在 DOM 里，一次性
// scrollIntoView 必然落空，视口随后停在新会话底部（看起来"没跳"）。
// 修复：跳转作为请求交给时间线，等目标 Turn 渲染后再滚动；本验收同时覆盖
// 同会话直接跳转（不等待）与收藏指向已不存在 Turn 时的放弃（不悬挂）。
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createStartupDiagnostics } from "./browser-startup.mjs";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distRoot = resolve(process.env.TIMEM_TIMELINE_TEST_DIST ?? join(root, "dist"));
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
  throw new Error(`Chrome/Chromium not found; checked: ${chromeCandidates.join(", ")}`);
}
const sleep = (ms) => new Promise((settle) => setTimeout(settle, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 15000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const worker = () => ({ worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null });
// Tall turns so a window shift moves real geometry and "landed on it" is
// unambiguous. K (TIMELINE_MOUNT_WINDOW) is 60; the session holds 1200.
const K = 60;
const N = 1200;
const finishedTurn = (index) => ({
  turn_id: `turn-${String(index).padStart(4, "0")}`, state: "finished", created_at_ms: index + 1,
  user_entries: [{ kind: "task", text: `task ${index}`, created_at_ms: index + 1 }],
  events: [],
  final_answer: Array.from({ length: index === N - 1 ? 12 : 4 + index % 15 }, (_, paragraph) => `answer ${index} paragraph ${paragraph}`).join("\n\n"),
  completion: { stop_reason: "TurnComplete" },
});
const makeSession = (sessionId, displayName, ordinal, turns, turnsOmitted) => ({
  session_id: sessionId, display_name: displayName, ordinal,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker()], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [],
  turns, turns_omitted: turnsOmitted, active_turn_id: null,
  history_before_cursor: null, history_has_more: false,
  cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" },
    dispatching_command_id: null,
  },
});
// Separate paging cases reuse the same real browser and loopback Host.
const pagingCase = process.env.TIMEM_TIMELINE_PAGING_CASE;
const pagingAgent = () => ({
  ...makeSession("session-1", "Giant Agent", 0,
    Array.from({ length: N - 100 }, (_, index) => finishedTurn(index + 100)), false),
  history_before_cursor: "100", history_has_more: true,
});
const makeSnapshot = () => ({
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
  // All N Turns are loaded in the snapshot (turns_omitted: false): the window
  // is a *client mount* bound, not a data bound.
  sessions: pagingCase ? [pagingAgent(), makeSession("session-2", "Other Agent", 1, [finishedTurn(3), finishedTurn(4)], false)] : [makeSession("session-1", "Giant session", 0, Array.from({ length: N }, (_, index) => finishedTurn(index)), false)],
  role_library: { roles: [], groups: [] }, session_groups: [],
});
const favorite = (id, sessionId, turnId) => ({
  id, source_key: `legacy:${sessionId}:${turnId}:assistant:0`, session_id: sessionId,
  session_display_name: "Giant session",
  turn_id: turnId, content_snapshot: `favorited ${turnId}`, title: `Favorite ${id}`,
  source_created_at_ms: 1, created_at_ms: 5, updated_at_ms: 5, version: 1,
});

function encodeFrame(event) {
  // Client frames are unmasked here (test harness -> browser): the 1200-Turn
  // snapshot exceeds the 16-bit length, so the 64-bit path is required.
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  if (payload.length < 65536) {
    const header = Buffer.alloc(4);
    header[0] = 0x81; header[1] = 126; header.writeUInt16BE(payload.length, 2);
    return Buffer.concat([header, payload]);
  }
  const header = Buffer.alloc(10);
  header[0] = 0x81; header[1] = 127; header.writeBigUInt64BE(BigInt(payload.length), 2);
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

async function startHost(script = {}) {
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml", ".png": "image/png",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(distRoot, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(distRoot + "/"), "unsafe asset path");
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
    const peer = makePeer(socket, (json) => script.onCommand?.(json, peer));
    socket.on("error", () => {});
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
    script.onPeer?.(peer);
  });
  await new Promise((settle) => server.listen(0, "127.0.0.1", settle));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    close: () => new Promise((settle) => server.close(settle)),
  };
}

async function waitForProcessExit(child, timeoutMs) {
  if (child.exitCode !== null) return true;
  return Promise.race([
    new Promise((settle) => child.once("exit", () => settle(true))),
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
  const profile = await mkdtemp(join(tmpdir(), "timem-timeline-window-"));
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
    await new Promise((settle, reject) => {
      socket.addEventListener("open", settle, { once: true });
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
    const call = (method, params = {}) => new Promise((settle, reject) => {
      const id = ++sequence;
      requests.set(id, { resolve: settle, reject });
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
      async clickAt({ x, y }) {
        await call("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
        await call("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
      },
      async emulateReducedMotion(reduce) {
        await call("Emulation.setEmulatedMedia", { features: reduce ? [{ name: "prefers-reduced-motion", value: "reduce" }] : [] });
      },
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

// ---- Probes ---------------------------------------------------------------
// Mounted Turn ids of the active timeline, in DOM order.
const MOUNTED_IDS = `Array.from(document.querySelectorAll('[data-session-timeline-active="true"] article[data-turn-id]')).map((el) => el.dataset.turnId)`;
// Top of a Turn relative to the thread viewport; null when not mounted.
const TURN_TOP = (turnId) => `(() => {
  const viewport = document.querySelector(".aui-thread-viewport");
  const element = document.querySelector('[data-session-timeline-active="true"] article[data-turn-id="${turnId}"]');
  if (!viewport || !element) return null;
  return Math.round(element.getBoundingClientRect().top - viewport.getBoundingClientRect().top);
})()`;
const VIEWPORT = `(() => { const v = document.querySelector(".aui-thread-viewport"); const gap = document.querySelector(".chat-scroll-shrink-gap")?.getBoundingClientRect().height ?? 0; return { top: Math.round(v.scrollTop), height: v.scrollHeight, client: v.clientHeight, distance: Math.round(v.scrollHeight - gap - v.scrollTop - v.clientHeight) }; })()`;
const NAV = (kind) => `document.querySelector('.timeline-window-nav.${kind}')?.textContent ?? null`;
const CLICK_NAV = (kind) => `(() => { const b = document.querySelector('.timeline-window-nav.${kind}'); if (!b) return false; b.click(); return true; })()`;
const COMPOSER_FOCUSED = `document.activeElement?.tagName === "TEXTAREA" || document.activeElement?.isContentEditable`;
const PREV_MESSAGE_CLICK = `(() => { const b = document.querySelector('.user-message-navigation button[aria-label="上一条用户消息"]'); if (!b || b.disabled) return false; b.click(); return true; })()`;

async function main() {
  let peer = null;
  const locates = [];
  const historyRequests = [];
  const host = await startHost({
    onCommand: (json, p) => {
      if (json.type === "history_page") historyRequests.push(json);
      if (json.type === "favorites_list") {
        p.send({ type: "favorites_list", favorites: [favorite("fav-deep", "session-1", "turn-0100")], capacity: null });
      }
      if (json.type === "turn_history_page") {
        p.send({ type: "turn_history_page", session_id: json.session_id, turn_id: json.turn_id, records: [], next_offset: null });
      }
      if (json.type === "session_turn_locate") {
        locates.push(json.turn_id);
        // Must not happen: every jump target in this scenario is loaded data.
        p.send({ type: "session_turn_located", session_id: json.session_id, turn_id: json.turn_id, found: false, records: [], before_cursor: null, has_more: false });
      }
    },
    onPeer: (p) => { peer = p; },
  });
  const browser = await startBrowser(host.url);
  const evaluate = (expression) => browser.evaluate(expression);
  const bodyText = () => evaluate("document.body.innerText");
  let eventSeq = 0;
  const semantic = (event) => ({ type: "semantic_event", event_seq: ++eventSeq, event });
  try {
    await waitFor(async () => (await bodyText()).includes("answer 1199 paragraph 11"), "newest turn should render");
    await waitFor(async () => (await evaluate(VIEWPORT)).distance <= 2, "landing should be pinned to the bottom", 5000);

    if (pagingCase) {
      assert(["exhausted", "retained", "empty", "switch"].includes(pagingCase), "unknown paging case");
      const row = 'article[data-turn-id="turn-1100"]';
      const activeId = () => evaluate(`document.querySelector('[data-session-timeline-active="true"]')?.dataset.sessionTimelineId`);
      const switchTo = (id) => evaluate(`document.querySelector('[data-session-id="${id}"] .session').click()`);
      const pager = (selector = '') => evaluate(`!!document.querySelector('.load-history${selector}')`);
      const scrollToRow = () => evaluate(`document.querySelector(${JSON.stringify(row)}).scrollIntoView({block:'center',behavior:'instant'})`);
      const settle = () => evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))`);
      await evaluate(CLICK_NAV("earlier"));
      await waitFor(async () => (await evaluate(MOUNTED_IDS)).includes("turn-1100"), "Earlier must mount paging anchor");
      await scrollToRow(); await settle();
      const before = await evaluate(TURN_TOP("turn-1100"));
      assert(before >= 0 && before < (await evaluate(VIEWPORT)).client, "paging anchor must be visible");
      await evaluate(`document.querySelector('.load-history').click()`);
      await waitFor(() => historyRequests.length === 1, "must issue real stored-history request");
      assert(historyRequests[0].before_cursor === "100" && historyRequests[0].session_id === "session-1", "wrong paging route or cursor");
      // An unrelated Turn changes the list count before the page is answered.
      const unrelated = { ...finishedTurn(1200), turn_id: "unrelated-turn" };
      peer.send(semantic({type:"turn_updated", session_id:"session-1", turn:unrelated}));
      await waitFor(async () => (await evaluate(NAV("newer")))?.includes("53"), "unrelated append must commit before the reply");
      assert(await pager('[aria-busy="true"]'), "unrelated render must not settle paging");
      await settle();
      assert(Math.abs((await evaluate(TURN_TOP("turn-1100"))) - before) <= 2, "unrelated render moved the reader");
      const beforeGeometry = await evaluate(VIEWPORT);
      let otherGeometry;
      if (pagingCase === "switch") {
        await switchTo("session-2");
        await waitFor(async () => (await activeId()) === "session-2", "must switch before the delayed reply");
        await settle();
        otherGeometry = await evaluate(VIEWPORT);
      }
      if (pagingCase !== "switch") await evaluate(`(() => {
        const viewport = document.querySelector('.aui-thread-viewport');
        const { get, set } = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop');
        window.pagingScrollWrites = 0;
        Object.defineProperty(viewport, 'scrollTop', {
          configurable: true,
          get() { return get.call(this); },
          set(value) { ++window.pagingScrollWrites; set.call(this, value); },
        });
      })()`);
      const retained = pagingCase === "retained";
      peer.send({type:"history_page", session_id:"session-1",
        records: pagingCase === "empty" ? [] : [
          {type:"message",role:"user",turn_id:"paged-turn",created_at_ms:1,kind:"task",content:"paged user"},
          {type:"message",role:"assistant",turn_id:"paged-turn",created_at_ms:2,final:true,content:"paged answer"},
        ], before_cursor:retained ? "50" : null, has_more:retained});
      if (pagingCase === "switch") {
        // A later ordered Host message proves the background reply was handled.
        peer.send(semantic({type:"session_renamed",session_id:"session-1",display_name:"Paging reply processed"}));
        await waitFor(async () => (await bodyText()).includes("Paging reply processed"), "background reply barrier");
        assert((await activeId()) === "session-2", "background paging must not switch Agents");
        assert(JSON.stringify(await evaluate(VIEWPORT)) === JSON.stringify(otherGeometry), "inactive reply must not move the current Agent");
        await switchTo("session-1");
        await waitFor(async () => (await activeId()) === "session-1", "must reactivate original Agent");
      }
      await waitFor(async () => !(await pager('[aria-busy="true"]')) && (await pager()) === retained, "stored history pager must settle");
      await settle();
      const after = await evaluate(TURN_TOP("turn-1100"));
      if (pagingCase !== "switch") assert(after !== null && Math.abs(after - before) <= 2, `Stored history viewport landing failed (${pagingCase}): ${before} -> ${after}`);
      else assert(after !== null && (await evaluate(VIEWPORT)).top === beforeGeometry.top, `inactive reply must leave saved scrollTop alone: ${before} -> ${after}`);
      if (pagingCase !== "switch") {
        const writes = await evaluate(`(() => {
          delete document.querySelector('.aui-thread-viewport').scrollTop;
          return window.pagingScrollWrites;
        })()`);
        assert(retained ? writes <= 1 : writes === 1, `paging should use one correction at most; saw ${writes} scrollTop writes`);
      }
      assert((await evaluate(MOUNTED_IDS)).length === K, "paging must not widen mount window");
      assert((await evaluate(VIEWPORT)).distance > 100, "paging must not reattach the reader");
      if (retained) {
        await evaluate(`document.querySelector('.load-history').click()`);
        await waitFor(() => historyRequests.length === 2, "continued paging must remain available");
        assert(historyRequests[1].before_cursor === "50", "continued paging must use the Host's cursor");
      }
      assert(browser.exceptions.length === 0, `uncaught exceptions: ${browser.exceptions.join(" | ")}`);
      console.log(`stored-history ${pagingCase}: ${before} -> ${after}; ${K} mounted; PASS`);
      return;
    }

    // 1) Mount bound: the newest K Turns are mounted, everything else is
    //    reachable through "Earlier"; no "Newer"/"Back to latest" at rest.
    const initial = await evaluate(MOUNTED_IDS);
    assert(initial.length === K, `expected ${K} mounted turns, got ${initial.length}`);
    assert(initial.at(-1) === "turn-1199" && initial[0] === `turn-${String(N - K).padStart(4, "0")}`, `expected the newest window, got ${initial[0]}..${initial.at(-1)}`);
    assert((await evaluate(NAV("earlier")))?.includes(String(N - K)) === true, `Earlier should count ${N - K} hidden turns: ${await evaluate(NAV("earlier"))}`);
    assert((await evaluate(NAV("newer"))) === null, "Newer must be hidden at the latest window");
    assert((await evaluate(NAV("latest"))) === null, "Back to latest must be hidden at the latest window");

    // 2) Earlier keeps the reader's row at its viewport offset (anchor), stays
    //    bounded, and shows Newer + Back to latest.
    // The reader scrolls up to the top of the loaded content, where the
    // "Earlier" control lives (same place the former load-earlier button had).
    await evaluate(`(() => { const v = document.querySelector(".aui-thread-viewport"); const el = document.querySelector('[data-session-timeline-active="true"] article[data-turn-id="turn-1140"]'); v.scrollTop = v.scrollTop + el.getBoundingClientRect().top - v.getBoundingClientRect().top - 60; })()`);
    await sleep(400);
    const anchorBefore = await evaluate(TURN_TOP("turn-1140"));
    assert(anchorBefore !== null && anchorBefore > 0 && anchorBefore < 200, `reader should be at the top of the loaded content (top row at ${anchorBefore})`);
    assert((await evaluate(VIEWPORT)).distance > 1000, "reader must be away from the bottom before Earlier");
    await evaluate(CLICK_NAV("earlier"));
    // One step = K - overlap (60 - 8 = 52) rows: the retained top row
    // (turn-1140) moves 52 rows down inside the new window.
    await waitFor(async () => (await evaluate(MOUNTED_IDS))[0] === "turn-1088", "window should shift one step older", 5000);
    const afterOlder1 = await evaluate(MOUNTED_IDS);
    assert(afterOlder1.length === K, `window must stay bounded at ${K}, got ${afterOlder1.length}`);
    const anchorAfter = await evaluate(TURN_TOP("turn-1140"));
    assert(anchorBefore !== null && anchorAfter !== null && Math.abs(anchorAfter - anchorBefore) <= 2, `retained row must keep its viewport offset (before ${anchorBefore}, after ${anchorAfter})`);
    assert((await evaluate(NAV("newer")))?.includes("52") === true, `Newer should count the hidden newer rows: ${await evaluate(NAV("newer"))}`);
    assert((await evaluate(NAV("latest"))) === "回到最新", "Back to latest should be offered");
    // Second and third shift. A real reader has to scroll up through the 52
    // newly shown rows to reach the "Earlier" control again (the viewport
    // stays on the retained row, as with the former load-earlier button), so
    // each click starts from the top of the loaded content.
    const scrollToTopRow = async () => {
      const first = (await evaluate(MOUNTED_IDS))[0];
      await evaluate(`(() => { const v = document.querySelector(".aui-thread-viewport"); const el = document.querySelector('[data-session-timeline-active="true"] article[data-turn-id="${first}"]'); v.scrollTop = v.scrollTop + el.getBoundingClientRect().top - v.getBoundingClientRect().top - 60; })()`);
      await sleep(350);
      return first;
    };
    const top2 = await scrollToTopRow();
    assert(top2 === "turn-1088", `after the first shift the top row is turn-1088: ${top2}`);
    const anchor2 = await evaluate(TURN_TOP(top2));
    assert(anchor2 !== null && anchor2 > 0 && anchor2 < 200, `second click starts at the top of the loaded content (${anchor2})`);
    await evaluate(CLICK_NAV("earlier"));
    await waitFor(async () => (await evaluate(MOUNTED_IDS))[0] !== top2, "second Earlier should shift the window", 5000);
    const anchor2After = await evaluate(TURN_TOP(top2));
    assert(anchor2 !== null && Math.abs(anchor2After - anchor2) <= 2, `second shift keeps its retained row (${top2}) at the offset: ${anchor2} -> ${anchor2After}`);
    assert((await evaluate(VIEWPORT)).distance > 1000, "the reader stays away from the bottom after a shift");
    const top3 = await scrollToTopRow();
    assert(top3 === "turn-1036", `second shift top row should be turn-1036: ${top3}`);
    const anchor3 = await evaluate(TURN_TOP(top3));
    await evaluate(CLICK_NAV("earlier"));
    await waitFor(async () => (await evaluate(MOUNTED_IDS))[0] !== top3, "third Earlier should shift the window", 5000);
    const afterOlder3 = await evaluate(MOUNTED_IDS);
    assert(afterOlder3.length === K && afterOlder3[0] === "turn-0984" && afterOlder3.at(-1) === "turn-1043", `third shift window mismatch: ${afterOlder3[0]}..${afterOlder3.at(-1)}`);
    const anchor3After = await evaluate(TURN_TOP(top3));
    assert(anchor3 !== null && Math.abs(anchor3After - anchor3) <= 2, `third shift keeps its retained row (${top3}) at the offset: ${anchor3} -> ${anchor3After}`);
    // The retained row is inside the overlap: it stays mounted one shift later.
    assert((await evaluate(MOUNTED_IDS)).includes("turn-1036"), "the retained boundary row stays mounted after the next shift (overlap)");
    assert(!(await evaluate(COMPOSER_FOCUSED)), "Earlier must not move focus into the composer");

    // 3) A new Turn arriving while the reader is in history: position stays,
    //    follow stays off, the working Turn is mounted as the one extra, and
    //    Newer counts it.
    const anchorBeforeLive = await evaluate(TURN_TOP("turn-0984"));
    const liveTurn = { turn_id: "turn-live", state: "working", created_at_ms: 5000, user_entries: [{ kind: "task", text: "live task", created_at_ms: 5000 }], events: [], final_answer: null, completion: null };
    peer.send(semantic({ type: "turn_started", session_id: "session-1", context_id: "context-1", worker_id: "worker-1", turn: liveTurn }));
    await waitFor(async () => (await bodyText()).includes("live task"), "working turn should render as the extra row");
    await sleep(600);
    const afterLive = await evaluate(MOUNTED_IDS);
    assert(afterLive.length === K + 1 && afterLive.at(-1) === "turn-live", `the working Turn is the single extra: ${afterLive.length} rows, last ${afterLive.at(-1)}`);
    const anchorAfterLive = await evaluate(TURN_TOP("turn-0984"));
    assert(anchorBeforeLive !== null && anchorAfterLive !== null && Math.abs(anchorAfterLive - anchorBeforeLive) <= 2, `a new Turn must not move the reader (before ${anchorBeforeLive}, after ${anchorAfterLive})`);
    assert((await evaluate(VIEWPORT)).distance > 100, "viewport must not be pinned to the bottom while reading history");
    const sendPreview = async (revision) => {
      const marker = `visible live preview ${revision}`;
      peer.send(semantic({ type: "turn_updated", session_id: "session-1", turn: {
        ...liveTurn, preview: { revision, response: { status: "streaming", text: marker + "\n\n" + "growth ".repeat(revision * 1200) } },
      } }));
      await waitFor(() => evaluate(`(() => {
        const preview = document.querySelector('article[data-turn-id="turn-live"] .response-preview');
        return !!preview?.getClientRects().length && preview.innerText.includes(${JSON.stringify(marker)});
      })()`), `live response must render: ${marker}`);
    };
    await sendPreview(1);
    assert(Math.abs((await evaluate(TURN_TOP("turn-0984"))) - anchorBeforeLive) <= 2, "visible stream growth must preserve the reader's anchor");

    // Newer: click the real, hit-tested control at the bottom of each slice.
    // The active row is outside the first two slices; the third clamps to the
    // tail, so the first hidden row is no longer the first mounted article.
    await evaluate(`(() => {
      const e = document.querySelector('.composer textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(e, 'keep this draft');
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.focus({ preventScroll: true });
      e.setSelectionRange(2, 7, 'backward');
    })()`);
    const composerState = () => evaluate(`(() => { const e = document.querySelector('.composer textarea'); return [e.value, e.selectionStart, e.selectionEnd, e.selectionDirection]; })()`);
    const draft = JSON.stringify(await composerState());
    assert(draft === '["keep this draft",2,7,"backward"]', `composer fixture failed: ${draft}`);
    for (const [target, start, end] of [[1044,1044,1103], [1104,1104,1163], [1164,1141,1199]]) {
      const targetId = `turn-${target}`;
      const before = (await evaluate(MOUNTED_IDS)).filter(id => id !== "turn-live");
      assert(before.at(-1) === `turn-${target - 1}`, `Newer must reveal the immediate successor: ${before.at(-1)} -> ${targetId}`);
      const clickPoint = await evaluate(`(() => {
        const button = document.querySelector('[data-session-timeline-active="true"] .timeline-window-nav.newer');
        if (!button) return null;
        button.scrollIntoView({block:'nearest'});
        const r = button.getBoundingClientRect(); const x = r.left + r.width / 2; const y = r.top + r.height / 2;
        return document.elementFromPoint(x, y) === button ? {x, y} : null;
      })()`);
      assert(clickPoint, `Newer control must be reachable for ${targetId}`);
      await browser.clickAt(clickPoint);
      await waitFor(async () => (await evaluate(MOUNTED_IDS)).includes(targetId), `Newer must mount ${targetId}`);
      const top = await evaluate(TURN_TOP(targetId));
      const viewport = await evaluate(VIEWPORT);
      assert(top !== null && top >= 0 && top < viewport.client, `Newer viewport landing failed for ${targetId}: top=${top}, viewport=${viewport.client}`);
      const expected = Array.from({length: end - start + 1}, (_, i) => `turn-${start + i}`).concat("turn-live");
      assert(JSON.stringify(await evaluate(MOUNTED_IDS)) === JSON.stringify(expected), `Newer selection must be contiguous and bounded for ${targetId}`);
      assert((await evaluate(NAV("latest"))) !== null, "Back to latest must remain reachable");
      assert(JSON.stringify(await composerState()) === draft, "Newer must preserve composer draft and selection");
      assert(!(await evaluate(COMPOSER_FOCUSED)), "Newer must not move focus into the composer");
      if (target !== 1164) assert(await evaluate(`document.activeElement?.matches('.timeline-window-nav.newer')`), "retained Newer button must keep focus");
      console.log(`Newer ${targetId}: top=${top}, mounted=${expected.length}`);
    }
    assert((await evaluate(NAV("newer"))) === null, "clamped tail has no more Newer rows");
    const nearTop = await evaluate(TURN_TOP("turn-1164"));
    await sendPreview(2);
    assert(Math.abs((await evaluate(TURN_TOP("turn-1164"))) - nearTop) <= 2, "Newer must not re-enable follow when a visible preview grows");
    // At the local bottom of the anchored tail, even a real scroll event
    // must not reattach follow. Require growth from a rendered third preview.
    await evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); v.scrollTop = v.scrollHeight; })()`);
    await waitFor(async () => (await evaluate(VIEWPORT)).distance <= 2, "reader can reach the anchored tail bottom");
    const tailTop = await evaluate(TURN_TOP("turn-1164"));
    await sendPreview(3);
    await waitFor(async () => (await evaluate(VIEWPORT)).distance > 72, "rendered preview growth must leave an anchored reader detached at the local bottom");
    assert(Math.abs((await evaluate(TURN_TOP("turn-1164"))) - tailTop) <= 2, "local bottom must not re-enable follow");
    // The large preview shrinks on finish; position the reader away from the
    // clamp range so this assertion measures following, not native clamping.
    await evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); const row = v.querySelector('article[data-turn-id="turn-1164"]'); v.scrollTop += row.getBoundingClientRect().top - v.getBoundingClientRect().top - 24; })()`);
    const beforeFinish = await evaluate(TURN_TOP("turn-1164"));
    peer.send(semantic({ type: "turn_finished", session_id: "session-1", turn_id: "turn-live", outcome: { text: "Final answer\n\n" + "f".repeat(2000), completion: { stop_reason: "TurnComplete" }, message_id: "msg-live" } }));
    await waitFor(async () => !/working/.test((await evaluate(`document.querySelector('.session-row.active')?.className`)) ?? ""), "session should finish");
    await waitFor(async () => (await bodyText()).includes("Final answer"), "finished response must render");
    assert(Math.abs((await evaluate(TURN_TOP("turn-1164"))) - beforeFinish) <= 2, "turn_finished must not move the reader either");

    // 4) Jump (chat-library favourite) to a loaded-but-unmounted Turn: local
    //    re-window, no Host locate, lands on the target at the top inset.
    await evaluate(`document.querySelector('button[aria-label="收藏的回答"]').click()`);
    await waitFor(async () => (await evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 1, "favourites should list");
    await evaluate(`document.querySelector('.chat-library-favorite-main').click()`);
    await waitFor(async () => (await evaluate("!!document.querySelector('.chat-library-reading')")), "reading view should open");
    await evaluate(`document.querySelector('.chat-library-reading-jump')?.click()`);
    await waitFor(async () => (await evaluate(MOUNTED_IDS))[0] === "turn-0100", "jump target should head the re-windowed selection", 5000);
    await sleep(500);
    const afterJump = await evaluate(TURN_TOP("turn-0100"));
    assert(afterJump !== null && Math.abs(afterJump - 24) <= 3, `jump should land on its turn (top ${afterJump})`);
    assert(locates.length === 0, `loaded targets must not ask the Host to locate: ${locates.join(",")}`);
    assert((await evaluate(MOUNTED_IDS)).length === K, "jump window must stay bounded");

    // 5) User-message navigation crosses the window edge: the previous-message
    //    arrow from the first mounted bubble moves the window one row older
    //    and lands on that bubble.
    await evaluate(`(() => { const v = document.querySelector('.aui-thread-viewport'); v.scrollTop = 0; })()`);
    await sleep(300);
    const topBefore = (await evaluate(MOUNTED_IDS))[0];
    assert(await evaluate(PREV_MESSAGE_CLICK), "previous-message arrow should be enabled at the window top");
    await waitFor(async () => (await evaluate(MOUNTED_IDS))[0] !== topBefore, "previous message past the window edge should re-window", 5000);
    const afterPrev = await evaluate(MOUNTED_IDS);
    assert(afterPrev[0] === "turn-0099", `window should move to the row before the old top: ${afterPrev[0]}`);
    await sleep(400);
    const prevTop = await evaluate(TURN_TOP("turn-0099"));
    assert(prevTop !== null && Math.abs(prevTop - 18) <= 4, `previous message should land on its bubble (top ${prevTop})`);

    // 6) Back to latest mounts the newest window first and pins to the bottom;
    //    following is re-armed (a later Turn growth keeps the pin).
    await evaluate(CLICK_NAV("latest"));
    await waitFor(async () => (await evaluate(MOUNTED_IDS)).at(-1) === "turn-live", "latest window should be mounted", 5000);
    assert((await evaluate(MOUNTED_IDS)).length === K, "latest window is bounded too");
    await waitFor(async () => (await evaluate(VIEWPORT)).distance <= 2, "Back to latest should pin to the bottom", 5000);
    assert((await evaluate(NAV("latest"))) === null && (await evaluate(NAV("newer"))) === null, "window controls should collapse at the latest window");

    assert(browser.exceptions.length === 0, `uncaught exceptions: ${browser.exceptions.join(" | ")}`);
    console.log("timeline-window-acceptance: PASS");
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => {
  console.error(`timeline-window-acceptance: FAIL — ${error?.stack ?? error}`);
  process.exitCode = 1;
});
