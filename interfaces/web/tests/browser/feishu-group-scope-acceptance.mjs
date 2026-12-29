// Feishu group scope acceptance: within Accept external requests → Feishu, a
// saved binding is 「仅私聊」 by default and can be set to 「接受私聊/群聊」 with
// one Host-listed group and an explicit audience confirmation; the PUT carries
// only the scope delta and the complete saved list as `previous`; an older Host
// (no `feishu_scopes_supported`) shows no scope control and receives no scope
// fields; listing and save failures are shown with their recovery copy and the
// draft survives; scope edits work on a running binding in place; the
// connection confirmation names the same group and sends the same scope.
// External-access acceptance: the Agent menu opens a settings panel (no prompt is
// sent), the panel reads GET /api/external-access/:id, edits a draft, and PUTs the
// whole settings with the previous values and mem_epoch. Runs against the built
// dist through an in-process scripted host (never the development instance).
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
const dist = resolve(process.env.TIMEM_WEB_DIST || join(root, "dist"));
const LANG = process.env.FEISHU_LANG || "zh";
const WIDTH = Number(process.env.FEISHU_WIDTH || 1280);
const THEME = process.env.FEISHU_THEME || "dark";
const SHOTS = process.env.FEISHU_SHOTS;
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
    running: (profile === "team-a" && !state.teamARevoked) || (profile === "team-b" && state.teamBStarts === true), error: null,
    ...(state.scopesSupported ? { scope: settings.scopes?.[profile] ?? { mode: "private_only" } } : {}) });
  const list = settings.feishu_profiles.map(binding);
  return { api_available: false, general_enabled: settings.general_enabled, feishu_profile: list[0]?.profile ?? null,
    feishu_running: list.some((b) => b.running), feishu_error: null, feishu_bindings: list, profiles, mem_epoch: 7,
    ...(state.scopesSupported ? { feishu_scopes_supported: true } : {}),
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

async function startHost({ recovery = [], supportsExternalAccess = true, settings = { general_enabled: null, feishu_profiles: [] }, scopesSupported = true } = {}) {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  const state = { recoveryStarts: [], claims: 0, settings, puts: [], gets: 0, nextConflict: false, memEpoch: 7, teamBStarts: false, probes: [], probeOutcomes: [], claimItems: null, connectRunning: true,
    scopesSupported, groupLists: [], groupCursors: [], groupPages: {}, groupPageFailures: {}, groupListFailure: null, nextSaveError: null };
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const json = (response, status, body) => { response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); response.end(JSON.stringify(body)); };
  const external = /^\/api\/external-access\/([^/]+)$/;
  const probeRoute = /^\/api\/external-access\/([^/]+)\/feishu\/probe$/;
  const groupsRoute = /^\/api\/external-access\/([^/]+)\/feishu\/groups$/;
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      if (pathname === "/api/external-access-recovery" && request.method === "POST") {
        const body = JSON.parse(await readBody(request));
        if (!body.session_id) {
          state.claims++;
          state.lastPurpose = body.purpose;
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
      const groupsMatch = groupsRoute.exec(pathname);
      if (groupsMatch && groupsMatch[1] === SESSION && request.method === "POST") {
        const body = JSON.parse(await readBody(request));
        state.groupLists.push(body);
        const token = body.page_token ?? null;
        state.groupCursors.push(token);
        if (state.groupListFailure) return json(response, state.groupListFailure.http ?? 503, { error: state.groupListFailure.code });
        if (state.groupPageFailures?.[token]) { const f = state.groupPageFailures[token]; delete state.groupPageFailures[token]; return json(response, f.http ?? 503, { error: f.code }); }
        const page = state.groupPages[body.page_token ?? ""] ?? { groups: [], next_page_token: null };
        return json(response, 200, page);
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
          if (state.nextSaveError) { const e = state.nextSaveError; state.nextSaveError = null; return json(response, e.http, { error: e.code }); }
          // Like the real Host: scope commands only exist on a Host that advertised them.
          if (body.feishu_scopes !== undefined && !state.scopesSupported) return json(response, 422, { error: "json_invalid_field" });
          if (body.feishu_scopes !== undefined && body.previous.feishu_scopes === undefined) return json(response, 409, { error: "external_access_stale" });
          // Like the real Host: a legacy single-field PUT against a multi-binding Agent is refused.
          if (body.feishu_profiles === undefined && state.settings.feishu_profiles.length > 1) return json(response, 422, { error: "feishu_bindings_invalid" });
          const scopes = { ...(state.settings.scopes ?? {}) };
          for (const change of body.feishu_scopes ?? []) {
            if (change.scope.mode === "private_and_group" && change.confirm_group !== true) return json(response, 422, { error: "feishu_group_confirm_required" });
            scopes[change.profile] = change.scope.mode === "private_and_group" ? { mode: change.scope.mode, chat_id: change.scope.chat_id, group_name: (state.groupPages[""]?.groups ?? []).find((g) => g.chat_id === change.scope.chat_id)?.name ?? null } : { mode: "private_only" };
            // A successful scope change revokes the old listener: the row then shows saved/disconnected until the user reconnects.
            if (change.profile === "team-a") state.teamARevoked = true;
          }
          state.settings = { general_enabled: body.general_enabled, feishu_profiles: body.feishu_profiles ?? (body.feishu_profile ? [body.feishu_profile] : []), ...(state.scopesSupported ? { scopes } : {}) };
          return json(response, 200, projectionFor(state.settings, state));
        }
      }
      if (match) return json(response, 404, { error: "session_not_found" });
      const file = resolve(dist, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(dist + "/"), "unsafe asset path");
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
    state.disconnect = () => socket.destroy();
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: makeSnapshot(supportsExternalAccess), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands, state,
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
async function startBrowser(url, language = "zh", width = 1280, theme = "dark") {
  const profile = await mkdtemp(join(tmpdir(), "timem-external-access-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
    "--lang=zh-CN", "--accept-lang=zh-CN", "--force-prefers-reduced-motion",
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
    await call("Emulation.setFocusEmulationEnabled", { enabled: true });
    await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem('timem-web-locale-v1', ${JSON.stringify(language)}); localStorage.setItem('timem-web-appearance-v1', JSON.stringify({ theme: ${JSON.stringify(theme)} }));` });
    await call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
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
    discovered: [...dialog.querySelectorAll('.external-access-panel > fieldset > .external-access-hint')].map((node) => node.textContent).find((text) => /发现|Found/.test(text)) ?? null,
    askButton: (() => { const button = dialog.querySelector('.external-access-ask-button'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    probeButton: (() => { const button = dialog.querySelector('.external-access-probe'); return button ? { text: button.textContent, disabled: button.disabled } : null; })(),
    visible: rect.width > 0 && rect.height > 0, left: Math.round(rect.left), right: Math.round(rect.right),
    overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
  };
})()`;
const menuState = `(() => { const menu = document.querySelector('.session-actions-menu'); return menu ? [...menu.querySelectorAll('button')].map((button) => button.textContent.trim()) : null; })()`;

async function openPanel(browser, host) {
  await browser.evaluate(`(${rowFor("External access")}).querySelector('.session-more-button').click()`);
  await waitFor(async () => browser.evaluate(`!!(${rowFor("External access")})?.querySelector('.session-external-access-action')`), "menu shows the external access action");
  const before = host.commands.length;
  await browser.evaluate(`(${rowFor("External access")}).querySelector('.session-external-access-action').click()`);
  await waitFor(async () => { const state = await browser.evaluate(panelState); return state?.open && state.general.length === 3 && state; }, "panel opened with the general tab loaded");
  return before;
}

// ---- Scenario ------------------------------------------------------------------
const DIALOG = "dialog.external-access[open]";
const scopeOf = (profile) => `Array.from(document.querySelectorAll('${DIALOG} .external-access-binding')).find((li) => li.querySelector('input[name="external-access-feishu"]')?.value === ${JSON.stringify(profile)})`;
const STATE = `(() => {
  const d = document.querySelector('${DIALOG}'); if (!d) return null;
  const rows = Array.from(d.querySelectorAll('.external-access-binding')).map((li) => {
    const profile = li.querySelector('input[name="external-access-feishu"]')?.value;
    const scope = li.querySelector('[data-testid="feishu-scope"]');
    return { profile, checked: li.querySelector('input[name="external-access-feishu"]')?.checked, state: li.querySelector('.external-access-binding-state')?.textContent?.trim() ?? '',
      scopeLabel: li.querySelector('.external-access-option .external-access-scope-label')?.textContent ?? null,
      scopeControl: !!scope, radios: scope ? Array.from(scope.querySelectorAll('.external-access-scope-radios input')).map((i) => ({ checked: i.checked, label: i.parentElement.textContent.trim() })) : [],
      selected: scope?.querySelector('[data-testid="feishu-group-selected"]')?.textContent ?? null, risk: !!scope?.querySelector('[data-testid="feishu-group-risk"]'),
      riskChecked: scope?.querySelector('[data-testid="feishu-group-risk"] input')?.checked ?? null, riskDisabled: scope?.querySelector('[data-testid="feishu-group-risk"] input')?.disabled ?? null, riskText: scope?.querySelector('[data-testid="feishu-group-risk"]')?.textContent ?? null,
      picker: (() => { const p = scope?.querySelector('[data-testid="feishu-group-picker"]'); if (!p) return null; return { open: !!p.querySelector('.external-access-group-list'), items: Array.from(p.querySelectorAll('.external-access-group-items label')).map((l) => l.textContent.trim()), alert: p.querySelector('[role="alert"]')?.textContent ?? null, loadMore: !!Array.from(p.querySelectorAll('button')).find((b) => b.textContent.includes('加载更多') || b.textContent.includes('Load more')) }; })() };
  });
  const save = Array.from(d.querySelectorAll('.external-access-actions button')).find((b) => b.classList.contains('primary'));
  return { open: true, rows, save: save ? { text: save.textContent, disabled: save.disabled } : null, alert: d.querySelector('.external-access-error')?.textContent ?? null, notice: d.querySelector('.external-access-notice')?.textContent ?? null,
};
})()`;

const rowOf = (state, profile) => state.rows.find((row) => row.profile === profile);
async function main() {
  const recovery = [];
  const host = await startHost({ recovery, settings: { general_enabled: null, feishu_profiles: ["team-a", "team-b"] } });
  const browser = await startBrowser(host.url, LANG, WIDTH, THEME);
  const e = (x) => browser.evaluate(x);
  const tabFeishu = async () => { await e(`document.querySelector('${DIALOG} [role=tab]:nth-child(2)').click()`); await sleep(150); };
  const clickRadio = (profile, index) => e(`(() => { const li = ${scopeOf(profile)}; li.querySelectorAll('.external-access-scope-radios input')[${index}].click(); })()`);
  const clickSave = () => e(`(() => { const b = Array.from(document.querySelectorAll('${DIALOG} .external-access-actions button')).find((b) => b.classList.contains('primary')); if (b.disabled) return false; b.click(); return true; })()`);
  const log = (step, data) => console.log(`STEP ${step} ${JSON.stringify(data)}`);
  try {
    await waitFor(() => browser.evaluate(`!!(${rowFor("External access")})`), "session list rendered");
    host.state.groupPages[""] = { groups: [{ chat_id: "oc_alpha", name: "Ops 群" }, { chat_id: "oc_beta", name: "研发群" }], next_page_token: "p2" };
    host.state.groupPages.p2 = { groups: [{ chat_id: "oc_gamma", name: "Third group" }], next_page_token: null };
    await openPanel(browser, host);
    await tabFeishu();
    let s = await e(STATE);
    assert(s.rows.length === 2 && s.rows.every((r) => r.scopeLabel === "仅私聊" && r.scopeControl && r.radios.length === 2 && r.radios[0].checked && !r.risk && r.selected === null), `rest: both private, radios visible with private checked, no picker/risk yet: ${JSON.stringify(s.rows)}`);
    assert(/监听中/.test(s.rows[0].state) && s.rows[0].checked, "team-a is a running binding: scope edits happen in place");
    assert(host.state.puts.length === 0, "opening sends nothing");
    log("rest", s);

    // 1. Choose 「接受私聊/群聊」 on team-a (running): picker opens on demand, one page, select by verified metadata.
    await clickRadio("team-a", 1);
    s = await e(STATE);
    assert(s.rows[0].scopeControl && s.rows[0].radios[1].checked && s.rows[0].risk && !s.rows[0].riskChecked && s.save.disabled, `group chosen: control, risk unchecked, save disabled: ${JSON.stringify(s.rows[0])} ${JSON.stringify(s.save)}`);
    assert(s.rows[0].picker && !s.rows[0].picker.open && host.state.groupLists.length === 0, "list is on demand: not fetched before the picker opens");
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => (await e(STATE)).rows[0].picker?.items.length === 2, "first page listed");
    assert(host.state.groupLists.length === 1 && host.state.groupLists[0].profile === "team-a" && !("page_token" in host.state.groupLists[0]), `one list request for team-a without a token: ${JSON.stringify(host.state.groupLists)}`);
    s = await e(STATE);
    log("listed", s.rows[0].picker);
    assert(s.rows[0].picker.items[0].includes("oc_alpha") && s.rows[0].picker.items[0].includes("Ops 群"), `items show name and stable id: ${s.rows[0].picker.items[0]}`);
    assert(s.rows[0].picker.loadMore, "Load more offered while a next page exists");
    await e(`document.querySelectorAll('${DIALOG} .external-access-group-items input')[0].click()`);
    s = await e(STATE);
    assert(s.rows[0].selected?.includes("Ops 群") && s.rows[0].selected?.includes("oc_alpha"), `selected group is conspicuous with its id: ${s.rows[0].selected}`);
    assert(s.save.disabled && s.rows[0].riskText.includes("建议为此使用专用 Agent") && s.rows[0].riskText.includes("无法承诺与私聊隔离"), "save still disabled until the audience confirmation; risk copy names context/tools and dedicated Agent");
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-risk"] input').click()`);
    s = await e(STATE);
    assert(s.rows[0].riskChecked && !s.save.disabled, "confirmation enables Save");
    log("before-save", s.rows[0]);

    // 2. Save: PUT carries the ordered profiles, only the scope delta with confirm_group, and the complete saved list as previous; no browser name.
    const putsBefore = host.state.puts.length;
    assert(await clickSave(), "save clicked");
    await waitFor(() => host.state.puts.length === putsBefore + 1, "PUT sent");
    const put = host.state.puts.at(-1);
    assert(JSON.stringify(put.feishu_profiles) === JSON.stringify(["team-a", "team-b"]), `profiles unchanged and ordered: ${JSON.stringify(put.feishu_profiles)}`);
    assert(JSON.stringify(put.feishu_scopes) === JSON.stringify([{ profile: "team-a", scope: { mode: "private_and_group", chat_id: "oc_alpha" }, confirm_group: true }]), `scope delta wire shape: ${JSON.stringify(put.feishu_scopes)}`);
    assert(JSON.stringify(put.previous.feishu_scopes) === JSON.stringify([{ profile: "team-a", scope: { mode: "private_only" } }, { profile: "team-b", scope: { mode: "private_only" } }]), `previous scope list complete: ${JSON.stringify(put.previous.feishu_scopes)}`);
    assert(!JSON.stringify(put).includes("Ops"), "no display name on the wire");
    log("put", put);
    await waitFor(async () => { const st = await e(STATE); return st.rows[0].scopeLabel?.includes("私聊 + 群聊：Ops 群") && !st.rows[0].scopeLabel?.includes("待保存") && st; }, "label shows the saved scope");
    s = await e(STATE);
    // The Host revoked the old listener on the scope change: the row shows saved/disconnected and Connect, never a promise of an uninterrupted cutover.
    assert(!/监听中/.test(s.rows[0].state) && /已保存|连接/.test(s.rows[0].state), `after a scope change the running binding shows saved/disconnected with Connect: ${s.rows[0].state}`);
    assert(s.rows[0].scopeControl && !s.save?.disabled === false || s.save.disabled, "nothing pending after save");
    log("after-save", s.rows[0]);
    if (SHOTS) { await mkdir(SHOTS, { recursive: true }); const shot = await browser.call("Page.captureScreenshot", { format: "png" }); await writeFile(join(SHOTS, `feishu-group-${LANG}-${WIDTH}-${THEME}.png`), Buffer.from(shot.data, "base64")); }

    // 3. Group A → B on the same binding needs a fresh confirmation; narrowing to private never does; both edit in place without removing the bot.
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => (await e(STATE)).rows[0].picker?.items.length === 2, "list reopened");
    await e(`document.querySelectorAll('${DIALOG} .external-access-group-items input')[1].click()`);
    s = await e(STATE);
    assert(s.rows[0].selected?.includes("oc_beta") && s.rows[0].riskChecked === false && s.save.disabled, `A → B clears the confirmation and blocks Save until re-confirmed: ${JSON.stringify(s.rows[0])}`);
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-risk"] input').click()`);
    const puts2 = host.state.puts.length;
    assert(await clickSave(), "save A→B");
    await waitFor(() => host.state.puts.length === puts2 + 1, "PUT A→B");
    assert(JSON.stringify(host.state.puts.at(-1).feishu_scopes) === JSON.stringify([{ profile: "team-a", scope: { mode: "private_and_group", chat_id: "oc_beta" }, confirm_group: true }]), "A→B delta");
    assert(JSON.stringify(host.state.puts.at(-1).previous.feishu_scopes[0].scope) === JSON.stringify({ mode: "private_and_group", chat_id: "oc_alpha" }), "previous reflects the saved A");
    await waitFor(async () => (await e(STATE)).rows[0].scopeLabel?.includes("研发群"), "label B");
    log("a-to-b", (await e(STATE)).rows[0].scopeLabel);
    await clickRadio("team-a", 0);
    s = await e(STATE);
    assert(!s.rows[0].risk && !s.save.disabled, "narrowing to private needs no confirmation");
    const puts3 = host.state.puts.length;
    assert(await clickSave(), "save narrowing");
    await waitFor(() => host.state.puts.length === puts3 + 1, "PUT narrowing");
    assert(JSON.stringify(host.state.puts.at(-1).feishu_scopes) === JSON.stringify([{ profile: "team-a", scope: { mode: "private_only" } }]), "narrowing delta without confirm");
    await waitFor(async () => (await e(STATE)).rows[0].scopeLabel === "仅私聊", "label back to private");
    log("narrowed", (await e(STATE)).rows[0]);

    // 4. Listing failure: shown with its recovery copy, nothing saved, draft kept; retry works.
    await clickRadio("team-b", 1);
    host.state.groupListFailure = { http: 503, code: "feishu_bot_not_in_group" };
    await e(`${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => (await e(STATE)).rows[1].picker?.alert, "listing failure shown");
    s = await e(STATE);
    assert(s.rows[1].picker.alert.includes("机器人不在这个群里") && s.rows[1].selected === null && s.save.disabled, `failure copy and no selection: ${s.rows[1].picker.alert}`);
    host.state.groupListFailure = null;
    await e(`(() => { const p = ${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-picker"]'); Array.from(p.querySelectorAll('button')).find((b) => b.textContent.trim() === '重试').click(); })()`);
    await waitFor(async () => (await e(STATE)).rows[1].picker?.items.length === 2, "retry listed");
    log("list-recovered", (await e(STATE)).rows[1].picker.items.length);

    // 5. Save-time refusal (422 confirm required): the draft stays, the authoritative binding is intact.
    host.state.nextSaveError = { http: 422, code: "feishu_group_confirm_required" };
    await e(`document.querySelectorAll('${DIALOG} .external-access-group-items input')[0].click()`);
    const puts4 = host.state.puts.length;
    assert(await clickSave() === false, "save disabled while unconfirmed");
    await e(`${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-risk"] input').click()`);
    assert(await clickSave(), "save with confirmation");
    await waitFor(() => host.state.puts.length === puts4 + 1, "PUT sent");
    await waitFor(async () => (await e(STATE)).alert, "refusal shown");
    s = await e(STATE);
    assert(s.alert.includes("确认群受众") && s.rows[1].scopeControl && s.rows[1].selected?.includes("Ops 群"), `refusal copy and draft kept: ${s.alert} ${s.rows[1].selected}`);
    log("save-refused", s.alert);

    // 6. Consent needs a real selected group: combined mode without a group keeps the box disabled and Save disabled.
    await clickRadio("team-a", 1);
    s = await e(STATE);
    assert(s.rows[0].risk && s.rows[0].selected === null && s.rows[0].riskDisabled === true && s.save.disabled, `no group: consent box disabled, Save disabled: ${JSON.stringify(s.rows[0])} ${JSON.stringify(s.save)}`);
    assert(s.rows[0].riskText.includes("先选定一个群"), `copy says choose a group first: ${s.rows[0].riskText}`);
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-risk"] input').click()`); await sleep(80);
    s = await e(STATE);
    assert(s.rows[0].riskChecked === false && s.save.disabled, "a click on the disabled box changes nothing");
    const putsD = host.state.puts.length;
    assert(await clickSave() === false, "Save cannot be clicked without a group");
    log("consent-needs-group", s.rows[0]);
    // back to the saved private scope so the next case starts clean
    await clickRadio("team-a", 0);

    // 7. An unticked binding's stale draft neither blocks nor ships: start an unconfirmed group edit on team-a, then untick team-a.
    await clickRadio("team-a", 1);
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => (await e(STATE)).rows[0].picker?.items.length === 2, "list for stale-draft case");
    await e(`document.querySelectorAll('${DIALOG} .external-access-group-items input')[0].click()`);
    s = await e(STATE);
    assert(s.rows[0].riskChecked === false && s.save.disabled, "unconfirmed group draft blocks Save while team-a is retained");
    await e(`${scopeOf("team-a")}.querySelector('input[name="external-access-feishu"]').click()`);
    s = await e(STATE);
    assert(s.rows[0].checked === false && !s.rows[0].scopeControl && !s.save.disabled, `unticked: scope control hidden and Save usable for the unrelated change: ${JSON.stringify(s.rows[0])} ${JSON.stringify(s.save)}`);
    const putsR = host.state.puts.length;
    assert(await clickSave(), "Save the removal");
    await waitFor(() => host.state.puts.length === putsR + 1, "PUT removal");
    // team-a is gone from the delta; team-b's own still-pending draft may legitimately ride along
    assert(!(host.state.puts.at(-1).feishu_scopes ?? []).some((change) => change.profile === "team-a"), `no scope delta for the binding the draft dropped: ${JSON.stringify(host.state.puts.at(-1).feishu_scopes)}`);
    log("stale-draft-dropped", { profiles: host.state.puts.at(-1).feishu_profiles, scopes: host.state.puts.at(-1).feishu_scopes });
    // re-add team-a from the discovered list (it is no longer a saved binding) for the remaining cases
    await waitFor(async () => (await e(STATE)).rows.length === 1, "removed binding left the saved list");
    await e(`document.querySelector('${DIALOG} .external-access-option input[value="team-a"]')?.click()`);
    const putsRe = host.state.puts.length;
    assert(await clickSave(), "Save the re-add");
    await waitFor(() => host.state.puts.length === putsRe + 1, "PUT re-add");
    await sleep(300);
    log("after-readd", { rows: (await e(STATE)).rows.map((r) => ({ p: r.profile, checked: r.checked, label: r.scopeLabel })), settings: host.state.settings });

    // 8. Page 2 fails once: Retry asks for the same cursor (not page 1), no duplicates, cap not spent.
    await clickRadio("team-b", 1);
    host.state.groupCursors.length = 0;
    host.state.groupPageFailures.p2 = { http: 503, code: "feishu_group_list_unavailable" };
    await e(`${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => rowOf(await e(STATE), "team-b")?.picker?.items.length === 2 && rowOf(await e(STATE), "team-b")?.picker?.loadMore, "page 1 listed");
    await e(`(() => { const p = ${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-picker"]'); Array.from(p.querySelectorAll('button')).find((b) => b.textContent.trim() === '加载更多').click(); })()`);
    await waitFor(async () => rowOf(await e(STATE), "team-b")?.picker?.alert, "page 2 failure shown");
    s = await e(STATE);
    assert(rowOf(s, "team-b").picker.items.length === 2 && !rowOf(s, "team-b").picker.loadMore, `a failed page adds no rows and hides Load more: ${JSON.stringify(rowOf(s, "team-b").picker)}`);
    await e(`(() => { const p = ${scopeOf("team-b")}.querySelector('[data-testid="feishu-group-picker"]'); Array.from(p.querySelectorAll('button')).find((b) => b.textContent.trim() === '重试').click(); })()`);
    await waitFor(async () => rowOf(await e(STATE), "team-b")?.picker?.items.length === 3, "retry listed page 2");
    s = await e(STATE);
    // page 1 was already listed in case 5; here only "Load more" (p2, fails) and "Retry" (p2 again) are requested — never page 1.
    assert(JSON.stringify(host.state.groupCursors) === JSON.stringify(["p2", "p2"]), `cursors: failed p2 then retry p2 — never page 1 again: ${JSON.stringify(host.state.groupCursors)}`);
    assert(new Set(rowOf(s, "team-b").picker.items).size === 3, `no duplicate rows after retry: ${JSON.stringify(rowOf(s, "team-b").picker.items)}`);
    log("retry-same-cursor", host.state.groupCursors);
    await clickRadio("team-b", 0);

    // 9. Keyboard: the scope radios, picker and confirmation are reachable and named; focus stays inside the dialog.
    // Put team-a into group mode with a selected group so the radios, picker, confirmation and close are all in the tab order.
    await clickRadio("team-a", 1);
    await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-group-picker"] > .external-access-group-picker-row > button').click()`);
    await waitFor(async () => rowOf(await e(STATE), "team-a")?.picker?.items.length === 2, "list for keyboard");
    await e(`(() => { const items = ${scopeOf("team-a")}.querySelectorAll('.external-access-group-items input'); items[0].click(); })()`);
    await e(`document.querySelector('${DIALOG} .external-access-heading .icon-button:last-child').focus()`);
    const seen = [];
    for (let i = 0; i < 24; i += 1) {
      await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
      await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
      seen.push(await e(`(() => { const a = document.activeElement; return { inDialog: !!a.closest('${DIALOG}'), tag: a.tagName, name: (a.getAttribute('aria-label') || a.parentElement?.textContent || '').trim().slice(0, 24), outline: getComputedStyle(a).outlineStyle }; })()`));
    }
    log("keyboard-seq", seen.map((x) => `${x.inDialog ? "" : "WRAP:"}${x.tag}:${x.name.slice(0, 18)}`));
    // Chrome's native modal dialog tabs from its last control through the (inert) body once, then back to the dialog itself: that single wrap stop is the platform's, not an escape into the page.
    const escaped = seen.filter((x) => !x.inDialog && !(x.tag === "BODY"));
    assert(escaped.length === 0, `focus never leaves the modal dialog: ${JSON.stringify(escaped)}`);
    assert(seen.some((x) => x.tag === "INPUT" && /接受私聊\/群聊/.test(x.name)) && seen.some((x) => x.tag === "INPUT" && /仅私聊/.test(x.name)), `both scope radios reachable by keyboard: ${JSON.stringify(seen.map((x) => x.name))}`);
    log("keyboard", seen.map((x) => `${x.tag}:${x.name}:${x.outline}`));
    // Narrow: no horizontal overflow inside the dialog.
    const fits = await e(`(() => { const d = document.querySelector('${DIALOG}'); const r = d.getBoundingClientRect(); return { w: r.width, left: r.left, right: r.right, inner: innerWidth, scrollW: d.scrollWidth, clientW: d.clientWidth }; })()`);
    assert(fits.left >= -1 && fits.right <= fits.inner + 1 && fits.scrollW <= fits.clientW + 1, `dialog fits ${WIDTH}: ${JSON.stringify(fits)}`);
    log("fits", fits);
    assert(!host.commands.some((c) => ["turn", "prompt", "submit"].includes(c.type)), "no prompt sent");
    console.log(`PASS feishu-group-scope acceptance language=${LANG} width=${WIDTH} theme=${THEME}`);
  } finally { await browser.close(); await host.close(); }
}

async function classic() {
  // Older Host: no capability flag → no scope control, private label only, PUT unchanged (no scope fields).
  const host = await startHost({ settings: { general_enabled: null, feishu_profiles: ["team-a"] }, scopesSupported: false });
  const browser = await startBrowser(host.url, LANG, WIDTH, THEME);
  const e = (x) => browser.evaluate(x);
  try {
    await waitFor(() => browser.evaluate(`!!(${rowFor("External access")})`), "session list rendered");
    await openPanel(browser, host);
    await e(`document.querySelector('${DIALOG} [role=tab]:nth-child(2)').click()`); await sleep(150);
    const s = await e(STATE);
    assert(s.rows[0].scopeLabel === "仅私聊" && !s.rows[0].scopeControl, `old Host: private label, no control: ${JSON.stringify(s.rows[0])}`);
    // Change something unrelated (uncheck/check team-a) and save: the PUT must not mention scopes at all.
    await e(`${scopeOf("team-a")}.querySelector('input[name="external-access-feishu"]').click()`);
    await e(`${scopeOf("team-a")}.querySelector('input[name="external-access-feishu"]').click()`);
    const before = host.state.puts.length;
    await e(`document.querySelector('${DIALOG} .external-access-option input[value="team-b"]')?.click()`);
    await e(`(() => { const b = Array.from(document.querySelectorAll('${DIALOG} .external-access-actions button')).find((b) => b.classList.contains('primary')); b.click(); })()`);
    await waitFor(() => host.state.puts.length > before, "PUT on old Host");
    const put = host.state.puts.at(-1);
    assert(!("feishu_scopes" in put) && !("feishu_scopes" in put.previous), `old Host PUT has no scope fields: ${JSON.stringify(put)}`);
    assert(put.feishu_profiles.includes("team-b"), "ordinary save still works");
    console.log(`PASS feishu-group-scope classic (old Host) language=${LANG} width=${WIDTH} theme=${THEME}`);
  } finally { await browser.close(); await host.close(); }
}

const which = process.env.FEISHU_CASE || "main";
(which === "classic" ? classic() : main()).catch((error) => {
  const where = String(error?.stack ?? "").split("\n").find((line) => line.includes("feishu-group-scope-acceptance.mjs:") && !line.includes("evaluate")) ?? "";
  console.error(`feishu-group-scope acceptance: FAIL — ${error?.message ?? error} ${where.trim()}`);
  process.exitCode = 1;
});
