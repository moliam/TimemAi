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
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const worker = (state) => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state, parent_worker_id: null,
});
const turn = (id, text = "Long task") => ({
  turn_id: id, state: "working", created_at_ms: Date.now(),
  user_entries: [{
    kind: "task", text,
    ...(id === "turn-1" ? { command_id: "submit-original" } : {}),
    created_at_ms: Date.now(),
  }],
  events: [], final_answer: null, completion: null,
});
const makeSession = (extra = {}) => ({
  session_id: "session-1", display_name: "Stop acceptance", ordinal: 0,
  state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker("working")], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [], turns: [turn("turn-1")],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: "turn-1", cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" },
    dispatching_command_id: null,
  },
  ...extra,
});
const makeCancelledSession = (base = makeSession()) => ({
  ...base,
  state: "ready",
  workers: [worker("ready")],
  cancelling_turn_id: "turn-1",
  turns: base.turns.map((item) => item.turn_id === "turn-1"
    ? { ...item, state: "finished", completion: { stop_reason: "CancelledByUser" } }
    : item),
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
  sessions: [session], role_library: { roles: [], groups: [] }, session_groups: [],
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

async function startHost() {
  let authoritativeSession = makeSession();
  // A real Host normally has emitted events before a browser connects. A
  // reconnect baseline must therefore work from a non-zero sequence.
  let eventSequence = 40;
  let connectionCount = 0;
  const peers = new Set();
  const commands = [];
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
    connectionCount += 1;
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    let peer;
    peer = makePeer(socket, (command) => {
      commands.push(command);
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
      if (command.type === "turn_submit" && authoritativeSession.state === "working") {
        authoritativeSession = {
          ...authoritativeSession,
          message_queue: {
            ...authoritativeSession.message_queue,
            revision: authoritativeSession.message_queue.revision + 1,
            items: [
              ...authoritativeSession.message_queue.items,
              {
                command_id: command.command_id,
                enqueue_seq: authoritativeSession.message_queue.items.length,
                payload: {
                  turn_id: `queued-${command.command_id}`,
                  text: command.text,
                  created_at_ms: Date.now(),
                  attachments: [],
                  worker_roles: [],
                },
              },
            ],
          },
        };
        eventSequence += 1;
        peer.send({
          type: "semantic_event",
          event_seq: eventSequence,
          event: {
            type: "message_queue_updated",
            session_id: authoritativeSession.session_id,
            message_queue: authoritativeSession.message_queue,
          },
        });
        // Transport acceptance is not business completion. The authoritative
        // Session queue projection nevertheless makes this future task visible
        // immediately, without browser-owned persistence or replay.
        return;
      }
      // Keep turn_cancel durable until authoritative TurnFinished. This
      // reproduces a reload that receives an older working snapshot while
      // cancellation is already accepted by Host.
      if (command.type !== "turn_cancel")
        peer.send({ type: "command_ack", command_id: command.command_id, status: "committed" });
    });
    peers.add(peer);
    // A headless browser may reset the loopback socket at any time (this
    // suite models reconnects explicitly), so peer resets are lifecycle
    // events, not crashes: drain the error and let the close handler clean up.
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({
      type: "hello", snapshot: makeSnapshot(authoritativeSession),
      event_cursor: eventSequence, event_replay_floor: 0,
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands,
    send(event) {
      eventSequence += 1;
      const envelope = { type: "semantic_event", event_seq: eventSequence, event };
      for (const peer of peers) peer.send(envelope);
    },
    getSession() { return authoritativeSession; },
    getConnectionCount() { return connectionCount; },
    setSession(session) { authoritativeSession = session; },
    close() { return new Promise((resolve) => server.close(resolve)); },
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
      if (
        Date.now() >= deadline ||
        !["EBUSY", "ENOTEMPTY", "EPERM"].includes(error?.code)
      ) {
        throw error;
      }
      await sleep(100);
    }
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
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8"))
      .trim()
      .split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch {
    return null;
  }
}

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-completion-clock-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",  "--no-sandbox", "--disable-dev-shm-usage",
    // English UI; the clock follows the viewer's own Intl zone, not --lang.
    "--lang=en-US", "--accept-lang=en-US",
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
  const host = await startHost();
  const browser = await startBrowser(host.url);
  const exists = (selector) => browser.evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
  const contains = (selector, text) => browser.evaluate(
    `[...document.querySelectorAll(${JSON.stringify(selector)})].some((node) => node.textContent?.includes(${JSON.stringify(text)}) === true)`,
  );
  const completionText = () => browser.evaluate(
    `document.querySelector('.completion-card[aria-label="Turn completion statistics"]')?.textContent ?? null`,
  );
  const completionTitle = () => browser.evaluate(
    `document.querySelector('.completion-card[aria-label="Turn completion statistics"] span[title]')?.getAttribute('title') ?? null`,
  );
  const completionOverflow = () => browser.evaluate(
    `(() => { const card = document.querySelector('.completion-card[aria-label="Turn completion statistics"]'); if (!card) return null; return { scroll: card.scrollWidth, client: card.clientWidth, doc: document.documentElement.scrollWidth, win: window.innerWidth }; })()`,
  );
  const setWidth = (width) => browser.call("Emulation.setDeviceMetricsOverride", { width, height: 1000, deviceScaleFactor: 1, mobile: false });

  try {
    await waitFor(() => exists('textarea[aria-label="Message Timem"]'), "composer missing at startup");
    await waitFor(() => host.getConnectionCount() === 1, "initial websocket connection missing");

    // 1. Live turn_finished carries created_at_ms → "Completed 1m07s (HH:mm)" and ISO title.
    const END_MS = Date.UTC(2026, 11, 28, 0, 21, 0);
    host.setSession(makeSession());
    host.send({
      type: "turn_finished", session_id: "session-1", turn_id: "turn-1", created_at_ms: END_MS,
      outcome: { completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000 } },
    });
    await waitFor(() => contains('.completion-card', "Completed"), "live completion card missing");
    const liveText = await completionText();
    const liveTitle = await completionTitle();
    assert(/\bCompleted\b.*1m07s \(\d{2}:\d{2}\)/.test(liveText), `live Completed fact lacks clock: ${JSON.stringify(liveText)}`);
    assert(liveTitle?.includes("67000 ms") && liveTitle.includes("2026-12-28T00:21:00.000Z"), `live title lacks elapsed/ISO: ${JSON.stringify(liveTitle)}`);
    const liveClock = liveText.match(/\((\d{2}:\d{2})\)/)[1];
    const expectedClock = new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone }).format(END_MS);
    assert(liveClock === expectedClock, `live clock ${liveClock} != host stamp in browser zone ${expectedClock}`);

    // 2. Reload: the Host snapshot restores the same Turn with the same finished_at_ms → same clock.
    const restored = makeSession({
      state: "ready", active_turn_id: null,
      workers: [worker("ready")],
      turns: [{
        ...turn("turn-1"), state: "finished",
        completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000, finished_at_ms: END_MS },
        final_answer: "done",
        events: [],
      }],
    });
    host.setSession(restored);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => host.getConnectionCount() === 2, "reload reconnect missing");
    await waitFor(() => contains('.completion-card', "Completed"), "restored completion card missing");
    const restoredText = await completionText();
    assert(restoredText.includes(`(${liveClock})`), `restored clock differs from live: ${JSON.stringify(restoredText)} vs ${liveClock}`);
    assert((await completionTitle())?.includes("2026-12-28T00:21:00.000Z"), "restored title lacks the same ISO");

    // 3. A snapshot Turn whose completion lacks finished_at_ms must NOT gain
    //    one from any event shape (a second source); the Host projects the
    //    stamp into completion.finished_at_ms or the card shows no clock.
    const unprojected = makeSession({
      state: "ready", active_turn_id: null,
      workers: [worker("ready")],
      turns: [{
        ...turn("turn-1"), state: "finished",
        completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000 },
        final_answer: "done",
        events: [
          { event_id: "history_event_turn-1_1_0", source: "history", payload: { kind: "Stats", completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000 } }, created_at_ms: END_MS },
          { event_id: "history_event_turn-1_1_1", source: "history", payload: { kind: "RuntimeNotice", completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000 } }, created_at_ms: END_MS + 7 },
        ],
      }],
    });
    host.setSession(unprojected);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => host.getConnectionCount() === 3, "second reload reconnect missing");
    await waitFor(() => contains('.completion-card', "Completed"), "unprojected completion card missing");
    const unprojectedText = await completionText();
    assert(!/\(\d{2}:\d{2}\)/.test(unprojectedText), `a snapshot without a projected stamp grew a clock from events: ${JSON.stringify(unprojectedText)}`);
    assert(unprojectedText.includes("1m07s"), `unprojected snapshot lost elapsed: ${JSON.stringify(unprojectedText)}`);

    // 4. 320px English: the fact must not make the page scroll horizontally.
    await setWidth(320);
    await sleep(300);
    const narrow = await completionOverflow();
    assert(narrow !== null && narrow.doc <= narrow.win + 1, `320px page overflows horizontally: ${JSON.stringify(narrow)}`);
    await setWidth(1440);

    // 5. Older Host: turn_finished without created_at_ms → no clock segment, no error.
    host.setSession(makeSession());
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => host.getConnectionCount() === 4, "third reload reconnect missing");
    await waitFor(() => exists('textarea[aria-label="Message Timem"]:not(:disabled)'), "composer not ready after reload");
    host.send({
      type: "turn_finished", session_id: "session-1", turn_id: "turn-1",
      outcome: { completion: { stop_reason: "TurnFinished", elapsed_ms: 67_000 } },
    });
    await waitFor(() => contains('.completion-card', "Completed"), "older-host completion card missing");
    const olderText = await completionText();
    assert(!/\(\d{2}:\d{2}\)/.test(olderText), `older Host produced a clock: ${JSON.stringify(olderText)}`);
    assert(olderText.includes("1m07s"), `older Host lost elapsed: ${JSON.stringify(olderText)}`);
    const olderTitle = await completionTitle();
    assert(olderTitle === "67000 ms", `older Host title should be elapsed only: ${JSON.stringify(olderTitle)}`);

    // 6. Cancelled path: same clock rule.
    host.setSession(makeSession());
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => host.getConnectionCount() === 5, "fourth reload reconnect missing");
    await waitFor(() => exists('textarea[aria-label="Message Timem"]:not(:disabled)'), "composer not ready after fourth reload");
    host.send({
      type: "turn_finished", session_id: "session-1", turn_id: "turn-1", created_at_ms: END_MS,
      outcome: { completion: { stop_reason: "CancelledByUser", elapsed_ms: 100 } },
    });
    await waitFor(() => contains('.completion-card', "Cancelled"), "cancelled card missing");
    const cancelledText = await completionText();
    assert(/Cancelled 0s \(\d{2}:\d{2}\)/.test(cancelledText), `Cancelled fact lacks clock: ${JSON.stringify(cancelledText)}`);
    assert(cancelledText.includes(`(${liveClock})`), "Cancelled clock differs from Completed clock for the same stamp");

    console.log("PASS real Chrome completion clock acceptance");
    console.log(`- live turn_finished.created_at_ms → "Completed 1m07s (${liveClock})" with ISO title`);
    console.log("- reload restores the same finished_at_ms → same clock");
    console.log("- snapshot completion without a projected stamp stays clock-less (events are never a second source)");
    console.log("- 320px English: no horizontal overflow");
    console.log("- older Host without created_at_ms: no clock segment, no error, title = elapsed only");
    console.log(`- Cancelled → "Cancelled 0s (${liveClock})"`);
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => {
  console.error(error.stack || String(error));
  process.exit(1);
});
