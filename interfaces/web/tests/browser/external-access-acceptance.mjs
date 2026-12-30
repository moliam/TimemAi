// External-access acceptance: the Agent menu opens a settings panel (no prompt is
// sent), the panel reads GET /api/external-access/:id, edits a draft, and PUTs the
// whole settings with the previous values and mem_epoch. Runs against the built
// dist through an in-process scripted host (never the development instance).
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
const dist = resolve(process.env.TIMEM_WEB_DIST || join(root, "dist"));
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
const SESSION_2 = "session-2";
const worker = { worker_id: "worker-1", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null };
const worker2 = { ...worker, worker_id: "worker-2", context_id: "context-2" };

function session(sessionId, name, sessionWorker) {
  return {
    session_id: sessionId, display_name: name, ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
    tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: sessionWorker.context_id, current_dir: "/work", worker_ids: [sessionWorker.worker_id] }], workers: [sessionWorker], active_context_id: sessionWorker.context_id, primary_worker_id: sessionWorker.worker_id,
    attachments: [], roles: [], messages: [], turns: [], history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
    message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
  };
}
function makeSnapshot(supportsExternalAccess) {
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, supports_external_access: supportsExternalAccess, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [session(SESSION, "External access", worker), {
      // The General API alone (no Feishu binding): the code glyph, not a globe.
      ...session(SESSION_2, "Other Agent", worker2), accepts_external_input: supportsExternalAccess,
      external_input: { general_api: supportsExternalAccess, feishu: { listening: 0, total: 0 } },
    }],
    role_library: { roles: [], groups: [] }, session_groups: [],
  };
}

// Host-side settings per session; the PUT applies them like the real Host.
const profiles = [
  { name: "team-a", app_id: "cli_aaaa", user_name: "Alice", ready: true },
  { name: "team-b", app_id: "cli_shared", user_name: "Bob", ready: true },
  { name: "team-e", app_id: "cli_shared", user_name: "Eve", ready: true },
  { name: "team-c", app_id: "cli_cccc", ready: false },
];
// The mock Host keeps the complete list, like the real one.
function projectionFor(settings, state, extra = {}) {
  // team-a always listens once selected; team-b only after the Host managed to start it.
  const binding = (profile) => ({ profile, app_id: profiles.find((p) => p.name === profile)?.app_id ?? null,
    running: profile === "team-a" || (profile === "team-b" && state.teamBStarts === true), error: null });
  const list = settings.feishu_profiles.map(binding);
  return { api_available: false, general_enabled: settings.general_enabled, feishu_profile: list[0]?.profile ?? null,
    feishu_running: list.some((b) => b.running), feishu_error: null, feishu_bindings: list, profiles, mem_epoch: 7,
    ...(settings.general_enabled === true ? { api_path: "/api/agent/v1", agent_id: SESSION, auth_mode: state.authMode ?? "loopback", scoped: true } : {}), ...extra };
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

async function readBody(request) {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}

async function startHost({ extraSessions = [], groups = [], recovery = [], supportsExternalAccess = true, settings = { general_enabled: null, feishu_profiles: [] } } = {}) {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  const state = { recoveryStarts: [], claims: 0, settings, puts: [], gets: 0, nextConflict: false, memEpoch: 7, teamBStarts: false, probes: [], probeOutcomes: [], claimItems: null, connectRunning: true };
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const json = (response, status, body) => { response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); response.end(JSON.stringify(body)); };
  const external = /^\/api\/external-access\/([^/]+)$/;
  const probeRoute = /^\/api\/external-access\/([^/]+)\/feishu\/probe$/;
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      if (pathname.startsWith("/api/external-access") && ["POST", "PUT"].includes(request.method)) {
        const origin = `http://${request.headers.host}`;
        if (request.headers.origin !== origin || request.headers.referer !== origin + "/") {
          return json(response, 403, { error: "unexpected_request_origin" });
        }
      }
      if (pathname === "/api/external-access-recovery" && request.method === "POST") {
        const body = JSON.parse(await readBody(request));
        if (!body.session_id) {
          state.claims++;
          state.lastPurpose = body.purpose;
          if (state.failClaim) return json(response, 503, { error: "private-claim-detail" });
          const items = body.purpose === "auto" ? recovery.filter(row => row.feishu && !row.manualOnly) : (state.claimItems ?? recovery);
          return json(response, 200, { mem_epoch: 7, ticket: "startup", limit: 16, items });
        }
        state.recoveryStarts.push(body);
        if (body.session_id === "slow") await new Promise(resolve => { state.release = resolve; });
        if (body.session_id === "unknown") return json(response, 200, {});
        if (body.session_id === "a") return json(response, 503, { error: "feishu_profile_mismatch" });
        if (body.profile !== undefined && typeof body.profile !== "string") return json(response, 400, { error: "recovery_request_invalid" });
        // The explicit connect is the only path that starts a listener; the Host reports whether it actually runs.
        // The projection follows the connect outcome: a listener that started stays running in later GETs.
        if (body.profile !== undefined) state.teamBStarts = state.connectRunning;
        return json(response, 200, { feishu_running: state.connectRunning });
      }
      const probeMatch = probeRoute.exec(pathname);
      if (probeMatch && probeMatch[1] === SESSION && request.method === "POST") {
        const body = JSON.parse(await readBody(request));
        state.probes.push(body.app_id);
        const outcome = state.probeOutcomes.pop() ?? { status: "ready", profile: { name: "team-a", app_id: body.app_id, ready: true } };
        if (outcome.status === "ready" && !profiles.some((profile) => profile.app_id === body.app_id)) {
          // A brand-new bot: the Host would have it after the user adds it locally; emulate by adding.
          profiles.push({ name: outcome.profile.name, app_id: body.app_id, user_name: "New", ready: true });
        }
        return json(response, outcome.http ?? 200, outcome.http ? { error: outcome.reason } : outcome);
      }
      const match = external.exec(pathname);
      if (match && match[1] === SESSION) {
        if (request.method === "GET") { state.gets += 1; return json(response, 200, projectionFor(state.settings, state)); }
        if (request.method === "POST" && state.authMode === "webui_token") return json(response, 200, { token: "mock_copy_token", advertised_origin: "advertisedOrigin" in state ? state.advertisedOrigin : "https://agent.example.test" });
        if (request.method === "PUT") {
          const body = JSON.parse(await readBody(request));
          state.puts.push(body);
          if (state.nextConflict) {
            state.nextConflict = false;
            state.settings = { general_enabled: false, feishu_profiles: [] };
            return json(response, 409, { error: "external_access_stale" });
          }
          if (body.mem_epoch !== state.memEpoch) return json(response, 409, { error: "mem_epoch_mismatch" });
          // Like the real Host: a legacy single-field PUT against a multi-binding Agent is refused.
          if (body.feishu_profiles === undefined && state.settings.feishu_profiles.length > 1) return json(response, 422, { error: "feishu_bindings_invalid" });
          state.settings = { general_enabled: body.general_enabled, feishu_profiles: body.feishu_profiles ?? (body.feishu_profile ? [body.feishu_profile] : []) };
          return json(response, 200, projectionFor(state.settings, state));
        }
      }
      if (match) return json(response, 404, { error: "session_not_found" });
      const file = resolve(dist, pathname === "/" || pathname === "/settings-test" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(dist + "/"), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "referrer-policy": "no-referrer", "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch { response.writeHead(404); response.end("not found"); }
  });
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => commands.push(command));
    peers.add(peer);
    state.disconnect = () => socket.destroy();
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    const snapshot = makeSnapshot(supportsExternalAccess);
    snapshot.sessions.push(...extraSessions);
    snapshot.session_groups = groups;
    peer.send({ type: "hello", snapshot, event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands, state,
    update(event) {
      const frame = { type: "semantic_event", event_seq: ++eventSeq, event };
      for (const peer of peers) peer.send(frame);
    },
    externalInput(id, enabled, feishu = { listening: 0, total: 0 }) {
      const event = { type: "session_external_input_changed", session_id: id, accepts_external_input: enabled || feishu.listening > 0, external_input: { general_api: enabled, feishu } };
      const frame = { type: "semantic_event", event_seq: ++eventSeq, event };
      for (const peer of peers) peer.send(frame);
    },
    working(id, on) {
      const base = makeSnapshot(true).sessions.find((item) => item.session_id === id);
      const event = { type: "session_updated", session: { ...base, state: on ? "working" : "ready" } };
      const frame = { type: "semantic_event", event_seq: ++eventSeq, event };
      for (const peer of peers) peer.send(frame);
    },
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
  const profile = await mkdtemp(join(tmpdir(), "timem-external-access-"));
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

const rowFor = (name) => `Array.from(document.querySelectorAll('[data-session-id] .session-name')).find((el) => el.textContent === ${JSON.stringify(name)})?.closest('[data-session-id]')`;
const panelState = `(() => {
  const dialog = document.querySelector('dialog.external-access');
  if (!dialog) return null;
  const rect = dialog.getBoundingClientRect();
  return {
    open: dialog.open, text: dialog.textContent,
    tab: dialog.querySelector('[role="tab"][aria-selected="true"]')?.textContent ?? null,
    tabs: [...dialog.querySelectorAll('[role="tab"]')].map((tab) => tab.textContent),
    general: [...dialog.querySelectorAll('input[name="external-access-general"]')].map((input) => ({ value: input.value, checked: input.checked, disabled: input.disabled })),
    feishu: [...dialog.querySelectorAll('input[name="external-access-feishu"]')].map((input) => ({ value: input.value, checked: input.checked, disabled: input.disabled, saved: input.closest(".external-access-binding") !== null })),
    // Binding status is read structurally (dot class + connect button), never
    // by localized text: the status line embeds the connect button, so its
    // textContent carries the button label too.
    bindingStates: [...dialog.querySelectorAll(".external-access-binding")].map((row) => { const state = row.querySelector(".external-access-binding-state"); const connect = row.querySelector("button.external-access-connect"); return { profile: row.querySelector("input")?.value, listening: !!state?.querySelector(".external-access-dot.listening"), saved: !!state?.querySelector(".external-access-dot.saved"), removed: !!state?.querySelector(".muted"), warning: !!state?.querySelector(".external-access-warning"), connect: !connect ? "absent" : connect.disabled ? "disabled" : "enabled", text: state?.textContent ?? "" }; }),
    appId: dialog.querySelector('.external-access-appid input')?.value ?? null,
    appIdResult: dialog.querySelector('.external-access-appid [role="status"]')?.textContent ?? null,
    candidates: [...dialog.querySelectorAll('.external-access-option.candidate .external-access-profile-name')].map((node) => node.textContent),
    showsUserName: /Alice|Bob/.test(dialog.querySelector('.external-access-panel')?.textContent ?? ''),
    save: (() => { const button = dialog.querySelector('.external-access-actions .primary'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    alert: dialog.querySelector('[role="alert"]')?.textContent ?? null,
    notice: dialog.querySelector('.external-access-notice')?.textContent ?? null,
    confirm: dialog.querySelector('.external-access-confirm')?.textContent ?? null,
    status: [...dialog.querySelectorAll('.external-access-status')].map((node) => ({ listening: !!node.querySelector(".external-access-dot.listening"), saved: !!node.querySelector(".external-access-dot.saved"), text: node.textContent })),
    localBots: dialog.querySelector('.external-access-feishu-section')?.textContent ?? null,
    askButton: (() => { const button = dialog.querySelector('.external-access-ask-button'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    probeButton: (() => { const button = dialog.querySelector('.external-access-probe'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    visible: rect.width > 0 && rect.height > 0, left: Math.round(rect.left), right: Math.round(rect.right),
    overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;
const menuState = `(() => { const menu = document.querySelector('.session-actions-menu'); return menu ? [...menu.querySelectorAll('button')].map((button) => button.textContent.trim()) : null; })()`;

async function openPanel(browser, host) {
  await browser.evaluate(`(${rowFor("External access")}).querySelector('.session-more-button').click()`);
  await waitFor(async () => (await browser.evaluate(menuState))?.includes("接受外部请求"), "menu shows 接受外部请求");
  const before = host.commands.length;
  await browser.evaluate(`(${rowFor("External access")}).querySelector('.session-external-access-action').click()`);
  await waitFor(async () => { const state = await browser.evaluate(panelState); return state?.open && state.general.length === 3 && state; }, "panel opened with the general tab loaded");
  return before;
}
const promptCommands = (host, from) => host.commands.slice(from).filter((command) => ["turn", "prompt", "submit", "send_text", "user_input"].includes(command.type) || (typeof command.text === "string" && command.text));

async function checkRecoveryNames() {
  const member = (id, group_id, name = "同名") => ({ ...session(id, name, { ...worker, worker_id: `worker-${id}`, context_id: `ctx-${id}` }), group_id });
  const groups = [{ id: "east", name: "东组" }, { id: "west", name: "西组" }];
  const extraSessions = [member("a1", "east"), member("a2", "west"), member("solo", null)];
  const recovery = [...extraSessions, { session_id: SESSION }].map(({ session_id }) => ({
    session_id, display_name: "Old claim", profile: "team-b", general: false, feishu: true,
  }));
  const host = await startHost({ groups, extraSessions, recovery, settings: { general_enabled: false, feishu_profiles: ["team-b"] } });
  const browser = await startBrowser(host.url);
  const dialog = ".external-access-recovery-dialog[open]";
  const row = id => `${dialog} [data-session-id="${id}"]`;
  const click = selector => browser.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  const check = async (id, expected, selected) => {
    await waitFor(() => browser.evaluate(`(() => {
      const row = document.querySelector('${row(id)}'), label = row?.querySelector('.external-access-recovery-name');
      return label?.firstChild?.textContent === ${JSON.stringify(expected)} && label.title === ${JSON.stringify(expected + " · team-b")}
        && row.querySelector('input').checked === ${selected} && row.dataset.profile === 'team-b';
    })()`), `${id} live identity and selection: ${expected}`);
    const { result } = await browser.call("Runtime.evaluate", { expression: `document.querySelector('${row(id)} input')` });
    const { nodes } = await browser.call("Accessibility.getPartialAXTree", { objectId: result.objectId, fetchRelatives: false });
    const name = nodes[0]?.name?.value;
    assert(name?.startsWith(expected) && name.includes("team-b") && !name.includes("Old claim"), `checkbox accessible name: ${name}`);
  };
  try {
    await check("a1", "东组 · 同名", false);
    await check("a2", "西组 · 同名", false);
    await check("solo", "同名", false);
    await click(`${row("a1")} input`);
    const long = "North".repeat(12);
    host.update({ type: "session_groups_updated", groups: [{ ...groups[0], name: long }, groups[1]] });
    await check("a1", `${long} · 同名`, true);
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 320, height: 560, deviceScaleFactor: 1, mobile: false });
    assert(await browser.evaluate(`['${dialog}', '${row("a1")}', '${row("a1")} .external-access-recovery-name'].every(s => { const el=document.querySelector(s); return el.clientWidth > 0 && el.scrollWidth <= el.clientWidth + 1; })`), "long team wraps at 320px");
    await browser.call("Emulation.clearDeviceMetricsOverride");
    host.update({ type: "session_updated", session: member("a1", "west", "改名") });
    await check("a1", "西组 · 改名", true);
    assert(host.state.claims === 1 && !host.state.recoveryStarts.length, "automatic label changes do not claim or start");
    await click(`${dialog} .icon-button`);
    await openPanel(browser, host);
    await click('dialog.external-access [role="tab"]:nth-child(2)');
    const connect = 'dialog.external-access button.external-access-connect[aria-label$=" team-b"]';
    await waitFor(() => browser.evaluate(`!!document.querySelector('${connect}')`), "saved profile");
    await click(connect);
    await check(SESSION, "External access", true);
    await check("a1", "西组 · 改名", false);
    await click(`${row("a1")} input`);
    host.update({ type: "session_updated", session: member("a1", null, "独立") });
    await check("a1", "独立", true);
    host.update({ type: "session_groups_updated", groups: [groups[0], { ...groups[1], name: "新西组" }] });
    await check("a2", "新西组 · 同名", false);
    assert(host.state.claims === 2 && !host.state.recoveryStarts.length, "manual label changes do not claim or start");
    await click(`${dialog} .icon-button`);
    await click(connect);
    await check("a1", "独立", false);
    await check("a2", "新西组 · 同名", false);
    assert(host.state.claims === 3 && !host.state.recoveryStarts.length, "only explicit reopen claims again");
    console.log("PASS live recovery identities: auto/manual, same names, rename, move, independent, reopen, AX, 320px; 3 claims, 0 starts");
  } finally { await browser.close(); await host.close(); }
}

async function main() {
  await checkRecoveryNames();
  // Script the Host's two projections. Rust tests exercise how these are derived.
  const silent = [
    { session_id: "api", display_name: "API only", general: true, feishu: false },
    { session_id: "healthy", display_name: "Healthy", general: true, feishu: false },
    { session_id: "saved", display_name: "Never connected", profile: "team-b", feishu: true, manualOnly: true },
    { session_id: "removed", display_name: "Stopped", general: true, feishu: false },
  ];
  for (const scenario of [...silent.map(row => [row]), [...silent, { session_id: "lost", display_name: "Lost", profile: "team-a", feishu: true }]]) {
    const mixed = scenario.length > 1;
    const host = await startHost({ recovery: scenario });
    const browser = await startBrowser(host.url);
    try {
      const dialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
      for (const phase of ["initial", "reload", "reconnect"]) {
        const count = host.state.claims;
        if (phase === "reload") await browser.evaluate("location.reload()");
        if (phase === "reconnect") host.state.disconnect();
        await waitFor(() => host.state.claims > (phase === "initial" ? 0 : count), `${phase} fresh claim`);
        assert(host.state.lastPurpose === "auto", `${phase} requests the Host's automatic list`);
        await waitFor(() => browser.evaluate(`performance.getEntriesByType('resource').filter(e => e.name.includes('/api/external-access-recovery')).length >= ${phase === "reconnect" ? 2 : 1}`), `${phase} received claim`);
        await browser.evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))`);
        if (mixed) {
          await waitFor(() => browser.evaluate(`!!${dialog}`), `${phase} lost binding`);
          assert(await browser.evaluate(`${dialog}.querySelectorAll('.external-access-recovery-row').length === 1 && !!${dialog}.querySelector('[data-profile="team-a"] input:not(:checked)')`), "only the lost binding, opt-in");
          await browser.evaluate(`${dialog}.querySelector('button.secondary').click()`);
          await waitFor(() => browser.evaluate(`!${dialog}`), "closed before next connection");
        } else assert(await browser.evaluate(`!${dialog}`), `${phase} silent ${scenario[0].session_id}`);
        assert(!host.state.recoveryStarts.length, "no automatic start");
      }
      if (mixed) {
        host.state.failClaim = true;
        await browser.evaluate(`window.claimWarnings = []; console.warn = (...args) => window.claimWarnings.push(args)`);
        host.state.disconnect();
        await waitFor(() => browser.evaluate(`window.claimWarnings.some(([msg]) => /external access recovery/i.test(msg))`), "failed auto claim warns");
        assert(await browser.evaluate(`!${dialog} && !JSON.stringify(window.claimWarnings).includes('private-claim-detail')`), "no dialog or private diagnostics on failed auto claim");
        assert(!host.state.recoveryStarts.length, "no start on failed auto claim");
      }
      console.log("PASS initial/reload/WS reconnect", mixed ? "mixed" : scenario[0].session_id);
    } finally { await browser.close(); await host.close(); }
  }
  {
    const recovery = ["unknown", "slow", "never"].map(session_id => ({ session_id, display_name: session_id, profile: "team-a", general: false, feishu: true }));
    const host = await startHost({ recovery });
    const browser = await startBrowser(host.url);
    const dialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
    try {
      await waitFor(() => browser.evaluate(`!!${dialog}`), "slow recovery");
      await browser.evaluate(`${dialog}.querySelectorAll('input').forEach(b => b.click())`);
      await browser.evaluate(`${dialog}.querySelector('.primary').click()`);
      await waitFor(() => host.state.release && browser.evaluate(`!!${dialog}.querySelector('[data-result=unknown]')`), "unconfirmed result remains unknown");
      await browser.evaluate(`${dialog}.querySelector('.secondary').click()`);
      await waitFor(() => browser.evaluate(`!${dialog}`), "can leave during a slow request");
      host.state.release();
      await browser.evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))`);
      assert(host.state.recoveryStarts.map(b => b.session_id).join() === "unknown,slow", "no retry or later submissions after stop");
    } finally { host.state.release?.(); await browser.close(); await host.close(); }
  }
  {
    const recovery = Array.from({ length: 17 }, (_, i) => ({ session_id: `id-${i}`, display_name: `Agent ${i}`, profile: "team-a", general: false, feishu: true }));
    const host = await startHost({ recovery });
    const browser = await startBrowser(host.url);
    const dialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
    try {
      await waitFor(() => browser.evaluate(`!!${dialog}`), "recovery selection limit");
      await browser.evaluate(`${dialog}.querySelectorAll('input').forEach(b => b.click())`);
      await waitFor(() => browser.evaluate(`${dialog}.querySelector('.primary').disabled && !!${dialog}.querySelector('[role=alert]')`), "17 selections exceed Host limit");
      await browser.evaluate(`${dialog}.querySelector('input').click()`);
      await waitFor(() => browser.evaluate(`!${dialog}.querySelector('.primary').disabled && !${dialog}.querySelector('[role=alert]')`), "16 selections allowed");
      assert(!host.state.recoveryStarts.length, "changing the selection never starts listeners");
    } finally { await browser.close(); await host.close(); }
  }
  {
    const prefix = "regional-team-".repeat(5);
    const recovery = ["a", "b"].map(suffix => ({ session_id: "shared", display_name: "Agent", profile: prefix + suffix, general: true, feishu: true }));
    const host = await startHost({ recovery });
    const browser = await startBrowser(host.url);
    const dialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
    try {
      await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
      await waitFor(() => browser.evaluate(`${dialog}?.querySelectorAll('[data-session-id="shared"]').length === 2`), "one row per bot on the same Agent");
      assert(await browser.evaluate(`(() => {
        const rows = [...${dialog}.querySelectorAll('[data-session-id="shared"]')];
        return rows.every(row => {
          const label = row.querySelector('.external-access-recovery-profile');
          // The line names its field and carries the whole profile; it wraps
          // rather than clipping, and nothing overflows the row.
          return label.textContent === '配置名：' + row.dataset.profile && label.clientWidth > 0 && label.scrollWidth <= label.clientWidth + 1
            && row.scrollWidth <= row.clientWidth + 1;
        });
      })()`), "long profile suffixes remain readable on mobile");
      await browser.evaluate(`${dialog}.querySelector('[data-profile="${prefix}b"] input').click()`);
      await browser.evaluate(`${dialog}.querySelector('button.primary').click()`);
      await waitFor(() => browser.evaluate(`!!${dialog}?.querySelector('[data-profile="${prefix}b"][data-result="restored"]') && !!${dialog}?.querySelector('[data-profile="${prefix}a"][data-result="skipped"]')`), "independent recovery results");
      assert(host.state.recoveryStarts.length === 1 && host.state.recoveryStarts[0].session_id === "shared" && host.state.recoveryStarts[0].profile === prefix + "b", "only selected binding starts");
    } finally { await browser.close(); await host.close(); }
  }
  // Profile and App ID are one fact when they are the same non-empty text:
  // shown once, never as two identical lines. Different values keep both
  // lines and a single value stays a single line. Both entries share the
  // dialog: the automatic prompt (mount) and the panel's manual Connect.
  {
    const idRows = [
      { key: "same", profile: "cli_same", app_id: "cli_same" },
      { key: "diff", profile: "team-diff", app_id: "cli_diff" },
      { key: "profile-only", profile: "team-only", app_id: undefined },
      { key: "app-only", profile: null, app_id: "cli_only" },
      // Empty strings count as absent: nothing extra is rendered for them.
      { key: "empty", profile: "", app_id: "" },
      // A long synthetic App ID must stay readable on a narrow screen.
      { key: "long", profile: "team-long", app_id: `cli_${"x".repeat(96)}` },
    ];
    const rows = idRows.map(row => ({ session_id: row.key, display_name: `Agent ${row.key}`, profile: row.profile, app_id: row.app_id, general: false, feishu: true }));
    const lines = (dialog, key) => `[...${dialog}.querySelector('[data-session-id="${key}"] .external-access-recovery-name').children].filter((el) => el.tagName === 'SMALL' && el.classList.contains('external-access-recovery-profile')).map((el) => el.textContent)`;
    // Each line names its field; the same profile and App ID share one line.
    const labelled = (t) => ({
      same: [t("Profile / App ID: {v}", "cli_same")],
      diff: [t("Profile: {v}", "team-diff"), t("App ID: {v}", "cli_diff")],
      "profile-only": [t("Profile: {v}", "team-only")],
      "app-only": [t("App ID: {v}", "cli_only")],
      empty: [],
      long: [t("Profile: {v}", "team-long"), t("App ID: {v}", `cli_${"x".repeat(96)}`)],
    });
    const zh = (template, value) => template.replace("Profile / App ID: {v}", "配置名 / App ID：{v}").replace("Profile: {v}", "配置名：{v}").replace("App ID: {v}", "App ID：{v}").replace("{v}", value);
    const en = (template, value) => template.replace("{v}", value);
    const checkRows = async (browser, dialog, label, render) => {
      for (const [key, templates] of Object.entries(labelled(render))) {
        const actual = await browser.evaluate(lines(dialog, key));
        assert(JSON.stringify(actual) === JSON.stringify(templates), `${label}: ${key} lines ${JSON.stringify(actual)} != ${JSON.stringify(templates)}`);
      }
    };
    // A long value wraps inside its line on a narrow screen: no horizontal
    // overflow and the full text stays reachable.
    const checkWraps = async (browser, dialog, key) => {
      const geometry = await browser.evaluate(`(() => {
        const line = ${dialog}.querySelector('[data-session-id="${key}"] .external-access-recovery-profile');
        if (!line) return { missing: true, rows: [...${dialog}.querySelectorAll('.external-access-recovery-row')].map((row) => row.dataset.sessionId), text: ${dialog}.querySelector('[data-session-id="${key}"]')?.textContent };
        return { overflow: line.scrollWidth - line.clientWidth, wraps: getComputedStyle(line).whiteSpace, right: line.getBoundingClientRect().right, viewport: innerWidth };
      })()`);
      assert(geometry.overflow <= 1 && geometry.wraps === "normal" && geometry.right <= geometry.viewport + 1, `${key} long identity must wrap on a narrow screen: ${JSON.stringify(geometry)}`);
    };
    // Automatic prompt: every synthetic row is offered on mount.
    {
      const host = await startHost({ recovery: rows });
      const browser = await startBrowser(host.url);
      const dialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
      const locale = (next) => browser.evaluate(`(() => { const key = 'timem-web-locale-v1'; localStorage.setItem(key, '${next}'); window.dispatchEvent(new StorageEvent('storage', { key, oldValue: '${next === "en" ? "zh" : "en"}', newValue: '${next}' })); })()`);
      try {
        await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
        await waitFor(() => browser.evaluate(`${dialog}?.querySelectorAll('.external-access-recovery-row').length === ${rows.length}`), "identity rows on the automatic prompt");
        await checkRows(browser, dialog, "automatic zh", zh);
        await locale("en");
        await waitFor(() => browser.evaluate(`${dialog}.querySelector('[data-session-id="same"] .external-access-recovery-profile')?.textContent === 'Profile / App ID: cli_same'`), "identity labels follow the locale");
        await checkRows(browser, dialog, "automatic en", en);
        await checkWraps(browser, dialog, "long");
        await locale("zh");
        await waitFor(() => browser.evaluate(`${dialog}.querySelector('[data-session-id="same"] .external-access-recovery-profile')?.textContent === '配置名 / App ID：cli_same'`), "identity labels return to Chinese");
        await browser.call("Emulation.clearDeviceMetricsOverride", {});
        // Nothing was started by looking; closing sends nothing.
        await browser.evaluate(`${dialog}.querySelector('button.secondary').click()`);
        await waitFor(() => browser.evaluate(`!${dialog}`), "closed");
        assert(!host.state.recoveryStarts.length, "inspecting identity lines starts nothing");
      } finally { await browser.close(); await host.close(); }
    }
    // Manual Connect: the panel's request opens the same dialog with the
    // Host's manual list, and the submit payload still names the row.
    {
      const host = await startHost({ settings: { general_enabled: false, feishu_profiles: ["team-diff"] } });
      host.state.claimItems = rows;
      const browser = await startBrowser(host.url);
      const recoveryDialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
      try {
        // The sidebar may still be restoring on a fresh page: wait for the row.
        await waitFor(() => browser.evaluate(`!!(${rowFor("External access")})`), "session list rendered");
        await openPanel(browser, host);
        await browser.evaluate(`document.querySelector('dialog.external-access [role="tab"]:nth-child(2)').click()`);
        await waitFor(async () => (await browser.evaluate(panelState))?.bindingStates.length === 1, "saved binding row");
        await browser.evaluate(`document.querySelector('dialog.external-access button.external-access-connect[aria-label$=" team-diff"]').click()`);
        await waitFor(() => browser.evaluate(`${recoveryDialog}?.querySelectorAll('.external-access-recovery-row').length === ${rows.length}`), "identity rows on the manual list");
        assert(host.state.lastPurpose === "manual", "the panel asks for the manual list");
        await checkRows(browser, recoveryDialog, "manual", zh);
        // The dedup is display only: the row still identifies the binding.
        assert(await browser.evaluate(`${recoveryDialog}.querySelector('[data-session-id="same"]').dataset.profile === 'cli_same'`), "data-profile keeps the profile");
        const before = host.state.recoveryStarts.length;
        await browser.evaluate(`${recoveryDialog}.querySelector('[data-session-id="same"] input').click()`);
        await browser.evaluate(`${recoveryDialog}.querySelector('.decision-actions .primary').click()`);
        await waitFor(() => host.state.recoveryStarts.length === before + 1, "one start request");
        const sent = host.state.recoveryStarts[before];
        assert(sent.session_id === "same" && sent.profile === "cli_same" && sent.mem_epoch === 7 && typeof sent.ticket === "string", `submit payload unchanged: ${JSON.stringify(sent)}`);
        await waitFor(() => browser.evaluate(`${recoveryDialog}.querySelector('[data-session-id="same"]')?.dataset.result === "restored"`), "the row reports restored");
      } finally { await browser.close(); await host.close(); }
    }
  }
  for (const skip of [true, false]) {
    const recovery = ["a", "b", "c", "d"].map(id => ({ session_id: id, display_name: `Agent ${id}`, profile: id === "d" ? null : "team-a", general: id === "d" || id === "a", feishu: id !== "d" }));
    const host = await startHost({ recovery });
    const browser = await startBrowser(host.url);
    try {
      const dialog = `document.querySelector('.external-access-recovery-dialog')`;
      await waitFor(() => browser.evaluate(`!!${dialog}`), "startup recovery dialog");
      assert(await browser.evaluate(`(() => {
        const boxes = [...${dialog}.querySelectorAll('input[type=checkbox]')];
        return boxes.filter(b => !b.disabled).length === 3 && boxes.every(b => !b.checked)
          && !${dialog}.textContent.includes('Agent d');
      })()`), "only saved Feishu bindings selectable, all opt-in");
      if (!skip) {
        await browser.evaluate(`(() => {
          const boxes = ${dialog}.querySelectorAll('input[type=checkbox]');
          boxes[0].click(); boxes[2].click();
        })()`);
        await browser.evaluate(`${dialog}.querySelector('button.primary').click()`);
        await waitFor(() => browser.evaluate(`!!${dialog}?.querySelector('[data-result=failed]') && !!${dialog}?.querySelector('[data-result=restored]')`), "per-Agent failure and success");
        await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
        assert(await browser.evaluate(`(() => {
          const dialog = ${dialog};
          const row = dialog.querySelector('[data-result=failed]');
          const error = row.querySelector('.error');
          return getComputedStyle(dialog).paddingTop === '18px' && getComputedStyle(dialog.querySelector('h2')).fontSize === '16px'
            && row.querySelector('.external-access-recovery-name').clientWidth > 0 && error.scrollWidth <= error.clientWidth + 1
            && row.scrollWidth <= row.clientWidth + 1 && error.innerText.includes('App ID');
        })()`), "mobile double-label name and localized reason remain readable");
        // The dialog shares the product's type language: the eyebrow uses the bundled
        // display face (never the OS fallback), and the title is a real 600 (an odd
        // 680 is rounded to bold by system fallbacks and reads heavy).
        assert(await browser.evaluate(`(() => {
          const dialog = ${dialog};
          const eyebrow = getComputedStyle(dialog.querySelector('.eyebrow'));
          const h2 = getComputedStyle(dialog.querySelector('h2'));
          const flag = getComputedStyle(dialog.querySelector('.external-access-recovery-flag'));
          const display = (style) => /^["']?Space Grotesk["']?,/.test(style.fontFamily);
          return display(eyebrow) && eyebrow.fontWeight === "600" && h2.fontWeight === "600" && display(flag);
        })()`), "recovery dialog uses the bundled display face and real font weights");
        assert(host.state.recoveryStarts.map(b => b.session_id).join() === "a,c" && host.state.recoveryStarts.every(b => b.mem_epoch === 7 && b.ticket === "startup" && b.profile === "team-a"), "only selected bindings sent once with claim, each naming its profile");
      }
      await browser.evaluate(`${dialog}.querySelector('button.secondary').click()`);
      await waitFor(() => browser.evaluate(`!${dialog}`), "recovery closed");
      assert(!host.state.puts.length && (!skip || !host.state.recoveryStarts.length), "never rewrite settings or start skipped listeners");
    } finally { await browser.close(); await host.close(); }
  }
  // 1. Without the capability flag the menu keeps its other items and offers no entry.
  {
    const host = await startHost({ supportsExternalAccess: false });
    const browser = await startBrowser(host.url);
    try {
      await waitFor(() => browser.evaluate(`!!(${rowFor("External access")})`), "session list rendered");
      await browser.evaluate(`(${rowFor("External access")}).querySelector('.session-more-button').click()`);
      const menu = await waitFor(() => browser.evaluate(menuState), "menu opened");
      assert(!menu.includes("接受外部请求") && !menu.some((label) => label.includes("飞书")), `no external-access or Feishu entry without the flag: ${JSON.stringify(menu)}`);
    } finally { await browser.close(); await host.close(); }
  }

  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    await waitFor(() => browser.evaluate(`!!(${rowFor("External access")})`), "session list rendered");
    const externalRow = rowFor("Other Agent");
    // The General API alone: the code glyph in the mark slot.
    const globe = `(${externalRow}).querySelector('.session-external-icon svg.lucide-code-xml')`;
    const tint = `getComputedStyle((${externalRow}), '::before').backgroundColor`;
    const hint = "通用 API 可用，未绑定飞书";
    const point = await browser.evaluate(`(() => {
      const rect = (${globe}).getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert(await browser.evaluate(`(${externalRow}).querySelector('button.session').getAttribute('aria-description').includes('${hint}')`), "accessible external-input hint");
    // The mark alone identifies the row: no tinted ::before layer, ever.
    const enabledTint = await browser.evaluate(tint);
    assert(/rgba\(0, 0, 0, 0\)|transparent/.test(enabledTint), `external row has no background tint: ${enabledTint}`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...point });
    await waitFor(() => browser.evaluate(`document.querySelector('.global-title-tip')?.innerText === '${hint}'`), "mark hover explains the General API");
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 600, y: 400 });
    host.externalInput(SESSION_2, false);
    await waitFor(() => browser.evaluate(`!(${globe})`), "remote disable clears the mark");
    assert(enabledTint === await browser.evaluate(tint), "disabling external input leaves the row surface untouched");

    // A working General-API Agent keeps its code glyph and breathes colour; an
    // ordinary working Agent shows the amber dot and never this animation.
    host.externalInput(SESSION_2, true);
    await waitFor(() => browser.evaluate(`!!(${globe})`), "re-enabled shows the mark again");
    const animation = (row) => `getComputedStyle((${row}).querySelector('.session-external-icon')).animationName`;
    assert(await browser.evaluate(animation(externalRow)) === "none", "idle external mark is static");
    host.working(SESSION_2, true);
    await waitFor(() => browser.evaluate(`${animation(externalRow)} === 'external-mark-breathe'`), "working external mark breathes");
    assert(await browser.evaluate(`!!(${globe})`), "working external Agent keeps its mark, not the amber dot");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    await waitFor(() => browser.evaluate(`${animation(externalRow)} === 'none'`), "reduce stops the working globe");
    await browser.call("Emulation.setEmulatedMedia", { features: [] });
    await waitFor(() => browser.evaluate(`${animation(externalRow)} === 'external-mark-breathe'`), "working globe resumes without reduced motion");
    host.working(SESSION_2, false);
    await waitFor(() => browser.evaluate(`${animation(externalRow)} === 'none'`), "idle again stops breathing");
    host.working(SESSION, true);
    const ordinaryRow = rowFor("External access");
    await waitFor(() => browser.evaluate(`!!(${ordinaryRow}).querySelector('.session-working-icon')`), "ordinary working Agent shows the amber dot");
    assert(await browser.evaluate(`getComputedStyle((${ordinaryRow}).querySelector('.session-working-icon')).animationName`) !== "external-mark-breathe", "ordinary working mark uses its own animation");
    host.working(SESSION, false);
    // Restore the projection the later steps assume: still disabled by the Host.
    host.externalInput(SESSION_2, false);
    await waitFor(() => browser.evaluate(`!(${globe})`), "projection restored to disabled for the remaining steps");
    assert(host.state.gets === 0, "sidebar never requests individual settings");
    const before = await openPanel(browser, host);

    // 2. Opening sends no prompt; the panel reads the Host projection.
    assert(host.state.gets === 1 && host.commands.slice(before).every((command) => !command.text || command.type !== "submit"), `opening the panel must not submit a prompt: ${JSON.stringify(host.commands.slice(before))}`);
    let state = await browser.evaluate(panelState);
    assert(state.tabs.join("|") === "通用|飞书", `two tabs in zh: ${state.tabs}`);
    assert(state.general[0].checked && /跟随 Host 设置（当前：拒绝）/.test(state.text), `inherit selected with the Host default spelled out: ${state.text}`);
    assert(state.save.disabled && state.save.text === "保存", `save disabled without edits: ${JSON.stringify(state.save)}`);
    assert(state.visible && !state.overflow, `panel geometry ${JSON.stringify(state)}`);

    // 3. General: explicit allow is selectable without the Host flag; Save PUTs whole settings with previous + mem_epoch.
    await browser.evaluate(`document.querySelector('dialog.external-access input[name="external-access-general"][value="on"]').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return !current.save.disabled && current; }, "save enabled after an edit");
    assert(!await browser.evaluate(`!!document.querySelector(".external-access-connection")`), "unsaved Allow does not show connection details");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.puts.length === 1 && current.save.disabled && current.save.text === "保存" && current; }, "save completed");
    assert(!await browser.evaluate(`!!(${ordinaryRow}).querySelector('.session-external-icon')`), "PUT alone is not a sidebar projection");
    host.externalInput(SESSION, true);
    await waitFor(() => browser.evaluate(`!!(${rowFor("External access")}).querySelector('.session-external-icon svg.lucide-code-xml')`), "Host enables the correct Agent");
    const firstPut = host.state.puts[0];
    assert(firstPut.general_enabled === true && Array.isArray(firstPut.feishu_profiles) && firstPut.feishu_profiles.length === 0 && firstPut.previous.general_enabled === null && firstPut.previous.feishu_profiles.length === 0 && firstPut.mem_epoch === 7, `PUT payload carries settings, previous and mem_epoch: ${JSON.stringify(firstPut)}`);
    assert(/已保存。/.test(state.notice) && state.save.disabled, `saved notice and disabled Save: ${JSON.stringify(state)}`);

    assert(state.text.includes("连接信息") && state.text.includes("仅限本机访问") && state.text.includes("after_reply_seq=0"), "saved Allow shows scoped connection details and local access limits");
    const copied = await browser.evaluate(`(async () => {
      let value = "";
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (text) => { value = text; } } });
      document.querySelector(".external-access-connection button").click();
      await Promise.resolve();
      return value;
    })()`);
    assert(copied.includes("/api/agent/v1/sessions/" + SESSION + "/requests") && copied.includes("Agent ID: " + SESSION) && !copied.includes("Authorization:"), "copy contains the endpoint and Agent ID without credentials");

    host.state.authMode = "webui_token";
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    await waitFor(() => browser.evaluate(`document.querySelector(".external-access-connection button")?.textContent.includes("含 token")`), "remote copy action");
    const remoteCopy = await browser.evaluate(`(async () => {
      let value = "";
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (text) => { value = text; } } });
      document.querySelector(".external-access-connection button").click();
      for (let n = 0; !value && n < 100; n++) await new Promise(r => setTimeout(r, 20));
      return { value, visible: document.querySelector(".external-access-connection").textContent };
    })()`);
    assert(remoteCopy.value.includes("https://agent.example.test/api/agent/v1") && remoteCopy.value.includes("Authorization: Bearer mock_copy_token") && !remoteCopy.visible.includes("mock_copy_token"), "explicit remote copy includes real export credential and advertised URL without displaying token");

    // The Host's advertised_origin is an authoritative fact. When the Host publishes
    // no remote address (null, or a loopback origin), the panel says exactly that and
    // never touches the clipboard: no clipboard API call, no execCommand fallback.
    for (const [label, advertisedOrigin] of [["null", null], ["loopback", "http://127.0.0.1:8080"]]) {
      host.state.advertisedOrigin = advertisedOrigin;
      const noRemote = await browser.evaluate(`(async () => {
        const calls = { writeText: 0, execCommand: 0 };
        Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => { calls.writeText += 1; } } });
        const originalExec = document.execCommand.bind(document);
        document.execCommand = (...args) => { calls.execCommand += 1; return originalExec(...args); };
        const connection = document.querySelector(".external-access-connection");
        connection.querySelector("button").click();
        for (let n = 0; !connection.querySelector('[role="alert"]') && n < 100; n++) await new Promise(r => setTimeout(r, 20));
        const alert = connection.querySelector('[role="alert"]')?.textContent ?? "";
        document.execCommand = originalExec;
        return { calls, alert, status: connection.querySelector('[role="status"]')?.textContent ?? null };
      })()`);
      assert(noRemote.calls.writeText === 0 && noRemote.calls.execCommand === 0, `no remote address (${label}): clipboard must not be touched: ${JSON.stringify(noRemote)}`);
      assert(noRemote.alert.includes("--public-host") && !noRemote.alert.includes("未能复制") && noRemote.status === null, `no remote address (${label}) reports the Host fact and the next step: ${JSON.stringify(noRemote)}`);
      assert(!noRemote.alert.includes("mock_copy_token"), "no remote address alert never carries the token");
    }
    host.state.advertisedOrigin = undefined; delete host.state.advertisedOrigin;

    // 4. Feishu tab: no user names; App ID unique match selects; ambiguous asks to choose; unknown says configure first.
    await browser.evaluate(`document.querySelector('dialog.external-access [role="tab"]:nth-child(2)').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.tab === "飞书" && current; }, "Feishu tab active");
    assert(!state.showsUserName, `profile rows must not show user names: ${state.text}`);
    assert(state.feishu.length === profiles.length && state.feishu.every((row) => !row.saved), `one checkbox per discovered profile and no binding rows yet: ${JSON.stringify(state.feishu)}`);
    assert(state.feishu.find((row) => row.value === "team-c").disabled, "unready profile cannot be chosen");
    const type = async (value) => browser.evaluate(`(() => { const input = document.querySelector('dialog.external-access .external-access-appid input'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await type("cli_aaaa");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.feishu.find((row) => row.value === "team-a")?.checked && current; }, "unique App ID selects its profile");
    // Typing a unique ready App ID selects it at once; the explicit probe button comes later.
    assert(state.appIdResult === null && state.candidates.join("|") === "team-a", `unique ready App ID selects silently and highlights it: ${state.appIdResult} ${state.candidates}`);
    await type("cli_shared");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.candidates.length === 2 && current; }, "ambiguous App ID highlights both profiles");
    assert(!state.feishu.find((row) => row.value === "team-b").checked && state.candidates.join("|") === "team-b|team-e", `ambiguous App ID highlights both and leaves the draft: ${state.candidates}`);
    // An unknown App ID never changes the selection made so far (team-a from the unique hit above).
    await type("cli_zzzz");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.appId === "cli_zzzz" && current.candidates.length === 0 && current; }, "unknown App ID typed");
    assert(state.feishu.find((row) => row.value === "team-a").checked && state.probeButton.disabled === false, `unknown App ID keeps the earlier selection and stays probeable: ${JSON.stringify(state.feishu)}`);
    await type("cli_");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return /cli_ 开头/.test(current.text) && current.probeButton.disabled && current; }, "malformed App ID explains the shape and blocks the probe");
    // A unique hit on an unready profile stays unselected, like its disabled radio.
    await type("cli_cccc");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.appId === "cli_cccc" && current; }, "unready unique App ID typed");
    assert(!state.feishu.find((row) => row.value === "team-c").checked && state.feishu.find((row) => row.value === "team-c").disabled, `an unready unique match is not selected: ${JSON.stringify(state.feishu)}`);

    // 5. Choose the ambiguous profile explicitly: both bots are now checked. Unsaved close asks first; Save persists both.
    await browser.evaluate(`[...document.querySelectorAll('dialog.external-access input[name="external-access-feishu"]')].find((input) => input.value === 'team-b').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.feishu.find((row) => row.value === "team-b").checked && current.appId === "cli_shared" && current; }, "explicit choice fills the App ID field");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:last-child').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.confirm && current; }, "unsaved close asks for confirmation");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-confirm .secondary').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return !current.confirm && current; }, "keep editing");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.puts.length === 2 && current.notice && current; }, "profile saved");
    const secondPut = host.state.puts[1];
    assert(secondPut.feishu_profiles.join() === "team-a,team-b" && secondPut.general_enabled === true && secondPut.previous.feishu_profiles.length === 0 && secondPut.feishu_profile === undefined, `second PUT sends the whole list and no legacy field: ${JSON.stringify(secondPut)}`);
    const bindingsByProfile = (current) => Object.fromEntries(current.bindingStates.map((row) => [row.profile, row]));
    const byProfile = bindingsByProfile(state);
    assert(state.bindingStates.length === 2 && byProfile["team-a"]?.listening && !byProfile["team-a"].saved && byProfile["team-a"].connect === "absent", `a listening binding shows the listening dot and no connect button: ${JSON.stringify(state.bindingStates)}`);
    assert(byProfile["team-b"]?.saved && !byProfile["team-b"].listening && byProfile["team-b"].connect === "enabled", `a saved-not-running binding shows the saved dot and an enabled connect button: ${JSON.stringify(byProfile["team-b"])}`);
    // Saving never connects: the explicit connect flow below is the only path that posts a recovery request.
    assert(host.state.recoveryStarts.length === 0, `saving must not post a connect request: ${JSON.stringify(host.state.recoveryStarts)}`);
    // The partial notice counts what is saved but not running, not the total.
    // 2 saved with 1 listening is the pair [1, 1] in Chinese and in English:
    // switch the runtime locale in place, without opening another panel.
    const numbers = (text) => (text.match(/\d+/g) ?? []).map(Number);
    assert(numbers(state.notice).join() === "1,1", `2 saved / 1 listening must count 1 inactive: ${JSON.stringify(state.notice)}`);
    const getsBeforeEnglishCount = host.state.gets;
    await browser.evaluate(`(() => { const key = 'timem-web-locale-v1'; localStorage.setItem(key, 'en'); window.dispatchEvent(new StorageEvent('storage', { key, oldValue: 'zh', newValue: 'en' })); })()`);
    await waitFor(async () => (await browser.evaluate(panelState))?.tab === "Feishu", "panel switched to English");
    const englishNotice = (await browser.evaluate(panelState)).notice;
    assert(/listening/.test(englishNotice ?? "") && numbers(englishNotice).join() === "1,1", `English partial notice counts 1 inactive: ${JSON.stringify(englishNotice)}`);
    await browser.evaluate(`(() => { const key = 'timem-web-locale-v1'; localStorage.setItem(key, 'zh'); window.dispatchEvent(new StorageEvent('storage', { key, oldValue: 'en', newValue: 'zh' })); })()`);
    await waitFor(async () => (await browser.evaluate(panelState))?.tab === "飞书", "panel back to Chinese");
    assert(host.state.gets === getsBeforeEnglishCount, "the locale switch re-reads nothing from the Host");
    // After a successful Save the draft equals the persisted settings: nothing is left to submit,
    // and connecting is the row's explicit action, not a second Save.
    assert(state.save.disabled, `nothing left to save right after a successful Save: ${JSON.stringify(state.save)}`);

    // 6. Refresh (Host now says the profile is listening) shows the listening status; then a
    //    stale other-client change yields 409: notice kept and the Host's values shown.
    host.state.settings = { general_enabled: true, feishu_profiles: ["team-a"] };
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.feishu.find((row) => row.value === "team-a")?.checked && current.feishu.find((row) => row.value === "team-b") && !current.feishu.find((row) => row.value === "team-b").checked && current; }, "refresh shows the Host's binding and no other checked");
    assert(state.status.some((pill) => pill.listening) && state.bindingStates.length === 1 && state.bindingStates[0].listening, `listening status per binding: ${JSON.stringify(state.status)} ${JSON.stringify(state.bindingStates)}`);
    await browser.evaluate(`document.querySelector('dialog.external-access input[name="external-access-feishu"][value="team-a"]').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return !current.save.disabled && current; }, "save enabled after unchecking the only binding");
    assert(state.bindingStates.length === 1 && state.bindingStates[0]?.profile === "team-a" && state.bindingStates[0].removed && !state.bindingStates[0].saved && !state.bindingStates[0].listening && state.bindingStates[0].connect === "absent", `an unchecked saved binding is marked for removal, not running, not saved, with no connect: ${JSON.stringify(state.bindingStates)}`);
    host.state.nextConflict = true;
    const getsBeforeConflict = host.state.gets;
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    // The conflict alert appears before the follow-up GET finishes. During
    // that reload Save and the tabs are disabled even on the stale draft.
    state = await waitFor(async () => {
      const current = await browser.evaluate(panelState);
      return host.state.puts.length === 3 && host.state.gets > getsBeforeConflict
        && /已被其他客户端更改/.test(current.alert ?? "") && current.feishu.every((row) => !row.checked) && current.bindingStates.length === 0 && current;
    }, "409 keeps the conflict notice after reloading");
    assert(state.feishu.every((row) => !row.checked) && state.save.disabled, `conflict reload shows the other client's Feishu value (none) and disables Save: ${JSON.stringify(state.feishu)}`);
    await browser.evaluate(`document.querySelector('dialog.external-access [role="tab"]:first-child').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.tab === "通用" && current; }, "general tab after conflict");
    assert(state.general.find((row) => row.value === "off").checked && /已被其他客户端更改/.test(state.alert ?? ""), `conflict reload shows the other client's general value and keeps the notice: ${JSON.stringify(state)}`);

    // 7. Saved but not running (Host restarted): the same-value Save persists the list but never
    //    starts a listener; only the explicit connect on the target row posts a recovery request.
    host.state.settings = { general_enabled: false, feishu_profiles: ["team-b"] };
    host.state.claimItems = [{ session_id: SESSION, display_name: "External access", profile: "team-b", general: false, feishu: true }];
    await browser.evaluate(`document.querySelector('dialog.external-access [role="tab"]:nth-child(2)').click()`);
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.tab === "飞书" && current.feishu.find((row) => row.value === "team-b")?.checked && current.feishu.find((row) => row.value === "team-b")?.saved && current; }, "refresh shows saved team-b");
    // An unchanged draft has nothing to Save; the saved-not-running row offers the explicit connect instead.
    assert(state.save.disabled, `an unchanged saved draft offers no Save: ${JSON.stringify(state.save)}`);
    assert(state.bindingStates.length === 1 && state.bindingStates[0]?.profile === "team-b" && state.bindingStates[0].saved && !state.bindingStates[0].listening && state.bindingStates[0].connect === "enabled", `a saved-not-running binding offers an enabled connect and no listening dot: ${JSON.stringify(state.bindingStates)}`);
    assert(host.state.puts.length === 3, `an unchanged draft sends no PUT: ${JSON.stringify(host.state.puts.length)}`);
    const connectsBeforeSave = host.state.recoveryStarts.length;
    assert(connectsBeforeSave === 0, `nothing so far may have posted a connect request: ${JSON.stringify(host.state.recoveryStarts)}`);
    host.state.connectRunning = true;
    // Explicit connect on the target row: offer list → confirm → the Host starts the listener.
    const recoveryDialog = `document.querySelector('.external-access-recovery-dialog[open]')`;
    await browser.evaluate(`document.querySelector('dialog.external-access button.external-access-connect[aria-label$=" team-b"]').click()`);
    await waitFor(() => browser.evaluate(`!!${recoveryDialog} && !!${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"]')`), "connect opens the Host's offer list for the target profile");
    assert(host.state.lastPurpose === "manual", "settings request the full manual list");
    // The explicit connect preselects the target row (request.profile); confirm without toggling it.
    assert(await browser.evaluate(`${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"] input').checked`), "connect preselects the target row");
    assert(host.state.recoveryStarts.length === connectsBeforeSave, `opening the offer list never posts a connect request: ${host.state.recoveryStarts.length}`);
    await browser.evaluate(`${recoveryDialog}.querySelector('.decision-actions .primary').click()`);
    // The Host's answer is shown per row (data-result); the dialog stays open until the user closes it.
    await waitFor(() => browser.evaluate(`${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"]')?.dataset.result === "restored"`), "the row reports the Host's restored outcome");
    assert(host.state.recoveryStarts.length === connectsBeforeSave + 1, `exactly one connect request per confirm: ${host.state.recoveryStarts.length}`);
    const connectRequest = host.state.recoveryStarts[connectsBeforeSave];
    assert(connectRequest.session_id === SESSION && connectRequest.profile === "team-b", `the connect request names the target Agent and profile: ${JSON.stringify(connectRequest)}`);
    const getsBeforeConnectRefresh = host.state.gets;
    await browser.evaluate(`${recoveryDialog}.querySelector('.decision-actions .secondary').click()`);
    await waitFor(() => browser.evaluate(`!${recoveryDialog}`), "closing the dialog after a restored connect");
    // The panel is a view of the Host's projection: refresh it rather than infer the listener from the dialog.
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.gets > getsBeforeConnectRefresh && current.bindingStates.length === 1 && current.bindingStates[0]?.profile === "team-b" && current.bindingStates[0].listening && current.bindingStates[0].connect === "absent" && current; }, "the refreshed projection shows the listener running");
    assert(host.state.recoveryStarts.length === connectsBeforeSave + 1, "closing the dialog and refreshing never post a second connect request");
    // 7b. A connect the Host accepts but cannot start (200 with feishu_running=false)
    //     must read as "saved, not running" and must never claim a connection.
    host.state.settings = { general_enabled: false, feishu_profiles: ["team-b"] };
    // The Host restarted: the saved binding is no longer running and the next connect will not start it.
    host.state.teamBStarts = false;
    host.state.connectRunning = false;
    const getsBeforeRestartRefresh = host.state.gets;
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.gets > getsBeforeRestartRefresh && current.feishu.find((row) => row.value === "team-b")?.checked && current.bindingStates.length === 1 && current.bindingStates[0]?.profile === "team-b" && current.bindingStates[0].saved && !current.bindingStates[0].listening && current.bindingStates[0].connect === "enabled" && current; }, "the refreshed projection shows team-b saved, not running, with an enabled connect");
    const connectsBeforeRetry = host.state.recoveryStarts.length;
    await browser.evaluate(`document.querySelector('dialog.external-access button.external-access-connect[aria-label$=" team-b"]').click()`);
    await waitFor(() => browser.evaluate(`!!${recoveryDialog} && !!${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"]')`), "connect offers the target again after a refresh");
    assert(await browser.evaluate(`${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"] input').checked`), "connect preselects the target row again after a refresh");
    assert(host.state.recoveryStarts.length === connectsBeforeRetry, `opening the offer list again never posts a connect request: ${host.state.recoveryStarts.length}`);
    await browser.evaluate(`${recoveryDialog}.querySelector('.decision-actions .primary').click()`);
    // feishu_running=false (200) is not a connection: the row reads unknown, never restored.
    await waitFor(() => browser.evaluate(`${recoveryDialog}.querySelector('.external-access-recovery-row[data-profile="team-b"]')?.dataset.result === "unknown"`), "a 200 without feishu_running=true reads as unknown, not restored");
    assert(!await browser.evaluate(`!!${recoveryDialog}.querySelector('.decision-actions .primary')`), "all rows decided: no second confirm");
    await browser.evaluate(`${recoveryDialog}.querySelector('.decision-actions .secondary').click()`);
    await waitFor(() => browser.evaluate(`!${recoveryDialog}`), "closing the dialog after a not-running connect");
    // Before any refresh the panel still shows the Host's projection; nothing may read as a connection.
    state = await browser.evaluate(panelState);
    assert(state.bindingStates.length === 1 && !state.bindingStates[0].listening && !state.status.some((pill) => pill.listening), `a 200 with feishu_running=false never renders a listening state: ${JSON.stringify(state.bindingStates)}`);
    assert(host.state.recoveryStarts.length === connectsBeforeRetry + 1, "closing the dialog never posts a second connect request");
    const getsBeforeRetryRefresh = host.state.gets;
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:first-of-type').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.gets > getsBeforeRetryRefresh && current.bindingStates.length === 1 && current.bindingStates[0]?.profile === "team-b" && current.bindingStates[0]?.saved && !current.bindingStates[0]?.listening && current.bindingStates[0]?.connect === "enabled" && current; }, "the refreshed projection still shows team-b saved, not running");
    assert(state.bindingStates[0].connect === "enabled", "a not-running binding keeps offering the explicit connect");
    assert(state.status.some((pill) => pill.saved && !pill.listening) && !state.status.some((pill) => pill.listening), `status pill stays saved-not-running: ${JSON.stringify(state.status)}`);

    // 7c. Three natural-language paths on the Feishu tab.
    await browser.evaluate(`document.querySelector('dialog.external-access [role="tab"]:nth-child(2)').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.tab === "飞书" && current.localBots && current; }, "local bot controls");
    assert(state.localBots === "本机机器人（4）" && state.feishu.filter(row => !row.saved).length === 4, "compact label and one direct control per local bot");
    const putsBeforeProbes = host.state.puts.length;
    assert(state.askButton?.text === "让 AI 帮我连接" && !state.askButton.disabled, `ask-the-Agent entry: ${JSON.stringify(state.askButton)}`);
    // 7c-1: App ID probe says the CLI is not logged in -> plain-language login guidance, draft untouched.
    host.state.probeOutcomes.push({ status: "unauthenticated", reason: "feishu_profile_not_authenticated", hint: "login", profile: { name: "team-c", app_id: "cli_cccc", ready: false } });
    await type("cli_cccc");
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return !current.probeButton.disabled && current; }, "probe enabled for a well-formed App ID");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-probe').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return /Lark CLI 还没有登录/.test(current.text) && !current.feishu.find((row) => row.value === "team-c").checked && current; }, "unauthenticated probe explains login without selecting");
    assert(/lark-cli auth login/.test(state.text) && /再点「检测配置」/.test(state.text), `login guidance tells the user exactly what to run and where to return: ${state.text}`);
    // 7c-2: A bot this machine has never seen -> "add it locally first", nothing selected, nothing PUT.
    host.state.probeOutcomes.push({ status: "not_found", reason: "feishu_profile_not_found", hint: "create_profile" });
    await type("cli_newbie");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-probe').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return /本机还没有这个机器人的配置/.test(current.text) && current; }, "not_found probe explains to add the bot locally");
    // Probing changes nothing on the Host; whatever was selected before stays selected.
    assert(host.state.puts.length === putsBeforeProbes && state.feishu.find((row) => row.value === "team-b").checked, `probe never saves and keeps the earlier draft: ${JSON.stringify(state.feishu)}`);
    // 7c-3: Ready probe selects the bot automatically; Save persists it.
    host.state.probeOutcomes.push({ status: "ready", profile: { name: "team-new", app_id: "cli_newbie", ready: true } });
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-probe').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.feishu.find((row) => row.value === "team-new")?.checked && /配置检测通过：team-new/.test(current.text) && current; }, "ready probe selects the bot");
    assert(!state.save.disabled && state.save.text === "保存", "ready probe leaves the actual connection to the user's Save");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    // team-new is ready locally, but the PUT projection says it isn't listening.
    // The disabled button only lasts while the request is in flight.
    state = await waitFor(async () => {
      const current = await browser.evaluate(panelState);
      return host.state.puts.length === putsBeforeProbes + 1 && current.notice && current.save.disabled && current;
    }, "probed bot saved by the user");
    assert(state.feishu.find((row) => row.value === "team-new")?.checked && bindingsByProfile(state)["team-new"]?.saved && !bindingsByProfile(state)["team-new"]?.listening && bindingsByProfile(state)["team-new"]?.connect === "enabled", `the newly saved bot stays selected, saved, not running, with an explicit connect: ${JSON.stringify(state.bindingStates)}`);
    // Saved-but-not-running is reported by the status pill and the explicit connect; no listening state anywhere.
    // The saved bot is reported as saved-not-running: a notice is shown, the row offers the explicit
    // connect, and neither the row nor a status pill reads as listening (count wording is not asserted).
    assert(state.notice !== null && bindingsByProfile(state)["team-new"]?.saved && !bindingsByProfile(state)["team-new"]?.listening && bindingsByProfile(state)["team-new"]?.connect === "enabled" && state.status.some((pill) => pill.saved && !pill.listening) && !state.status.some((pill) => pill.listening), `saved bot must not claim to be listening: ${state.notice} ${JSON.stringify(state.status)}`);
    assert(host.state.puts[putsBeforeProbes].feishu_profiles.join() === "team-b,team-new", `Save persists the probed bot next to the saved one: ${JSON.stringify(host.state.puts[putsBeforeProbes])}`);
    // 7c-5: Two saved bindings: uncheck the first, Save; only the remaining one stays saved.
    await browser.evaluate(`[...document.querySelectorAll('dialog.external-access input[name="external-access-feishu"]')].find((input) => input.value === 'team-b').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return !current.save.disabled && current; }, "removing one binding enables Save");
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return host.state.puts.length === putsBeforeProbes + 2 && current.notice && current.bindingStates.length === 1 && current; }, "one binding removed");
    assert(host.state.puts[putsBeforeProbes + 1].feishu_profiles.join() === "team-new" && state.bindingStates[0].profile === "team-new", `the other binding is gone after Save: ${JSON.stringify(host.state.puts[putsBeforeProbes + 1])} ${JSON.stringify(state.bindingStates)}`);
    assert(host.state.probes.join(",") === "cli_cccc,cli_newbie,cli_newbie", `one probe per click, two for the bot that first needed adding then succeeded: ${host.state.probes}`);
    // 7c-4: "Let the AI help me connect" closes the panel and sends one natural-language request
    //       that names the discovered bots; it never saves anything itself.
    const putsBeforeAsk = host.state.puts.length;
    const commandsBeforeAsk = host.commands.length;
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-ask-button').click()`);
    await waitFor(async () => !(await browser.evaluate(panelState)), "asking the Agent closes the panel");
    const askPrompt = await waitFor(async () => {
      const sent = host.commands.slice(commandsBeforeAsk).map((command) => JSON.stringify(command)).find((text) => text.includes("使用 timem-aboutme skill 帮我连接到我的飞书机器人"));
      return sent;
    }, "the guidance prompt reached the Host as a normal message");
    assert(/本机已配置的飞书机器人：/.test(askPrompt) && /team-new/.test(askPrompt) && !/App Secret|secret/i.test(askPrompt), `prompt lists discovered bots and asks for no secret: ${askPrompt.slice(0, 200)}`);
    assert(host.state.puts.length === putsBeforeAsk, "asking the Agent changes no setting");

    // 8. English copy via the runtime locale switch, with no horizontal overflow at 390px.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
    // Reopen for the locale check (asking the Agent closed the panel).
    await openPanel(browser, host);
    // Locale switch through the same persisted key the language menu writes.
    await browser.evaluate(`(() => { const key = 'timem-web-locale-v1'; localStorage.setItem(key, 'en'); window.dispatchEvent(new StorageEvent('storage', { key, oldValue: 'zh', newValue: 'en' })); })()`);
    state = await waitFor(async () => { const current = await browser.evaluate(panelState); return current.tabs.join("|") === "General|Feishu" && current; }, "tabs switch to English");
    assert(!state.overflow && state.right <= 391, `390px geometry ${JSON.stringify(state)}`);

    // 9. Escape closes the panel without changes and sends nothing.
    const commandsBeforeClose = host.commands.length;
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button:last-child').focus()`);
    for (const type of ["keyDown", "keyUp"]) await browser.call("Input.dispatchKeyEvent", { type, key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await waitFor(async () => !(await browser.evaluate(panelState)), "Escape closes the panel");
    assert(host.commands.length === commandsBeforeClose, "closing sends no command");
    // Opening, probing, saving and closing never talk to the model; only the explicit
    // "let the AI help me connect" click does, exactly once.
    const prompts = promptCommands(host, before);
    assert(prompts.length === 1 && prompts[0].text.startsWith("使用 timem-aboutme skill 帮我连接到我的飞书机器人"), `exactly one prompt, the explicit guidance request: ${JSON.stringify(prompts)}`);
    console.log("PASS external-access acceptance: mark hover, no row tint, working mark breathes colour (ordinary dot does not), live updates, flag-gated menu, no prompt except explicit ask, GET/PUT with previous+mem_epoch, inherit label, explicit allow without flag, App ID unique/ambiguous/unknown, no user names, unsaved-close confirm, 409 keeps conflict notice, explicit connect (offer → confirm → restored → close → refresh), local bot controls, probe unauthenticated/not_found/ready (no auto-save), ask-the-Agent prompt with bot list, zh/en, 390px, Escape");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
