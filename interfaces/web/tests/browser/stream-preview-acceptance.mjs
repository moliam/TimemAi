import { createStartupDiagnostics } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { waitForProcessExit } from "./process-exit.mjs";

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
  let lastError;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch (error) { lastError = error; }
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message, lastError ? { cause: lastError } : undefined);
}

async function waitForSubtreeIdle(browser, selector, message, timeout = 10000) {
  // A fixed sleep races the CSS transition duration (the fold transition is
  // 460ms including its delay); wait briefly for the transition to register,
  // then poll until the element subtree reports no running animations so
  // geometry captures stay deterministic under CI runner load.
  await sleep(120);
  await waitFor(() => browser.evaluate(`(() => {
    const root = document.querySelector(${JSON.stringify(selector)});
    return !!root && root.getAnimations().length === 0;
  })()`), message, timeout);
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
      if (command.type === "turn_history_page") {
        if (command.turn_id === "too-large" && command.offset === 16) {
          peer.send(command.scoped_failure
            ? { type: "turn_history_page_failed", session_id: command.session_id,
              turn_id: command.turn_id, offset: command.offset, code: "turn_history_record_too_large" }
            : { type: "host_error", message: "turn_history_record_too_large" });
          return;
        }
        const records = authoritativeSession.historyRecords ?? [];
        const end = Math.min(command.offset + 16, records.length);
        peer.send({ type: "turn_history_page", session_id: command.session_id, turn_id: command.turn_id,
          offset: command.offset, records: records.slice(command.offset, end), next_offset: command.turn_id === "stalled-page" ? command.offset : end < records.length ? end : null });
        return;
      }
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
      // Hello is a connection-level snapshot, never a nested semantic event.
      // Nesting it makes the client correctly reject it and reconnect; tests
      // would then advance via reloads instead of exercising live updates.
      const envelope = event.type === "hello"
        ? { ...event, event_cursor: eventSequence, event_replay_floor: 0 }
        : { type: "semantic_event", event_seq: eventSequence, event };
      for (const peer of peers) peer.send(envelope);
    },
    getSession() { return authoritativeSession; },
    getConnectionCount() { return connectionCount; },
    setSession(session) { authoritativeSession = session; },
    close() { return new Promise((resolve) => server.close(resolve)); },
  };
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
  const profile = await mkdtemp(join(tmpdir(), "timem-stop-ui-"));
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
    const pageErrors = [];
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.exceptionThrown") {
        pageErrors.push(message.params.exceptionDetails);
        if (pageErrors.length > 8) pageErrors.shift();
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
    // Visual assertions require an active page. Headless Chrome can leave this
    // CDP-created target hidden, freezing its animation timeline at zero even
    // while Runtime.evaluate and network replies continue to work.
    await call("Emulation.setFocusEmulationEnabled", { enabled: true });
    // Pin the media preference so assertions cannot inherit the host OS
    // accessibility setting (the macOS 26 runner image enables system
    // Reduce Motion, which silently disabled every entrance animation).
    await call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] });
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate,
      diagnostics: () => ({ pageErrors, chromeError: startup.stderr() }),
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

async function click(browser, point) {
  await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", buttons: 1, clickCount: 1 });
  await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", buttons: 0, clickCount: 1 });
}

// Measure the actual image and scrollport. CSS transforms alone can leave a
// diagram clipped or its edges unreachable even when the label looks right.
async function verifyDiagramViewer(browser) {
  const inline = ".response-preview .mermaid-diagram";
  const full = ".mermaid-fullscreen[open]";
  const activate = (scope, control) => browser.evaluate(`document.querySelector('${scope} .mermaid-${control}').click()`);
  const geometry = scope => browser.evaluate(`(() => {
    const view = document.querySelector('${scope} .mermaid-viewport');
    if (!view) return null;
    const rect = view.getBoundingClientRect();
    const img = view.querySelector('img').getBoundingClientRect();
    return { width: img.width, left: view.scrollLeft, x: rect.x + rect.width/2, y: rect.y + rect.height/2,
      fits: img.width > 0 && img.height > 0 && img.left >= rect.left - 1 && img.right <= rect.right + 1 &&
        img.top >= rect.top - 1 && img.bottom <= rect.bottom + 1 &&
        view.scrollWidth <= view.clientWidth + 1 && view.scrollHeight <= view.clientHeight + 1 };
  })()`);
  const initial = await geometry(inline);
  assert(initial.fits, `inline Mermaid clipped: ${JSON.stringify(initial)}`);
  await activate(inline, "canvas");
  await waitFor(async () => (await geometry(inline)).width > initial.width, "click did not enlarge diagram");
  await activate(inline, "canvas");
  await waitFor(async () => (await geometry(inline)).fits, "second click did not restore fit");
  await activate(inline, "plus");
  const saved = await geometry(inline);
  assert(saved.width > initial.width, "inline zoom in failed");
  const enter = async () => {
    const result = await browser.call("Runtime.evaluate", { userGesture: true,
      expression: `document.querySelector('${inline} .mermaid-maximize').click()` });
    assert(!result.exceptionDetails, "fullscreen control unavailable");
    await waitFor(async () => {
      const current = await geometry(full);
      return current?.fits && current.width > initial.width;
    }, "fullscreen diagram did not fit or enlarge");
  };
  await enter();
  const native = await browser.evaluate(`document.fullscreenEnabled`);
  if (native) await waitFor(() => browser.evaluate(`!!document.fullscreenElement`), "native fullscreen did not start");
  const fitted = await geometry(full);
  assert(fitted.width > initial.width, `fullscreen did not use available width: ${JSON.stringify(fitted)}`);
  await activate(full, "plus");
  const enlarged = await geometry(full);
  assert(enlarged.width > fitted.width && enlarged.left > 0, `expected centered zoom: ${JSON.stringify(enlarged)}`);
  const {x, y} = enlarged;
  await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", buttons: 1, clickCount: 1 });
  await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: x-40, y, button: "left", buttons: 1 });
  await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: x-40, y, button: "left", clickCount: 1 });
  const moved = await geometry(full);
  assert(moved.left > enlarged.left && moved.width === enlarged.width, `drag failed or toggled zoom: ${JSON.stringify(moved)}`);
  await activate(full, "minus");
  assert((await geometry(full)).width < moved.width, "fullscreen zoom out failed");
  await activate(full, "maximize");
  await waitFor(() => browser.evaluate(`!document.querySelector('${full}') && !document.fullscreenElement`), "fullscreen did not close");
  const restored = await geometry(inline);
  assert(Math.abs(restored.width - saved.width) < 1 && Math.abs(restored.left - saved.left) < 2, "full viewer changed inline zoom or pan");
  await activate(inline, "fit");
  // Force a rejected native fullscreen request (embedded WebViews, permissions).
  await browser.evaluate(`(() => {
    const original = Element.prototype.requestFullscreen;
    Element.prototype.requestFullscreen = function () {
      Element.prototype.requestFullscreen = original;
      return Promise.reject(new TypeError('disabled'));
    };
  })()`);
  await enter();
  assert(await browser.evaluate(`!document.fullscreenElement`), "expected full-window fallback");
  await browser.call("Emulation.setDeviceMetricsOverride", {width: 390, height: 720, deviceScaleFactor: 2, mobile: true});
  await waitFor(async () => {
    const phone = await geometry(full);
    return phone?.fits && phone.width > 320 && phone.width < 390;
  }, "mobile viewer did not refit on resize");
  await activate(full, "scale");
  const actual = await geometry(full);
  assert(actual.width > 390, "100% did not restore original size");
  await browser.call("Emulation.setTouchEmulationEnabled", {enabled: true});
  const touch = (type, dx) => browser.call("Input.dispatchTouchEvent", { type,
    touchPoints: type === "touchEnd" ? [] : [{ x: actual.x - dx, y: actual.y }] });
  await touch("touchStart", 0);
  await touch("touchMove", 30);
  await touch("touchMove", 60);
  await touch("touchEnd");
  await waitFor(async () => (await geometry(full)).left > actual.left, "touch did not pan enlarged diagram");
  await browser.call("Emulation.setTouchEmulationEnabled", {enabled: false});
  await activate(full, "fit");
  assert((await geometry(full)).fits, "fit after zoom clipped the diagram");
  await browser.call("Input.dispatchKeyEvent", {type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27});
  await browser.call("Input.dispatchKeyEvent", {type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27});
  await waitFor(() => browser.evaluate(`!document.querySelector('${full}')`), "Escape did not exit the viewer");
  await browser.call("Emulation.clearDeviceMetricsOverride");
  console.log(`PASS Chrome Mermaid fit, zoom, drag, exit (native=${native}), denied fullscreen, resize, touch pan and Escape`);
}

async function verifyTurnSummaries(browser, host) {
  const base = host.getSession();
  await browser.evaluate(`localStorage.setItem('timem-web-stream-archive-v1', 'true'); localStorage.setItem('timem-web-stream-ui-mode-v1', 'true')`);
  const diagram = "flowchart LR\nA[Start] --> B[End]";
  const content = "A hidden work note\n```mermaid\n" + diagram + "\n```";
  const topic = { session_id: "session-1", topic: { name: "core.model.response" }, state: { name: "running" }, payload: { free_talk: content } };
  // An uninterrupted client has no summary in its initial working snapshot.
  const task = { ...turn("summary", "Summary test"), events: [{ event_id: "d", source: "core_topic", payload: topic, created_at_ms: 1 }] };
  const file_changes = { edits: [{ path: "src/one.rs", op: "modified", added_lines: 1, removed_lines: 1, truncated: false, skip_reason: null, diff: "@@ -1 +1 @@\n-old\n+new\n" }] };
  const send = session => { host.setSession(session); host.send({ type: "hello", snapshot: makeSnapshot(session) }); };
  const evalJs = expr => browser.evaluate(expr);
  const head = `document.querySelector('.turn-diagrams-summary-head')`;
  const files = `document.querySelector('.turn-edits-summary-head')`;
  const work = `document.querySelector('.work-collapse-toggle')`;
  const open = selector => `${selector}?.getAttribute('aria-expanded')`;
  // Load the archive preference before the task; no reload between work and completion.
  host.setSession(makeSession({ turns: [task], active_turn_id: task.turn_id }));
  await browser.call("Page.reload", {ignoreCache:true});
  await waitFor(() => evalJs(`document.body.innerText.includes('Summary test')`), "work summary fixture missing");
  assert(await evalJs(`!${head} && !${files}`), "a summary leaked while working");
  const changes = `document.querySelector('.turn-capability-changes')`;
  assert(await evalJs(`!${changes}`), "empty capability summary");
  const skill = { kind: "skill", name: "Notes", action: "enabled" };
  const service = { kind: "mcp", name: "Library", action: "added" };
  const live = { total: 1, items: [skill] };
  host.send({ type: "core_topic", turn_id: task.turn_id, event: { ...topic, topic: { name: "core.capability.changed" },
    payload: { turn_id: task.turn_id, change: skill, capability_changes: live } } });
  await waitFor(() => evalJs(`${changes}?.innerText.includes('Notes') && !${changes}.querySelector('button,details')`), "missing nonfolding live capability change");
  const capability_changes = { total: 2, items: [skill, service] };
  const checkChanges = `(${changes}?.querySelectorAll('li').length === 2 && ${changes}.innerText.includes('Library') && ${changes}.nextElementSibling?.matches('.turn-edits-summary'))`;
  const work_diagrams = { items: [{ language: "mermaid", source: diagram }], truncated: false };
  host.send({ type: "turn_finished", session_id: "session-1", turn_id: task.turn_id, outcome: { text: "Short conclusion", work_diagrams, file_changes, capability_changes, completion: {} } });
  await waitFor(() => evalJs(`${open(head)} === 'false' && ${open(files)} === 'true'`), "default summary states: diagrams closed, files open");
  await waitFor(() => evalJs(`${open(work)} === 'false' && !document.body.innerText.includes('A hidden work note') && document.querySelector('.turn-edits-summary')?.innerText.includes('one.rs')`), "live file changes missing beside folded work");
  assert(await evalJs(checkChanges), "terminal changes missing before files");
  assert(await evalJs(`!document.querySelector('.turn-diagrams-summary figure') && ${head}.textContent.includes('1')`), "collapsed diagrams mounted a renderer or lost count");
  await evalJs(`${files}.click()`);
  await waitFor(() => evalJs(`${open(files)} === 'false' && !document.querySelector('.turn-edits-summary .file-edits-panel') && ${files}.textContent.includes('+1')`), "file fold lost counts or kept heavy rows");
  await evalJs(`${head}.focus()`);
  assert(await evalJs(`document.activeElement === ${head}`), "diagram header did not receive focus");
  for (const type of ["keyDown", "keyUp"]) await browser.call("Input.dispatchKeyEvent", { type, key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: type === "keyDown" ? "\r" : "" });
  await waitFor(() => evalJs(`${open(head)} === 'true' && !!document.querySelector('.turn-diagrams-summary .mermaid-diagram')`), "keyboard expansion failed");
  await evalJs(`document.querySelector('.turn-diagrams-summary').scrollIntoView({block:'center',behavior:'instant'})`);
  await waitFor(() => evalJs(`document.querySelector('.turn-diagrams-summary .mermaid-viewport img')?.naturalWidth > 0`), "summary diagram failed to paint");
  assert(await evalJs(`${open(files)} === 'false' && !document.querySelector('.turn-diagrams-summary').textContent.includes('hidden work note')`), "diagram disclosure opened files or repeated work prose");
  await evalJs(`${head}.click(); ${files}.click()`);
  await waitFor(() => evalJs(`!document.querySelector('.turn-diagrams-summary figure') && !!document.querySelector('.turn-edits-summary .file-edit-section')`), "second toggle did not close diagrams and restore files");
  const complete = { ...task, state: "finished", completion: {}, final_answer: "Done", work_diagrams, file_changes, capability_changes, history_event_count: 67, events_slimmed: true,
    events: [{ ...task.events[0], payload: { ...topic, payload: { free_talk: "later work" } } }] };
  send(makeSession({ state: "ready", workers: [worker("ready")], active_turn_id: null, turns: [complete] }));
  await evalJs(`localStorage.setItem('timem-web-stream-archive-v1', 'true'); localStorage.setItem('timem-web-stream-ui-mode-v1', 'true')`);
  await browser.call("Page.reload", {ignoreCache:true});
  await waitFor(() => evalJs(`${open(work)} === 'false' && ${open(head)} === 'false' && ${open(files)} === 'true' && document.querySelector('.turn-edits-summary').textContent.includes('one.rs')`), "archived reload hid summary or expanded work");
  assert(await evalJs(checkChanges), "history lost capability summary");
  await evalJs(`${head}.click()`);
  await waitFor(() => evalJs(`${open(work)} === 'false' && !!document.querySelector('.turn-diagrams-summary .mermaid-diagram')`), "summary depended on a full history fetch");
  send(makeSession({ state: "ready", workers: [worker("ready")], active_turn_id: null, turns: [{ ...complete, work_diagrams: undefined, file_changes: undefined, capability_changes: { total: 0, items: [] }, final_answer: content }] }));
  await waitFor(() => evalJs(`!${head} && !${files} && !${changes} && !!document.querySelector('.mermaid-diagram')`), "final-only diagram created an empty or duplicate work summary");
  const oldId = 'svg_' + 'a'.repeat(32);
  const picture = color => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><circle cx="60" cy="40" r="20" fill="${color}"/></svg>`;
  const legacy = picture('#345678'), source = picture('#6bb172');
  const confirm = (name, drawing, origin) => ({event_id: name, source: 'core_topic', created_at_ms: 1,
    payload: {...topic, topic: {name: 'core.diagram.result'}, payload: {request_id: 'svg_' + name.repeat(32), origin, status:'confirmed', diagram:{source:drawing, width:200, height:100}}}});
  const items = [oldId, source, 'svg_' + 'c'.repeat(32), picture('#651212')].map(source => ({language:'timem-svg',source}));
  const restored = { ...complete, turn_id: 'output-svg', file_changes: undefined, events: [confirm('a',legacy),confirm('b',source,'answer'),confirm('d',picture('#aa3322'))], work_diagrams:{items,truncated:false} };
  const restore = t => send(makeSession({state:'ready', workers:[worker('ready')], active_turn_id:null, turns:[t]}));
  restore(restored);
  await waitFor(() => evalJs(`${open(head)} === 'false' && ${head}.textContent.includes('2') && !document.querySelector('.turn-diagrams-summary img')`), 'SVG count, scope or lazy rendering failed');
  await evalJs(`${head}.click()`);
  await waitFor(() => evalJs(`document.querySelectorAll('.turn-diagrams-summary .svg-diagram').length === 2`), 'expected both old/new SVG');
  for (const [i, color] of ['#345678','#6bb172'].entries()) {
    const card = `document.querySelectorAll('.turn-diagrams-summary .svg-diagram')[${i}]`;
    await evalJs(`${card}.scrollIntoView({block:'center',behavior:'instant'})`);
    await waitFor(() => evalJs(`!!${card}.querySelector('img')?.naturalWidth && decodeURIComponent(${card}.querySelector('img').src).includes('${color}')`), 'missing matching SVG artwork');
  }
  assert(await evalJs(`!document.querySelector('.turn-diagrams-summary svg:not(.lucide)')`), 'inline SVG injection');
  restore({...restored, turn_id:'another-task', events:[]});
  await waitFor(() => evalJs(`!${head}`), 'leaked another turn’s SVG approval');
  console.log('PASS Chrome old/new SVG summaries, no draft, unknown, unconfirmed or cross-turn references');
  send(base);
  console.log("PASS Chrome independent turn summaries: live, keyboard, folded process, restored early diagram and final-only exclusion");
}

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  const contains = (selector, text) => browser.evaluate(`[...document.querySelectorAll(${JSON.stringify(selector)})].some(n => n.textContent.includes(${JSON.stringify(text)}))`);
  const thoughtEvent = (id, text, time) => ({
    event_id: id, source: "core_topic", created_at_ms: time,
    payload: { session_id: "session-1", state: { name: "running" }, topic: { name: "core.model.response", attributes: {} }, payload: { free_talk: text } },
  });
  const toolEvent = (id, time, action = "run_bash", cmd = `echo ${id}`) => ({
    event_id: id, source: "core_topic", created_at_ms: time,
    payload: { session_id: "session-1", state: { name: "running" }, topic: { name: "core.action", attributes: {} }, payload: { action, action_id: id, status: "completed", input: { cmd } } },
  });
  // A progressive restart publishes the landing timeline before the final
  // Hello. Opening it must neither fetch the same history twice nor reserve
  // scroll space for groups which were already folded when mounted.
  const verifyProgressiveRestore = async () => {
    const restoredEvents = Array.from({ length: 97 }, (_, i) => i % 2
      ? toolEvent(`restore-tool-${i}`, i + 1)
      : thoughtEvent(`restore-${i}`, `RESTORE_STEP_${i}`, i + 1));
    const historyRecords = restoredEvents.map(event => ({ type: "event", role: "system", turn_id: "turn-1",
      created_at_ms: event.created_at_ms, kind: "progress", content: "", source: event.source, payload: event.payload }));
    const restored = makeSession({ state: "ready", active_turn_id: null, workers: [worker("ready")],
      turns: [{ ...turn("turn-1", "Restored task"), state: "completed", events_slimmed: true,
        history_event_count: restoredEvents.length, events: restoredEvents.slice(-40), final_answer: "RESTORE_DONE" }] });
    host.setSession({ ...restored, historyRecords });
    const snapshot = makeSnapshot(restored);
    const start = host.commands.length;
    const offsets = () => host.commands.slice(start).filter(c => c.type === "turn_history_page").map(c => c.offset);
    await browser.evaluate(`(() => {
      const rect = Element.prototype.getBoundingClientRect;
      window.restoreMeasurements = 0;
      Element.prototype.getBoundingClientRect = function() {
        if (this.classList.contains('stream-tool-run')) window.restoreMeasurements++;
        return rect.call(this);
      };
      window.restoreRect = () => { Element.prototype.getBoundingClientRect = rect; };
    })()`);
    host.send({ type: "hello", snapshot: { ...snapshot, server: { ...snapshot.server, restoring: true }, sessions: [] } });
    host.send({ type: "session_created", session: restored });
    await waitFor(() => contains("body", "RESTORE_DONE"), "progressive landing page missing");
    await browser.evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))`);
    assert(offsets().length === 0, "progressive preview started a redundant history chain");
    host.send({ type: "hello", snapshot });
    await waitFor(() => contains("body", "RESTORE_STEP_0"), "final Hello did not hydrate the process");
    assert(offsets().join() === "0,16,32,48,64,80,96", "expected one complete page chain: " + offsets());
    const layout = await browser.evaluate(`(() => {
      window.restoreRect();
      return { reads: window.restoreMeasurements, groups: document.querySelectorAll('.stream-tool-run.merged').length };
    })()`);
    assert(layout.groups >= 40 && layout.reads === 0, "already folded history measured per group: " + JSON.stringify(layout));
    console.log("PASS Chrome progressive restart: one history chain, no per-group collapse measurements");

    const oversized = { ...restored, turns: [{ ...restored.turns[0], turn_id: "too-large",
      final_answer: "KEEP_FINAL", events: [thoughtEvent("tail", "KEEP_PREVIEW", 97)] }] };
    // Reuse the same IDs after reconnect to an older Host: neither the
    // capability nor the previous failure may leak into the new baseline.
    for (const scoped of [true, false]) {
      const attempt = host.commands.length;
      host.setSession({ ...oversized, historyRecords: historyRecords.map(r => ({ ...r, turn_id: "too-large" })) });
      const failedOffsets = () => host.commands.slice(attempt).filter(c => c.type === "turn_history_page"
        && c.turn_id === "too-large").map(c => c.offset);
      const baseline = makeSnapshot(oversized);
      if (scoped) baseline.server.supports_turn_history_page_failure = true;
      host.send({ type: "hello", snapshot: baseline });
      await waitFor(() => failedOffsets().length >= 2, "missing second detail page request");
      await waitFor(async () => await contains(".session-timeline-pane", "本轮有一条记录过大")
        || await contains(".session-timeline-pane", "A record is too large"), "permanent size error missing");
      assert(await contains("body", "KEEP_PREVIEW") && await contains("body", "KEEP_FINAL")
        && !await contains("body", "RESTORE_STEP_0"), "partial page replaced the authoritative preview");
      host.send({ type: "session_updated", session: { ...oversized,
        turns: [{ ...oversized.turns[0], final_answer: "UPDATED_FINAL" }] } });
      await waitFor(() => contains("body", "UPDATED_FINAL"), "session update missing after failed page");
      host.setSession({ ...restored, historyRecords });
      host.send({ type: "session_updated", session: restored });
      await waitFor(() => contains("body", "RESTORE_STEP_0"), "other turn did not hydrate after failed page");
      assert(host.commands.slice(attempt).filter(c => c.type === "turn_history_page")
        .every(c => c.scoped_failure === (scoped ? true : undefined)), "wrong history capability after Hello");
      assert(failedOffsets().join() === "0,16", "permanent page failure retried: " + failedOffsets());
    }
    const stalled = { ...oversized, turns: [{ ...oversized.turns[0], turn_id: "stalled-page" }] };
    host.setSession({ ...stalled, historyRecords: historyRecords.map(r => ({ ...r, turn_id: "stalled-page" })) });
    host.send({ type: "hello", snapshot: makeSnapshot(stalled) });
    await waitFor(async () => await contains("body", "本轮详情分页无效")
      || await contains("body", "Invalid turn detail page"), "stalled cursor not reported");
    assert(await contains("body", "KEEP_PREVIEW") && !await contains("body", "RESTORE_STEP_0"),
      "stalled cursor published partial history");
    assert(host.commands.filter(c => c.type === "turn_history_page" && c.turn_id === "stalled-page").length === 1,
      "stalled cursor triggered a request loop");
    console.log("PASS Chrome oversized page: preview kept, no retry, other turn hydrated");
  };
  const publish = (revision, response, chat = [], interruption = null) => {
    const preview = { attempt: 1, revision, response: response ? { attempt: 1, revision, text: response, status: "streaming" } : null, chat, interruption };
    const session = host.getSession();
    host.setSession({ ...session, turns: session.turns.map(t => ({ ...t, preview })) });
    host.send({ type: "core_topic", turn_id: "turn-1", turn_event_id: null, event: {
      session_id: "session-1", context_id: "context-1", worker_id: "worker-1",
      topic: { name: "core.model.preview", attributes: {} }, state: "waiting_model",
      payload: { turn_id: "turn-1", ...preview },
    }});
  };
  const publishThinking = (revision, tail, truncated = false) => {
    const preview = {
      attempt: 2,
      revision,
      chat: [],
      interruption: null,
      thinking_words: 1234,
      thinking_tail: tail,
      thinking_truncated: truncated,
      thinking_elapsed_ms: 1500,
      stream_phase: "thinking",
      response: { attempt: 2, revision, text: "", status: "streaming" },
    };
    const session = host.getSession();
    host.setSession({ ...session, turns: session.turns.map(t => ({ ...t, preview })) });
    host.send({ type: "core_topic", turn_id: "turn-1", turn_event_id: null, event: {
      session_id: "session-1", context_id: "context-1", worker_id: "worker-1",
      topic: { name: "core.model.preview", attributes: {} }, state: "waiting_model",
      payload: { turn_id: "turn-1", ...preview },
    }});
  };
  try {
    await waitFor(() => contains("body", "Long task"), "initial snapshot missing");
    if (process.env.RESTORE_BENCH === "1") {
      await verifyProgressiveRestore();
      return;
    }
    if (process.env.DIAGRAM_BENCH === "1") {
      const { verifyDiagramViewport } = await import("./diagram-viewport.mjs");
      await verifyDiagramViewport({ browser, host, makeSession, makeSnapshot, turn, worker, waitFor, sleep, assert });
      return;
    }
    if (process.env.TURN_SUMMARY_ONLY === "1") {
      await verifyTurnSummaries(browser, host);
      return;
    }
    if (process.env.STREAM_CPU_BENCH === "1") {
      await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "true")`);
      await browser.call("Page.reload", {ignoreCache:true});
      await waitFor(() => contains("body", "Long task"), "benchmark reload missing");
      await browser.call("Performance.enable");
      const metrics = async () => Object.fromEntries((await browser.call("Performance.getMetrics")).metrics.map(m => [m.name,m.value]));
      const before = await metrics();
      let text = "";
      for (let i = 1; i <= 120; i++) {
        text += `Streaming paragraph ${i}: **stable text** and inline code. `;
        publish(i, text);
        await sleep(40);
      }
      await sleep(1500);
      const after = await metrics();
      const delta = Object.fromEntries(["TaskDuration","ScriptDuration","LayoutDuration","RecalcStyleDuration","LayoutCount","RecalcStyleCount"].map(k => [k,after[k]-before[k]]));
      console.log("CPU_BENCH", JSON.stringify(delta));
      if (process.env.TIMEM_PERF_GUARD === "1") {
        assert(delta.TaskDuration < 4, `stream main-thread budget exceeded: ${delta.TaskDuration}s`);
        assert(delta.LayoutCount < 500, `stream layout budget exceeded: ${delta.LayoutCount}`);
      }
      return;
    }
    publish(1, "early response", [{ index: 0, task: "Interim", answer: "early chat" }]);
    await sleep(150);
    assert(!(await contains(".response-preview", "early response")), "default off leaked preview");
    await browser.evaluate(`localStorage.setItem("timem-web-tool-result-status-v1", "true"); window.dispatchEvent(new StorageEvent("storage", {key:"timem-web-tool-result-status-v1"}));`);
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "true"); window.dispatchEvent(new StorageEvent("storage", {key:"timem-web-stream-ui-mode-v1"}));`);
    await waitFor(() => contains(".response-preview", "early response"), "midstream enable missing response");
    const partial = "early response continued\n\n```mermaid\nflowchart LR\nA[输入] --> B[检查] --> C[处理] --> D[保存] --> E[结果] --> F[完成]";
    publish(2, partial, []);
    await waitFor(() => contains(".response-preview", "continued"), "chat update missing");
    await waitFor(() => contains(".response-preview pre", "结果"), "unfinished diagram source missing");
    assert(await browser.evaluate(`!document.querySelector('.response-preview .mermaid-diagram')`), "open fence started rendering");
    const complete = partial + "\n```";
    publish(3, complete, []);
    const drawn = () => browser.evaluate(`document.querySelector('.response-preview .mermaid-viewport img')?.naturalWidth > 0`);
    await waitFor(drawn, "closed Mermaid fence did not render");
    await verifyDiagramViewer(browser);
    publish(4, complete, [], "network_error");
    await waitFor(() => contains(".response-preview-interruption", "网络错误"), "network interruption missing");
    await browser.call("Page.reload", {ignoreCache:true});
    await waitFor(() => contains(".response-preview", "early response continued"), "reconnect lost partial chat");
    await waitFor(() => contains(".response-preview-interruption", "网络错误"), "reconnect lost interruption");
    await waitFor(drawn, "reconnect lost the diagram");
    publish(5, null, []);
    await waitFor(async () => !(await contains(".response-preview", "early response")), "invalid response not retracted");
    const setRound = async (events, text, working = true) => {
      const base = host.getSession();
      host.setSession({ ...base, turns: base.turns.map(t => ({ ...t,
        state: working ? "working" : "ready", events, final_answer: null, completion: null,
        user_entries: [...t.user_entries.filter(entry => entry.kind !== "supplement"),
          { kind: "supplement", text: "Chronological supplement", created_at_ms: 2.5 }],
        preview: { attempt: 2, revision: 20, chat: [], response: { attempt: 2, revision: 20, text, status: "intermediate" } },
      })) });
      await browser.call("Page.reload", { ignoreCache: true });
      await waitFor(() => contains("body", "Long task"), "round snapshot missing");
    };
    // A native reply can put the only fenced reference in free_talk, with
    // just a plain summary in task_finished. Keep the source scoped to its
    // turn, including when the prose becomes the lead of a folded tool run.
    {
      const id = "svg_" + "1".repeat(32);
      const ref = "```timem-svg\n" + id + "\n```";
      const source = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 160"><polygon points="120,20 20,140 220,140" fill="#118866"/></svg>';
      const result = { event_id: "drawing", source: "core_topic", created_at_ms: 1, payload: {
        session_id: "session-1", topic: { name: "core.diagram.result", attributes: {} }, state: { name: "running" },
        payload: { request_id: id, status: "confirmed", diagram: { source, width: 240, height: 160 } },
      } };
      const prose = thoughtEvent("geometry", "## Geometry\n\n" + ref, 2);
      const events = [result, prose];
      const verify = async scope => {
        await waitFor(() => browser.evaluate(`(() => {
          const root = document.querySelector('[data-turn-id="turn-1"] ' + ${JSON.stringify(scope)});
          const image = root?.querySelector('.svg-diagram img');
          return image?.naturalWidth > 0 && decodeURIComponent(image.src.split(',')[1]) === ${JSON.stringify(source)} &&
            root.querySelectorAll('.svg-diagram').length === 1;
        })()`), `verified image missing from ${scope}`);
      };
      await setRound(events, "");
      await verify(".stream-continuous-process");
      events.push(toolEvent("after-geometry", 3));
      const historyRecords = events.map(event => ({ type: "event", role: "system", turn_id: "turn-1",
        created_at_ms: event.created_at_ms, kind: "runtime_notice", content: "", source: event.source, payload: event.payload }));
      host.setSession(makeSession({ state: "ready", active_turn_id: null, historyRecords, turns: [
        { ...turn("other"), state: "finished", final_answer: ref },
        { ...turn("turn-1"), state: "finished", events: events.slice(-1), events_slimmed: true, final_answer: "Geometry complete: " + id },
      ] }));
      for (const archive of [false, true]) {
        await browser.evaluate(`localStorage.setItem("timem-web-stream-archive-v1", "${archive}")`);
        await browser.call("Page.reload", { ignoreCache: true });
        await waitFor(() => contains("body", "Geometry complete"), "missing geometry turn");
        if (archive) await browser.evaluate(`document.querySelector('[data-turn-id="turn-1"] .work-title-chip').click()`);
        await verify(archive ? ".turn-work-content" : ".stream-continuous-process");
        assert(await browser.evaluate(`!!document.querySelector('[data-turn-id="other"] pre code.language-timem-svg') && !document.querySelector('.turn-final-delivery .svg-diagram')`), "a plain ID or another turn reused the image");
      }
      await browser.evaluate(`localStorage.setItem("timem-web-stream-archive-v1", "false")`);
      host.setSession(makeSession());
      console.log("PASS Chrome: verified SVG in live prose, retained and expanded history, scoped to one turn");
    }
    // Real incremental wire metadata must survive a full-turn update in between.
    const oldThought = { ...thoughtEvent("ordered-old", "ORDER_OLD", 1), timeline_seq: 1 };
    const ordered = makeSession({ turns: [{ ...turn("turn-1"), events: [oldThought],
      user_entries: [{ kind: "task", text: "Long task", created_at_ms: 0, timeline_seq: 0 },
        { kind: "supplement", text: "ORDER_SUPPLEMENT", created_at_ms: 2, timeline_seq: 2 }] }] });
    host.setSession(ordered);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains("body", "ORDER_OLD"), "ordered snapshot missing");
    const newer = thoughtEvent("ordered-new", "ORDER_NEW", 3);
    host.send({ type: "core_topic", session_id: "session-1", turn_id: "turn-1",
      turn_event_id: newer.event_id, timeline_seq: 3, created_at_ms: 3, event: newer.payload });
    await waitFor(() => contains("body", "ORDER_NEW"), "incremental thought missing");
    assert(await browser.evaluate(`(() => { const text = document.querySelector('.turn-stream-tools').textContent;
      return text.indexOf('ORDER_OLD') < text.indexOf('ORDER_SUPPLEMENT') && text.indexOf('ORDER_SUPPLEMENT') < text.indexOf('ORDER_NEW'); })()`), "incremental wire moved new thought before snapshot items");
    await verifyProgressiveRestore();
    // Paged archive recovery exercises the collapsed-frame path: enable the
    // archive sub-setting so the completed turn folds into Thought/Action.
    await browser.evaluate(`localStorage.setItem("timem-web-stream-archive-v1", "true")`);
    const completeEvents = Array.from({length: 80}, (_, i) => i % 2
      ? toolEvent(`archive-tool-${i}`, i + 1) : thoughtEvent(`archive-${i}`, `ARCHIVE_PROGRESS_${i}`, i + 1));
    const historyRecords = completeEvents.map(event => ({ type: "event", role: "system", turn_id: "turn-1",
      created_at_ms: event.created_at_ms, kind: "runtime_notice", content: "", source: event.source, payload: event.payload }));
    host.setSession(makeSession({ state: "ready", active_turn_id: null, historyRecords,
      turns: [{ ...turn("turn-1"), state: "completed", events: completeEvents.slice(-40), final_answer: "ARCHIVE_DONE" }] }));
    for (let reload = 0; reload < 2; reload++) {
      await browser.call("Page.reload", { ignoreCache: true });
      await waitFor(() => contains("body", "ARCHIVE_DONE"), `archive snapshot missing (reload ${reload + 1})`);
      // Host replies must progress even when the browser suspends animation
      // frames (hidden tabs and headless display-link failures). Keep the
      // existing deadline and verify all five pages, not just the snapshot.
      if (reload === 0) await browser.evaluate(`
        window.acceptanceRequestAnimationFrame = window.requestAnimationFrame;
        window.requestAnimationFrame = () => 0;
      `);
      await browser.evaluate(`document.querySelector('[aria-label="Show work details"]').click()`);
      await waitFor(() => contains("body", "ARCHIVE_PROGRESS_0"), "paged archive lost first thought");
      await waitFor(() => contains("body", "archive-tool-1"), "paged archive lost first tool");
      assert(await contains("body", "ARCHIVE_PROGRESS_78"), "paged archive lost last thought");
      assert(await contains("body", "archive-tool-79"), "paged archive lost last tool");
      if (reload === 0) await browser.evaluate(`
        window.requestAnimationFrame = window.acceptanceRequestAnimationFrame;
        delete window.acceptanceRequestAnimationFrame;
      `);
    }
    console.log("PASS Chrome wire ordering and paged archive recovery after reload");
    host.setSession(makeSession());
    // Reasoning is an explicit Host request fact, shared by both render modes.
    for (const streamMode of [false, true]) {
      await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", ${JSON.stringify(String(streamMode))})`);
      await setRound([{event_id: "reasoning-request", source: "worker_activity", created_at_ms: 1,
        payload: {kind: "reasoning_upgrade", from: "low", to: "high"}}], "");
      await waitFor(() => browser.evaluate(`!!document.querySelector('.reasoning-notice svg.lucide-infinity')`), "reasoning icon missing in mode " + streamMode);
      assert(await browser.evaluate(`!!document.querySelector('.reasoning-notice').textContent.trim()`), "reasoning label missing");
      await setRound([{event_id: "plain-request", source: "worker_activity", created_at_ms: 1,
        payload: {kind: "model_request", round: 2, reasoning_enabled: false}}], "");
      assert(await browser.evaluate(`!document.querySelector('.reasoning-notice')`), "disabled reasoning must not render");
    }
    const reasoningEvent = { event_id: 'reasoning-enabled', source: 'worker_activity', created_at_ms: 1,
      payload: { kind: 'reasoning_upgrade', from: 'low', to: 'high' } };
    await setRound([reasoningEvent], 'Reasoning indicator check');
    await waitFor(() => browser.evaluate(`!!document.querySelector('.reasoning-notice .lucide-infinity')`), 'enabled reasoning indicator missing');
    assert(await browser.evaluate(`getComputedStyle(document.querySelector('.reasoning-notice .lucide-infinity')).strokeWidth === '1.5px'`), 'reasoning icon stroke inconsistent');
    await setRound([{ ...reasoningEvent, payload: { kind: 'model_request', reasoning_enabled: false } }], 'No reasoning');
    assert(await browser.evaluate(`!document.querySelector('.reasoning-notice')`), 'disabled reasoning must not show an indicator');
    // Lifecycle projections update the same DOM row, not a newly entering command.
    const lifecycle = (id, phase, status, time) => {
      const event = toolEvent(id, time, "run_bash", "echo hello");
      Object.assign(event.payload.payload, { action: "run_bash", action_id: "stable-action", event: phase, status });
      return event;
    };
    const actionEvents = [thoughtEvent("stable-thought", "Stable thought", 1), lifecycle("start", "start", "running", 2)];
    await setRound(actionEvents, "Stable thought");
    await waitFor(() => contains(".stream-tool-row", "Bash"), "initial action missing");
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-elapsed .time-flip-digit')`), "live elapsed flip cells missing");
    await waitFor(() => browser.evaluate(`(() => {
      const outgoing = document.querySelector('.stream-tool-elapsed .time-flip-digit-out');
      const incoming = document.querySelector('.stream-tool-elapsed .time-flip-digit-in');
      if (!outgoing || !incoming) return false;
      const oldStyle = getComputedStyle(outgoing);
      const newStyle = getComputedStyle(incoming);
      const cellStyle = getComputedStyle(outgoing.closest('.time-flip-digit'));
      const oldRect = outgoing.getBoundingClientRect();
      const newRect = incoming.getBoundingClientRect();
      return oldStyle.animationName === 'time-digit-roll-out' &&
        newStyle.animationName === 'time-digit-roll-in' &&
        oldStyle.opacity === '1' && newStyle.opacity === '1' &&
        cellStyle.overflow === 'hidden' && cellStyle.contain.includes('paint') &&
        Math.abs(newRect.bottom - oldRect.top) < .75;
    })()`), "live elapsed digits must roll edge-to-edge without cross-fade or overlap", 3000);
    const elapsedBeforeReducedMotion = await browser.evaluate(`document.querySelector('.stream-tool-elapsed').getAttribute('aria-label')`);
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    await waitFor(() => browser.evaluate(`document.querySelector('.stream-tool-elapsed').getAttribute('aria-label') !== ${JSON.stringify(elapsedBeforeReducedMotion)}`), "reduced-motion elapsed value did not advance", 3000);
    assert(await browser.evaluate(`(() => {
      const outgoing = document.querySelector('.stream-tool-elapsed .time-flip-digit-out');
      const incoming = document.querySelector('.stream-tool-elapsed .time-flip-digit-in');
      return !!outgoing && !!incoming &&
        getComputedStyle(outgoing).animationName === 'none' &&
        getComputedStyle(incoming).animationName === 'none';
    })()`), "reduced motion must disable live elapsed digit animation");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] });
    assert(await browser.evaluate(`(() => {
      const icon = document.querySelector('.stream-tool-row .bash-tool-icon svg.lucide-square-terminal');
      return !!icon && getComputedStyle(icon).strokeWidth === '1.5px'
        && document.querySelector('.bash-tool-icon .sr-only')?.textContent === 'Bash';
    })()`), "Bash must render an accessible terminal glyph with a 25% thinner stroke");
    await browser.evaluate(`window.actionRow = document.querySelector('.stream-tool-row'); window.actionCommand = document.querySelector('.stream-tool-command'); window.actionHead = document.querySelector('.stream-tool-head'); true;`);
    assert(await browser.evaluate(`!document.querySelector('.stream-tool-fold.expanded') && document.querySelector('.stream-tool-command-preview').textContent === 'echo hello' && document.querySelector('.stream-tool-toggle').getAttribute('aria-expanded') === 'false'`), "running tool must default to one-line closed summary");
    await browser.evaluate(`document.querySelector('.stream-tool-toggle').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-fold.expanded')`), "running command cannot expand");
    await waitForSubtreeIdle(browser, ".stream-tool-fold", "row expansion animation did not settle before capture");
    await browser.evaluate(`window.toolGeometry = (()=>{const q=s=>{const e=document.querySelector(s),r=e.getBoundingClientRect(),c=getComputedStyle(e);return {h:r.height,mt:c.marginTop,mb:c.marginBottom,pt:c.paddingTop,pb:c.paddingBottom,font:c.font,line:c.lineHeight}};return {row:q('.stream-tool-row'),head:q('.stream-tool-head'),fold:q('.stream-tool-fold'),command:q('.stream-tool-command'),status:q('.stream-tool-status-slot')}})(); window.toolHeight=window.toolGeometry.row.h; true`);
    for (const [phase, status, time] of [["execution_start", "running", 3], ["finish", "background_running", 4], ["finish", "completed", 5]]) {
      actionEvents.push(lifecycle(`update-${time}`, phase, status, time));
      const base = host.getSession();
      const updated = { ...base, turns: base.turns.map(t => ({ ...t, events: [...actionEvents] })) };
      host.setSession(updated);
      host.send({ type: "hello", snapshot: makeSnapshot(updated) });
      if (status === "running") {
        await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-dot') && !document.querySelector('.tool-failure-icon')`), "running must use dot without a terminal icon");
      } else if (status === "background_running") {
        await waitFor(() => contains(".stream-tool-background", "(bg)"), `${status}: status not delivered`);
      } else {
        await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-status-slot') && !document.querySelector('.tool-failure-icon') && document.querySelector('.stream-tool-head > b') === document.querySelector('.stream-tool-head')?.firstElementChild`), "completed tool must remove its running marker and keep the native tool icon first");
      }
      assert(await browser.evaluate(`window.actionRow === document.querySelector('.stream-tool-row') && window.actionCommand === document.querySelector('.stream-tool-command') && window.actionHead === document.querySelector('.stream-tool-head')`), `${status}: action DOM remounted`);
      assert(await browser.evaluate(`document.querySelectorAll('.stream-tool-row').length === 1`), "status update duplicated action");
      assert(await browser.evaluate(`!!document.querySelector('.stream-tool-dot') === ${status === "running" || status === "background_running"}`), `${status}: tool dot visibility incorrect`);
      if (status === "running" || status === "background_running") {
        assert(await browser.evaluate(`(() => {
          const slot = document.querySelector('.stream-tool-status-slot');
          const marker = slot.querySelector('.stream-tool-dot');
          const name = slot.nextElementSibling;
          const a = slot.getBoundingClientRect(), b = marker.getBoundingClientRect();
          return name.tagName === 'B' && a.right <= name.getBoundingClientRect().left && Math.abs((a.left + a.right - b.left - b.right) / 2) < 1;
        })()`), `${status}: running dot must stay centered before the tool name`);
      }
    }
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-status-slot') && !document.querySelector('.tool-failure-icon') && !document.querySelector('.stream-tool-head')?.textContent.includes('✓')`), "completed tool did not settle to its native icon");
    await sleep(700);
    const completionGeometry = await browser.evaluate(`({expanded:!!document.querySelector('.stream-tool-fold.expanded'),height:document.querySelector('.stream-tool-row').getBoundingClientRect().height,before:window.toolHeight,merged:!!document.querySelector('.stream-tool-merged-item.merged'),head:document.querySelector('.stream-tool-head').getBoundingClientRect().height,status:document.querySelector('.stream-tool-status-slot')?.getBoundingClientRect().height ?? 0,beforeGeometry:window.toolGeometry})`);
    assert(completionGeometry.expanded && Math.abs(completionGeometry.height - completionGeometry.before) < 1 && !completionGeometry.merged, "completion changed user expansion or geometry before AI reply: "+JSON.stringify(completionGeometry));
    // Same-round serial execution advances logical order without any AI text.
    const serialStart = lifecycle("serial-start", "execution_start", "running", 6);
    serialStart.payload.payload.action_id = "serial-b";
    const serial = { ...host.getSession(), turns: host.getSession().turns.map(t => ({ ...t, events: [...actionEvents, serialStart] })) };
    const preCollapseHeight = await browser.evaluate(`Math.round(document.querySelector('.stream-tool-run').getBoundingClientRect().height * 10) / 10`);
    host.setSession(serial); host.send({ type: "hello", snapshot: makeSnapshot(serial) });
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 1 && document.querySelectorAll('.stream-tool-row.running').length === 1`), "serial B start must fold A and retain B");
    assert(await browser.evaluate(`window.actionRow === document.querySelector('.stream-tool-row')`), "serial handoff remounted A");
    // 用户反馈：收起时界面上下跳——收纳保持瞬时（不靠动画拉长位移），
    // 位移改成由滚动锚定补偿，且绝不能出现整页/滚动条的过渡动画。
    const handoffTiming = await browser.evaluate(`(() => {
      const item = document.querySelector('.stream-tool-merged-item');
      const style = getComputedStyle(item);
      const viewport = getComputedStyle(document.querySelector('.chat-scroll'));
      return {duration: style.transitionDuration, property: style.transitionProperty,
        viewportDuration: viewport.transitionDuration, scrollBehavior: viewport.scrollBehavior};
    })()`);
    // 用户反馈：界面必须保持连续——行在 ~220ms 内平滑收拢，其他内容被慢慢推上去，
    // 而不是提交那一帧就整块消失；但视口本身绝不能有过渡或平滑滚动。
    assert(handoffTiming.duration.split(',')[0].trim() === '0.22s' && handoffTiming.property.includes('grid-template-rows'),
      `automatic tool handoff must collapse smoothly: ${JSON.stringify(handoffTiming)}`);
    assert(handoffTiming.viewportDuration === '0s' && handoffTiming.scrollBehavior === 'auto', `handoff must never animate the viewport: ${JSON.stringify(handoffTiming)}`);
    const collapseTrack = await browser.evaluate(`new Promise(resolve => {
      const run = document.querySelector('.stream-tool-run');
      const heights = []; let remaining = 16;
      const sample = () => {
        heights.push(Math.round(run.getBoundingClientRect().height * 10) / 10);
        if (--remaining) requestAnimationFrame(sample); else resolve(heights);
      }; requestAnimationFrame(sample);
    })`);
    // 平滑性已由上方 0.22s grid-template-rows transition 机制断言保证；逐帧采样
    // 在慢 runner（headless 无 GPU，rAF 帧间隔可达数百 ms）上不可靠（首帧可能已
    // 处于动画中后段），收缩量改为折叠前稳态高度与采样终值的稳态差。
    assert(preCollapseHeight - collapseTrack[collapseTrack.length - 1] > 10, `tool collapse must shrink across the transition: ${JSON.stringify({preCollapseHeight, collapseTrack})}`);
    // 收拢结束后滚动位置与可见行稳定，不会持续抖动。
    await sleep(320);
    const settled = await browser.evaluate(`new Promise(resolve => {
      const viewport = document.querySelector('.chat-scroll');
      const row = document.querySelector('.stream-tool-row.running');
      const positions = []; let remaining = 10;
      const sample = () => {
        positions.push([viewport.scrollTop, row.getBoundingClientRect().top]);
        if (--remaining) requestAnimationFrame(sample); else resolve(positions);
      }; requestAnimationFrame(sample);
    })`);
    for (const index of [0, 1]) {
      const values = settled.map(position => position[index]);
      assert(Math.max(...values) - Math.min(...values) < 1, `settled tool collapse keeps position ${index} stable: ${JSON.stringify(values)}`);
    }
    for (const width of [1440, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", {width, height:1000, deviceScaleFactor:1, mobile:false});
      // 徽章契约（用户指定设计）：徽章绝不覆盖前序内容，也不覆盖后续行。
      // 它是折叠组自身的第一行（流内、右缘贴组右），收起时组高就等于徽章行高；
      // 展开只让行向下长高，徽章的四边位置保持不变。
      const alignment = await browser.evaluate(`(() => {
        const run = document.querySelector('.stream-tool-run.merged');
        const badge = document.querySelector('.stream-tool-run-toggle');
        const live = document.querySelector('.stream-tool-row.running');
        const prev = run?.previousElementSibling;
        const lead = run?.querySelector('.stream-tool-lead.inline');
        const leadText = run?.querySelector('.stream-tool-lead-text');
        const g=badge?.getBoundingClientRect(),b=live?.getBoundingClientRect(),r=run?.getBoundingClientRect(),p=prev?.getBoundingClientRect(),l=lead?.getBoundingClientRect(),t=leadText?.getBoundingClientRect();
        // 契约分支（lead 特性后）：组内有内联 lead 时第一行是 lead 文本行，徽章
        // 内联拼句末（左距 6px、同一文本行内、句末不贴组右缘）；无 lead 时徽章
        // 才是组自身第一行（独立、右缘贴组右）。两者都绝不覆盖前序/后续行。
        const inlineLead = !!l&&!!g&&!!b&&!!r&&!!t&&
          Math.abs(l.top-r.top)<1&&Math.abs(g.top-l.top)<3&&Math.abs(g.bottom-l.bottom)<3&&
          Math.abs(g.left-(t.right+6))<1.5&&g.right<r.right-1&&
          g.bottom<=b.top+0.5&&r.height>=18&&r.height<=48;
        const standalone = !l&&!!g&&!!b&&!!r&&!!p&&r.height>=18&&r.height<=24&&Math.abs(g.right-r.right)<1&&Math.abs(g.top-r.top)<1&&Math.abs(g.bottom-r.bottom)<1&&g.top>=p.bottom-0.5&&g.bottom<b.top&&g.left>b.left+4;
        return {ok:inlineLead||standalone,mode:inlineLead?"inline-lead":standalone?"standalone":"broken",
          badge:g&&{left:g.left,right:g.right,top:g.top,bottom:g.bottom,h:g.height},leadText:t&&{right:t.right},lead:l&&{top:l.top,bottom:l.bottom},live:b&&{left:b.left,top:b.top},run:r&&{height:r.height,right:r.right,top:r.top},prev:p&&{bottom:p.bottom}};
      })()`);
      assert(alignment.ok, `collapsed badge must lead the group (inline lead ends with the badge, standalone badge right-flush) and never cover neighbours at ${width}px: ${JSON.stringify(alignment)}`);
    }
    await browser.call("Emulation.clearDeviceMetricsOverride");

    const serialFinish = lifecycle("serial-finish", "finish", "failed", 7);
    serialFinish.payload.payload.action_id = "serial-b";
    const serialDone = { ...serial, turns: serial.turns.map(t => ({ ...t, events: [...actionEvents, serialStart, serialFinish] })) };
    host.setSession(serialDone); host.send({ type: "hello", snapshot: makeSnapshot(serialDone) });
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-row .tool-failure-icon .lucide-circle-x').length===1 && !document.querySelector('.stream-tool-status')`), "serial B must use one CircleX without an extra verdict");
    assert(await browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 1`), "B completion must not fold B");
    await setRound(actionEvents, "Stable thought");
    await browser.evaluate(`document.querySelector('.stream-tool-toggle').click()`);
    const afterTool = host.getSession();
    const reply = {...afterTool, turns:afterTool.turns.map(t => ({...t, events:[...actionEvents, thoughtEvent("after-tool", "Next AI reply", 6)]}))};
    host.setSession(reply); host.send({type:"hello", snapshot:makeSnapshot(reply)});
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-merged-item.merged')`), "next AI reply did not retire completed single tool");
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-count.incremented')`), "deferred tool absorption must animate even when completion count did not change");
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-merged-item.merged') && !!document.querySelector('.stream-tool-fold.expanded')`), "reopening run lost manual output expansion");

    const events = [thoughtEvent("thought-n", "Unique thought N", 1), toolEvent("tool-old", 2)];
    await setRound(events, "Unique thought N");
    await waitFor(() => contains(".stream-thought-text", "Unique thought N"), "retained thought missing");
    assert(!(await contains(".response-preview", "Unique thought N")), "intermediate thought duplicated in preview");
    assert(await contains(".stream-tool-row", "tool-old"), "current tool missing");
    assert(await browser.evaluate(`!!document.querySelector('.stream-working-trailer')`), "working trailer missing");
    const thinkingNeedle = "LATEST_THINKING_WINDOW";
    const thinkingTail = `${"older reasoning ".repeat(80)}${thinkingNeedle}`;
    publishThinking(30, thinkingTail);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-thinking-window')`), "thinking window missing");
    const thinkingGeometry = await browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      const windowEl = document.querySelector('.stream-thinking-window');
      const elapsed = document.querySelector('.stream-working-detail .stream-working-phase-elapsed');
      const total = document.querySelector('.stream-working-total');
      const probe = document.createElement('span');
      probe.style.cssText = 'position:absolute;visibility:hidden;white-space:nowrap;';
      probe.style.font = getComputedStyle(trailer).font;
      probe.textContent = '0000';
      document.body.appendChild(probe);
      const fourCh = probe.getBoundingClientRect().width;
      probe.remove();
      const w = windowEl.getBoundingClientRect();
      const e = elapsed.getBoundingClientRect();
      const t = total.getBoundingClientRect();
      return { gap: t.left - e.right, fourCh, windowWidth: w.width, trailerWidth: trailer.getBoundingClientRect().width,
        text: windowEl.textContent, elapsedRight: e.right, totalLeft: t.left };
    })()`);
    assert(thinkingGeometry.text.includes(thinkingNeedle), `thinking window must show newest reasoning: ${JSON.stringify(thinkingGeometry)}`);
    assert(thinkingGeometry.gap >= thinkingGeometry.fourCh - 1, `thinking row keeps 4ch before the right time cluster: ${JSON.stringify(thinkingGeometry)}`);
    assert(thinkingGeometry.windowWidth < thinkingGeometry.trailerWidth * 0.72, `thinking window stays length-limited: ${JSON.stringify(thinkingGeometry)}`);
    await browser.evaluate(`document.documentElement.dataset.theme = 'dark'`);
    const thinkingChrome = await browser.evaluate(`(() => {
      const win = document.querySelector('.stream-thinking-window');
      const text = win.querySelector('.stream-thinking-window-text');
      const ws = getComputedStyle(win);
      return { winBorderWidth: ws.borderTopWidth, winBackground: ws.backgroundImage, winShadow: ws.boxShadow,
        winMask: ws.maskImage,
        windowRect: win.getBoundingClientRect().toJSON(), textRect: text.getBoundingClientRect().toJSON() };
    })()`);
    assert(thinkingChrome.winBorderWidth === '0px' && thinkingChrome.winBackground === 'none' && thinkingChrome.winShadow === 'none' && thinkingChrome.winMask.includes('linear-gradient'), `inline thinking strip is frameless with a natural fade edge: ${JSON.stringify(thinkingChrome)}`);
    assert(thinkingChrome.textRect.right >= thinkingChrome.windowRect.right - 9 && thinkingChrome.textRect.left < thinkingChrome.windowRect.left, `inline thinking strip clips to the newest text at its right edge: ${JSON.stringify(thinkingChrome)}`);
    await browser.evaluate(`document.documentElement.dataset.theme = 'light'`);
    const lightThinkingChrome = await browser.evaluate(`(() => {
      const win = document.querySelector('.stream-thinking-window');
      const ws = getComputedStyle(win);
      return { winBackground: ws.backgroundImage, winBorderWidth: ws.borderTopWidth,
        winColor: ws.color, winMask: ws.maskImage };
    })()`);
    assert(lightThinkingChrome.winBackground === 'none' && lightThinkingChrome.winBorderWidth === '0px' && lightThinkingChrome.winColor === 'rgb(47, 111, 94)' && lightThinkingChrome.winMask.includes('linear-gradient'), `light thinking strip stays frameless: ${JSON.stringify(lightThinkingChrome)}`);
    await browser.evaluate(`document.documentElement.dataset.theme = 'dark'`);
    const beforeTick = await browser.evaluate(`(() => {
      const win = document.querySelector('.stream-thinking-window');
      const elapsed = document.querySelector('.stream-working-detail .stream-working-phase-elapsed');
      const total = document.querySelector('.stream-working-total');
      return { windowWidth: win.getBoundingClientRect().width,
        gap: total.getBoundingClientRect().left - elapsed.getBoundingClientRect().right,
        text: win.textContent };
    })()`);
    const timeBaseline = await browser.evaluate(`(() => {
      const nodes = [...document.querySelectorAll(
        '.stream-working-total .time-flip-digit-placeholder, .stream-working-total .time-flip-static, .stream-working-total .stream-working-calls',
      )];
      return nodes.map((node) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        const rect = [...range.getClientRects()][0];
        return { text: node.textContent.trim(), top: rect.top, bottom: rect.bottom };
      });
    })()`);
    assert(timeBaseline.length >= 3, `working-time baseline nodes missing: ${JSON.stringify(timeBaseline)}`);
    assert(
      Math.max(...timeBaseline.map((item) => item.top)) - Math.min(...timeBaseline.map((item) => item.top)) <= 1 &&
        Math.max(...timeBaseline.map((item) => item.bottom)) - Math.min(...timeBaseline.map((item) => item.bottom)) <= 1,
      `working-time digits, units and AI count must share one baseline: ${JSON.stringify(timeBaseline)}`,
    );
    publishThinking(32, `${thinkingTail} newest tick`);
    await sleep(180);
    const afterTick = await browser.evaluate(`(() => {
      const win = document.querySelector('.stream-thinking-window');
      const elapsed = document.querySelector('.stream-working-detail .stream-working-phase-elapsed');
      const total = document.querySelector('.stream-working-total');
      return { windowWidth: win.getBoundingClientRect().width,
        gap: total.getBoundingClientRect().left - elapsed.getBoundingClientRect().right,
        text: win.textContent };
    })()`);
    assert(afterTick.text.includes("newest tick"), `inline thinking strip follows newest reasoning: ${JSON.stringify(afterTick)}`);
    assert(Math.abs(afterTick.windowWidth - beforeTick.windowWidth) < 1 && Math.abs(afterTick.gap - beforeTick.gap) < 1, `inline thinking strip updates without shifting the row: ${JSON.stringify({ beforeTick, afterTick })}`);
    publishThinking(33, "   \n  ");
    // The strip leaves on the next render; a loaded runner may take longer
    // than a fixed delay to commit it. The requirement is unchanged: once the
    // whitespace-only revision is applied, no empty strip may remain.
    await waitFor(
      () => browser.evaluate(`!document.querySelector('.stream-thinking-window')`),
      "whitespace-only reasoning must not render an empty strip",
    );
    // The thinking chain display is an instance-wide preference in
    // Settings -> System; toggling it must hide and restore the inline
    // window without touching the thinking row itself.
    publishThinking(35, thinkingTail);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-thinking-window')`), "thinking window returns for the toggle flow");
    const openSettings = async () => {
      await click(browser, await browser.evaluate(`(() => { const b = document.querySelector('[aria-controls="settings-center"]'); const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`));
      await waitFor(() => browser.evaluate(`!!document.querySelector('#settings-center')`), "settings center opens");
    };
    const closeSettings = async () => {
      await click(browser, await browser.evaluate(`(() => { const b = document.querySelector('.settings-center-header .icon-button'); const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`));
      await waitFor(() => browser.evaluate(`!document.querySelector('#settings-center')`), "settings center closes");
    };
    // 9b38b593 设置重组后：显示思维链开关位于「聊天界面」面板；上下文面板还有
    // 同名 system-thinking-chain 块（思维链加入上下文），必须按可见性定位。
    const visibleThinkingSection = `[...document.querySelectorAll('.system-thinking-chain')].find(el => el.offsetParent !== null)`;
    const openSystemPane = async () => {
      const nav = await browser.evaluate(`(() => { const b = [...document.querySelectorAll('.settings-center-nav button')].find(n => n.textContent.includes('聊天界面') || n.textContent.includes('Chat Interface')); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
      assert(nav, "chat interface settings nav found");
      await click(browser, nav);
      await waitFor(() => browser.evaluate(`!!(${visibleThinkingSection} && ${visibleThinkingSection}.querySelector('.resource-cap-switch'))`), "thinking chain toggle renders");
    };
    const toggleThinkingChain = async () => {
      await click(browser, await browser.evaluate(`(() => { const b = ${visibleThinkingSection}.querySelector('.resource-cap-switch'); const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`));
    };
    await openSettings();
    await openSystemPane();
    assert(await browser.evaluate(`${visibleThinkingSection}.querySelector('input[type="checkbox"]').checked`), "thinking chain toggle defaults on");
    await toggleThinkingChain();
    await waitFor(() => browser.evaluate(`!${visibleThinkingSection}.querySelector('input[type="checkbox"]').checked`), "thinking chain toggle switches off");
    await closeSettings();
    publishThinking(36, thinkingTail);
    await sleep(160);
    assert(await browser.evaluate(`!document.querySelector('.stream-thinking-window')`), "disabled thinking chain hides the inline window");
    assert(await browser.evaluate(`!!document.querySelector('.stream-working-detail')`), "disabled thinking chain keeps the thinking row");
    await openSettings();
    await openSystemPane();
    await toggleThinkingChain();
    await waitFor(() => browser.evaluate(`${visibleThinkingSection}.querySelector('input[type="checkbox"]').checked`), "thinking chain toggle switches back on");
    await closeSettings();
    publishThinking(37, thinkingTail);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-thinking-window')`), "re-enabled thinking chain shows the window again");
    publish(38, null, []);
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-thinking-window')`), "thinking window must clear when reasoning ends");
    assert(await browser.evaluate(`!document.querySelector('.stream-thought-card, .stream-reading-hold')`), "extra thought frame exists");
    for (const theme of ["dark", "light"]) {
      assert(await browser.evaluate(`(() => {
        document.documentElement.dataset.theme = ${JSON.stringify(theme)};
        const row = getComputedStyle(document.querySelector('.stream-tool-row'));
        const command = getComputedStyle(document.querySelector('.stream-tool-command'));
        return row.borderTopWidth === '0px' && row.backgroundColor === 'rgba(0, 0, 0, 0)' &&
          command.borderTopWidth === '0px' && command.boxShadow !== 'none';
      })()`), `${theme} tool styles must be unboxed with borderless command shadow`);
    }
    assert(await browser.evaluate(`(() => {
      const command = document.querySelector('.stream-tool-command');
      const style = getComputedStyle(command);
      return style.animationName === 'stream-tool-enter' && style.animationDuration === '0.16s';
    })()`), "command entrance transition missing");
    // Clearing the response snapshot is asynchronous; wait for the local-work
    // trailer to settle before reading CSS animation state so this check does
    // not race a transient model-waiting render.
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('tool-active') &&
        !!document.querySelector('.stream-working-wrench');
    })()`), "local work phase with a wrench did not settle");
    const cueState = await browser.evaluate(`(() => {
      const sessionIcon = document.querySelector('.session-working-icon');
      const sessionAnim = sessionIcon ? getComputedStyle(sessionIcon) : null;
      const workerAnims = [...document.querySelectorAll('.worker-working-icon')].map(node => getComputedStyle(node).animationName);
      const localWrench = document.querySelector('.stream-working-wrench');
      const wrenchAnim = localWrench ? getComputedStyle(localWrench) : null;
      return {
        sessionAnim: sessionAnim?.animationName ?? null,
        sessionDuration: sessionAnim?.animationDuration ?? null,
        workerAnims,
        wrenchAnim: wrenchAnim?.animationName ?? null,
        wrenchDuration: wrenchAnim?.animationDuration ?? null,
      };
    })()`);
    assert(cueState.sessionAnim === 'stream-working-grow' &&
      parseFloat(cueState.sessionDuration) === 1.2 &&
      cueState.workerAnims.every(name => name === 'none') &&
      cueState.wrenchAnim === 'stream-working-wrench-sway' &&
      parseFloat(cueState.wrenchDuration) === 1,
      `sidebar session cue must keep breathing, local work must sway a wrench, and workers must stay static: ${JSON.stringify(cueState)}`);
    assert(await browser.evaluate(`['.user-message-navigation button', '.session-group-heading', '.final-answer-outline-toggle'].every(selector => [...document.querySelectorAll(selector)].every(node => getComputedStyle(node).backdropFilter === 'none'))`), "scroll overlays must not sample blurred backdrops");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    assert(await browser.evaluate(`['.stream-tool-head', '.stream-tool-command', '.stream-tool-dot', '.stream-working-wrench'].every(selector => { const node = document.querySelector(selector); return !node || getComputedStyle(node).animationName === 'none'; })`), "reduced motion must disable tool entrance");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] } );
    await waitFor(() => contains(".turn-stream-tools .user-supplement", "Chronological supplement"), "live supplement missing");
    assert(await browser.evaluate(`(() => {
      const region = document.querySelector('.turn-stream-tools');
      const text = region.textContent;
      return text.indexOf('Unique thought N') < text.indexOf('tool-old') &&
        text.indexOf('tool-old') < text.indexOf('Chronological supplement');
    })()`), "live supplement order incorrect");
    events.push(thoughtEvent("response-next", "", 3), toolEvent("tool-next", 4));
    await setRound(events, "Unique thought N");
    await waitFor(() => contains(".stream-tool-row", "tool-next"), "thoughtless round tool missing");
    assert(await contains(".stream-tool-row", "tool-old"), "previous tool disappeared during work");
    assert(await contains(".stream-thought-text", "Unique thought N"), "thoughtless round lost prior thought");
    assert(await contains(".turn-stream-tools .user-supplement", "Chronological supplement"), "supplement disappeared during work");
    for (const theme of ["dark", "light"]) {
      assert(await browser.evaluate(`(() => {
        document.documentElement.dataset.theme = ${JSON.stringify(theme)};
        const bubble = getComputedStyle(document.querySelector('.turn-stream-tools .user-supplement'));
        const user = getComputedStyle(document.querySelector('.turn-user-content'));
        return bubble.backgroundColor === user.backgroundColor && bubble.color === user.color &&
          bubble.backgroundColor !== 'rgba(0, 0, 0, 0)' && parseFloat(bubble.borderTopLeftRadius) >= 12 && parseFloat(bubble.paddingLeft) > 0;
      })()`), `${theme}: supplement must use the user's colored bubble`);
    }

    assert(await browser.evaluate(`!document.querySelector('.turn-assistant-frame')`), "working process was prematurely archived");
    events.push(thoughtEvent("thought-new", "Unique thought NEW", 5), toolEvent("tool-new", 6));
    await setRound(events, "Unique thought NEW");
    await waitFor(() => contains(".stream-thought-text", "Unique thought NEW"), "new thought missing");
    assert(await browser.evaluate(`document.querySelectorAll(".stream-thought-text").length === 2`), "earlier thought disappeared");
    assert(await contains(".stream-tool-row", "tool-next"), "older round tool disappeared");
    await setRound(events, "Unique thought NEW", false);
    assert(await browser.evaluate(`!document.querySelector('.stream-working-trailer')`), "terminal turn retained working trailer");
    const workExpanded = () => browser.evaluate(`document.querySelector('button.work-title-chip')?.getAttribute('aria-expanded')`);
    for (const streamMode of [false, true]) {
      await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", ${JSON.stringify(String(streamMode))}); localStorage.setItem("timem-web-stream-archive-v1", ${JSON.stringify(String(streamMode))});`);
      for (const terminal of ["finished", "interrupted"]) {
        const base = host.getSession();
        const workingSession = { ...base, state: "working", active_turn_id: "turn-1",
          turns: base.turns.map(t => ({ ...t, state: "working", final_answer: null, completion: null })) };
        host.setSession(workingSession);
        await browser.call("Page.reload", { ignoreCache: true });
        if (streamMode) assert(await browser.evaluate(`!document.querySelector('.turn-assistant-frame')`), "working frame should not appear");
        else await waitFor(async () => (await workExpanded()) === "true", "working panel default changed");
        const completedSession = { ...workingSession, state: "ready", active_turn_id: null,
          workers: [worker("ready")], turns: workingSession.turns.map(t => ({ ...t,
            state: terminal, final_answer: terminal === "finished" ? "Completed answer" : null,
          })) };
        host.setSession(completedSession);
        host.send({ type: "hello", snapshot: makeSnapshot(completedSession) });
        await waitFor(async () => (await workExpanded()) === "false", `${streamMode}/${terminal}: did not auto-collapse`);
        await browser.call("Page.reload", { ignoreCache: true });
        await waitFor(async () => (await workExpanded()) === "false", `${streamMode}/${terminal}: reload expanded historical work`);
        await waitFor(() => contains(".work-tool-count", "(+3 tools)"), "historical collapsed count must include all calls");
        await browser.evaluate(`document.querySelector('button.work-title-chip').click()`);
        await waitFor(async () => (await workExpanded()) === "true", "historical manual expansion failed");
        // 展开态就是流式呈现本身：没有第二套分组卡片，也没有外框。
        for (const theme of ["dark", "light"]) {
          assert(await browser.evaluate(`(() => {
            document.documentElement.dataset.theme = ${JSON.stringify(theme)};
            const panel = document.querySelector('.turn-work-panel');
            const runs = [...document.querySelectorAll('.turn-work-panel .stream-tool-run')];
            const summaries = [...document.querySelectorAll('.turn-work-panel .stream-tool-row')];
            window.__workProbe = { panel: !!panel, runs: runs.length, summaries: summaries.length,
              focus: document.activeElement?.className ?? null,
              panelBorder: panel ? getComputedStyle(panel).borderTopWidth : null,
              panelBg: panel ? getComputedStyle(panel).backgroundColor : null,
              panelRadius: panel ? getComputedStyle(panel).borderTopLeftRadius : null };
            if (!panel || !runs.length || !summaries.length) return false;
            summaries[0].focus();
            summaries[0].classList.add('probe-focus');
            const style = getComputedStyle(panel);
            return style.borderTopWidth === '0px' && style.backgroundColor === 'rgba(0, 0, 0, 0)' &&
              parseFloat(style.borderTopLeftRadius) === 0 &&
              summaries.every(node => !getComputedStyle(node).boxShadow.includes('inset'));
          })()`), `${theme}: expanded work must reuse the stream rows inside an unboxed panel ${JSON.stringify(await browser.evaluate(`window.__workProbe ?? null`))}`);
        }

      }
    }
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "true"); localStorage.setItem("timem-web-stream-archive-v1", "true")`);
    const interimSession = { ...host.getSession(), state: "working", active_turn_id: "turn-1", turns: [{
      ...turn("turn-1"), events: [thoughtEvent("prior", "Prior thought archived", 1)] ,
      preview: { attempt: 3, revision: 1, response: null },
    }] };
    host.setSession(interimSession);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains(".turn-stream-tools", "Prior thought archived"), "prior thought disappeared");
    for (const status of ["completed", "failed", "timeout", "cancelled", "cancelled_by_user", "running", "background_running"]) {
      for (const name of ["run_bash", "readfile"]) {
        const event = toolEvent(name, 6, name);
        event.payload.payload.status = status;
        host.setSession({ ...interimSession, turns: [{ ...turn("turn-1"), events: [event] }] });
        await browser.call("Page.reload", { ignoreCache: true });
        await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-row')`), "action row missing");
        assert(await browser.evaluate(`!!document.querySelector('.stream-tool-dot') === ${status === "running" || status === "background_running"}`), `${name}/${status}: execution dot must match running state`);
        if (status === "running" || status === "background_running") {
          assert(await browser.evaluate(`document.querySelector('.stream-tool-dot').getAnimations().length === 0`), `${name}/${status}: running dot must stay static without pulsing`);
        }
        if (status === "running" || status === "background_running") {
          assert(await browser.evaluate(`!document.querySelector('.tool-failure-icon') && !!document.querySelector('.stream-tool-status-slot[aria-label]')`), "running state must be represented only by the accessible dot slot");
        }
      }
    }
    // The star names the model worker; the wrench names local work. When both
    // are active, the model is primary: a background job does not suppress a
    // genuine waiting_model projection or an actively streaming response.
    // Local-only work still gets the wrench.
    const waitingProjection = {
      revision: 1,
      projection: {
        state: "active",
        token: { session_id: "session-1", turn_id: "core-turn-1", epoch: 1 },
        stop_requested: false,
        input_admission: "open",
        activity: { kind: "waiting_model", round: 2 },
      },
    };
    const backgroundEvent = toolEvent("background-waiting", 7, "run_bash", "tail -f /tmp/demo.log");
    Object.assign(backgroundEvent.payload.payload, {
      event: "finish",
      status: "background_running",
      pid: 4242,
    });

    const localOnlySession = makeSession({
      turns: [{ ...turn("turn-1"), events: [backgroundEvent] }],
    });
    host.setSession(localOnlySession);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('tool-active') &&
        !!document.querySelector('.stream-working-wrench') &&
        !document.querySelector('.stream-working-star');
    })()`), "local-only background work must show the wrench when the model is not working");
    assert(await browser.evaluate(`document.querySelector('.stream-working-trailer')?.getAttribute('title') === '本地工作中'`), "local-only work must label the trailer as local work");
    assert(await browser.evaluate(`!!document.querySelector('.stream-tool-background')`), "background tool badge missing in phase fixture");
    assert(await browser.evaluate(`(() => {
      const calls = document.querySelector('.stream-working-calls');
      return !!calls && calls.textContent.startsWith('AI') && !calls.textContent.includes('✦');
    })()`), "the model request count must not reuse the status star");

    const settledIntermediateEvent = toolEvent("settled-intermediate", 7, "run_bash", "date +%s");
    Object.assign(settledIntermediateEvent.payload.payload, {
      event: "execution_start",
      status: "running",
    });
    const settledIntermediateSession = makeSession({
      turns: [{
        ...turn("turn-1"),
        events: [settledIntermediateEvent],
        preview: {
          attempt: 1,
          revision: 1,
          chat: [],
          response: { attempt: 1, revision: 1, text: "settled preview must not duplicate", status: "intermediate" },
        },
      }],
    });
    host.setSession(settledIntermediateSession);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('tool-active') &&
        !!document.querySelector('.stream-working-wrench') &&
        !document.querySelector('.stream-working-star') &&
        !document.querySelector('.response-preview');
    })()`), "settled intermediate preview with foreground work must show local phase without duplicate preview");
    assert(await browser.evaluate(`document.querySelector('.stream-working-trailer')?.getAttribute('title') === '本地工作中'`), "settled intermediate foreground work must label local work");

    const waitingWithBackground = makeSession({
      turns: [{ ...turn("turn-1"), events: [backgroundEvent] }],
      turn_projection: waitingProjection,
    });
    host.setSession(waitingWithBackground);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('model-waiting') &&
        !!document.querySelector('.stream-working-star') &&
        !document.querySelector('.stream-working-wrench');
    })()`), "a genuine model wait must stay primary while a background tool runs");
    assert(await browser.evaluate(`document.querySelector('.stream-working-trailer')?.getAttribute('title') === '模型正在工作'`), "model wait must label the trailer as model work");

    const waitingOnly = makeSession({ turn_projection: waitingProjection });
    host.setSession(waitingOnly);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('model-waiting') &&
        !!document.querySelector('.stream-working-star') &&
        !document.querySelector('.stream-working-wrench');
    })()`), "a waiting_model projection without local work must show the model star");
    assert(await browser.evaluate(`document.querySelector('.stream-working-trailer')?.getAttribute('title') === '模型正在工作'`), "model wait must label the trailer as model work");

    const streamingSession = makeSession({
      turns: [{
        ...turn("turn-1"),
        events: [backgroundEvent],
        preview: {
          attempt: 1,
          revision: 1,
          chat: [],
          response: { attempt: 1, revision: 1, text: "streaming while local tool runs", status: "streaming" },
        },
      }],
      turn_projection: waitingProjection,
    });
    host.setSession(streamingSession);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`(() => {
      const trailer = document.querySelector('.stream-working-trailer');
      return !!trailer && trailer.classList.contains('model-waiting') &&
        !!document.querySelector('.stream-working-star') &&
        !document.querySelector('.stream-working-wrench') &&
        !!document.querySelector('.response-preview');
    })()`), "active model streaming must show the star even with a running background tool");
    assert(await browser.evaluate(`(() => {
      const calls = document.querySelector('.stream-working-calls');
      return !!calls && calls.textContent.startsWith('AI') && !calls.textContent.includes('✦');
    })()`), "streaming model request count must not reuse the status star");

    const next = { ...interimSession, turns: interimSession.turns.map(t => ({ ...t, preview: null,
      events: [...t.events, thoughtEvent("after", "Next thought focus", 5), toolEvent("run_bash", 6)] })) };
    host.setSession(next);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains(".stream-thought-text", "Next thought focus"), "next thought not focused");
    const finishedInterim = { ...next, state: "ready", active_turn_id: null, turns: next.turns.map(t => ({ ...t, state: "finished", final_answer: "Final after interim" })) };
    host.setSession(finishedInterim);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains(".turn-final-delivery", "Final after interim"), "finished history lost final answer");
    host.setSession(next);
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains(".stream-thought-text", "Next thought focus"), "active fixture not restored");
    assert(await browser.evaluate(`(() => {
      const style = getComputedStyle(document.querySelector('.stream-tool-command'));
      return style.fontFamily.includes('IBM Plex Mono') && Math.abs(parseFloat(style.fontSize) - 12) < .01;
    })()`), "stream command must use IBM Plex Mono at the half-pixel-increased size");
    for (const size of ["12px", "16px"]) {
      assert(await browser.evaluate(`(() => {
        document.documentElement.style.setProperty('--content-size', ${JSON.stringify(size)});
        const reference = document.createElement('section');
        reference.className = 'turn-final-delivery';
        reference.innerHTML = '<div class="message-content"><div class="markdown-body"><p>Reference</p></div></div>';
        document.querySelector('.turn-answer-delivery').append(reference);
        const actual = getComputedStyle(document.querySelector('.stream-thought-text .markdown-body p'));
        const expected = getComputedStyle(reference.querySelector('p'));
        const equal = ['fontFamily', 'fontSize', 'fontWeight', 'lineHeight'].every(key => actual[key] === expected[key]);
        reference.remove();
        return equal;
      })()`), `stream/final typography differs at ${size}`);
    }
    assert(await browser.evaluate(`(() => {
      const text = document.querySelector('.turn-stream-tools > .stream-thought-text');
      const row = document.querySelector('.stream-tool-row');
      return text && row && getComputedStyle(text).marginBottom === '0px' && getComputedStyle(row).paddingTop === '2px' && getComputedStyle(row).paddingBottom === '2px';
    })()`), "live text/tool spacing stacks paragraph margin or oversized row padding");
    const longThought = Array.from({length: 60}, (_, i) => `Paragraph ${i} remains stable.\n\n`).join("");
    const longEvents = [thoughtEvent("long", longThought, 1), toolEvent("adjacent-a", 3), toolEvent("adjacent-b", 4), thoughtEvent("after-adjacent", "Following AI reply", 100)];
    await setRound(longEvents, longThought);
    await waitFor(() => contains(".stream-tool-run-toggle", "x2"), "adjacent completed tools not merged");
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 2`), "completed group not folded");
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-merged-item.merged')`), "merged calls cannot expand");
    await browser.evaluate(`document.querySelector('.stream-tool-toggle').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-fold.expanded')`), "completed output cannot expand");
    await browser.evaluate(`window.stableThought = document.querySelector('.stream-thought-text'); window.stableTop = window.stableThought.getBoundingClientRect().top; true;`);
    const baseLong = host.getSession();
    const nextLong = {...baseLong, turns: baseLong.turns.map(t => ({...t, events: [...longEvents, thoughtEvent("long-next", "Next round stays below", 5)]}))};
    host.setSession(nextLong); host.send({type:"hello", snapshot:makeSnapshot(nextLong)});
    await waitFor(() => contains(".stream-thought-text", "Next round stays below"), "next round missing");
    assert(await browser.evaluate(`window.stableThought === document.querySelector('.stream-thought-text')`), "next round remounted old text");
    await browser.evaluate(`localStorage.setItem("timem-web-stream-archive-v1", "true")`);
    for (const terminal of ["finished", "interrupted"]) {
      await setRound(longEvents, longThought);
      const current = host.getSession();
      const done = {...current, state:"ready", active_turn_id:null, turns:current.turns.map(t => ({...t, state:terminal, final_answer:terminal === "finished" ? "Final settled answer" : null}))};
      host.setSession(done); host.send({type:"hello", snapshot:makeSnapshot(done)});
      await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-continuous-process.archiving')`), "terminal transition did not start");
      assert(await browser.evaluate(`document.querySelector('.stream-continuous-process').getAnimations().length > 0`), "terminal height animation missing");
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-continuous-process') && !!document.querySelector('.collapsed-work')`), "process not archived after transition");
      assert(await browser.evaluate(`!document.querySelector('.stream-working-trailer')`), "terminal trailer still visible");
    }
    // Simulate a late size notification after the synchronous reduced-motion
    // archive. Final-answer position must not depend on that notification.
    const resizeControl = await browser.call("Page.addScriptToEvaluateOnNewDocument", {source: `
      const NativeResizeObserver = window.ResizeObserver;
      window.ResizeObserver = class extends NativeResizeObserver {
        constructor(callback) {
          super((entries, observer) => {
            if (entries.some(entry => entry.target.matches('.turn-interaction'))) {
              setTimeout(() => callback(entries, observer), 500);
            } else callback(entries, observer);
          });
        }
      };
    `});
    // A tall process must not leave stale scroll space after final-answer handoff.
    for (const reducedMotion of [false, true]) {
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: reducedMotion ? "reduce" : "no-preference" }] });
    for (const streamMode of [true, false]) {
      await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", ${JSON.stringify(String(streamMode))}); localStorage.setItem("timem-web-stream-archive-v1", ${JSON.stringify(String(streamMode))})`);
      const manyTools = Array.from({length: 80}, (_, i) => toolEvent(`handoff-tool-${i}`, 3 + i));
      await setRound([thoughtEvent("handoff-thought", longThought, 1), ...manyTools], longThought);
      await browser.evaluate(`document.querySelector('.chat-scroll').scrollTop = document.querySelector('.chat-scroll').scrollHeight`);
      const current = host.getSession();
      const finalText = Array.from({length: 8}, (_, i) => `## Final section ${i}\n\n${"Final answer reading text. ".repeat(20)}\n\n`).join("");
      const done = {...current, state:"ready", active_turn_id:null, turns:current.turns.map(t => ({...t, state:"finished", final_answer:finalText}))};
      // Non-stream work collapse must repair the portaled outline even when
      // no display frames arrive. Keep the same 300ms geometry deadline.
      if (!streamMode) await browser.evaluate(`
        window.acceptanceRequestAnimationFrame = window.requestAnimationFrame;
        window.requestAnimationFrame = () => 0;
      `);
      host.setSession(done); host.send({type:"hello", snapshot:makeSnapshot(done)});
      await waitFor(() => browser.evaluate(`!!document.querySelector('.turn-final-delivery') && !document.querySelector('.stream-continuous-process')`), "large process did not archive");
      await sleep(300);
      const geometry = await browser.evaluate(`(() => {
        const viewport = document.querySelector('.chat-scroll');
        const answer = document.querySelector('.turn-final-delivery').getBoundingClientRect();
        const view = viewport.getBoundingClientRect();
        return { visible: answer.bottom > view.top && answer.top < view.bottom, trailing: viewport.scrollHeight - (answer.bottom - view.top + viewport.scrollTop), top: viewport.scrollTop,
          answer: {top:answer.top,bottom:answer.bottom,height:answer.height}, viewport: {top:view.top,bottom:view.bottom,height:viewport.clientHeight,scrollHeight:viewport.scrollHeight},
          outlines: [...viewport.querySelectorAll('.final-answer-outline')].map(e => ({className:e.className,style:e.getAttribute('style'),top:e.getBoundingClientRect().top,height:e.getBoundingClientRect().height})),
          animations: document.getAnimations().map(a => ({state:a.playState,time:a.currentTime,target:a.effect?.target?.className})) };
      })()`);
      assert(geometry.visible && geometry.trailing < 150, `stream=${streamMode} reducedMotion=${reducedMotion}: archive left blank viewport/stale scroll space: ${JSON.stringify(geometry)}`);
      if (!streamMode) await browser.evaluate(`
        window.requestAnimationFrame = window.acceptanceRequestAnimationFrame;
        delete window.acceptanceRequestAnimationFrame;
      `);
    }
    }
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] } );
    await browser.call("Page.removeScriptToEvaluateOnNewDocument", {identifier:resizeControl.identifier});
    console.log("PASS Chrome large-tool handoff: final answer visible without stale scroll space in both UI and motion modes");
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "true")`);
    // Visual interaction contracts, beyond node identity.
    await setRound(longEvents, longThought);
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 2`), "initial merged run missing");
    assert(await browser.evaluate(`document.querySelector('.stream-tool-count').textContent === 'x2' && !document.querySelector('.stream-tool-count.incremented')`), "initial snapshot must hide zero failures without animating");
    await browser.evaluate(`window.countToggle = document.querySelector('.stream-tool-run-toggle'); window.countRows = [...document.querySelectorAll('.stream-tool-row')]; window.countNode = document.querySelector('.stream-tool-count'); window.countAnimations = 0; document.addEventListener('animationstart', e => { if(e.animationName === 'stream-tool-count-increment') window.countAnimations++; });`);
    // CSS zoom exercises layout scaling, not native browser chrome zoom. DPR is
    // varied independently so physical pixel density cannot drive CSS spacing.
    const responsiveOriginal = await browser.evaluate(`({root:document.documentElement.style.fontSize, content:document.documentElement.style.getPropertyValue('--content-size'), zoom:document.body.style.zoom})`);
    let responsiveCases = 0;
    for (const width of [390, 768, 1440]) {
      for (const font of [12, 16, 24, 40]) {
        for (const zoom of [1, 1.5, 2]) {
          const dpr = width === 390 ? 3 : width === 768 ? 2 : 1;
          await browser.call("Emulation.setDeviceMetricsOverride", {width, height:1000, deviceScaleFactor:dpr, mobile:false});
          const result = await browser.evaluate(`(() => {
            document.documentElement.style.fontSize = '16px';
            document.documentElement.style.setProperty('--content-size', '${font}px');
            document.body.style.zoom = '${zoom}';
            const tools = document.querySelector('.turn-stream-tools');
            const style = getComputedStyle(tools);
            const toggle = tools.querySelector('.stream-tool-run-toggle');
            const rect = toggle.getBoundingClientRect();
            return {gap:parseFloat(style.rowGap), margin:parseFloat(style.marginBottom), width:document.documentElement.scrollWidth, viewport:innerWidth, toggleWidth:rect.width, toggleHeight:rect.height, label:tools.querySelector('.stream-tool-count').textContent};
          })()`);
          const expected = Math.min(4, Math.max(2, font * .125));
          assert(Math.abs(result.gap - expected) < .1 && Math.abs(result.margin - expected) < .1, `relative spacing ${width}/${font}/${zoom}: ${JSON.stringify(result)}`);
          assert(result.width <= result.viewport + 1 && result.toggleWidth > 0 && result.toggleHeight > 0 && result.label === 'x2', `responsive overflow/control ${width}/${font}/${zoom}: ${JSON.stringify(result)}`);
          responsiveCases++;
        }
      }
    }
    // Base-font scaling and lower clamp bound, independently of reading size.
    assert(await browser.evaluate(`(() => {
      document.documentElement.style.fontSize = '20px';
      document.documentElement.style.setProperty('--content-size', '8px');
      return parseFloat(getComputedStyle(document.querySelector('.turn-stream-tools')).rowGap) === 2.5;
    })()`), "spacing lower bound must follow root font");
    assert(await browser.evaluate(`(() => {
      document.documentElement.style.setProperty('--content-size', '100px');
      const style = getComputedStyle(document.querySelector('.turn-stream-tools'));
      return parseFloat(style.rowGap) === 5 && parseFloat(style.marginBottom) === 5;
    })()`), "spacing upper bound must follow root font");
    await browser.evaluate(`document.documentElement.style.fontSize = ${JSON.stringify(responsiveOriginal.root)}; document.documentElement.style.setProperty('--content-size', ${JSON.stringify(responsiveOriginal.content)}); document.body.style.zoom = ${JSON.stringify(responsiveOriginal.zoom)}; true`);
    await browser.call("Emulation.clearDeviceMetricsOverride");
    console.log(`PASS Chrome responsive count layout: ${responsiveCases} viewport/font/CSS-zoom combinations, DPR 1/2/3 and root-font clamp`);
    const visualBase = host.getSession();
    const moreCalls = {...visualBase, turns: visualBase.turns.map(t => ({...t, events:[...longEvents, toolEvent("adjacent-c", 5)]}))};
    host.setSession(moreCalls); host.send({type:"hello", snapshot:makeSnapshot(moreCalls)});
    await waitFor(() => contains(".stream-tool-run-toggle", "x3"), "new completion missing");
    assert(await browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 3`), "new completion reopened merged history");
    await waitFor(() => browser.evaluate(`window.countAnimations === 1`), "increment animation did not start");
    assert(await browser.evaluate(`window.countToggle === document.querySelector('.stream-tool-run-toggle') && window.countNode !== document.querySelector('.stream-tool-count') && window.countRows.every((row, i) => row === document.querySelectorAll('.stream-tool-row')[i])`), "count increment remounted toggle or tool rows");
    assert(await browser.evaluate(`document.querySelector('.stream-tool-count').textContent === 'x3' && getComputedStyle(document.querySelector('.stream-tool-count')).animationDuration === '0.36s'`), "count label or animation duration incorrect");
    await waitForSubtreeIdle(browser, ".stream-tool-count", "count animation did not settle before replay");
    await browser.evaluate(`window.countNode = document.querySelector('.stream-tool-count'); true`);
    host.send({type:"hello", snapshot:makeSnapshot(moreCalls)});
    await waitForSubtreeIdle(browser, ".stream-tool-count", "replayed count animation did not settle");
    assert(await browser.evaluate(`window.countAnimations === 1 && window.countNode === document.querySelector('.stream-tool-count') && document.querySelector('.stream-tool-count').getAnimations().length === 0`), "duplicate snapshot replayed animation or animation never settled");

    // Real browser hot path: repeated increments, bounded layout/CPU, stable DOM.
    await browser.call("Performance.enable");
    const countMetrics = async () => Object.fromEntries((await browser.call("Performance.getMetrics")).metrics.map(m => [m.name, m.value]));
    const countConnectionsBefore = host.getConnectionCount();
    const countBefore = await countMetrics();
    const growingEvents = [...longEvents, toolEvent("adjacent-c", 5)];
    for (let i = 4; i <= 23; i++) {
      growingEvents.push(toolEvent(`increment-${i}`, i + 2));
      const next = {...visualBase, turns: visualBase.turns.map(t => ({...t, events:[...growingEvents]}))};
      host.setSession(next); host.send({type:"hello", snapshot:makeSnapshot(next)});
      await waitFor(() => browser.evaluate(`document.querySelector('.stream-tool-count')?.textContent === 'x${i}' && window.countAnimations === ${i - 2}`), `increment ${i} did not animate exactly once`);
    }
    await waitForSubtreeIdle(browser, ".stream-tool-count", "count animation did not settle before metrics");
    const countAfter = await countMetrics();
    assert(host.getConnectionCount() === countConnectionsBefore,
      `count updates reconnected instead of updating live: ${countConnectionsBefore} -> ${host.getConnectionCount()}`);
    const countCost = Object.fromEntries(["TaskDuration", "ScriptDuration", "LayoutDuration", "RecalcStyleDuration", "DevToolsCommandDuration", "LayoutCount", "RecalcStyleCount"].map(k => [k, countAfter[k] - countBefore[k]]));
    assert(countCost.TaskDuration < 4, `count main-thread budget exceeded: ${JSON.stringify(countCost)}`);
    assert(countCost.LayoutCount < 500, `count layout budget exceeded: ${JSON.stringify(countCost)}`);
    assert(await browser.evaluate(`window.countToggle === document.querySelector('.stream-tool-run-toggle') && window.countRows.every((row, i) => row === document.querySelectorAll('.stream-tool-row')[i]) && document.querySelectorAll('.stream-tool-count').length === 1 && document.querySelectorAll('.stream-tool-merged-item.merged').length === 23 && document.querySelector('.stream-tool-count').getAnimations().length === 0`), "burst leaked count nodes, remounted rows, or reopened archive");
    console.log("PASS Chrome count increment performance", JSON.stringify(countCost));
    await browser.call("Emulation.setEmulatedMedia", {features:[{name:"prefers-reduced-motion", value:"reduce"}]});
    growingEvents.push(toolEvent("reduced-count", 30));
    const reducedCalls = {...visualBase, turns: visualBase.turns.map(t => ({...t, events:[...growingEvents]}))};
    host.setSession(reducedCalls); host.send({type:"hello", snapshot:makeSnapshot(reducedCalls)});
    await waitFor(() => browser.evaluate(`document.querySelector('.stream-tool-count')?.textContent === 'x24'`), "reduced motion lost count update");
    assert(await browser.evaluate(`getComputedStyle(document.querySelector('.stream-tool-count')).animationName === 'none' && window.countAnimations === 21`), "reduced motion animated count");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] });
    // Restoring motion may start the existing CSS animation; isolate that media
    // transition from the subsequent Host-update animation under test.
    await waitForSubtreeIdle(browser, ".stream-tool-count", "media-transition animation did not settle");
    const beforeBatchAnimations = await browser.evaluate(`window.countAnimations`);
    // One Host snapshot may finish several calls; animate once, including failures.
    const batchFailure = toolEvent("batch-failure", 31);
    batchFailure.payload.payload.status = "failed";
    growingEvents.push(batchFailure, toolEvent("batch-success", 32));
    const batchCalls = {...visualBase, turns: visualBase.turns.map(t => ({...t, events:[...growingEvents]}))};
    host.setSession(batchCalls); host.send({type:"hello", snapshot:makeSnapshot(batchCalls)});
    await waitFor(() => browser.evaluate(`document.querySelector('.stream-tool-count')?.textContent === 'x26' && window.countAnimations === ${beforeBatchAnimations + 1}`), "batched completion must animate once with exact mixed counts");
    await waitForSubtreeIdle(browser, ".stream-tool-count", "batch count animation did not settle");
    host.send({type:"hello", snapshot:makeSnapshot(batchCalls)});
    await waitForSubtreeIdle(browser, ".stream-tool-count", "batch replay animation did not settle");
    assert(await browser.evaluate(`window.countAnimations === ${beforeBatchAnimations + 1} && window.countToggle === document.querySelector('.stream-tool-run-toggle') && document.querySelectorAll('.stream-tool-merged-item.merged').length === 26 && document.querySelector('.stream-tool-count').getAnimations().length === 0`), "mixed batch replay animated, remounted toggle, or reopened history");
    assert(await browser.evaluate(`(async () => {
      await document.fonts.load('300 12px "IBM Plex Mono"');
      const node = document.querySelector('.stream-tool-count');
      if (!node) return false;
      const style = getComputedStyle(node);
      const contentSize = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--content-size'));
      return [...document.fonts].some(font => font.family.includes('IBM Plex Mono') && font.status === 'loaded')
        && style.fontFamily.includes('IBM Plex Mono') && style.fontWeight === '300'
        // 用户反馈：折叠徽章的字要更小一点（.85 → .78），仍随聊天字号缩放。
        && Math.abs(parseFloat(style.fontSize) - contentSize * .78) < .1;
    })()`), "tool count must load local IBM Plex Mono 300 and scale with chat text");
    assert(await browser.evaluate(`(() => {
      const root = document.documentElement;
      const keys = ['userFont', 'agentFont', 'userChineseFont', 'agentChineseFont', 'userBold', 'agentBold'];
      const previous = keys.map(key => root.dataset[key]);
      try {
        for (const font of ['sans', 'serif', 'mono']) {
          for (const chinese of ['heiti', 'kaiti', 'songti']) {
            root.dataset.userFont = root.dataset.agentFont = font;
            root.dataset.userChineseFont = root.dataset.agentChineseFont = chinese;
            root.dataset.userBold = root.dataset.agentBold = 'true';
            for (const node of document.querySelectorAll('.stream-tool-count')) {
              const style = getComputedStyle(node);
              if (!style.fontFamily.startsWith('"IBM Plex Mono"') || style.fontWeight !== '300') return false;
            }
          }
        }
        return document.querySelectorAll('.stream-tool-count').length > 0;
      } finally {
        keys.forEach((key, index) => {
          if (previous[index] === undefined) delete root.dataset[key];
          else root.dataset[key] = previous[index];
        });
      }
    })()`), "chat font and bold preferences must not override the tool count font");
    console.log("PASS Chrome count feedback: exact labels, repeat increments, duplicate suppression, stable nodes, reduced motion");
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click(); document.querySelector('.stream-tool-toggle').click();`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-fold.expanded')`), "output did not open");
    await browser.evaluate(`(() => { const range = document.createRange(); range.selectNodeContents(document.querySelector('.stream-tool-command')); const selection = getSelection(); selection.removeAllRanges(); selection.addRange(range); document.dispatchEvent(new Event('selectionchange')); })()`);
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
    assert(await browser.evaluate(`!document.querySelector('.stream-tool-merged-item.merged') && !getSelection().isCollapsed`), "merging disrupted text selection");
    await browser.evaluate(`getSelection().removeAllRanges(); document.dispatchEvent(new Event('selectionchange'));`);
    const failed = toolEvent("failed-call", 3); failed.payload.payload.status = "failed";
    await setRound([thoughtEvent("error-thought", "Failure details", 1), failed], "Failure details");
    assert(await browser.evaluate(`!document.querySelector('.stream-tool-fold.expanded')`), "failure must preserve closed default");
    await browser.evaluate(`document.querySelector('.stream-tool-toggle').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-fold.expanded')`), "failure details cannot expand");
    await browser.evaluate(`document.querySelector('.stream-tool-toggle').click()`);
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-fold.expanded')`), "failed tool collapse control ineffective");
    await setRound([thoughtEvent("mixed-thought", "Mixed results", 1), toolEvent("success-call", 2.75), failed, thoughtEvent("mixed-reply", "Failure explanation", 4)], "Mixed results");
    await waitFor(() => contains(".stream-tool-run-toggle", "x2"), "mixed result counts missing");
    assert(await browser.evaluate(`(() => {
      const item = document.querySelector('.stream-tool-merged-item.merged');
      if (!item) return false;
      return item.getBoundingClientRect().height < 1 && getComputedStyle(item).opacity === '0';
    })()`), "retired tools must fold away completely with no visible summary bar");
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 2`), "failed call not merged with adjacent success");
    assert(await browser.evaluate(`(() => {
      const toggle = document.querySelector('.stream-tool-run-toggle');
      const spans = [...toggle.querySelectorAll('span')];
      const hasLabel = spans.some(span => span.textContent === '工具');
      return hasLabel && spans.every(span => getComputedStyle(span).fontWeight === (span.classList.contains('stream-tool-count') ? '300' : '400'));
    })()`), "tools label must retain normal weight while counts use light weight");
    assert(await browser.evaluate(`(() => {
      const toggle = document.querySelector('.stream-tool-run-toggle');
      const sign = toggle.querySelector('.stream-tool-run-sign');
      const contentSize = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--content-size'));
      const font = parseFloat(getComputedStyle(toggle).fontSize);
      return getComputedStyle(sign).backgroundColor === 'rgba(0, 0, 0, 0)' && Math.abs(font - contentSize * .78) < .1;
    })()`), "badge must use the smaller type size with the +/- merged into the pill background");
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
    await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-merged-item.merged')`), "merged failure rows cannot reopen");
    for (const width of [390, 768]) {
      await browser.call("Emulation.setDeviceMetricsOverride", {width, height:844, deviceScaleFactor:1, mobile:false});
      assert(await browser.evaluate(`document.documentElement.scrollWidth <= window.innerWidth + 1`), `horizontal overflow at ${width}px`);
    }
    await browser.call("Emulation.clearDeviceMetricsOverride");
    assert(await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').getAttribute('aria-expanded') === 'true' && !!document.querySelector('.stream-tool-run-toggle .stream-tool-run-sign svg.lucide-minus')`), "expanded tools must display minus");
    await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
    assert(await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').getAttribute('aria-expanded') === 'false' && !!document.querySelector('.stream-tool-run-toggle .stream-tool-run-sign svg.lucide-plus')`), "collapsed tools must display plus");
    await browser.evaluate(`localStorage.setItem("timem-web-tool-result-status-v1", "false"); window.dispatchEvent(new StorageEvent("storage", {key:"timem-web-tool-result-status-v1"}));`);
    // Collapsed groups now show a bare xN count (no result verdicts).
    await waitFor(() => contains(".stream-tool-run-toggle", "x2"), "neutral folded count missing");
    assert(await browser.evaluate(`document.querySelectorAll('.stream-tool-status').length===0 && document.querySelectorAll('.tool-failure-icon .lucide-circle-x').length===1`), "row identity icons changed when aggregate result labels were hidden");
    await browser.evaluate(`localStorage.setItem("timem-web-tool-result-status-v1", "true"); window.dispatchEvent(new StorageEvent("storage", {key:"timem-web-tool-result-status-v1"}));`);
    // Result preference updates mounted row status; the collapsed toggle
    // stays a bare xN count under the new collapsed-state contract.
    await waitFor(() => contains(".stream-tool-run-toggle", "x2"), "result preference did not update mounted rows");
    assert(await browser.evaluate(`document.querySelectorAll('.stream-tool-status').length===0 && document.querySelectorAll('.tool-failure-icon .lucide-circle-x').length===1`), "result preference introduced a redundant row verdict");
    // Archive sub-setting: default off keeps the interim conversation expanded.
    {
      await browser.evaluate(`localStorage.removeItem("timem-web-stream-archive-v1"); localStorage.setItem("timem-web-stream-ui-mode-v1", "true")`);
      const subEvents = [thoughtEvent("archive-sub-thought", "Archive sub-setting thought", 1), toolEvent("archive-sub-tool", 2)];
      await setRound(subEvents, "Archive sub-setting preview");
      await waitFor(() => contains(".stream-tool-row", "archive-sub-tool"), "archive sub-setting tool row missing");
      const currentSub = host.getSession();
      const subDone = {...currentSub, state: "ready", active_turn_id: null, workers: [worker("ready")], turns: currentSub.turns.map(t => ({...t, state: "finished", final_answer: "Archive sub-setting final"}))};
      host.setSession(subDone); host.send({type: "hello", snapshot: makeSnapshot(subDone)});
      await waitFor(() => contains(".turn-final-delivery", "Archive sub-setting final"), "archive default lost final");
      await sleep(600);
      assert(await browser.evaluate(`!!document.querySelector('.stream-continuous-process') && !document.querySelector('.stream-continuous-process.archiving') && !document.querySelector('.turn-assistant-frame.collapsed-work')`), "default archive=off collapsed the interim conversation");
      await browser.call("Page.reload", {ignoreCache: true});
      await waitFor(() => contains(".stream-thought-text", "Archive sub-setting thought"), "reload with archive off lost interim content");
      assert(await browser.evaluate(`!!document.querySelector('.stream-continuous-process') && !document.querySelector('.stream-continuous-process.archiving')`), "reload re-collapsed interim conversation despite archive off");
      // Settings: sub-switch nests under the enabled parent and defaults off.
      await browser.evaluate(`document.querySelector('.sidebar-settings-button').click()`);
      await waitFor(() => browser.evaluate(`!!document.querySelector('.settings-center')`), "settings center missing");
      await browser.evaluate(`[...document.querySelectorAll('.settings-center-nav button')].find(b => b.textContent.includes('聊天界面') || b.textContent.includes('Chat Interface')).click()`);
      await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-archive-subsetting')`), "archive sub-setting not rendered under enabled parent");
      const subSwitch = `document.querySelector('.stream-archive-subsetting button[role="switch"]')`;
      assert(await browser.evaluate(`${subSwitch}.getAttribute('aria-checked') === 'false'`), "archive sub-setting default is not off");
      // Live toggle on archives the completed turn.
      await browser.evaluate(`${subSwitch}.click()`);
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-continuous-process') && !!document.querySelector('.turn-assistant-frame.collapsed-work')`), "live archive-on did not collapse the completed turn");
      // Parent off hides the sub-setting; re-enabling keeps the explicit choice.
      const streamCardSwitch = `(() => { const card = [...document.querySelectorAll('.settings-group.system-feature-card')].find(c => c.textContent.includes('即时显示回答') || c.textContent.includes('Show answers as they arrive')); return card ? card.querySelector(':scope > .settings-group-heading > button[role="switch"]') : null; })()`;
      await browser.evaluate(`${streamCardSwitch}.click()`);
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-archive-subsetting')`), "sub-setting still visible with parent off");
      await browser.evaluate(`${streamCardSwitch}.click()`);
      await waitFor(() => browser.evaluate(`document.querySelector('.stream-archive-subsetting button[role="switch"]')?.getAttribute('aria-checked') === 'true'`), "sub-setting choice did not persist");
      await browser.evaluate(`document.querySelector('button[aria-label="关闭设置"]').click()`);
      // Restore the archive-on default for any later assertions and clean the round.
      await browser.evaluate(`localStorage.setItem("timem-web-stream-archive-v1", "true")`);
      console.log("PASS Chrome archive sub-setting: default expanded, nested settings switch, live toggle, reload consistency");
    }
    // --- 用户反馈：diff 优先于结果预览、点缩略框只展开 diff、多文件才编号 ---
    {
      const editEntry = (path, diff, op = "modified") => ({
        path, op, diff, added_lines: 2, removed_lines: 1, truncated: false, skip_reason: null,
      });
      const editAction = (status) => ({
        action: "run_bash", action_id: "edit-call", status,
        input: { cmd: "sed -i s/a/b/ src/one.rs src/two.rs" },
        code: "sed -i s/a/b/ src/one.rs src/two.rs",
        tool_output_preview: "edited one.rs\nedited two.rs\n2 files changed",
        edits: [
          editEntry("src/one.rs", "--- a/src/one.rs\n+++ b/src/one.rs\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n"),
          editEntry("src/two.rs", "--- a/src/two.rs\n+++ b/src/two.rs\n@@ -0,0 +1,2 @@\n+alpha\n+beta\n", "created"),
        ],
      });
      const editEvent = (status, time, id = "edit-call") => ({
        event_id: id, source: "core_topic", created_at_ms: time,
        payload: { session_id: "session-1", state: { name: "running" }, topic: { name: "core.action", attributes: {} }, payload: { ...editAction(status), action_id: id } },
      });
      // Direct neighbours and cards separated by folded tools must have the
      // same breathing room. Measure the visible borders, not the wrappers.
      const spacedEdits = [
        editEvent("completed", 3, "first-edit"),
        toolEvent("read-a", 4), toolEvent("read-b", 5),
        editEvent("completed", 6, "second-edit"), editEvent("completed", 7, "third-edit"),
        thoughtEvent("after-edits", "Edits complete", 8),
      ];
      const editGaps = () => browser.evaluate(`(() => {
        const cards = [...document.querySelectorAll('.stream-tool-row:has(.file-edits-panel)')]
          .map(row => row.getBoundingClientRect());
        return cards.slice(1).map((rect, i) => rect.top - cards[i].bottom);
      })()`);
      const evenlySpaced = gaps => gaps.length === 2 && gaps.every(gap => Math.abs(gap - 12) < 1);
      for (const [stream, width] of [[false, 390], [true, 1440]]) {
        await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
        await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "${stream}")`);
        await setRound(spacedEdits, "");
        await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length === 2 && document.querySelectorAll('.stream-tool-row .file-edits-panel').length === 3`), "mixed edit group missing");
        const gaps = await editGaps();
        assert(evenlySpaced(gaps),
          `inconsistent edit card spacing at ${width}px (folded, direct): ${JSON.stringify(gaps)}`);
        await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
        await waitFor(() => browser.evaluate(`(() => {
          const items = [...document.querySelectorAll('.stream-tool-merged-item')];
          return items.length === 5 && items[1].offsetHeight > 0 && items[2].offsetHeight > 0 &&
            items.every(item => !item.getAnimations().length) && getComputedStyle(items[3]).marginTop === '0px';
        })()`), "reopened tools must not leave an extra card gap");
        await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
        await waitFor(async () => evenlySpaced(await editGaps()), "edit spacing lost on refold");
      }
      await browser.call("Emulation.clearDeviceMetricsOverride");
      console.log("PASS Chrome adjacent edit cards: equal spacing across folded tools, reopen and refold");
      await setRound([thoughtEvent("edit-thought", "Edit thought", 1), editEvent("running", 2)], "Editing files");
      await waitFor(() => browser.evaluate(`!!document.querySelector('.file-edit-section')`), "edit panel missing while running");
      const runningPreview = await browser.evaluate(`({
        preview: !!document.querySelector('.stream-tool-result-preview'),
        edits: !!document.querySelector('.file-edit-section'),
      })`);
      // 用户反馈：有 diff 框就不默认展开结果预览，diff 优先。
      assert(runningPreview.edits && !runningPreview.preview, `edit rows must show the diff instead of the result preview: ${JSON.stringify(runningPreview)}`);
      const editBase = host.getSession();
      const editDone = {...editBase, turns: editBase.turns.map(t => ({...t, events: [thoughtEvent("edit-thought", "Edit thought", 1), editEvent("completed", 3)]}))};
      host.setSession(editDone); host.send({type: "hello", snapshot: makeSnapshot(editDone)});
      await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-edits-chip[role="button"]')`), "diff chip is not its own control");
      assert(await browser.evaluate(`document.querySelectorAll('.file-edit-section').length === 2 && document.querySelectorAll('.file-edit-index').length === 2`), "multi-file panel must number its sections");
      // 用户反馈：工作过程中展开文件修改展示框（默认开）——工具行已折叠，diff 仍打开。
      assert(await browser.evaluate(`document.querySelectorAll('.file-edit-diff').length === 2`), "diff sections must stay expanded while the turn is working");
      for (const theme of ["dark", "light"]) {
        assert(await browser.evaluate(`(() => {
          document.documentElement.dataset.theme = "${theme}";
          const range = getComputedStyle(document.querySelector('.file-edit-row-hunk'));
          const meta = getComputedStyle(document.querySelector('.file-edit-row-meta'));
          return range.backgroundColor === 'rgba(0, 0, 0, 0)' &&
            range.color === meta.color && range.fontWeight === meta.fontWeight;
        })()`), `${theme}: diff ranges should look like plain file metadata without a highlight`);
      }
      await browser.evaluate(`localStorage.setItem("timem-web-file-edits-during-work-v1", "false")`);
      await browser.call("Page.reload", {ignoreCache: true});
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.file-edit-section').length === 2`), "diff sections missing after switching the setting off");
      assert(await browser.evaluate(`document.querySelectorAll('.file-edit-diff').length === 0`), "switching the work expansion off must fold the diff sections");
      await browser.evaluate(`localStorage.removeItem("timem-web-file-edits-during-work-v1")`);
      assert(await browser.evaluate(`!document.querySelector('.stream-tool-result-preview, .stream-tool-head .lucide-eye')`), "completed edit row must initially show only the diff without a result icon");
      await browser.evaluate(`document.querySelector('.stream-tool-head').click()`);
      await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-command-shell')`), "row head must still expand the command view");
      assert(await browser.evaluate(`document.querySelector('.stream-tool-result-preview-body')?.textContent.includes('2 files changed')`), "manual edit row disclosure should also show the result");
      await browser.evaluate(`document.querySelector('.stream-tool-edits-chip').click()`);
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-command-shell, .stream-tool-result-preview')`), "diff chip click must return to the diff view");
      assert(await browser.evaluate(`!!document.querySelector('.stream-tool-fold.expanded') && document.querySelectorAll('.file-edit-section').length === 2`), "diff chip click collapsed the fold or hid the diff");
      const singleAction = {...editAction("completed"), action_id: "edit-single", edits: [editEntry("src/solo.rs", "--- a/src/solo.rs\n+++ b/src/solo.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n")]};
      const singleEvent = { event_id: "edit-single", source: "core_topic", created_at_ms: 4,
        payload: { session_id: "session-1", state: { name: "running" }, topic: { name: "core.action", attributes: {} }, payload: singleAction } };
      const singleBase = host.getSession();
      const singleDone = {...singleBase, turns: singleBase.turns.map(t => ({...t, events: [thoughtEvent("edit-thought", "Edit thought", 1), singleEvent]}))};
      host.setSession(singleDone); host.send({type: "hello", snapshot: makeSnapshot(singleDone)});
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.file-edit-section').length === 1`), "single-file panel missing");
      assert(await browser.evaluate(`document.querySelectorAll('.file-edit-index').length === 0`), "single-file panel must not print a file ordinal");
      // 复现与量化：工具结果预览收起（A 完成后被 B 的 execution_start 收纳）时页面怎么动。
      {
        await browser.call("Emulation.setDeviceMetricsOverride", {width: 900, height: 520, deviceScaleFactor: 1, mobile: false});
        const preview = Array.from({length: 16}, (_, i) => `line-${i}`).join("\n");
        const phase = (id, event, status, time) => {
          const body = {action: "run_bash", action_id: id, event, status, input: {cmd: `echo ${id}`}};
          if (event === "finish") body.tool_output_preview = preview;
          return {event_id: `${id}-${event}`, source: "core_topic", created_at_ms: time,
            payload: {session_id: "session-1", state: {name: "running"}, topic: {name: "core.action", attributes: {}}, payload: body}};
        };
        const thought = thoughtEvent("swing-thought", "Swing thought", 1);
        const runningA = [thought, phase("swing-a", "start", "running", 2), phase("swing-a", "execution_start", "running", 3)];
        const finishedA = [...runningA, phase("swing-a", "finish", "completed", 4)];
        const startB = phase("swing-b", "execution_start", "running", 6);
        const measure = `(() => {
          const viewport = document.querySelector('.chat-scroll');
          const run = document.querySelector('.stream-tool-run');
          const row = document.querySelector('.stream-tool-row');
          const round = (value) => Math.round(value * 10) / 10;
          return {scrollTop: Math.round(viewport.scrollTop),
            maxScroll: Math.round(viewport.scrollHeight - viewport.clientHeight),
            rowTop: round(row.getBoundingClientRect().top),
            runBottom: round(run.getBoundingClientRect().bottom),
            runHeight: round(run.getBoundingClientRect().height),
            previewHeight: round(document.querySelector('.stream-tool-result-preview')?.getBoundingClientRect().height ?? 0)};
        })()`;
        const counts = `({previews: document.querySelectorAll('.stream-tool-result-preview').length,
          rows: document.querySelectorAll('.stream-tool-row').length,
          heads: document.querySelectorAll('.stream-tool-head').length,
          runHeight: Math.round(document.querySelector('.stream-tool-run').getBoundingClientRect().height)})`;
        // 自动预览默认关；仍可用同一工具行展开、收起并重开结果。
        await setRound(finishedA, "");
        await sleep(300);
        assert(await browser.evaluate(`!document.querySelector('.stream-tool-result-preview')`),
          "work preview must stay off by default");
        assert(await browser.evaluate(`!document.querySelector('.stream-tool-head .lucide-eye')`), "no trailing preview icon");
        for (let attempt = 0; attempt < 2; attempt++) {
          await browser.evaluate(`document.querySelector('.stream-tool-head').click()`);
          await waitFor(() => browser.evaluate(`document.querySelector('.stream-tool-result-preview-body')?.textContent === ${JSON.stringify(preview)}`), "row must show the command result");
          await browser.evaluate(`document.querySelector('.stream-tool-result-preview-collapse').click()`);
          await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-result-preview') && document.querySelector('.stream-tool-head').getAttribute('aria-expanded') === 'false'`), "result collapse must restore the compact row");
        }
        await browser.evaluate(`localStorage.setItem("timem-web-tool-preview-during-work-v1", "true"); window.dispatchEvent(new StorageEvent("storage", {key:"timem-web-tool-preview-during-work-v1"}));`);
        console.log("PASS Chrome work preview setting: manual row disclosure and reopen with automatic previews off");
        const probes = {};
        for (const mode of ["following", "reading"]) {
          await setRound(finishedA, "");
          await waitFor(() => browser.evaluate(`!!document.querySelector('.stream-tool-result-preview-body')`), `${mode}: finished preview missing`);
          // 限高后靠内部滚动：预览要停在最新几行，而不是最早几行。
          const tail = await browser.evaluate(`(() => { const b = document.querySelector('.stream-tool-result-preview-body');
            return {scrollTop: Math.round(b.scrollTop), gap: Math.round(b.scrollHeight - b.scrollTop - b.clientHeight)}; })()`);
          assert(tail.scrollTop > 0 && tail.gap <= 2,
            `${mode}: capped preview must stick to the newest line ${JSON.stringify(tail)}`);
          await browser.evaluate(`(() => { const v = document.querySelector('.chat-scroll');
            v.scrollTop = ${mode === "following" ? "v.scrollHeight" : "Math.max(0, v.scrollHeight - v.clientHeight - 220)"};
            v.dispatchEvent(new Event('scroll')); })()`);
          await sleep(120);
          probes[`${mode}Before`] = await browser.evaluate(measure);
          const base = host.getSession();
          const turns = base.turns.map(t => ({...t, events: [...runningA, phase("swing-a", "finish", "completed", 4), startB]}));
          const next = {...base, turns};
          host.setSession(next); host.send({type: "hello", snapshot: makeSnapshot(next)});
          // 收纳必须连续：逐帧采样组高，任何一帧都不许跳掉大半高度。
          // 逐帧记录组高与 scrollTop：跟随状态只允许单向向上（scrollTop 不减）。
          probes[`${mode}Track`] = await browser.evaluate(`new Promise(resolve => {
            const run = document.querySelector('.stream-tool-run');
            const viewport = document.querySelector('.chat-scroll');
            const frames = []; let remaining = 16;
            const sample = () => {
              frames.push({ height: Math.round(run.getBoundingClientRect().height * 10) / 10,
                top: Math.round(viewport.scrollTop * 10) / 10 });
              if (--remaining) requestAnimationFrame(sample); else resolve(frames);
            }; requestAnimationFrame(sample);
          })`);
          await sleep(400);
          probes[`${mode}After`] = await browser.evaluate(measure);
          probes[`${mode}Counts`] = await browser.evaluate(counts);
          // handoff 的真正效果：上一行连同结果预览一起收成单行，运行中的行保留。
          assert(probes[`${mode}Counts`].previews === 0 && probes[`${mode}Counts`].rows === 2,
            `${mode}: handoff did not absorb the finished preview ${JSON.stringify(probes)}`);
          assert(probes[`${mode}Counts`].runHeight < 40,
            `${mode}: absorbed run must stay one line tall ${JSON.stringify(probes)}`);
          // 限高 4 行：预览块只剩 head + 4 行（约 100px），不再是 240px 级的一大块。
          const before = probes[`${mode}Before`];
          assert(before.previewHeight > 70 && before.previewHeight < 140,
            `${mode}: result preview must stay about four lines ${JSON.stringify(probes)}`);
          // 平滑性由 0.22s transition 机制断言保证；逐帧采样在无 GPU 慢 runner 上
          // 帧间隔失控（首帧即动画中后段、单步可跳 124px），吸收高度回收量改为
          // 折叠前后的稳态差。
          assert(probes[`${mode}Before`].runHeight - probes[`${mode}After`].runHeight > 40,
            `${mode}: the transition must reclaim the absorbed height ${JSON.stringify(probes)}`);
          // 用户反馈：收拢时页面还在上下抖动，要尽量单向向上——跟随状态里 scrollTop
          // 只许增大（内容只往上走），任何回退都会读成一次跳动。
          const tops = probes[`${mode}Track`].map(frame => frame.top);
          const backsteps = tops.slice(1).map((top, index) => +(tops[index] - top).toFixed(1)).filter(step => step > 0.5);
          assert(mode !== "following" || backsteps.length === 0,
            `following: scroll must never step backwards during absorption ${JSON.stringify({tops, backsteps, mode})}`);
        }
        // 量化的证据：预览限高后，交接只撤掉几行，而不是整块 240px。
        console.log("PASS Chrome tool handoff sizing", JSON.stringify(probes));
        await browser.evaluate(`localStorage.removeItem("timem-web-tool-preview-during-work-v1")`);
        await browser.call("Emulation.clearDeviceMetricsOverride");
      }
      // 用户反馈：工具执行中的中间卡片默认最多展开 6 个文件；最后的 diff 总结卡
      // 一次最多 24 个。两处都用同一面板，由 listLimit 决定。
      const editFiles = (count) => Array.from({ length: count }, (_, index) => editEntry(
        `src/gen-${index}.rs`, `--- a/src/gen-${index}.rs\n+++ b/src/gen-${index}.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n`));
      const toolManyAction = { ...editAction("completed"), action_id: "edit-many", edits: editFiles(16) };
      const toolManyEvent = { event_id: "edit-many", source: "core_topic", created_at_ms: 5,
        payload: { session_id: "session-1", state: { name: "running" }, topic: { name: "core.action", attributes: {} }, payload: toolManyAction } };
      const toolBase = host.getSession();
      const toolSession = { ...toolBase, turns: toolBase.turns.map(t => ({ ...t, state: "working",
        events: [thoughtEvent("edit-thought", "Edit thought", 1), toolManyEvent] })) };
      host.setSession(toolSession); host.send({ type: "hello", snapshot: makeSnapshot(toolSession) });
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-row .file-edit-section').length === 6`),
        "running command diff list is not capped at 6 rows");
      const toolFold = await browser.evaluate(`(() => { const button = document.querySelector('.stream-tool-row .file-edits-more');
        return { rows: document.querySelectorAll('.stream-tool-row .file-edit-section').length,
          text: button ? button.textContent : null,
          expanded: button ? button.getAttribute('aria-expanded') : null }; })()`);
      assert(toolFold.rows === 6 && toolFold.expanded === "false" && String(toolFold.text).includes("展开其余 10 个文件"),
        `running command fold state wrong: ${JSON.stringify(toolFold)}`);
      await browser.evaluate(`document.querySelector('.stream-tool-row .file-edits-more').click()`);
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-row .file-edit-section').length === 16`),
        "running command fold control did not expand all 16 files");
      await browser.evaluate(`document.querySelector('.stream-tool-row .file-edits-more').click()`);
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-row .file-edit-section').length === 6`),
        "running command fold control did not collapse back to 6 rows");
      // 用户反馈：折叠起来的工具行里文件胶囊有时不靠右——折叠状态不渲染命令预览，
      // 没有 flex:1 的元素撑开行尾。行尾信息必须自己靠右。
      if (await browser.evaluate(`document.querySelector('.stream-tool-head')?.getAttribute('aria-expanded') === 'true'`)) {
        await browser.evaluate(`document.querySelector('.stream-tool-head').click()`);
        await waitFor(() => browser.evaluate(`!document.querySelector('.stream-tool-command-preview')`),
          "collapsing the tool row did not hide its command preview");
      }
      const headAlign = await browser.evaluate(`(() => {
        const head = document.querySelector('.stream-tool-head');
        const last = head.lastElementChild;
        const box = head.getBoundingClientRect();
        const pad = parseFloat(getComputedStyle(head).paddingRight) || 0;
        return { preview: !!head.querySelector('.stream-tool-command-preview'),
          rightGap: Math.round((box.right - pad - last.getBoundingClientRect().right) * 10) / 10,
          width: Math.round(box.width), last: last.className };
      })()`);
      assert(!headAlign.preview, `folded tool row still renders a command preview: ${JSON.stringify(headAlign)}`);
      assert(Math.abs(headAlign.rightGap) <= 6,
        `folded tool row trailing pill is not right aligned: ${JSON.stringify(headAlign)}`);

      // 最后的 diff 总结卡：30 个文件按 24 的一屏折叠。
      const turnFiles = editFiles(30);
      const summaryBase = host.getSession();
      const summarySession = { ...summaryBase, state: "ready", turns: [{
        ...summaryBase.turns[0], state: "ready", final_answer: null, completion: null,
        events: [thoughtEvent("edit-thought", "Edit thought", 1), toolEvent("edit-many", 2)],
        file_changes: { edits: turnFiles, overflow_count: 0 },
      }] };
      host.setSession(summarySession);
      await browser.call("Page.reload", { ignoreCache: true });
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.turn-edits-summary .file-edit-section').length === 24`),
        "turn summary diff list is not capped at 24 rows");
      const summaryFold = await browser.evaluate(`(() => { const panel = document.querySelector('.turn-edits-summary .file-edits-panel');
        const button = document.querySelector('.turn-edits-summary .file-edits-more');
        return { rows: document.querySelectorAll('.turn-edits-summary .file-edit-section').length,
          text: button ? button.textContent : null,
          expanded: button ? button.getAttribute('aria-expanded') : null,
          tag: button ? button.tagName : null,
          last: panel ? panel.lastElementChild === button : false }; })()`);
      assert(summaryFold.rows === 24 && summaryFold.tag === "BUTTON" && summaryFold.expanded === "false" && summaryFold.last,
        `turn summary fold state wrong: ${JSON.stringify(summaryFold)}`);
      assert(String(summaryFold.text).includes("展开其余 6 个文件"),
        `turn summary fold label misses the hidden count: ${summaryFold.text}`);
      const moreStyle = await browser.evaluate(`(() => { const button = document.querySelector('.turn-edits-summary .file-edits-more');
        if (!button) return null; const style = getComputedStyle(button);
        return { fontSize: style.fontSize, border: style.borderTopWidth }; })()`);
      assert(moreStyle && moreStyle.fontSize === "11px" && moreStyle.border === "0px",
        `fold control is not a small quiet button: ${JSON.stringify(moreStyle)}`);
      await browser.evaluate(`document.querySelector('.turn-edits-summary .file-edits-more').click()`);
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.turn-edits-summary .file-edit-section').length === 30`),
        "turn summary fold control did not expand the full file list");
      assert(await browser.evaluate(`(() => { const button = document.querySelector('.turn-edits-summary .file-edits-more');
        return !!button && button.getAttribute('aria-expanded') === 'true' && button.textContent === '收起'; })()`),
        "expanded turn summary did not offer collapsing on the same control");
      await browser.evaluate(`document.querySelector('.turn-edits-summary .file-edits-more').click()`);
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.turn-edits-summary .file-edit-section').length === 24`),
        "turn summary fold control did not collapse back to 24 rows");
      assert(await browser.evaluate(`document.querySelector('.turn-edits-summary .file-edits-more').getAttribute('aria-expanded') === 'false'`),
        "re-collapsed turn summary kept the expanded flag");
      // 清理构造出来的轮次变更，后面的用例仍按原会话继续。
      const cleanedTurns = host.getSession().turns.map(turnItem => { const rest = { ...turnItem }; delete rest.file_changes; return rest; });
      const cleanedSession = { ...host.getSession(), turns: cleanedTurns };
      host.setSession(cleanedSession);
      host.send({ type: "hello", snapshot: makeSnapshot(cleanedSession) });
      await waitFor(() => browser.evaluate(`!document.querySelector('.turn-edits-summary')`),
        "diff summary stayed after the fold check");
      console.log("PASS Chrome diff card fold: 6 rows for a running command, 24 for the turn summary, both expand and collapse back, folded pill stays right aligned");
      console.log("PASS Chrome edit evidence: diff priority over result preview, chip opens the diff, ordinal only for multiple files, frameless diff card, handoff absorbs one row");
    }
    // 用户反馈：工作时聊天区屏幕往下掉。滚动条拖动、辅助技术上滚不经过
    // wheel/touch/key；旧逻辑在 72px 贴底邻域内仍保持跟随，下一条流式内容就把
    // 视口拉回底部。这里用几何分类补上脱钩，并同时验证邻域外仍保持脱钩。
    {
      const tall = Array.from({ length: 90 }, (_, i) =>
        thoughtEvent(`scroll-probe-${i}`, `SCROLL_PROBE_${i} ${"x".repeat(40)}`, i + 1));
      const base = makeSession({ turns: [{ ...turn("turn-1"), events: tall }] });
      host.setSession(base);
      await browser.call("Page.reload", { ignoreCache: true });
      await waitFor(() => contains("body", "SCROLL_PROBE_89"), "scroll probe snapshot missing");
      await browser.call("Emulation.setDeviceMetricsOverride", {
        width: 900, height: 520, deviceScaleFactor: 1, mobile: false,
      });
      await sleep(250);
      const measure = `(() => {
        const v = document.querySelector('.chat-scroll');
        return { scrollTop: Math.round(v.scrollTop * 10) / 10,
          scrollHeight: Math.round(v.scrollHeight * 10) / 10,
          clientHeight: v.clientHeight };
      })()`;
      const setScroll = async (top) => {
        await browser.evaluate(`(() => { const v = document.querySelector('.chat-scroll');
          v.scrollTop = ${top}; v.dispatchEvent(new Event('scroll', { bubbles: true })); })()`);
        await sleep(80);
      };
      const grow = async (label) => {
        const extra = Array.from({ length: 20 }, (_, i) =>
          thoughtEvent(`scroll-grow-${label}-${i}`, `SCROLL_GROW_${label}_${i} ${"y".repeat(80)}`, 1000 + i));
        const next = { ...host.getSession(),
          turns: host.getSession().turns.map(t => ({ ...t, events: [...t.events, ...extra] })) };
        host.setSession(next);
        host.send({ type: "hello", snapshot: makeSnapshot(next) });
        await waitFor(() => contains("body", `SCROLL_GROW_${label}_19`), `scroll growth ${label} missing`);
        await sleep(250);
        return browser.evaluate(measure);
      };
      await browser.evaluate(`(() => { const v = document.querySelector('.chat-scroll');
        v.scrollTop = v.scrollHeight; v.dispatchEvent(new Event('scroll')); })()`);
      await sleep(150);
      const bottom = await browser.evaluate(measure);
      await setScroll(Math.max(0, bottom.scrollHeight - bottom.clientHeight - 40));
      const beforeNear = await browser.evaluate(measure);
      const afterNear = await grow("near");
      assert(afterNear.scrollTop <= beforeNear.scrollTop + 8,
        `near-bottom scrollbar scroll-up was pulled down: ${JSON.stringify({ beforeNear, afterNear })}`);

      await browser.evaluate(`(() => { const v = document.querySelector('.chat-scroll');
        v.scrollTop = v.scrollHeight; v.dispatchEvent(new Event('scroll')); })()`);
      await sleep(150);
      const bottomFar = await browser.evaluate(measure);
      await setScroll(Math.max(0, bottomFar.scrollHeight - bottomFar.clientHeight - 200));
      const beforeFar = await browser.evaluate(measure);
      const afterFar = await grow("far");
      assert(afterFar.scrollTop <= beforeFar.scrollTop + 8,
        `far scrollbar scroll-up was pulled down: ${JSON.stringify({ beforeFar, afterFar })}`);
      console.log("PASS Chrome scrollbar-drag scroll-up detaches inside the near-bottom band");
    }
    await verifyTurnSummaries(browser, host);
    console.log("PASS Chrome visual interaction: stable completed groups, selection protection, failure toggle, 390/768px overflow");
    console.log("PASS Chrome continuous stream: multi-round DOM stability, completed adjacency merge/reopen, terminal animation and interruption archive");
    console.log("PASS Chrome interim continuity: deduplicated deliveries, earlier thought/answers retained, reload and typography");
    console.log("PASS Chrome work collapse: both modes, completion/interruption, reload, manual expansion");
    console.log("PASS Chrome round continuity: earlier thoughts/tools retained, no working archive, terminal trailer removed");
    console.log("PASS Chrome provisional UI: default off, midstream enable, response/chat updates, network interruption, reload snapshot, retraction");
  } catch (error) {
    // Keep the original failure. A fixture-only snapshot cannot expose user
    // data; bounded diagnostics distinguish rendering errors from reconnects.
    let timer;
    const page = await Promise.race([
      browser.evaluate(`({readyState: document.readyState, url: location.href,
        visibility: document.visibilityState, focus: document.hasFocus(),
        animations: document.querySelector('.stream-tool-fold')?.getAnimations().map(a => ({
          state: a.playState, time: a.currentTime, timeline: a.timeline?.currentTime,
          property: a.transitionProperty,
        })), text: document.body?.innerText.slice(0, 4096)})`).catch(error => ({ error: String(error) })),
      new Promise(resolve => { timer = setTimeout(() => resolve({error: "diagnostic timeout"}), 2000); }),
    ]);
    clearTimeout(timer);
    console.error("STREAM_PREVIEW_FAILURE", JSON.stringify({
      page, ...browser.diagnostics(), connections: host.getConnectionCount(),
      session: {state: host.getSession().state, turns: host.getSession().turns.map(turn => ({
        id: turn.turn_id, state: turn.state, final_answer: turn.final_answer,
      }))},
      recentCommands: host.commands.slice(-8).map(command => command.type),
    }));
    throw error;
  } finally { await browser.close(); await host.close(); }
}
await main();
