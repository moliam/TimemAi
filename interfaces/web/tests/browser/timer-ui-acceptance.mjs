// Timer panel UI acceptance: drives real Chrome against the built dist with
// a scripted WebSocket host. Verifies header indicator, panel rendering,
// toggle/delete/create round-trips, validation gating, and layout across
// themes and widths.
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
const queuedTimerDeadlineMs = now + 180_000;
const timers = () => [
  {
    timer_id: "timer-u1", name: "每日提醒",
    prompt: "检查长构建结果并汇报：跑 ctest --output-on-failure，失败用例列出清单与原因；\n全绿则一句话汇报，并顺带检查磁盘占用，超过 85% 时清理 target 旧产物。\n补充检查：逐一核对告警等级、产物哈希与安装包体积，确认没有遗留的临时目录或未合并的配置分叉，并把结论按优先级排序列成简报，供后续追踪与复盘使用。",
    mode: "once", after_ms: 60000, at: null, interval_ms: null,
    created_by: "user", created_at_ms: now, enabled: true,
    next_fire_ms: now + 60000, last_fired_ms: null,
  },
];
let authoritativeTimers = timers();

const timerFiredTurn = () => ({
  turn_id: "turn-timer-fired", state: "finished", created_at_ms: now,
  user_entries: [{
    kind: "timer", text: "[timer:每日提醒] 检查长构建结果并汇报。",
    created_at_ms: now,
  }],
  events: [], final_answer: "已汇报。", completion: { stop_reason: "TurnComplete" },
});
const groupBody = "  @id_fake\n**正文**\t👋  \n";
const longMailId = "id_" + "x".repeat(160);
const statusTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-status", user_entries: [{
    kind: "mailbox_out_status", created_at_ms: now, text: "FORBIDDEN_BODY",
    mail_card: { version: 1, mail_id: "mail_status", direction: "out",
      sender: { id: "id_sender" }, recipients: [{ id: "id_only", status: "accepted" }, { id: "id_b", status: "accepted" }] },
  }],
});
const groupTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-group", user_entries: [{
    kind: "mailbox", created_at_ms: now,
    text: `[mailbox] id_a 发来 mail (also sent to: id_plan):\n${groupBody}`,
    mail_card: { version: 1, mail_id: "mail_group", direction: "in", opened_turn: true,
      sender: { id: longMailId + "a", name: "小明" }, recipients: [
        { id: longMailId, name: "小明", status: "accepted" },
        { id: "id_c", name: null, status: "failed" },
      ] },
  }],
});
// A receipt the Host submits as its own Turn (no active Turn to join), a
// legacy plain notice and a body with explicit line breaks: each must keep
// exactly one time, the notice its notice shape, the body its line breaks.
const receiptTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-receipt", created_at_ms: now + 5,
  user_entries: [{ kind: "mailbox_status", text: "[mailbox] 已读通知", created_at_ms: now + 5 }],
});
const legacyNoticeTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-legacy", created_at_ms: now + 6,
  user_entries: [{ kind: "mailbox", text: "[mailbox] 投递提醒：请稍后复查", created_at_ms: now + 6 }],
});
const lineBreakTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-lines", created_at_ms: now + 7,
  user_entries: [{ kind: "mailbox", text: "[mailbox] id_lines 发来 mail:\nfirst line\nsecond line\nthird line", created_at_ms: now + 7 }],
});
// A timer whose prompt carries line breaks: one line is shown, the rest is
// reachable, and the breaks survive the expansion (the shared body renderer
// keeps this for every system entry, not only mail).
const timerLinesTurn = () => ({
  ...plainTaskTurn(), turn_id: "timer-lines", created_at_ms: now + 8,
  user_entries: [{ kind: "timer", text: "[timer:多行提示] first line\nsecond line\nthird line", created_at_ms: now + 8 }],
});
// A recipient known only by id: on a phone the id is its only name and
// must stay visible, unlike an id that merely repeats a name.
const idOnlyTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-id-only", created_at_ms: now + 9,
  user_entries: [{ kind: "mailbox", text: "[mailbox] id_solo 发来 mail:\n仅 ID 的收件人。", created_at_ms: now + 9,
    mail_card: { version: 1, mail_id: "mail_id_only", direction: "in", sender: { id: "id_solo", name: "Solo" },
      recipients: [{ id: "id_recipient_only", name: null, status: "accepted" }] } }],
});
// Two parties with the same short name and different ids: on a phone both
// repeating ids step aside, so a touch user needs one visible, focusable way
// to read them (the card's details entry), not a hover title.
const sameNameTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-same-name", created_at_ms: now + 10,
  user_entries: [{ kind: "mailbox", text: "[mailbox] id_ssssssss 发来 mail:\n同名不同 ID。", created_at_ms: now + 10,
    mail_card: { version: 1, mail_id: "mail_same_name", direction: "in", sender: { id: "id_ssssssss", name: "Review" },
      recipients: [{ id: "id_rrrrrrrr", name: "Review", status: "accepted" }] } }],
});
// A named recipient on an outgoing status card: the Host attaches recipient
// names, and the card has no details entry, so on a phone its id must stay
// readable outright (the repeating-id rule is an incoming card's affair).
const namedOutTurn = () => ({
  ...plainTaskTurn(), turn_id: "mail-named-out", created_at_ms: now + 11,
  user_entries: [{ kind: "mailbox_out_status", text: "[mailbox] 投递完成", created_at_ms: now + 11,
    mail_card: { version: 1, mail_id: "mail_named_out", direction: "out", sender: { id: "id_self", name: "Self" },
      recipients: [{ id: "id_rrrrrrrr", name: "Review", status: "accepted" }] } }],
});
const plainTaskTurn = () => ({
  turn_id: "turn-plain-task", state: "finished", created_at_ms: now,
  user_entries: [
    { kind: "task", text: "手动输入的任务", created_at_ms: now },
    { kind: "approval", text: "internal approval", created_at_ms: now },
    { kind: "supplement", text: "[timer:示例] 这是用户原文", created_at_ms: now + 1 },
    // Mail that lands while a human-requested Turn is running belongs to the
    // work stream, like the supplement above; the bubble keeps only the task.
    // The body is deliberately longer than the card: a nowrap system entry must
    // never widen the work-stream column (it used to break into side-by-side
    // columns because the supplement line was a wrapping column flex box).
    { kind: "mailbox", text: "id_peer 发来 mail:\n请顺便检查 README。" + "无空格长正文用于验证系统注入条目不会撑破工作流卡片".repeat(12), created_at_ms: now + 2 },
    { kind: "mailbox_status", text: "[mailbox] 已读通知", created_at_ms: now + 2 },
    { kind: "resource_observation", text: "资源使用提醒", created_at_ms: now + 3 },
  ],
  events: [], final_answer: "完成。", completion: { stop_reason: "TurnComplete" },
});
const resumeTurn = () => ({
  ...plainTaskTurn(), turn_id: "turn-direct-resume", created_at_ms: now + 4,
  user_entries: [{ kind: "resume_directly", text: "internal resume", created_at_ms: now + 4 }],
});
const worker = (state) => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state, parent_worker_id: null,
});
const session = () => ({
  session_id: "session-1", display_name: "Timer acceptance", ordinal: 0,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  timers: authoritativeTimers,
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker("ready")], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [], turns: [plainTaskTurn(), groupTurn(), statusTurn(), timerFiredTurn(), resumeTurn(), receiptTurn(), legacyNoticeTurn(), lineBreakTurn(), timerLinesTurn(), idOnlyTurn(), sameNameTurn(), namedOutTurn()],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 1,
    items: [{
      command_id: "timer_fire_queued",
      enqueue_seq: 0,
      payload: {
        turn_id: "web_turn_timer_queued",
        created_at_ms: now,
        text: "[timer:每日提醒] 排队中的定时提醒",
        attachments: [],
        worker_roles: [],
        dispatch_deadline_ms: queuedTimerDeadlineMs,
      },
    }],
    auto_send_enabled: true,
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
  sessions: [session()], role_library: { roles: [], groups: [] }, session_groups: [],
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
  let eventSequence = 0;
  const commands = [];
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
  const broadcastTimers = () => broadcast({
    type: "timers_updated", session_id: "session-1", timers: authoritativeTimers,
  });
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const dist = resolve(process.env.TIMEM_WEB_DIST ?? resolve(root, "dist"));
      const file = resolve(dist, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(dist + "/"), "unsafe asset path");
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
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
      if (command.type === "timer_toggle") {
        authoritativeTimers = authoritativeTimers.map((timer) =>
          timer.timer_id === command.timer_id ? { ...timer, enabled: command.enabled } : timer,
        );
        broadcastTimers();
      } else if (command.type === "timer_delete") {
        authoritativeTimers = authoritativeTimers.filter((timer) => timer.timer_id !== command.timer_id);
        broadcastTimers();
      } else if (command.type === "timer_update") {
        authoritativeTimers = authoritativeTimers.map((timer) =>
          timer.timer_id === command.timer_id ? { ...timer, prompt: command.prompt } : timer,
        );
        broadcastTimers();
      } else if (command.type === "timer_create") {
        authoritativeTimers = [
          ...authoritativeTimers,
          {
            timer_id: `timer-created-${authoritativeTimers.length}`,
            name: command.name || `timer${authoritativeTimers.length}`,
            prompt: command.prompt, mode: command.mode || "once",
            trigger: command.trigger ?? null,
            after_ms: command.after_ms ?? null, at: command.at ?? null,
            interval_ms: command.interval_ms ?? null, created_by: "user",
            created_at_ms: Date.now(), enabled: true,
            next_fire_ms: command.mode === "trigger"
              ? Number.MAX_SAFE_INTEGER
              : Date.now() + (command.after_ms ?? 60000),
            last_fired_ms: null,
          },
        ];
        broadcastTimers();
      }
    });
    peers.add(peer);
    socket.on("close", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
  const port = server.address().port;
  return { url: `http://127.0.0.1:${port}/?token=ui`, commands, broadcast, close: () => server.close() };
}

async function readDevToolsPort(profile) {
  try {
    const text = await readFile(join(profile, "DevToolsActivePort"), "utf8");
    const portLine = text.trim().split("\n")[0];
    const port = Number(portLine);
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
  const profile = await mkdtemp(join(tmpdir(), "timem-timer-ui-"));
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
    await new Promise((resolveOpen, rejectOpen) => {
      socket.addEventListener("open", resolveOpen, { once: true });
      socket.addEventListener("error", rejectOpen, { once: true });
    });
    let sequence = 0;
    const requests = new Map();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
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
    // Native confirm() dialogs must not stall the run: the driver answers
    // them from a closure flag (setDialogAccept) and records the message.
    const dialogs = [];
    let dialogAccept = true;
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Page.javascriptDialogOpening") {
        dialogs.push(message.params.message);
        socket.send(JSON.stringify({
          id: ++sequence, method: "Page.handleJavaScriptDialog",
          params: { accept: dialogAccept },
        }));
      }
    });
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate, dialogs,
      setDialogAccept: (accept) => { dialogAccept = accept; },
      async close() { socket.close(); await stopBrowserProcess(child, profile); },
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
  const click = async (js) => browser.evaluate(js);
  const lastCommand = (type) => [...host.commands].reverse().find((c) => c.type === type);
  try {
    await waitFor(() => exists(".timer-header-button"), "timer header button missing");

    // The user frame and work stream share a renderer. A literal timer
    // prefix is still user text; neither surface may infer a scheduled turn.
    await waitFor(() => exists('.turn-user-entry.task'), "manual task missing");
    const resume = '[data-turn-id="turn-direct-resume"]';
    await waitFor(() => exists(resume), "direct resume turn missing");
    assert(!await exists(`${resume} .turn-user-frame`), "internal resume created a user bubble");
    assert(!await exists(".turn-user-entry.approval"), "internal approval leaked into a mixed bubble");
    await click(`document.querySelector('[data-turn-id="turn-plain-task"] .work-collapse-toggle[aria-expanded="false"]')?.click()`);
    await waitFor(() => exists('.user-supplement-line'), "work stream supplement missing");
    for (const [selector, text] of [
      [".turn-user-entry.task", "手动输入的任务"],
      [".turn-user-entry.supplement", "[timer:示例] 这是用户原文"],
      [".user-supplement-line", "[timer:示例] 这是用户原文"],
    ]) {
      assert(!await exists(`${selector} .timer-entry-head`), `${selector} mislabelled as a timer`);
      const body = await browser.evaluate(`document.querySelector('${selector} .user-plain-text')?.textContent`);
      assert(body === text, `${selector} changed user text: ${JSON.stringify(body)}`);
    }
    assert(!await exists(".turn-user-entry:not(.timer) .timer-entry-badge"), "alarm on non-timer entry");
    // Mid-turn mail and its receipt sit in the work stream only; the user
    // bubble of a human-started Turn no longer carries them.
    const plain = '[data-turn-id="turn-plain-task"]';
    assert(!await exists(`${plain} .turn-user-entry.mailbox`), "mid-turn mail leaked into the user bubble");
    assert(await exists(`${plain} .user-supplement-line .mailbox-entry-head`), "mid-turn mail missing from the work stream");
    const streamMail = await browser.evaluate(`Array.from(document.querySelectorAll('${plain} .user-supplement-line')).filter(line => line.querySelector('.mailbox-entry-head')).map(line => line.textContent)`);
    assert(streamMail.length === 2, `expected the mail and its receipt in the stream: ${JSON.stringify(streamMail)}`);
    assert(streamMail.some(text => text.startsWith("来自：") && text.includes("id_peer") && text.includes("请顺便检查 README。")), `mail sender/body missing: ${JSON.stringify(streamMail)}`);
    // The receipt notice now carries its own time text after the notice.
    assert(streamMail.filter(text => text.includes("已读通知")).length === 1, `mailbox receipt missing or duplicated: ${JSON.stringify(streamMail)}`);
    assert(await browser.evaluate(`Array.from(document.querySelectorAll('.mailbox-entry-head')).every(head => {
      const icon = head.firstElementChild;
      return icon?.matches('svg.mailbox-entry-glyph') && icon.getAttribute('aria-hidden') === 'true'
        && icon.getBoundingClientRect().width >= 10 && !head.querySelector('.mailbox-entry-badge');
    })`), "mail cards and receipts must lead with a small inline icon");
    // The card gives the mail body a two-line preview, then the toggle
    // reveals the rest. Collapsed, the body is clamped to exactly two lines
    // of the card's width (cut vertically, never widened or scrolled
    // sideways); expanded, the whole text wraps inside the card.
    const streamMailBounds = async (expanded) => {
      const line = `${plain} .user-supplement-line:has(.mailbox-entry-head)`;
      if (expanded) await browser.evaluate(`document.querySelector('${line} .system-entry-toggle')?.click()`);
      await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
      const toggle = await browser.evaluate(`Boolean(document.querySelector('${line} .system-entry-toggle'))`);
      return { toggle, geometry: await browser.evaluate(
        `(() => { const line = document.querySelector('${line}'); const item = line.closest('.turn-work-item'); const text = line.querySelector('.system-entry-text'); const body = line.querySelector('.system-entry-text-body');
           const rect = item.getBoundingClientRect(); const cs = getComputedStyle(body);
           return { expanded: text.classList.contains('expanded') === ${expanded},
                    itemOverflow: item.scrollWidth - item.clientWidth, lineOverflow: line.scrollWidth - line.clientWidth,
                    bodyWhiteSpace: cs.whiteSpace, lineClamp: cs.webkitLineClamp, withinViewport: rect.right <= innerWidth + 1,
                    sidewaysOverflow: body.scrollWidth - body.clientWidth, cutLines: body.scrollHeight - body.clientHeight,
                    rows: Math.round(body.getBoundingClientRect().height / parseFloat(cs.lineHeight)) }; })()`),
      };
    };
    const collapsedMail = await streamMailBounds(false);
    assert(collapsedMail.toggle, "long mail body must offer an expand toggle");
    assert(collapsedMail.geometry.expanded && collapsedMail.geometry.itemOverflow <= 1 && collapsedMail.geometry.lineOverflow <= 1
      && collapsedMail.geometry.withinViewport && collapsedMail.geometry.sidewaysOverflow <= 1 && collapsedMail.geometry.cutLines > 0
      && collapsedMail.geometry.bodyWhiteSpace === "pre-wrap" && collapsedMail.geometry.lineClamp === "2" && collapsedMail.geometry.rows === 2,
      `collapsed long mail shows a two-line preview inside its card: ${JSON.stringify(collapsedMail.geometry)}`);
    const expandedMail = await streamMailBounds(true);
    assert(expandedMail.geometry.expanded && expandedMail.geometry.itemOverflow <= 1 && expandedMail.geometry.lineOverflow <= 1
      && expandedMail.geometry.withinViewport && expandedMail.geometry.sidewaysOverflow <= 1 && expandedMail.geometry.cutLines <= 1
      && expandedMail.geometry.bodyWhiteSpace === "pre-wrap" && expandedMail.geometry.rows > 2,
      `expanded long mail must wrap inside its card: ${JSON.stringify(expandedMail.geometry)}`);
    await streamMailBounds(false);
    // A short body never carries a control that would reveal nothing (the
    // resource notice is one short line; the timer prompt above is long).
    assert(await browser.evaluate(`(() => { const body = document.querySelector('${plain} .turn-user-entry.resource_observation .system-entry-text-body'); return body && body.textContent === '资源使用提醒' && body.scrollHeight <= body.clientHeight + 1 && !document.querySelector('${plain} .turn-user-entry.resource_observation .system-entry-toggle'); })()`),
      "a short system body offers no expand toggle");
    // The direction is the card's own: outgoing mail the Agent sent is a
    // neutral card in the agent's face at the right edge of the agent text
    // area, never in the user bubble; received mail is blue in both the
    // work stream and the mail-started bubble, painted by the card and not
    // by its container. Same in dark and light.
    const outCard = '[data-turn-id="mail-status"] .mail-card.out';
    const bubbleIn = '[data-turn-id="mail-group"] .mail-card.in';
    const streamIn = `${plain} .user-supplement-line .mail-card.in`;
    const mailStyle = (selector) => browser.evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return null;
      const cs = getComputedStyle(el); const rect = el.getBoundingClientRect();
      const area = el.closest('.turn-stream-tools') ?? el.closest('.turn-user-frame'); const areaRect = area.getBoundingClientRect();
      const row = el.closest('.turn-work-item'); const bubble = el.closest('.turn-user-content');
      const label = el.querySelector('.mail-route-label');
      return { bg: cs.backgroundColor, color: cs.color, label: label && getComputedStyle(label).color, font: cs.fontFamily, weight: cs.fontWeight,
        inBubble: !!el.closest('.turn-user-frame'), right: Math.round(rect.right), left: Math.round(rect.left),
        areaRight: Math.round(areaRect.right), areaLeft: Math.round(areaRect.left),
        rowBg: row ? getComputedStyle(row).backgroundColor : null, rowIcon: row ? getComputedStyle(row.querySelector('.activity-mark')).display : null,
        bubbleBg: bubble ? getComputedStyle(bubble).backgroundColor : null,
        icon: el.querySelector('.mailbox-entry-glyph')?.classList.contains('lucide-send') };
    })()`);
    const agentFace = () => browser.evaluate(`(() => { const cs = getComputedStyle(document.querySelector('[data-turn-id="mail-status"] .turn-final-delivery')); return { font: cs.fontFamily, weight: cs.fontWeight }; })()`);
    const luminance = (rgb) => rgb.match(/\d+/g).slice(0, 3).map(Number).map((value) => value / 255)
      .map((value) => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4)
      .reduce((sum, value, i) => sum + value * [0.2126, 0.7152, 0.0722][i], 0);
    const contrast = (a, b) => {
      const [lo, hi] = [luminance(a), luminance(b)].sort((x, y) => x - y);
      return (hi + 0.05) / (lo + 0.05);
    };
    const seen = {};
    for (const width of [1280, 320]) for (const theme of ["dark", "light"]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 1000, deviceScaleFactor: 1, mobile: false });
      await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
      const out = await mailStyle(outCard), bubble = await mailStyle(bubbleIn), stream = await mailStyle(streamIn), face = await agentFace();
      assert(out && bubble && stream, `mail cards missing in ${theme}`);
      assert(!out.inBubble && out.icon, `outgoing mail must be in the work stream with the Send icon: ${JSON.stringify(out)}`);
      assert(out.bg === (theme === "dark" ? "rgb(29, 37, 35)" : "rgb(255, 255, 255)"), `outgoing mail uses the neutral surface in ${theme}: ${out.bg}`);
      assert(bubble.bg === (theme === "dark" ? "rgb(38, 55, 70)" : "rgb(217, 237, 255)"), `incoming mail retains its blue in ${theme}: ${bubble.bg}`);
      assert(contrast(out.color, out.bg) >= 4.5 && contrast(out.label, out.bg) >= 4.5, `outgoing text and route contrast in ${theme}: ${JSON.stringify(out)}`);
      assert(out.font === face.font && out.weight === face.weight, `outgoing mail uses the agent text face: ${JSON.stringify({ out, face })}`);
      assert(out.rowBg === "rgba(0, 0, 0, 0)" && out.rowIcon === "none" && out.rowIcon !== null, `the supplement row does not frame outgoing mail: ${JSON.stringify(out)}`);
      assert(Math.abs(out.right - out.areaRight) <= 1, `outgoing mail is aligned to the right edge of the agent text area: ${JSON.stringify(out)}`);
      assert(bubble.inBubble && !stream.inBubble, `incoming mail: one in the mail-started bubble, one in the work stream: ${JSON.stringify({ bubble, stream })}`);
      assert(bubble.bg === stream.bg && bubble.color === stream.color && bubble.bg !== "rgba(0, 0, 0, 0)", `incoming mail is the same blue in both places: ${JSON.stringify({ bubble, stream })}`);
      assert(bubble.bubbleBg === "rgba(0, 0, 0, 0)", `a mail-only bubble adds no fill of its own: ${JSON.stringify(bubble)}`);
      seen[theme] = { out: out.bg, in: bubble.bg };
    }
    await browser.call("Emulation.clearDeviceMetricsOverride", {});
    assert(seen.dark.out !== seen.light.out && seen.dark.in !== seen.light.in, `both themes paint mail: ${JSON.stringify(seen)}`);
    await browser.evaluate(`document.documentElement.dataset.theme = "dark"`);
    // The incoming card is built to be read, in both themes and at 320px:
    // two compact route rows (From, then -> To) with the party field on the
    // label's own line; the id yields to the name but stays inspectable; the
    // bubble repeats no time under the card — the card carries its own full
    // local time, never clipped, named for assistive tech.
    for (const [theme, width] of [["dark", 1280], ["light", 1280], ["light", 320], ["dark", 320]]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
      await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
      const readable = await browser.evaluate(`(() => {
        const card = document.querySelector('[data-turn-id="mail-group"] .mail-card'); const cardRect = card.getBoundingClientRect();
        const route = card.querySelector('.mail-card-route');
        const rows = [...card.querySelectorAll('.mail-route-field')].map((field) => { const label = field.querySelector('.mail-route-label'); const parties = field.querySelector('.mail-parties');
          const l = label.getBoundingClientRect(), v = parties.getBoundingClientRect();
          return { label: [...field.querySelectorAll('.mail-route-label')].map((e) => e.textContent).join(''), arrow: !!field.querySelector('.mail-route-arrow[aria-hidden="true"]'),
            sameLine: Math.abs(l.top - v.top) < 6, labelFirst: l.left <= v.left + 1, onRoute: (() => { const rt = route.getBoundingClientRect(); return l.top >= rt.top - 1 && l.bottom <= rt.bottom + 1; })(), clipped: parties.scrollWidth - parties.clientWidth,
            partiesWidth: Math.round(parties.getBoundingClientRect().width) }; });
        const routeLine = { top: Math.round(route.getBoundingClientRect().top - cardRect.top), height: Math.round(route.getBoundingClientRect().height), fields: rows.length,
          oneLine: rows.every((r) => r.onRoute), timeOnRoute: (() => { const time = card.querySelector('.mail-card-time'); if (!time) return false; const t = time.getBoundingClientRect(), r = route.getBoundingClientRect(); return t.top >= r.top - 1 && t.bottom <= r.bottom + 1; })(),
          cardHeight: Math.round(cardRect.height), overflow: route.scrollWidth - route.clientWidth };
        const id = card.querySelector('.mail-party-name + .mail-party-id'); const time = card.querySelector('.mail-card-time');
        const name = card.querySelector('.mail-party-name');
        return { rows, routeLine,
          idSubdued: parseFloat(getComputedStyle(id).opacity) < parseFloat(getComputedStyle(name).opacity) && parseFloat(getComputedStyle(id).fontSize) <= parseFloat(getComputedStyle(name).fontSize),
          idTitle: id.title, idText: id.textContent,
          time: time && { text: time.textContent, aria: time.getAttribute('aria-label'), datetime: time.getAttribute('datetime'),
            // The card formats with the browser's own locale; expect exactly that, not a fixed 24h pattern.
            expected: new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(new Date(${JSON.stringify(now)})),
            clipped: time.scrollWidth - time.clientWidth + time.scrollHeight - time.clientHeight,
            inside: card.contains(time) && time.getBoundingClientRect().right <= cardRect.right && time.getBoundingClientRect().bottom <= cardRect.bottom,
            fontSize: parseFloat(getComputedStyle(time).fontSize) },
          bubbleTime: !!card.closest('.turn-user-content')?.querySelector('.turn-entry-time'),
          overflow: card.scrollWidth - card.clientWidth, withinViewport: cardRect.right <= innerWidth + 1 };
      })()`);
      // Design (aesthetic lead): one route line "From: sender -> To: recipients",
      // the time at its end, the card no taller than the two-line body needs,
      // and the recipients keep room to be read at every width (never crushed
      // to nothing by the sender and the fold button).
      // Above the narrowest phones the route is one line (≤24px) and the card
      // no taller than the two-line body plus the phone's details entry needs
      // (≤130px); at ≤340 the recipients move to a second route line so
      // nothing is crushed (route ≤48px, card ≤150px).
      const oneLine = width > 340;
      assert(readable.rows.length === 2 && readable.rows.every((r, index) => r.label === ["来自：", "接收："][index] && r.sameLine && r.labelFirst)
        && !readable.rows[0].arrow && readable.rows[1].arrow && readable.routeLine.timeOnRoute
        && (oneLine ? readable.routeLine.oneLine && readable.routeLine.height <= 24 && readable.routeLine.cardHeight <= 130 : readable.routeLine.height <= 48 && readable.routeLine.cardHeight <= 150)
        && readable.routeLine.overflow <= 1 && readable.rows[1].partiesWidth >= (width <= 340 ? 60 : 72),
        `incoming card reads as one route line at ${theme}/${width}: ${JSON.stringify(readable)}`);
      // At phone widths an id that repeats a name steps aside and comes back
      // when the list is opened; the name keeps the full id on hover so
      // same-name parties stay tellable apart; an id that is the party's
      // only name stays; the route itself fits, not only the card.
      const ids = await browser.evaluate(`(() => {
        const card = document.querySelector('[data-turn-id="mail-group"] .mail-card'); const route = card.querySelector('.mail-card-route');
        const named = card.querySelector('.mail-route-field:not(.is-sender) .mail-party-name + .mail-party-id');
        const name = card.querySelector('.mail-route-field:not(.is-sender) .mail-party-name');
        const only = document.querySelector('[data-turn-id="mail-id-only"] .mail-route-field:not(.is-sender) .mail-party-id');
        return { named: named ? getComputedStyle(named).display : null, nameTitle: name?.title ?? null,
          only: only ? getComputedStyle(only).display : null, onlyText: only?.textContent ?? null,
          routeFits: route.scrollWidth <= route.clientWidth + 1, docScroll: document.documentElement.scrollWidth - innerWidth };
      })()`);
      assert(width > 480 ? ids.named !== "none" : ids.named === "none", `a repeating id yields its room only at phone widths (${width}): ${JSON.stringify(ids)}`);
      assert(ids.nameTitle === `小明 (${longMailId})`, `the name carries the full id on hover (${width}): ${JSON.stringify(ids)}`);
      assert(ids.only !== "none" && /^inline/.test(ids.only) && ids.onlyText === "id_recipient_only", `an id that is the only name stays visible (${width}): ${JSON.stringify(ids)}`);
      assert(ids.routeFits && ids.docScroll <= 1, `the route fits the card and the page never scrolls sideways (${width}): ${JSON.stringify(ids)}`);
      // Outgoing mail has no general details button. Its recipient field can
      // still fold when the list itself (not the outer route) is clipped.
      const namedCard = '[data-turn-id="mail-named-out"] .mail-card';
      const namedToggle = `${namedCard} .mail-route-field .system-entry-toggle`;
      const namedState = () => browser.evaluate(`(() => {
        const card = document.querySelector('${namedCard}');
        const route = card.querySelector('.mail-card-route');
        const list = route.querySelector('.mail-parties');
        const id = list.querySelector('.mail-party-id');
        const toggle = card.querySelector('${namedToggle}');
        const range = document.createRange();
        range.selectNodeContents(id);
        const rects = [...range.getClientRects()];
        const box = list.getBoundingClientRect();
        return { idText: id.textContent, idVisible: getComputedStyle(id).display !== 'none' && id.getBoundingClientRect().width > 0,
          idTitle: list.querySelector('.mail-party-name')?.title,
          idFits: rects.length > 0 && rects.every(r => r.left >= box.left - 1 && r.right <= box.right + 1 && r.top >= box.top - 1 && r.bottom <= box.bottom + 1),
          routeH: Math.round(route.getBoundingClientRect().height), overflow: route.scrollWidth - route.clientWidth,
          docScroll: document.documentElement.scrollWidth - innerWidth, listClipped: list.scrollWidth > list.clientWidth + 1,
          details: !!card.querySelector('.mail-card-details'), hasToggle: !!toggle, expanded: toggle?.getAttribute('aria-expanded') ?? null,
          labels: [...route.querySelectorAll('.mail-route-label')].map(e => e.textContent).join('') };
      })()`);
      await waitFor(async () => {
        const v = await namedState();
        return v.listClipped ? v.hasToggle && v.expanded === "false" : !v.hasToggle;
      }, async () => `outgoing recipient toggle follows actual list clipping (${width}): ${JSON.stringify(await namedState())}`);
      const namedOut = await namedState();
      assert(namedOut.idText === "id_rrrrrrrr" && namedOut.idVisible && namedOut.idTitle === "Review (id_rrrrrrrr)" && namedOut.overflow <= 1 && namedOut.docScroll <= 1 && !namedOut.details && namedOut.labels === "发送接收：" && namedOut.routeH <= (width > 340 ? 24 : 48),
        `a named outgoing recipient keeps its readable id (${width}): ${JSON.stringify(namedOut)}`);
      if (namedOut.listClipped) {
        await browser.evaluate(`document.querySelector('${namedToggle}').focus()`);
        assert(await browser.evaluate(`document.activeElement === document.querySelector('${namedToggle}')`), "outgoing recipient toggle is focusable");
        await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r", unmodifiedText: "\r" });
        await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
        await waitFor(async () => {
          const v = await namedState();
          return v.expanded === "true" && v.idText === namedOut.idText && v.idVisible && v.idFits && v.overflow <= 1 && v.docScroll <= 1;
        }, async () => `expanding the outgoing list makes the full id readable (${width}): ${JSON.stringify(await namedState())}`);
        await click(`document.querySelector('${namedToggle}').click()`);
        await waitFor(async () => (await namedState()).expanded === "false", "outgoing recipient list folds again");
      } else {
        assert(namedOut.idFits, `a fitting outgoing list shows the full id without a toggle (${width}): ${JSON.stringify(namedOut)}`);
      }
      if (width <= 480) {
        // A CDP Enter activates a focused <button> only when the keydown
        // carries text (as a real keyboard does); without it nothing fires
        // and a keyboard check would pass on a stale state.
        const pressEnter = async () => {
          await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r", unmodifiedText: "\r" });
          await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
          await browser.evaluate(`new Promise(r => requestAnimationFrame(r))`);
        };
        // Touch and keyboard, no hover: both repeating ids are hidden until
        // the card's details entry is opened by a real tap or by Enter on the
        // focused button; then both full ids are visible on the card.
        const same = '[data-turn-id="mail-same-name"]';
        const idsState = () => browser.evaluate(`(() => { const card = document.querySelector('${same} .mail-card'); return [...card.querySelectorAll('.mail-party-id')].map((e) => ({ text: e.textContent, visible: getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().width > 0 })); })()`);
        const entry = () => browser.evaluate(`(() => { const card = document.querySelector('${same} .mail-card'); const button = card.querySelector('.mail-card-details'); if (!button) return null; const r = button.getBoundingClientRect(); return { visible: getComputedStyle(button).display !== 'none' && r.width >= 24 && r.height >= 24, x: r.left + r.width / 2, y: r.top + r.height / 2, expanded: button.getAttribute('aria-expanded') }; })()`);
        // The previous width's keyboard check left the entry open (two
        // Enters: close, reopen); start this width from the closed state.
        if ((await entry())?.expanded === "true") {
          await browser.evaluate(`document.querySelector('${same} .mail-card-details').focus()`);
          await pressEnter();
        }
        const hiddenBefore = (await idsState()).every((id) => id.text !== "id_ssssssss" && id.text !== "id_rrrrrrrr" ? true : !id.visible);
        const first = await entry();
        assert(hiddenBefore && first && first.visible && first.expanded === "false", `same-name ids step aside while the details entry is visible and tappable (${width}): ${JSON.stringify({ ids: await idsState(), first })}`);
        // Real tap on the visible button. The sidebar's close transition
        // (200ms) is still running right after the viewport narrows; a tap
        // that lands on it would be swallowed, so wait until it is hidden.
        await waitFor(async () => browser.evaluate(`(() => { const sb = document.querySelector('.sidebar'); return !sb || getComputedStyle(sb).visibility === 'hidden' || sb.getBoundingClientRect().right <= 0; })()`), `the sidebar has finished sliding out of the phone viewport (${width})`);
        await browser.evaluate(`document.querySelector('${same}').scrollIntoView({ block: "center" })`);
        await browser.evaluate(`new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))`);
        const target = await entry();
        await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x: target.x, y: target.y, button: "left", clickCount: 1 });
        await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: target.x, y: target.y, button: "left", clickCount: 1 });
        await waitFor(async () => (await idsState()).filter((id) => id.visible).length === 2, `a tap on the details entry shows both same-name ids (${width})`);
        const tapped = await entry();
        assert(tapped.expanded === "true", `the tapped entry reports its open state (${width}): ${JSON.stringify(tapped)}`);
        // Keyboard: focus the entry and press Enter to close and reopen it.
        await browser.evaluate(`document.querySelector('${same} .mail-card-details').focus()`);
        const focused = await browser.evaluate(`document.activeElement === document.querySelector('${same} .mail-card-details')`);
        // Close, then reopen: both full ids hide, then show again.
        await pressEnter();
        const closedByKeyboard = await idsState();
        assert(closedByKeyboard.every((id) => !id.visible), `Enter on the focused entry closes the details (${width}): ${JSON.stringify(closedByKeyboard)}`);
        await pressEnter();
        const afterKeyboard = await idsState();
        assert(focused && afterKeyboard.every((id) => id.visible), `Enter on the focused entry reopens every id (${width}): ${JSON.stringify(afterKeyboard)}`);
        assert(await browser.evaluate(`(() => { const card = document.querySelector('${same} .mail-card'); const route = card.querySelector('.mail-card-route'); return route.scrollWidth <= route.clientWidth + 1 && card.scrollWidth <= card.clientWidth + 1; })()`), `the opened details fit the card (${width})`);
      }
      assert(readable.idSubdued && readable.idTitle && readable.idTitle.length > 10 && readable.idText.includes(readable.idTitle),
        `the id yields to the name and stays inspectable: ${JSON.stringify(readable)}`);
      assert(readable.time && readable.time.text === readable.time.expected && readable.time.aria === readable.time.text && readable.time.datetime === new Date(now).toISOString()
        && readable.time.clipped <= 1 && readable.time.inside && readable.time.fontSize < 12 && !readable.bubbleTime,
        `the card carries its own full time, unclipped, once: ${JSON.stringify(readable.time)}`);
      assert(readable.overflow <= 1 && readable.withinViewport, `incoming card fits ${theme}/${width}: ${JSON.stringify(readable)}`);
    }
    await browser.call("Emulation.clearDeviceMetricsOverride", {});
    await browser.evaluate(`document.documentElement.dataset.theme = "dark"`);
    // The arrow is drawn, not written: the accessibility tree names the
    // recipients term as its plain label only, no stray "→" word.
    const ax = await browser.call("Accessibility.getFullAXTree", {});
    // The route is plain text, not a term list: assistive tech reads the two
    // labels as words and never a stray arrow.
    const staticTexts = ax.nodes.filter((node) => node.role?.value === "StaticText").map((node) => (node.name?.value ?? "").trim());
    assert(staticTexts.includes("来自：") && staticTexts.includes("接收：") && !staticTexts.includes("→"),
      `the route reads as its labels to assistive tech: ${JSON.stringify(staticTexts.filter((t) => t.includes("：") || t === "→"))}`);
    // A receipt Turn of its own and a legacy plain notice keep exactly one
    // time each: inside the notice, with its datetime and matching name.
    for (const [turnId, selector] of [["mail-receipt", ".mail-notice"], ["mail-legacy", ".mail-notice"]]) {
      const times = await browser.evaluate(`(() => { const turn = document.querySelector('[data-turn-id="${turnId}"]'); return [...turn.querySelectorAll('time')].map((time) => ({ inNotice: !!time.closest('${selector}'), datetime: time.getAttribute('datetime'), aria: time.getAttribute('aria-label'), text: time.textContent, noticeShape: !!turn.querySelector('${selector} > .mailbox-entry-glyph') && turn.querySelector('${selector}').textContent.trim().length < 40 })); })()`);
      assert(times.length === 1 && times[0].inNotice && /^\d{4}-\d{2}-\d{2}T/.test(times[0].datetime) && times[0].aria === times[0].text && times[0].noticeShape,
        `${turnId} keeps exactly one time inside its notice: ${JSON.stringify(times)}`);
    }
    // A body with explicit line breaks keeps them: two lines shown, the
    // third makes the toggle appear, expanding shows all three.
    const linesBody = '[data-turn-id="mail-lines"] .system-entry-text-body';
    await browser.evaluate(`document.querySelector('[data-turn-id="mail-lines"] .turn-user-frame')?.scrollIntoView()`);
    const lineState = () => browser.evaluate(`(() => { const body = document.querySelector('${linesBody}'); const cs = getComputedStyle(body); return { rows: Math.round(body.getBoundingClientRect().height / parseFloat(cs.lineHeight)), whiteSpace: cs.whiteSpace, clamp: cs.webkitLineClamp, cut: body.scrollHeight - body.clientHeight, toggle: !!document.querySelector('[data-turn-id="mail-lines"] .system-entry-toggle'), expanded: body.parentElement.classList.contains('expanded') }; })()`);
    const linesCollapsed = await lineState();
    assert(linesCollapsed.rows === 2 && linesCollapsed.whiteSpace === "pre-wrap" && linesCollapsed.clamp === "2" && linesCollapsed.cut > 0 && linesCollapsed.toggle && !linesCollapsed.expanded,
      `explicit line breaks show two lines and offer the third: ${JSON.stringify(linesCollapsed)}`);
    await browser.evaluate(`document.querySelector('[data-turn-id="mail-lines"] .system-entry-toggle').click()`);
    await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
    const linesExpanded = await lineState();
    assert(linesExpanded.rows === 3 && linesExpanded.expanded && linesExpanded.cut <= 1, `expanding shows every line: ${JSON.stringify(linesExpanded)}`);
    // A short multi-line system prompt (timer) keeps the same interaction.
    const timerLinesBody = '[data-turn-id="timer-lines"] .system-entry-text-body';
    const timerLinesState = () => browser.evaluate(`(() => { const body = document.querySelector('${timerLinesBody}'); const cs = getComputedStyle(body); return { rows: Math.round(body.getBoundingClientRect().height / parseFloat(cs.lineHeight)), whiteSpace: cs.whiteSpace, clamp: cs.webkitLineClamp, cut: body.scrollHeight - body.clientHeight, toggle: !!document.querySelector('[data-turn-id="timer-lines"] .system-entry-toggle'), expanded: body.parentElement.classList.contains('expanded') }; })()`);
    const timerLinesCollapsed = await timerLinesState();
    assert(timerLinesCollapsed.rows === 1 && timerLinesCollapsed.whiteSpace === "pre-wrap" && timerLinesCollapsed.clamp === "1" && timerLinesCollapsed.cut > 0 && timerLinesCollapsed.toggle && !timerLinesCollapsed.expanded,
      `a multi-line timer prompt stays one line and expandable: ${JSON.stringify(timerLinesCollapsed)}`);
    await browser.evaluate(`document.querySelector('[data-turn-id="timer-lines"] .system-entry-toggle').click()`);
    await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
    const timerLinesExpanded = await timerLinesState();
    assert(timerLinesExpanded.rows === 3 && timerLinesExpanded.expanded && timerLinesExpanded.cut <= 1, `expanding a timer prompt keeps its line breaks: ${JSON.stringify(timerLinesExpanded)}`);
    const statusCard = '[data-turn-id="mail-status"] .mail-card';
    await waitFor(() => exists(statusCard), "metadata-only outgoing mail missing");
    assert(await browser.evaluate(`(() => {
      const el = document.querySelector('${statusCard}');
      const parties = el.querySelectorAll('.mail-party-status');
      return [...el.querySelectorAll('.mail-route-label')].map((e) => e.textContent).join('') === '发送接收：'
        && el.querySelector('.mail-card-route > .lucide-send') && el.querySelectorAll('.mail-route-field').length === 1 && !el.textContent.includes('id_sender')
        && parties.length === 2 && parties[0].offsetTop === parties[1].offsetTop
        && [...parties].every(p => p.textContent === '✓' && p.classList.contains('accepted') && p.getAttribute('aria-label'))
        && el.querySelector('.mail-party-separator')?.textContent.trim() === ';'
        && el.textContent.includes('id_only') && !el.textContent.includes('FORBIDDEN_BODY')
        && !el.querySelector('.system-entry-text,button');
    })()`), "outgoing status must show recipients without a body or toggle");
    const shortRow = `${statusCard} .mail-route-field`;
    // With bare ✓ chips the short list is ~114px wide, so the field must be
    // squeezed below that to exercise the real overflow path.
    await click(`document.querySelector('${shortRow}').style.width = '60px'`);
    await waitFor(() => exists(`${shortRow} button[aria-expanded="false"]`), "narrow recipient field needs a toggle");
    await click(`document.querySelector('${shortRow} button').click()`);
    await waitFor(() => exists(`${shortRow} button[aria-expanded="true"]`), "recipient list didn't expand");
    await click(`document.querySelector('${shortRow}').style.removeProperty('width')`);
    await waitFor(async () => !await exists(`${shortRow} button`), "a widened field must release its toggle");
    const group = '[data-turn-id="mail-group"] .mail-card';
    await waitFor(() => exists(group), "opening mail card missing");
    const checkHeader = async (selector, outgoing, labels, width) => {
      const result = await browser.evaluate(`(() => {
        const card = document.querySelector('${selector}');
        const route = card.querySelector('.mail-card-route');
        const fields = [...route.querySelectorAll('.mail-route-field')];
        const narrowIncoming = ${!outgoing && width <= 340};
        let narrowLayout = null;
        if (narrowIncoming) {
          const bounds = route.getBoundingClientRect();
          const box = (el) => {
            const r = el.getBoundingClientRect();
            return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height };
          };
          const time = route.querySelector(':scope > time');
          const clock = time && box(time);
          const parties = fields.map(box);
          const [sender, recipients] = parties;
          const children = [...route.children].filter(el => el !== time).map(box);
          const intersects = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
          const inside = (r) => r.width > 0 && r.height > 0 && r.left >= bounds.left - 1 && r.right <= bounds.right + 1 && r.top >= bounds.top - 1 && r.bottom <= bounds.bottom + 1;
          narrowLayout = { parties, clock, fieldsOrdered: parties.length === 2 && sender.bottom <= recipients.top + 1,
            clockReadable: !!clock && inside(clock) && getComputedStyle(time).visibility === 'visible'
              && !!time.textContent.trim() && time.scrollWidth <= time.clientWidth + 1,
            clockPlaced: !!clock && !!recipients && clock.top >= recipients.top - 1 && children.every(r => !intersects(r, clock)),
            routeFits: route.scrollWidth <= route.clientWidth + 1 && document.documentElement.scrollWidth <= innerWidth + 1 };
        }
        return { labels: fields.map((f) => [...f.querySelectorAll('.mail-route-label')].map((l) => l.textContent).join('')),
          inline: fields.every((f) => Math.abs(f.querySelector('.mail-route-label').getBoundingClientRect().top - f.querySelector('.mail-parties').getBoundingClientRect().top) < 5),
          rows: route.offsetHeight, narrowLayout, overflow: card.scrollWidth - card.clientWidth,
          icon: !!card.querySelector('.mail-card-route > ${outgoing ? ".lucide-send" : ".lucide-mail"}'),
          standalone: !!card.querySelector(':scope > .mailbox-entry-head:not(.mail-card-route)') };
      })()`);
      // At ≤340 an incoming card may put the clock on its own last line.
      assert(result.labels.join() === labels && result.inline && result.icon && !result.standalone && result.overflow <= 1
        && (result.narrowLayout ? result.narrowLayout.fieldsOrdered && result.narrowLayout.clockReadable && result.narrowLayout.clockPlaced && result.narrowLayout.routeFits
          : result.rows <= (width > 340 ? 24 : 48)), `mail header keeps its direction and readable route: ${JSON.stringify(result)}`);
    };
    for (const width of [1280, 390, 320]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      const buttons = `${group} .mail-route-field button`;
      // Every field is one line; a field whose list really overflows offers a
      // folded button, one that fits offers none (a phone hides the repeating
      // id, which can make the sender fit).
      await waitFor(async () => browser.evaluate(`[...document.querySelectorAll('${group} .mail-route-field')].every((field) => { const list = field.querySelector('.mail-parties'); const button = field.querySelector('button[aria-expanded="false"]'); return list.clientHeight < 24 && (list.scrollWidth > list.clientWidth + 1 ? !!button : !button); })`), `fields fold exactly where they overflow at ${width}`);
      // Above 340 the long recipients list needs the fold; at ≤340 it owns
      // the second route line, where the same list fits and needs no fold
      // (nothing hidden, nothing to open) — either way it is fully readable.
      assert(await browser.evaluate(`(() => { const field = document.querySelector('${group} .mail-route-field:not(.is-sender)'); const list = field.querySelector('.mail-parties'); return field.querySelector('button[aria-expanded="false"]') !== null || (list.scrollWidth <= list.clientWidth + 1 && field.getBoundingClientRect().width >= 150); })()`), `the long recipients are readable, folded or whole, at ${width}`);
      await checkHeader(group, false, "来自：,接收：", width);
      await checkHeader(statusCard, true, "发送接收：", width);
      // Each field expands on its own, from the last to the first; a field
      // without a button (it fits) simply stays as it is.
      const foldCount = await browser.evaluate(`document.querySelectorAll('${buttons}').length`);
      for (let opened = 1; opened <= foldCount; opened += 1) {
        await click(`document.querySelectorAll('${buttons}')[${foldCount - opened}].click()`);
        await waitFor(() => browser.evaluate(`document.querySelectorAll('${buttons}[aria-expanded="true"]').length === ${opened}`), "fields should expand independently");
      }
      assert(await browser.evaluate(`[...document.querySelectorAll('${group} .mail-parties')].every(e => e.classList.contains('expanded') ? e.clientHeight > 24 && e.scrollWidth <= e.clientWidth + 1 : e.clientHeight < 24) && !document.querySelector('${group} .system-entry-text.expanded')`), "unfolded identities must wrap without opening the body");
      const result = await browser.evaluate(`(() => {
        const card = document.querySelector('${group}');
        const route = card.querySelector('.mail-card-route');
        return { direction: [...card.querySelectorAll('.mail-route-label')].map((e) => e.textContent).join(','),
          headFits: route.scrollWidth <= route.clientWidth + 1,
          identities: [...card.querySelectorAll('.mail-party-identity')].map(e => e.textContent),
          subdued: parseFloat(getComputedStyle(card.querySelector('.mail-route-label')).fontSize) < parseFloat(getComputedStyle(card.querySelector('.system-entry-text-body')).fontSize),
          labels: [...card.querySelectorAll('.mail-route-field')].map((f) => [...f.querySelectorAll('.mail-route-label')].map((l) => l.textContent).join('')),
          names: [...card.querySelectorAll('.mail-party-name')].map(e => e.textContent),
          statuses: [...card.querySelectorAll('.mail-party-status')].map(e => e.textContent),
          acceptedNames: [...card.querySelectorAll('.mail-party-status.accepted')].map(e => e.getAttribute('role') + '|' + e.getAttribute('aria-label') + '|' + e.title),
          body: card.querySelector('.system-entry-text-body').textContent,
          fits: [...card.querySelectorAll('.mail-party-identity, bdi')].every(e => e.scrollWidth <= e.clientWidth + 1 && e.getBoundingClientRect().right <= innerWidth + 1) };
      })()`);
      assert(result.direction === "来自：,接收：" && result.headFits && result.fits && result.subdued && result.identities.join() === [`小明${longMailId}a`, `小明${longMailId}`, "id_c"].join() && result.names.join() === "小明,小明"
        && result.labels.join() === "来自：,接收：" && result.statuses.join() === "✓,投递失败" && result.acceptedNames.join() === "img|已投递|已投递" && result.body === groupBody,
        `mail card at ${width}: ${JSON.stringify(result)}`);
      // Opened fields show every id again, also where a phone had hidden it.
      // Where a field folds, opening it shows every id again; where nothing
      // folds (≤340) the card's details entry is the way in, and it too shows
      // every id. Either way every id on the card is readable.
      assert(await browser.evaluate(`(() => { const expanded = [...document.querySelectorAll('${group} .mail-parties.expanded .mail-party-id')]; return expanded.length >= 2 && expanded.every((e) => getComputedStyle(e).display !== 'none'); })()`)
        || (width <= 340 && await browser.evaluate(`(() => { const card = document.querySelector('${group}'); card.querySelector('.mail-card-details').click(); return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve([...card.querySelectorAll('.mail-party-id')].every((e) => getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().width > 0))))); })()`)), `opened fields show every id at ${width}`);
      await click(`document.querySelectorAll('${buttons}').forEach(button => button.click())`);
    }
    await browser.call("Emulation.clearDeviceMetricsOverride", {});

    // The same recipients and delivery evidence can occur in either direction.
    const sent = groupTurn();
    const sentEntry = sent.user_entries[0];
    sentEntry.kind = "mailbox_out";
    sentEntry.mail_card.direction = "out";
    sentEntry.text = groupBody;
    host.broadcast({ type: "turn_updated", session_id: "session-1", turn: sent });
    await waitFor(() => browser.evaluate(`[...document.querySelectorAll('${group} .mail-route-label')].map((e) => e.textContent).join('') === '发送接收：'`), "outgoing body must be labelled as outgoing");
    const switchLocale = async (locale) => browser.evaluate(`(() => {
      const key = 'timem-web-locale-v1'; localStorage.setItem(key, '${locale}');
      window.dispatchEvent(new StorageEvent('storage', { key, newValue: '${locale}' }));
    })()`);
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 320, height: 900, deviceScaleFactor: 1, mobile: false });
    await switchLocale("en");
    await waitFor(() => browser.evaluate(`[...document.querySelectorAll('${group} .mail-route-label')].map((e) => e.textContent).join('') === 'SentTo:'`), "English sent label");
    await checkHeader(group, true, "SentTo:", 320);
    assert(await browser.evaluate(`(() => {
      const card = document.querySelector('${group}');
      return card.querySelectorAll('.mail-route-field').length === 1 && card.querySelectorAll('.mail-party-id').length === 2
        && !card.textContent.includes('${longMailId}a') && card.querySelector('.system-entry-text-body').textContent === ${JSON.stringify(groupBody)};
    })()`), "outgoing card has recipients and body, no sender");
    // At 320 the recipients own the whole second line: if the list still
    // overflows it folds and opens on its own; if it fits there is no
    // button to press. Either way the body stays closed.
    if (await exists(`${group} .mail-route-field button`)) {
      await click(`document.querySelector('${group} .mail-route-field button').click()`);
      await waitFor(() => exists(`${group} .mail-route-field button[aria-expanded="true"]`), "outgoing recipient expansion");
      assert(await browser.evaluate(`!document.querySelector('${group} .system-entry-text.expanded')`), "body is independent");
      await click(`document.querySelector('${group} .mail-route-field button').click()`);
    } else {
      assert(await browser.evaluate(`(() => { const list = document.querySelector('${group} .mail-route-field .mail-parties'); return list.scrollWidth <= list.clientWidth + 1 && !document.querySelector('${group} .system-entry-text.expanded'); })()`), "a fitting outgoing list needs no fold and leaves the body closed");
    }
    host.broadcast({ type: "turn_updated", session_id: "session-1", turn: groupTurn() });
    await waitFor(() => browser.evaluate(`document.querySelector('${group} .mail-route-label')?.textContent === 'From:'`), "English incoming label");
    await checkHeader(group, false, "From:,To:", 320);
    await switchLocale("zh");
    await browser.call("Emulation.clearDeviceMetricsOverride", {});
    await waitFor(() => browser.evaluate(`document.querySelector('${group} .mail-route-label')?.textContent === '来自：'`), "replayed incoming mail must restore its direction");

    // Dynamic content: the Host re-projects the same turn with a different
    // party list. A field that no longer overflows must drop its toggle (even
    // if it was expanded), and one that starts overflowing must gain it, while
    // the sibling field and the body toggle keep their own state.
    const groupDd = `${group} .mail-route-field`;
    const shortRecipients = () => ({ ...groupTurn(), state: "finished", user_entries: [{
      ...groupTurn().user_entries[0],
      mail_card: { ...groupTurn().user_entries[0].mail_card,
        recipients: [{ id: "id_short", name: null, status: "accepted" }] },
    }] });
    const toggles = () => browser.evaluate(`document.querySelectorAll('${groupDd} button').length`);
    // Back at the default width both long fields fold again.
    await browser.evaluate(`document.querySelectorAll('${group} .mail-route-field button[aria-expanded="true"]').forEach((button) => button.click())`);
    await waitFor(() => browser.evaluate(`document.querySelectorAll('${group} .mail-route-field button[aria-expanded="false"]').length === 2`), "both long fields fold again at the default width");
    assert(await toggles() === 2, "long sender and recipients must both be folded before the replay");
    // Expand the recipients first so the replay has to collapse an open list.
    await click(`document.querySelectorAll('${groupDd} button')[1].click()`);
    await waitFor(async () => browser.evaluate(`document.querySelectorAll('${groupDd} button[aria-expanded="true"]').length === 1`), "recipients did not expand before replay");
    host.broadcast({ type: "turn_updated", session_id: "session-1", turn: shortRecipients() });
    const replayState = () => browser.evaluate(`(() => {
      const dd = document.querySelectorAll('${groupDd}');
      return { sender: dd[0].querySelectorAll('button').length,
        recipients: dd[1].querySelectorAll('button').length,
        ids: [...dd[1].querySelectorAll('.mail-party-id')].map(e => e.textContent),
        accepted: [...dd[1].querySelectorAll('.mail-party-status.accepted')].map(e => e.textContent + '|' + e.getAttribute('role') + '|' + e.getAttribute('aria-label') + '|' + e.title),
        bodyOpen: !!document.querySelector('${group} .system-entry-text.expanded') };
    })()`);
    await waitFor(async () => {
      const state = await replayState();
      return state.sender === 1 && state.recipients === 0 && state.ids.join() === "id_short" && !state.bodyOpen
        && state.accepted.join() === "✓|img|已投递|已投递";
    }, "a short recipient list must drop its toggle while the long sender keeps its own");
    // A later projection that overflows again must bring the toggle back, folded.
    host.broadcast({ type: "turn_updated", session_id: "session-1", turn: groupTurn() });
    await waitFor(() => browser.evaluate(`(() => {
      const b = document.querySelectorAll('${groupDd} button');
      return b.length === 2 && [...b].every(e => e.getAttribute('aria-expanded') === 'false');
    })()`), "a long recipient list must regain a folded toggle");
    assert(await exists('[data-turn-id="turn-timer-fired"] .turn-user-entry.timer'), "timer-only turn must keep its bubble entry");
    const observation = await browser.evaluate(`document.querySelector('.turn-user-entry.resource_observation .system-entry-text-body')?.textContent`);
    assert(observation === "资源使用提醒", "resource notification body missing");

    const checkQueueAlignment = async () => {
      const edges = await browser.evaluate(`(() => {
        const queue = document.querySelector('.queued-message-list').getBoundingClientRect();
        const composer = document.querySelector('.composer').getBoundingClientRect();
        return { viewport: innerWidth, left: queue.left - composer.left, right: queue.right - composer.right };
      })()`);
      assert(Math.abs(edges.left) <= 1 && Math.abs(edges.right) <= 1,
        `queued panel must align with the input box, not the navigation buttons: ${JSON.stringify(edges)}`);
    };

    // A queued timer row keeps the host's alarm identity, shows the timer
    // name, strips the raw wire prefix from its body, and keeps a live
    // countdown to the queue-wait deadline.
    await waitFor(() => exists(".queued-message-timer"), "queued timer badge missing");
    const queuedTimer = await browser.evaluate(`(() => {
      const badge = document.querySelector('.queued-message-timer');
      const countdown = badge?.querySelector('.queued-message-timer-countdown');
      return {
        name: badge?.querySelector('.queued-message-timer-name')?.textContent ?? "",
        countdown: countdown?.getAttribute('aria-label') ?? "",
        body: document.querySelector('.queued-message-preview p')?.textContent ?? "",
        icon: Boolean(badge?.querySelector('.queued-message-timer-icon svg')),
      };
    })()`);
    assert(queuedTimer.icon, "queued timer alarm logo missing");
    assert(queuedTimer.name === "每日提醒", `queued timer name missing: ${JSON.stringify(queuedTimer)}`);
    assert(queuedTimer.countdown.length > 0, `queued timer countdown missing: ${JSON.stringify(queuedTimer)}`);
    assert(queuedTimer.body.includes("排队中的定时提醒"), `queued timer body missing: ${JSON.stringify(queuedTimer)}`);
    assert(!queuedTimer.body.includes("[timer:"), `queued timer body leaked the raw prefix: ${JSON.stringify(queuedTimer)}`);
    await waitFor(async () => {
      const next = await browser.evaluate(
        `document.querySelector('.queued-message-timer-countdown')?.getAttribute('aria-label')`,
      );
      return Boolean(next) && next !== queuedTimer.countdown;
    }, "queued timer countdown did not advance");
    // The collapsed one-line queue summary keeps the same timer identity.
    await click(`document.querySelector('.queued-message-panel-toggle')?.click()`);
    await waitFor(() => exists(".queued-message-summary .queued-message-timer"), "collapsed queued timer badge missing");
    await checkQueueAlignment();
    assert(
      await browser.evaluate(`document.querySelector('.queued-message-summary .queued-message-timer-name')?.textContent === '每日提醒'`),
      "collapsed queued timer name missing",
    );
    assert(
      await browser.evaluate(`Boolean(document.querySelector('.queued-message-summary .queued-message-timer-countdown')?.getAttribute('aria-label'))`),
      "collapsed queued timer countdown missing",
    );
    await click(`document.querySelector('.queued-message-panel-toggle')?.click()`);
    await waitFor(() => exists(".queued-message-items .queued-message-timer"), "expanded queued timer badge missing");
    // Indicator: wait for the hello snapshot to hydrate the session, then the
    // count badge and highlight must appear for active timers.
    await waitFor(
      () => browser.evaluate(
        `document.querySelector('.timer-header-button')?.classList.contains('has-timers') === true`,
      ),
      "header button must highlight with active timers",
    );
    // Badge shows working/total so a paused timer remains visible in the count.
    assert(
      await browser.evaluate(`document.querySelector('.timer-header-count')?.textContent === '1/1'`),
      "header count must show working/total timers as 1/1",
    );

    // Open the panel.
    await click(`document.querySelector('.timer-header-button').click()`);
    await waitFor(() => exists("#timer-panel"), "timer panel did not open");
    await waitFor(() => exists(".timer-item"), "timer item did not render");
    const itemText = await browser.evaluate(
      `document.querySelector('.timer-item').textContent`,
    );
    assert(itemText.includes("每日提醒"), "timer name missing");
    assert(itemText.includes("用户"), "user origin badge missing");
    assert(itemText.includes("单次"), "mode label missing");
    assert(itemText.includes("检查长构建结果并汇报"), "prompt missing");
    assert(itemText.includes("下次"), "next-fire line missing");

    // Toggle: pause then resume through the scripted host.
    await click(`document.querySelector('.timer-toggle').click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-schedule')?.textContent?.includes('已暂停') ?? false`,
    ), "paused state not shown after toggle");
    let toggle = lastCommand("timer_toggle");
    assert(toggle && toggle.timer_id === "timer-u1" && toggle.enabled === false, "timer_toggle command missing or wrong");
    await click(`document.querySelector('.timer-toggle').click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-schedule')?.textContent?.includes('下次') ?? false`,
    ), "enabled state not restored");
    toggle = lastCommand("timer_toggle");
    assert(toggle && toggle.enabled === true, "re-enable toggle missing");

    // Prompt clamp: long prompts clamp to two lines, expand restores full text.
    assert(
      await browser.evaluate(`document.querySelector('.timer-item-prompt')?.classList.contains('clamped') === true`),
      "long prompt must clamp",
    );
    const promptBox = await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-prompt'); return { client: el.clientHeight, scroll: el.scrollHeight }; })()`,
    );
    assert(promptBox.scroll > promptBox.client, `clamped prompt must hide overflow ${JSON.stringify(promptBox)}`);
    await click(`document.querySelector('.timer-item-prompt-toggle')?.click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-prompt')?.classList.contains('clamped') === false`,
    ), "expand must remove clamp");
    const expandedBox = await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-prompt'); return { client: el.clientHeight, scroll: el.scrollHeight }; })()`,
    );
    assert(expandedBox.scroll <= expandedBox.client + 1, `expanded prompt must show all text ${JSON.stringify(expandedBox)}`);
    await click(`document.querySelector('.timer-item-prompt-toggle')?.click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-prompt')?.classList.contains('clamped') === true`,
    ), "collapse must restore clamp");

    // Edit prompt: pencil opens a textarea prefilled; save sends timer_update
    // and the host echo re-renders the new prompt with schedule untouched.
    // The schedule line embeds a live relative time ("in 60 seconds"), which
    // re-renders as the wall clock advances; compare the stable structure
    // instead: the absolute-fire title (from next_fire_ms) and the mode
    // prefix. A prompt-only edit must leave both untouched.
    const scheduleBefore = await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-schedule');
        return { title: el?.getAttribute('title') ?? null, text: el?.textContent ?? "" }; })()`,
    );
    await click(`document.querySelector('.timer-item-actions .timer-edit')?.click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.timer-item-edit textarea')`), "edit textarea missing");
    assert(
      (await browser.evaluate(`document.querySelector('.timer-item-edit textarea')?.value`)).includes("检查长构建结果并汇报"),
      "edit textarea must be prefilled",
    );
    // Empty draft keeps save disabled.
    await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-edit textarea'); el.focus();
        Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set.call(el, '   ');
        el.dispatchEvent(new Event('input', { bubbles: true })); })()`,
    );
    assert(
      await browser.evaluate(`document.querySelector('.timer-edit-save')?.disabled === true`),
      "save must stay disabled for blank prompt",
    );
    await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-edit textarea'); el.focus();
        Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set.call(el, '编辑后的提示：每晚 22 点汇总当日提交并输出日报。');
        el.dispatchEvent(new Event('input', { bubbles: true })); })()`,
    );
    await click(`document.querySelector('.timer-edit-save')?.click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-prompt')?.textContent.includes('编辑后的提示') ?? false`,
    ), "host echo must re-render the edited prompt");
    const update = lastCommand("timer_update");
    assert(update && update.timer_id === "timer-u1" && update.prompt.includes("编辑后的提示"), `timer_update command missing or wrong: ${JSON.stringify(update)}`);
    const scheduleAfter = await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-schedule');
        return { title: el?.getAttribute('title') ?? null, text: el?.textContent ?? "" }; })()`,
    );
    assert(
      scheduleAfter.title === scheduleBefore.title && scheduleAfter.title !== null,
      `prompt edit must not touch the fire time: ${JSON.stringify({ before: scheduleBefore, after: scheduleAfter })}`,
    );
    assert(
      scheduleAfter.text.startsWith("单次"),
      `prompt edit must not change the mode prefix: ${JSON.stringify({ before: scheduleBefore.text, after: scheduleAfter.text })}`,
    );
    // Cancel path: pencil then cancel leaves the prompt unchanged.
    await click(`document.querySelector('.timer-item-actions .timer-edit')?.click()`);
    await browser.evaluate(
      `(() => { const el = document.querySelector('.timer-item-edit textarea'); el.focus();
        Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set.call(el, '不应保存的内容');
        el.dispatchEvent(new Event('input', { bubbles: true })); })()`,
    );
    await click(`document.querySelector('.timer-edit-cancel')?.click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-item-prompt')?.textContent.includes('编辑后的提示') ?? false`,
    ), "cancel must discard the draft");

    // Create area stays collapsed behind the "new timer" toggle until clicked.
    assert(
      await browser.evaluate(`!document.querySelector('.timer-create-form')`),
      "create form must stay collapsed until the toggle is clicked",
    );
    assert(
      await browser.evaluate(`document.querySelector('.timer-create-toggle')?.getAttribute('aria-expanded') === 'false'`),
      "toggle must advertise collapsed state",
    );
    await click(`document.querySelector('.timer-create-toggle').click()`);
    await waitFor(() => exists(".timer-create-form"), "create form must expand after toggle");
    assert(
      await browser.evaluate(`document.querySelector('.timer-create-toggle')?.getAttribute('aria-expanded') === 'true'`),
      "toggle must advertise expanded state",
    );
    assert(
      await browser.evaluate(`document.activeElement?.tagName === 'TEXTAREA' && document.activeElement?.closest('.timer-create-form') !== null`),
      "expanding must focus the work assignment field",
    );
    assert(
      (await browser.evaluate(`document.querySelector('.timer-create-form label')?.textContent`)).includes("工作内容"),
      "work assignment label missing",
    );
    assert(
      await browser.evaluate(`(() => {
        const box = document.querySelector('.timer-create-form input[type=checkbox]');
        return Boolean(box) && box.checked === true;
      })()`),
      "agent-change permission must default to checked",
    );

    // Create form validation: prompt required, delay required.
    assert(
      await browser.evaluate(`document.querySelector('.timer-create-submit')?.disabled === true`),
      "create must be disabled with empty form",
    );
    const setNativeValue = (selector, value) => browser.evaluate(
      `(() => { const el = document.querySelector(${JSON.stringify(selector)}); el.focus();
        Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set.call(el, ${JSON.stringify(value)});
        el.dispatchEvent(new Event('input', { bubbles: true })); })()`,
    );
    await setNativeValue(".timer-create-form textarea", "定时汇报构建进度");
    await browser.evaluate(
      `[...document.querySelectorAll('.timer-create-form input[type=number]')][0]?.focus?.()`,
    );
    // Still disabled: no delay provided.
    assert(
      await browser.evaluate(`document.querySelector('.timer-create-submit')?.disabled === true`),
      "create must stay disabled without a delay",
    );
    assert(
      await browser.evaluate(`Boolean(document.querySelector('.timer-form-hint.error'))`),
      "invalid-input hint must appear",
    );
    await setNativeValue(".timer-create-form input[type=number]", "5");
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-create-submit')?.disabled === false`,
    ), "create still disabled with valid input");
    await click(`document.querySelector('.timer-create-submit').click()`);
    await waitFor(() => lastCommand("timer_create") !== null, "timer_create command not sent");
    const created = lastCommand("timer_create");
    assert(created.prompt === "定时汇报构建进度", "created prompt wrong");
    assert(created.after_ms === 300000, "after_ms must be minutes converted to ms");
    assert(created.mode === "once", "mode default must be once");
    // Panel shows the new timer (count badge updates).
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-header-count')?.textContent === '2/2'`,
    ), "header count must show 2/2 after create");

    // Successful create collapses the form back to the toggle.
    await waitFor(() => exists(".timer-create-toggle"), "toggle must return after create");
    assert(
      await browser.evaluate(`!document.querySelector('.timer-create-form')`),
      "form must collapse after a successful create",
    );
    // Collapse button discards drafts and closes the form.
    await click(`document.querySelector('.timer-create-toggle').click()`);
    await waitFor(() => exists(".timer-create-form"), "form must reopen");
    await setNativeValue(".timer-create-form textarea", "草稿会被丢弃");
    await click(`document.querySelector('.timer-create-collapse').click()`);
    await waitFor(async () => !(await exists(".timer-create-form")), "collapse must close the form");
    assert(
      await browser.evaluate(`document.activeElement?.classList.contains('timer-create-toggle') === true`),
      "collapse must return focus to the toggle",
    );
    await click(`document.querySelector('.timer-create-toggle').click()`);
    await waitFor(() => exists(".timer-create-form"), "form must reopen for repeat mode");
    assert(
      await browser.evaluate(`document.querySelector('.timer-create-form textarea')?.value === ''`),
      "reopened form must start empty",
    );

    // Repeat mode reveals the interval field and sends interval_ms.
    await browser.evaluate(
      `document.querySelector('.timer-create-form select').value = 'repeat';
       document.querySelector('.timer-create-form select').dispatchEvent(new Event('change', { bubbles: true }));`,
    );
    // delay + interval + queue-timeout are all number inputs; identify the
    // interval by its label instead of by DOM order.
    await waitFor(() => browser.evaluate(
      `[...document.querySelectorAll('.timer-create-form label')].some((node) => node.textContent?.includes('重复间隔'))`,
    ), "repeat mode must reveal interval field");
    await setNativeValue(".timer-create-form textarea", "循环巡检");
    const numberInputs = () => browser.evaluate(
      `[...document.querySelectorAll('.timer-create-form input[type=number]')].map((el) => el.value)`,
    );
    await setNativeValue(".timer-create-form input[type=number]", "2");
    // Fill the interval by its label (queue-timeout is also a number input).
    await browser.evaluate(
      `(() => { const label = [...document.querySelectorAll('.timer-create-form label')].find((node) => node.textContent?.includes('重复间隔'));
        const el = label?.querySelector('input[type=number]'); el.focus();
        Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set.call(el, '15');
        el.dispatchEvent(new Event('input', { bubbles: true })); })()`,
    );
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-create-submit')?.disabled === false`,
    ), "repeat form should be submittable");
    await click(`document.querySelector('.timer-create-submit').click()`);
    await waitFor(() => (lastCommand("timer_create")?.prompt === "循环巡检"), "repeat create not sent");
    const repeatCreated = lastCommand("timer_create");
    assert(repeatCreated.mode === "repeat" && repeatCreated.interval_ms === 900000,
      `repeat interval_ms wrong: ${JSON.stringify(repeatCreated)}`);

    // Event-driven trigger mode: calendar fields collapse to an event select,
    // and the command carries the event instead of a schedule.
    await click(`document.querySelector('.timer-create-toggle').click()`);
    await waitFor(() => exists(".timer-create-form"), "form must reopen for trigger mode");
    await browser.evaluate(
      `document.querySelector('.timer-create-form select').value = 'trigger';
       document.querySelector('.timer-create-form select').dispatchEvent(new Event('change', { bubbles: true }));`,
    );
    await waitFor(() => browser.evaluate(
      `[...document.querySelectorAll('.timer-create-form label')].some((node) => node.textContent?.includes('触发事件'))`,
    ), "trigger mode must reveal the event select");
    assert(
      await browser.evaluate(
        `![...document.querySelectorAll('.timer-create-form label')].some((node) => node.textContent?.includes('重复间隔'))`,
      ),
      "trigger mode must hide the interval field",
    );
    assert(
      await browser.evaluate(
        `![...document.querySelectorAll('.timer-create-form label')].some((node) => node.textContent?.includes('首次触发'))`,
      ),
      "trigger mode must hide the first-fire select",
    );
    await setNativeValue(".timer-create-form textarea", "压缩后核对工作文件");
    await browser.evaluate(
      `(() => { const selects = [...document.querySelectorAll('.timer-create-form select')];
        const el = selects.find((node) => node.value === 'session_idle');
        el.value = 'after_compression';
        el.dispatchEvent(new Event('change', { bubbles: true })); })()`,
    );
    await waitFor(() => browser.evaluate(
      `document.querySelector('.timer-create-submit')?.disabled === false`,
    ), "trigger form should be submittable once the event is picked");
    await click(`document.querySelector('.timer-create-submit').click()`);
    await waitFor(() => (lastCommand("timer_create")?.prompt === "压缩后核对工作文件"), "trigger create not sent");
    const triggerCreated = lastCommand("timer_create");
    assert(
      triggerCreated.mode === "trigger" && triggerCreated.trigger === "after_compression"
        && triggerCreated.after_ms === undefined && triggerCreated.at === undefined
        && triggerCreated.interval_ms === undefined,
      `trigger create payload wrong: ${JSON.stringify(triggerCreated)}`,
    );
    await waitFor(() => browser.evaluate(
      `[...document.querySelectorAll('.timer-item')].some((node) => node.textContent?.includes('压缩后核对工作文件'))`,
    ), "trigger timer item did not render");
    // Clean up the trigger timer so the delete section below keeps its
    // first-button assumptions.
    browser.setDialogAccept(true);
    await click(`[...document.querySelectorAll('.timer-delete')].pop().click()`);
    await waitFor(() => browser.evaluate(
      `![...document.querySelectorAll('.timer-item')].some((node) => node.textContent?.includes('压缩后核对工作文件'))`,
    ), "trigger timer item not removed after confirmed delete");

    // Delete: wait for the repeat timer to render before sampling, so the
    // before/after comparison cannot race the timers_updated round-trip.
    const contains = (selector, text) => browser.evaluate(
      `[...document.querySelectorAll(${JSON.stringify(selector)})].some((node) => node.textContent?.includes(${JSON.stringify(text)}) === true)`,
    );
    await waitFor(() => contains(".timer-item", "循环巡检"), "repeat timer item did not render");
    // timer_delete may already exist from the trigger-scenario cleanup above, so
    // assertions here must use a count baseline instead of lastCommand().
    const deleteCommandCount = () => [...host.commands].filter((c) => c.type === "timer_delete").length;
    const deletesBefore = deleteCommandCount();
    const beforeDelete = await browser.evaluate(`document.querySelectorAll('.timer-item').length`);
    // Dismissing the confirm must not delete nor send any command.
    browser.setDialogAccept(false);
    const dismissedDialogCount = browser.dialogs.length;
    await click(`document.querySelector('.timer-delete').click()`);
    await sleep(300);
    assert(
      await browser.evaluate(`document.querySelectorAll('.timer-item').length === ${beforeDelete}`),
      "dismissed confirm must keep the timer",
    );
    assert(deleteCommandCount() === deletesBefore, "dismissed confirm must not send timer_delete");
    const dismissedMessage = browser.dialogs[dismissedDialogCount] ?? "";
    assert(dismissedMessage.includes("每日提醒"), `confirm dialog must name the timer: ${JSON.stringify(dismissedMessage)}`);
    // Accepting the confirm deletes the same timer.
    const dialogCountBefore = browser.dialogs.length;
    browser.setDialogAccept(true);
    await click(`document.querySelector('.timer-delete').click()`);
    await waitFor(() => browser.evaluate(
      `document.querySelectorAll('.timer-item').length === ${beforeDelete - 1}`,
    ), "timer item not removed after confirmed delete");
    assert(deleteCommandCount() === deletesBefore + 1, "timer_delete command not sent after confirm");
    const dialogMessage = browser.dialogs[dialogCountBefore] ?? "";
    assert(dialogMessage.includes("每日提醒"), `confirm dialog must name the timer: ${JSON.stringify(dialogMessage)}`);

    await waitFor(async () => !(await exists(".timer-create-form")), "repeat create must collapse the form");

    // Timer-fired entry presents tag + alarm badge + timer name, and the
    // body shows the bare prompt without the raw "[timer:name]" prefix.
    const timerEntryText = await browser.evaluate(
      `document.querySelector('.turn-user-entry.timer')?.innerText`,
    );
    assert(timerEntryText?.includes("每日提醒"), `timer name must render: ${JSON.stringify(timerEntryText)}`);
    assert(timerEntryText?.includes("检查长构建结果并汇报"), `timer prompt must render: ${JSON.stringify(timerEntryText)}`);
    assert(!timerEntryText?.includes("[timer:"), `timer entry must strip the raw prefix: ${JSON.stringify(timerEntryText)}`);
    assert(await exists(".turn-user-entry.timer .timer-entry-badge"), "timer alarm badge must render");
    assert(await exists(".turn-user-entry.timer .timer-entry-name"), "timer name element must render");

    // Timer-fired turn renders with the blue tint distinct from the plain
    // user bubble; assert per theme against the computed style.
    for (const theme of ["dark", "light"]) {
      await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
      await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
      const timerBg = await browser.evaluate(
        `getComputedStyle(document.querySelector('.turn-user-entry.timer')).backgroundColor`,
      );
      const plainBg = await browser.evaluate(
        `getComputedStyle(document.querySelector('.turn-user-entry.task')).backgroundColor`,
      );
      const bubbleBg = await browser.evaluate(
        `getComputedStyle(document.querySelector('[data-turn-id=turn-plain-task] .turn-user-content')).backgroundColor`,
      );
      assert(timerBg && timerBg !== "rgba(0, 0, 0, 0)" && timerBg !== plainBg,
        `timer entry must tint: theme=${theme} timer=${timerBg} plain=${plainBg}`);
      // Machine-injected entries use the neutral system card, not the
      // hand-typed accent bubble; assert the exact designed fill per theme.
      const expectedTimerBg = theme === "light" ? "rgb(230, 234, 238)" : "rgb(205, 212, 218)";
      assert(timerBg === expectedTimerBg,
        `timer entry must use the neutral system card: theme=${theme} expected=${expectedTimerBg} got=${timerBg}`);
      assert(bubbleBg !== timerBg, "bubble and timer tint must differ");
      const queuedTimerBg = await browser.evaluate(
        `getComputedStyle(document.querySelector('.queued-message-timer')).backgroundColor`,
      );
      assert(queuedTimerBg && queuedTimerBg !== "rgba(0, 0, 0, 0)",
        `queued timer badge must tint: theme=${theme} background=${queuedTimerBg}`);
    }

    // Layout acceptance across themes and widths (panel + create form).
    for (const theme of ["dark", "light"]) {
      for (const width of [1440, 900, 390]) {
        await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 1000, deviceScaleFactor: 1, mobile: false });
        await browser.evaluate(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}`);
        await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
        const overflow = await browser.evaluate(
          `(() => { const panel = document.querySelector('#timer-panel'); if (!panel) return -1;
             return [...panel.querySelectorAll('input, select, textarea, button')].filter((el) => {
               const rect = el.getBoundingClientRect();
               return rect.width > 0 && (rect.left < -1 || rect.right > innerWidth + 1);
             }).length; })()`,
        );
        assert(overflow === 0, `timer panel controls overflow at ${theme}/${width}`);
        const queueBounds = await browser.evaluate(`(() => {
          const list = document.querySelector('.queued-message-list');
          const badge = list?.querySelector('.queued-message-timer');
          if (!list || !badge) return null;
          const listRect = list.getBoundingClientRect();
          const badgeRect = badge.getBoundingClientRect();
          return {
            viewport: innerWidth,
            listLeft: listRect.left,
            listRight: listRect.right,
            badgeLeft: badgeRect.left,
            badgeRight: badgeRect.right,
          };
        })()`);
        assert(queueBounds, `queued timer row missing at ${theme}/${width}`);
        await checkQueueAlignment();
        assert(
          queueBounds.listLeft >= -1 && queueBounds.listRight <= queueBounds.viewport + 1,
          `queued message panel overflow at ${theme}/${width}: ${JSON.stringify(queueBounds)}`,
        );
        assert(
          queueBounds.badgeLeft >= queueBounds.listLeft - 1 && queueBounds.badgeRight <= queueBounds.listRight + 1,
          `queued timer badge overflow at ${theme}/${width}: ${JSON.stringify(queueBounds)}`,
        );
        console.log(`timer panel acceptance: ${theme} ${width}px passed`);
      }
    }

    // Escape closes the panel and restores focus to the header button.
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await waitFor(
      async () => !(await exists("#timer-panel")),
      "Escape must close the timer panel",
    );
    assert(
      await browser.evaluate(
        `document.activeElement?.classList.contains('timer-header-button') === true`,
      ),
      "Escape must restore focus to the timer header button",
    );
    console.log("timer panel acceptance: all checks passed");
  } finally {
    await browser.close();
    host.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
