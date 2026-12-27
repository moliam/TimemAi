// Session team + team mail acceptance: drives real Chrome against the built
// dist with a scripted WebSocket host. Verifies the single recent view (team
// blocks with a bare count, no view switch), the split button's new-team flow
// and its first-Agent guide, the per-row team menu, cross-team drag,
// Host-authoritative placement, and the mailbox panel's thread line for a
// group mail, across themes.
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
if (!chrome) throw new Error(`Chrome/Chromium not found; checked: ${chromeCandidates.join(", ")}`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const now = Date.now();
const worker = (state) => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state, parent_worker_id: null,
});
const turn = () => ({
  turn_id: "turn-1", state: "finished", created_at_ms: now,
  user_entries: [{ kind: "task", text: "你好", created_at_ms: now }],
  events: [], final_answer: "你好！", completion: { stop_reason: "TurnComplete" },
});
const session = (id, name, groupId, ordinal, mailbox) => ({
  session_id: id, display_name: name, ordinal, group_id: groupId,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker("ready")], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [], turns: id === "session-a" ? [turn()] : [],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
  ...(mailbox ? { mailbox } : {}),
});
const groups = [
  { id: "team-core", name: "Timem 开发" },
  { id: "team-web", name: "前端" },
];
// Group mail as the Host projects it: one id, the sender, and the other
// recipients so the panel can show the thread.
const groupMail = {
  mailbox_name: "id_alice001",
  mails: [
    {
      id: "mail_team001", from: "id_bob00001", msg: "standup 10:00", created_at_ms: now,
      delivered: true, read: true, receipt_sent: true,
      recipients: ["id_carol001"],
    },
    {
      id: "mail_direct1", from: "id_bob00001", msg: "just you", created_at_ms: now - 1,
      delivered: true, read: true, receipt_sent: true,
    },
  ],
  sent: [
    {
      id: "mail_team002", to: "id_bob00001", msg: "ship it", created_at_ms: now - 2,
      status: "read", resp_timeout_secs: 600, notified: true,
      recipients: ["id_bob00001", "id_carol001"],
    },
  ],
  unread: 0,
};
let sessions = [
  session("session-a", "Alice", "team-core", 0, groupMail),
  { ...session("session-b", "Bob", "team-core", 1, null), state: "interrupted", workers: [worker("interrupted")] },
  session("session-c", "Carol", null, 0, null),
];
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
  sessions, role_library: { roles: [], groups: [] }, session_groups: groups,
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
        length = Number(buffer.readBigUInt64(2)); offset = 10;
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
  let eventSequence = 0;
  const commands = [];
  const renameReplies = new Map();
  const peers = new Set();
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const broadcast = (event) => {
    eventSequence += 1;
    for (const peer of peers) peer.send({ type: "semantic_event", event_seq: eventSequence, event });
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
    socket.on("error", () => {});
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
      if (command.type === "session_rename") {
        renameReplies.set(command.command_id, (status, error) => peer.send({
          type: "command_ack", command_id: command.command_id, status, error,
        }));
      }
      // The Host is authoritative: apply the move and announce it. The
      // browser must not place the Session before this event.
      if (command.type === "mailbox_get") {
        const target = sessions.find((s) => s.session_id === command.session_id);
        if (target?.mailbox) peer.send({ type: "semantic_event", event_seq: ++eventSequence, event: { type: "mailbox_updated", session_id: command.session_id, mailbox: target.mailbox } });
      }
      if (command.type === "session_group_create") {
        const created = { id: `team-${groups.length + 1}`, name: command.name };
        groups.push(created);
        broadcast({ type: "session_groups_updated", groups });
      }
      if (command.type === "session_create") {
        const created = session(`session-${sessions.length + 1}`, command.display_name || "New", command.group_id ?? null, sessions.length, null);
        sessions.push(created);
        broadcast({ type: "session_created", session: created, user_initiated: true });
      }
      if (command.type === "session_group_move") {
        const moved = sessions.find((s) => s.session_id === command.session_id);
        if (moved) {
          moved.group_id = command.group_id ?? null;
          const ordinal = sessions
            .filter((s) => s.session_id !== moved.session_id && (s.group_id ?? null) === (command.group_id ?? null))
            .length;
          moved.ordinal = ordinal;
          broadcast({ type: "session_group_changed", session_id: moved.session_id, group_id: command.group_id ?? null });
        }
      }
    });
    peers.add(peer);
    socket.on("close", () => peers.delete(peer));
    // Chrome resets sockets on reload/close; that is not a test failure.
    socket.on("error", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
    // A real Host publishes mailbox snapshots as events, never in hello.
    for (const s of sessions) {
      if (s.mailbox) peer.send({ type: "semantic_event", event_seq: ++eventSequence, event: { type: "mailbox_updated", session_id: s.session_id, mailbox: s.mailbox } });
    }
  });
  await new Promise((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
  const port = server.address().port;
  return { url: `http://127.0.0.1:${port}/?token=ui`, commands, renameReplies, broadcast, close: () => server.close() };
}

async function readDevToolsPort(profile) {
  try {
    const text = await readFile(join(profile, "DevToolsActivePort"), "utf8");
    const port = Number(text.trim().split("\n")[0]);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}

async function stopBrowserProcess(child, profile) {
  if (child.exitCode === null) child.kill("SIGTERM");
  for (let i = 0; i < 50 && child.exitCode === null; i += 1) await sleep(20);
  if (child.exitCode === null) child.kill("SIGKILL");
  await rm(profile, { recursive: true, force: true }).catch(() => {});
}

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-team-mail-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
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
    await new Promise((resolveOpen, rejectOpen) => {
      socket.addEventListener("open", resolveOpen, { once: true });
      socket.addEventListener("error", rejectOpen, { once: true });
    });
    let sequence = 0;
    const requests = new Map();
    const pageErrors = [];
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.exceptionThrown") pageErrors.push(message.params.exceptionDetails?.text ?? "exception");
      if (!message.id || !requests.has(message.id)) return;
      const { resolve: resolveRequest, reject: rejectRequest } = requests.get(message.id);
      requests.delete(message.id);
      if (message.error) rejectRequest(new Error(message.error.message));
      else resolveRequest(message.result);
    });
    const call = (method, params = {}) => new Promise((resolveRequest, rejectRequest) => {
      const id = ++sequence;
      requests.set(id, { resolve: resolveRequest, reject: rejectRequest });
      socket.send(JSON.stringify({ id, method, params }));
    });
    await call("Runtime.enable"); await call("Page.enable");
    await call("Log.enable");
    const consoleLog = [];
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.consoleAPICalled") consoleLog.push(message.params.type + ": " + message.params.args.map((a) => a.value ?? a.description ?? "").join(" "));
      if (message.method === "Log.entryAdded") consoleLog.push("log." + message.params.entry.level + ": " + message.params.entry.text);
      if (message.method === "Runtime.exceptionThrown") consoleLog.push("exception: " + JSON.stringify(message.params.exceptionDetails).slice(0, 400));
    });
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    const frames = () => evaluate(`new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))`);
    const center = async (selector) => {
      const point = await evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return null; const r = el.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
      assert(point, `element not found: ${selector}`);
      return point;
    };
    const click = async (selector) => {
      const point = await center(selector);
      await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y, button: "none" });
      for (const type of ["mousePressed", "mouseReleased"]) {
        await call("Input.dispatchMouseEvent", { type, x: point.x, y: point.y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1 });
      }
    };
    // dnd-kit's pointer sensor activates after a 200ms hold within 5px.
    const drag = async (fromSelector, toSelector) => {
      const from = await center(fromSelector);
      const to = await center(toSelector);
      await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: from.x, y: from.y, button: "none" });
      await call("Input.dispatchMouseEvent", { type: "mousePressed", x: from.x, y: from.y, button: "left", buttons: 1, clickCount: 1 });
      await sleep(320);
      const steps = 8;
      for (let i = 1; i <= steps; i += 1) {
        await call("Input.dispatchMouseEvent", {
          type: "mouseMoved", x: from.x + (to.x - from.x) * i / steps, y: from.y + (to.y - from.y) * i / steps,
          button: "left", buttons: 1,
        });
        await sleep(20);
      }
      await sleep(80);
      await call("Input.dispatchMouseEvent", { type: "mouseReleased", x: to.x, y: to.y, button: "left", buttons: 0, clickCount: 1 });
    };
    return {
      call, evaluate, frames, click, drag,
      diagnostics: () => ({ pageErrors, consoleLog }),
      async close() { socket.close(); await stopBrowserProcess(child, profile); },
    };
  } catch (error) {
    await stopBrowserProcess(child, profile);
    throw error;
  }
}

const rowFor = (id) => `[data-session-id="${id}"]`;

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  const exists = (selector) => browser.evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
  const text = (selector) => browser.evaluate(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? ""`);
  const moves = () => host.commands.filter((c) => c.type === "session_group_move");
  try {
    await waitFor(() => exists(".session-list"), "session navigation missing");
    await sleep(800);
    // Single recent view: no grouped/timeline switch, teams are blocks placed
    // at their most active member, and a team title shows a bare count.
    assert(!(await exists(".session-view-switch")), "the sidebar must not offer a second view");
    await waitFor(() => exists(".session-team-block[data-team-id='team-core']"), async () => `team block missing: ${await browser.evaluate(`document.querySelector('.session-list')?.innerHTML?.slice(0, 600)`)}`);
    const coreHeading = await text(".session-team-block[data-team-id='team-core'] .session-group-heading");
    assert(coreHeading.includes("Timem 开发"), `team heading name: ${coreHeading}`);
    assert(coreHeading.includes("2") && !coreHeading.includes("人") && !/member/i.test(coreHeading), `team count must be a bare number: ${coreHeading}`);
    assert((await browser.evaluate(`document.querySelector(".session-team-block[data-team-id='team-core'] .session-group-count")?.textContent`)) === "2", "team count element");
    assert(await exists(".session-team-block[data-team-id='team-core'] button.session-group-toggle[aria-expanded='true']"), "nonempty team starts open");
    // Carol (no team) stands on her own with the no-team hint on hover.
    assert((await browser.evaluate(`document.querySelector('${rowFor("session-c")}')?.closest('.session-team-block')`)) === null, "teamless Session must not sit inside a team block");
    assert((await browser.evaluate(`document.querySelector('${rowFor("session-c")} .session')?.getAttribute('title')`))?.includes("未加入团队"), "teamless row hover hint");
    assert((await browser.evaluate(`document.querySelector('${rowFor("session-a")} .session')?.getAttribute('title')`))?.includes("团队: Timem 开发"), "team row hover hint names the team");

    // A status replaces the decorative bot, it must not displace the label.
    const alignment = await browser.evaluate(`(() => {
      const box = (selector) => document.querySelector(selector).getBoundingClientRect();
      const idle = box('${rowFor("session-a")} .session-member-icon svg');
      const stopped = box('${rowFor("session-b")} .session-interrupted-icon svg');
      const label = (id) => box('[data-session-id="' + id + '"] .session-name').left;
      return { idle: idle.left + idle.width / 2, stopped: stopped.left + stopped.width / 2,
        names: [label('session-a'), label('session-b')], single: label('session-c') };
    })()`);
    assert(Math.abs(alignment.idle - alignment.stopped) < 1 && alignment.names[0] === alignment.names[1]
      && alignment.single < alignment.names[0], `team icon and name columns: ${JSON.stringify(alignment)}`);

    // Split button: main part = new Agent; the arrow opens a menu with the
    // new-team entry.
    assert((await browser.evaluate(`document.querySelector('.new-session-group')?.getAttribute('aria-label')`)) === "新建 Agent", "main button label");
    assert((await exists(".split-button-arrow")), "split arrow missing");
    await browser.click(".split-button-arrow");
    await waitFor(() => exists(".split-button-menu"), "split menu must open");
    const splitItems = await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).map((el) => el.textContent)`);
    assert(splitItems.join("|") === "新建 Agent|新建团队", `split menu items: ${JSON.stringify(splitItems)}`);
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === '新建团队')?.click()`);
    await waitFor(() => exists(".session-group-editor"), "new-team form must open");
    assert((await browser.evaluate(`document.querySelector('.split-button-menu')`)) === null, "split menu must close after a choice");
    // Create a team through the real form; the Host confirms, then the UI
    // offers to create the first Agent in it.
    await browser.evaluate(`(() => { const input = document.querySelector('.session-group-editor input'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, '设计'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await browser.evaluate(`document.querySelector('.session-group-editor')?.requestSubmit()`);
    await waitFor(async () => (await exists(".session-team-block[data-team-id='team-3']")), "created team block must appear from the Host list");
    assert((await text(".session-team-block[data-team-id='team-3'] .session-group-count")) === "0", "empty team count");
    assert(!(await exists("[data-team-id='team-3'] :is(.session-team-branches, .session-team-more)")), "a new empty team has neither branches nor a fold action");
    await waitFor(() => exists(".session-team-offer"), "first-Agent guide must appear after the Host confirms the team");
    assert((await text(".session-team-offer-text")).includes("设计"), "guide names the team");
    await browser.click(".session-team-offer-accept");
    await waitFor(() => exists(".new-session-backdrop"), "new Agent dialog must open from the guide");
    assert((await browser.evaluate(`document.querySelector('.new-session-backdrop .session-group-choice select')?.value`)) === "team-3", "the guide's dialog must target the new team");
    // Close the dialog (the next steps exercise the sidebar underneath).
    await browser.click(".new-session-backdrop .icon-button");
    await waitFor(async () => !(await exists(".new-session-backdrop")), "new Agent dialog must close");

    // Without hover the team control wrapper is transparent to hit testing:
    // the last stretch of a session row stays clickable as the Session itself
    // (the hidden team button must not shadow the row tail).
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 400, y: 400 });
    await sleep(200);
    const teamHit = await browser.evaluate(`(() => { const row = document.querySelector('${rowFor("session-c")}'); const c = row.querySelector('.session-more-button').getBoundingClientRect(); const hit = document.elementFromPoint(c.left + c.width / 2, c.top + c.height / 2); return { visible: getComputedStyle(row.querySelector('.session-more-button')).opacity, inControl: !!hit?.closest('.session-action-control'), inSession: !!hit?.closest('.session') }; })()`);
    assert(Number(teamHit.visible) === 0 && !teamHit.inControl && teamHit.inSession, `team control wrapper must not shadow the row without hover: ${JSON.stringify(teamHit)}`);

    // The team menu is keyboard/pointer reachable from the row and offers
    // every team plus "leave"; the current team is marked and disabled.
    await browser.evaluate(`document.querySelector('${rowFor("session-c")}')?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...(await (async () => { const p = await browser.evaluate(`(() => { const r = document.querySelector('${rowFor("session-c")}').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`); return p; })()) });
    await waitFor(() => browser.evaluate(`getComputedStyle(document.querySelector('${rowFor("session-c")} .session-more-button')).opacity === '1'`), "team button must appear on hover");
    await browser.evaluate(`document.querySelector('${rowFor("session-c")} .session-more-button')?.click()`);
    await waitFor(() => exists(`${rowFor("session-c")} .session-team-menu`), "team menu must open");
    const rowActions = await browser.evaluate(`(() => {
      const row = document.querySelector('${rowFor("session-c")}');
      const buttons = [...row.querySelectorAll('.session-action-button')];
      return { sizes: buttons.map((button) => [button.offsetWidth, button.offsetHeight]), labels: [...row.querySelectorAll('.session-actions-menu button')].map((button) => button.textContent.trim()) };
    })()`);
    assert(JSON.stringify(rowActions.labels) === JSON.stringify(["移动到团队", "重命名"])
      && rowActions.sizes.length === 2 && rowActions.sizes.every(([w, h]) => w === h && w >= 18 && w <= 22), `compact row actions: ${JSON.stringify(rowActions)}`);
    await browser.click(`${rowFor("session-c")} .session-rename-action`);
    await waitFor(() => exists(`${rowFor("session-c")} .session-rename-input`), "rename opens the inline editor");
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await waitFor(async () => !(await exists(`${rowFor("session-c")} .session-rename-input`)), "Escape closes the inline editor");
    // Carol is not selected. Hold the Host response so the duplicate draft
    // would be visible if the client mistook submission/ACK for a projection.
    const renameRow = rowFor("session-c");
    const renameCommands = () => host.commands.filter((c) => c.type === "session_rename");
    const editName = async (name, blur = false) => {
      await browser.click(`${renameRow} .session-more-button`);
      await browser.click(`${renameRow} .session-rename-action`);
      await waitFor(() => exists(`${renameRow} .session-rename-input`), "reopen rename editor");
      await browser.evaluate(`document.querySelector('${renameRow} .session-rename-input').select()`);
      await browser.call("Input.insertText", { text: name });
      if (blur) await browser.evaluate(`document.querySelector('${renameRow} .session-rename-input').blur()`);
      else await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    };
    await editName("Alice");
    await waitFor(() => renameCommands().length === 1, "rename sent once");
    await waitFor(() => exists(`${renameRow}[aria-busy='true']`), "rename pending");
    assert(await text(`${renameRow} .session-name`) === "Carol", "pending rename must keep the Host name");
    host.renameReplies.get(renameCommands()[0].command_id)("rejected", "Agent name already exists");
    await waitFor(() => text(".session-rename-notice [role='alert']").then((v) => v.includes("已被其他 Agent 使用")), "visible sidebar conflict for non-selected Agent");
    assert(await text(`${renameRow} .session-name`) === "Carol" && !(await exists(`${renameRow}[aria-busy='true']`)), "rejection leaves original name and permits retry");
    await editName("   ", true);
    await waitFor(() => text(".session-rename-notice").then((v) => v.includes("不能为空")), "visible blank name failure on blur");
    assert(renameCommands().length === 1, "blank name must not be sent");
    await editName("Carol", true);
    await waitFor(async () => !(await exists(`${renameRow} .session-rename-input`)), "unchanged name closes editor");
    assert(renameCommands().length === 1 && !(await exists(".session-rename-notice")), "unchanged name is not a failure or command");
    await editName("Carol Revised");
    await waitFor(() => renameCommands().length === 2, "retry sent");
    host.renameReplies.get(renameCommands()[1].command_id)("committed");
    await browser.evaluate("new Promise(requestAnimationFrame)");
    assert(await text(`${renameRow} .session-name`) === "Carol", "committed ACK must not project a name");
    host.broadcast({ type: "session_renamed", session_id: "session-c", display_name: "Carol Revised" });
    await waitFor(async () => !(await exists(`${renameRow}[aria-busy='true']`)), "projection clears pending state");
    await waitFor(() => text(`${renameRow} .session-name`).then((v) => v === "Carol Revised"), "Host projection changes the name");
    host.broadcast({ type: "session_renamed", session_id: "session-c", display_name: "Carol" });
    await waitFor(() => text(`${renameRow} .session-name`).then((v) => v === "Carol"), "restore fixture name for subsequent checks");
    console.log("PASS Agent rename: original while pending and after rejection, visible failure, retry, ACK is not projection");
    await browser.evaluate(`Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (text) => { window.copiedSessionId = text; } } })`);
    await browser.click(`${rowFor("session-c")} .session-copy-id`);
    await waitFor(() => browser.evaluate(`window.copiedSessionId === 'session-c'`), "copies the exact session ID");
    await browser.click(`${rowFor("session-c")} .session-more-button`);
    await browser.click(`${rowFor("session-c")} .session-move-action`);
    const options = await browser.evaluate(`Array.from(document.querySelectorAll('${rowFor("session-c")} .session-team-option:not(.session-team-back)')).map((el) => ({ text: el.textContent, checked: el.getAttribute('aria-pressed'), disabled: el.disabled }))`);
    assert(options.length === 4, `three teams + leave: ${JSON.stringify(options)}`);
    assert(options[0].text === "Timem 开发" && options[0].checked === "false", `first team option: ${JSON.stringify(options[0])}`);
    assert(options[3].text.startsWith("移出团队") && options[3].checked === "true" && options[3].disabled, `leave is current for a teamless Session: ${JSON.stringify(options[3])}`);
    // Choosing a team sends exactly one move command and closes the menu.
    await browser.evaluate(`document.querySelectorAll('${rowFor("session-c")} .session-team-option:not(.session-team-back)')[1]?.click()`);
    await waitFor(() => moves().length === 1, `menu must send session_group_move: ${JSON.stringify(host.commands.map((c) => c.type))}`);
    assert(moves()[0].session_id === "session-c" && moves()[0].group_id === "team-web", JSON.stringify(moves()[0]));
    await waitFor(async () => !(await exists(`${rowFor("session-c")} .session-team-menu`)), "menu must close after choosing");
    // Placement is Host-authoritative: the row moves when the event lands.
    await waitFor(async () => await browser.evaluate(`(() => { const row = document.querySelector('${rowFor("session-c")}'); return Boolean(row && row.closest('.session-team-block')?.textContent?.includes('前端')); })()`), "row must move only on the Host event");
    assert((await text(".session-team-block[data-team-id='team-web'] .session-group-count")) === "1", "team-web count after the move");

    // Cross-team drag: Bob (Timem 开发) onto Carol (前端) sends the move.
    const before = moves().length;
    await browser.drag(`${rowFor("session-b")} .session-name`, `${rowFor("session-c")} .session-name`);
    await waitFor(() => moves().length === before + 1, `drag must send session_group_move: ${JSON.stringify(host.commands.map((c) => c.type))}`);
    const dragged = moves()[moves().length - 1];
    assert(dragged.session_id === "session-b" && dragged.group_id === "team-web", JSON.stringify(dragged));
    await waitFor(async () => await browser.evaluate(`(() => { const row = document.querySelector('${rowFor("session-b")}'); return Boolean(row && row.closest('.session-team-block')?.textContent?.includes('前端')); })()`), "dragged row must move on the Host event");
    // No optimistic move was ever recorded locally: the number of move
    // commands equals the number of intended moves, nothing else.
    assert(moves().length === 2, `only the two intended moves: ${JSON.stringify(moves())}`);
    // The source team counts the remaining member only; the empty team
    // created above keeps its block at the end of the list so its header
    // actions stay reachable.
    await waitFor(async () => (await text(".session-team-block[data-team-id='team-core'] .session-group-count")) === "1", "source team count after the drag");
    assert((await browser.evaluate(`(() => { const blocks = Array.from(document.querySelectorAll('.session-team-block')); return blocks.at(-1)?.dataset.teamId; })()`)) === "team-3", "an empty team trails the recent view");
    assert((await browser.evaluate(`document.querySelector(".session-team-block[data-team-id='team-3'] .session-group-new")?.disabled`)) === false, "empty team still offers new Agent");
    assert((await text(".session-team-block[data-team-id='team-web'] .session-group-count")) === "2", "team-web count after the drag");
    // Inside one team the recent view orders members by activity, so a drag
    // between two rows of the same team sends nothing (no invisible reorder).
    await browser.drag(`${rowFor("session-c")} .session-name`, `${rowFor("session-b")} .session-name`);
    await sleep(300);
    assert(moves().length === 2 && !host.commands.some((c) => c.type === "session_reorder"), `an in-team drag must not send commands: ${JSON.stringify(host.commands.map((c) => c.type))}`);
    // Team blocks are not draggable items: a drag started on a heading must
    // not emit any command.
    const commandsBefore = host.commands.length;
    await browser.drag(".session-team-block[data-team-id='team-web'] .session-group-name", ".session-team-block[data-team-id='team-3'] .session-group-name");
    await sleep(300);
    assert(host.commands.length === commandsBefore, `team heading drag must not send commands: ${JSON.stringify(host.commands.slice(commandsBefore))}`);

    // Leaving a team goes through the row menu (the recent view has no
    // "no team" bucket heading to drop on).
    await browser.evaluate(`document.querySelector('${rowFor("session-b")}')?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...(await (async () => { const p = await browser.evaluate(`(() => { const r = document.querySelector('${rowFor("session-b")}').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`); return p; })()) });
    await waitFor(() => browser.evaluate(`getComputedStyle(document.querySelector('${rowFor("session-b")} .session-more-button')).opacity === '1'`), "team button must appear on hover (Bob)");
    await browser.evaluate(`document.querySelector('${rowFor("session-b")} .session-more-button')?.click()`);
    await waitFor(() => exists(`${rowFor("session-b")} .session-team-menu`), "team menu must open (Bob)");
    await browser.click(`${rowFor("session-b")} .session-move-action`);
    await browser.evaluate(`Array.from(document.querySelectorAll('${rowFor("session-b")} .session-team-option')).find((el) => el.textContent.startsWith('移出团队'))?.click()`);
    await waitFor(() => moves().length === 3, `leave must send the move: ${JSON.stringify(host.commands.map((c) => c.type))}`);
    assert(moves()[2].session_id === "session-b" && moves()[2].group_id === null, JSON.stringify(moves()[2]));
    await waitFor(async () => await browser.evaluate(`document.querySelector('${rowFor("session-b")}')?.closest('.session-team-block')`) === null, "left row must leave the block on the Host event");

    // Mailbox panel: the group mail names the thread; the direct mail does not.
    await browser.click(rowFor("session-a"));
    await waitFor(() => exists(".mailbox-header-button"), "mailbox header button missing");
    const headerButton = await browser.evaluate(`(() => { const b = document.querySelector('.mailbox-header-button'); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height, expanded: b.getAttribute('aria-expanded'), vw: innerWidth, vh: innerHeight }; })()`);
    assert(headerButton && headerButton.w > 0, `mailbox header button missing/collapsed: ${JSON.stringify(headerButton)}`);
    // The header re-renders right after Session selection (endpoint/meta
    // pills settle); a click that lands during that render is dropped. Wait
    // for two quiet frames, then click, retrying once like a human would.
    for (let attempt = 0; attempt < 3 && !(await exists("#mailbox-panel")); attempt += 1) {
      await browser.frames();
      await browser.frames();
      await browser.click(".mailbox-header-button");
      await sleep(150);
    }
    await waitFor(() => exists("#mailbox-panel"), async () => `mailbox panel did not open: button=${JSON.stringify(headerButton)} cmds=${JSON.stringify(host.commands.map((c) => c.type))}`, 5000);
    await waitFor(() => exists("#mailbox-panel .mailbox-item-line"), async () => `mailbox panel items missing: cmds=${JSON.stringify(host.commands.map((c) => c.type))} text=${(await text("#mailbox-panel")).slice(0, 300)}`, 15000);
    const lines = await browser.evaluate(`Array.from(document.querySelectorAll('#mailbox-panel .mailbox-item-line')).map((el) => el.textContent)`);
    const group = lines.find((l) => l.includes("standup 10:00"));
    assert(group && group.includes("id_carol001"), `group mail must show its other recipients: ${JSON.stringify(lines)}`);
    const direct = lines.find((l) => l.includes("just you"));
    assert(direct && !direct.includes("id_carol001"), `direct mail must not show a thread: ${JSON.stringify(lines)}`);
    const sentLines = await browser.evaluate(`Array.from(document.querySelectorAll('#mailbox-panel .mailbox-sent-line, #mailbox-panel details')).map((el) => el.textContent)`);
    assert(sentLines.some((l) => l.includes("ship it") && l.includes("id_carol001")), `sent group mail lists every recipient: ${JSON.stringify(sentLines)}`);

    // At the narrowest supported width, the menu must stay inside the
    // scrolling list, not just the viewport, and must accept real clicks.
    await browser.evaluate(`document.querySelector('.app-shell').style.setProperty('--left-sidebar-width', '180px')`);
    for (const theme of ["dark", "light"]) {
      await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
      await browser.frames();
      await browser.evaluate(`document.querySelector('${rowFor("session-a")} .session-more-button')?.click()`);
      await waitFor(() => exists(`${rowFor("session-a")} .session-team-menu`), `menu must open (${theme})`);
      const geometry = await browser.evaluate(`(() => {
        const menu = document.querySelector('${rowFor("session-a")} .session-team-menu');
        const { left, right, bottom } = menu.getBoundingClientRect();
        const list = menu.closest('.session-list');
        const listLeft = list.getBoundingClientRect().left;
        return {
          left, right, bottom, listLeft, listRight: listLeft + list.clientWidth,
          viewport: innerWidth, height: innerHeight,
          color: getComputedStyle(menu.querySelector('.session-team-option')).color,
          bg: getComputedStyle(menu).backgroundColor,
        };
      })()`);
      assert(geometry.right <= geometry.viewport + 1 && geometry.bottom <= geometry.height + 1, `menu inside viewport (${theme}): ${JSON.stringify(geometry)}`);
      assert(geometry.left >= geometry.listLeft - 1 && geometry.right <= geometry.listRight + 1, `menu inside list (${theme}): ${JSON.stringify(geometry)}`);
      assert(geometry.color !== geometry.bg && geometry.color !== "rgba(0, 0, 0, 0)", `menu text legible (${theme}): ${JSON.stringify(geometry)}`);
      assert(geometry.bg !== "rgba(0, 0, 0, 0)", `menu has a surface (${theme}): ${JSON.stringify(geometry)}`);
      // The button is a toggle: pressing it again closes the menu without
      // sending anything, so the theme pass never mutates membership.
      const beforeMoves = moves().length;
      await browser.click(`${rowFor("session-a")} .session-more-button`);
      await waitFor(async () => !(await exists(`${rowFor("session-a")} .session-team-menu`)), `menu must close on toggle (${theme})`);
      assert(moves().length === beforeMoves, `opening/closing the menu must not move (${theme})`);
      // A real choice does send: pick the *other* team (the one session-a
      // is not in), and the Host places it. Alternating keeps both theme
      // passes exercising the same transition.
      const otherTeam = theme === "dark" ? "前端" : "Timem 开发";
      const otherId = theme === "dark" ? "team-web" : "team-core";
      await browser.click(`${rowFor("session-a")} .session-more-button`);
      await waitFor(() => exists(`${rowFor("session-a")} .session-team-menu`), `menu must reopen (${theme})`);
      await browser.click(`${rowFor("session-a")} .session-move-action`);
      const option = `${rowFor("session-a")} .session-team-option:nth-of-type(${theme === "dark" ? 3 : 2})`;
      assert((await text(option)) === otherTeam, `move target (${theme})`);
      await browser.click(option);
      await waitFor(() => moves().length === beforeMoves + 1, `choosing a team must send the move (${theme})`);
      assert(moves()[moves().length - 1].session_id === "session-a" && moves()[moves().length - 1].group_id === otherId, JSON.stringify(moves()));
      await waitFor(async () => await browser.evaluate(`(() => { const row = document.querySelector('${rowFor("session-a")}'); return Boolean(row && row.closest('.session-group')?.textContent?.includes(${JSON.stringify(otherTeam)})); })()`), `session-a must move to ${otherTeam} on the Host event (${theme})`);
      await waitFor(async () => !(await exists(`${rowFor("session-a")} .session-team-menu`)), `menu must close after a choice (${theme})`);

      // Composer placeholder tells the user an Agent inside a team can direct
      // the whole team; a teamless Agent keeps the ordinary hint. Both the
      // collapsed textarea and the expanded editor follow the same rule.
      const placeholderOf = (selector) => browser.evaluate(`document.querySelector(${JSON.stringify(selector)})?.getAttribute('placeholder') ?? ''`);
      await browser.click(`${rowFor("session-a")} .session`);
      await waitFor(async () => (await placeholderOf(".composer textarea")).includes("也可以指挥整个团队做事情"), `team member placeholder (${theme}): ${await placeholderOf(".composer textarea")}`);
      await browser.click(".composer .text-field-expand");
      await waitFor(async () => (await placeholderOf(".expanded-text-editor textarea")).includes("也可以指挥整个团队做事情"), `team member expanded placeholder (${theme}): ${await placeholderOf(".expanded-text-editor textarea")}`);
      await browser.evaluate(`document.querySelector(".expanded-text-collapse")?.click()`);
      // Earlier steps move Carol into a team, so pick whichever Agent the Host
      // currently reports as teamless (the row hover hint says so).
      const teamless = await browser.evaluate(`["session-a","session-b","session-c"].find((id) => document.querySelector('[data-session-id="' + id + '"] .session')?.getAttribute('title')?.includes("未加入团队")) ?? null`);
      assert(teamless, `the scenario must keep a teamless Agent (${theme})`);
      await browser.click(`${rowFor(teamless)} .session`);
      await waitFor(async () => (await placeholderOf(".composer textarea")) === "输入问题，或按发送直接继续...", `teamless placeholder (${theme}): ${await placeholderOf(".composer textarea")}`);
      console.log(`team/mail acceptance: ${theme} passed`);
    }
    const { pageErrors } = browser.diagnostics();
    assert(pageErrors.length === 0, `page errors: ${JSON.stringify(pageErrors)}`);
    console.log("team/mail acceptance: all checks passed");
  } finally {
    await browser.close();
    host.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
