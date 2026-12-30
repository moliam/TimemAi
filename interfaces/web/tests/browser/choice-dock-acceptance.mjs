// Choice-dock acceptance: a question posted inside a long working turn is
// rendered by the dock above the composer (the turn frame would be pushed
// tens of thousands of pixels above the viewport by the streamed work), stays
// clickable, sends exactly one `choice_confirm`, leaves the dock when answered
// (one bare receipt in the asking turn, no work header) or when the turn ends
// (only still-open questions follow the answer), and
// is restored from the hello snapshot after a reload.
// Env: DOCK_LANG zh|en, DOCK_WIDTH/DOCK_HEIGHT px, DOCK_THEME dark|light, DOCK_ACTIONS,
// TIMEM_WEB_DIST, TIMEM_WEB_SHOTS. Runs the built dist through a scripted host.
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
function makeSnapshot(choices) {
  const events = [];
  for (let i = 0; i < ACTION_COUNT; i += 1) { events.push(toolEvent(i)); if (i % 3 === 0) events.push(progressEvent(i)); }
  const longTurn = { turn_id: TURN_WORK, state: "working", created_at_ms: now - 60_000,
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
      attachments: [], roles: [], messages: [], turns: [{ ...longTurn, turn_id: TURN_OLD, state: "finished", final_answer: "上一轮答复。", completion: { stop_reason: "EndTurn" }, events: [] }, longTurn], history_before_cursor: null, history_has_more: false, active_turn_id: TURN_WORK, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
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
    peer.send({ type: "hello", snapshot, event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands,
    setSnapshot(next) { snapshot = next; eventSeq = 0; },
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
async function startBrowser(url, language, width, height, theme) {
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
    await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem('timem-web-locale-v1', ${JSON.stringify(language)}); localStorage.setItem('timem-web-appearance-v1', JSON.stringify({ theme: ${JSON.stringify(theme)} }));` });
    await call("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width <= 720 });
    if (width <= 720) await call("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 1 });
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


const geometry = `(() => {
  const all = [...document.querySelectorAll('.choice-card[data-choice-id="choice-1"], .choice-reply-receipt[data-choice-id="choice-1"]')];
  const cards = all.map((card) => { const r = card.getBoundingClientRect(); const inDock = !!card.closest('.pending-interaction-dock'); const inFrame = !!card.closest('.turn-assistant-frame'); return { inDock, inFrame, top: Math.round(r.top), bottom: Math.round(r.bottom), w: Math.round(r.width), h: Math.round(r.height), inViewport: r.top >= 0 && r.bottom <= window.innerHeight }; });
  const dock = document.querySelector('.pending-interaction-dock');
  const composer = document.querySelector('.composer textarea');
  const cr = composer.getBoundingClientRect(); const dr = dock ? dock.getBoundingClientRect() : null;
  const dscroll = document.querySelector('.pending-interaction-dock-scroll');
  const frame = document.querySelector('[data-turn-id="${TURN_WORK}"] .turn-assistant-frame');
  return { cards, dockCount: document.querySelectorAll('.pending-interaction-dock').length, dock: dr ? { top: Math.round(dr.top), bottom: Math.round(dr.bottom), h: Math.round(dr.height), maxH: getComputedStyle(dock).maxHeight } : null, dockScroll: dscroll ? { scrollH: dscroll.scrollHeight, clientH: dscroll.clientHeight, overflowY: getComputedStyle(dscroll).overflowY } : null, composer: { top: Math.round(cr.top), bottom: Math.round(cr.bottom) }, frameTop: frame ? Math.round(frame.getBoundingClientRect().top) : null, vh: window.innerHeight, overflowX: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1 };
})()`;
const cardState = `(() => {
  const card = document.querySelector('.pending-interaction-dock .choice-card[data-choice-id="choice-1"]') || document.querySelector('.choice-card[data-choice-id="choice-1"], .choice-reply-receipt[data-choice-id="choice-1"]');
  if (!card) return null;
  const r = card.getBoundingClientRect();
  const turnEl = card.closest('[data-turn-id]'); const answer = turnEl?.querySelector('.turn-final-delivery, .turn-answer');
  return { inDock: !!card.closest('.pending-interaction-dock'), inFrame: !!card.closest('.turn-assistant-frame'), afterAnswer: !!answer && !!(answer.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING), visible: r.width > 0 && r.height > 0,
    text: card.textContent, options: [...card.querySelectorAll('.choice-option')].map((label) => ({ text: label.textContent.trim(), checked: label.querySelector('input').checked, disabled: label.querySelector('input').disabled })),
    confirm: (() => { const b = card.querySelector('.choice-actions .primary'); return b ? { disabled: b.disabled } : null; })(),
    result: card.querySelector('.choice-card-result')?.textContent ?? (card.querySelector('.choice-reply-outcome')?.textContent.trim() ?? null) };
})()`;

const CONFIRM = '.pending-interaction-dock .choice-card .choice-actions .primary';
const STOP = '.composer .stop-button';
const DOCK_TOGGLE = '.pending-interaction-dock .dock-toggle';
const OPTION = '.pending-interaction-dock .choice-option:nth-child(2)';
const target = (browser, selector, scroll = false) => browser.evaluate(`(() => {
  const node = document.querySelector(${JSON.stringify(selector)});
  if (!node) return null;
  if (${scroll}) node.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  const { x, y, width, height } = node.getBoundingClientRect();
  const center = { x: x + width / 2, y: y + height / 2 };
  const points = [center, ...[y + 4, y + height - 4].flatMap(py => [x + 4, x + width - 4].map(px => ({ x: px, y: py })))];
  return { x, y, width, height, center, text: node.textContent.trim(), disabled: !!node.disabled,
    hit: points.map(p => node.contains(document.elementFromPoint(p.x, p.y))),
    theme: document.documentElement.dataset.theme,
    foreground: getComputedStyle(node).color, fill: getComputedStyle(node).backgroundColor };
})()`);
const activate = async (browser, point, touch, clickCount = 1) => {
  if (touch) {
    await browser.call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] });
    await browser.call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  } else {
    for (const type of ['mousePressed', 'mouseReleased']) {
      await browser.call('Input.dispatchMouseEvent', { type, button: 'left', clickCount, ...point });
    }
  }
};
const key = async (browser, key, windowsVirtualKeyCode) => {
  for (const type of ['keyDown', 'keyUp']) await browser.call('Input.dispatchKeyEvent', {
    type, key, code: key, windowsVirtualKeyCode, nativeVirtualKeyCode: windowsVirtualKeyCode,
    ...(type === 'keyDown' && key === 'Enter' ? { text: '\r', unmodifiedText: '\r' } : {}),
  });
};
const frame = (browser) => browser.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
const contrast = (a, b) => {
  const luminance = (color) => color.match(/\d+/g).slice(0, 3).map(n => {
    const c = Number(n) / 255;
    return c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4;
  }).reduce((sum, c, i) => sum + c * [.2126, .7152, .0722][i], 0);
  const x = luminance(a), y = luminance(b);
  return (Math.max(x, y) + .05) / (Math.min(x, y) + .05);
};

async function main() {
  const language = process.env.DOCK_LANG ?? "zh";
  const width = Number(process.env.DOCK_WIDTH ?? 1280);
  const theme = process.env.DOCK_THEME ?? "dark";
  const touch = width <= 720;
  const height = Number(process.env.DOCK_HEIGHT ?? 900);
  const host = await startHost();
  const browser = await startBrowser(host.url, language, width, height, theme);
  try {
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-turn-id]').length`), "turns rendered");
    // The reproduction itself: the turn frame with the question sits far above the viewport.
    // Reproduction context only: with this many actions the work is far above
    // the viewport (in stream mode the working frame itself is not rendered;
    // the pending question lives in the dock either way).
    const before = await waitFor(async () => { const g = await browser.evaluate(geometry); return g.cards.length === 1 && g; }, "question rendered");
    console.log(`reproduction: frame top=${before.frameTop}px at ${ACTION_COUNT} actions (viewport ${before.vh}px)`);
    // 1. The pending card is in the dock above the composer, inside the viewport, exactly once.
    const docked = await waitFor(async () => { const g = await browser.evaluate(geometry); return g.cards.length === 1 && g.cards[0].inDock && g.cards[0].inViewport && g; }, "card docked in viewport");
    assert(!docked.cards[0].inFrame, `the frame no longer carries a second copy: ${JSON.stringify(docked.cards)}`);
  assert(docked.dock.bottom <= docked.composer.top + 1, `dock sits above the composer: ${JSON.stringify(docked)}`);
    assert(!docked.overflowX, `no horizontal overflow: ${JSON.stringify(docked)}`);
    const initial = await browser.evaluate(cardState);
    const OTHER = language === "zh" ? "我想说其他的" : "I want to say something else";
    assert(initial.options.map((o) => o.text).join("|") === `先写测试|先改实现|${OTHER}` && initial.confirm.disabled, `pending card: ${JSON.stringify(initial)}`);
  assert(!host.commands.some((command) => command.type === "choice_confirm"), "rendering sends no choice command");
    // Narrow screens: capped height with internal scrolling, composer still visible.
    if (width <= 720) {
      // ≤720: the dock is capped at min(40dvh, 300px); the option list scrolls inside the card.
      assert(docked.dock.h <= Math.min(height * 0.4, 300) + 1 && Math.abs(parseFloat(docked.dock.maxH) - Math.min(height * 0.4, 300)) <= 1, `narrow dock is capped: ${JSON.stringify(docked)}`);
    }
    // Select using the rendered label. Retain the confirm hit box across a real
    // dock fold and across acceptance, rather than querying a new target for tap two.
    const select = async () => {
      const option = await target(browser, OPTION, true);
      await activate(browser, option.center, touch);
      await waitFor(async () => { const c = await browser.evaluate(cardState); return !c.confirm.disabled && c.options[1].checked; }, 'option selected');
      const confirm = await target(browser, CONFIRM);
      const stop = await target(browser, STOP);
      assert(confirm.hit.every(Boolean) && stop.hit[0] && !stop.disabled, `confirm and Stop are both usable: ${JSON.stringify({ confirm, stop })}`);
      return { confirm, stop };
    };
    const checkProtectedPosition = async (phase, confirm) => {
      const stop = await target(browser, STOP);
      assert(stop?.hit[0] && !stop.disabled, `Stop stays usable ${phase}: ${JSON.stringify(stop)}`);
      const gap = stop.x - (confirm.x + confirm.width);
      assert(gap >= 24, `confirm stays outside Stop's horizontal lane ${phase}: ${JSON.stringify({ gap, confirm, stop })}`);
      const hitsStop = await browser.evaluate(`(() => {
        const stop = document.querySelector(${JSON.stringify(STOP)}), bounds = ${JSON.stringify(confirm)};
        return [bounds.x + 2, bounds.center.x, bounds.x + bounds.width - 2].some(x =>
          [bounds.y + 2, bounds.center.y, bounds.y + bounds.height - 2].some(y => stop.contains(document.elementFromPoint(x, y))));
      })()`);
      assert(!hitsStop, `retained confirm rectangle does not hit Stop ${phase}`);
      console.log(`SAFE_TARGET ${phase} ${JSON.stringify({ confirm, stop, gap })}`);
    };
    const original = await select();
    await checkProtectedPosition('open', original.confirm);
    if (process.env.TIMEM_WEB_SHOTS) {
      const shot = await browser.call('Page.captureScreenshot', { format: 'png' });
      await writeFile(join(process.env.TIMEM_WEB_SHOTS, `confirm-${language}-${width}-${theme}.png`), Buffer.from(shot.data, 'base64'));
    }
    assert(original.confirm.height >= 44 && original.confirm.width >= 100, `generous confirm target: ${JSON.stringify(original.confirm)}`);
    assert(original.confirm.text === (language === 'zh' ? '确认选择' : 'Confirm choice') && original.confirm.theme === theme, `explicit label and requested theme: ${JSON.stringify(original.confirm)}`);
    assert(contrast(original.confirm.foreground, original.confirm.fill) >= 4.5, 'confirm text meets 4.5:1 contrast');
    assert(!host.commands.some(command => command.type === 'choice_confirm'), 'selecting alone does not confirm');
    await activate(browser, (await target(browser, DOCK_TOGGLE)).center, touch);
    await waitFor(() => browser.evaluate(`document.querySelector('.pending-interaction-dock')?.dataset.folded === 'true'`), 'real click folds the dock');
    await checkProtectedPosition('folded', original.confirm);
    await activate(browser, original.confirm.center, touch, 2);
    await frame(browser);
    assert(!host.commands.some(command => command.type === 'turn_cancel' || command.type === 'choice_confirm'), 'repeating at the old confirm point while folded neither confirms nor stops');
    await activate(browser, (await target(browser, DOCK_TOGGLE)).center, touch);
    await waitFor(() => browser.evaluate(`!!document.querySelector(${JSON.stringify(CONFIRM)})`), 'real click unfolds the dock');
    const { confirm } = await select();
    await activate(browser, confirm.center, touch);
    await waitFor(async () => (await browser.evaluate(cardState)).options.every(o => o.disabled), 'card locked while pending');
    const confirms = () => host.commands.filter(command => command.type === 'choice_confirm');
    const cancels = () => host.commands.filter(command => command.type === 'turn_cancel');
    await waitFor(() => confirms().length === 1, 'one physical confirmation reached Host');
    assert(confirms()[0].choice_id === 'choice-1' && confirms()[0].option_index === 1, `correct choice_confirm: ${JSON.stringify(confirms())}`);
    await activate(browser, confirm.center, touch, 2);
    await frame(browser);
    assert(confirms().length === 1 && cancels().length === 0, 'repeating at the same coordinates while pending confirms only once and never stops');
    // 3. Host publishes the pick; the dock drops the card and the turn shows it read-only exactly once
    //    (this fixture records no reply entry, so the receipt stands where the question was asked).
    host.send({ type: "choice_updated", choice: choice({ state: "answered", answer: { option_index: 1 } }) });
    let settled; let lastSettle;
    for (let i = 0; i < 100 && !settled; i += 1) {
      lastSettle = { g: await browser.evaluate(geometry), c: await browser.evaluate(cardState) };
      if (lastSettle.g.dockCount === 0 && lastSettle.c?.result) settled = lastSettle.g;
      else await sleep(100);
    }
    assert(settled, `answered card leaves the dock: ${JSON.stringify(lastSettle)}`);
    await checkProtectedPosition('settled', confirm);
    await activate(browser, confirm.center, touch, 2);
    await frame(browser);
    assert(confirms().length === 1 && cancels().length === 0, 'second physical activation after card removal does not stop the working Turn');
    const answeredResult = (await browser.evaluate(cardState)).result;
    assert((language === "zh" ? /已选：先改实现/ : /You chose: 先改实现/).test(answeredResult ?? "") && settled.cards.length === 1 && !settled.cards[0].inDock, `one read-only receipt in the asking turn: ${JSON.stringify({ answeredResult, settled })}`);
    { const row = await browser.evaluate(`(() => { const row = document.querySelector('.choice-reply-receipt[data-choice-id="choice-1"]'); return row ? { h: Math.round(row.getBoundingClientRect().height), heading: !!row.querySelector('h2'), options: !!row.querySelector('.choice-option'), question: row.querySelector('.choice-reply-question')?.textContent } : null; })()`); assert(row && row.h <= 72 && !row.heading && !row.options && row.question === "先做哪一步？", `settled choice renders as a bare receipt, not a card: ${JSON.stringify(row)}`);
      { const header = await browser.evaluate(`(() => { const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]'); return { frame: !!turn?.querySelector('.turn-assistant-frame'), chip: !!turn?.querySelector('.working-chip') }; })()`); assert(!header.frame && !header.chip, `the receipt alone opens no work frame or header: ${JSON.stringify(header)}`); } }
    // 4. The turn ends with a pending card still open: it moves after the answer, still pending and actionable, not duplicated.
    host.send({ type: "choice_updated", choice: choice({ id: "choice-2", question: "还要继续吗？", options: ["继续", "到此为止"] }) });
    const g2 = await waitFor(async () => { const g = await browser.evaluate(geometry.replace(/choice-1/g, "choice-2")); return g.cards.length > 0 && g; }, "second question rendered");
    const g2dock = await waitFor(async () => { const g = await browser.evaluate(geometry.replace(/choice-1/g, "choice-2")); return g.cards.filter((c) => c.inDock).length === 1 && g; }, `second question docked: ${JSON.stringify(g2)}`);
    host.send({ type: "turn_updated", session_id: SESSION, turn: { ...makeSnapshot([]).sessions[0].turns[1], state: "finished", final_answer: "这是最终答复。", completion: { stop_reason: "EndTurn" } } });
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN_WORK, outcome: { message_id: `msg-${TURN_WORK}`, text: "这是最终答复。", completion: { stop_reason: "EndTurn" } } });
    const finalView = `(() => {
      const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]');
      const cards = [...turn?.querySelectorAll('.choice-card, .choice-reply-receipt') ?? []];
      return {
        dock: document.querySelectorAll('.pending-interaction-dock').length,
        ids: cards.map((card) => card.dataset.choiceId),
        answer: turn?.querySelector('.turn-final-delivery')?.textContent ?? '',
      };
    })()`;
    const afterEnd = await waitFor(async () => {
      const view = await browser.evaluate(finalView);
      return view.dock === 0 && view.answer.includes("这是最终答复。") && view;
    }, "finished answer rendered and dock empty");
    assert(!afterEnd.ids.includes("choice-1"), `finished answer is not followed by a settled choice: ${JSON.stringify(afterEnd)}`);
    assert(afterEnd.ids.includes("choice-2") && afterEnd.ids.filter((id) => id === "choice-2").length === 1, `the open question follows the answer exactly once: ${JSON.stringify(afterEnd)}`);
    const two = await browser.evaluate(cardState.replace(/choice-1/g, "choice-2"));
    assert(two && !two.inDock && !two.inFrame && !two.result && two.confirm && two.options.every((o) => !o.disabled), `the open question stays actionable after the answer: ${JSON.stringify(two)}`);
    assert(two.afterAnswer, `the open question follows the answer: ${JSON.stringify(two)}`);
    // 5. Reconnect with a pending card while the turn works: the hello snapshot restores the dock.
    host.setSnapshot(makeSnapshot([choice({ id: "choice-3", question: "重连后的问题？" })]));
    await browser.call("Page.reload");
    const restored = await waitFor(async () => { const g = await browser.evaluate(geometry.replace(/choice-1/g, "choice-3")); return g.cards.length === 1 && g.cards[0].inDock && g.cards[0].inViewport && g; }, "dock restored from the hello snapshot");
    assert(restored.dockCount === 1, `one dock after reload: ${JSON.stringify(restored)}`);
    // Use native Tab and Enter on the restored dock, then hit the still-live
    // Stop target separately to prove the isolation is geometry, not a lock.
    await browser.evaluate(`document.querySelector(${JSON.stringify(DOCK_TOGGLE)}).focus()`);
    await key(browser, 'Tab', 9);
    assert(await browser.evaluate(`document.activeElement.matches('.pending-interaction-dock .choice-option:first-child input')`), 'Tab reaches the option group');
    await key(browser, 'ArrowDown', 40);
    await key(browser, 'Tab', 9);
    assert(await browser.evaluate(`document.activeElement.matches(${JSON.stringify(CONFIRM)}) && document.activeElement.matches(':focus-visible')`), 'Tab reaches visibly focused confirm');
    await key(browser, 'Enter', 13);
    await waitFor(() => confirms().some(command => command.choice_id === 'choice-3'), 'Enter confirms selected option');
    assert(confirms().length === 2, `one confirmation per question across reload: ${JSON.stringify(confirms())}`);
    assert(confirms().at(-1).choice_id === 'choice-3' && confirms().at(-1).option_index === 1 && cancels().length === 0, 'keyboard sends only the selected Choice');
    const stop = await target(browser, STOP);
    assert(stop?.hit[0] && !stop.disabled, 'Stop remains enabled with a Choice confirmation in flight');
    await activate(browser, stop.center, touch);
    await waitFor(() => cancels().length === 1, 'a deliberate Stop at its own position still cancels');
    if (process.env.TIMEM_WEB_SHOTS) { const shot = await browser.call("Page.captureScreenshot", { format: "png" }); await writeFile(join(process.env.TIMEM_WEB_SHOTS, `dock-${language}-${width}-${theme}.png`), Buffer.from(shot.data, "base64")); }
    // Regression: under the short dock cap the custom field used to push
    // Confirm below a hidden overflow boundary. Exercise single and stacked
    // questions, including the next card opened by an authoritative answer.
    await browser.call('Emulation.setDeviceMetricsOverride', { width: 320, height: 560, deviceScaleFactor: 1, mobile: true });
    await browser.call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });
    const questions = [1, 2, 3].map(i => choice({ id: `wrapped-${i}`, question: '这个任务需要确定下一步的具体安排，请问你希望先做哪一项？' }));
    host.setSnapshot(makeSnapshot(questions.slice(0, 1)));
    await browser.call('Page.reload');
    const typed = async (index) => {
      const card = `.in-dock[data-choice-id="${questions[index].id}"]`;
      await waitFor(() => browser.evaluate(`!!document.querySelector('${card}')`), 'wrapped question opened');
      assert(await browser.evaluate(`(() => { const q = document.querySelector('${card} h2'); return q.clientHeight > parseFloat(getComputedStyle(q).lineHeight); })()`), 'question wraps');
      const other = await target(browser, `${card} .choice-option-other`, true);
      assert(other.hit[0], 'Other can be reached by scrolling');
      await activate(browser, other.center, true);
      await waitFor(() => browser.evaluate(`document.activeElement.matches('${card} .choice-custom')`), 'custom field focused');
      const text = `我的其他回答 ${index}`;
      await browser.call('Input.insertText', { text });
      await frame(browser);
      const button = await target(browser, CONFIRM);
      assert(button.hit.every(Boolean) && !button.disabled && button.height >= 44, `typed confirm fully exposed: ${JSON.stringify(button)}`);
      assert(confirms().length === 2 + index && cancels().length === 1, 'typing itself never confirms or cancels');
      return text;
    };
    for (const [index, question] of questions.entries()) {
      const text = await typed(index);
      if (index === 0) {
        for (const next of questions.slice(1)) host.send({ type: 'choice_updated', choice: next });
        await waitFor(() => browser.evaluate(`document.querySelector('.pending-interaction-dock')?.dataset.count === '3'`), 'queue grew around typed answer');
      }
      const button = await target(browser, CONFIRM);
      assert(button.hit.every(Boolean) && !button.disabled, `stacked confirm fully exposed: ${JSON.stringify(button)}`);
      await activate(browser, button.center, true);
      await waitFor(() => confirms().some(c => c.choice_id === question.id), 'typed answer reached Host');
      assert(confirms().at(-1).custom_text === text && confirms().length === 3 + index && cancels().length === 1, 'one exact answer per question and no additional Stop');
      console.log(`CUSTOM 320x560 ${question.id} ${JSON.stringify(button)}`);
      host.send({ type: 'choice_updated', choice: { ...question, state: 'answered', answer: { custom_text: text } } });
    }
    console.log(`PASS choice-dock acceptance language=${language} width=${width} height=${height} theme=${theme} input=${touch ? "touch" : "mouse"} actions=${ACTION_COUNT} frameTop=${before.frameTop}`);
  } finally {
    await browser.close(); await host.close();
  }
}
main().catch((error) => { console.error(`FAIL choice-dock acceptance: ${error.stack ?? error}`); process.exit(1); });
