// Choice-card acceptance: an Agent question arrives as a Host-published `choices`
// entry, renders inside the asking turn, and the user's pick is a `choice_confirm`
// command; the card stays pending until the Host publishes the terminal state.
// Runs against the built dist through an in-process scripted host.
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
// `TIMEM_WEB_DIST` lets a pre-integration build be verified without touching the controlled dist.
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
const TURN_WORK = "web_turn_work";
const TURN_FINAL = "web_turn_final";
// Step 7's live stream-mode Turn: fresh, because Turn state is monotonic and the
// restored snapshot above already carries TURN_WORK as interrupted.
const TURN_STREAM = "web_turn_stream";
// Step 7b's same-Turn supplement reply (non-stream layout).
const TURN_SUPP = "web_turn_supp";
const now = Date.now();
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null };
const choice = (overrides) => ({
  id: "choice-1", session_id: SESSION, turn_id: TURN_WORK, question: "先做哪一步？", options: ["先写测试", "先改实现"],
  deadline_ms: null, state: "pending", ...overrides,
});
const turn = (turnId, state, extra = {}) => ({
  turn_id: turnId, state, created_at_ms: now - 20_000,
  user_entries: [{ kind: "task", text: "帮我推进", created_at_ms: now - 20_000 }],
  events: [], final_answer: state === "finished" ? "这是最终答复。" : null, completion: state === "finished" ? { stop_reason: "EndTurn" } : null,
  ...extra,
});
function makeSnapshot(choices) {
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [{
      session_id: SESSION, display_name: "Choice card", ordinal: 0, group_id: null, state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
      tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }], workers: [worker], active_context_id: "context-1", primary_worker_id: "worker-1",
      attachments: [], roles: [], messages: [], turns: [turn(TURN_FINAL, "finished"), turn(TURN_WORK, "working")], history_before_cursor: null, history_has_more: false, active_turn_id: TURN_WORK, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    }],
    role_library: { roles: [], groups: [] }, session_groups: [], ...(choices ? { choices } : {}),
  };
}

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
  return { send: (event) => socket.write(encodeFrame(event)), disconnect: () => socket.destroy() };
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
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands,
    setSnapshot(next) { snapshot = next; },
    disconnect() { for (const peer of peers) peer.disconnect(); },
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
async function startBrowser(url) {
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
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?${encodeURIComponent(url)}`, { method: "PUT" })).json();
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

const cardState = `(() => {
  const card = document.querySelector('.choice-card[data-choice-id="choice-1"], .choice-reply-receipt[data-choice-id="choice-1"]');
  if (!card) return null;
  const turn = card.closest('[data-turn-id]');
  const turnEl = turn ? card.closest('article') : null;
  const work = turnEl?.querySelector('.turn-work-scroll');
  const answer = turnEl?.querySelector('.turn-final-delivery, .turn-answer');
  const rect = card.getBoundingClientRect();
  return {
    text: card.textContent, turnId: turn?.dataset.turnId ?? null,
    inWork: !!work && work.contains(card),
    inDock: !!card.closest('.pending-interaction-dock'),
    inViewport: rect.top >= 0 && rect.bottom <= window.innerHeight,
    copies: document.querySelectorAll('.choice-card[data-choice-id="choice-1"], .choice-reply-receipt[data-choice-id="choice-1"]').length,
        receipt: card.classList.contains('choice-reply-receipt'),
    afterAnswer: !!answer && !!(answer.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING),
    options: [...card.querySelectorAll('.choice-option')].map((label) => ({ text: label.textContent.trim(), checked: label.querySelector('input').checked, disabled: label.querySelector('input').disabled })),
    customOpen: !!card.querySelector('.choice-custom'),
    confirm: (() => { const button = card.querySelector('.choice-actions .primary'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    busy: card.getAttribute('aria-busy'),
    result: card.querySelector('.choice-card-result')?.textContent ?? (card.querySelector('.choice-reply-outcome')?.textContent.trim() ?? null),
    visible: rect.width > 0 && rect.height > 0,
  };
})()`;

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-turn-id]').length`), "turns rendered");
    // 1. While the asking turn works, the question renders in the dock above the composer
    //    (see choice-dock-acceptance.mjs for the long-turn reproduction), once, pending.
    const initial = await waitFor(async () => { const state = await browser.evaluate(cardState); if (state?.visible) return state; return false; }, "choice card rendered from the snapshot");
    assert(initial.inDock && initial.inViewport && initial.copies === 1, `working placement in the composer dock, once, in the viewport: ${JSON.stringify(initial)}`);
    assert(initial.text.includes("先做哪一步？") && initial.options.map((o) => o.text).join("|") === "先写测试|先改实现|我想说其他的", `question and options: ${initial.text}`);
    assert(initial.confirm.disabled && initial.busy === "false", `confirm disabled until a pick: ${JSON.stringify(initial.confirm)}`);
    assert(!host.commands.some((command) => command.type === "choice_confirm"), "rendering sends no choice command");
    const compact = await browser.evaluate(`(() => {
      const card = document.querySelector('.choice-card[data-choice-id="choice-1"]');
      const row = card.querySelector('.choice-option');
      row.querySelector('input').focus();
      return { width: card.getBoundingClientRect().width, height: card.getBoundingClientRect().height,
        rowHeight: row.getBoundingClientRect().height, focus: getComputedStyle(row).outlineStyle };
    })()`);
    // In the dock the card spans the dock (no frame of its own); inside a turn frame it stays ≤ 22rem.
    assert(compact.width <= (initial.inDock ? 1000 : 360) && compact.height <= 208 && compact.rowHeight >= 28 && compact.focus === "solid",
      `compact card keeps a usable row and visible keyboard focus: ${JSON.stringify(compact)}`);

    // 2. Pick an option -> Confirm sends exactly one choice_confirm and locks the card until the Host answers.
    await browser.evaluate(`document.querySelector('.choice-card[data-choice-id="choice-1"] .choice-option:nth-child(2) input').click()`);
    let state = await waitFor(async () => { const current = await browser.evaluate(cardState); return !current.confirm.disabled && current.options[1].checked && !current.options[2].checked && current; }, "option selected, confirm enabled");
    await browser.evaluate(`document.querySelector('.choice-card[data-choice-id="choice-1"] .choice-actions .primary').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(cardState); return current.busy === "true" && current.options.every((o) => o.disabled) && current; }, "card locked while pending");
    const confirms = host.commands.filter((command) => command.type === "choice_confirm");
    assert(confirms.length === 1 && confirms[0].choice_id === "choice-1" && confirms[0].option_index === 1 && confirms[0].custom_text === undefined, `one choice_confirm with the picked index: ${JSON.stringify(confirms)}`);
    // A second click while pending must not send again.
    await browser.evaluate(`document.querySelector('.choice-card[data-choice-id="choice-1"] .choice-actions .primary').click()`);
    assert(host.commands.filter((command) => command.type === "choice_confirm").length === 1, "pending card sends no duplicate");

    // 3. The Host publishes the terminal state; the card shows the answer and never unlocks.
    host.send({ type: "choice_updated", choice: choice({ state: "answered", answer: { option_index: 1 } }) });
    state = await waitFor(async () => { const current = await browser.evaluate(cardState); return current.result && current; }, "answered result shown");
    assert(/已选：先改实现/.test(state.result) && !state.confirm && !state.options.length, `terminal card is read-only: ${JSON.stringify(state)}`);
    // This fixture records no reply entry, so the outcome shows where the question
    // was asked (one receipt in the asking turn, outside the dock), without a card.
    assert(state.turnId === TURN_WORK && !state.inDock && state.copies === 1 && state.receipt, `the answered choice leaves the dock as one receipt in the asking turn: ${JSON.stringify(state)}`);
    {
      const row = await browser.evaluate(`(() => { const row = document.querySelector('.choice-reply-receipt[data-choice-id="choice-1"]'); if (!row) return null; const cs = getComputedStyle(row); return { hasHeading: !!row.querySelector('h2'), hasOptions: !!row.querySelector('.choice-option'), question: row.querySelector('.choice-reply-question')?.textContent, inFrame: !!row.closest('.turn-assistant-frame'), height: Math.round(row.getBoundingClientRect().height), border: cs.borderStyle, bg: cs.backgroundColor }; })()`);
      assert(row && !row.hasHeading && !row.hasOptions && row.question === "先做哪一步？" && row.height <= 72 && row.border === "none" && row.bg === "rgba(0, 0, 0, 0)", `settled choice is a bare receipt: question text, no card, no frame: ${JSON.stringify(row)}`);
    }
    assert(host.commands.filter((command) => command.type === "choice_confirm").length === 1, "terminal projection sends nothing");

    // 4. A final-placement question renders after the finished turn's answer; free text goes as custom_text.
    host.send({ type: "choice_updated", choice: choice({ id: "choice-2", turn_id: TURN_FINAL, placement: "final", question: "还要继续吗？", options: ["继续", "到此为止"] }) });
    state = await waitFor(async () => { const current = await browser.evaluate(cardState.replace(/choice-1/g, "choice-2")); return current?.visible && current; }, "final-placement card rendered");
    assert(state.turnId === TURN_FINAL && state.afterAnswer, `final placement sits after the final answer: ${JSON.stringify(state)}`);
    await browser.evaluate(`document.querySelector('.choice-card[data-choice-id="choice-2"] .choice-option:nth-child(3) input').click()`);
    await waitFor(async () => (await browser.evaluate(cardState.replace(/choice-1/g, "choice-2"))).customOpen, "custom text field opens");
    await browser.evaluate(`(() => { const input = document.querySelector('.choice-card[data-choice-id="choice-2"] .choice-custom'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, '先到这里，谢谢'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await waitFor(async () => !(await browser.evaluate(cardState.replace(/choice-1/g, "choice-2"))).confirm.disabled, "confirm enabled with custom text");
    await browser.evaluate(`document.querySelector('.choice-card[data-choice-id="choice-2"] .choice-actions .primary').click()`);
    const custom = await waitFor(() => host.commands.find((command) => command.type === "choice_confirm" && command.choice_id === "choice-2"), "custom_text choice_confirm");
    assert(custom.custom_text === "先到这里，谢谢" && custom.option_index === undefined, `custom_text only: ${JSON.stringify(custom)}`);
    host.send({ type: "choice_updated", choice: choice({ id: "choice-2", turn_id: TURN_FINAL, placement: "final", state: "timed_out" }) });
    await waitFor(async () => !(await browser.evaluate(cardState.replace(/choice-1/g, "choice-2"))), "timed-out follow-up removed from the finished turn");

    const showPending = async (id) => {
      host.send({ type: "choice_updated", choice: choice({ id }) });
      await waitFor(() => browser.evaluate(cardState.replace(/choice-1/g, id)), `pending ${id}`);
    };
    // The same outcome is still readable when its asking turn is working.
    await showPending("choice-timeout");
    host.send({ type: "choice_updated", choice: choice({ id: "choice-timeout", state: "timed_out" }) });
    const timedOutState = cardState.replace(/choice-1/g, "choice-timeout");
    state = await waitFor(async () => { const current = await browser.evaluate(timedOutState); return current?.result && current; }, "timed-out result in the working turn");
    assert(state.turnId === TURN_WORK && /已超时/.test(state.result) && !state.confirm, `timed-out copy is read-only: ${JSON.stringify(state)}`);

    // 5. A cancelled question shows its state without ever offering controls.
    await showPending("choice-3");
    host.send({ type: "choice_updated", choice: choice({ id: "choice-3", turn_id: TURN_WORK, state: "cancelled" }) });
    state = await waitFor(async () => { const current = await browser.evaluate(cardState.replace(/choice-1/g, "choice-3")); return current?.result && current; }, "cancelled card");
    assert(/已取消/.test(state.result) && !state.confirm, `cancelled card is read-only: ${JSON.stringify(state)}`);

    // A pick the Host could not deliver must not read as an answer the Agent
    // received: the card stays read-only but names the pick and the failure.
    await showPending("choice-undelivered");
    host.send({ type: "choice_updated", choice: choice({ id: "choice-undelivered", turn_id: TURN_WORK, state: "cancelled", answer: { option_index: 0 } }) });
    state = await waitFor(async () => { const current = await browser.evaluate(cardState.replace(/choice-1/g, "choice-undelivered")); return current.result && current; }, "undelivered pick card");
    assert(/未能送达/.test(state.result) && state.result.includes("先写测试") && !state.confirm, `undelivered pick is explicit: ${JSON.stringify(state)}`);
    host.send({ type: "choice_updated", choice: choice({ id: "choice-undelivered", turn_id: TURN_WORK, state: "cancelled", answer: { custom_text: "稍后再说" } }) });
    state = await waitFor(async () => { const current = await browser.evaluate(cardState.replace(/choice-1/g, "choice-undelivered")); return /稍后再说/.test(current.result ?? "") && current; }, "undelivered custom pick card");
    assert(/未能送达/.test(state.result), `undelivered custom pick is explicit: ${JSON.stringify(state)}`);

    // An unanswered choice stays actionable even if its original turn is omitted.
    host.send({ type: "choice_updated", choice: choice({ id: "choice-older", turn_id: "omitted-turn", placement: "final" }) });
    const older = await waitFor(async () => {
      const current = await browser.evaluate(cardState.replace(/choice-1/g, "choice-older"));
      return current?.visible && current;
    }, "pending choice for an omitted turn");
    assert(!older.turnId && older.options.length === 3, `omitted choice still offers options: ${JSON.stringify(older)}`);

    // 6. No horizontal overflow at 390px; English copy switches with the locale.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
    state = await waitFor(async () => { const current = await browser.evaluate(`(() => { const card = document.querySelector('.choice-card[data-choice-id="choice-older"]'); return { overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1, right: card ? Math.round(card.getBoundingClientRect().right) : null }; })()`); return current; }, "390px geometry");
    assert(!state.overflow && state.right > 0 && state.right <= 391, `390px geometry ${JSON.stringify(state)}`);
    await browser.evaluate(`(() => { const key = 'timem-web-locale-v1'; localStorage.setItem(key, 'en'); window.dispatchEvent(new StorageEvent('storage', { key, oldValue: 'zh', newValue: 'en' })); })()`);
    await waitFor(async () => /timed out/.test((await browser.evaluate(timedOutState))?.result ?? ""), "English working receipt copy after locale switch");

    const workDom = `(() => {
      const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]');
      if (!turn) return null;
      const completion = turn.querySelector('.turn-completion-only');
      const followUp = turn.querySelector('.choice-card[data-choice-id="choice-no-answer-open"]');
      return {
        completion: completion?.textContent ?? '',
        hasAnswer: !!turn.querySelector('.turn-final-delivery'),
        receipts: [...turn.querySelectorAll('.choice-reply-receipt')].map((row) => row.dataset.choiceId),
        followUpAfterCompletion: !!followUp && !!(completion?.compareDocumentPosition(followUp) & Node.DOCUMENT_POSITION_FOLLOWING),
      };
    })()`;
    const settled = [
      choice({ state: "answered", answer: { option_index: 1 } }),
      choice({ id: "choice-timeout", state: "timed_out" }),
      choice({ id: "choice-3", state: "cancelled" }),
      choice({ id: "choice-undelivered", state: "cancelled", answer: { custom_text: "稍后再说" } }),
    ];
    const session = makeSnapshot().sessions[0];
    // A cancellation projection can stop working layout while the turn still
    // says working. It must not be mistaken for the authoritative end.
    host.send({ type: "turn_cancelling", session: { ...session, cancelling_turn_id: TURN_WORK } });
    const stopping = await waitFor(async () => { const view = await browser.evaluate(workDom); return view?.completion && view; }, "cancelling layout while the turn still works");
    assert(settled.every(({ id }) => stopping.receipts.includes(id)), `cancelling before the Host ends the turn keeps settled feedback: ${JSON.stringify(stopping)}`);
    // The settled questions alone never open the work frame or its header.
    { const header = await browser.evaluate(`(() => { const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]'); return { frame: !!turn?.querySelector('.turn-assistant-frame'), chip: !!turn?.querySelector('.working-chip'), elapsed: !!turn?.querySelector('.working-elapsed') }; })()`); assert(!header.frame && !header.chip && !header.elapsed, `a settled receipt alone adds no work frame or header: ${JSON.stringify(header)}`); }

    const openWithoutAnswer = choice({ id: "choice-no-answer-open" });
    host.send({ type: "choice_updated", choice: openWithoutAnswer });
    const completion = { stop_reason: "CancelledByUser", elapsed_ms: 27000 };
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN_WORK, outcome: { text: "", message_id: null, completion } });
    const finished = await waitFor(async () => { const view = await browser.evaluate(workDom); return view?.completion.includes("27s") && view; }, "Host finished projection without an answer");
    assert(!finished.hasAnswer && finished.receipts.length === 0, `no settled receipt after completion without an answer: ${JSON.stringify(finished)}`);
    const noAnswerPending = await browser.evaluate(cardState.replace(/choice-1/g, openWithoutAnswer.id));
    assert(finished.followUpAfterCompletion && noAnswerPending?.copies === 1 && !noAnswerPending.inDock && noAnswerPending.confirm && noAnswerPending.options.every((o) => !o.disabled), `pending follow-up remains actionable after completion without an answer: ${JSON.stringify({ finished, noAnswerPending })}`);

    // Reconnect to a restored Host snapshot (real socket drop, no page reload).
    // Retain the settled facts to prove the rendering rule, not fixture omission.
    const open = choice({ id: "choice-restored-open", turn_id: TURN_FINAL });
    const snapshot = makeSnapshot([...settled, open, choice({ id: "choice-2", turn_id: TURN_FINAL, state: "timed_out" })]);
    const restored = snapshot.sessions[0];
    restored.state = "ready";
    restored.active_turn_id = null;
    restored.turns = [
      { ...session.turns[0], state: "completed", final_answer: "这是重新连接后的最终答复。" },
      turn(TURN_WORK, "interrupted", { completion }),
    ];
    host.setSnapshot(snapshot);
    host.disconnect();
    const restoredState = cardState.replace(/choice-1/g, open.id);
    const assertRestoredView = async (how) => {
      const pending = await waitFor(async () => { const card = await browser.evaluate(restoredState); return card?.afterAnswer && card; }, `restored pending follow-up after ${how}`);
      assert(pending.turnId === TURN_FINAL && pending.copies === 1 && !pending.inDock && pending.confirm && pending.options.every((o) => !o.disabled), `restored follow-up stays actionable: ${JSON.stringify(pending)}`);
      const receipts = await browser.evaluate(`[...document.querySelectorAll('.choice-reply-receipt')].map((row) => row.dataset.choiceId)`);
      assert(receipts.length === 0, `no settled rows in ended turns after ${how}: ${JSON.stringify(receipts)}`);
    };
    await assertRestoredView("WebSocket reconnect");
    await browser.call("Page.reload");
    await assertRestoredView("page reload");
    // 7. Stream mode, REAL Host shape for a reply that lands after its Turn ended: the Host
    //    starts a NEW Turn whose ONLY entry is `kind:"task"` with `command_id: choice:{asking turn}:{card}`
    //    (server/choice.rs). A task has no work-stream echo, so the bubble owns the one receipt:
    //    question + styled outcome in the bubble (never hidden, no empty wrapper), nothing in the
    //    stream. The receipt is found by the card's own Turn (ended TURN_FINAL), never the entry's.
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "true"); window.dispatchEvent(new StorageEvent("storage", { key: "timem-web-stream-ui-mode-v1" }));`);
    const streamChoice = choice({ id: "choice-stream", turn_id: TURN_FINAL, question: "先做哪一步？" });
    const replyText = "先做哪一步？\n用户选择了第 2 项：先改实现";
    const streamTurn = { ...turn(TURN_STREAM, "working"), user_entries: [
      { kind: "task", text: replyText, created_at_ms: now - 5_000, command_id: `choice:${TURN_FINAL}:choice-stream` },
    ] };
    host.send({ type: "turn_updated", session_id: SESSION, turn: streamTurn });
    host.send({ type: "choice_updated", choice: { ...streamChoice, state: "answered", answer: { option_index: 1 } } });
    const streamView = `(() => {
      const turn = document.querySelector('article[data-turn-id="${TURN_STREAM}"]');
      if (!turn) return null;
      const receipts = [...turn.querySelectorAll('[data-choice-receipt]')];
      const first = receipts[0];
      const r = first?.getBoundingClientRect();
      return {
        receipts: receipts.length,
        inBubble: !!first?.closest('.turn-user-frame'),
        inStreamTools: !!first?.closest('.turn-stream-tools'),
        inViewport: !!r && r.top >= 0 && r.bottom <= window.innerHeight,
        question: first?.querySelector('.choice-reply-question')?.textContent ?? null,
        outcome: first?.querySelector('.choice-reply-outcome')?.textContent.trim() ?? null,
        verbatim: [...turn.querySelectorAll('.user-plain-text')].some((node) => node.textContent === ${JSON.stringify(replyText)}),
        tag: [...turn.querySelectorAll('.turn-user-frame .turn-user-entry > span')].map((node) => node.textContent),
        bubbleEntries: turn.querySelectorAll('.turn-user-frame .turn-user-entry').length,
        bubbleDeleteButtons: turn.querySelectorAll('.turn-user-frame .user-message-delete').length,
        receiptDeleteButtons: turn.querySelectorAll('[data-choice-receipt] .user-message-delete').length,
        emptyWrappers: [...turn.querySelectorAll('.turn-user-frame .turn-user-entry')].filter((node) => node.textContent.trim() === "").length,
        frame: !!turn.querySelector('.turn-assistant-frame'), chip: !!turn.querySelector('.working-chip'), elapsed: !!turn.querySelector('.working-elapsed'),
        anchors: turn.querySelectorAll('[data-user-message-anchor]').length,
        echoRows: turn.querySelectorAll('.turn-work-item.user-supplement').length,
      };
    })()`;
    const streamed = await waitFor(async () => { const view = await browser.evaluate(streamView); return view?.receipts === 1 && view; }, "post-end task reply becomes one receipt in the bubble");
    // Locale is English since step 6; the question is the Host's own text either way.
    assert(streamed.inBubble && !streamed.inStreamTools && streamed.inViewport && streamed.question === "先做哪一步？" && (streamed.outcome === "已选：先改实现" || streamed.outcome === "You chose: 先改实现"), `post-end task reply: one receipt in the bubble, in view: ${JSON.stringify(streamed)}`);
    assert(!streamed.verbatim && streamed.bubbleEntries === 1 && streamed.anchors === 1 && streamed.echoRows === 0 && streamed.emptyWrappers === 0, `the only task entry is the receipt: no verbatim text, no empty wrapper, one bubble entry, one anchor, no echo: ${JSON.stringify(streamed)}`);
    // Exactly one usable delete control while working: the bubble's own, disabled by the working lock.
    assert(streamed.bubbleDeleteButtons === 1 && streamed.receiptDeleteButtons === 0 && await browser.evaluate(`document.querySelector('article[data-turn-id="${TURN_STREAM}"] .turn-user-frame .user-message-delete').disabled`), `one delete control, locked while the Turn works: ${JSON.stringify(streamed)}`);
    assert(!streamed.frame && !streamed.chip && !streamed.elapsed, `no legacy working header/timer over the receipt: ${JSON.stringify(streamed)}`);
    // The receipt follows its referenced card across Turns: when the asking Turn's card is no
    // longer settled, the task entry falls back to its verbatim text at once.
    host.send({ type: "choice_updated", choice: { ...streamChoice, state: "pending" } });
    const fellBack = await waitFor(async () => { const view = await browser.evaluate(streamView); return view.receipts === 0 && view.verbatim && view; }, "referenced card change rerenders the task entry as verbatim");
    assert(fellBack.bubbleEntries === 1 && fellBack.echoRows === 0 && !fellBack.tag.includes("[Supplement]"), `verbatim task entry, no tag, no echo: ${JSON.stringify(fellBack)}`);
    host.send({ type: "choice_updated", choice: { ...streamChoice, state: "answered", answer: { option_index: 1 } } });
    await waitFor(async () => (await browser.evaluate(streamView))?.receipts === 1, "receipt restored with the referenced card");
    host.send({ type: "turn_updated", session_id: SESSION, turn: { ...streamTurn, state: "finished", final_answer: "这是最终答复。", completion: { stop_reason: "EndTurn" } } });
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN_STREAM, outcome: { text: "这是最终答复。", message_id: `msg-${TURN_STREAM}`, completion: { stop_reason: "EndTurn" } } });
    const ended = await waitFor(async () => { const view = await browser.evaluate(streamView); const answer = await browser.evaluate(`(() => { const a = document.querySelector('article[data-turn-id="${TURN_STREAM}"] .turn-final-delivery'); const rc = document.querySelector('article[data-turn-id="${TURN_STREAM}"] [data-choice-receipt]'); return { text: a?.textContent ?? '', before: !!a && !!rc && !!(a.compareDocumentPosition(rc) & Node.DOCUMENT_POSITION_PRECEDING) }; })()`); return answer.text.includes("这是最终答复") && { ...view, answer }; }, "stream turn finished");
    assert(ended.receipts === 1 && ended.inBubble && ended.echoRows === 0 && ended.answer.before && !ended.frame, `after the end the one receipt stays in the bubble before the answer, nothing trails: ${JSON.stringify(ended)}`);
    assert(await browser.evaluate(`!document.querySelector('article[data-turn-id="${TURN_STREAM}"] .turn-user-frame .user-message-delete').disabled`), "the bubble's delete unlocks once the Turn ended");

    // 7b. Same-Turn supplement reply in NON-stream layout with the work panel expanded: the
    //     bubble owns the receipt; the panel's echo shows the entry as before (verbatim, tagged),
    //     never a second receipt.
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "false"); window.dispatchEvent(new StorageEvent("storage", { key: "timem-web-stream-ui-mode-v1" }));`);
    const suppText = "先做哪一步？\n用户选择了第 1 项：先写测试";
    const suppTurn = { ...turn(TURN_SUPP, "working"), user_entries: [
      { kind: "task", text: "帮我推进", created_at_ms: now - 20_000 },
      { kind: "supplement", text: suppText, created_at_ms: now - 5_000, command_id: `choice:${TURN_SUPP}:choice-supp` },
    ] };
    host.send({ type: "turn_updated", session_id: SESSION, turn: suppTurn });
    host.send({ type: "choice_updated", choice: { ...choice({ id: "choice-supp", turn_id: TURN_SUPP }), state: "answered", answer: { option_index: 0 } } });
    const suppView = `(() => {
      const turn = document.querySelector('article[data-turn-id="${TURN_SUPP}"]');
      const receipts = [...(turn?.querySelectorAll('[data-choice-receipt]') ?? [])];
      const echo = turn?.querySelector('.turn-work-scroll .turn-work-item.user-supplement');
      return {
        receipts: receipts.length,
        receiptInBubble: !!receipts[0]?.closest('.turn-user-frame'),
        panelExpanded: !!turn?.querySelector('.turn-work-scroll'),
        echoPresent: !!echo,
        echoVerbatim: echo?.querySelector('.user-plain-text')?.textContent === ${JSON.stringify(suppText)},
        echoTag: echo?.querySelector('.user-supplement-line > span')?.textContent ?? null,
        echoIsReceipt: !!echo?.querySelector('[data-choice-receipt]'),
        bubbleVerbatim: [...(turn?.querySelectorAll('.turn-user-frame .user-plain-text') ?? [])].some((node) => node.textContent === ${JSON.stringify(suppText)}),
      };
    })()`;
    const nonStream = await waitFor(async () => { const v = await browser.evaluate(suppView); return v.receipts === 1 && v.echoPresent && v; }, "non-stream: one receipt in the bubble, echo present");
    assert(nonStream.receiptInBubble && nonStream.panelExpanded && nonStream.echoVerbatim && !nonStream.echoIsReceipt && (nonStream.echoTag === "[补充]" || nonStream.echoTag === "[Supplement]") && !nonStream.bubbleVerbatim, `non-stream expanded panel: receipt once in the bubble, echo stays the verbatim supplement: ${JSON.stringify(nonStream)}`);
    // 8. Archive (non-stream) layout, working Turn, one settled card and no recorded entry:
    //    the bare receipt sits in the work frame; when the user collapses the frame (its folded
    //    panel carries pending cards only) the receipt must not vanish — it moves outside.
    await browser.evaluate(`localStorage.setItem("timem-web-stream-ui-mode-v1", "false"); localStorage.setItem("timem-web-stream-archive-v1", "true");`);
    const bare = choice({ id: "choice-bare", turn_id: TURN_WORK, question: "折叠后还在吗？" });
    const bareSnapshot = makeSnapshot([bare]);
    host.setSnapshot(bareSnapshot);
    await browser.call("Page.reload");
    await waitFor(() => browser.evaluate(cardState.replace(/choice-1/g, bare.id)), "bare question pending");
    host.send({ type: "choice_updated", choice: { ...bare, state: "answered", answer: { option_index: 0 } } });
    const bareView = `(() => {
      const turn = document.querySelector('article[data-turn-id="${TURN_WORK}"]');
      const rc = turn?.querySelector('[data-choice-receipt]');
      const r = rc?.getBoundingClientRect();
      return { receipts: turn?.querySelectorAll('[data-choice-receipt]').length ?? 0, inFrame: !!rc?.closest('.turn-assistant-frame'), inPanel: !!rc?.closest('.turn-work-scroll'), inViewport: !!r && r.top >= 0 && r.bottom <= window.innerHeight, collapsed: !!turn?.querySelector('.turn-assistant-frame.collapsed-work'), streamTools: !!turn?.querySelector('.turn-stream-tools') };
    })()`;
    const expandedView = await waitFor(async () => { const v = await browser.evaluate(bareView); return v.receipts === 1 && !v.collapsed && v; }, "archive layout: settled card without entry shows the bare receipt");
    assert(expandedView.inFrame && expandedView.inPanel && !expandedView.streamTools, `archive layout keeps the bare receipt inside the visible work panel: ${JSON.stringify(open)}`);
    await browser.evaluate(`document.querySelector('article[data-turn-id="${TURN_WORK}"] .work-collapse-toggle').click()`);
    const folded = await waitFor(async () => { const v = await browser.evaluate(bareView); return v.collapsed && v; }, "frame collapsed by the user");
    assert(folded.receipts === 1 && !folded.inPanel && folded.inViewport, `a collapsed frame does not swallow the bare receipt: ${JSON.stringify(folded)}`);
    // A fresh Hello overrides even a still-mounted live receipt with identical
    // turn and card IDs. A new pending question proves that baseline arrived.
    const reconnect = choice({ id: "choice-reconnected" });
    host.setSnapshot(makeSnapshot([{ ...bare, state: "answered", answer: { option_index: 0 } }, reconnect]));
    host.disconnect();
    await waitFor(() => browser.evaluate(cardState.replace(/choice-1/g, reconnect.id)), "same working Turn reconnect");
    assert((await browser.evaluate(bareView)).receipts === 0, "no bare outcome after working Hello");
    console.log("PASS choice-card acceptance: working answered/timed-out/cancelled receipts without a header (also when the frame is collapsed); final pending/custom confirmation; no settled receipts after no-answer finish, reconnect or reload; stream mode: post-end task reply is one receipt in the bubble (cross-Turn card followed, one locked delete), non-stream expanded panel: bubble receipt + verbatim echo; 390px zh/en");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
