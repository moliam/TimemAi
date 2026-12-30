// Feishu group settings on the bundled Web app, with a loopback fixture Host.
// No Feishu CLI, live connection or permission setup is used by this gate.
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
const HEIGHT = Number(process.env.FEISHU_HEIGHT || (WIDTH <= 480 ? 560 : 900));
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
    ...(state.multiSupported ? { feishu_multi_group_supported: true } : {}),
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

async function startHost({ recovery = [], supportsExternalAccess = true, settings = { general_enabled: null, feishu_profiles: [] }, scopesSupported = true, multiSupported = scopesSupported } = {}) {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  const state = { recoveryStarts: [], claims: 0, settings, puts: [], gets: 0, nextConflict: false, memEpoch: 7, teamBStarts: false, probes: [], probeOutcomes: [], claimItems: null, connectRunning: true,
    scopesSupported, multiSupported, groupWait: {}, groupLists: [], groupCursors: [], groupPages: {}, groupPageFailures: {}, groupListFailure: null, nextSaveError: null };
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
        if (state.groupWait[token]) await state.groupWait[token];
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
            state.settings = state.nextConflict;
            state.nextConflict = false;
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
            const ids = (scope) => scope?.chat_ids ?? (scope?.chat_id ? [scope.chat_id] : []);
            const before = ids(scopes[change.profile]);
            const selected = ids(change.scope);
            if (change.scope.mode === "private_and_groups" && !state.multiSupported) return json(response, 422, { error: "json_invalid_field" });
            const adding = selected.some(id => !before.includes(id));
            if (adding && change.confirm_group !== true) return json(response, 422, { error: "feishu_group_confirm_required" });
            assert(!("group_name" in change.scope) && !("group_names" in change.scope), "display metadata is not wire authority");
            const rows = Object.values(state.groupPages).flatMap(page => page?.groups ?? []);
            const name = (id) => rows.find(g => g.chat_id === id)?.name;
            scopes[change.profile] = { ...change.scope, ...(change.scope.mode === "private_and_group" ? { group_name: name(change.scope.chat_id) ?? null }
              : change.scope.mode === "private_and_groups" ? { group_names: Object.fromEntries(selected.filter(name).map(id => [id, name(id)])) } : {}) };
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
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?${encodeURIComponent("about:blank")}`, { method: "PUT" })).json();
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
    await call("Emulation.setDeviceMetricsOverride", { width, height: HEIGHT, deviceScaleFactor: 1, mobile: false });
    await call("Page.navigate", { url });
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
const GROUPS = `${DIALOG}.external-access-groups`;
const SCROLL = `${GROUPS} .external-access-groups-scroll`;
const LIST = `${SCROLL} .external-access-group-items`;
const ALL = `${GROUPS} [data-testid="feishu-group-all"]`;
const DONE = `${GROUPS} .external-access-group-actions .primary`;
const RISK = `${GROUPS} [data-testid="feishu-group-risk"] input`;
const SAVE = `${DIALOG}:not(.external-access-groups) .external-access-actions .primary`;
const groupRow = (id) => `${LIST} input[value="${id}"]`;
const s = JSON.stringify;
const click = (browser, query) => browser.evaluate(`document.querySelector(${s(query)}).click()`);
const visible = (browser, query) => browser.evaluate(`!!document.querySelector(${s(query)})?.getClientRects().length`);
const esc = async (browser) => {
  const key = { key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 };
  await browser.call("Input.dispatchKeyEvent", { type: "keyDown", ...key });
  await browser.call("Input.dispatchKeyEvent", { type: "keyUp", ...key });
};
const checked = (browser, query) => browser.evaluate(`!!document.querySelector(${s(query)})?.checked`);
const allState = (browser) => browser.evaluate(`(() => { const a = document.querySelector(${s(ALL)}); return a && [a.checked, a.indeterminate, a.disabled]; })()`);
const assertEqual = (actual, expected, note) => assert(s(actual) === s(expected), `${note}: ${s(actual)} != ${s(expected)}`);

async function main() {
  const host = await startHost({ settings: { general_enabled: null, feishu_profiles: ["team-a", "team-b"], scopes: { "team-b": { mode: "private_and_group", chat_id: "oc_saved", group_name: "Old group" } } } });
  const browser = await startBrowser(host.url, LANG, WIDTH, THEME);
  const e = browser.evaluate;
  const open = async (profile) => {
    await e(`${scopeOf(profile)}.querySelector('.external-access-group-entry').click()`);
    await waitFor(() => visible(browser, GROUPS), "group page replaced settings");
  };
  const done = () => click(browser, DONE);
  const save = () => click(browser, SAVE);
  const waitForSave = () => waitFor(() => e(`(() => { const btn = document.querySelector(${s(SAVE)}); return btn?.disabled && !btn.querySelector('.spin') && !document.querySelector('${DIALOG} .external-access-error'); })()`), "save completed and no pending changes");
  const snapshotStyle = `(async () => {
    const d = document.querySelector(${s(GROUPS)}), main = document.querySelector(${s(SCROLL)}), footer = d.querySelector('.external-access-group-actions');
    const before = footer.getBoundingClientRect(); main.scrollTop = main.scrollHeight;
    await new Promise(requestAnimationFrame);
    const after = footer.getBoundingClientRect(), r = d.getBoundingClientRect();
    return { footer: before.top === after.top && after.bottom <= innerHeight && after.top >= r.top, scrolled: main.scrollTop > 0,
      size: r.left >= 0 && r.right <= innerWidth && d.scrollWidth === d.clientWidth && main.scrollWidth === main.clientWidth && r.top >= 0 && r.bottom <= innerHeight,
      ordinaryHidden: !d.querySelector('.external-access-tabs').getClientRects().length, modals: document.querySelectorAll('dialog[open]').length };
  })()`;
  const capture = async (phase) => {
    const view = await e(`(() => {
      const dialog = document.querySelector('${DIALOG}'), r = dialog.getBoundingClientRect();
      const body = dialog.querySelector('.external-access-groups-scroll');
      const clip = body?.getBoundingClientRect();
      const rows = [...(body?.querySelectorAll('.external-access-group-items li') ?? [])].filter(row => {
        const box = row.getBoundingClientRect(); return box.top >= clip.top && box.bottom <= clip.bottom;
      });
      const compact = (node) => node?.innerText?.replace(/\\s+/g, ' ').trim() ?? '';
      const visibleWords = (selector) => [...dialog.querySelectorAll(selector)].filter(node => node.getClientRects().length && !node.classList.contains('sr-only')).map(compact);
      return { modal: [r.width, r.height], listHeight: body?.clientHeight ?? 0, visibleRows: rows.length,
        names: rows.slice(0, 4).map(compact), panes: visibleWords('.external-access-groups-heading, .external-access-group-filter, .external-access-group-actions'),
        search: dialog.querySelector('input[type=search]')?.placeholder,
        parent: visibleWords('.external-access-bindings, .external-access-feishu-section, .external-access-appid, .external-access-ask-button, .external-access-panel fieldset > p'),
        status: visibleWords('.external-access-groups-scroll p'),
        footerBottom: dialog.querySelector('.external-access-group-actions')?.getBoundingClientRect().bottom,
        riskBoxes: dialog.querySelectorAll('[data-testid=feishu-group-risk]').length };
    })()`);
    console.log(`VIEW ${phase} ${s(view)}`);
    if (SHOTS) {
      await mkdir(SHOTS, { recursive: true });
      const shot = await browser.call("Page.captureScreenshot", { format: "png" });
      await writeFile(join(SHOTS, `feishu-${phase}-${LANG}-${WIDTH}-${THEME}.png`), Buffer.from(shot.data, "base64"));
    }
    return view;
  };
  const selectSearch = (text) => e(`(() => {
    const search = document.querySelector('${GROUPS} input[type="search"]');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, ${s(text)});
    search.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  const pages = [null, "p2", "p3", "p4"];
  const rows = [{ chat_id: "oc_zeta", name: "Only searchable match" }, { chat_id: "oc_Alpha", name: "Same name" }, { chat_id: "oc_Beta", name: "Same name" }, ...Array.from({ length: 62 }, (_, i) => ({ chat_id: `oc_batch_${i}`, name: `Group ${i} ${i === 2 ? "狭长群名".repeat(32) : ""}` }))];
  const ids = rows.map(row => row.chat_id).sort();
  try {
    await waitFor(() => e(`!!(${rowFor("External access")})`), "session list rendered");
    pages.forEach((cursor, i) => { host.state.groupPages[cursor ?? ""] = { groups: rows.slice(i * 20, (i + 1) * 20), next_page_token: pages[i + 1] ?? null }; });
    await openPanel(browser, host);
    await click(browser, `${DIALOG} [role=tab]:nth-child(2)`);
    assert(host.state.groupLists.length === 0 && host.state.puts.length === 0, "ordinary settings do not discover or save on open");
    await capture("settings");
    assert(await e(`!!${scopeOf("team-a")}.querySelector('.external-access-dot.listening')`), "scope is editable while listening");
    assert(await e(`${scopeOf("team-a")}.querySelector('[data-testid="feishu-scope-label"]').textContent`) === (LANG === "zh" ? "仅私聊" : "Private only"), "private-only default");

    host.state.groupPageFailures.p2 = { http: 503, code: "feishu_group_list_unavailable" };
    await open("team-a");
    assert(await e(`document.activeElement.matches('${GROUPS} h2')`), "entering the view focuses its heading");
    await waitFor(() => visible(browser, `${SCROLL} [role="alert"]`), "page two failure is visible");
    assertEqual(await allState(browser), [false, false, true], "failure leaves All unavailable");
    assert(!(await visible(browser, RISK)), "default does not show audience confirmation");
    await click(browser, groupRow("oc_Alpha"));
    assertEqual(await allState(browser), [false, true, true], "an incomplete list allows individual selection, not All");
    await click(browser, groupRow("oc_Alpha"));
    await click(browser, `${SCROLL} .external-access-group-progress button`);
    await waitFor(async () => (await allState(browser))?.[2] === false, "retry finishes the full 4-page discovery");
    assertEqual(host.state.groupCursors, [null, "p2", "p2", "p3", "p4"], "retry resumes at failed cursor, beyond the old three-page cap");
    const defaultView = await capture("default");
    assert(defaultView.riskBoxes === 0 && defaultView.status.length === 0 && defaultView.visibleRows >= 5, `default leaves room for the list, not instruction blocks: ${s(defaultView)}`);
    const rowText = (id) => e(`document.querySelector(${s(groupRow(id))}).closest('li').innerText`);
    assert(!(await rowText("oc_zeta")).includes("oc_zeta"), "ordinary group name does not carry a long ID");
    assert((await rowText("oc_Alpha")).includes("oc_Alpha") && (await rowText("oc_Beta")).includes("oc_Beta"), "duplicate names have distinct visible IDs");
    const idsButton = `${GROUPS} .external-access-group-ids`;
    await click(browser, idsButton);
    assert((await rowText("oc_zeta")).includes("oc_zeta"), "ID display is opt-in and works for ordinary rows");
    await click(browser, idsButton);
    await click(browser, groupRow("oc_Alpha"));
    await waitFor(async () => (await allState(browser))?.[1] === true, "indeterminate after selecting one row");
    const addedView = await capture("added");
    assert(addedView.riskBoxes === 1 && addedView.visibleRows >= 4 && addedView.listHeight < defaultView.listHeight && addedView.footerBottom <= HEIGHT, `one conditional risk still leaves list and actions visible: ${s(addedView)}`);
    const filter = `${GROUPS} .external-access-group-filter input:not([data-testid])`;
    await click(browser, filter);
    assertEqual(await e(`Array.from(document.querySelectorAll(${s(`${LIST} input`)}), node => node.value)`), ["oc_Alpha"], "selected-only filters without changing the selection");
    await click(browser, filter);
    const layout = await e(snapshotStyle);
    assert(layout.size && layout.footer && layout.scrolled && layout.ordinaryHidden && layout.modals === 1, `one native dialog, only body scrolls, fixed footer: ${s(layout)}`);
    await selectSearch("Only searchable");
    assertEqual(await e(`Array.from(document.querySelectorAll(${s(`${LIST} input`)}), node => node.value)`), ["oc_zeta"], "search shows only the matching group");
    // Actual keyboard Space on the native indeterminate checkbox, not a synthetic change event.
    await e(`document.querySelector(${s(ALL)}).focus()`);
    for (const type of ["keyDown", "keyUp"]) await browser.call("Input.dispatchKeyEvent", { type, key: " ", code: "Space", windowsVirtualKeyCode: 32 });
    assertEqual(await allState(browser), [true, false, false], "Space selects all including unfiltered pages");
    assert((await e(`document.querySelector('${GROUPS} [data-testid="feishu-group-count"]').textContent`)).includes(String(rows.length)), "selected count includes every page");
    assert(await e(`document.querySelector(${s(DONE)}).disabled`), "additions need fresh informed confirmation");
    assert(await e(`document.getElementById(document.querySelector(${s(RISK)}).getAttribute('aria-describedby'))?.textContent.includes('Agent')`), "confirmation links to its explanation");
    await click(browser, RISK);
    await click(browser, ALL);
    assertEqual(await allState(browser), [false, false, false], "unchecking All clears the whole cohort");
    await click(browser, ALL);
    assert(await e(`document.querySelector(${s(DONE)}).disabled`), "changing draft clears consent");
    await click(browser, RISK);
    await done();
    assert(host.state.puts.length === 0, "Done only updates local settings draft");
    assert(await e(`${scopeOf("team-a")}.querySelector('.external-access-group-entry') === document.activeElement`), "returns focus to the originating binding");
    assert(await e(`!!${scopeOf("team-a")}.querySelector('.external-access-dot.listening')`), "unsaved scope leaves listener running");
    for (const [http, code, message] of [[503, "feishu_group_list_unavailable", /权限|permission/i], [429, "external_access_busy", /稍后|shortly/i], [413, "feishu_bindings_limit", /大小|large/i], [422, "feishu_group_limit", /200/], [409, "feishu_profile_mismatch", /不一致|does not match/i]]) {
      host.state.nextSaveError = { http, code };
      const reads = host.state.gets;
      await save();
      await waitFor(async () => message.test(await e(`document.querySelector('${DIALOG} .external-access-error')?.textContent ?? ''`)), `${code} actionable save error`);
      assert(host.state.gets === reads && host.state.settings.scopes["team-a"] === undefined && await e(`!document.querySelector(${s(SAVE)}).disabled`), `failed ${code} preserves draft/authority and permits deliberate retry`);
    }
    await save(); await waitForSave();
    assertEqual(host.state.puts.at(-1).feishu_scopes, [{ profile: "team-a", scope: { mode: "private_and_groups", chat_ids: ids }, confirm_group: true }], "one canonical explicit multi-group PUT, no wildcard or names");
    assertEqual(host.state.puts.at(-1).previous.feishu_scopes, [{ profile: "team-a", scope: { mode: "private_only" } }, { profile: "team-b", scope: { mode: "private_and_group", chat_id: "oc_saved" } }], "complete authoritative previous scope strip names");
    assert(await e(`!!${scopeOf("team-a")}.querySelector('.external-access-dot.saved') && !!${scopeOf("team-a")}.querySelector('.external-access-connect')`), "saved scope requires explicit reconnect");
    assertEqual(host.state.recoveryStarts, [], "saving did not auto-connect");
    const offeredScope = { ...host.state.settings.scopes["team-a"], group_names: { ...host.state.settings.scopes["team-a"].group_names, oc_Alpha: "Same name", oc_Beta: "Same name" } };
    delete offeredScope.group_names.oc_zeta;
    host.state.claimItems = [{ session_id: SESSION, display_name: "External access", profile: "team-a", app_id: "cli_aaaa", general: false, feishu: true, owner: "Alice", scope: offeredScope }];
    await e(`${scopeOf("team-a")}.querySelector('.external-access-connect').click()`);
    await waitFor(() => visible(browser, '.external-access-recovery-dialog[open] .external-access-recovery-scope'), "Connect summarizes saved scope");
    assert((await e(`document.querySelector('.external-access-recovery-dialog [data-testid="recovery-scope"]').textContent`)).includes(String(ids.length)), "recovery shows the current group count");
    await click(browser, ".external-access-recovery-groups summary");
    const disclosed = await e(`Array.from(document.querySelectorAll('.external-access-recovery-groups[open] li'), el => {
      const content = el.innerText.split('\\n'); return el.getClientRects().length ? content : [];
    })`);
    assertEqual(disclosed.map(row => row.at(-1)), ids, "every saved ID is disclosed before Start");
    assert(disclosed.some(row => row[0] === "Same name" && row[1] === "oc_Alpha") && disclosed.some(row => row[0] === "Same name" && row[1] === "oc_Beta"), "recovery disambiguates identical names");
    assert(disclosed.some(row => row.length === 1 && row[0] === "oc_zeta"), "unknown names use ID only");
    await click(browser, ".external-access-recovery-dialog .decision-actions .primary");
    await waitFor(() => host.state.recoveryStarts.length === 1, "explicit Connect issued one Start");
    assertEqual(host.state.recoveryStarts[0].feishu_scope, { mode: "private_and_groups", chat_ids: ids }, "Start echoes same explicit IDs, no names");
    await esc(browser);
    await waitFor(async () => !(await visible(browser, '.external-access-recovery-dialog[open]')), "recovery closed");

    // Failure cannot discard existing groups. Narrow them even when no list is available.
    host.state.groupListFailure = { http: 503, code: "feishu_group_list_unavailable" };
    await open("team-b");
    await waitFor(() => visible(browser, `${SCROLL} [role="alert"]`), "discovery unavailable for a saved binding");
    assert(await checked(browser, groupRow("oc_saved")), "saved selection stays visible/removable");
    await click(browser, groupRow("oc_saved"));
    await e(`document.querySelector('${GROUPS} h2').focus()`);
    await esc(browser);
    await waitFor(() => visible(browser, `${GROUPS} .external-access-groups-discard`), "Escape prompts before throwing away changed selection");
    assert(await e(`document.activeElement.matches('${GROUPS} .external-access-groups-layout > footer button.primary')`), "discard initially focuses Keep editing");
    await click(browser, `${GROUPS} .external-access-groups-layout > footer button.secondary`);
    assert(await e(`document.querySelector(${s(SAVE)}).disabled`), "discard did not write a parent draft");
    await open("team-b");
    assert(await checked(browser, groupRow("oc_saved")), "discard preserves the old selection on reopen");
    await click(browser, groupRow("oc_saved"));
    assert(!(await visible(browser, RISK)), "narrowing doesn't ask for expansion consent");
    await done(); await save(); await waitForSave();
    assertEqual(host.state.puts.at(-1).feishu_scopes, [{ profile: "team-b", scope: { mode: "private_only" } }], "clear means private-only and no consent required");

    // An older scalar round-trip still uses private_and_group; a loop can't become complete.
    host.state.groupListFailure = null;
    host.state.groupPages["p2"].next_page_token = "p2";
    await open("team-b");
    await waitFor(() => visible(browser, `${SCROLL} [role="alert"]`), "loop is identified as incomplete");
    assertEqual(await allState(browser), [false, false, true], "loop never allows bulk selection");
    await click(browser, groupRow("oc_Beta"));
    await click(browser, RISK); await done(); await save(); await waitForSave();
    assertEqual(host.state.puts.at(-1).feishu_scopes, [{ profile: "team-b", scope: { mode: "private_and_group", chat_id: "oc_Beta" }, confirm_group: true }], "one selected chat uses unchanged scalar wire");

    // An aborted pagination and a late response are inert after leaving the view.
    host.state.groupPages["p2"].next_page_token = "p3";
    let release;
    host.state.groupWait.p2 = new Promise(resolve => { release = resolve; });
    const before = host.state.groupLists.length;
    await open("team-b");
    await waitFor(() => host.state.groupLists.length === before + 2, "page two request held by fixture");
    await click(browser, `${SCROLL} .external-access-group-progress button`);
    assertEqual(await allState(browser), [false, true, true], "paused discovery doesn't alter selection or authorize All");
    await e(`document.querySelector('${GROUPS} h2').focus()`);
    await esc(browser);
    release();
    delete host.state.groupWait.p2;
    await waitFor(() => visible(browser, SAVE), "closing clean chooser returns to settings");
    assert(host.state.groupLists.length === before + 2, "cancelled read did not continue to the next page");
    console.log(`PASS feishu-group-scope acceptance language=${LANG} width=${WIDTH} height=${HEIGHT} theme=${THEME}`);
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
    assert(await e(`!${scopeOf("team-a")}.querySelector('.external-access-group-entry') && ${scopeOf("team-a")}.querySelector('[data-testid="feishu-scope-label"]').textContent === ${JSON.stringify(LANG === "zh" ? "仅私聊" : "Private only")}`), "old Host: private label, no group control");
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
