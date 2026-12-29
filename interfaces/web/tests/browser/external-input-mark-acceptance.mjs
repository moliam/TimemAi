// External-input mark acceptance: the sidebar mark of an Agent claims only
// what the Host's per-channel projection says. Feishu "listening" is shown
// with the globe only when every saved binding listens (n/n); partly
// listening keeps the globe and adds a badge; saved bindings with no
// listener show a broken link (or the code glyph when the General API is
// still open) with a dash badge; the General API alone shows the code glyph;
// an older Host's single bit and a disconnected client light nothing. Shapes
// are checked by SVG class and badge geometry, never by colour. Runs against
// the built dist through an in-process scripted host.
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

const rateLimitMode = process.env.TIMEM_SIDEBAR_RATE_LIMIT === "1";
const now = Date.now();
const worker = (id) => ({ worker_id: `worker-${id}`, context_id: `context-1`, display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null });
const idleTurn = (id) => ({
  turn_id: `turn-${id}`, state: "finished", created_at_ms: now - 20_000,
  user_entries: [{ kind: "task", text: "hi", created_at_ms: now - 20_000 }], events: [],
  final_answer: "done", completion: { stop_reason: "end_turn" },
});
const waiting = (rateLimited = false) => ({ kind: "waiting_model", round: 1, ...(rateLimited ? { rate_limited: true } : {}) });
const projection = (id, revision, activity, stop_requested = false) => ({
  revision, projection: { state: "active", token: { session_id: id, turn_id: `core-${id}`, epoch: 1 },
    input_admission: stop_requested ? "closed" : "open", stop_requested, activity },
});
function makeSnapshot() {
  const session = (id, display_name, extra) => ({
    session_id: id, display_name, ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
    tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: [`worker-${id}`] }], workers: [worker(id)], active_context_id: "context-1", primary_worker_id: `worker-${id}`,
    attachments: [], roles: [], messages: [], turns: [idleTurn(id)], history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
    message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    accepts_external_input: false, ...extra,
  });
  const feishu = (listening, total, general_api = false) => ({ general_api, feishu: { listening, total } });
  const busy = session("s-working", "Working listener", {
    accepts_external_input: true, external_input: feishu(1, 1),
    state: "working", active_turn_id: "turn-working",
    turns: [{ ...idleTurn("working"), state: "working", final_answer: null, completion: null }],
  });
  const working = (id, group_id = null) => session(id, id, {
    ...busy, session_id: id, display_name: id, group_id, accepts_external_input: false, external_input: undefined,
    active_turn_id: `turn-${id}`, turns: [{ ...idleTurn(id), state: "working", final_answer: null, completion: null }],
    turn_projection: projection(id, 1, waiting()),
  });
  const team = [
    working("Member", "rate-team"),
    ...["Visible2", "Visible3", "Hidden1", "Hidden2"].map(id => session(id, id, { group_id: "rate-team" })),
    { ...working("Archived", "rate-team"), archived: true, turn_projection: projection("Archived", 1, waiting(true)) },
  ].map((member, ordinal) => ({ ...member, ordinal }));
  const compactMember = working("Compact", "compact-team");
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [
      session("s-all", "All listening", { accepts_external_input: true, external_input: feishu(2, 2) }),
      session("s-part", "Partly listening", { accepts_external_input: true, external_input: feishu(1, 2) }),
      session("s-stopped", "Stopped no API", { accepts_external_input: false, external_input: feishu(0, 1) }),
      session("s-stopped-api", "Stopped API on", { accepts_external_input: true, external_input: feishu(0, 1, true) }),
      session("s-api", "API only", { accepts_external_input: true, external_input: feishu(0, 0, true) }),
      session("s-none", "Nothing open", { accepts_external_input: false, external_input: feishu(0, 0) }),
      session("s-legacy", "Older Host bit", { accepts_external_input: true }),
      busy,
      ...(rateLimitMode ? [working("Solo"), ...team, compactMember,
        session("Interrupted", "Interrupted", { state: "interrupted", turn_projection: projection("Interrupted", 1, waiting(true)) })] : []),
    ],
    role_library: { roles: [], groups: [] },
    session_groups: rateLimitMode ? [{ id: "rate-team", name: "Rate test team", version: 2, lead_session_id: "Member",
      members: team.map(({ session_id, display_name, archived }, i) => ({ session_id, display_name, role: i === 0 ? "admin" : "worker", index: i || 1, archived: archived === true })) },
      { id: "compact-team", name: "No overflow team", version: 2, lead_session_id: "Compact", members: [{ session_id: "Compact", display_name: "Compact", role: "admin", index: 1, archived: false }] }] : [],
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
  let snapshot = makeSnapshot();
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(distDir, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(distDir + "/"), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch { response.writeHead(404); response.end("not found"); }
  });
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => commands.push(command));
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    // The client requires contiguous event_seq after the hello cursor.
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: eventSeq });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands,
    reconnectWith(next) { snapshot = next; for (const peer of peers) peer.disconnect(); },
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
  const profile = await mkdtemp(join(tmpdir(), "timem-session-robot-"));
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
      async close() { socket.close(); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }); },
    };
  } catch (error) {
    if (child.exitCode === null) child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true }).catch(() => {});
    throw error;
  }
}




// Shape of one row's mark, read without colour: which Lucide glyphs it
// holds, whether the badge is a ring or a dash (border-radius), the slot
// size, any text inside the mark, and the status marks beside it.
const markState = `(() => {
  const rowFor = (name) => [...document.querySelectorAll('.session-row .session')].find((b) => b.querySelector('.session-name')?.textContent.trim() === name);
  const describe = (name) => {
    const button = rowFor(name); if (!button) return null;
    const slot = button.querySelector(':scope > .session-member-icon');
    if (!slot) return { slot: null, text: button.textContent.trim() };
    const mark = slot.classList.contains('session-external-icon') ? slot : null;
    const badge = mark?.querySelector('.session-external-badge');
    const svgClass = (svg) => [...svg.classList.values()].filter((c) => c.startsWith('lucide-') && c !== 'lucide').join(' ');
    return {
      slot: [Math.round(slot.getBoundingClientRect().width), Math.round(slot.getBoundingClientRect().height)],
      glyphs: [...slot.querySelectorAll('svg')].map(svgClass),
      mark: mark ? mark.dataset.externalMark : null,
      classes: mark ? [...mark.classList.values()].filter((c) => c.startsWith('external-')) : [],
      badge: badge ? { radius: getComputedStyle(badge).borderTopLeftRadius, transform: getComputedStyle(badge).transform, box: [Math.round(badge.getBoundingClientRect().width), Math.round(badge.getBoundingClientRect().height)] } : null,
      text: slot.textContent.trim(),
      title: slot.getAttribute('title'),
      description: button.getAttribute('aria-description'),
      stray: button.querySelectorAll(':scope > .session-working-icon, :scope > .session-interrupted-icon, :scope > .session-unread-dot').length,
      rowHeight: Math.round(button.getBoundingClientRect().height),
    };
  };
  return Object.fromEntries(['All listening', 'Partly listening', 'Stopped no API', 'Stopped API on', 'API only', 'Nothing open', 'Older Host bit', 'Working listener'].map((n) => [n, describe(n)]));
})()`;

const GLOBE = 'lucide-globe-check', CODE = 'lucide-code-xml', UNPLUG = 'lucide-unplug', BOT = 'lucide-bot';

const status = (browser, id) => browser.evaluate(`(() => {
  const row = document.querySelector(${JSON.stringify(`[data-session-id="${id}"] .session`)});
  if (!row) return null;
  const icon = row.querySelector('.session-member-icon');
  const dot = row.querySelector('.session-working-icon');
  const rgb = value => value.match(/[\\d.]+/g)?.map(Number) ?? [];
  const luminance = color => rgb(color).slice(0,3).reduce((sum, c, i) => {
    const s = c / 255;
    return sum + (s <= .04045 ? s / 12.92 : ((s+.055)/1.055)**2.4)*[.2126,.7152,.0722][i];
  }, 0);
  let surface = row;
  while (surface && getComputedStyle(surface).backgroundColor === 'rgba(0, 0, 0, 0)') surface = surface.parentElement;
  const ink = dot && getComputedStyle(dot).color;
  const levels = dot && surface ? [luminance(ink), luminance(getComputedStyle(surface).backgroundColor)] : [0,0];
  return { color: ink, contrast: (Math.max(...levels)+.05)/(Math.min(...levels)+.05),
    description: row.getAttribute('aria-description'), label: dot?.getAttribute('aria-label'),
    marks: row.querySelectorAll('.session-working-icon,.session-external-icon').length,
    glyph: icon?.querySelector('.lucide-globe-check') !== null,
    group: row.closest('#team-members-rate-team') !== null,
    tooltip: icon?.title, animation: getComputedStyle(dot ?? icon).animationName,
    stopped: !!row.querySelector('.session-interrupted-icon'), unread: !!row.querySelector('.session-unread-dot'),
    robot: !!icon?.querySelector('.lucide-bot') };
})()`);

async function checkOverflow(host, browser, blue) {
  const selector = '[data-team-id="rate-team"]';
  const foldSelector = `${selector} .session-team-more`;
  const inspect = () => browser.evaluate(`(() => {
    const team = document.querySelector(${JSON.stringify(selector)});
    const button = team.querySelector('.session-team-more');
    if (!button) return null;
    const box = el => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; };
    const dot = button.querySelector('.session-working-icon');
    return { dot: dot ? getComputedStyle(dot).color : null, animation: dot ? getComputedStyle(dot).animationName : null,
      description: button.getAttribute('aria-description'), name: button.textContent.trim(), expanded: button.getAttribute('aria-expanded'),
      focused: document.activeElement === button, marks: button.querySelectorAll('.session-working-icon').length,
      rows: [...team.querySelectorAll('.session-group-tracks .session-row')].map(row => row.dataset.sessionId),
      total: team.querySelector('.session-group-count').textContent,
      geometry: [box(button), box(button.querySelector('svg')), box(team.querySelector('.session-team-branches')), getComputedStyle(button).paddingLeft] };
  })()`);
  const focus = () => browser.evaluate(`document.querySelector(${JSON.stringify(foldSelector)}).focus()`);
  const key = async () => {
    await browser.call("Input.dispatchKeyEvent", {type:"keyDown", key:"Enter", code:"Enter", windowsVirtualKeyCode:13, text:"\r"});
    await browser.call("Input.dispatchKeyEvent", {type:"keyUp", key:"Enter", code:"Enter", windowsVirtualKeyCode:13});
  };
  const projected = (id, rev, flagged, stop = false) => host.send({ type:"turn_projection", session_id:id, projection:projection(id, rev, waiting(flagged), stop) });
  const begin = (id, flagged) => {
    const member = makeSnapshot().sessions.find(s => s.session_id === id);
    host.send({type:"session_updated",session:{...member,state:"working",active_turn_id:`turn-${id}`,turns:[{...idleTurn(id),state:"working",final_answer:null,completion:null}],turn_projection:projection(id, 2, waiting(flagged))}});
  };
  const idle = await inspect();
  assert(idle.rows.join() === "Member,Visible2,Visible3" && idle.name === "还有 2 个" && idle.total === "5", `preview counts only active members: ${JSON.stringify(idle)}`);
  assert(idle.marks === 0 && !idle.description, "visible rate-limited and archived rate-limited members must not light idle overflow");
  assert(await browser.evaluate(`!document.querySelector('[data-team-id="compact-team"] .session-team-more')`), "working team without overflow has no disclosure status");
  assert(await browser.evaluate(`!document.querySelector('${selector} .session-group-heading .session-working-icon')`), "whole team heading has no overflow dot");
  begin("Hidden1", false);
  const working = await waitFor(async () => {const s=await inspect(); return s?.dot === blue && s;}, "omitted working member pulses blue");
  assert(working.animation !== "none" && working.description === "有未显示的团队成员正在工作", "aggregate working status is localized and pulsing");
  begin("Hidden2", true);
  const warned = await waitFor(async () => {const s=await inspect(); return s?.dot && s.dot !== blue && s;}, "omitted rate limit wins over omitted healthy working member");
  assert(warned.name === idle.name && warned.marks === 1 && warned.animation === working.animation && warned.description === "有未显示的团队成员正在工作，且模型接入点已限流", "one aggregate warning keeps name, pulse and names no individuals");
  assert(JSON.stringify(idle.geometry) === JSON.stringify(warned.geometry) && JSON.stringify(idle.geometry) === JSON.stringify(working.geometry), "fold width, height, chevron, branch stroke and label inset remain stable");
  await focus();
  await waitFor(() => browser.evaluate(`document.querySelector('[role="tooltip"]')?.textContent.includes('有未显示的团队成员正在工作，且模型接入点已限流')`), "focus exposes aggregate warning");
  await key();
  const unfolded = await waitFor(async () => {const s=await inspect(); return s?.expanded === "true" && s;}, "keyboard disclosure expands");
  assert(unfolded.name === "只显示 3 人" && unfolded.rows.length === 5 && unfolded.marks === 0 && !unfolded.description && unfolded.focused, "unfold clears dot without losing button focus or count");
  await key();
  const refolded = await waitFor(async () => {const s=await inspect(); return s?.expanded === "false" && s;}, "keyboard disclosure refolds");
  assert(refolded.dot === warned.dot && refolded.focused && refolded.rows.join() === idle.rows.join(), "refold restores warning on same button and leaves hidden rows unmounted");
  await browser.call("Emulation.setEmulatedMedia", {features:[{name:"prefers-reduced-motion",value:"reduce"}]});
  const staticWarning = await inspect();
  assert(staticWarning.dot === warned.dot && staticWarning.animation === "none", "aggregated warning stays visible under reduced motion");
  await browser.call("Emulation.setEmulatedMedia", {features:[{name:"prefers-reduced-motion",value:"no-preference"}]});
  projected("Hidden2", 3, false);
  await waitFor(async () => (await inspect())?.dot === blue, "clearing warning returns to blue");
  projected("Hidden2", 4, true);
  await waitFor(async () => (await inspect())?.dot === warned.dot, "rate limit is visible before Stop");
  projected("Hidden2", 5, true, true);
  await waitFor(async () => (await inspect())?.dot === blue, "Stop clears warned member while another omitted member is working");
  projected("Hidden1", 3, false, true);
  await waitFor(async () => (await inspect())?.marks === 0, "only stopped omitted members leave no dot");
  await browser.evaluate(`document.querySelector('${selector} .session-group-toggle').click()`);
  await waitFor(async () => (await inspect()) === null, "wholly collapsed team has no disclosure status");
  await browser.evaluate(`document.querySelector('${selector} .session-group-toggle').click()`);
  await waitFor(async () => (await inspect())?.name === idle.name, "group reopens with unchanged omitted member count");
  console.log("PASS folded team status: omitted active suffix only, archived exclusion, warning precedence and Stop, keyboard expand/refold, stable branch geometry and counts");
}

async function checkRateLimit(host, browser) {
  const zh = "模型接入点已限流", en = "model endpoint is rate limited";
  const update = (id, rev, activity, stop = false) => host.send({ type: "turn_projection", session_id: id, projection: projection(id, rev, activity, stop) });
  const indicated = async (id, message = zh) => (await status(browser, id))?.description.includes(message);
  const solo = await waitFor(() => status(browser, "Solo"), "standalone working row");
  const member = await waitFor(() => status(browser, "Member"), "team working row");
  const globe = await status(browser, "s-working");
  const glyphColor = () => browser.evaluate(`getComputedStyle(document.querySelector('[data-session-id="s-working"] .session-external-icon')).color`);
  const reducedMotion = (value) => browser.call("Emulation.setEmulatedMedia", { features: [{name:"prefers-reduced-motion",value}] });
  await reducedMotion("reduce");
  await browser.evaluate(`document.documentElement.dataset.theme="dark"`);
  const originalGlyphColor = await glyphColor();
  await reducedMotion("no-preference");
  assert(!solo.group && member.group && solo.color === member.color && solo.animation !== "none", "ordinary working dot shared by standalone and team rows");
  assert(globe.glyph && globe.marks === 1, "external glyph initially owns its slot");
  assert((await status(browser, "Interrupted")).stopped && !(await indicated("Interrupted")), "interrupted row never warns");
  assert((await status(browser, "s-none")).robot, "idle row keeps robot");
  // The snapshot has only one configured endpoint. The UI sees the first 429
  // via the typed projection, with no route-change or retry-count signal.
  update("Solo", 2, waiting(true)); update("Member", 2, waiting(true)); update("s-working", 2, waiting(true));
  await waitFor(async () => await indicated("Solo") && await indicated("Member") && await indicated("s-working"), "first rate-limit projection reaches all working rows");
  for (const theme of ["dark", "light"]) {
    await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
    for (const id of ["Solo", "Member"]) {
      const dot = await status(browser, id);
      assert(dot.color !== solo.color && dot.contrast >= 3 && dot.animation === solo.animation && dot.marks === 1 && dot.label.includes(zh), `${theme} ${id}: one readable warning dot keeps pulse and accessible label ${JSON.stringify(dot)}`);
    }
  }
  const external = await status(browser, "s-working");
  await browser.evaluate(`document.documentElement.dataset.theme="dark"`);
  assert(external.marks === 1 && external.glyph && external.animation === globe.animation && external.tooltip.includes(zh), "warning does not replace or recolor the external glyph");
  await checkOverflow(host, browser, solo.color);
  await browser.evaluate(`document.querySelector('[data-session-id="s-working"] .session').focus()`);
  await waitFor(() => browser.evaluate(`document.querySelector('[role="tooltip"]')?.textContent?.includes(${JSON.stringify(zh)})`), "row focus exposes rate-limit tooltip even with globe");
  await reducedMotion("reduce");
  assert(await glyphColor() === originalGlyphColor, "warning leaves the external glyph ink unchanged");
  const reduced = await status(browser, "Solo");
  assert(reduced.animation === "none" && reduced.label.includes(zh) && reduced.color !== solo.color, "reduced motion keeps warning without pulse");
  update("Solo", 3, waiting()); // healthy reroute/reset
  update("Member", 3, {kind:"running_tools"}); // exits model activity
  update("s-working", 3, waiting(true), true); // Stop, even with stale activity bit
  await waitFor(async () => !(await indicated("Solo")) && !(await indicated("Member")) && !(await indicated("s-working")), "reroute, model exit and Stop clear warning");
  assert((await status(browser, "Solo")).color === solo.color, "healthy or non-rate-limit retry uses normal working color");
  update("Solo", 2, waiting(true)); // stale revision cannot restore the warning
  // The ordered rename is a barrier: a stale warning paint cannot pass unnoticed
  // merely because the next hello contains a warning for this same Agent.
  host.send({type:"session_renamed", session_id:"Solo", display_name:"Solo before reconnect"});
  await waitFor(() => browser.evaluate(`document.querySelector('[data-session-id="Solo"] .session-name')?.textContent.includes('before reconnect')`), "stale revision barrier commits");
  assert(!(await indicated("Solo")), "stale revision leaves working dot blue");
  const snapshot = makeSnapshot();
  const row = snapshot.sessions.find(s => s.session_id === "Solo");
  row.turn_projection = projection("Solo", 4, waiting(true));
  host.reconnectWith(snapshot);
  await waitFor(async () => await indicated("Solo") && await browser.evaluate(`document.querySelector('[data-session-id="Solo"] .session-name')?.textContent.trim() === "Solo"`), "reconnect snapshot restores current warning");
  await browser.evaluate(`localStorage.setItem('timem-web-locale-v1','en'); window.dispatchEvent(new StorageEvent('storage',{key:'timem-web-locale-v1'}));`);
  await waitFor(() => indicated("Solo", en), "English localized warning");
  host.send({type:"session_updated", session:{...row, state:"ready", active_turn_id:null, turn_projection:null}});
  await waitFor(async () => !(await indicated("Solo", en)) && (await status(browser, "Solo"))?.unread, "finishing away restores unread without warning");
  console.log("PASS sidebar rate limit: first 429/sole endpoint, team and solo, contrast/pulse/reduced motion, glyph and focus, reset/Stop, reconnect snapshot, English/Chinese, idle/interrupted/unread");
}

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    if (rateLimitMode) return await checkRateLimit(host, browser);
    const state = await waitFor(async () => { const s = await browser.evaluate(markState); return s['All listening']?.slot && s['Working listener']?.slot && s; }, "all eight rows render a mark");
    console.log(JSON.stringify(state));
    const plain = state['Nothing open'];
    // Every row keeps the 16px slot and the same row height as an ordinary row.
    for (const [name, s] of Object.entries(state)) assert(s.slot && s.slot[0] === 16 && s.slot[1] === 16 && s.stray === 0, `${name}: one 16px slot, no stray status mark ${JSON.stringify(s)}`);
    for (const [name, s] of Object.entries(state)) assert(s.rowHeight === plain.rowHeight, `${name}: row height ${s.rowHeight} equals an ordinary row ${plain.rowHeight}`);
    for (const [name, s] of Object.entries(state)) assert(s.text === '', `${name}: the mark renders no text ${JSON.stringify(s.text)}`);
    // Every saved binding listens: the globe with its check, no badge.
    assert(state['All listening'].glyphs.join() === GLOBE && state['All listening'].badge === null && state['All listening'].mark === 'feishu', `all listening: globe alone ${JSON.stringify(state['All listening'])}`);
    // Some but not all: the same globe plus a ring badge — told apart by the badge, not by colour.
    assert(state['Partly listening'].glyphs.join() === GLOBE && state['Partly listening'].badge?.radius === '50%' && state['Partly listening'].badge.transform === 'none' && state['Partly listening'].classes.includes('external-partial'), `partly: globe plus ring badge ${JSON.stringify(state['Partly listening'])}`);
    // No listener, no API: a broken link (never a check-marked globe) plus a dash badge.
    assert(state['Stopped no API'].glyphs.join() === UNPLUG && state['Stopped no API'].badge && state['Stopped no API'].badge.radius !== '50%' && state['Stopped no API'].badge.transform !== 'none' && state['Stopped no API'].classes.includes('external-stopped'), `stopped without API: broken link plus dash badge ${JSON.stringify(state['Stopped no API'])}`);
    // No listener, API open: the code glyph plus the same dash badge, so it differs from "API only".
    assert(state['Stopped API on'].glyphs.join() === CODE && state['Stopped API on'].badge && state['Stopped API on'].badge.radius !== '50%' && state['Stopped API on'].badge.transform !== 'none', `stopped with API: code plus dash badge ${JSON.stringify(state['Stopped API on'])}`);
    // API alone: the code glyph, no badge, no Feishu word in the title.
    assert(state['API only'].glyphs.join() === CODE && state['API only'].badge === null && !/监听/.test(state['API only'].title), `API only: code alone ${JSON.stringify(state['API only'])}`);
    // Nothing open and an older Host's bit: the robot, no channel glyph.
    assert(state['Nothing open'].glyphs.join() === BOT && state['Nothing open'].mark === null, `nothing open: robot ${JSON.stringify(state['Nothing open'])}`);
    assert(state['Older Host bit'].glyphs.join() === BOT && state['Older Host bit'].mark === null && !/外部|API|飞书/.test(state['Older Host bit'].description ?? ''), `older Host: nothing claimed ${JSON.stringify(state['Older Host bit'])}`);
    // A working listener keeps its globe in the slot instead of the amber dot.
    assert(state['Working listener'].glyphs.join() === GLOBE && state['Working listener'].stray === 0, `working listener keeps the globe ${JSON.stringify(state['Working listener'])}`);
    // Text names the listening count and the API state, and never claims the cloud.
    assert(/飞书监听中 2\/2/.test(state['All listening'].title) && /通用 API 未启用/.test(state['All listening'].title), `all listening title ${state['All listening'].title}`);
    assert(/飞书监听中 1\/2/.test(state['Partly listening'].title) && /通用 API 未启用/.test(state['Partly listening'].title), `partly title ${state['Partly listening'].title}`);
    assert(/飞书未监听 0\/1/.test(state['Stopped no API'].title) && /通用 API 未启用/.test(state['Stopped no API'].title), `stopped title ${state['Stopped no API'].title}`);
    assert(/飞书未监听 0\/1/.test(state['Stopped API on'].title) && /通用 API 可用/.test(state['Stopped API on'].title), `stopped with API title ${state['Stopped API on'].title}`);
    for (const name of ['All listening', 'Partly listening', 'Stopped no API', 'Stopped API on', 'API only']) assert((state[name].description ?? '').includes(state[name].title), `${name}: the description carries the title ${state[name].description}`);
    for (const name of Object.keys(state)) assert(!/正在接收|已断开|在线/.test(state[name].title ?? ''), `${name}: title makes no cloud claim ${state[name].title}`);
    const breathe = (name) => `getComputedStyle(${JSON.stringify(name)} && ([...document.querySelectorAll('.session-row .session')].find((b) => b.querySelector('.session-name')?.textContent.trim() === ${JSON.stringify(name)})).querySelector('.session-external-icon')).animationName`;
    assert(await browser.evaluate(breathe('Working listener')) === 'external-mark-breathe', "a working listener breathes through its mark");
    assert(await browser.evaluate(breathe('All listening')) === 'none', "an idle listener is static");

    // Host events move a row between shapes: the last listener leaving the
    // "all listening" row turns it into the stopped shape with the API off,
    // and the API switching on moves it to the code glyph.
    const input = (id, general_api, listening, total) => host.send({ type: 'session_external_input_changed', session_id: id, accepts_external_input: general_api || listening > 0, external_input: { general_api, feishu: { listening, total } } });
    input('s-all', false, 0, 2);
    await waitFor(async () => (await browser.evaluate(markState))['All listening'].glyphs.join() === UNPLUG, "last listener leaving turns the globe into a broken link");
    let s = await browser.evaluate(markState);
    assert(s['All listening'].badge?.radius !== '50%' && /飞书未监听 0\/2/.test(s['All listening'].title), `after the event: stopped shape and text ${JSON.stringify(s['All listening'])}`);
    input('s-all', true, 0, 2);
    await waitFor(async () => (await browser.evaluate(markState))['All listening'].glyphs.join() === CODE, "the API turning on moves the mark to the code glyph");
    input('s-all', false, 1, 2);
    await waitFor(async () => (await browser.evaluate(markState))['All listening'].mark === 'feishu-partial', "one listener back is the partial shape");

    // An older Host's event (the bit only, no projection) is no proof of a
    // channel: a mark shown from an earlier projection clears to the robot.
    host.send({ type: 'session_external_input_changed', session_id: 's-all', accepts_external_input: true });
    await waitFor(async () => (await browser.evaluate(markState))['All listening'].glyphs.join() === BOT, "a bit-only event clears the mark to the robot");
    s = await browser.evaluate(markState);
    assert(s['All listening'].mark === null && s['All listening'].badge === null, `bit-only event leaves no mark ${JSON.stringify(s['All listening'])}`);

    // Dark/light and narrow: shapes survive; the row height never grows.
    for (const width of [1280, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      for (const theme of ['dark', 'light']) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        const t = await browser.evaluate(markState);
        assert(t['Partly listening'].glyphs.join() === GLOBE && t['Partly listening'].badge && t['Stopped no API'].glyphs.join() === UNPLUG && t['API only'].glyphs.join() === CODE, `shapes ${width} ${theme}`);
        assert(t['Stopped API on'].rowHeight === t['Nothing open'].rowHeight, `row height ${width} ${theme}`);
      }
    }
    console.log("PASS external input mark acceptance: n/n globe, partial globe+ring, stopped broken-link/code+dash, API-only code, older Host and nothing claim nothing; working keeps the globe; titles carry counts and API state; events move shapes; dark/light 1280/390");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
