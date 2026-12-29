// External-request bubble acceptance: an admitted external request (Feishu or
// the General API, Host entry kind `external_request`) is the requester's own
// message. Its bubble must read exactly like a hand-typed task: the same
// container fill and type in dark and light themes, no system tag, and the
// Host's source line kept as plain text. A system frame that mixes mail with
// such an entry keeps the system fill; only a frame whose entries are all
// mail is transparent (the mail card paints itself). The message history
// counts the request as human input. Runs against the built dist through an
// in-process scripted host in zh and en at 1280 and 320.
import { createStartupDiagnostics } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, writeFile, mkdir } from "node:fs/promises";
import { createServer } from "node:http";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distDir = process.env.TIMEM_WEB_DIST ? resolve(process.env.TIMEM_WEB_DIST) : resolve(root, "dist");
const shotsDir = process.env.TIMEM_WEB_SHOTS ? resolve(process.env.TIMEM_WEB_SHOTS) : null;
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

const now = Date.now();
const SESSION = "session-external";
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null };
const TEXTS = {
  zh: {
    feishu: '飞书请求来源: {"platform":"feishu","bot":{"app_id":"cli_demo"},"message":{"id":"om_demo"}}\n\ntimem 团队进展汇报一下',
    task: "把本周的进展整理成简报",
    mail: "[mailbox] id_peer 发来 mail:\n请顺便看一下简报。",
  },
  en: {
    feishu: 'Request source: {"platform":"feishu","bot":{"app_id":"cli_demo"},"message":{"id":"om_demo"}}\n\nsummarize the team\'s progress',
    task: "Turn this week's progress into a brief",
    mail: "[mailbox] id_peer sent mail:\nPlease review the brief.",
  },
};
function makeSnapshot(lang) {
  const t = TEXTS[lang];
  const turn = (id, entries, extra = {}) => ({
    turn_id: id, state: "finished", created_at_ms: now - 20_000,
    user_entries: entries, events: [], final_answer: "done",
    completion: { stop_reason: "end_turn" }, ...extra,
  });
  const externalTurn = turn("turn-external", [
    { kind: "external_request", text: t.feishu, created_at_ms: now - 40_000 },
    { kind: "mailbox", text: t.mail, created_at_ms: now - 39_000,
      mail_card: { version: 1, mail_id: "mail-1", direction: "in", sender: { id: "id_peer", name: "Peer" },
        recipients: [{ id: "id_me", name: "Me", status: "accepted" }] } },
  ]);
  const taskTurn = turn("turn-task", [
    { kind: "task", text: t.task, created_at_ms: now - 20_000 },
  ]);
  const mailOnlyTurn = turn("turn-mail-only", [
    { kind: "mailbox", text: t.mail, created_at_ms: now - 10_000,
      mail_card: { version: 1, mail_id: "mail-2", direction: "in", opened_turn: true, sender: { id: "id_peer", name: "Peer" },
        recipients: [{ id: "id_me", name: "Me", status: "accepted" }] } },
  ]);
  const session = {
    session_id: SESSION, display_name: "External request", ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
    tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }], workers: [worker], active_context_id: "context-1", primary_worker_id: "worker-1",
    attachments: [], roles: [], messages: [], turns: [externalTurn, taskTurn, mailOnlyTurn], history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
    message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    accepts_external_input: true, external_input: { feishu: { listening: 1, total: 1 } },
  };
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [session],
    role_library: { roles: [], groups: [] }, session_groups: [],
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
  return { send: (event) => socket.write(encodeFrame(event)) };
}

async function startHost(lang) {
  const mime = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2", ".ttf": "font/ttf", ".svg": "image/svg+xml", ".png": "image/png" };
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
    const peer = makePeer(socket, () => {});
    socket.on("error", () => {});
    peer.send({ type: "hello", snapshot: makeSnapshot(lang), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { url: `http://127.0.0.1:${server.address().port}/`, close: () => new Promise((resolve) => server.close(resolve)) };
}

async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}

async function startBrowser(url, lang) {
  const profile = await mkdtemp(join(tmpdir(), "timem-external-request-"));
  const pageErrors = [];
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
    `--lang=${lang === "zh" ? "zh-CN" : "en-US"}`, `--accept-lang=${lang === "zh" ? "zh-CN" : "en-US"}`,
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
      if (message.method === "Runtime.exceptionThrown") pageErrors.push(message.params.exceptionDetails?.text ?? "exception");
      if (message.method === "Log.entryAdded" && message.params.entry.level === "error") pageErrors.push(`${message.params.entry.text} ${message.params.entry.url ?? ""}`);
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
    await call("Runtime.enable"); await call("Page.enable"); await call("Log.enable");
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    const shot = async (name) => {
      if (!shotsDir) return null;
      const { data } = await call("Page.captureScreenshot", { format: "png" });
      const file = join(shotsDir, `${name}.png`);
      await writeFile(file, Buffer.from(data, "base64"));
      return file;
    };
    return {
      call, evaluate, shot, pageErrors,
      async close() { socket.close(); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }); },
    };
  } catch (error) {
    if (child.exitCode === null) child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true }).catch(() => {});
    throw error;
  }
}

// The paint that matters is the first non-transparent background walking up
// from the entry: for a hand-typed message that is the bubble container, for a
// mail card it is the card itself, for a bare entry on the page it is nothing
// but the page.
const bubbleState = `(() => {
  const paint = (el) => { for (let node = el; node && node !== document.documentElement; node = node.parentElement) { const c = getComputedStyle(node).backgroundColor; if (c && c !== 'rgba(0, 0, 0, 0)' && c !== 'transparent') return c; } return getComputedStyle(document.body).backgroundColor; };
  const entry = (selector) => document.querySelector(selector);
  const external = entry('[data-turn-id="turn-external"] .turn-user-entry.external_request');
  const task = entry('[data-turn-id="turn-task"] .turn-user-entry.task');
  const extFrame = entry('[data-turn-id="turn-external"] .turn-user-content');
  const taskFrame = entry('[data-turn-id="turn-task"] .turn-user-content');
  const mailInExternal = entry('[data-turn-id="turn-external"] .mail-card.in, [data-turn-id="turn-external"] .mail-notice.in');
  const mailOnly = entry('[data-turn-id="turn-mail-only"] .mail-card.in, [data-turn-id="turn-mail-only"] .mail-notice.in');
  const mailOnlyFrame = entry('[data-turn-id="turn-mail-only"] .turn-user-content');
  const ext = external && getComputedStyle(external);
  const tsk = task && getComputedStyle(task);
  const rect = (el) => { const r = el.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; };
  return {
    lang: document.documentElement.lang,
    externalText: external?.textContent ?? null,
    externalPlain: !!external?.querySelector('.user-plain-text'),
    externalSystemTriggered: !!external?.classList.contains('system-triggered'),
    externalHasToggle: !!external?.querySelector('.system-entry-toggle'),
    taskSystemTriggered: !!task?.classList.contains('system-triggered'),
    extFrameSystemOnly: !!extFrame?.classList.contains('system-only'),
    extPaint: external ? paint(external) : null,
    taskPaint: task ? paint(task) : null,
    extFont: ext ? [ext.fontSize, ext.fontWeight, ext.lineHeight] : null,
    taskFont: tsk ? [tsk.fontSize, tsk.fontWeight, tsk.lineHeight] : null,
    extColor: ext?.color ?? null,
    taskColor: tsk?.color ?? null,
    extFrameBackground: extFrame ? getComputedStyle(extFrame).backgroundColor : null,
    taskFrameBackground: taskFrame ? getComputedStyle(taskFrame).backgroundColor : null,
    mailInExternalPaint: mailInExternal ? paint(mailInExternal) : null,
    mailOnlyPaint: mailOnly ? paint(mailOnly) : null,
    mailOnlyFrameBackground: mailOnlyFrame ? getComputedStyle(mailOnlyFrame).backgroundColor : null,
    mailCards: document.querySelectorAll('[data-testid="mail-card"]').length,
    externalRect: external ? rect(external) : null,
    frameRect: extFrame ? rect(extFrame) : null,
    viewport: [innerWidth, document.documentElement.clientWidth],
    overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;

async function runLocale(lang) {
  const host = await startHost(lang);
  const browser = await startBrowser(host.url, lang);
  try {
    await waitFor(() => browser.evaluate(`!!document.querySelector('[data-turn-id="turn-external"] .turn-user-entry.external_request')`), "external request bubble missing");
    await waitFor(() => browser.evaluate(`!!document.querySelector('[data-turn-id="turn-task"] .turn-user-entry.task')`), "task bubble missing");
    const shots = [];
    for (const width of [1280, 320]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: width <= 480 });
      for (const theme of ["dark", "light"]) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        await sleep(150);
        const s = await browser.evaluate(bubbleState);
        const where = `${lang} ${width} ${theme}`;
        assert(s.lang?.toLowerCase().startsWith(lang), `${where}: document lang ${s.lang}`);
        assert(s.externalText === TEXTS[lang].feishu, `${where}: text changed ${JSON.stringify(s.externalText)}`);
        assert(s.externalPlain && !s.externalSystemTriggered && !s.externalHasToggle, `${where}: external request rendered as a system notice ${JSON.stringify(s)}`);
        assert(!s.taskSystemTriggered && !s.extFrameSystemOnly, `${where}: frames ${JSON.stringify(s)}`);
        assert(s.extFrameBackground === s.taskFrameBackground && s.extFrameBackground !== "rgba(0, 0, 0, 0)", `${where}: bubble fill differs from a task ${JSON.stringify(s)}`);
        assert(s.extPaint === s.taskPaint && s.extPaint !== "rgba(0, 0, 0, 0)", `${where}: painted background differs ${JSON.stringify(s)}`);
        assert(s.extFont.join("|") === s.taskFont.join("|") && s.extColor === s.taskColor, `${where}: type differs ${JSON.stringify([s.extFont, s.taskFont, s.extColor, s.taskColor])}`);
        // The mail card beside the request keeps its own direction fill, and
        // so does the mail-only frame (whose container is transparent).
        assert(s.mailInExternalPaint && s.mailOnlyPaint && s.mailInExternalPaint === s.mailOnlyPaint, `${where}: mail card fill changed ${JSON.stringify([s.mailInExternalPaint, s.mailOnlyPaint])}`);
        assert(s.mailOnlyFrameBackground === "rgba(0, 0, 0, 0)" && s.mailCards === 2, `${where}: mail-only frame must stay transparent ${JSON.stringify(s)}`);
        assert(!s.overflow && s.externalRect && s.externalRect[0] >= 0 && s.externalRect[0] + s.externalRect[2] <= s.viewport[1] + 1, `${where}: overflow ${JSON.stringify(s)}`);
        assert(s.frameRect[2] <= s.viewport[1], `${where}: frame wider than the viewport ${JSON.stringify(s.frameRect)}`);
        if (theme === "light" || width === 320) shots.push(await browser.shot(`external-request-${lang}-${width}-${theme}`));
      }
    }
    // The scripted host serves assets only: the browser's favicon probe and
    // the About panel's upgrade-status poll are answered 404 and are not
    // page errors.
    const pageErrors = browser.pageErrors.filter((error) => !/favicon\.ico|\/api\/upgrade\/status/.test(error));
    assert(pageErrors.length === 0, `${lang}: page errors ${JSON.stringify(pageErrors)}`);
    console.log(`ok ${lang}: external request bubble == task bubble (fill, paint, type), mail cards unchanged, mail-only frame transparent, no overflow at 1280/320 dark/light`);
    return shots.filter(Boolean);
  } finally {
    await browser.close();
    await host.close();
  }
}

async function main() {
  if (shotsDir) await mkdir(shotsDir, { recursive: true });
  const shots = [...(await runLocale("zh")), ...(await runLocale("en"))];
  console.log(`PASS external-request bubble acceptance (zh/en, 1280/320, dark/light)${shots.length ? `; screenshots: ${shots.join(", ")}` : ""}`);
}
await main();
