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
// Each turn is taller than the viewport so "did we land on it" is unambiguous.
const finishedTurn = (id, ms) => ({
  turn_id: id, state: "finished", created_at_ms: ms,
  user_entries: [{ kind: "task", text: `task ${id}`, created_at_ms: ms }],
  events: [],
  final_answer: Array.from({ length: 40 }, (_, index) => `answer ${id} paragraph ${index}`).join("\n\n"),
  completion: { stop_reason: "TurnComplete" },
});
const history = (prefix) => [finishedTurn(`${prefix}-1`, 1), finishedTurn(`${prefix}-2`, 2), finishedTurn(`${prefix}-3`, 3)];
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
  sessions: [
    makeSession("session-current", "Current session", 0, history("current"), false),
    makeSession("session-target", "Favorite target", 1, [], true),
    makeSession("session-omitted", "Omitted window", 2, [], true),
  ],
  role_library: { roles: [], groups: [] }, session_groups: [],
});
const favorite = (id, sessionId, turnId) => ({
  id, source_key: `legacy:${sessionId}:${turnId}:assistant:0`, session_id: sessionId,
  session_display_name: sessionId === "session-target" ? "Favorite target" : sessionId === "session-deleted" ? "Gone session" : "Current session",
  turn_id: turnId, content_snapshot: `favorited ${turnId}`, title: `Favorite ${id}`,
  source_created_at_ms: 1, created_at_ms: 5, updated_at_ms: 5, version: 1,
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

async function startHost(script = {}) {
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml", ".png": "image/png",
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
  const profile = await mkdtemp(join(tmpdir(), "timem-chat-library-jump-"));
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

// Top of the target turn relative to the active timeline viewport, or null
// when the turn is not rendered.
const TURN_TOP = (turnId) => `(() => {
  const viewport = document.querySelector(".aui-thread-viewport");
  const element = document.querySelector('[data-session-timeline-active="true"] article[data-turn-id="${turnId}"]');
  if (!viewport || !element) return null;
  return Math.round(element.getBoundingClientRect().top - viewport.getBoundingClientRect().top);
})()`;
const OPEN_FAVORITES = `document.querySelector('button[aria-label="收藏的回答"]').click()`;
// Rows are matched by their title text ("Favorite <id>"), which is unique per
// favorite; two favorites of the same session share the Open-<session> title.
const CLICK_FAVORITE = (favoriteId) => `(() => {
  const row = Array.from(document.querySelectorAll('.chat-library-favorite-main'))
    .find((candidate) => candidate.querySelector('strong')?.textContent === "Favorite ${favoriteId}");
  if (!row) return false;
  row.click();
  return true;
})()`;
// Default click = reading view (Markdown snapshot rendered inside the panel).
const READING_VIEW = `(() => {
  const view = document.querySelector('.chat-library-reading');
  if (!view) return null;
  return {
    snapshot: view.querySelector('[data-favorite-snapshot]')?.dataset.favoriteSnapshot ?? null,
    text: view.querySelector('.chat-library-reading-body')?.textContent ?? '',
    html: view.querySelector('.chat-library-reading-body')?.innerHTML ?? '',
    jumpDisabled: view.querySelector('.chat-library-reading-jump')?.disabled ?? null,
    badge: !!view.querySelector('.chat-library-favorite-missing'),
    listVisible: !!document.querySelector('.chat-library-favorite-main'),
  };
})()`;
const JUMP_FROM_READING = `document.querySelector('.chat-library-reading-jump')?.click()`;

async function main() {
  let peer = null;
  const loads = [];
  const locates = [];
  const host = await startHost({
    onCommand: (json, p) => {
      if (json.type === "favorites_list") {
        p.send({ type: "favorites_list", favorites: [favorite("fav-target", "session-target", "target-1"), favorite("fav-local", "session-current", "current-1"), favorite("fav-gone", "session-target", "target-gone"), favorite("fav-deleted", "session-deleted", "old-1"), favorite("fav-far", "session-target", "target-25"), favorite("fav-omitted", "session-omitted", "omitted-1")], capacity: null });
      }
      if (json.type === "turn_history_page") {
        p.send({ type: "turn_history_page", session_id: json.session_id, turn_id: json.turn_id, records: [], next_offset: null });
      }
      // The Host answers omitted-turn loads after the switch has already painted
      // (realistic latency); the jump must wait for this response. Like a real
      // restored giant session, the loaded window holds only the newest turns:
      // the favorited `target-1` is NOT among them (it predates the restored
      // window of SESSION_HISTORY_PAGE_LIMIT turns).
      if (json.type === "session_turns_load") {
        loads.push(json.session_id);
        // session-omitted restores a window that DOES contain the favorited
        // turn (scenario: omitted turns arrive with the target inside).
        const turns = json.session_id === "session-omitted"
          ? [finishedTurn("omitted-0", 1), finishedTurn("omitted-1", 2), finishedTurn("omitted-2", 3), finishedTurn("omitted-3", 4)]
          : [finishedTurn("target-40", 40), finishedTurn("target-41", 41), finishedTurn("target-42", 42)];
        setTimeout(() => p.send({ type: "session_turns", session_id: json.session_id, turns }), 300);
      }
      // Chat-library jump to a Turn older than the window: the Host locates the
      // Turn by index and answers with one page ending at it (same shape as
      // history_page). `fav-gone` asks for a Turn with no record -> found:false.
      if (json.type === "session_turn_locate") {
        locates.push(json.turn_id);
        setTimeout(() => {
          if (json.turn_id === "target-25") {
            p.send({ type: "session_turn_located", session_id: json.session_id, turn_id: json.turn_id, found: true,
              records: [
                { type: "message", role: "user", turn_id: "target-24", created_at_ms: 10, kind: "task", content: "task target-24" },
                { type: "message", role: "assistant", turn_id: "target-24", created_at_ms: 11, content: "answer target-24\n\n" + "answer target-24 paragraph\n\n".repeat(30) },
                { type: "message", role: "user", turn_id: "target-25", created_at_ms: 12, kind: "task", content: "task target-25" },
                { type: "message", role: "assistant", turn_id: "target-25", created_at_ms: 13, content: "far target-25 answer\n\n" + "answer target-25 paragraph\n\n".repeat(30) },
              ], before_cursor: null, has_more: false });
            return;
          }
          if (json.turn_id === "target-gone") {
            p.send({ type: "session_turn_located", session_id: json.session_id, turn_id: json.turn_id, found: false, records: [], before_cursor: null, has_more: false });
            return;
          }
          p.send({
            type: "session_turn_located", session_id: json.session_id, turn_id: json.turn_id, found: true,
            records: [
              { type: "message", role: "user", turn_id: "target-0", created_at_ms: 1, kind: "task", content: "task target-0" },
              { type: "message", role: "assistant", turn_id: "target-0", created_at_ms: 2, content: "answer target-0 paragraph 0\n\n" + "answer target-0 paragraph 1\n\n".repeat(20), final: true },
              { type: "message", role: "user", turn_id: "target-1", created_at_ms: 3, kind: "task", content: "task target-1" },
              { type: "message", role: "assistant", turn_id: "target-1", created_at_ms: 4, content: "favorited target-1 answer\n\n" + "answer target-1 paragraph\n\n".repeat(30), final: true },
            ],
            before_cursor: null, has_more: false,
          });
        }, 200);
      }
    },
    onPeer: (p) => { peer = p; },
  });
  const browser = await startBrowser(host.url);
  try {
    const bodyText = () => browser.evaluate("document.body.innerText");
    await waitFor(async () => (await bodyText()).includes("answer current-3 paragraph 39"), "current session should render");
    // Landing on the current session is pinned to its bottom.
    await waitFor(async () => (await browser.evaluate(TURN_TOP("current-1"))) !== null && (await browser.evaluate(TURN_TOP("current-1"))) < 0, "current session should land at the bottom");

    // 1) Default click opens the reading view (the user usually just wants the
    //    saved text): the snapshot is rendered as Markdown inside the panel,
    //    the list is hidden, and "Back" returns to the list without touching
    //    the timeline. "Jump to chat context" then lands on the Turn.
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-local")), "local favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-local", "clicking a favorite should open its reading view");
    const reading = await browser.evaluate(READING_VIEW);
    assert(reading.listVisible === false, "reading view must replace the favorites list");
    assert(reading.html.includes("<strong>") || reading.html.includes("<p>"), "snapshot must be rendered as Markdown, not as raw text");
    assert(reading.jumpDisabled === false && reading.badge === false, "openable favorite must offer an enabled jump and no deleted badge");
    assert(await browser.evaluate("!!document.querySelector('.chat-library-center')"), "panel stays open in the reading view");
    await browser.evaluate("document.querySelector('.chat-library-reading-head .chat-library-reading-back').click()");
    await waitFor(async () => !(await browser.evaluate("!!document.querySelector('.chat-library-reading')")), "Back should leave the reading view");
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "Back should restore the favorites list");
    // Open again and jump to the chat context.
    assert(await browser.evaluate(CLICK_FAVORITE("fav-local")), "local favorite row should exist again");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-local", "reading view should reopen");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(async () => (await browser.evaluate(TURN_TOP("current-1"))) !== null && Math.abs((await browser.evaluate(TURN_TOP("current-1"))) - 24) <= 2, "jump from the reading view should land on its turn", 5000);
    assert(!(await browser.evaluate("!!document.querySelector('.chat-library-center')")), "library should close after jumping to the chat context");

    // 2) Cross-session favorite whose session omits turns: the turn only exists
    //    after session_turns_load answers; the viewport must land on it, not on
    //    the new session's bottom.
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list again");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-target")), "target favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-target", "reading view should open for fav-target");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(() => loads.includes("session-target"), "client should request the omitted turns of the target session");
    await waitFor(async () => (await bodyText()).includes("answer target-42 paragraph 39"), "target session window should render after the load");
    // The favorited Turn is not in that window: the client must ask the Host to
    // locate it, merge the returned page and then land on it — not give up.
    await waitFor(() => locates.includes("target-1"), "client should locate the favorited turn outside the restored window");
    await waitFor(async () => (await bodyText()).includes("favorited target-1 answer"), "located page should render");
    await waitFor(async () => {
      const top = await browser.evaluate(TURN_TOP("target-1"));
      return top !== null && Math.abs(top - 24) <= 2;
    }, "cross-session favorite older than the restored window should land on its turn after locate", 5000);
    // The jump is a reading intent: new content must not drag the viewport back
    // to the bottom (follow-latest detached).
    const settled = await browser.evaluate(TURN_TOP("target-1"));
    await sleep(700);
    assert(Math.abs((await browser.evaluate(TURN_TOP("target-1"))) - settled) <= 2, "viewport must stay on the jumped turn");

    // 3) Favorite pointing at a turn that no longer exists: no scroll to bottom
    //    confusion, the request is dropped once the session finished loading.
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a third time");
    const beforeStale = await browser.evaluate(TURN_TOP("target-1"));
    assert(await browser.evaluate(CLICK_FAVORITE("fav-gone")), "stale favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-gone", "reading view should open for fav-gone");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(async () => !(await browser.evaluate("!!document.querySelector('.chat-library-center')")), "library should close");
    await waitFor(() => locates.includes("target-gone"), "stale favorite should still be located once");
    await sleep(400);
    // found:false -> the jump is dropped; nothing moved and no error surfaced.
    assert(Math.abs((await browser.evaluate(TURN_TOP("target-1"))) - beforeStale) <= 2, "stale favorite must not move the viewport");

    // 4) Favorite of a deleted session: the Host still lists it (the snapshot
    //    stays readable), but the client must not switch to a blank timeline.
    //    The panel stays open and explains; no locate/turns_load is sent.
    const loadsBeforeDeleted = loads.length + locates.length;
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a fourth time");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-deleted")), "deleted-session favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-deleted", "deleted-session favorite should still open its reading view");
    const gone = await browser.evaluate(READING_VIEW);
    assert(gone.jumpDisabled === true, "jump to chat context must be disabled when the session is gone");
    assert(gone.badge === true, "reading view should carry the deleted-session badge");
    assert(gone.text.length > 10, "the saved snapshot must stay readable");
    await browser.evaluate("document.querySelector('.chat-library-reading-jump')?.click()");
    await sleep(200);
    assert(await browser.evaluate("!!document.querySelector('.chat-library-reading')"), "disabled jump must keep the reading view");
    assert(await browser.evaluate("!!document.querySelector('[data-session-timeline-id=\"session-target\"][data-session-timeline-active=\"true\"]')"), "active session must not change for a deleted-session favorite");
    assert(loads.length + locates.length === loadsBeforeDeleted, "deleted-session favorite must not request anything");
    await browser.evaluate("document.querySelector('.chat-library-reading-head .chat-library-reading-back').click()");
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "Back should restore the list");
    assert(await browser.evaluate("Array.from(document.querySelectorAll('.chat-library-favorite-missing')).length === 1"), "deleted-session row should carry the deleted badge in the list");
    await browser.evaluate("document.querySelector('.chat-library-center header .icon-button').click()");
    await waitFor(async () => !(await browser.evaluate("!!document.querySelector('.chat-library-center')")), "library should close via header");

    // 5) Two quick clicks on different favorites: only the last request may
    //    land; the first one must not fire late and yank the viewport away.
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a fifth time");
    // Open the first reading view, close the panel, open the second and jump:
    // only that jump may land; nothing from the first may fire late.
    assert(await browser.evaluate(CLICK_FAVORITE("fav-local")), "first favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-local", "first reading view should open");
    await browser.evaluate("document.querySelector('.chat-library-center header .icon-button').click()");
    await waitFor(async () => !(await browser.evaluate("!!document.querySelector('.chat-library-center')")), "library should close via header");
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a fifth time");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-target")), "second favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-target", "second reading view should open");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(async () => !(await browser.evaluate("!!document.querySelector('.chat-library-center')")), "library should close after jumping");
    await waitFor(async () => {
      const top = await browser.evaluate(TURN_TOP("target-1"));
      return top !== null && Math.abs(top - 24) <= 2;
    }, "the last-clicked favorite should win", 5000);
    const afterDoubleClick = await browser.evaluate(TURN_TOP("target-1"));
    await sleep(600);
    assert(Math.abs((await browser.evaluate(TURN_TOP("target-1"))) - afterDoubleClick) <= 2, "the first (superseded) jump must not fire late");

    // 6) prefers-reduced-motion users take the synchronous-scroll branch (no
    //    animation frames to correct anything later): the jump must land on the
    //    far turn in one step and stay there. Emulate the media feature, start
    //    from the bottom, and jump to a turn that still needs a locate merge.
    await browser.emulateReducedMotion(true);
    await browser.evaluate("document.querySelector('.aui-thread-viewport').scrollTop = 1e9");
    await sleep(100);
    assert((await browser.evaluate(TURN_TOP("target-1"))) < 0, "viewport should start at the bottom");
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a sixth time");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-far")), "far favorite row should exist (reduced motion)");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-far", "reading view should open for fav-far");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(() => locates.includes("target-25"), "far turn should be located (reduced motion)");
    await waitFor(async () => (await bodyText()).includes("far target-25 answer"), "located far page should render (reduced motion)");
    await waitFor(async () => {
      const top = await browser.evaluate(TURN_TOP("target-25"));
      return top !== null && Math.abs(top - 24) <= 2;
    }, "reduced-motion jump must land on the turn and not on the session bottom", 5000);
    const reducedLanded = await browser.evaluate(TURN_TOP("target-25"));
    await sleep(700);
    assert(Math.abs((await browser.evaluate(TURN_TOP("target-25"))) - reducedLanded) <= 2, "reduced-motion jump must stay on the turn");
    // 7) Same-commit competition (real path): the omitted-turns response carries
    //    the favorited turn, so `latestTurn` changes from nothing to a value AND
    //    the jump becomes consume in one commit. Under reduced motion there is
    //    no animation to correct a lost race: the jump must win.
    await browser.emulateReducedMotion(true);
    await browser.evaluate(OPEN_FAVORITES);
    await waitFor(async () => (await browser.evaluate("document.querySelectorAll('.chat-library-favorite-main').length")) === 6, "favorites should list a seventh time");
    assert(await browser.evaluate(CLICK_FAVORITE("fav-omitted")), "omitted favorite row should exist");
    await waitFor(async () => (await browser.evaluate(READING_VIEW))?.snapshot === "fav-omitted", "reading view should open for fav-omitted");
    await browser.evaluate(JUMP_FROM_READING);
    await waitFor(() => loads.includes("session-omitted"), "omitted session turns should be requested");
    await waitFor(async () => {
      const top = await browser.evaluate(TURN_TOP("omitted-1"));
      return top !== null && Math.abs(top - 24) <= 2;
    }, "reduced-motion jump must win over the same-commit bottom pin when omitted turns arrive", 5000);
    const omittedLanded = await browser.evaluate(TURN_TOP("omitted-1"));
    await sleep(700);
    assert(Math.abs((await browser.evaluate(TURN_TOP("omitted-1"))) - omittedLanded) <= 2, "reduced-motion jump must stay on the omitted-window turn");
    await browser.emulateReducedMotion(false);
    console.log("chat-library-turn-jump-acceptance: passed");
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error.stack ?? error); process.exit(1); });
