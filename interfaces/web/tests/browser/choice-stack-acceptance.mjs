// Choice-stack acceptance (one combined run): the question dock above the
// composer shows one card at a time, counts the rest in Host order, folds once
// when work is queued while a question waits, remembers the fold per Agent
// across a reload, caps its height at two breakpoints, and renders a settled
// choice (no reply entry recorded) as one bare receipt in the asking turn. The next card appears only when
// the Host publishes the current one's terminal state, never on the click.
// Decisions are untouched: a runtime request keeps its card and its reply.
// Env: STACK_LANG zh|en, STACK_WIDTH px, STACK_THEME dark|light, TIMEM_WEB_DIST.
import { createStartupDiagnostics } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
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


const queueWith = (items) => ({ revision: items.length, items, auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null });
const SESSION = "session-1";
const TURN_WORK = "web_turn_long_work";
const TURN_OLD = "web_turn_old";
const now = Date.now();
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "working", parent_worker_id: null };
const choice = (overrides) => ({
  id: "choice-1", session_id: SESSION, turn_id: TURN_WORK, question: "先做哪一步？", options: ["先写测试", "先改实现"],
  deadline_ms: null, state: "pending", placement: "working", ...overrides,
});
// One finished tool call per event: each renders as its own card, which is
// what pushed the lead's real turn past 35,000 px (1,308 actions + 660
// progress events in web_turn_1798449239703_40).
const toolEvent = (index) => ({
  event_id: `act-${index}`, source: "core_topic", created_at_ms: now - 40_000 + index * 10,
  payload: { session_id: SESSION, state: { name: "running" }, topic: { name: "core.action", attributes: { action: "run_bash", action_id: `act-${index}`, event: "finish" } },
    payload: { action: "run_bash", action_id: `act-${index}`, event: "finish", status: "completed", input: { cmd: `echo step ${index}` }, elapsed_ms: 1200, tool_output_bytes: 64, tool_output_preview: `step ${index}\n`.repeat(4) } },
});
const progressEvent = (index) => ({
  event_id: `prog-${index}`, source: "core_topic", created_at_ms: now - 39_000 + index * 10,
  payload: { session_id: SESSION, state: { name: "running" }, topic: { name: "core.model.response", attributes: {} },
    payload: { continue_work: true, final_answer: "", free_talk: `进度 ${index}：继续处理中，正在核对各模块输出。`.repeat(2), global: {}, status: "working" } },
});
// 900 finished tool calls reproduce the real geometry (the lead turn that hid the
// question carried 1,308 actions and 660 progress events); fewer collapse into
// compact runs and never leave the viewport.
const ACTION_COUNT = Number(process.env.DOCK_ACTIONS ?? 900);
function makeSnapshot(choices, queueItems = [], workingTurnId = TURN_WORK) {
  const events = [];
  for (let i = 0; i < ACTION_COUNT; i += 1) { events.push(toolEvent(i)); if (i % 3 === 0) events.push(progressEvent(i)); }
  const longTurn = { turn_id: workingTurnId, state: "working", created_at_ms: now - 60_000,
    user_entries: [{ kind: "task", text: "帮我推进", created_at_ms: now - 60_000 }], events, final_answer: null, completion: null };
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [{
      session_id: SESSION, display_name: "Long turn", ordinal: 0, group_id: null, state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
      tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }], workers: [worker], active_context_id: "context-1", primary_worker_id: "worker-1",
      attachments: [], roles: [], messages: [], turns: [{ ...longTurn, turn_id: TURN_OLD, state: "finished", final_answer: "上一轮答复。", completion: { stop_reason: "EndTurn" }, events: [] }, longTurn], history_before_cursor: null, history_has_more: false, active_turn_id: workingTurnId, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: queueWith(queueItems),
    }],
    role_library: { roles: [], groups: [] }, session_groups: [], ...(choices ? { choices } : {}),
  };
}
function encodeFrame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  // The long-turn hello snapshot exceeds 64 KiB, so the 64-bit length form is required.
  if (payload.length < 65_536) {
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
  const peer = { send: (event) => socket.write(encodeFrame(event)) };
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
  return peer;
}

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  let helloCount = 0;
  let snapshot = makeSnapshot([choice({})]);
  const mime = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2", ".ttf": "font/ttf", ".svg": "image/svg+xml" };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(distDir, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(distDir), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch { response.writeHead(404); response.end("not found"); }
  });
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => commands.push(command));
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    // A reload must continue the sequence: the page's cursor starts from this value.
    helloCount += 1;
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: eventSeq });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands,
    setSnapshot(next) { snapshot = next; },
    // A reload opens a fresh socket; events sent after its hello are processed in order.
    // A page reload resets the browser's event cursor; the Hello must be
    // applied before any later event, or it looks like a gap and is dropped.
    // The snapshot's own cards in the DOM prove the Hello was applied.
    async reload(page, probe) {
      const before = helloCount;
      await page.call("Page.reload");
      await waitFor(() => helloCount > before, "the reloaded page reconnected");
      await waitFor(() => page.evaluate(probe), "the reloaded page applied its Hello snapshot");
    },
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
async function startBrowser(url, language, width, theme) {
  const profile = await mkdtemp(join(tmpdir(), "timem-choice-card-"));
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
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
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
    await call("Runtime.enable"); await call("Page.enable"); await call("Emulation.setFocusEmulationEnabled", { enabled: true });
    // Locale and theme before the app loads; then the viewport under test.
    await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem('timem-web-locale-v1', ${JSON.stringify(language)}); localStorage.setItem('n-v1', JSON.stringify({ theme: ${JSON.stringify(theme)} }));` });
    await call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
    await call("Page.navigate", { url });
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.exceptionThrown") process.stderr.write(`PAGE_ERROR ${message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text}\n`);
    });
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



const readyAfterReload = `(() => { const dock = document.querySelector('.pending-interaction-dock'); return !!dock && document.readyState === 'complete'; })()`;
const QUEUE_ITEM = (seq) => ({ command_id: `cmd-${seq}`, enqueue_seq: seq, payload: { turn_id: `turn-${seq}`, created_at_ms: now + seq, text: `排队任务 ${seq}`, attachments: [], worker_roles: [] } });
const choiceN = (n, overrides = {}) => ({ ...choice({}), id: `choice-${n}`, question: `第 ${n} 个问题：要用哪个目录？`, options: [`选项甲${n}`, `选项乙${n}`], ...overrides });

const state = `(() => {
  const dock = document.querySelector('.pending-interaction-dock');
  const head = document.querySelector('.pending-interaction-dock-head');
  const open = document.querySelectorAll('.pending-interaction-dock-scroll > .choice-card, .pending-interaction-dock-scroll > .inline-decision');
  const queue = [...document.querySelectorAll('.pending-interaction-dock-queue li')].map((li) => li.textContent.trim());
  const composer = document.querySelector('.composer textarea');
  const dr = dock ? dock.getBoundingClientRect() : null;
  const cr = composer.getBoundingClientRect();
  return {
    dockCount: document.querySelectorAll('.pending-interaction-dock').length,
    folded: dock ? dock.dataset.folded : null,
    dockH: dr ? Math.round(dr.height) : null, dockMax: dock ? getComputedStyle(dock).maxHeight : null,
    headText: head ? head.textContent.replace(/\\s+/g, ' ').trim() : null,
    toggleLabel: document.querySelector('.pending-interaction-dock .dock-toggle')?.getAttribute('aria-expanded') ?? null,
    openIds: [...open].map((card) => card.getAttribute('data-choice-id') ?? card.getAttribute('aria-label')),
    queue,
    // The Host's message queue is the panel below the dock, not the dock's waiting cards.
    msgQueue: document.querySelectorAll('.queued-message-items > *').length,
    composerTop: Math.round(cr.top), dockBottom: dr ? Math.round(dr.bottom) : null,
    focused: document.activeElement ? (document.activeElement.tagName + ':' + (document.activeElement.className || document.activeElement.textContent || '').slice(0, 30)) : null,
    rows: [...document.querySelectorAll('.choice-reply-receipt')].map((row) => ({ id: row.getAttribute('data-choice-id'), text: row.textContent.trim(), outcome: row.querySelector('.choice-reply-outcome')?.textContent.trim() ?? row.textContent.trim(), question: row.querySelector('.choice-reply-question')?.textContent ?? row.getAttribute('title'), h: Math.round(row.getBoundingClientRect().height), top: Math.round(row.getBoundingClientRect().top), bottom: Math.round(row.getBoundingClientRect().bottom), inViewport: row.getBoundingClientRect().top >= 0 && row.getBoundingClientRect().bottom <= window.innerHeight, vh: window.innerHeight, afterBubble: (() => { const bubble = row.closest('article')?.querySelector('.turn-user-frame'); return !!bubble && !!(bubble.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING); })(), inFrame: !!row.closest('.turn-assistant-frame'), inDock: !!row.closest('.pending-interaction-dock'), inBubble: !!row.closest('.turn-user-frame'), card: row.classList.contains('choice-card') })),
    overflowX: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;

async function main() {
  const language = process.env.STACK_LANG ?? "zh";
  const width = Number(process.env.STACK_WIDTH ?? 1280);
  const theme = process.env.STACK_THEME ?? "dark";
  const narrow = width <= 720;
  const host = await startHost();
  host.setSnapshot(makeSnapshot([choiceN(1), choiceN(2), choiceN(3)]));
  let browser;
  try {
    browser = await startBrowser(host.url, language, width, theme);
console.log("STEP ① one-open");
    // ① Three pending questions: one open, two counted; the head reads 1 / 3 · 2 more.
    let s = await waitFor(async () => { const v = await browser.evaluate(state); return v.openIds.length === 1 && v; }, "one card open");
    assert(s.dockCount === 1 && s.openIds[0] === "choice-1" && s.queue.length === 2 && /1 \/ 3/.test(s.headText) && /2/.test(s.headText), `one open, two counted: ${JSON.stringify(s)}`);
    assert(!(await browser.evaluate(`document.querySelector('[data-choice-id="choice-2"] .choice-option')`)), "waiting questions render no controls");
    // ④ Height caps: 1280 → min(44dvh,360px), ≤720 → min(40dvh,300px); never over the composer.
    // 900px viewport: 44dvh = 396 > 360 and 40dvh = 360 > 300, so the px cap is the computed max-height.
    assert(s.dockMax === (narrow ? "300px" : "360px"), `height cap at ${width}: ${s.dockMax}`);
    assert(s.dockH <= (narrow ? 300 : 360) && s.dockBottom <= s.composerTop + 1 && !s.overflowX, `dock stays above the composer: ${JSON.stringify(s)}`);
    // No choice command from rendering.
    assert(!host.commands.some((command) => command.type === "choice_confirm"), "rendering sends no choice command");

console.log("STEP ② answer");
    // ② Answer the open card: one command, the card locks, and the NEXT card appears
    // only after the Host publishes the terminal state (not on the click).
    await browser.evaluate(`document.querySelector('.pending-interaction-dock [data-choice-id="choice-1"] .choice-option:nth-child(2) input').click()`);
    const press = async (key, code, keyCode, text) => {
      for (const type of ["keyDown", "keyUp"]) await browser.call("Input.dispatchKeyEvent", {
        type, key, code, windowsVirtualKeyCode: keyCode, nativeVirtualKeyCode: keyCode,
        ...(type === "keyDown" && text ? { text, unmodifiedText: text } : {}),
      });
    };
    const focusAfterFrames = () => browser.evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(document.activeElement?.tagName))))`);
    await browser.evaluate(`document.querySelector('.pending-interaction-dock [data-choice-id="choice-1"] .choice-actions .primary').focus()`);
    await press("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(state)).openIds[0] === "choice-1" && (await browser.evaluate(`document.querySelector('.pending-interaction-dock [data-choice-id="choice-1"]')?.getAttribute('aria-busy')`)) === "true", "card locked while pending");
    s = await browser.evaluate(state);
    assert(s.openIds[0] === "choice-1" && s.queue.length === 2, `the click alone does not advance: ${JSON.stringify(s)}`);
    const confirms = host.commands.filter((command) => command.type === "choice_confirm");
    assert(confirms.length === 1 && confirms[0].option_index === 1, "Enter sends exactly one choice_confirm for the selected option");
    assert(!Object.hasOwn(confirms[0], "origin_command_id"), "Choice submission has no origin field");
    await browser.evaluate(`document.activeElement.blur()`);
console.log("STEP ② host-answered");
    host.send({ type: "choice_updated", choice: choiceN(1, { state: "answered", answer: { option_index: 1 } }) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.openIds[0] === "choice-2" && v; }, "next card after the Host terminal state");
    assert(s.queue.length === 1 && s.queue[0].startsWith("3") && /2 \/ 3/.test(s.headText) && s.rows.filter((row) => row.id === "choice-1").length === 1 && s.rows[0].afterBubble && !s.rows[0].inDock && !s.rows[0].inBubble && !s.rows[0].card && s.rows[0].inViewport, `Host-published answer: progress counts the answered one, next opens, one bare receipt in the asking turn, in view, no reply entry in this fixture: ${JSON.stringify(s.rows)}`);
    assert(await focusAfterFrames() === "BODY", "rendering the next question does not assign focus");
    // Starting from the dock toggle, use real Tab and Space to operate the
    // next card, and real Tab to reach its confirm control without submitting.
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').focus()`);
    await press("Tab", "Tab", 9);
    assert(await browser.evaluate(`document.activeElement.matches('.pending-interaction-dock [data-choice-id="choice-2"] input[type=radio]')`), "Tab reaches the next question's radio group");
    await press(" ", "Space", 32, " ");
    assert(await browser.evaluate(`document.activeElement.checked`), "Space selects a next-question option");
    await press("Tab", "Tab", 9);
    assert(await browser.evaluate(`document.activeElement.matches('.pending-interaction-dock [data-choice-id="choice-2"] .primary:not(:disabled)')`), "Tab reaches the enabled next-question confirm button");
    assert(!host.commands.some((command) => command.type === "choice_confirm" && command.choice_id === "choice-2"), "the next card sends nothing by itself");

console.log("STEP ⑤ receipt");
    // ⑤ The receipt: the question as text, the outcome under it, no card frame, bilingual copy.
    const row = s.rows[0];
    const expectText = language === "zh" ? "已选：选项乙1" : "You chose: 选项乙1";
    assert(row.outcome === expectText && row.question === "第 1 个问题：要用哪个目录？" && row.h <= (narrow ? 72 : 56), `receipt copy/question/height: ${JSON.stringify(row)}`);
    // A long outcome wraps to at most two lines on narrow screens; the full copy stays in the title.
    host.send({ type: "choice_updated", choice: choiceN(3, { state: "cancelled", answer: { option_index: 0 }, question: "第 3 个问题" }) });
    const longRow = await waitFor(async () => { const v = await browser.evaluate(`(() => { const row = document.querySelector('.choice-reply-receipt[data-choice-id="choice-3"]'); return row ? { h: Math.round(row.getBoundingClientRect().height), outcome: row.querySelector('.choice-reply-outcome')?.textContent.trim(), question: row.querySelector('.choice-reply-question')?.textContent } : null; })()`); return v && v; }, "long undelivered receipt", 15000);
    assert(longRow.h <= (narrow ? 96 : 72) && (language === "zh" ? /未能送达/ : /could not be delivered/).test(longRow.outcome) && longRow.question === "第 3 个问题", `a long outcome stays compact: ${JSON.stringify(longRow)}`);
    host.send({ type: "choice_updated", choice: choiceN(3, { state: "pending" }) });
    { const cs = await browser.evaluate(`(() => { const row = document.querySelector('.choice-reply-receipt[data-choice-id="choice-1"]'); const cs = getComputedStyle(row); return { border: cs.borderStyle, bg: cs.backgroundColor, heading: !!row.querySelector('h2'), options: !!row.querySelector('.choice-option') }; })()`); assert(cs.border === "none" && cs.bg === "rgba(0, 0, 0, 0)" && !cs.heading && !cs.options, `receipt has no frame: ${JSON.stringify(cs)}`); }

console.log("STEP ⑤b recorded reply in a long live stream");
    // ⑤b The real Host shape in THIS 900-action geometry: the user answers the waiting
    //    question from the dock; the Host records a reply entry (`command_id: choice:{turn}:{card}`)
    //    on the long working Turn and publishes the settled card. The one receipt must be
    //    in the viewport next to the live action (the work-stream echo at its chronological
    //    place), not only in the bubble at the top of the Turn, thousands of pixels up.
    const longTurn = makeSnapshot([]).sessions[0].turns.find((candidate) => candidate.turn_id === TURN_WORK);
    const advance = progressEvent(3000);
    advance.created_at_ms = now + 200;
    host.send({ type: "turn_updated", session_id: SESSION, turn: { ...longTurn, events: [...longTurn.events, advance] } });
    await waitFor(() => browser.evaluate(`document.body.innerText.includes('进度 3000：')`), "new activity without reply entry");
    assert(!(await browser.evaluate(state)).rows.length, "later activity alone clears unanchored feedback");
    longTurn.events.push(advance);
    //    (The waiting `choice-3` is answered from the dock's queue; the open `choice-2`
    //    stays open so the following decision step still sees the same stack.)
    const recordedText = "第 3 个问题：要用哪个目录？\n用户选择了第 1 项：选项甲3";
    host.send({ type: "turn_updated", session_id: SESSION, turn: { ...longTurn, user_entries: [
      ...longTurn.user_entries,
      { kind: "supplement", text: recordedText, created_at_ms: now + 500, command_id: `choice:${TURN_WORK}:choice-3` },
    ] } });
    host.send({ type: "choice_updated", choice: choiceN(3, { state: "answered", answer: { option_index: 0 } }) });
    const recorded = await waitFor(async () => {
      const v = await browser.evaluate(`(() => {
        const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]');
        const receipts = [...(turn?.querySelectorAll('[data-choice-receipt]') ?? [])];
        const target = receipts.find((node) => node.dataset.choiceId === 'choice-3');
        const r = target?.getBoundingClientRect();
        const bubble = turn?.querySelector('.turn-user-frame');
        return {
          receipts: receipts.length,
          target: !!target,
          inEcho: !!target?.closest('.turn-stream-tools .turn-work-item.user-supplement'),
          inBubble: !!target?.closest('.turn-user-frame'),
          inViewport: !!r && r.top >= 0 && r.bottom <= window.innerHeight,
          outcome: target?.querySelector('.choice-reply-outcome')?.textContent.trim() ?? null,
          verbatimInBubble: [...(bubble?.querySelectorAll('.user-plain-text') ?? [])].some((node) => node.textContent === ${JSON.stringify(recordedText)}),
          bubbleTop: bubble ? Math.round(bubble.getBoundingClientRect().top) : null,
          composerTop: Math.round(document.querySelector('.composer textarea').getBoundingClientRect().top),
        };
      })()`);
      return v.target && v.inViewport && /已选：选项甲3|You chose: 选项甲3/.test(v.outcome ?? "") && v; }, "recorded reply receipt in the live stream, in view");
    assert(recorded.receipts === 1 && recorded.inEcho && !recorded.inBubble && /已选：选项甲3|You chose: 选项甲3/.test(recorded.outcome ?? "") && !recorded.verbatimInBubble, `one receipt at the stream echo, none in the bubble: ${JSON.stringify(recorded)}`);
    assert(recorded.bubbleTop !== null && recorded.bubbleTop < 0, `discriminating geometry: the bubble (top ${recorded.bubbleTop}) is off-screen while the receipt is in view`);
    { const echo = await browser.evaluate(`(() => { const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]'); const row = document.querySelector('.turn-stream-tools .turn-work-item.user-supplement:has([data-choice-receipt][data-choice-id="choice-3"])'); const button = row?.querySelector('.user-message-delete'); const bubbleEntries = [...turn.querySelectorAll('.turn-user-frame .turn-user-entry')]; return { rows: document.querySelectorAll('.turn-stream-tools .turn-work-item.user-supplement').length, deleteButton: !!button, deleteDisabled: button?.disabled ?? null, anchors: turn.querySelectorAll('[data-user-message-anchor]').length, bubbleEntries: bubbleEntries.length, emptyBubbleEntries: bubbleEntries.filter((node) => node.textContent.trim() === "").length, bubbleDeleteButtons: turn.querySelectorAll('.turn-user-frame .user-message-delete').length, allDeleteButtons: turn.querySelectorAll('.user-message-delete').length }; })()`); assert(echo.rows === 1 && echo.deleteButton && echo.deleteDisabled === true && echo.anchors === 1, `one echo row with the receipt, its delete locked while the Turn works, one history anchor: ${JSON.stringify(echo)}`);
      // The bubble keeps only the task entry: no empty wrapper, no second delete control for the reply.
      assert(echo.bubbleEntries === 1 && echo.emptyBubbleEntries === 0 && echo.bubbleDeleteButtons === 1 && echo.allDeleteButtons === 2, `bubble shows only the task; exactly one delete per rendered user text: ${JSON.stringify(echo)}`); }
    // Later work still belongs to the active Turn. A recorded reply stays at its
    // own sequence; neither an old bare outcome nor an evicted reply is a footer.
    const settled = [choiceN(1, { state: "answered", answer: { option_index: 1 } }), choiceN(2),
      choiceN(3, { state: "answered", answer: { option_index: 0 } })];
    const waitEvent = { ...toolEvent(3100), created_at_ms: now + 600, timeline_seq: 3100 };
    waitEvent.payload.payload = { action: "wait_event", action_id: "wait-3100", status: "completed",
      input: { expect_event: "等待下一步", timeout_secs: 60 } };
    const reply = { kind: "supplement", text: recordedText, created_at_ms: now + 500,
      command_id: `choice:${TURN_WORK}:choice-3`, timeline_seq: 3099 };
    const later = { ...longTurn, user_entries: [...longTurn.user_entries, reply], events: [...longTurn.events, waitEvent] };
    const update = () => host.send({ type: "turn_updated", session_id: SESSION, turn: later });
    update();
    await waitFor(() => browser.evaluate(`!!document.querySelector('.wait-event-tool-icon')`), "later wait in the live Turn");
    const position = await browser.evaluate(`(() => {
      const receipts = [...document.querySelectorAll('[data-choice-receipt]')];
      const wait = document.querySelector('.wait-event-tool-icon');
      return receipts.map(row => [row.dataset.choiceId, !!(row.compareDocumentPosition(wait) & Node.DOCUMENT_POSITION_FOLLOWING)]);
    })()`);
    assert(JSON.stringify(position) === JSON.stringify([["choice-3", true]]), `only the recorded reply precedes wait_event: ${JSON.stringify(position)}`);
    // Fill the 200-entry Host window, then slide one slot past the recorded reply.
    const newer = Array.from({ length: 200 }, (_, i) => ({ kind: "supplement", text: `window-${i}`,
      created_at_ms: now + 700 + i, timeline_seq: 3101 + i }));
    later.user_entries = [reply, ...newer.slice(0, 199)];
    update();
    await waitFor(() => browser.evaluate(`document.body.innerText.includes('window-198')`), "full reply window");
    assert((await browser.evaluate(state)).rows.length === 1, "recorded receipt retained at window boundary");
    later.user_entries = newer;
    update();
    await waitFor(() => browser.evaluate(`document.body.innerText.includes('window-199')`), "reply evicted");
    assert(!(await browser.evaluate(state)).rows.length, "evicted reply cannot become a trailing receipt");
    const replay = makeSnapshot(settled);
    replay.sessions[0].turns[1] = later;
    host.setSnapshot(replay);
    await host.reload(browser, `document.body.innerText.includes('window-199')`);
    host.send({ type: "choice_updated", choice: settled[2] });
    for (const n of [3301, 3302]) {
      later.events.push({ ...progressEvent(n), created_at_ms: now + n, timeline_seq: n });
      update();
      await waitFor(() => browser.evaluate(`document.body.innerText.includes('进度 ${n}：')`), `later progress ${n}`);
      const view = await browser.evaluate(state);
      assert(!view.rows.length && view.openIds[0] === "choice-2", "no recap on replay; pending question stays actionable");
    }
    console.log("PASS active Choice: wait_event, 200-entry eviction, reload, replay and later work");
    // Restore the stack the following steps expect: choice-3 waits again.
    host.send({ type: "choice_updated", choice: choiceN(3, { state: "pending" }) });
    await waitFor(async () => { const v = await browser.evaluate(state); return /2 \/ 3/.test(v.headText) && v.queue.length === 1 && v; }, "choice-3 waiting again");
console.log("STEP ⑥ decision");
    // ⑥ Decisions untouched: a runtime request keeps its card and reply path in the same dock.
    host.send({ type: "core_topic", session_id: SESSION, turn_id: TURN_WORK, turn_event_id: "tev-1", event: { session_id: SESSION, worker_id: "worker-1", context_id: "context-1", topic: { name: "core.user.approval.request" }, state: { name: "waiting_user" }, payload: { request_id: "req-1", request: { message: "允许修改当前 Agent 的推理强度吗？" } } } });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.openIds.some((id) => /Decision required/.test(id)) && v; }, "decision card in the dock");
    // Decisions are untouched: every runtime request keeps its full card beside the question stack.
    assert(s.openIds[0] === "Decision required" && s.openIds.length === 2 && s.openIds[1] === "choice-2" && /2 \/ 3/.test(s.headText) && s.queue.length === 1 && s.queue[0].startsWith("3"), `the runtime request keeps its card; the question stack is unchanged: ${JSON.stringify(s)}`);
    { const card = await browser.evaluate(`(() => { const card = document.querySelector('.pending-interaction-dock .inline-decision'); return { eyebrow: card.querySelector('.eyebrow').textContent.trim(), buttons: [...card.querySelectorAll('button')].map((b) => b.textContent.trim()), detail: card.querySelector('pre')?.textContent ?? "" }; })()`); assert(card.eyebrow.startsWith("RUNTIME REQUEST") && card.detail.includes("允许修改当前 Agent 的推理强度吗？") && card.buttons.join("|") === "Deny|Allow", `the decision card keeps its own chrome and actions: ${JSON.stringify(card)}`); }
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .inline-decision .decision-actions .primary').click()`);
    await waitFor(() => host.commands.find((command) => command.type === "decision_reply" || command.decision === "accept"), "decision reply sent");
console.log("STEP ③ queue-fold");
    // ③ Queue one item while a question waits: the dock folds once (32px); a
    // later queue change does not unfold; a manual toggle wins; the fold
    // survives a reload (hello snapshot); draining the queue unfolds an auto fold.
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(1)]) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "true" && v; }, "auto-fold on queue");
    assert(s.dockH <= 33 && s.openIds.length === 0 && s.toggleLabel === "false" && s.dockBottom <= s.composerTop + 1, `folded dock is one line: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(1), QUEUE_ITEM(2)]) });
    await new Promise((r) => setTimeout(r, 400));
    assert((await browser.evaluate(state)).folded === "true", "a later queue change keeps it folded");
    // Draining unfolds (the fold was automatic); the mark stays with the turn,
    // so a second queue in the same turn never folds again.
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "false" && v; }, "auto fold undone when the queue drains");
    assert(s.openIds[0] === "Decision required" && s.openIds[1] === "choice-2", `the same stack after the auto unfold: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(3)]) });
    await new Promise((r) => setTimeout(r, 400));
    s = await browser.evaluate(state);
    assert(s.folded === "false", `a second queue in the same turn does not fold again: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    await new Promise((r) => setTimeout(r, 200));
    // Leave it folded for the manual-toggle checks below.
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`);
    await waitFor(async () => (await browser.evaluate(state)).folded === "true", "folded before the manual-toggle checks");
console.log("STEP ③ manual-toggle");
    // Manual toggle. A queued message arrives first so the unfold below is
    // tested against a non-empty queue with no further event.
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(3)]) });
    await waitFor(async () => (await browser.evaluate(state)).msgQueue >= 1, "queued message listed before the manual unfold");
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`);
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "false" && v; }, "manual unfold");
    assert(s.openIds.length === 2 && s.openIds[1] === "choice-2" && s.queue.length === 1 && s.dockH > 33, `unfold shows the same cards: ${JSON.stringify(s)}`);
    // The queue is still non-empty and no new queue event arrives: the user's
    // unfold holds for the rest of this turn — no immediate re-fold.
    await new Promise((r) => setTimeout(r, 500));
    s = await browser.evaluate(state);
    assert(s.folded === "false" && s.msgQueue >= 1, `a manual unfold is not undone by the still-pending queue: ${JSON.stringify(s)}`);
    assert(JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`)).autoTurn[SESSION] === undefined, "the manual unfold drops the automatic mark");
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`);
    await waitFor(async () => (await browser.evaluate(state)).folded === "true", "manual fold");
console.log("STEP ③ reload-auto");
    // Reload while an automatic fold is in effect (no manual fold): the fold
    // and its origin are both remembered, so an empty queue from the Host
    // unfolds the dock — not a timeout. Start from the user's unfolded state
    // (the turn already auto-folded once, so this needs a fresh turn).
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`); // manual unfold → clears the manual mark
    await waitFor(async () => (await browser.evaluate(state)).folded === "false", "unfolded before the auto reload case");
    assert(JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`)).manual.length === 0, "no manual mark before an automatic fold");
    // Drain the manual-toggle step's queue before the turn ends: the next turn
    // must start from an empty queue, or its first queued item would be the
    // handoff turn's legitimate first fold instead of the reload case below.
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    await waitFor(async () => (await browser.evaluate(state)).msgQueue === 0, "queue drained before the turn ends");
    await new Promise((r) => setTimeout(r, 300));
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN_WORK, outcome: { message_id: null, completion: {}, text: "" } });
    const TURN_AUTO = "web_turn_auto";
    host.send({ type: "turn_started", session_id: SESSION, context_id: "context-1", worker_id: "worker-1", turn: { turn_id: TURN_AUTO, state: "working", created_at_ms: now + 2000, user_entries: [{ kind: "task", text: "自动折叠轮", created_at_ms: now + 2000 }], events: [], final_answer: null, completion: null } });
    host.send({ type: "choice_updated", choice: choiceN(7, { turn_id: TURN_AUTO, id: "choice-7" }) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.openIds[0] === "choice-7" && v; }, "auto-reload turn's question docked", 15000);
    assert(s.folded === "false", `the auto-reload turn starts unfolded: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(5)]) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "true" && v; }, "auto fold for the reload case");
    assert(s.dockH <= 33, `auto fold for the reload case: ${JSON.stringify(s)}`);
    // Capacity: the fold memory is bounded per Agent. Seed it with a full set
    // of other Agents' turn marks so the active Agent's automatic fold is the
    // one that must survive eviction — with its source turn, or nothing could
    // ever unfold it after a reload.
    const CAPACITY = 64;
    const seed = JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`));
    const others = Object.fromEntries(Array.from({ length: CAPACITY }, (_, i) => [`agent-${i}`, `agent-${i}\u0000turn-old`]));
    await browser.evaluate(`localStorage.setItem('timem-web-dock-fold-v1', JSON.stringify({ folded: ${JSON.stringify(seed.folded)}, manual: ${JSON.stringify(seed.manual)}, autoTurn: ${JSON.stringify(others)}, manualTurn: {} }))`);
    host.setSnapshot(makeSnapshot([choiceN(7, { turn_id: TURN_AUTO, id: "choice-7" })], [], TURN_AUTO));
    await host.reload(browser, readyAfterReload);
    await waitFor(async () => { const v = await browser.evaluate(state); return (v.openIds[0] === "choice-7" || v.folded === "true") && v; }, "question docked after the capacity seed");
    const seeded = JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`));
    assert((await browser.evaluate(state)).folded === "false", `a seeded fold without its source must not hide the question after a reload: ${JSON.stringify(await browser.evaluate(state))}`);
    // The reload re-persses the seed with the active Agent taking one slot of
    // the bounded memory: one other Agent's mark is evicted, and the active
    // Agent's stale fold (seeded without its source) is self-healed away.
    assert(Object.keys(seeded.autoTurn).length === CAPACITY - 1 && seeded.folded.length === 0, `seed restored as stored: ${JSON.stringify({ folded: seeded.folded, marks: Object.keys(seeded.autoTurn).length })}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(5)]) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "true" && v; }, "auto fold at full capacity");
    const persisted = await waitFor(async () => { const d = JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`)); return d.folded.includes(SESSION) && d; }, "the automatic fold at full capacity is persisted");
    assert(persisted.autoTurn[SESSION] === `${SESSION}\u0000${TURN_AUTO}`, `the active Agent keeps its source turn at full capacity: ${JSON.stringify(persisted)}`);
    assert(Object.keys(persisted.autoTurn).length <= CAPACITY, `still bounded: ${Object.keys(persisted.autoTurn).length}`);
    host.setSnapshot(makeSnapshot([choiceN(7, { turn_id: TURN_AUTO, id: "choice-7" })], [QUEUE_ITEM(5)], TURN_AUTO));
    await host.reload(browser, readyAfterReload);
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.dockCount === 1 && v; }, "dock restored after reload (auto)");
    assert(s.folded === "true" && s.dockH <= 33, `auto fold remembered across reload: ${JSON.stringify(s)}`);
    const restoredStore = JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`));
    assert(restoredStore.autoTurn[SESSION] === `${SESSION}\u0000${TURN_AUTO}`, `the source survives the reload: ${JSON.stringify(restoredStore)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    await new Promise((r) => setTimeout(r, 800));
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "false" && v; }, "an empty queue unfolds an automatic fold after reload");
    assert(s.dockH > 33, `unfolded after reload: ${JSON.stringify(s)}`);
    // The same turn has already auto-folded: queueing again does not fold.
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(6)]) });
    await new Promise((r) => setTimeout(r, 400));
    assert((await browser.evaluate(state)).folded === "false", "still once per turn after a reload");
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    // Second reload in the same turn after the automatic unfold: the memory
    // keeps "already auto-folded this turn" although nothing is folded now.
    const storedBeforeSecondReload = JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`));
    assert(storedBeforeSecondReload.folded.length === 0 && storedBeforeSecondReload.autoTurn[SESSION] !== undefined, `an unfolded dock keeps its turn mark: ${JSON.stringify(storedBeforeSecondReload)}`);
    host.setSnapshot(makeSnapshot([choiceN(7, { turn_id: TURN_AUTO, id: "choice-7" })], [], TURN_AUTO));
    await host.reload(browser, readyAfterReload);
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.dockCount === 1 && v; }, "dock restored after the second reload");
    assert(s.folded === "false", `an unfolded dock stays unfolded across the second reload: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(7)]) });
    await new Promise((r) => setTimeout(r, 500));
    s = await browser.evaluate(state);
    assert(s.folded === "false" && s.msgQueue >= 1, `the same turn does not auto-fold again after a double reload: ${JSON.stringify(s)}`);
console.log("STEP ③ reload-manual");
    // Reload while a manual fold is in effect: an empty queue keeps it folded.
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`); // manual fold
    await waitFor(async () => (await browser.evaluate(state)).folded === "true", "manual fold for the reload case");
    host.setSnapshot(makeSnapshot([choiceN(7, { turn_id: TURN_AUTO, id: "choice-7" })], [QUEUE_ITEM(7)], TURN_AUTO));
    await host.reload(browser, readyAfterReload);
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.dockCount === 1 && v; }, "dock restored after reload (manual)");
    assert(s.folded === "true" && s.dockH <= 33, `manual fold remembered across reload: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    await new Promise((r) => setTimeout(r, 400));
    assert((await browser.evaluate(state)).folded === "true", "a manual fold survives the queue draining after reload");
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`);
    await waitFor(async () => (await browser.evaluate(state)).folded === "false", "manual unfold after drain");
    // A new turn starts clean: its first queue folds the dock once more.
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN_AUTO, outcome: { message_id: null, completion: {}, text: "" } });
    const TURN_NEXT = "web_turn_next";
    host.send({ type: "turn_started", session_id: SESSION, context_id: "context-1", worker_id: "worker-1", turn: { turn_id: TURN_NEXT, state: "working", created_at_ms: now + 1000, user_entries: [{ kind: "task", text: "下一轮", created_at_ms: now + 1000 }], events: [], final_answer: null, completion: null } });
    host.send({ type: "choice_updated", choice: choiceN(9, { turn_id: TURN_NEXT, id: "choice-9" }) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.openIds[0] === "choice-9" && v; }, "next turn's question docked");
    assert(s.folded === "false", `the next turn starts unfolded: ${JSON.stringify(s)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(4)]) });
    s = await waitFor(async () => { const v = await browser.evaluate(state); return v.folded === "true" && v; }, "the next turn folds on its first queue");
    assert(s.dockH <= 33, `the next turn's fold is one line: ${JSON.stringify(s)}`);
    const dockStore = async () => JSON.parse(await browser.evaluate(`localStorage.getItem('timem-web-dock-fold-v1')`));
    const startTurn = (turnId, text) => {
      host.send({ type: "turn_started", session_id: SESSION, context_id: "context-1", worker_id: "worker-1", turn: { turn_id: turnId, state: "working", created_at_ms: now + 3000, user_entries: [{ kind: "task", text, created_at_ms: now + 3000 }], events: [], final_answer: null, completion: null } });
    };
    const handoff = async (fromTurn, turnId, text, choiceId) => {
      host.send({ type: "turn_finished", session_id: SESSION, turn_id: fromTurn, outcome: { message_id: null, completion: {}, text: "" } });
      startTurn(turnId, text);
      host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
      await waitFor(() => browser.evaluate(`document.querySelectorAll('.queued-message-items > *').length === 0`), `${turnId}: queue drained`, 15000);
      host.send({ type: "choice_updated", choice: choiceN(Number(choiceId.split("-")[1]), { turn_id: turnId, id: choiceId }) });
      // Wait for the next turn's working frame, then for its question. Folded
      // state is asserted by the caller, so a stale fold is reported as such
      // rather than as a missing card.
      await waitFor(() => browser.evaluate(`!!document.querySelector('[data-session-timeline-active="true"] article.turn-interaction.active[data-turn-id="${turnId}"]')`), `${turnId}: working frame rendered`, 15000);
      return waitFor(async () => { const v = await browser.evaluate(state); return (v.openIds[0] === choiceId || v.folded === "true") && v.msgQueue === 0 && v; }, `${turnId}: the next turn's question docked with an empty queue`, 15000);
    };
console.log("STEP ③ turn-handoff auto");
    // The turn ends while an automatic fold is in effect (no manual fold): the
    // fold dies with the turn, so the next turn's first question is not hidden.
    assert(s.folded === "true", `handoff starts from an automatic fold: ${JSON.stringify(s)}`);
    assert((await dockStore()).manual.length === 0, "no manual mark before the automatic handoff");
    s = await handoff(TURN_NEXT, "web_turn_handoff_auto", "交接轮（自动）", "choice-10");
    assert(s.folded === "false" && s.dockH > 33, `an automatic fold does not survive its turn: ${JSON.stringify(s)}`);
    const afterAuto = await dockStore();
    assert(afterAuto.folded.length === 0 && afterAuto.manual.length === 0 && afterAuto.autoTurn[SESSION] === undefined && afterAuto.manualTurn[SESSION] === undefined, `clean store after the automatic handoff: ${JSON.stringify(afterAuto)}`);
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([QUEUE_ITEM(6)]) });
    await waitFor(async () => (await browser.evaluate(state)).folded === "true", "the handoff turn still folds on its first queue");
    host.send({ type: "message_queue_updated", session_id: SESSION, message_queue: queueWith([]) });
    await waitFor(async () => (await browser.evaluate(state)).folded === "false", "the handoff turn unfolds when its queue drains");
console.log("STEP ③ turn-handoff manual");
    // The turn ends while the user's own fold is in effect: it survives the
    // handoff, and the next turn's question stays folded until the user opens it.
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').click()`); // manual fold on an empty queue
    await waitFor(async () => (await browser.evaluate(state)).folded === "true", "manual fold for the handoff case");
    assert((await dockStore()).manual.includes(SESSION), "manual mark before the manual handoff");
    s = await handoff("web_turn_handoff_auto", "web_turn_handoff_manual", "交接轮（手动）", "choice-11");
    assert(s.folded === "true" && s.dockH <= 33 && s.toggleLabel === "false", `the user's fold survives the turn handoff: ${JSON.stringify(s)}`);
    const afterManual = await dockStore();
    assert(afterManual.manual.includes(SESSION) && afterManual.folded.includes(SESSION) && afterManual.manualTurn[SESSION] === undefined, `manual fold kept, turn marks cleared: ${JSON.stringify(afterManual)}`);
    await new Promise((r) => setTimeout(r, 500));
    assert((await browser.evaluate(state)).folded === "true", "the handoff turn stays folded without a queue event");
    await browser.evaluate(`document.querySelector('.pending-interaction-dock .dock-toggle').focus()`);
    await press("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(state)).folded === "false", "keyboard unfolds dock after the handoff");
    // A live transition while the user is composing does not steal the input.
    const turnId = "web_turn_handoff_manual";
    await browser.evaluate(`document.querySelector('.composer textarea').focus()`);
    host.send({ type: "choice_updated", choice: choiceN(12, { turn_id: turnId }) });
    host.send({ type: "choice_updated", choice: choiceN(11, { turn_id: turnId, state: "timed_out" }) });
    await waitFor(async () => (await browser.evaluate(state)).openIds[0] === "choice-12", "next question after timeout");
    assert(await browser.evaluate(`document.activeElement === document.querySelector('.composer textarea')`), "terminal projection keeps composer focus");
    console.log(`PASS choice-stack acceptance language=${language} width=${width} theme=${theme}`);
  } finally {
    if (browser) await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(`FAIL choice-stack acceptance: ${error.stack ?? error}`); process.exit(1); });
