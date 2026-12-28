// Session team + team mail acceptance: drives real Chrome against the built
// dist with a scripted WebSocket host that speaks the team v2 protocol (the
// Host builds a team with its admin in one step and projects the roster).
// Verifies the single recent view (team blocks with a bare count, no view
// switch), the split button's new-team flow through the real creation dialog
// (the Host's result names the admin, which the client enters; no first-Agent
// offer, no team picker when creating an Agent), that a member can be neither
// moved nor renamed and that no drag ever sends a membership command, the
// Host-authoritative rename of a standalone Agent, and the mailbox panel's
// thread line for a group mail, across themes.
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
// Teams as the Host projects them (version 2): every member with its role and
// per-role index; the client renders this and nothing else.
const groups = [
  { id: "team-core", name: "Timem 开发", version: 2, lead_session_id: "session-a",
    members: [{ session_id: "session-a", display_name: "Alice", role: "admin", index: 1 }, { session_id: "session-b", display_name: "Bob", role: "worker", index: 1 }] },
  { id: "team-web", name: "前端", version: 2, lead_session_id: "session-d",
    members: [{ session_id: "session-d", display_name: "Dan", role: "admin", index: 1 }] },
];
const sessionsOf = (groupId) => sessions.filter((x) => x.group_id === groupId);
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
  { ...session("session-a", "Alice", "team-core", 0, groupMail), team_role: "admin", team_index: 1 },
  { ...session("session-b", "Bob", "team-core", 1, null), state: "interrupted", workers: [worker("interrupted")], team_role: "worker", team_index: 1 },
  session("session-c", "Carol", null, 0, null),
  { ...session("session-d", "Dan", "team-web", 0, null), team_role: "admin", team_index: 1 },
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
      if (command.type === "session_create") {
        // v2: a team is never chosen here; a command carrying one is refused.
        if (command.group_id) {
          peer.send({ type: "command_ack", command_id: command.command_id, status: "rejected", error: "session_group_join_disabled" });
          return;
        }
        const created = session(`session-${sessions.length + 1}`, command.display_name || "New", null, sessions.length, null);
        sessions.push(created);
        broadcast({ type: "session_created", session: created, user_initiated: true });
      }
      // v2: the one-step creation. The Host names the admin and the members,
      // persists every Session, and only then answers with the typed result.
      // The projection here carries the admin alone (not the requested four
      // members) on purpose: the client must enter the admin the typed result
      // names, never one it infers from counts, and the admin's Session is
      // published as a background fact (`user_initiated` false) so that the
      // "enter the admin" step can only be the result's doing.
      if (command.type === "session_group_create") {
        const groupId = `team-${groups.length + 1}`;
        const admin = { ...session(`session-${sessions.length + 1}`, "管理员-1", groupId, 0, null), team_role: "admin", team_index: 1 };
        sessions.push(admin);
        broadcast({ type: "session_created", session: admin, user_initiated: false });
        groups.push({ id: groupId, name: command.name, version: 2, lead_session_id: admin.session_id,
          members: [{ session_id: admin.session_id, display_name: "管理员-1", role: "admin", index: 1 }] });
        broadcast({ type: "session_groups_updated", groups });
        peer.send({ type: "session_group_created", request_id: command.command_id, group_id: groupId, admin_session_id: admin.session_id });
      }
      // v2: the Host refuses any move of a member (membership changes only
      // through the roster dialog's atomic member update). Kept so that a
      // client that still sent one would be visible in `commands`.
      if (command.type === "session_group_move") {
        peer.send({ type: "command_ack", command_id: command.command_id, status: "rejected", error: "session_is_team_member" });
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
    // v2: the real creation dialog (a native <dialog>), the name focused.
    const createDialog = "dialog[data-testid='team-create-dialog'][open]";
    await waitFor(() => exists(createDialog), "new-team dialog must open");
    assert((await browser.evaluate(`document.querySelector('.split-button-menu')`)) === null, "split menu must close after a choice");
    assert((await browser.evaluate(`document.activeElement === document.querySelector(${JSON.stringify(createDialog + " .team-create-name input")})`)) === true, "the team name takes the focus on open");
    // The Host builds the team with its one admin; the client sends one
    // command and places nothing before the Host's result and projection.
    const creates = () => host.commands.filter((c) => c.type === "session_group_create");
    const commandCountBefore = host.commands.length;
    // Commands the client sends on its own after the result (selecting the
    // admin reads its usage/mailbox and focuses it) are reads, not writes.
    const writes = (list) => list.filter((c) => !["session_focus", "session_resource_usage_query", "mailbox_get", "turn_history_get", "session_get"].includes(c.type));
    await browser.evaluate(`(() => { const input = document.querySelector(${JSON.stringify(createDialog + " .team-create-name input")}); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, '设计'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await browser.evaluate(`document.querySelector(${JSON.stringify(createDialog + " [data-testid='team-create-submit']")}).click()`);
    await waitFor(() => creates().length === 1, "one session_group_create must be sent");
    // Between the click and the typed result nothing but the creation is
    // written: no roster edit, no move, no second creation.
    assert(writes(host.commands.slice(commandCountBefore)).every((c) => c.type === "session_group_create"), `nothing else is written for a creation before the result: ${JSON.stringify(writes(host.commands.slice(commandCountBefore)).map((c) => c.type))}`);
    const create = creates()[0];
    assert(create.name === "设计" && create.members && create.members.worker === 2 && create.members.quality === 1 && create.members.aesthetic === 0, `creation carries the counts as chosen: ${JSON.stringify(create)}`);
    assert(!("group_id" in create) && !("admin" in create), "the admin is fixed and not a field");
    assert(writes(host.commands.slice(commandCountBefore)).length === 1, `still exactly one write after the result: ${JSON.stringify(writes(host.commands.slice(commandCountBefore)).map((c) => c.type))}`);
    await waitFor(() => exists(".session-team-block[data-team-id='team-3']"), "created team block must appear from the Host list");
    const newCount = await text(".session-team-block[data-team-id='team-3'] .session-group-count");
    assert(newCount === "1", `a new team counts its admin: ${JSON.stringify(newCount)} rows=${JSON.stringify(await browser.evaluate(`[...document.querySelectorAll("[data-team-id='team-3'] [data-session-id]")].map((r) => r.dataset.sessionId)`))}`);
    // The result names the admin: the client enters it with the team open.
    const adminId = (await browser.evaluate(`document.querySelector(".session-team-block[data-team-id='team-3'] [data-session-id]")?.dataset.sessionId`));
    assert(adminId && (await browser.evaluate(`document.querySelector('${rowFor(adminId)} button.session')?.getAttribute('aria-current')`)) === "page", "the admin the Host named is entered");
    await waitFor(() => exists("[data-testid='team-entered-notice']"), "the entered notice names the team and the admin");
    assert((await text("[data-testid='team-entered-notice']")).includes("设计") && (await text("[data-testid='team-entered-notice']")).includes("管理员-1"), `entered notice: ${await text("[data-testid='team-entered-notice']")}`);
    await waitFor(async () => !(await exists(createDialog)), "creation dialog must close on the result");
    // v2: no first-Agent offer, no empty-team branches or fold action, and no
    // rename/move entry for the Host-named admin.
    assert(!(await exists(".session-team-offer")), "no first-Agent offer exists");
    // The connector is drawn to every visible member (one here); a fold
    // control only exists beyond the preview size.
    assert((await browser.evaluate(`document.querySelectorAll("[data-team-id='team-3'] svg.session-team-branches path").length`)) >= 1, "a one-member team draws its connector to the admin");
    assert(!(await exists("[data-team-id='team-3'] .session-team-more")), "a one-member team has no fold action");
    assert(!(await exists(".session-group-new")), "no new-Agent button on a team header");
    const adminName = await text(`${rowFor(adminId)} .session-name`);
    assert(adminName === "管理员-1", `the Host names the admin: ${adminName}`);

    // The new Agent dialog offers no team choice (an Agent is created outside
    // every team) and closes without sending anything.
    await browser.click(".new-session-group");
    await waitFor(() => exists(".new-session-backdrop"), "new Agent dialog must open");
    assert(!(await exists(".new-session-backdrop .session-group-choice")), "no team picker in the new Agent dialog");
    const commandsBeforeClose = host.commands.length;
    await browser.click(".new-session-backdrop .icon-button");
    await waitFor(async () => !(await exists(".new-session-backdrop")), "new Agent dialog must close");
    assert(host.commands.length === commandsBeforeClose, "closing the new Agent dialog sends nothing");

    // Without hover the team control wrapper is transparent to hit testing:
    // the last stretch of a session row stays clickable as the Session itself
    // (the hidden team button must not shadow the row tail).
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 400, y: 400 });
    await sleep(200);
    const teamHit = await browser.evaluate(`(() => { const row = document.querySelector('${rowFor("session-c")}'); const c = row.querySelector('.session-more-button').getBoundingClientRect(); const hit = document.elementFromPoint(c.left + c.width / 2, c.top + c.height / 2); return { visible: Number(getComputedStyle(row.querySelector('.session-control-wrapper, .session-more-button')).opacity), inControl: Boolean(hit?.closest('.session-more-button, .session-control-wrapper')), inSession: Boolean(hit?.closest('button.session')) }; })()`);
    assert(Number(teamHit.visible) === 0 && !teamHit.inControl && teamHit.inSession, `team control wrapper must not shadow the row without hover: ${JSON.stringify(teamHit)}`);

    // v2: a team member's row menu has no rename and no move (the Host names
    // and places members); the standalone Agent keeps rename. Row action
    // buttons stay compact squares.
    const openMore = async (id) => {
      await browser.evaluate(`document.querySelector('${rowFor(id)}')?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))`);
      const p = await browser.evaluate(`(() => { const r = document.querySelector('${rowFor(id)}').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
      await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: p.x, y: p.y });
      await waitFor(() => browser.evaluate(`getComputedStyle(document.querySelector('${rowFor(id)} .session-more-button')).opacity === '1'`), "team button must appear on hover");
      await browser.evaluate(`document.querySelector('${rowFor(id)} .session-more-button')?.click()`);
      await waitFor(() => exists(`${rowFor(id)} .session-team-menu`), "row menu must open");
      return browser.evaluate(`(() => { const row = document.querySelector('${rowFor(id)}'); const buttons = [...row.querySelectorAll('.session-action-button')]; return { sizes: buttons.map((button) => [button.offsetWidth, button.offsetHeight]), labels: [...row.querySelectorAll('.session-actions-menu button')].map((button) => button.textContent.trim()) }; })()`);
    };
    const memberMenu = await openMore("session-b");
    assert(memberMenu.labels.every((label) => !/重命名|移动/.test(label)) && memberMenu.sizes.length >= 1 && memberMenu.sizes.every(([w, h]) => w === h && w >= 18 && w <= 24), `member row: no rename or move, compact actions: ${JSON.stringify(memberMenu)}`);
    await browser.evaluate(`document.querySelector('${rowFor("session-b")} .session-more-button')?.click()`);
    await waitFor(async () => !(await exists(`${rowFor("session-b")} .session-team-menu`)), "member menu closes on toggle");
    const adminMenu = await openMore(adminId);
    assert(adminMenu.labels.every((label) => !/重命名|移动/.test(label)), `admin row: no rename or move: ${JSON.stringify(adminMenu)}`);
    await browser.evaluate(`document.querySelector('${rowFor(adminId)} .session-more-button')?.click()`);
    await waitFor(async () => !(await exists(`${rowFor(adminId)} .session-team-menu`)), "admin menu closes on toggle");
    const standaloneMenu = await openMore("session-c");
    assert(standaloneMenu.labels.includes("重命名") && standaloneMenu.labels.every((label) => !/移动/.test(label)), `standalone row: rename, no move: ${JSON.stringify(standaloneMenu)}`);
    await browser.evaluate(`document.querySelector('${rowFor("session-c")} .session-more-button')?.click()`);
    await waitFor(async () => !(await exists(`${rowFor("session-c")} .session-team-menu`)), "standalone menu closes on toggle");

    // v2: no drag changes membership. A member dragged onto another team's
    // member, a standalone Agent dragged onto a team and a member dragged onto
    // a standalone Agent all send nothing (no join, leave or transfer).
    const membershipCommands = () => host.commands.filter((c) => ["session_group_move", "session_group_member_update", "session_group_join", "session_group_leave"].includes(c.type));
    await browser.drag(`${rowFor("session-b")} .session-name`, `${rowFor("session-d")} .session-name`);
    await sleep(300);
    await browser.drag(`${rowFor("session-c")} .session-name`, `${rowFor("session-b")} .session-name`);
    await sleep(300);
    await browser.drag(`${rowFor("session-b")} .session-name`, `${rowFor("session-c")} .session-name`);
    await sleep(300);
    assert(membershipCommands().length === 0, `no drag sends a membership command: ${JSON.stringify(host.commands.map((c) => c.type))}`);
    assert((await browser.evaluate(`document.querySelector('${rowFor("session-b")}')?.closest('.session-team-block')?.dataset.teamId`)) === "team-core", "the member stays in its team");
    assert((await browser.evaluate(`document.querySelector('${rowFor("session-c")}')?.closest('.session-team-block')`)) === null, "the standalone Agent stays teamless");

    // Carol is not selected. Hold the Host response so the duplicate draft
    // would be visible if the client mistook submission/ACK for a projection.
    // A refusal is a modal notice (v2): the row keeps the Host's name, the
    // notice names the reason, "back to edit" reopens the editor with the
    // draft, and nothing is sent until the user acts.
    const renameRow = rowFor("session-c");
    const renameCommands = () => host.commands.filter((c) => c.type === "session_rename");
    const noticeOpen = () => exists("dialog.session-notice[open]");
    const noticeDetail = () => text("dialog.session-notice[open] .session-notice-detail");
    const noticeConfirm = () => browser.click("dialog.session-notice[open] .decision-actions .primary");
    const editName = async (name, blur = false) => {
      if (!(await exists(`${renameRow} .session-rename-input`))) {
        await openMore("session-c");
        await browser.click(`${renameRow} .session-rename-action`);
        await waitFor(() => exists(`${renameRow} .session-rename-input`), "open rename editor");
      }
      await browser.evaluate(`document.querySelector('${renameRow} .session-rename-input').select()`);
      await browser.call("Input.insertText", { text: name });
      if (blur) await browser.evaluate(`document.querySelector('${renameRow} .session-rename-input').blur()`);
      else await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    };
    await editName("Zeta 草稿");
    await waitFor(() => renameCommands().length === 1, "rename sent once");
    // Pending: the editor stays open and read-only; the draft is not shown
    // as a name anywhere (the row shows no name span until the Host decides).
    await waitFor(() => exists(`${renameRow}[aria-busy='true']`), "rename pending");
    assert((await browser.evaluate(`(() => { const input = document.querySelector('${renameRow} .session-rename-input'); return input?.readOnly === true && input.getAttribute('aria-busy') === 'true'; })()`)) === true, "pending rename is read-only and marked busy");
    assert(!(await browser.evaluate(`document.body.innerText`)).includes("Zeta 草稿"), "pending rename must not show the draft as a name");
    host.renameReplies.get(renameCommands()[0].command_id)("rejected", "Agent name already exists");
    await waitFor(() => noticeOpen(), "a refusal opens the notice");
    assert(/已被占用|已被其他 Agent 使用/.test(await noticeDetail()), `notice names the conflict: ${await noticeDetail()}`);
    assert(!(await exists(`${renameRow}[aria-busy='true']`)), "rejection clears pending");
    // The modal notice holds the focus: whatever control it lands on is inside
    // the dialog, so the refused editor cannot be resubmitted by a stray key.
    assert((await browser.evaluate(`Boolean(document.activeElement?.closest('dialog.session-notice[open]'))`)) === true, "the notice holds the focus");
    const beforeConfirm = host.commands.length;
    await noticeConfirm();
    await waitFor(async () => !(await noticeOpen()), "the notice closes on its action");
    await waitFor(() => exists(`${renameRow} .session-rename-input`), "back to edit reopens the editor");
    assert((await browser.evaluate(`document.querySelector('${renameRow} .session-rename-input').value`)) === "Zeta 草稿", "the refused draft is kept for editing");
    assert(host.commands.length === beforeConfirm, "answering the notice sends nothing by itself");
    // A blank draft is refused locally on blur: the notice says so, nothing is
    // sent, and the editor comes back for another try.
    await editName("   ", true);
    await waitFor(() => noticeOpen(), "blank name opens the notice");
    assert((await noticeDetail()).includes("不能为空"), `blank name reason: ${await noticeDetail()}`);
    assert(renameCommands().length === 1, "blank name must not be sent");
    await noticeConfirm();
    await waitFor(() => exists(`${renameRow} .session-rename-input`), "editor reopens after the blank notice");
    // The original name closes the editor without a command or a notice.
    await editName("Carol", true);
    await waitFor(async () => !(await exists(`${renameRow} .session-rename-input`)), "unchanged name closes editor");
    assert(renameCommands().length === 1 && !(await noticeOpen()), "unchanged name is not a failure or command");
    await editName("Carol Revised");
    await waitFor(() => renameCommands().length === 2, "retry sent");
    host.renameReplies.get(renameCommands()[1].command_id)("committed");
    await browser.evaluate("new Promise(requestAnimationFrame)");
    assert(!(await browser.evaluate(`document.body.innerText`)).includes("Carol Revised"), "committed ACK must not project a name");
    host.broadcast({ type: "session_renamed", session_id: "session-c", display_name: "Carol Revised" });
    await waitFor(async () => !(await exists(`${renameRow}[aria-busy='true']`)), "projection clears pending state");
    await waitFor(async () => text(`${renameRow} .session-name`).then((v) => v === "Carol Revised"), "Host projection changes the name");
    host.broadcast({ type: "session_renamed", session_id: "session-c", display_name: "Carol" });
    await waitFor(async () => text(`${renameRow} .session-name`).then((v) => v === "Carol"), "restore fixture name for subsequent checks");
    console.log("PASS Agent rename: original while pending and after rejection, visible failure, retry, ACK is not projection");
    await browser.evaluate(`Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (text) => { window.copiedSessionId = text; } } })`);
    await browser.click(`${rowFor("session-c")} .session-copy-id`);
    await waitFor(() => browser.evaluate(`window.copiedSessionId === 'session-c'`), "copies the exact session ID");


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

    // At the narrowest supported width, the standalone Agent's row menu must
    // stay inside the scrolling list, not just the viewport, be legible with
    // a surface in both themes, and open/close without sending anything.
    await browser.evaluate(`document.querySelector('.app-shell').style.setProperty('--left-sidebar-width', '180px')`);
    for (const theme of ["dark", "light"]) {
      await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
      await browser.frames();
      const openCarol = async () => {
        await browser.evaluate(`document.querySelector('${rowFor("session-c")}')?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))`);
        const p = await browser.evaluate(`(() => { const r = document.querySelector('${rowFor("session-c")}').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
        await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: p.x, y: p.y });
        await waitFor(() => browser.evaluate(`getComputedStyle(document.querySelector('${rowFor("session-c")} .session-more-button')).opacity === '1'`), `more button must appear on hover (${theme})`);
        await browser.evaluate(`document.querySelector('${rowFor("session-c")} .session-more-button')?.click()`);
        await waitFor(() => exists(`${rowFor("session-c")} .session-team-menu`), `menu must open (${theme})`);
      };
      await openCarol();
      const geometry = await browser.evaluate(`(() => {
        const menu = document.querySelector('${rowFor("session-c")} .session-team-menu');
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
      // sending anything, so the theme pass never mutates anything.
      const beforeCommands = host.commands.length;
      await browser.click(`${rowFor("session-c")} .session-more-button`);
      await waitFor(async () => !(await exists(`${rowFor("session-c")} .session-team-menu`)), `menu must close on toggle (${theme})`);
      assert(host.commands.length === beforeCommands, `opening/closing the menu must not send (${theme})`);
      // The menu reopens and Escape closes it, again without a command.
      await openCarol();
      await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
      await waitFor(async () => !(await exists(`${rowFor("session-c")} .session-team-menu`)), `menu must close on Escape (${theme})`);
      assert(host.commands.length === beforeCommands, `Escape on the menu must not send (${theme})`);

      // Composer placeholder tells the user an Agent inside a team can direct
      // the whole team; a teamless Agent keeps the ordinary hint. Both the
      // collapsed textarea and the expanded editor follow the same rule.
      const placeholderOf = (selector) => browser.evaluate(`document.querySelector(${JSON.stringify(selector)})?.getAttribute('placeholder') ?? ''`);
      await browser.click(`${rowFor("session-a")} .session`);
      await waitFor(async () => (await placeholderOf(".composer textarea")).includes("也可以指挥整个团队做事情"), `team member placeholder (${theme}): ${await placeholderOf(".composer textarea")}`);
      await browser.click(".composer .text-field-expand");
      await waitFor(async () => (await placeholderOf(".expanded-text-editor textarea")).includes("也可以指挥整个团队做事情"), `team member expanded placeholder (${theme}): ${await placeholderOf(".expanded-text-editor textarea")}`);
      await browser.evaluate(`document.querySelector(".expanded-text-collapse")?.click()`);
      // currently reports as teamless (the row hover hint says so).
      // Carol stays teamless in this scenario (nothing above moves anyone).
      assert((await browser.evaluate(`document.querySelector('${rowFor("session-c")}')?.closest('.session-team-block')`)) === null, `the scenario must keep a teamless Agent (${theme})`);
      await browser.click(`${rowFor("session-c")} .session`);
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
