// Decision-card acceptance: a runtime approval request that arrives while a
// turn is working must be visible in the default stream layout without the
// user expanding the work panel; Allow locks the card and sends exactly one
// reply; the Host's turn_finished clears it. Runs against the built dist
// through an in-process scripted host (never the development instance).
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

const now = Date.now();
const SESSION = "session-1";
const TURN = "turn-1";
const REQUEST_ID = "req-1";
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null };
const runningAction = {
  event_id: "ev-2", source: "core_topic", created_at_ms: now - 2_000,
  payload: { session_id: SESSION, topic: { name: "core.action", attributes: { event: "start", action_id: "act-1" } }, state: { name: "running" },
    payload: { action: "run_bash", input: { cmd: "cargo test -p timem --locked" }, event: "start", status: "running", action_id: "act-1" } },
};
function makeSnapshot() {
  const turn = {
    turn_id: TURN, state: "working", created_at_ms: now - 20_000,
    user_entries: [{ kind: "task", text: "跑一下测试", created_at_ms: now - 20_000 }],
    events: [
      { event_id: "ev-1", source: "core_topic", created_at_ms: now - 10_000, payload: { session_id: SESSION, topic: { name: "core.model.response", attributes: {} }, state: { name: "waiting_model" }, payload: { turn_id: TURN, attempt: 1, round: 1, free_talk: "先跑测试确认范围。" } } },
      runningAction,
    ],
    final_answer: null, completion: null,
  };
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [{
      session_id: SESSION, display_name: "Decision card", ordinal: 0, group_id: null, state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
      tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }], workers: [worker], active_context_id: "context-1", primary_worker_id: "worker-1",
      attachments: [], roles: [], messages: [], turns: [turn], history_before_cursor: null, history_has_more: false, active_turn_id: TURN, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    }],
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

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0, connections = 0, disconnect;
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
    disconnect = () => socket.destroy();
    const snapshot = makeSnapshot();
    if (++connections === 1) snapshot.server.startup_notices = ["legacy_bash_approval_retired"];
    snapshot.sessions[0].display_name = `Decision card ${connections}`;
    peer.send({ type: "hello", snapshot, event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands, reconnect() { disconnect(); }, connections: () => connections,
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
  const profile = await mkdtemp(join(tmpdir(), "timem-decision-card-"));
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

const cardState = `(() => {
  const cards = [...document.querySelectorAll('.inline-decision')];
  const card = cards[0];
  const rect = card?.getBoundingClientRect();
  const toggle = document.querySelector('.turn-interaction.active .work-collapse-toggle');
  // While the turn works the card is docked above the composer; what follows is the composer column.
  const below = (card?.closest('.pending-interaction-dock') ?? card?.closest('.turn-assistant-frame'))?.nextElementSibling?.getBoundingClientRect();
  return {
    count: cards.length,
    inDock: !!card?.closest('.pending-interaction-dock'),
    visible: !!rect && rect.width > 0 && rect.height > 0,
    left: rect ? Math.round(rect.left) : null, right: rect ? Math.round(rect.right) : null,
    bottom: rect ? Math.round(rect.bottom) : null, belowTop: below ? Math.round(below.top) : null,
    expanded: toggle?.getAttribute('aria-expanded') ?? null,
    text: card?.textContent ?? '',
    busy: card?.getAttribute('aria-busy') ?? null,
    spinner: !!card?.querySelector('.inline-decision-pending'),
    enabled: card ? [...card.querySelectorAll('button')].filter((button) => !button.disabled).length : null,
    overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;
const replies = (host) => host.commands.filter((command) => command.type === "topic_reply");

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    // Default preferences: stream layout with the work panel collapsed while working.
    await waitFor(() => browser.evaluate(`!!document.querySelector('.turn-interaction.active .stream-continuous-process')`), "live stream renders for the working turn");
    assert((await browser.evaluate(cardState)).count === 0, "no decision card before a request arrives");

    const notice = `document.querySelector('.startup-notice[role=status]')`;
    await waitFor(() => browser.evaluate(`${notice}?.textContent.includes('Bash')`), "nonblocking startup notice");
    for (const width of [320, 1280]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 800, deviceScaleFactor: 1, mobile: false });
      assert(await browser.evaluate(`(() => {const el=${notice};return !el.closest('dialog') && el.scrollWidth<=el.clientWidth && el.getBoundingClientRect().right<=innerWidth && !el.contains(document.activeElement)})()`), `notice fits without taking focus ${width}`);
    }
    for (const count of [2, 3]) {
      if (count === 3) await browser.evaluate(`${notice}.querySelector('button').click()`);
      host.reconnect();
      await waitFor(() => host.connections() >= count, "reconnect hello");
      await waitFor(() => browser.evaluate(`[...document.querySelectorAll('.session-name')].some(el => el.textContent === 'Decision card ${count}') && !!document.querySelector('.turn-interaction.active .stream-continuous-process')`), "ready after reconnect");
      assert(await browser.evaluate(`document.querySelectorAll('.startup-notice').length === ${count === 2 ? 1 : 0}`), "reconnect preserves unread or dismissed state");
    }
    assert(!replies(host).length, "migration is not an approval");
    console.log("PASS migration notice: no approval, mobile, unread and dismissed reconnect");

    // 1. A request for the working turn is visible without touching the work toggle.
    host.send({ type: "core_topic", session_id: SESSION, turn_id: TURN, turn_event_id: "tev-1", event: { session_id: SESSION, worker_id: "worker-1", context_id: "context-1", topic: { name: "core.user.approval.request" }, state: { name: "waiting_user" }, payload: { request_id: REQUEST_ID, request: { message: "允许修改当前 Agent 的推理强度吗？" } } } });
    const shown = await waitFor(async () => { const state = await browser.evaluate(cardState); return state.visible && state; }, "decision card visible while the work panel is collapsed");
    assert(shown.count === 1, `exactly one card ${JSON.stringify(shown)}`);
    assert(shown.inDock, `the working turn's request is docked above the composer ${JSON.stringify(shown)}`);
    assert(shown.expanded === "false", `card must not depend on expanding the work panel ${JSON.stringify(shown)}`);
    assert(shown.text.includes("允许修改当前 Agent 的推理强度吗？"), `card shows the request ${shown.text}`);
    assert(shown.busy === "false" && shown.enabled > 0, `card is actionable ${JSON.stringify(shown)}`);

    // 2. Allow locks the card and sends one reply; repeated clicks send nothing more.
    await browser.evaluate(`document.querySelector('.inline-decision .decision-actions .primary').click()`);
    const sent = await waitFor(() => replies(host).length === 1 && replies(host)[0], "one topic_reply after Allow");
    assert(sent.decision === "accept" && sent.request_id === REQUEST_ID && sent.topic_name === "core.user.approval.request", `reply payload ${JSON.stringify(sent)}`);
    const locked = await waitFor(async () => { const state = await browser.evaluate(cardState); return state.busy === "true" && state; }, "card locked after Allow");
    assert(locked.enabled === 0 && locked.spinner && locked.count === 1, `pending card disables every action and shows a spinner ${JSON.stringify(locked)}`);
    await browser.evaluate(`for (const button of document.querySelectorAll('.inline-decision button')) button.dispatchEvent(new MouseEvent('click', { bubbles: true }))`);
    await sleep(300);
    assert(replies(host).length === 1, `no duplicate reply ${JSON.stringify(replies(host))}`);

    // 3. Expanding or collapsing the work panel never hides or duplicates the card.
    for (const expected of ["true", "false"]) {
      await browser.evaluate(`document.querySelector('.turn-interaction.active .work-collapse-toggle').click()`);
      const state = await waitFor(async () => { const current = await browser.evaluate(cardState); return current.expanded === expected && current; }, `work toggle aria-expanded=${expected}`);
      assert(state.count === 1 && state.visible, `card stays single and visible ${JSON.stringify(state)}`);
    }

    // 4. Geometry: dark/light at 1280/390, card inside the column, no overlap with what follows.
    for (const width of [1280, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      for (const theme of ["dark", "light"]) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        const geometry = await browser.evaluate(cardState);
        assert(geometry.visible && !geometry.overflow && geometry.left >= 0 && geometry.right <= width + 1 && geometry.bottom <= geometry.belowTop,
          `card geometry ${width} ${theme} ${JSON.stringify(geometry)}`);
      }
    }
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    await browser.evaluate(`document.documentElement.dataset.theme="dark"`);

    // Endpoint writes use the compact card but still reply through approval.
    const endpointTopic = (name, payload, id) => host.send({ type: "core_topic", session_id: SESSION, turn_id: TURN, turn_event_id: id, event: { session_id: SESSION, worker_id: "worker-1", context_id: "context-1", topic: { name }, state: { name: "waiting_user" }, payload } });
    const topic = "core.user.endpoint.request";
    const id = "endpoint-1";
    endpointTopic(topic, { request_id: id, kind: "endpoint_write", request: { message: "reasoning: high → xhigh" } }, "tev-endpoint");
    const endpoint = `document.querySelector('.endpoint-write-decision')`;
    await waitFor(() => browser.evaluate(`!!${endpoint}`), "endpoint write card rendered");
    for (const width of [1280, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      for (const theme of ["dark", "light"]) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        const card = await browser.evaluate(`(() => { const card = ${endpoint}; const rect = card.getBoundingClientRect(); return { width: rect.width, right: rect.right, buttons: card.querySelectorAll('button').length, text: card.textContent, overflow: card.scrollWidth > card.clientWidth }; })()`);
        assert(card.width > 0 && card.width <= 360 && card.right <= width + 1 && !card.overflow && card.buttons === 2 && card.text.includes("high → xhigh"), `compact endpoint decision ${width}/${theme}: ${JSON.stringify(card)}`);
      }
    }
    assert((await browser.evaluate(cardState)).count === 1, "ordinary approval keeps its existing card");
    await browser.evaluate(`${endpoint}.querySelector('.primary').click()`);
    const approval = await waitFor(() => replies(host).find((reply) => reply.request_id === id), "endpoint approval reply");
    assert(approval.topic_name === topic && approval.decision === "accept" && Object.keys(approval.payload).length === 0, `endpoint approval semantics: ${JSON.stringify(approval)}`);
    await waitFor(() => browser.evaluate(`${endpoint}.getAttribute('aria-busy') === 'true' && [...${endpoint}.querySelectorAll('button')].every(button => button.disabled)`), "endpoint approval locks until resolved");
    endpointTopic("core.user.endpoint.resolved", { request_id: id }, "tev-endpoint-resolved");
    await waitFor(() => browser.evaluate(`!${endpoint}`), "Host clears endpoint approval");

    // MCP and Skill changes share this topic. Never describe them as model endpoint writes.
    for (const [request_id, message] of [["change-mcp", "MCP: demo → on"], ["change-skill", "Skill: notes → off"]]) {
      endpointTopic(topic, { request_id, kind: "endpoint_write", request: { message } }, `tev-${request_id}`);
      await waitFor(() => browser.evaluate(`!!${endpoint}`), "settings card rendered");
      assert(await browser.evaluate(`(() => {
        const card = ${endpoint};
        const heading = card.querySelector('h2').textContent;
        const detail = card.querySelector('pre');
        const actions = [...card.querySelectorAll('button')];
        return ['确认配置变更','Confirm settings change'].includes(heading) && card.getAttribute('aria-label') === heading
          && detail.textContent === ${JSON.stringify(message)} && detail.id && actions.length === 2
          && actions.every(b => b.getAttribute('aria-describedby') === detail.id && b.getAttribute('aria-label') === b.textContent);
      })()`), `settings title and accessible change for ${request_id}`);
      await browser.evaluate(`${endpoint}.querySelector('.secondary').click()`);
      const rejection = await waitFor(() => replies(host).find(r => r.request_id === request_id), 'settings rejection');
      assert(rejection.decision === 'decline' && rejection.topic_name === topic, 'one scoped rejection');
      endpointTopic('core.user.endpoint.resolved', { request_id }, `resolved-${request_id}`);
      await waitFor(() => browser.evaluate(`!${endpoint}`), 'settings card removed');
    }
    console.log('PASS settings confirmation: MCP/Skill title, details and scoped denial');

    // 5. The Host finishing the turn clears the card.
    host.send({ type: "turn_finished", session_id: SESSION, turn_id: TURN, outcome: { completion: {}, text: "" } });
    await waitFor(async () => (await browser.evaluate(cardState)).count === 0, "card removed on turn_finished");
    assert(replies(host).length === 4, "turn_finished sends no reply");
    console.log("PASS decision-card acceptance: visible while work panel collapsed, Allow locks card + one reply, no duplicate on expand/collapse, dark/light 1280/390 geometry, cleared by turn_finished");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
