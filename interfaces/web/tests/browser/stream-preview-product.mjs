import { prepareDefaultServers, setupSkills, verifySkillReload, verifySkills } from "./skills-product.mjs";
import { hostRestored } from "./browser-startup.mjs";
import { createStartupDiagnostics, sessionButton } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from "node:fs/promises";
import { spawn } from "node:child_process";
import { networkInterfaces, tmpdir } from "node:os";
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
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

// Abortive TCP reset for the network-outage scenario: the host must observe a
// mid-stream connection failure. A graceful close can surface as a clean
// stream end, parse as an incomplete model response, and take the
// repair/retry path that masks the network-error interruption UX.
const abortNetwork = (res) => {
  const socket = res.socket;
  if (socket && typeof socket.resetAndDestroy === "function") socket.resetAndDestroy();
  else res.destroy();
};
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
    const subscribers = new Map();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method) for (const listener of subscribers.get(message.method) ?? []) listener(message.params);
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
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate,
      subscribe(method, listener) {
        if (!subscribers.has(method)) subscribers.set(method, new Set());
        subscribers.get(method).add(listener);
        return () => subscribers.get(method).delete(listener);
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

// Exercise the embedded worker and image in the actual Host CSP, not just
// the Markdown tree. A failed diagram must leave its original code readable.
async function verifyDiagram(browser) {
  const selector = ".turn-final-delivery .mermaid-diagram";
  const drawn = () => browser.evaluate(`document.querySelector('${selector} img')?.naturalWidth > 0`);
  await waitFor(drawn, "no diagram in restored answer");
  assert(await browser.evaluate(`(() => {
    const card = document.querySelector('${selector}');
    const img = card.querySelector('img');
    return img.src.startsWith('data:image/svg+xml;') && decodeURIComponent(img.src).includes('确认')
      && !card.querySelector('svg:not(.mermaid-toolbar button > svg.lucide), a, iframe') && document.querySelectorAll('${selector}').length === 2;
  })()`), "expected an isolated diagram and no activation of text fences");
  await waitFor(() => browser.evaluate(`Array.from(document.querySelectorAll('${selector}'))
    .some(card => card.getAttribute('aria-busy') === 'false' && card.querySelector('.mermaid-status')
      && card.querySelector('pre')?.textContent.includes('broken-graph'))`),
    "invalid Mermaid did not retain the source");
  const toggle = () => browser.evaluate(`document.querySelector('${selector} .mermaid-toggle').click()`);
  await toggle();
  await waitFor(() => browser.evaluate(`document.querySelector('${selector} pre')?.textContent.includes('A[确认] --> B[完成]')`), "source toggle lost code");
  await toggle();
  await waitFor(drawn, "diagram toggle lost image");
  const width = () => browser.evaluate(`document.querySelector('${selector} img').getBoundingClientRect().width`);
  const fitted = await width();
  await browser.evaluate(`document.querySelector('${selector} .mermaid-plus').click()`);
  await waitFor(async () => await width() > fitted, "restored diagram did not zoom");
  await browser.evaluate(`document.querySelector('${selector} .mermaid-fit').click()`);
  await waitFor(async () => Math.abs(await width() - fitted) < 1, "restored diagram did not refit");
  const originalTheme = await browser.evaluate(`document.documentElement.dataset.theme`);
  await browser.evaluate(`window.originalDiagram = document.querySelector('${selector} img').src;
    document.documentElement.dataset.theme = '${originalTheme === "light" ? "dark" : "light"}'`);
  await waitFor(() => browser.evaluate(`(() => {
    const img = document.querySelector('${selector} img');
    return img?.naturalWidth > 0 && img.src !== window.originalDiagram;
  })()`), "diagram did not adapt to theme change");
  await browser.evaluate(`delete window.originalDiagram; document.documentElement.dataset.theme = '${originalTheme}'`);
}

// Check actual Markdown click -> ticket -> popup. Load that URL in the
// controlled target as well so geometry and text selection can be inspected.
const CUSTOM_SYSTEM_MARKER = "Session-specific acceptance marker: {{CURRENT_PROTOCOL_LANG}}";

async function openSystemPrompt(browser) {
  await waitFor(() => browser.evaluate(`!!document.querySelector('.system-prompt-button:not(:disabled)')`), "system prompt button missing");
  await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
  await waitFor(() => browser.evaluate(`!!document.querySelector('.session-system-prompt[open] textarea:not(:disabled)')`), "system prompt did not load");
}

async function setSystemPrompt(browser, text) {
  await browser.evaluate(`(() => {
    const input = document.querySelector('.session-system-prompt textarea');
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, ${JSON.stringify(text)});
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
}

async function saveSystemPrompt(browser) {
  await waitFor(() => browser.evaluate(`!!document.querySelector('.session-system-prompt button[type=submit]:not(:disabled)')`), "system prompt save not enabled");
  await browser.evaluate(`document.querySelector('.session-system-prompt button[type=submit]').click()`);
  await waitFor(() => browser.evaluate(`document.querySelector('.session-system-prompt [role=status]')?.textContent === 'Saved'`), "Host did not confirm the system prompt save");
}

async function closeSystemPrompt(browser) {
  await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await waitFor(() => browser.evaluate(`!document.querySelector('.session-system-prompt[open]')`), "Escape did not dismiss the editor");
}

async function verifySystemPromptEditor(browser) {
  await openSystemPrompt(browser);
  assert(await browser.evaluate(`document.querySelector('.session-system-prompt textarea').value === ''`), "new system prompt was not empty");
  const useLocale = (locale) => browser.evaluate(`(() => {
    const key = 'timem-web-locale-v1';
    const oldValue = localStorage.getItem(key);
    localStorage.setItem(key, ${JSON.stringify(locale)});
    window.dispatchEvent(new StorageEvent('storage', { key, oldValue, newValue: ${JSON.stringify(locale)} }));
  })()`);
  const placeholderIs = (prefix) => browser.evaluate(`document.querySelector('.session-system-prompt textarea').placeholder.startsWith(${JSON.stringify(prefix)})`);
  await waitFor(() => placeholderIs("For example: You are an Agent that reviews the xxx code"), "English review example missing");
  await useLocale("zh");
  await waitFor(() => placeholderIs("例如：你是一个对 xxx 代码进行 Review 的 Agent"), "Chinese review example missing");
  await useLocale("en");
  await waitFor(() => placeholderIs("For example: You are an Agent that reviews the xxx code"), "English review example did not return");
  await setSystemPrompt(browser, "界".repeat(2731));
  assert(await browser.evaluate(`document.querySelector('.session-system-prompt textarea').getAttribute('aria-invalid') === 'true' && document.querySelector('.session-system-prompt button[type=submit]').disabled`), "UTF-8 limit is not enforced in the editor");
  const initialTheme = await browser.evaluate(`document.documentElement.dataset.theme`);
  await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 680, deviceScaleFactor: 1, mobile: true });
  const colors = [];
  for (const theme of ["dark", "light"]) {
    colors.push(await browser.evaluate(`(() => {
      document.documentElement.dataset.theme = '${theme}';
      const dialog = document.querySelector('.session-system-prompt');
      const bounds = dialog.getBoundingClientRect();
      return { fits: bounds.left >= 0 && bounds.right <= innerWidth && bounds.bottom <= innerHeight, background: getComputedStyle(dialog).backgroundColor };
    })()`));
  }
  assert(colors.every(theme => theme.fits) && colors[0].background !== colors[1].background, "editor did not fit in both mobile themes");
  await browser.call("Emulation.clearDeviceMetricsOverride");
  await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(initialTheme)}`);
  await setSystemPrompt(browser, CUSTOM_SYSTEM_MARKER);
  await saveSystemPrompt(browser);
  await closeSystemPrompt(browser);
  await browser.call("Page.reload", { ignoreCache: true });
  await waitFor(() => browser.evaluate(`!!${sessionButton("HTTP streaming acceptance")}`), "system prompt session missing after reload");
  await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
  await openSystemPrompt(browser);
  assert(await browser.evaluate(`document.querySelector('.session-system-prompt textarea').value === ${JSON.stringify(CUSTOM_SYSTEM_MARKER)}`), "Host did not restore the saved text after reload");
  await closeSystemPrompt(browser);
  await waitFor(() => browser.evaluate(`!!${sessionButton("Untitled 1")}`), "peer session did not appear");
  await browser.evaluate(`${sessionButton("Untitled 1")}.click()`);
  await openSystemPrompt(browser);
  assert(await browser.evaluate(`document.querySelector('.session-system-prompt textarea').value === ''`), "custom prompt leaked to the peer session");
  await closeSystemPrompt(browser);
  await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
}

async function verifyReader(browser, chatUrl) {
  const clicked = await browser.call("Runtime.evaluate", {
    expression: `document.querySelector('.turn-final-delivery .markdown-local-file-link').click()`,
    userGesture: true,
  });
  assert(!clicked.exceptionDetails, "missing local file link in restored answer");
  let popup;
  await waitFor(async () => {
    const {targetInfos} = await browser.call("Target.getTargets");
    popup = targetInfos.find(t => t.type === "page" && t.url.includes("/api/file-preview/"));
    return !!popup;
  }, "reader did not open");
  const url = new URL(popup.url);
  assert(url.hash === "#L1350" && url.searchParams.get("line") === "1350", "reader lost line location");
  assert(!url.searchParams.has("token") && !url.href.includes("reader.ts"), "reader leaked token or path");
  await browser.call("Target.closeTarget", {targetId: popup.targetId});
  await browser.call("Page.bringToFront");
  for (const [theme, width] of [["dark", 1440], ["light", 390]]) {
    url.searchParams.set("theme", theme);
    await browser.call("Emulation.setDeviceMetricsOverride", {width, height: 820, deviceScaleFactor: 1, mobile: false});
    await browser.call("Page.navigate", {url: url.href});
    await waitFor(() => browser.evaluate(`document.documentElement.dataset.theme === '${theme}' && document.querySelector(':target')?.id === 'L1350' && document.querySelector('.viewer').scrollTop > 0`), "line jump failed on " + theme);
    const info = await browser.evaluate(`(() => {
      const row = document.querySelector(':target'), view = document.querySelector('.viewer');
      const target = row.getBoundingClientRect(), bounds = view.getBoundingClientRect();
      const selection = getSelection(), range = document.createRange();
      range.setStartBefore(document.querySelector('#L1349 code'));
      range.setEndAfter(document.querySelector('#L1352 code'));
      selection.removeAllRanges(); selection.addRange(range);
      const text = selection.toString(); selection.removeAllRanges();
      const number = row.querySelector('a');
      const before = number.getBoundingClientRect().left;
      const wrapped = view.scrollWidth <= view.clientWidth + 1 && document.documentElement.scrollWidth <= innerWidth;
      document.querySelector('#wrap').click(); view.scrollLeft = 160;
      return {text, wrapped, sticky: view.scrollLeft > 0 && Math.abs(number.getBoundingClientRect().left - before) < 1,
        context: target.top > bounds.top + 40 && target.bottom < bounds.bottom,
        number: getComputedStyle(number, '::before').content,
        inks: new Set([...row.querySelectorAll('code span')].map(s => getComputedStyle(s).color)).size,
        marked: getComputedStyle(row).backgroundColor !== getComputedStyle(row.previousElementSibling).backgroundColor};
    })()`);
    assert(info.wrapped && info.sticky && info.context && info.marked && info.inks >= 3 && info.number.includes("1350"), `reader presentation: ${JSON.stringify(info)}`);
    assert(info.text === '// Start here\nconst answer: string = "<value>"; // result\n\nexport default answer;', `reader selection: ${JSON.stringify(info.text)}`);
    await browser.evaluate(`document.querySelector('#L1360 a').click()`);
    assert(await browser.evaluate(`document.querySelector(':target')?.id === 'L1360'`), "line gutter navigation failed");
  }
  console.log("PASS actual file link: restored Markdown, ticket, TypeScript, deep line anchor, wrap, gutter and clean selection on desktop/mobile");
  await browser.call("Page.navigate", {url: chatUrl});
  await waitFor(() => browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`), "chat did not return after reader check");
}

// Markdown links open a rendered document, not a raw pre block.
async function verifyMarkdown(browser) {
  // Reuse the ticket endpoint through the real UI click, then inspect the same
  // controlled target. A second popup target is unnecessary and can race the
  // first one when both are opened in quick succession.
  await waitFor(() => browser.evaluate(`!![...document.querySelectorAll('.turn-final-delivery .markdown-local-file-link')].find(a => a.dataset.localFile.endsWith('guide.md'))`), "guide.md link missing from restored answer");
  const before = new Set((await browser.call("Target.getTargets")).targetInfos.map(t => t.targetId));
  const clicked = await browser.call("Runtime.evaluate", {
    expression: `(() => {
      const a = [...document.querySelectorAll('.turn-final-delivery .markdown-local-file-link')].find(a => a.dataset.localFile.endsWith('guide.md'));
      if (!a) return 'missing';
      a.click();
      return 'ok';
    })()`,
    userGesture: true,
  });
  assert(!clicked.exceptionDetails && clicked.result?.value === "ok", "missing guide.md link");
  let popup;
  await waitFor(async () => {
    const {targetInfos} = await browser.call("Target.getTargets");
    popup = targetInfos.find(t => !before.has(t.targetId) && t.type === "page" && t.url.includes("/api/file-preview/"));
    return !!popup;
  }, "markdown reader did not open");
  const url = new URL(popup.url);
  assert(url.searchParams.get("view") !== "source", "markdown should render by default");
  await browser.call("Target.closeTarget", {targetId: popup.targetId});
  await browser.call("Page.bringToFront");
  for (const [theme, width] of [["dark", 1440], ["light", 390]]) {
    url.searchParams.set("theme", theme);
    await browser.call("Emulation.setDeviceMetricsOverride", {width, height: 820, deviceScaleFactor: 1, mobile: false});
    await browser.call("Page.navigate", {url: url.href});
    await waitFor(() => browser.evaluate(`document.querySelector('.md-body h1')?.textContent === 'Guide' && document.querySelector('.md-body table') && document.querySelector('.md-body input[type=checkbox]')`), "markdown did not render on " + theme);
    const info = await browser.evaluate(`(() => {
      const body = document.querySelector('.md-body');
      return {
        table: !!body.querySelector('table'),
        task: !!body.querySelector('input[type=checkbox]'),
        code: !!body.querySelector('pre code'),
        xss: !!window.__md_xss,
        script: !!document.querySelector('script'),
        bad: !!document.querySelector('a[href^="javascript:"]'),
        source: [...document.querySelectorAll('nav a')].some(a => /View source|查看源码/.test(a.textContent)),
        overflow: document.documentElement.scrollWidth <= innerWidth + 1,
      };
    })()`);
    assert(!info.xss && !info.script && !info.bad, `markdown safety: ${JSON.stringify(info)}`);
    assert(info.table && info.task && info.code && info.source && info.overflow, `markdown layout: ${JSON.stringify(info)}`);
    const point = await browser.evaluate(`(() => {
      const view = document.querySelector('main > .viewer');
      if (!view || view.scrollHeight <= view.clientHeight || view.scrollWidth > view.clientWidth + 1) return null;
      const r = view.getBoundingClientRect();
      return {x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2)};
    })()`);
    assert(point, `long Markdown must have a vertical scrollport without horizontal overflow (${theme})`);
    await browser.call("Input.dispatchMouseEvent", {type: "mouseWheel", ...point, deltaX: 0, deltaY: 480});
    await waitFor(() => browser.evaluate(`document.querySelector('.viewer').scrollTop > 0`), `wheel scroll (${theme})`);
    await browser.evaluate(`document.querySelector('nav a').focus()`);
    for (const type of ["keyDown", "keyUp"]) {
      await browser.call("Input.dispatchKeyEvent", {type, key: "Tab", code: "Tab", windowsVirtualKeyCode: 9});
    }
    assert(await browser.evaluate(`document.activeElement.matches('main > .viewer')`), `Markdown scrollport is keyboard reachable (${theme})`);
    for (const type of ["keyDown", "keyUp"]) {
      await browser.call("Input.dispatchKeyEvent", {type, key: "End", code: "End", windowsVirtualKeyCode: 35});
    }
    await waitFor(() => browser.evaluate(`(() => {
      const view = document.querySelector('.viewer');
      const last = document.querySelector('.md-body > :last-child');
      const rect = view.getBoundingClientRect();
      return last.textContent === 'End of guide' && last.getBoundingClientRect().bottom <= rect.bottom
        && view.scrollHeight - view.clientHeight - view.scrollTop <= 2 && document.querySelector('nav').getBoundingClientRect().top >= 0;
    })()`), `keyboard reaches end of guide with controls visible (${theme})`);
    const link = await browser.evaluate(`[...document.querySelectorAll('nav a')].find(a => /View source|查看源码/.test(a.textContent)).href`);
    await browser.call("Page.navigate", {url: link});
    await waitFor(() => browser.evaluate(`!!document.querySelector('.row code')`), "markdown source toggle failed");
  }
  console.log("PASS actual file link: long Markdown scrolls by wheel and keyboard, renders safely and switches to source");
}

const htmlPng = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAFElEQVR4nGNUyVjLgA0wYRWlkwQAuIUBRYammNwAAAAASUVORK5CYII=", "base64");
const htmlJpeg = Buffer.from("/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAAGAAgDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAb/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFAEBAAAAAAAAAAAAAAAAAAAABv/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/AJsApG3/2Q==", "base64");
const svgFixture = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 54 30"><rect width="54" height="30" fill="blue"/><circle cx="15" cy="15" r="9" fill="white"/></svg>';

async function prepareHtmlReader(mem) {
  const report = join(mem, "report");
  await mkdir(join(report, "images"), {recursive:true});
  await writeFile(join(report, "local.png"), htmlPng);
  await writeFile(join(report, "images", "child.jpg"), htmlJpeg);
  await writeFile(join(report, "images", "diagram.svg"), svgFixture);
  await writeFile(join(report, "images", "wrong.jpg"), "Not a JPEG file");
  await writeFile(join(mem, "outside.png"), htmlPng);
  await writeFile(join(report, "brief.html"), `<!doctype html><html lang="en"><head>
<title>Fixture</title><style>p { color: red; }</style><link rel="stylesheet" href="/fixture.css">
</head><body>
<h1 id="author-styles" style="color:red">Reading brief</h1><p>Useful <strong>formatting</strong>.</p>
<ul><li>First</li></ul><table><thead><tr><th>Key</th></tr></thead><tbody><tr><td>Value</td></tr></tbody></table>
<p><a href="/fixture-page">Plain label</a></p><script type="application/json">{"kind":"example"}</script>
<img alt="Same directory" src="local.png" srcset="/fixture-extra.png 2x"><img alt="Child directory" src="./images/child.jpg">
<img alt="Referenced drawing" src="images/diagram.svg">${svgFixture.replace('<svg ', '<svg aria-label="Inline drawing" ')}
<pre class="mermaid">flowchart LR
A[确认] --> B[完成]</pre><pre><code class="language-mermaid">not a diagram</code></pre>
<img alt="Missing" src="images/missing.png"><img alt="Remote" src="https://example.invalid/chart.png">
<img alt="Outside" src="../outside.png"><img alt="Wrong type" src="images/wrong.jpg">
<img alt="Provided data" src="data:image/png;base64,AA">
</body></html>`);
}

async function verifyHtmlReader(browser, chatUrl) {
  const find = fragment => `Array.from(document.querySelectorAll('.turn-final-delivery .markdown-local-file-link')).find(a => a.dataset.localFile.endsWith('report/brief.html') && a.textContent === ${JSON.stringify(fragment ? 'HTML source line' : 'HTML brief')})`;
  async function click(fragment) {
    const before = new Set((await browser.call("Target.getTargets")).targetInfos.map(t => t.targetId));
    const clicked = await browser.call("Runtime.evaluate", {
      expression: `(() => {const link = ${find(fragment)}; if (!link) return false; link.click(); return true;})()`,
      userGesture: true,
    });
    assert(!clicked.exceptionDetails && clicked.result?.value === true, `missing HTML chat link (line=${fragment})`);
    let popup;
    await waitFor(async () => {
      popup = (await browser.call("Target.getTargets")).targetInfos.find(t => !before.has(t.targetId) && t.type === "page" && t.url.includes("/api/file-preview/"));
      return !!popup;
    }, "HTML reader did not open from chat");
    const url = new URL(popup.url);
    assert(!url.searchParams.has("token") && !url.href.includes("brief.html"), "HTML reader exposed a path or credential");
    await browser.call("Target.closeTarget", {targetId: popup.targetId});
    await browser.call("Page.bringToFront");
    return url;
  }
  const readerUrl = await click(false);
  const lineUrl = await click(true);
  assert(lineUrl.hash === "#L4" && lineUrl.searchParams.get("line") === "4", "HTML line link lost its anchor");
  assert(!readerUrl.searchParams.has("line"), "ordinary HTML link unexpectedly requested source");
  // Bringing chat back to the foreground can start its upgrade-status poll.
  // Unload chat before observing the reader, without exempting any URL.
  await browser.call("Page.navigate", {url: "about:blank"});
  await waitFor(() => browser.evaluate(`location.href === 'about:blank' && document.readyState === 'complete'`), "chat did not unload before HTML reader checks");
  for (const [theme, lang, width] of [["dark", "en", 1440], ["light", "zh", 390]]) {
    readerUrl.searchParams.set("theme", theme);
    readerUrl.searchParams.set("lang", lang);
    await browser.call("Emulation.setDeviceMetricsOverride", {width, height: 820, deviceScaleFactor: 1, mobile: false});
    const network = [];
    const stopObserving = browser.subscribe("Network.requestWillBeSent", e => network.push(e.request.url));
    await browser.call("Network.enable");
    await browser.call("Network.setCacheDisabled", {cacheDisabled:true});
    await browser.call("Page.navigate", {url: readerUrl.href});
    const loaded = `document.readyState === 'complete' && document.documentElement.dataset.theme === '${theme}' && !!document.querySelector('.html-body')`;
    await waitFor(() => browser.evaluate(loaded), `HTML reading did not load (${theme})`);
    const evidence = await browser.evaluate(`(() => {
      const body = document.querySelector('.html-body');
      return { heading: body.querySelector('h1')?.textContent, table: body.querySelector('td')?.textContent,
        bold: body.querySelector('strong')?.textContent, item: body.querySelector('li')?.textContent,
        label: body.textContent.includes('Plain label'), fallback: body.querySelector('pre code')?.textContent,
        active: !!body.querySelector('a, form, frame, iframe, script, style, link, object, embed, svg, [srcset], [style], [id]'),
        images: [...body.querySelectorAll('img')].map(img=>[img.alt, img.naturalWidth, img.getAttribute('src')?.slice(0, 30) ?? null]),
        chinese: decodeURIComponent(body.querySelector('img[alt=Mermaid]')?.src ?? '').includes('确认')
          && decodeURIComponent(body.querySelector('img[alt=Mermaid]')?.src ?? '').includes('完成'),
        overflow: document.documentElement.scrollWidth > innerWidth + 1,
        resources: performance.getEntriesByType('resource').map(e => e.name),
        download: document.querySelector('header .download')?.getAttribute('href'),
        source: document.querySelector('nav a')?.href };
    })()`);
    stopObserving();
    const csp = (await fetch(readerUrl)).headers.get("content-security-policy");
    assert(csp?.includes("default-src 'none'") && csp.includes("img-src data:") && !csp.includes("img-src 'self'"), "HTML CSP did not isolate image sources");
    assert(evidence.heading === "Reading brief" && evidence.table === "Value" && evidence.bold === "formatting" && evidence.item === "First" && evidence.label && !evidence.active && !evidence.overflow, `HTML structure: ${JSON.stringify(evidence)}`);
    const good = ['Same directory', 'Child directory', 'Referenced drawing', 'Inline drawing', 'Mermaid'];
    assert(good.every(alt => evidence.images.some(img => img[0] === alt && img[1] > 0 && img[2]?.startsWith('data:image/'))) && evidence.chinese && evidence.fallback === "not a diagram", `HTML image decoding/fallback: ${JSON.stringify(evidence)}`);
    const omitted = ['Missing', 'Remote', 'Outside', 'Wrong type', 'Provided data'];
    assert(omitted.every(alt => evidence.images.some(img => img[0] === alt && img[1] === 0 && img[2] === null)), `HTML image alt fallback: ${JSON.stringify(evidence)}`);
    assert(network.filter(url => !url.startsWith("data:")).every(url => url === readerUrl.href)
      && network.includes(readerUrl.href) && evidence.resources.every(url => url.startsWith("data:")),
      `HTML reader made document subrequests: ${JSON.stringify({network,resources:evidence.resources})}`);
    assert(evidence.download === '?download=true', 'HTML reader lost download');
    assert(new URL(evidence.source).searchParams.get('theme') === theme && new URL(evidence.source).searchParams.get('lang') === lang, 'HTML source link lost view settings');
    await browser.evaluate(`document.querySelector('nav a').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.row code') && !document.querySelector('.html-body')`), `HTML source did not open (${theme})`);
    const back = await browser.evaluate(`document.querySelector('nav a').href`);
    assert(new URL(back).searchParams.get('view') === 'rendered' && new URL(back).searchParams.get('lang') === lang, 'HTML source lost reading toggle');
  }
  await browser.call("Page.navigate", {url: lineUrl.href});
  await waitFor(() => browser.evaluate(`document.querySelector(':target')?.id === 'L4' && !document.querySelector('.html-body')`), 'HTML line click did not open the source row');
  const download = new URL("?download=true", readerUrl);
  const payload = await fetch(download);
  assert(payload.ok && payload.headers.get('content-disposition')?.startsWith('attachment;') && (await payload.text()).includes('<h1 id="author-styles"'), 'HTML download did not preserve original source as attachment');
  await browser.call("Page.navigate", {url: chatUrl});
  await waitFor(() => browser.evaluate(`!!document.querySelector('.turn-final-delivery .markdown-local-file-link')`), 'chat did not return after HTML checks');
  console.log('PASS actual chat click -> HTML ticket: static structure, PNG/JPEG, two SVG inputs, Chinese Mermaid, source/line/download, light/dark, no document network');
}

async function main() {
  // Match the Host's canonical Skill preview paths (macOS /var -> /private/var).
  const mem = await mkdtemp(join(await realpath(tmpdir()), "timem-stream-product-"));
  // Every byte selector below must address this fixture, not an incidental
  // repository file. Keep enough ASCII bytes for the inclusive 199 endpoint.
  const readFixture = "stream readfile acceptance fixture\n".repeat(8);
  assert(Buffer.byteLength(readFixture) > 199, "readfile fixture too short");
  await writeFile(join(mem, "Cargo.toml"), readFixture);
  const scenario = process.env.STREAM_PREVIEW_SCENARIO ?? "normal";
  const protocol = process.env.STREAM_PREVIEW_PROTOCOL ?? "xml";
  const promptFixture = scenario === "normal" && protocol === "xml" && process.env.STREAM_UI_MODE !== "false";
  const port = process.env.TIMEM_STREAM_TEST_PORT ?? "18987";
  // Optional remote-style smoke: run only in a network namespace with a
  // documentation address on loopback and no external interface or route.
  const remote = process.env.TIMEM_HTML_READER_REMOTE === "1";
  const origin = `http://${remote ? "192.0.2.20" : "127.0.0.1"}:${port}`;
  const readerFixture = protocol === "native" && process.env.STREAM_UI_MODE !== "false" && scenario === "normal";
  assert(!remote || readerFixture, "remote-style mode is for the HTML reader scenario");
  if (remote) {
    const interfaces = networkInterfaces();
    assert(Object.keys(interfaces).every(name => name === "lo")
      && interfaces.lo?.some(address => address.address === "192.0.2.20"),
      "remote-style smoke requires an isolated network namespace with 192.0.2.20 on lo");
  }
  let svgId, chartId, draftId;
  const selfFixture = scenario === "timem-aboutme" && protocol === "native";
  const diagramFixture = scenario === "diagram" && protocol === "native";
  const svgDraft = (color) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 240"><rect width="480" height="240" fill="#ffffff"/><circle cx="100" cy="100" r="50" fill="${color}"/><text x="200" y="110" font-size="20" fill="#123456">Sensor position</text>${" ".repeat(120)}</svg>`;
  const chart = "flowchart LR\nA[确认] --> B[完成]";
  let summary = readerFixture ? [
    "HTTP final", "[reader.ts:1350](reader.ts#L1350) and [guide.md](guide.md)",
    "[HTML brief](report/brief.html) and [HTML source line](report/brief.html#L4)",
    "```mermaid\nflowchart LR\nA[确认] --> B[完成]\n```",
    "```mermaid\nbroken-graph\n```", "```text\nflowchart LR\nA --> B\n```",
  ].join("\n\n") : "HTTP final";
  if (readerFixture) {
    await prepareDefaultServers(mem);
    await prepareHtmlReader(mem);
    const lines = Array.from({length: 1520}, (_, i) => `const value${i + 1}: number = ${i + 1};`);
    lines[1348] = "// Start here";
    lines[1349] = 'const answer: string = "<value>"; // result';
    lines[1350] = "";
    lines[1351] = "export default answer;";
    lines[1352] = "// " + "wide".repeat(100);
    await writeFile(join(mem, "reader.ts"), lines.join("\r\n"));
    await writeFile(join(mem, "guide.md"), [
      "# Guide", "", "Hello **world**.", "",
      "- [x] done", "- [ ] todo", "",
      "| A | B |", "|---|---|", "| 1 | 2 |", "",
      "```rust", "fn main() { println!(\"hi\"); }", "```", "",
      "<script>window.__md_xss = true</script>", "",
      "[bad](javascript:alert(1)) [ok](https://example.com)", "",
      ...Array.from({length: 100}, (_, i) => `Paragraph ${i + 1} of the long guide.\n`),
      "End of guide",
    ].join("\n"));
  }
  const responses = process.env.STREAM_API_PROTOCOL === "openai-responses";
  const streamMode = process.env.STREAM_UI_MODE !== "false";
  assert(["xml", "json", "native"].includes(protocol), "unsupported preview protocol");
  assert(["normal", "invalid", "network", "stop", "supplement", "interaction", "tools", "diagram", "timem-aboutme"].includes(scenario), "unsupported preview scenario");
  assert(protocol === "xml" || scenario === "normal" || diagramFixture || selfFixture, "non-XML scenarios currently support normal only");
  let release;
  let releaseFinal;
  let releaseAnswer;
  let appendStreaming;
  let requests = 0;
  const modelInputs = [];
  const model = createServer(async (req, res) => {
    if (req.url === "/releases/latest") { res.writeHead(404).end(); return; }
    let body = ""; for await (const chunk of req) body += chunk; modelInputs.push(body);
    if (body.includes("timem_capability_probe")) {
      res.writeHead(200, {"Content-Type":"application/json"});
      res.end(JSON.stringify({choices:[{message:{content:"probe unsupported"}}]})); return;
    }
    assert(JSON.parse(body).stream === true, "streaming request must not require TIMEM_STREAM environment configuration");
    requests++;
    res.writeHead(200, {"Content-Type":"text/event-stream"});
    // The interaction scenario deliberately leaves the fixture silent while
    // the browser reveals a 180-paragraph backlog client-side. On slow runners
    // that reveal can outlast the model inactivity timeout (120s), so the
    // client retries and the fixture's second response ends the turn before
    // CONTINUED_AFTER_COPY is ever written. SSE comments are ignored by the
    // stream decoder but reset the transport progress timer.
    const keepalive = scenario === "interaction"
      ? setInterval(() => { if (!res.writableEnded) res.write(": keepalive\n\n"); }, 10000)
      : null;
    const stopKeepalive = () => { if (keepalive) clearInterval(keepalive); };
    res.on("close", stopKeepalive);
    res.on("finish", stopKeepalive);
    let fullText = "";
    const write = (content) => {
      fullText += content;
      res.write(`data: ${JSON.stringify(responses ? {type:"response.output_text.delta",delta:content} : {choices:[{delta:{content}}]})}\n\n`);
    };
    appendStreaming = write;
    if (diagramFixture && requests === 1) {
      const { messages, tools } = JSON.parse(body);
      const system = JSON.stringify(messages.filter(m => m.role === "system" || m.role === "developer"));
      assert(system.includes("`mermaid`") && !system.includes("TIMEM_CLI") && !system.includes("timem-artifact"), "CLI guide leaked into System");
      assert(tools.some(t => t.function.name === "run_bash") && !tools.some(t => ["draw", "publish"].includes(t.function.name)), "diagram must use the existing shell schema");
    }
    if ((diagramFixture || selfFixture) && requests > 1) {
      const { messages, tools } = JSON.parse(body);
      const last = messages.filter(m => m.role === "tool").at(-1)?.content ?? "";
      const action = (name, args) => {
        const delta = { tool_calls: [{index:0,id:`call_${requests}`,type:"function",function:{name,arguments:JSON.stringify(args)}}] };
        res.end(`data: ${JSON.stringify({choices:[{delta}]})}\n\ndata: [DONE]\n\n`);
      };
      assert(JSON.stringify(tools) === JSON.stringify(JSON.parse(modelInputs[0]).tools), "tools changed during CLI calls");
      const shell = cmd => action("run_bash", {cmd, timeout_ms:15000});
      if (selfFixture) {
        const effort = JSON.parse(body).reasoning_effort;
        if (requests === 2) return action("readfile", {path:"timem://skills/timem-aboutme/SKILL.md"});
        if (requests === 3) {
          assert(last.includes("self set reasoning_effort high"), "no bundled settings command in guide");
          return shell('"$TIMEM_CLI" self get');
        }
        if (requests === 4 || requests === 5) {
          assert(effort === "medium" && last.includes(requests === 4 ? "medium" : "endpoint_not_approved"), "decline or initial state mismatch");
          return action("run_bash", {cmd:'"$TIMEM_CLI" self set reasoning_effort high',timeout_ms:160000});
        }
        assert(requests === 6 && effort === "high" && last.includes("high"), "confirmed level missing on next wire request");
        return action("task_finished", {summary});
      }
      const draw = (format, source) => shell(`"$TIMEM_CLI" diagram draw ${format} <<'DIAGRAM'\n${source}\nDIAGRAM`);
      const publish = id => shell(`cd / && "$TIMEM_CLI" diagram publish ${id}`);
      if (requests === 2) {
        assert(body.includes("timem://skills/timem_diagram/SKILL.md") && !body.includes("viewBox 从 0 0"));
        return action("readfile",{path:"timem://skills/timem_diagram/SKILL.md"});
      }
      if (requests === 3) {
        assert(last.includes("viewBox 从 0 0") && last.includes("TIMEM_CLI"), "built-in CLI document was not loaded");
        return draw("mermaid", chart);
      }
      const id = last.match(/art_[a-f0-9]{32}/)?.[0];
      if (requests === 4) {
        assert(id && last.includes("width") && last.includes("routes") && last.includes("draft"), `offline render failed: ${last}`);
        chartId = id;
        return draw("svg", svgDraft("#ffffff").replace(/<text.*<\/text>/, ""));
      }
      if (requests === 5) {
        assert(!id && last.includes("render_failed"), `blank drawing was not rejected: ${last}`);
        return draw("svg", svgDraft("#2266aa"));
      }
      if (requests === 6) {
        assert(id && last.includes("draft") && last.includes("rendered"), `automatic verification missing: ${last}`);
        draftId = id;
        return draw("svg", svgDraft("#aa5544"));
      }
      if (requests === 7) {
        assert(id && id !== draftId && last.includes("draft"), `draft identity lost: ${last}`);
        svgId = id;
        await new Promise(resolve => { releaseFinal = resolve; });
        return publish(id);
      }
      if (requests === 8) {
        assert(id === svgId && last.includes("published") && last.includes("timem-artifact"), `missing publish reference: ${last}`);
        return action("readfile", {path:`timem://artifacts/${svgId}`});
      }
      if (requests === 9) {
        assert(last.includes("#aa5544") && !last.includes("#2266aa") && last.includes("published") && last.includes("timem-artifact"), `readback wrong source: ${last}`);
        return publish(chartId);
      }
      assert(requests === 10 && id === chartId && last.includes("published"), `Mermaid publish failed: ${last}`);
      await new Promise(resolve => { releaseAnswer = resolve; });
      summary = ["HTTP final", "Before diagram · "+svgId, "```timem-artifact\n"+svgId+"\n```", "After diagram · `"+svgId+"` · "+chartId, "```mermaid\n"+chart+"\n```"].join("\n\n");
      return action("task_finished", {summary});
    }
    if (protocol === "native" && responses) {
      assert(req.url === "/v1/responses", "wrong Responses route");
      assert(Array.isArray(JSON.parse(body).tools), "native tools missing from request");
      let output;
      if (requests === 1) {
        write("HTTP early response");
        await new Promise(resolve => { release = resolve; });
        output = [{type:"message",content:[{type:"output_text",text:fullText}]},
          {type:"function_call",id:"fc_read",call_id:"call_read",name:"readfile",arguments:JSON.stringify({path:"Cargo.toml",ender:{byte_nr:199}})}];
        res.write(`data: ${JSON.stringify({type:"response.function_call_arguments.delta",item_id:"fc_read",output_index:1,delta:'{"path":'})}\n\n`);
        res.write(`data: ${JSON.stringify({type:"response.function_call_arguments.delta",item_id:"fc_read",output_index:1,delta:'"Cargo.toml","ender":{"byte_nr":199}}'})}\n\n`);
      } else {
        assert(body.includes("function_call_output") && body.includes("stream readfile acceptance fixture"), "tool result not returned to Responses input");
        await new Promise(resolve => { releaseFinal = resolve; });
        output = [{type:"function_call",id:"fc_final",call_id:"call_final",name:"task_finished",arguments:JSON.stringify({summary})}];
      }
      res.end(`data: ${JSON.stringify({type:"response.completed",response:{status:"completed",model:"preview-test",output,usage:{input_tokens:100,output_tokens:20,total_tokens:120}}})}\n\n`);
      return;
    }
    if (protocol === "native") {
      if (requests === 1) {
        write("HTTP early response" + (diagramFixture ? "\n\n```mermaid\nflowchart LR\nStart --> Done\n```" : ""));
        await new Promise(resolve => { release = resolve; });
      } else {
        if (scenario === "normal" || scenario === "tools") await new Promise(resolve => { releaseFinal = resolve; });
        // Native turns must end via the task_finished tool call; plain text
        // deltas alone never terminate the turn.
        res.write(`data: ${JSON.stringify({choices:[{delta:{tool_calls:[{index:0,id:"call_final",type:"function",function:{name:"task_finished",arguments:JSON.stringify({summary})}}]}}]})}\n\n`);
      }
      res.end(responses ? `data: ${JSON.stringify({type:"response.completed",response:{status:"completed",model:"preview-test",output:[{type:"message",content:[{type:"output_text",text:fullText}]}],usage:{input_tokens:100,output_tokens:20,total_tokens:120}}})}\n\n` : "data: [DONE]\n\n"); return;
    }
    if (requests === 1) {
      // For the interaction scenario keep <free_talk> open so appended
      // streaming text stays previewable (only free_talk/final_answer text is
      // forwarded by the XML preview stream).
      const interactionXml = protocol === "xml" && scenario === "interaction";
      write(protocol === "json" ? '{"status":"working","free_talk":"HTTP early response","working_still_action":[{"readfile":{"path":"Cargo.toml","ender":{"byte_nr":199}}}' : interactionXml ? '<ASSISTANT><free_talk>HTTP early response' : '<ASSISTANT><free_talk>HTTP early response</free_talk><actions><readfile><path>Cargo.toml</path><ender><byte_nr>199</byte_nr></ender>');
      await new Promise(resolve => { release = resolve; });
      if (scenario === 'network') { abortNetwork(res); return; }
      if (scenario === 'invalid') write('</readfile></actions><invalid></ASSISTANT>');
      else if (interactionXml) write('</free_talk><actions><readfile><path>Cargo.toml</path><ender><byte_nr>199</byte_nr></ender></readfile></actions></ASSISTANT>');
      else if (scenario === "tools") write('</readfile><readfile><path>Cargo.toml</path><ender><byte_nr>199</byte_nr></ender></readfile><readfile><path>Cargo.toml</path><ender><byte_nr>99</byte_nr></ender></readfile></actions></ASSISTANT>');
      else write(protocol === "json" ? ']}' : '</readfile></actions></ASSISTANT>');
    } else {
      // A persistent outage: retried/repaired model requests must fail too,
      // or one successful retry would complete the turn and never surface the
      // network-error interruption this scenario verifies.
      if (scenario === 'network') { abortNetwork(res); return; }
      if (scenario === "normal" || scenario === "tools") await new Promise(resolve => { releaseFinal = resolve; });
      write(protocol === "json" ? JSON.stringify({status:"all_finished",final_answer:"HTTP final"}) : "<ASSISTANT><finish_confirm>Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand?</finish_confirm><final_answer>HTTP final</final_answer></ASSISTANT>");
    }
    res.end(responses ? `data: ${JSON.stringify({type:"response.completed",response:{status:"completed",model:"preview-test",output:[{type:"message",content:[{type:"output_text",text:fullText}]}],usage:{input_tokens:100,output_tokens:20,total_tokens:120}}})}\n\n` : "data: [DONE]\n\n");
  });
  await new Promise(resolve => model.listen(0,"127.0.0.1",resolve));
  const hostBinary = process.env.TIMEM_STREAM_TEST_BINARY || resolve(root,"../../target/debug/timem");
  const startHost = () => spawn(hostBinary, ["--no-open","--space",mem,"--port",port,...(remote ? ["--public", "--public-host", "192.0.2.20"] : [])], {
    ...(remote || diagramFixture || selfFixture ? {cwd:mem} : {}),
    env:{PATH:process.env.PATH,HOME:mem,USERPROFILE:mem,...(readerFixture ? {TIMEM_WORK_INSTRUCTION_HOME:join(mem,"home")} : {}),TIMEM_API_KEY:"dummy",TIMEM_API_PROTOCOL:responses ? "openai-responses" : "openai-compatible",TIMEM_RESPONSE_PROTOCOL:protocol === "native" ? "xml" : protocol,TIMEM_TOOL_CALL_MODE:protocol === "native" ? "native" : "inline",TIMEM_UPGRADE_BASE_URL:`http://127.0.0.1:${model.address().port}`,TIMEM_BASE_URL:`http://127.0.0.1:${model.address().port}/v1`,TIMEM_MODEL:"preview-test",TIMEM_WORK_INSTRUCTIONS:"off"}, stdio:["ignore","pipe","pipe"]
  });
  let logs = "";
  function launch() {
    const host = startHost();
    host.stdout.on("data",x=>logs+=x);
    host.stderr.on("data",x=>logs+=x);
    return host;
  }
  let child = launch();
  let browser, socket;
  const received = [];
  const assertSuccessfulFixtureReads = async () => {
    const readFinishes = () => received.flatMap(raw => {
      const e = raw.type === "semantic_event" ? raw.event : raw;
      return e.event?.topic?.name === "core.action" && e.event.payload.action === "readfile" && e.event.payload.event === "finish" ? [e.event.payload] : [];
    });
    // The HTTP model request and browser event stream have independent delivery
    // queues: wait for terminal evidence before inspecting it or the tool UI.
    await waitFor(() => readFinishes().length === 3, "three readfile finishes missing");
    const finishes = readFinishes();
    assert(finishes.every(e => e.status === "completed"), `expected three successful fixture reads: ${JSON.stringify(finishes)}`);
    assert(modelInputs[1].includes("stream readfile acceptance fixture"), "fixture content missing from next model input");
  };
  try {
    let access;
    await waitFor(async()=>{try {
      if (remote) {
        const info = JSON.parse(await readFile(join(mem,"web_instance.json"), "utf8"));
        if (info.pid !== child.pid || !info.token) return false;
        access = info.token;
      }
      return (await fetch(`${origin}/${access ? `?token=${encodeURIComponent(access)}` : ""}`)).ok;
    } catch { return false; }},"product did not start",30000);
    if (remote) {
      assert((await fetch(`${origin}/`)).status === 401, "remote Host did not require authentication");
      assert((await fetch(`${origin}/api/file-preview-links`, {method:"POST", headers:{"Content-Type":"application/json"}, body:'{"session_id":"fixture","path":"brief.html"}'})).status === 401, "remote reader ticket issuance did not require authentication");
    }
    socket = new WebSocket(`${origin.replace("http:", "ws:")}/ws${access ? `?token=${encodeURIComponent(access)}` : ""}`);
    let sessionId;
    socket.addEventListener("message",({data})=>{let e=JSON.parse(String(data)); received.push(e); if(e.type==="semantic_event")e=e.event; if(e.type==="session_created")sessionId=e.session.session_id;});
    await new Promise((resolve,reject)=>{socket.addEventListener("open",resolve,{once:true});socket.addEventListener("error",reject,{once:true});});
    // Wait for the Host's authoritative restore-complete projection before
    // creating: during a progressive restore it rejects session_create.
    await waitFor(()=>hostRestored(received),"Host restore did not finish",30000);
    socket.send(JSON.stringify({type:"session_create",command_id:"fixture-session",display_name:"HTTP streaming acceptance",workspace_dir:mem}));
    await waitFor(()=>sessionId,"session creation failed");
    socket.send(JSON.stringify({type:"model_endpoint_upsert",command_id:"fixture-endpoint",endpoint:{id:"e2e-stream",name:"E2E stream",model:"preview-test",api_protocol:responses?"openai-responses":"openai-compatible",response_protocol:protocol==="native"?"xml":protocol,base_url:`http://127.0.0.1:${model.address().port}/v1`,api_key:"dummy",max_llm_input_tokens:100000,max_llm_output_tokens:10000,stream:true,...(selfFixture ? {reasoning_effort:"medium",requirements:{version:1,allowed_reasoning:["medium","high"],adaptive_reasoning:false}} : {})}}));
    await waitFor(()=>received.some(e=>e.type==="command_ack" && e.command_id==="fixture-endpoint" && e.status==="committed"),"endpoint creation failed");
    socket.send(JSON.stringify({type:"model_endpoint_apply",command_id:"fixture-apply",session_id:sessionId,endpoint_id:"e2e-stream"}));
    await waitFor(()=>received.some(e=>e.type==="command_ack" && e.command_id==="fixture-apply" && e.status==="committed"),"endpoint apply failed");
    browser = await startBrowser(`${origin}/${access ? `?token=${encodeURIComponent(access)}` : ""}`);
    // The CDP target may still be on about:blank right after creation, where
    // localStorage access is denied; wait until the app origin is live.
    await waitFor(async () => {
      try {
        await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1",${JSON.stringify(String(streamMode))}); localStorage.setItem("timem-web-stream-archive-v1","true")`);
        return true;
      } catch { return false; }
    }, "app origin never became storage-capable");
    
    await browser.call("Page.reload",{ignoreCache:true});
    await waitFor(()=>browser.evaluate(`!!document.querySelector('textarea[aria-label="Message Timem"]')`),"composer missing");
    await waitFor(() => browser.evaluate(`!!${sessionButton("HTTP streaming acceptance")}`), "session button missing");
    await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}?.click()`);
    if (promptFixture) await verifySystemPromptEditor(browser);
    if (readerFixture) await setupSkills(browser, mem, waitFor);
    if (diagramFixture) {
      await browser.evaluate(`document.querySelector('.skills-button').click()`);
      const toggle = `Array.from(document.querySelectorAll('.skill-panel .skill-row')).find(row => row.textContent.includes('timem_diagram'))?.querySelector('.skill-managed')`;
      // The built-in is always on: a new session sees the mark, never a switch.
      await waitFor(() => browser.evaluate(`/Always on|系统常开/.test((${toggle})?.textContent ?? '')`), "new session does not show the always-on diagram");
      await browser.evaluate(`document.querySelector('.skill-panel header button:last-child').click()`);
    }
    await browser.evaluate(`(() => { const e=document.querySelector('textarea[aria-label="Message Timem"]'); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(e,'HTTP streaming acceptance'); e.dispatchEvent(new Event('input',{bubbles:true})); })()`);
    await browser.evaluate(`document.querySelector('textarea[aria-label="Message Timem"]').focus()`);
    await browser.call("Input.dispatchKeyEvent",{type:"keyDown",key:"Enter",code:"Enter",windowsVirtualKeyCode:13});
    await browser.call("Input.dispatchKeyEvent",{type:"keyUp",key:"Enter",code:"Enter",windowsVirtualKeyCode:13});
    if (!streamMode) {
      await waitFor(() => !!release, "initial model request missing");
      assert(await browser.evaluate(`!document.querySelector('.response-preview, .turn-stream-tools')`), "non-stream mode leaked provisional UI");
      await waitFor(() => browser.evaluate(`document.querySelector('button.work-title-chip')?.getAttribute('aria-expanded') === 'true'`), "non-stream working panel not expanded");
      release();
      await waitFor(() => !!releaseFinal, "next model request missing");
      if (scenario === "tools") await assertSuccessfulFixtureReads();
      if (scenario === "tools") await waitFor(() => browser.evaluate(`document.querySelector('.turn-work-content')?.textContent.includes('readfile')`), "non-stream tool missing");
      releaseFinal();
      await waitFor(() => browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`), "non-stream final missing");
      await waitFor(() => browser.evaluate(`document.querySelector('button.work-title-chip')?.getAttribute('aria-expanded') === 'false'`), "non-stream completion did not collapse work");
      await browser.call("Page.reload", {ignoreCache:true});
      await waitFor(() => browser.evaluate(`!!${sessionButton("HTTP streaming acceptance")}`), "non-stream session missing after reload");
      await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
      await waitFor(() => browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`), "non-stream reload lost final");
      assert(await browser.evaluate(`!document.querySelector('.response-preview, .turn-stream-tools')`), "non-stream reload leaked stream UI");
      console.log(`PASS actual Host + HTTP SSE + Chrome: non-stream protocol=${protocol} scenario=${scenario}; final and reload`);
      return;
    }
    await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('HTTP early response')`),"real HTTP response preview absent");
    await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('HTTP early response')`),"real HTTP response preview absent");
    if (promptFixture) {
      const body = JSON.parse(modelInputs.find(input => input.includes(CUSTOM_SYSTEM_MARKER)) ?? "{}");
      const system = body.messages?.find(message => message.role === "system")?.content;
      assert(typeof system === "string" && !system.includes(CUSTOM_SYSTEM_MARKER), "private prompt leaked into the static block");
      const resident = body.messages.filter(message => message.role !== "system" && typeof message.content === "string"
        && message.content.includes(CUSTOM_SYSTEM_MARKER));
      assert(resident.length === 1 && resident[0].content.includes(`RESIDENT DELTA: user's additional system prompt\n${CUSTOM_SYSTEM_MARKER}`),
        "expected exactly one literal user prompt in the Resident section");
    }
    assert(requests===1,"response finished before browser observed preview");
    if (scenario === "interaction") {
      appendStreaming("\n\n" + Array.from({length:180}, (_,i) => `Paragraph ${i} streaming text.`).join("\n\n"));
      // streamReveal renders at a fixed pace; on throttled runners
      // 180 paragraphs can exceed 60s, so give the reveal a wider window.
      await waitFor(() => browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('Paragraph 179')`), "long streamed response missing", 300000);
      await browser.call("Browser.grantPermissions", {origin:origin, permissions:["clipboardReadWrite", "clipboardSanitizedWrite"]});
      await browser.evaluate(`(() => { const node=document.querySelector('.response-preview .markdown-body p');const r=document.createRange();r.selectNodeContents(node);const sel=window.getSelection();sel.removeAllRanges();sel.addRange(r); })()`);
      await browser.call("Input.dispatchKeyEvent", {type:"keyDown",key:"c",code:"KeyC",modifiers:4,commands:["copy"]});
      await browser.call("Input.dispatchKeyEvent", {type:"keyUp",key:"c",code:"KeyC",modifiers:4});
      assert((await browser.evaluate(`navigator.clipboard.readText()`)).includes("HTTP early response"), "streamed response clipboard copy failed");
      // Establish a fresh live-edge -> reading-away transition, rather than
      // accepting an indicator left over from an earlier layout/selection.
      await browser.evaluate(`(() => { const sc=document.querySelector('[data-session-timeline-active="true"] .response-preview').closest('.chat-scroll');sc.scrollTop=sc.scrollHeight; })()`);
      await waitFor(() => browser.evaluate(`(() => { const sc=document.querySelector('[data-session-timeline-active="true"] .response-preview').closest('.chat-scroll');return sc.scrollHeight-sc.clientHeight > 500 && sc.scrollHeight-sc.clientHeight-sc.scrollTop < 8 && !!document.querySelector('.thread-working-away.at-live-edge'); })()`), "live-edge scroll precondition missing", 60000);
      // Setting scrollTop is synchronous, but the scroll event that turns off
      // follow-latest is not. Wait for the UI to acknowledge reading away from
      // the bottom before injecting the next model chunk.
      const before = await browser.evaluate(`(() => { const sc=document.querySelector('[data-session-timeline-active="true"] .response-preview').closest('.chat-scroll');sc.scrollTop=100;return sc.scrollTop; })()`);
      await waitFor(() => browser.evaluate(`(() => { const sc=document.querySelector('[data-session-timeline-active="true"] .response-preview').closest('.chat-scroll');return Math.abs(sc.scrollTop-100)<8 && !!document.querySelector('.thread-working-away.away-from-bottom'); })()`), "reading-away scroll event was not processed", 60000);
      appendStreaming("\n\nCONTINUED_AFTER_COPY");
      await waitFor(() => browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('CONTINUED_AFTER_COPY')`), // The continued chunk renders through the same paced streamReveal queue as
      // the 180-paragraph body, so it needs the same wide window on slow runners.
      "stream did not continue after copy", 300000);
      const after = await browser.evaluate(`document.querySelector('.response-preview').closest('.chat-scroll').scrollTop`);
      assert(Math.abs(after-before)<8, `stream moved reading position: ${before} -> ${after}`);
      assert((await browser.evaluate(`navigator.clipboard.readText()`)).includes("HTTP early response"), "stream update changed clipboard");
    }
    if (scenario === "normal") {
      await browser.call("Page.reload", {ignoreCache:true});
      await waitFor(() => browser.evaluate(`!!${sessionButton("HTTP streaming acceptance")}`), "session missing after reload");
      await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}?.click()`);
      await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('HTTP early response')`), "HTTP streaming reload lost response preview");
      await browser.evaluate(`${sessionButton("Untitled 1")}?.click()`);
      await waitFor(()=>browser.evaluate(`!document.querySelector('[data-session-timeline-active="true"] .response-preview')`), "preview leaked into other Session");
      await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}?.click()`);
      await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('HTTP early response')`), "switch back lost response preview");
      assert(await browser.evaluate(`(() => { const node=document.querySelector('.response-preview .markdown-body');const range=document.createRange();range.selectNodeContents(node);const selection=window.getSelection();selection.removeAllRanges();selection.addRange(range);return selection.toString()==='HTTP early response'; })()`), "partial response text cannot be selected");
    }

    if (scenario === "stop") {
      await browser.evaluate(`document.querySelector('button[aria-label="Cancel current turn"]')?.click()`);
      await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview-interruption')?.textContent.includes('Stopped')`), "Stop lost partial output");
      await waitFor(()=>browser.evaluate(`!document.querySelector('button[aria-label="Cancel current turn"]')`), "Stop did not restore Send");
      socket.send(JSON.stringify({type:"turn_submit",command_id:"stream-stop-next-send",session_id:sessionId,text:"Immediately after Stop"}));
      await waitFor(()=>browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`), "next Send after Stop did not complete");
      assert(requests === 2, "next Send was retried or queued incorrectly");
      console.log("PASS actual Host + HTTP SSE + Chrome: Stop retains partial output; immediate next Send completes");
      return;
    }
    if (scenario === "supplement") {
      socket.send(JSON.stringify({type:"turn_supplement",session_id:sessionId,text:"SUPPLEMENT_STREAM_CHECK"}));
      await waitFor(() => received.some(raw => JSON.stringify(raw).includes("SUPPLEMENT_STREAM_CHECK")), "supplement admission missing");
      assert(!modelInputs[0].includes("SUPPLEMENT_STREAM_CHECK"), "supplement attributed to already-sent request");
    }
    await browser.evaluate(`window.__previewNode = document.querySelector(".response-preview"); true`);
    release();
    if (selfFixture) {
      for (const button of ["secondary", "primary"]) {
        await waitFor(() => browser.evaluate(`document.querySelector('.endpoint-write-decision pre')?.textContent.includes('reasoning_effort') && !!document.querySelector('.endpoint-write-decision .${button}:not(:disabled)')`), "runtime confirmation missing");
        await browser.evaluate(`document.querySelector('.endpoint-write-decision .${button}').click()`);
        if (button === "secondary") await waitFor(() => requests >= 5, "decline not observed");
      }
      await waitFor(() => requests === 6, "no model continuation after settings change");
    }
    if (diagramFixture) {
      // Nobody is asked to confirm: the probe paints offscreen and the turn
      // continues. Only the rejected blank drawing surfaces, on its tool row,
      // with the reason; checked drafts are never images in the stream.
      // Exactly one failed tool row (readfile and draw succeeded), no
      // decision UI, and the reason is readable on demand.
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.tool-failure-icon').length === 1 && !document.querySelector('.diagram-review, .inline-decision, .svg-diagram')`), "unexpected interaction or wrong failed tool count for the blank preview");
      await browser.evaluate(`document.querySelector('.tool-failure-icon').closest('.stream-tool-head').click()`);
      const reason = () => browser.evaluate(`(() => {
        const row = document.querySelector('.tool-failure-icon')?.closest('.stream-tool-row');
        const group = row?.closest('.stream-tool-run');
        group?.querySelector('.stream-tool-run-toggle[aria-expanded=false]')?.click();
        return row?.querySelector('.stream-tool-result-preview')?.innerText.includes('render_failed');
      })()`);
      await waitFor(reason, "render failure reason missing from the tool row");
      await waitFor(() => !!releaseFinal, "valid draft did not complete");
      assert(await browser.evaluate(`!document.querySelector('.published-artifact, .svg-diagram') && document.querySelectorAll('.turn-stream-tools .mermaid-diagram').length === 1`), "draft rendered before publish");
      const api = (id, session = sessionId) => `${origin}/api/artifact?session_id=${session}&id=${id}`;
      assert((await fetch(api(svgId))).status === 404, "draft accessible before publication");
      releaseFinal();
      await waitFor(() => !!releaseAnswer, "publication sequence did not finish");
      const response = await fetch(api(svgId));
      assert(response.ok && (await response.json()).source === svgDraft("#aa5544"), "wrong published bytes");
      assert((await fetch(api(draftId))).status === 404 && (await fetch(api(svgId, "other"))).status === 404, "draft or foreign lookup succeeded");
      for (const id of [svgId, chartId]) {
        const item = `document.querySelector('.turn-stream-tools [data-artifact-id="${id}"]')`;
        await waitFor(() => browser.evaluate(`!!${item}`), "publication missing in live stream");
        await browser.evaluate(`${item}.scrollIntoView({block:'center',behavior:'instant'})`);
        await waitFor(() => browser.evaluate(`${item}.querySelector('img')?.naturalWidth > 0`), "publication did not paint before answer");
      }
      releaseAnswer();
    }
    if (scenario === "normal" || scenario === "tools") {
      await waitFor(() => !!releaseFinal, "next model request missing");
      assert(await browser.evaluate(`!document.querySelector('.live-interim-answer')`), "stale interim UI remained");
      if (scenario === "tools") {
        await assertSuccessfulFixtureReads();
        await waitFor(() => browser.evaluate(`document.querySelector('.turn-stream-tools')?.textContent.includes('readfile')`), "executed readfile missing while preview enabled");
        await waitFor(() => received.some(raw => { const e = raw.type === "semantic_event" ? raw.event : raw; return e.event?.topic?.name === "core.action" && e.event.payload.action === "readfile" && e.event.payload.event === "finish"; }), "readfile execution evidence missing");
        await waitFor(() => received.some(raw => { const e = raw.type === "semantic_event" ? raw.event : raw; return e.event?.topic?.name === "core.action" && e.event.payload.action === "readfile" && e.event.payload.event === "execution_start"; }), "readfile actual execution boundary missing");
        await waitFor(() => browser.evaluate(`document.querySelectorAll('.stream-tool-merged-item.merged').length >= 1`), "serial readfile must fold its predecessor before final delivery");

      }
      releaseFinal();
    }
    if (scenario === "network") {
      await waitFor(()=>browser.evaluate(`document.querySelector('.response-preview-interruption')?.textContent.includes('Network error')`), "network lost partial output", 30000);
      assert(await browser.evaluate(`document.querySelector('.response-preview')?.textContent.includes('HTTP early response')`), "network lost partial Chat");
      console.log("PASS actual Host + HTTP SSE + Chrome: broken HTTP retains partial response and Chat");
      return;
    }
    if (protocol === "native") {
      // Regression: a native turn ends only through the task_finished tool,
      // whose summary otherwise rides the authoritative turn_finished event
      // that the host emits after terminal persistence. The summary must also
      // reach stream UIs early as a Final model preview; otherwise the answer
      // area stays empty during that window. The browser DOM can render the
      // final before this observer socket drains its queue, so wait for the
      // authoritative delivery here before comparing wire order.
      await waitFor(() => received.some(raw => {
        const e = raw.type === "semantic_event" ? raw.event : raw;
        return e.type === "turn_finished";
      }), "observer socket never received turn_finished");
      const previewIndex = received.findIndex(raw => {
        const e = raw.type === "semantic_event" ? raw.event : raw;
        return e.type === "core_topic" && e.event?.topic?.name === "core.model.preview"
          && e.event.payload?.response?.status === "final"
          && String(e.event.payload?.response?.text ?? "").includes("HTTP final");
      });
      const finishIndex = received.findIndex(raw => {
        const e = raw.type === "semantic_event" ? raw.event : raw;
        return e.type === "turn_finished";
      });
      assert(previewIndex >= 0, "task_finished summary never published as a Final model preview");
      assert(finishIndex >= 0 && previewIndex < finishIndex,
        "Final model preview must precede the authoritative turn_finished delivery");
    }
    await waitFor(()=>browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`),"final answer absent",20000);
    if (scenario === "normal") {
      assert(!received.some(raw => {
        const event = raw.type === "semantic_event" ? raw.event : raw;
        return event.type === "core_topic" && event.event?.topic?.name === "core.model.repair";
      }), "normal streaming fixture unexpectedly triggered protocol repair");
    }
    if (scenario === "tools") {
      await waitFor(() => browser.evaluate(`!document.querySelector('button[aria-label="Cancel current turn"]')`), "terminal projection missing");
      assert(await browser.evaluate(`Array.from(document.querySelectorAll('.turn-assistant-heading')).some(e=>e.textContent.includes('Thought/Action'))`), "Thought/Action disappeared after final delivery");
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-continuous-process')`), "terminal process did not archive");
      await browser.evaluate(`document.querySelector('button.work-title-chip')?.click()`);
      assert(await browser.evaluate(`document.querySelector('.turn-work-content')?.textContent.includes('readfile')`), "tool details disappeared after final delivery");
    }
    if (scenario !== "invalid") {
      assert(await browser.evaluate(`document.querySelectorAll('.turn-final-delivery').length === 1`), "final answer duplicated");
      await waitFor(() => browser.evaluate(`!document.querySelector('.stream-continuous-process')`), "thought process did not archive");
      if (scenario !== "tools") await browser.evaluate(`document.querySelector('button.work-title-chip')?.click()`);
      await waitFor(() => browser.evaluate(`document.querySelector('.turn-work-content')?.textContent.includes('HTTP early response')`), "intermediate thought lost after final delivery");
    }
    if (scenario === "supplement") {
      assert(modelInputs.slice(1).some(body => body.includes("SUPPLEMENT_STREAM_CHECK")), "next request did not consume supplement");
    }
    if (scenario === "invalid") {
      // The retract event rides the websocket asynchronously; a synchronous
      // check races event delivery on slow runners (macOS flake). Converge
      // with waitFor instead of asserting the instantaneous snapshot.
      await waitFor(() => received.some(raw => { const e = raw.type === "semantic_event" ? raw.event : raw; return e.event?.topic?.name === "core.model.preview" && e.event.payload.attempt === 1 && e.event.payload.response === null; }), "invalid attempt did not retract all previews", 30000);
    }
    const persistedFinal = async (dir) => {
      for (const entry of await readdir(dir, {withFileTypes:true})) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) { if (await persistedFinal(path)) return true; }
        else if (entry.isFile() && (entry.name.endsWith(".jsonl") || entry.name.endsWith(".json"))) {
          const text = await readFile(path,"utf8");
          if (text.includes("HTTP final") && text.includes(sessionId)) return true;
        }
      }
      return false;
    };
    await waitFor(() => persistedFinal(mem), "final not found in persisted JSON/JSONL records");
    if (diagramFixture) {
      // A fresh Host must restore the publication state and work order from disk,
      // not from the provider conversation or any in-memory browser references.
      socket.close();
      child.kill("SIGTERM");
      assert(await waitForProcessExit(child, 5000), "fixture Host did not stop");
      child = launch();
      await waitFor(async () => {
        try { return (await fetch(`${origin}/api/artifact?session_id=${sessionId}&id=${svgId}`)).ok; }
        catch { return false; }
      }, "published artifact not available after a cold restart", 30000);
    }
    await browser.call("Page.reload", {ignoreCache:true});
    await waitFor(() => browser.evaluate(`!!${sessionButton("HTTP streaming acceptance")}`), "session missing after final reload");
    await browser.evaluate(`${sessionButton("HTTP streaming acceptance")}.click()`);
    await waitFor(() => browser.evaluate(`document.querySelector('.turn-final-delivery')?.textContent.includes('HTTP final')`), "final lost on reload");
    if (diagramFixture) {
      await browser.evaluate(`document.querySelector('.turn-final-delivery').scrollIntoView({block:'center',behavior:'instant'})`);
      await waitFor(() => browser.evaluate(`(() => {
        const root = document.querySelector('.turn-final-delivery');
        const img = root?.querySelector('.svg-diagram img');
        return img?.naturalWidth > 0 && decodeURIComponent(img.src).includes('#aa5544') && root.querySelectorAll('.published-artifact').length === 1 &&
          root.querySelectorAll('.mermaid-diagram').length === 1 && !root.querySelector('.svg-diagram svg:not(.lucide)') && root.textContent.includes('${chartId}') &&
          root.textContent.split('${svgId}').length === 3 && root.querySelector('p code')?.textContent === '${svgId}' &&
          img.closest('figure').previousElementSibling?.textContent.includes('Before diagram · ${svgId}') &&
          img.closest('figure').nextElementSibling?.textContent.includes('After diagram · ${svgId}');
      })()`), "reload did not restore exact in-place reference, plain ID and direct Mermaid");
      const head = `document.querySelector('.turn-diagrams-summary-head')`;
      await waitFor(() => browser.evaluate(`${head}?.textContent.includes('3')`), "gallery should count one direct work diagram and two publications, not the answer");
      await browser.evaluate(`${head}.click()`);
      await waitFor(() => browser.evaluate(`!!document.querySelector('.turn-diagrams-list > figure:first-child .mermaid-diagram')`), "earliest direct Mermaid missing from the gallery");
      await waitFor(() => browser.evaluate(`Array.from(document.querySelectorAll('.turn-diagrams-summary .published-artifact'),n=>n.dataset.artifactId).join(',') === '${svgId},${chartId}'`),"published IDs not restored in order");
    }
    if (promptFixture) {
      await openSystemPrompt(browser);
      await setSystemPrompt(browser, "");
      await saveSystemPrompt(browser);
      await closeSystemPrompt(browser);
      await openSystemPrompt(browser);
      assert(await browser.evaluate(`document.querySelector('.session-system-prompt textarea').value === ''`), "Host did not clear the custom prompt");
      await closeSystemPrompt(browser);
    }
    const chatUrl = await browser.evaluate(`location.href`);
    if (readerFixture) {
      assert(modelInputs.some(input => input.includes("`mermaid`")), "Markdown system prompt omitted diagram guidance");
      await verifyDiagram(browser);
      await verifySkills(browser, mem, waitFor, socket, modelInputs, sessionId);
      await verifySkillReload(browser, mem, waitFor, socket);
    }
    if (readerFixture) {
      await verifyHtmlReader(browser, chatUrl);
      await verifyReader(browser, chatUrl);
      await verifyMarkdown(browser);
    }
    console.log(`PASS actual Host + HTTP SSE + Chrome: api=${responses ? "responses" : "chat"} protocol=${protocol} scenario=${scenario}; browser submission, early preview, final persisted and restored on reload`);
  } catch(error) { console.error(logs.replace(/([?&]token=)[^\s&#]+/gu, "$1[redacted]")); console.error("product process", {pid:child.pid, exitCode:child.exitCode, signalCode:child.signalCode}); console.error("requests",requests); console.error("received event types", received.map(e => e.type)); console.error("command acknowledgements", JSON.stringify(received.filter(e => e.type === "command_ack"))); console.error("action evidence", JSON.stringify(received.flatMap(raw => { const e=raw.type === "semantic_event" ? raw.event : raw; return e.event?.topic?.name === "core.action" ? [e.event.payload] : []; }))); console.error("host errors", JSON.stringify(received.filter(e => JSON.stringify(e).includes("host_error")))); if(browser)console.error(await browser.evaluate("document.body.innerText")); throw error; }
  finally {
    release?.(); releaseFinal?.(); releaseAnswer?.(); socket?.close(); if(browser)await browser.close();
    child.kill("SIGTERM"); await waitForProcessExit(child,5000);
    model.closeAllConnections(); await new Promise(resolve=>model.close(resolve));
    await rm(mem,{recursive:true,force:true});
  }
}
await main();
