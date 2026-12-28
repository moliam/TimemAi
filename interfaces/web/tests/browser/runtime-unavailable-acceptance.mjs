// Runtime outage and MEM quarantine, against the built dist and an
// in-process scripted Host.
//
// ① No self-close: after the Host drops the socket and refuses further
//    upgrades, the page keeps reconnecting with backoff; once three attempts
//    failed the banner reads "temporarily unavailable" with a Retry control.
//    Sixteen seconds later the page is still here (no window.close, no
//    about:blank), Retry is clickable, and once the Host accepts upgrades
//    again the next hello removes the banner.
// ② Never reached: a page loaded while the Host is down shows "Can't
//    connect to Timem" with the terminal hint and Retry, and no reset entry.
// ③ Quarantine banner: a hello that lists quarantined files shows the
//    banner under the runtime banner with details and Copy; Reset opens the
//    dialog (Cancel focused), a wrong name disables the action, a Host
//    mismatch keeps the typed text, the corrected name sends `mem_reset`
//    once; Switch lists every workspace the Host reports, unhealthy ones
//    included and selectable; Hide dismisses for this run and a new hello
//    with files shows it again.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, sleep, waitFor } from "./isolated-chrome.mjs";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distDir = process.env.TIMEM_WEB_DIST ? resolve(process.env.TIMEM_WEB_DIST) : resolve(root, "dist");
const language = process.argv[2] || "zh";
const assert = (condition, message) => { if (!condition) throw new Error(message); };
const WORDS = language === "zh"
  ? { unavailable: "Timem 暂时不可用", never: "无法连接到 Timem", retry: "重试", banner: "部分数据无法读取，已隔离", reset: "重置此工作区", mismatch: "目录名不匹配，请重新输入。", resetAction: "重置工作区", copied: "已复制", hidden: false }
  : { unavailable: "Timem is temporarily unavailable", never: "Can't connect to Timem", retry: "Retry", banner: "Some data couldn't be read and was quarantined", reset: "Reset this workspace", mismatch: "The folder name doesn't match. Try again.", resetAction: "Reset workspace", copied: "Copied", hidden: false };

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
      if (opcode === 0x9) { socket.write(Buffer.concat([Buffer.from([0x8a, payload.length]), payload])); return; }
      if (opcode === 0x1) { try { onJson(JSON.parse(payload.toString("utf8"))); } catch {} }
    }
  });
  // A proper close frame (0x88) then EOF: a bare end() can leave the
  // browser waiting for the TCP close on some stacks.
  return {
    send: (event) => { try { socket.write(encodeFrame(event)); } catch {} },
    close: () => { try { socket.write(Buffer.from([0x88, 0x00])); } catch {} socket.end(); },
  };
}

const now = Date.now();
const idleTurn = { turn_id: "turn-1", state: "finished", created_at_ms: now - 20_000, user_entries: [], events: [], final_answer: "done", completion: { stop_reason: "end_turn" } };
const session = { session_id: "s-a", display_name: "Worker-1", ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-a"] }],
  workers: [{ worker_id: "worker-a", context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null }],
  active_context_id: "context-1", primary_worker_id: "worker-a", attachments: [], roles: [], messages: [], turns: [idleTurn],
  history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null }, accepts_external_input: false };

// A POSIX-legal folder whose name holds a backslash: the Host projects it
// verbatim as `mem_reset_confirm_name`; the client must show and compare it
// as-is (no basename splitting on `/` or `\`).
const MEMORY_DIR = "/home/u/.timem/mem/spaces/qa\\workspace";
const CONFIRM_NAME = "qa\\workspace";
const QUARANTINE = [
  { kind: "session_groups", file: `${MEMORY_DIR}/session_groups.json`, backup_path: `${MEMORY_DIR}/session_groups.json.corrupt-backup-20261228-141500`, message: "session_groups_parse_failed" },
  { kind: "mem_settings", file: `${MEMORY_DIR}/web_mem_settings.json`, backup_path: `${MEMORY_DIR}/web_mem_settings.json.corrupt-backup-20261228-141500`, message: "mem_settings_parse_failed" },
];

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  let hellos = 0;
  let upgrades = 0;
  const knobs = { acceptUpgrades: true, dropPeers: false, diagnostic: [], memStatus: "ok", resetRefusals: [], projectConfirmName: true };
  const mime = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2", ".ttf": "font/ttf", ".svg": "image/svg+xml" };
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
    upgrades += 1;
    if (!knobs.acceptUpgrades) {
      // The Host is down for the WebSocket: the HTTP files still load (a
      // stale tab or a static serve), the socket never opens.
      socket.write("HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
      socket.end();
      return;
    }
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      const reply = (event) => peer.send({ ...event, request_id: command.command_id });
      if (command.type === "mem_reset") {
        if (knobs.resetRefusals.length > 0) {
          const error = knobs.resetRefusals.shift();
          reply({ type: "command_ack", command_id: command.command_id, status: "rejected", error });
          return;
        }
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        // The real Host reloads in place and broadcasts a fresh baseline;
        // the new directory is clean, so no quarantine is listed.
        knobs.diagnostic = []; knobs.memStatus = "ok";
        setTimeout(sendHello, 200);
        return;
      }
      if (command.type === "mem_spaces_list") {
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        reply({ type: "mem_spaces_listed", spaces: [
          { path: "/home/u/.timem/mem/spaces/Good", name: "Good", healthy: true, reason: null, current: false },
          { path: "/home/u/.timem/mem/spaces/qa\\workspace", name: "qa\\workspace", mem_reset_confirm_name: CONFIRM_NAME, healthy: false, reason: "session_index_unreadable", current: true },
          { path: "/home/u/.timem/mem/spaces/Worse", name: "Worse", healthy: false, reason: "mem_settings_unreadable", current: false },
        ] });
        return;
      }
      reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
    });
    if (knobs.dropPeers) { socket.end(); return; }
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    const sendHello = () => {
    const snapshot = {
      server: {
        version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
        supports_session_system_prompt: true, supports_session_create_endpoint: false,
        mem_status: knobs.memStatus,
        ...(knobs.projectConfirmName ? { mem_reset_confirm_name: CONFIRM_NAME } : {}),
        ...(knobs.diagnostic.length > 0 ? { mem_diagnostic: knobs.diagnostic } : {}),
        // Web mode: the Host validates the space path itself as the memory dir
        // (`validate_web_mem_directory`), so `memory_dir` is the workspace
        // folder and its basename is the name the Host compares.
        mem: { space: "Broken Space", data_dir: "/home/u/.timem/mem", space_dir: MEMORY_DIR, memory_dir: MEMORY_DIR, temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false, system_cpu_cap_percent: 0, system_mem_cap_percent: 0, system_cpu_cap_enabled: false, system_mem_cap_enabled: false, resource_caps: { cpu: { enabled: false, percent: 0, kernel: "unsupported", limit: null, reason: null, escalation_required: false }, mem: { enabled: false, percent: 0, kernel: "unsupported", limit: null, reason: null, escalation_required: false }, scope: "process" } },
        runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
        model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
      },
      sessions: [session],
      role_library: { roles: [], groups: [] },
      session_groups: [],
    };
    hellos += 1;
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: eventSeq });
    };
    sendHello();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands, knobs,
    wsState: () => ({ peers: peers.size, hellos, upgrades }),
    dropAll() { for (const peer of peers) peer.close(); },
    close() { for (const peer of peers) peer.close(); return new Promise((resolve) => server.close(resolve)); },
  };
}

const bannerState = () => `(() => { const b = document.querySelector('[data-testid="runtime-banner"]'); return b ? { tone: b.dataset.tone, text: b.textContent, retry: !!b.querySelector('.runtime-banner-retry'), retries: b.querySelectorAll('.runtime-banner-retry').length } : null; })()`;

async function main() {
  const host = await startHost();
  const pageErrors = [];
  const browser = await startBrowser(host.url, pageErrors, language === "zh" ? ["--lang=zh-CN", "--accept-lang=zh-CN"] : ["--lang=en-US", "--accept-lang=en-US"]);
  try {
    // ① Dropped after a good connection: three failed attempts → unavailable.
    await waitFor(() => host.wsState().hellos === 1, "first hello");
    await sleep(300);
    assert((await browser.evaluate(bannerState())) === null, "no banner while connected");
    await browser.evaluate(`document.querySelector('.sidebar-settings-button').click()`);
    const settingsStatus = () => browser.evaluate(`document.querySelector('.settings-runtime-status')?.textContent.trim()`);
    await waitFor(async () => (await settingsStatus()) === (language === "zh" ? "运行时已连接" : "Runtime connected"), "settings connection status uses the current language");
    await browser.evaluate(`[...document.querySelectorAll('.settings-center-nav button')].find(b => b.textContent.trim() === ${JSON.stringify(language === "zh" ? "关于" : "About")}).click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('#about-settings-title')`), "About opens");
    assert((await settingsStatus()) === (language === "zh" ? "运行时已连接" : "Runtime connected"), "About keeps the localized header status");
    await browser.evaluate(`document.querySelector('.settings-center-header .icon-button').click()`);
    host.knobs.acceptUpgrades = false;
    host.dropAll();
    await waitFor(async () => (await browser.evaluate(bannerState()))?.tone === "unavailable", "the unavailable banner after three failed attempts", 20000);
    let state = await browser.evaluate(bannerState());
    assert(state.text.includes(WORDS.unavailable) && state.retry && state.retries === 1, `unavailable banner with one retry: ${JSON.stringify(state)}`);
    // The old 15-second self-close is gone: the page is still here, still
    // reconnecting in the background, and Retry stays clickable.
    await sleep(16_000);
    state = await browser.evaluate(bannerState());
    assert(state !== null && state.tone === "unavailable", `the page is still open after 16 s: ${JSON.stringify(state)}`);
    assert((await browser.evaluate("location.href")) === host.url, "the page did not navigate away");
    assert(await browser.evaluate(`(() => { const b = document.querySelector('.runtime-banner-retry'); return !!b && !b.disabled; })()`), "Retry is still clickable");
    assert(host.wsState().upgrades >= 5, `background reconnecting continued: ${JSON.stringify(host.wsState())}`);
    assert(!(await browser.evaluate(`!!document.querySelector('.modal-backdrop')`)), "no modal covers the page during the outage");
    // The Host is back: Retry reconnects at once and the hello clears the banner.
    host.knobs.acceptUpgrades = true;
    const hellosBefore = host.wsState().hellos;
    await browser.evaluate(`document.querySelector('.runtime-banner-retry').click()`);
    await waitFor(() => host.wsState().hellos === hellosBefore + 1, "Retry reconnects", 8000);
    await waitFor(async () => (await browser.evaluate(bannerState())) === null, "the banner is gone after the hello", 8000);
    assert(host.wsState().peers === 1, `exactly one socket after the retry: ${JSON.stringify(host.wsState())}`);

    // ② Never reached: a fresh page against a down Host.
    host.knobs.acceptUpgrades = false;
    const second = await startBrowser(host.url, pageErrors, language === "zh" ? ["--lang=zh-CN", "--accept-lang=zh-CN"] : ["--lang=en-US", "--accept-lang=en-US"]);
    try {
      await waitFor(async () => (await second.evaluate(bannerState()))?.tone === "never", "the can't-connect banner", 20000);
      const never = await second.evaluate(bannerState());
      assert(never.text.includes(WORDS.never) && never.retry, `never-reached banner: ${JSON.stringify(never)}`);
      assert(await second.evaluate(`!!document.querySelector('[data-testid="runtime-banner"] .runtime-banner-hint')`), "the terminal hint is shown");
      assert(!(await second.evaluate(`!!document.querySelector('.mem-diagnostic-banner, .mem-reset-dialog')`)), "no reset entry when the Host is not listening");
      await sleep(16_000);
      assert((await second.evaluate(bannerState()))?.tone === "never", "still here after 16 s with the Host down");
    } finally { await second.close(); }
    host.knobs.acceptUpgrades = true;

    // ③ Quarantine banner from a hello that lists files (mem_status ok).
    host.knobs.diagnostic = QUARANTINE;
    await browser.evaluate("location.reload()");
    await waitFor(async () => (await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "the quarantine banner", 15000);
    const details = await browser.evaluate(`(() => { const b = document.querySelector('[data-testid="mem-diagnostic-banner"]'); return { role: b.getAttribute('role'), items: b.querySelectorAll('.mem-diagnostic-items li').length, kinds: [...b.querySelectorAll('.mem-diagnostic-kind')].map((e) => e.textContent), path: b.querySelector('.mem-diagnostic-path')?.textContent ?? null, actions: [...b.querySelectorAll('.mem-diagnostic-actions button')].map((e) => e.textContent), composer: !!document.querySelector('textarea:not([disabled])'), resetDialog: !!document.querySelector('.mem-reset-dialog') }; })()`);
    assert(details.role === "status" && details.items === 2 && details.actions.includes(WORDS.reset), `banner content: ${JSON.stringify(details)}`);
    assert(details.path === QUARANTINE[0].backup_path, "the backup path is shown verbatim");
    assert(details.composer, "the composer stays usable under the banner");
    assert(await browser.evaluate(`getComputedStyle(document.querySelector('.mem-diagnostic-path')).userSelect === 'all'`), "the backup path selects as a whole");
    // Copy → Copied. Headless Chrome has no user gesture to lean on, so the
    // harness grants the clipboard permission the way the other copy
    // acceptance scripts do; the page still goes through its own
    // clipboard → execCommand path.
    try { await browser.call("Browser.grantPermissions", { permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"], origin: new URL(host.url).origin }); } catch {}
    await browser.evaluate(`document.querySelector('.mem-diagnostic-copy').click()`);
    await waitFor(async () => (await browser.evaluate(`document.querySelector('.mem-diagnostic-copy')?.textContent ?? ''`)).includes(WORDS.copied), "Copy turns into Copied", 5000);
    // Reset: Cancel focused; a wrong name keeps the action disabled; Enter never confirms.
    await browser.evaluate(`[...document.querySelectorAll('.mem-diagnostic-actions button')].find((b) => b.textContent === ${JSON.stringify(WORDS.reset)}).click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.mem-reset-dialog')`), "the reset dialog opens");
    await waitFor(async () => (await browser.evaluate(`document.activeElement?.classList.contains('secondary')`)) === true, "Cancel holds the default focus", 4000);
    const folder = await browser.evaluate(`document.querySelector('[data-testid="mem-reset-folder"]')?.textContent`);
    assert(folder === CONFIRM_NAME, `the folder name is the Host's projection verbatim: ${JSON.stringify(folder)}`);
    const input = `.mem-reset-dialog input:not([type=checkbox])`;
    const setValue = (value) => `(() => { const i = document.querySelector(${JSON.stringify(input)}); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(i, ${JSON.stringify(value)}); i.dispatchEvent(new Event('input', { bubbles: true })); })()`;
    const resetCount = () => host.commands.filter((c) => c.type === "mem_reset").length;
    await browser.evaluate(setValue("workspace"));
    await sleep(100);
    assert(await browser.evaluate(`document.querySelector('.mem-reset-dialog .decision-actions .danger').disabled`), "the basename-split tail of the name keeps the action disabled");
    await browser.evaluate(`document.querySelector(${JSON.stringify(input)}).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
    await sleep(200);
    assert(resetCount() === 0, "Enter never confirms");
    await browser.evaluate(setValue(folder));
    await sleep(100);
    assert(!(await browser.evaluate(`document.querySelector('.mem-reset-dialog .decision-actions .danger').disabled`)), "the exact name enables the action");
    host.knobs.resetRefusals.push("mem_reset_confirm_mismatch");
    await browser.evaluate(`document.querySelector('.mem-reset-dialog .decision-actions .danger').click()`);
    await waitFor(async () => (await browser.evaluate(`document.querySelector('.mem-reset-dialog .session-delete-status')?.textContent ?? ''`)).includes(WORDS.mismatch), "the Host's mismatch is reported inline", 8000);
    assert((await browser.evaluate(`document.querySelector(${JSON.stringify(input)}).value`)) === folder, "a refusal keeps the typed name");
    assert(resetCount() === 1, `one mem_reset so far: ${resetCount()}`);
    await browser.evaluate(`document.querySelector('.mem-reset-dialog .decision-actions .danger').click()`);
    await waitFor(() => resetCount() === 2, "the corrected retry is sent once", 8000);
    const sent = host.commands.filter((c) => c.type === "mem_reset").at(-1);
    assert(sent.confirm === CONFIRM_NAME && sent.stop_running === undefined, `the command carries the exact name and no stop flag: ${JSON.stringify(sent)}`);
    // The Host's fresh hello ends the pending state and unmounts the banner
    // (no quarantined files in the new workspace), dialog included.
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('.mem-reset-dialog')`)), "the fresh hello closes the reset dialog", 8000);
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "the clean workspace shows no quarantine banner", 8000);
    // Bring the quarantine back for the switch/hide checks (a reload shows it again).
    host.knobs.diagnostic = QUARANTINE; host.knobs.memStatus = "degraded";
    await browser.evaluate("location.reload()");
    await waitFor(async () => (await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "the quarantine banner after the reload", 15000);
    // Switch: every workspace, unhealthy included and selectable; the current one disabled.
    await browser.evaluate(`[...document.querySelectorAll('.mem-diagnostic-actions button')].find((b) => b.textContent === ${JSON.stringify(language === "zh" ? "切换到其他工作区" : "Switch to another workspace")}).click()`);
    await waitFor(async () => (await browser.evaluate(`document.querySelectorAll('.mem-spaces-list li').length`)) === 3, "three workspaces listed", 8000);
    const rows = await browser.evaluate(`[...document.querySelectorAll('.mem-space-row')].map((r) => ({ name: r.querySelector('.mem-space-name').textContent, disabled: r.disabled, current: r.getAttribute('aria-current'), unhealthy: r.querySelector('.mem-space-unhealthy')?.textContent ?? null }))`);
    assert(rows[0].name === "Good" && !rows[0].disabled, `a healthy one is selectable: ${JSON.stringify(rows)}`);
    assert(rows[1].name === "qa\\workspace" && rows[1].disabled && rows[1].current === "true", `the current one is disabled: ${JSON.stringify(rows)}`);
    assert(rows[2].name === "Worse" && !rows[2].disabled && !!rows[2].unhealthy, `an unhealthy one is listed with its reason and stays selectable: ${JSON.stringify(rows)}`);
    await browser.evaluate(`document.querySelector('.mem-spaces-dialog .decision-actions .secondary').click()`);
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('.mem-spaces-dialog')`)), "the picker closes on Cancel");
    assert(host.commands.filter((c) => c.type === "mem_switch").length === 0, "Cancel switches nothing");
    // Hide is per connection, not remembered across reconnects: the Host
    // closes the real socket (same document, no reload), the client
    // reconnects on its own and the next hello still lists one file — the
    // banner must come back. (A reload showing it again is the trivial case.)
    await browser.evaluate(`document.querySelector('.mem-diagnostic-head .icon-button').click()`);
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "Hide removes the banner");
    const hellosBeforeHideReconnect = host.wsState().hellos;
    host.knobs.diagnostic = [QUARANTINE[1]];
    host.dropAll();
    await waitFor(() => host.wsState().hellos === hellosBeforeHideReconnect + 1, "the client reconnected by itself (same document)", 20000);
    await waitFor(async () => (await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "a same-document reconnect whose hello lists a file shows the banner again", 8000);
    const afterReconnect = await browser.evaluate(`document.querySelectorAll('.mem-diagnostic-items li').length`);
    assert(afterReconnect === 1, `the reconnected banner shows the hello's own list: ${afterReconnect}`);
    // An empty list on the next hello keeps it away through the derived condition.
    host.knobs.diagnostic = [];
    const hellosBeforeClean = host.wsState().hellos;
    host.dropAll();
    await waitFor(() => host.wsState().hellos === hellosBeforeClean + 1, "reconnected with a clean list", 20000);
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "an empty list shows no banner", 8000);
    // An older Host projects no confirmation name: the dialog says so and
    // refuses the reset instead of guessing a name from a path.
    host.knobs.projectConfirmName = false;
    host.knobs.diagnostic = QUARANTINE;
    host.knobs.memStatus = "degraded";
    await browser.evaluate("location.reload()");
    await waitFor(async () => (await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "the banner with an older Host", 15000);
    await browser.evaluate(`[...document.querySelectorAll('.mem-diagnostic-actions button')].find((b) => b.textContent === ${JSON.stringify(WORDS.reset)}).click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.mem-reset-dialog')`), "the reset dialog opens without a projected name");
    assert(await browser.evaluate(`document.querySelector(${JSON.stringify(input)}).disabled && document.querySelector('.mem-reset-dialog .decision-actions .danger').disabled`), "without the Host's name the input and the action stay disabled");
    assert((await browser.evaluate(`document.querySelector('[data-testid="mem-reset-folder"]')?.textContent ?? ''`)).includes(language === "zh" ? "无法从 Timem 获取工作区名称" : "unavailable from Timem"), "the dialog explains why");
    assert(resetCount() === 2, `nothing is sent without the name: ${resetCount()}`);
    await browser.evaluate(`document.querySelector('.mem-reset-dialog .icon-button').click()`);
    await waitFor(async () => !(await browser.evaluate(`!!document.querySelector('.mem-reset-dialog')`)), "the dialog closes on its close button");
    host.knobs.projectConfirmName = true;
    // The name is back: one reload for the 320px geometry check.
    await browser.evaluate("location.reload()");
    await waitFor(async () => (await browser.evaluate(`!!document.querySelector('[data-testid="mem-diagnostic-banner"]')`)), "a reload shows it again while files are listed", 15000);
    // 320px: one column, no horizontal scroll.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 320, height: 800, deviceScaleFactor: 1, mobile: true });
    await sleep(400);
    const geometry = await browser.evaluate(`(() => ({ scroll: document.documentElement.scrollWidth, client: document.documentElement.clientWidth, actions: [...document.querySelectorAll('.mem-diagnostic-actions button')].map((b) => Math.round(b.getBoundingClientRect().width)), banner: Math.round(document.querySelector('[data-testid="mem-diagnostic-banner"]').getBoundingClientRect().width) }))()`);
    assert(geometry.scroll <= geometry.client, `no horizontal scroll at 320px: ${JSON.stringify(geometry)}`);
    assert(geometry.actions.length === 3 && geometry.actions.every((w) => w >= geometry.banner - 30), `actions stack full width at 320px: ${JSON.stringify(geometry)}`);
    await browser.call("Emulation.clearDeviceMetricsOverride");
    // Chrome logs the scripted 503 handshakes as console errors; they are
    // the outage this test creates, not a page defect.
    const realErrors = pageErrors.filter((e) => !/^Failed to load resource/.test(e) && !/WebSocket handshake: Unexpected response code: 503/.test(e));
    assert(realErrors.length === 0, `page errors: ${JSON.stringify(realErrors)}`);
    console.log(`PASS runtime outage + MEM quarantine (${language}): no self-close after 16 s, Retry reconnects, never-reached state without reset, quarantine banner with details/copy, reset dialog (Cancel focused, Enter inert, exact name, mismatch keeps input, mem_reset sent once per submit), workspace list with unhealthy selectable, hide per connection (same-document reconnect shows it again, empty list does not), 320px single column`);
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error); process.exit(1); });
