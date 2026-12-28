// Team roles edit acceptance: inside the member dialog of an existing team,
// team-defined roles can be created (with guidance and members), renamed and
// removed in the same atomic submission as the roster; built-in roles have no
// edit affordance; a removal the Host refuses leaves the draft in place; the
// projection refreshes roles, keeps member display names and labels archived
// rows of a removed role with the Host's snapshot.
// Env: ROLES_LANG zh|en, ROLES_WIDTH px, ROLES_THEME dark|light, TIMEM_WEB_DIST,
// TIMEM_WEB_SHOTS. Runs the built dist through a scripted host.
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
const roleInUseReason = /将该角色的成员移出团队|remove its members from the team/;
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  let last;
  while (Date.now() < deadline) {
    try { last = await check(); if (last) return last; } catch (error) { last = error.message; }
    await sleep(100);
  }
  throw new Error(`timed out: ${message} (last ${JSON.stringify(last)})`);
}



const GROUP = "team-roles";
const SESSIONS = {
  admin: "s-admin", reviewer: "s-reviewer", scribe: "s-scribe", extra: "s-extra",
};
const ROLES = [{ id: "r_a", name: "审阅者", duty: "审代码与方案" }, { id: "r_b", name: "记录员", duty: "写纪要并归档" }];
const worker = (state = "ready") => ({ worker_id: `w-${Math.random().toString(36).slice(2, 8)}`, context_id: "c", display_name: "P", ordinal: 0, state, parent_worker_id: null });
const session = (id, name, teamRole, index) => ({
  session_id: id, display_name: name, ordinal: 0, group_id: GROUP, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "c", current_dir: "/work", worker_ids: ["w"] }], workers: [worker()],
  active_context_id: "c", primary_worker_id: "w", attachments: [], roles: [], messages: [], turns: [], history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
  ...(teamRole ? { team_role: teamRole, team_index: index } : {}),
});
function makeGroups() {
  return [{ id: GROUP, name: "角色团队", version: 3, lead_session_id: SESSIONS.admin, roles: ROLES.map((r) => ({ ...r })),
    members: [
      { session_id: SESSIONS.admin, display_name: "管理员-1", role: "admin", index: 1 },
      { session_id: SESSIONS.reviewer, display_name: "审阅者-1", role: "custom:r_a", role_name: "审阅者", index: 1 },
      { session_id: SESSIONS.scribe, display_name: "记录员-1", role: "custom:r_b", role_name: "记录员", index: 1, archived: true },
    ] }];
}
function makeSnapshot() {
  return {
    server: { version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }] },
    sessions: [session(SESSIONS.admin, "管理员-1", "admin", 1), session(SESSIONS.reviewer, "审阅者-1", "custom:r_a", 1), session(SESSIONS.scribe, "记录员-1", "custom:r_b", 1), session(SESSIONS.extra, "散员", null)],
    role_library: { roles: [], groups: [] }, session_groups: makeGroups(),
  };
}
function encodeFrame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  // The long-turn hello snapshot exceeds 64 KiB, so the 64-bit length form is required.
  if (payload.length < 65_536) {
    const header = Buffer.alloc(4);
    header[0] = 0x81; header[1] = 126; header.writeUInt16BE(payload.length, 2);
    return Buffer.concat([header, payload]);
  }
  const header = Buffer.alloc(10);
  header[0] = 0x81; header[1] = 127; header.writeBigUInt64BE(BigInt(payload.length), 2);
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
  const refusals = [];
  let eventSeq = 0;
  let groups = makeGroups();
  // A role created by the edit gets fresh members; the scripted Host keeps a
  // counter so the ids never collide with the fixture ones.
  let created = 0;
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const broadcast = (event) => { const seq = ++eventSeq; for (const peer of peers) peer.send({ type: "semantic_event", event_seq: seq, event }); };
  // Mirrors the Host's order: create, then update, then role remove, each
  // judged against the roster as it stands after the whole submission.
  const applyRoles = (group, roles) => {
    for (const role of roles.create ?? []) {
      const id = `r_new_${++created}`;
      group.roles.push({ id, name: role.name, duty: role.duty });
      for (let i = 0; i < role.count; i += 1) {
        const sessionId = `s-${id}-${i}`;
        group.members.push({ session_id: sessionId, display_name: `${role.name}-${i + 1}`, role: `custom:${id}`, role_name: role.name, index: i + 1 });
      }
    }
    for (const edit of roles.update ?? []) {
      const role = group.roles.find((r) => r.id === edit.id);
      if (!role) throw new Error("session_group_role_unknown");
      if (edit.name !== undefined) role.name = edit.name;
      if (edit.duty !== undefined) role.duty = edit.duty;
      // An active member's label follows a rename; an archived one keeps the name it left with.
      for (const member of group.members) if (member.role === `custom:${role.id}`) member.role_name = role.name;
    }
    for (const id of roles.remove ?? []) {
      const role = group.roles.find((r) => r.id === id);
      if (!role) throw new Error("session_group_role_unknown");
      if (group.members.some((m) => m.role === `custom:${id}` && !m.archived)) throw new Error("session_group_role_in_use");
      group.roles = group.roles.filter((r) => r.id !== id);
    }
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
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      const reply = (event) => peer.send({ ...event, request_id: command.command_id });
      // Like the real Host: `accepted` first, the typed result (or the
      // refusal) follows; a client that treats the ACK as the result loses it.
      const ackThen = (result) => {
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        setTimeout(result, 80);
      };
      if (command.type === "session_group_member_update") {
        const refusal = refusals.find((entry) => JSON.stringify(command).includes(entry.match));
        if (refusal) { reply({ type: "command_ack", command_id: command.command_id, status: "rejected", error: refusal.error }); return; }
        const next = structuredClone(groups);
        const group = next.find((g) => g.id === command.group_id);
        try {
          for (const session_id of command.remove ?? []) {
            const member = group.members.find((m) => m.session_id === session_id);
            if (!member) throw new Error("session_group_member_unknown");
            member.archived = true;
          }
          applyRoles(group, command.roles ?? {});
          for (const [role, count] of Object.entries(command.add?.custom ?? {})) {
            for (let i = 0; i < count; i += 1) group.members.push({ session_id: `s-${role}-${i}`, display_name: `${role}-${i + 1}`, role: `custom:${role}`, role_name: group.roles.find((r) => r.id === role)?.name, index: i + 1 });
          }
        } catch (error) { reply({ type: "command_ack", command_id: command.command_id, status: "rejected", error: error.message }); return; }
        groups = next;
        ackThen(() => { reply({ type: "session_group_member_result", group_id: command.group_id }); broadcast({ type: "session_groups_updated", groups }); });
      }
    });
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: { ...makeSnapshot(), session_groups: structuredClone(groups) }, event_cursor: eventSeq, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands, refusals,
    groups: () => groups,
    broadcast,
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
async function startBrowser(url, language, width, theme) {
  const profile = await mkdtemp(join(tmpdir(), "timem-choice-card-"));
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
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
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
    await call("Runtime.enable"); await call("Page.enable"); await call("Emulation.setFocusEmulationEnabled", { enabled: true });
    // Locale and theme before the app loads; then the viewport under test.
    await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem('timem-web-locale-v1', ${JSON.stringify(language)}); localStorage.setItem('timem-web-appearance-v1', JSON.stringify({ theme: ${JSON.stringify(theme)} }));` });
    await call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
    await call("Page.navigate", { url });
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (message.method === "Runtime.exceptionThrown") process.stderr.write(`PAGE_ERROR ${message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text}\n`);
    });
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



const snapshotState = `(() => {
  const dialog = document.querySelector('dialog.team-members[open]');
  const rolesSection = dialog?.querySelector('[data-testid="team-members-roles"]');
  const roleRows = [...(rolesSection?.querySelectorAll('[data-testid="team-members-role"]') ?? [])].map((row) => ({ id: row.getAttribute('data-role-id'), label: row.getAttribute('aria-label'), removed: row.hasAttribute('data-removed'), name: row.querySelector('input[id$="-name"]')?.value ?? null, duty: row.querySelector('input[id$="-duty"]')?.value ?? null, hasEdit: !!row.querySelector('.team-role-edit'), hasRemove: !!row.querySelector('[data-testid="team-members-role-remove"]'), open: !!row.querySelector('.team-create-prompt-panel') }));
  const builtin = [...(rolesSection?.querySelectorAll('.team-members-builtin-roles li') ?? [])].map((li) => ({ text: li.textContent, hasEdit: !!li.querySelector('button') }));
  const members = [...(dialog?.querySelectorAll('.team-members-row') ?? [])].map((row) => ({ role: row.querySelector('.team-members-role')?.textContent ?? '', name: row.querySelector('.team-members-name')?.textContent ?? '', archived: row.classList.contains('is-archived') }));
  const alert = dialog?.querySelector('.team-create-error')?.textContent ?? null;
  const problem = dialog?.querySelector('[data-testid="team-members-problem"]')?.textContent ?? null;
  const next = dialog?.querySelector('[data-testid="team-members-next"]'); const submit = dialog?.querySelector('[data-testid="team-members-submit"]');
  return { open: !!dialog, rolesSection: !!rolesSection, roleRows, builtin, members, alert, problem, nextDisabled: next?.disabled ?? null, submitDisabled: submit?.disabled ?? null,
    confirm: [...(dialog?.querySelectorAll('[data-testid="team-members-confirm"] li') ?? [])].map((li) => li.textContent) };
})()`;

async function main() {
  const language = process.env.ROLES_LANG ?? "zh";
  const width = Number(process.env.ROLES_WIDTH ?? 1280);
  const theme = process.env.ROLES_THEME ?? "dark";
  const host = await startHost();
  const browser = await startBrowser(host.url, language, width, theme);
  const openDialog = async () => {
    await browser.evaluate(`document.querySelector('[data-testid="session-group-members"]').click()`);
    return waitFor(async () => { const s = await browser.evaluate(snapshotState); return s.open && s.rolesSection && s; }, "member dialog with the roles section");
  };
  const expandRoles = async () => { await browser.evaluate(`(() => { const d = document.querySelector('[data-testid="team-members-roles"] details'); if (d && !d.open) d.querySelector('summary').click(); })()`); await sleep(150); };
  const submitAndSettle = async () => {
    await browser.evaluate(`document.querySelector('[data-testid="team-members-next"]').click()`);
    await waitFor(async () => { const s = await browser.evaluate(snapshotState); return s.submitDisabled === false && s; }, "review step with submit enabled");
    const before = host.commands.filter((c) => c.type === "session_group_member_update").length;
    await browser.evaluate(`document.querySelector('[data-testid="team-members-submit"]').click()`);
    await waitFor(() => host.commands.filter((c) => c.type === "session_group_member_update").length > before, "member_update sent");
    return host.commands.filter((c) => c.type === "session_group_member_update").at(-1);
  };
  try {
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-testid="session-group-members"]').length`), "group rows rendered");
    // 1. Built-ins are read-only; the existing roles render with edit and remove; the archived row carries the Host's role_name.
    let s = await openDialog();
    assert(s.builtin.length === 3 && s.builtin.every((b) => !b.hasEdit), `built-in roles have no edit affordance: ${JSON.stringify(s.builtin)}`);
    assert(s.roleRows.map((r) => r.id).join() === "r_a,r_b" && s.roleRows.every((r) => r.hasEdit && r.hasRemove), `existing roles editable: ${JSON.stringify(s.roleRows)}`);
    assert(s.members.some((m) => m.name === "记录员-1" && m.archived && m.role === "记录员"), `archived member labelled from role_name: ${JSON.stringify(s.members)}`);
    assert(!host.commands.some((c) => c.type === "session_group_member_update"), "opening sends nothing");
    // 2. Remove a role with an active member: blocked locally with the reason; archiving that member in the same submission unblocks it.
    await expandRoles();
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"]'); row.querySelector('[data-testid="team-members-role-remove"]').click(); })()`);
    s = await waitFor(async () => { const cur = await browser.evaluate(snapshotState); return cur.roleRows.find((r) => r.id === "r_b")?.removed && cur; }, "archived-only role marked for removal");
    assert(s.nextDisabled === false, `removing an archived-only role is submittable: ${JSON.stringify(s)}`);
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"]'); row.querySelector('.team-role-undo').click(); })()`);
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_a"]'); row.querySelector('[data-testid="team-members-role-remove"]').click(); })()`);
    s = await waitFor(async () => { const cur = await browser.evaluate(snapshotState); return cur.roleRows.find((r) => r.id === "r_a")?.removed && cur; }, "active role marked for removal");
    assert(s.nextDisabled === true && roleInUseReason.test(s.problem ?? s.alert ?? ""), `active role removal blocked with the reason: ${JSON.stringify({ problem: s.problem, alert: s.alert, next: s.nextDisabled })}`);
    await browser.evaluate(`(() => { const label = [...document.querySelectorAll('.team-members-row')].find((row) => row.querySelector('.team-members-name')?.textContent === '审阅者-1'); label.querySelector('.team-members-remove input').click(); })()`);
    s = await waitFor(async () => { const cur = await browser.evaluate(snapshotState); return cur.nextDisabled === false && cur; }, "archiving the last active member unblocks the removal");
    // 3. Rename the other role in the same submission; the review lists both; the command is one atomic update; the Host refreshes the projection; display names stay.
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"]'); row.querySelector('.team-role-edit').click(); })()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"] input[id$="-name"]')`), "rename field opens");
    await browser.evaluate(`(() => { const input = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"] input[id$="-name"]'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, '书记员'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    const command = await submitAndSettle();
    assert(command.roles?.update?.length === 1 && command.roles.update[0].id === "r_b" && command.roles.update[0].name === "书记员" && command.roles.remove?.[0] === "r_a" && command.remove?.[0] === SESSIONS.reviewer, `one atomic submission: ${JSON.stringify(command)}`);
    await waitFor(() => browser.evaluate(`!document.querySelector('dialog.team-members[open]')`), "dialog closes on the typed result");
    await waitFor(() => host.groups()[0].roles.find((r) => r.id === "r_b")?.name === "书记员", "Host projection updated");
    const after = await openDialog();
    assert(after.members.some((m) => m.name === "记录员-1" && m.role === "书记员"), `renamed label, unchanged display name: ${JSON.stringify(after.members)}`);
    await browser.evaluate(`document.querySelector('dialog.team-members[open] header .icon-button').click()`);
    // 4. A refusal keeps the draft: the Host refuses `role_in_use`; the dialog stays open with the removal ticked.
    s = await openDialog();
    await expandRoles();
    // add a role with members and guidance, then try to remove an existing role the Host considers in use (force the refusal path)
    await browser.evaluate(`document.querySelector('[data-testid="team-members-role-add"]').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('[data-testid="team-members-role"]:not([data-role-id]) input[id$="-name"]')`), "new role row");
    const setField = async (rowSel, field, value) => browser.evaluate(`(() => { const input = document.querySelector(${JSON.stringify(rowSel)} + ' input[id$="-${field}"]'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    const newRow = '[data-testid="team-members-role"]:not([data-role-id])';
    await setField(newRow, "name", "发布员"); await setField(newRow, "duty", "负责发版与灰度");
    await browser.evaluate(`(() => { const row = document.querySelector(${JSON.stringify(newRow)}); const toggle = row.querySelector('.team-role-edit'); if (toggle.getAttribute('aria-expanded') !== 'true') toggle.click(); })()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector(${JSON.stringify(newRow)} + ' textarea, ' + ${JSON.stringify(newRow)} + ' .team-create-prompt textarea')`) || browser.evaluate(`document.querySelector(${JSON.stringify(newRow)})?.textContent.includes('指导')`), "guidance field");
    await browser.evaluate(`(() => { const row = document.querySelector(${JSON.stringify(newRow)}); const area = row.querySelector('textarea'); if (area) { const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set; setter.call(area, '发布前先跑全部门禁'); area.dispatchEvent(new Event('input', { bubbles: true })); } })()`);
    await browser.evaluate(`(() => { const row = document.querySelector(${JSON.stringify(newRow)}); const step = row.querySelector('.team-create-stepper-control button:last-child'); step.click(); })()`);
    await waitFor(() => browser.evaluate(`document.querySelector(${JSON.stringify(newRow)} + ' input[id$="-count"]').value === '2'`), "first increment applied");
    await browser.evaluate(`document.querySelector(${JSON.stringify(newRow)} + ' .team-create-stepper-control button:last-child').click()`);
    const cmd2 = await submitAndSettle();
    assert(cmd2.roles?.create?.length === 1 && cmd2.roles.create[0].name === "发布员" && cmd2.roles.create[0].count === 3 && cmd2.roles.create[0].guidance === "发布前先跑全部门禁", `create carries guidance and count: ${JSON.stringify(cmd2)}`);
    await waitFor(() => host.groups()[0].roles.some((r) => r.name === "发布员"), "new role projected");
    assert(host.groups()[0].members.filter((m) => m.role_name === "发布员").length === 3, "three members created with the role");
    await waitFor(() => browser.evaluate(`!document.querySelector('dialog.team-members[open]')`), "create result closes the dialog");
    // 5. Refusal: the Host refuses a removal with role_in_use; the dialog stays, the draft stays.
    host.refusals.push({ match: '"roles":{"remove":["r_b"]', error: "session_group_role_in_use" });
    s = await openDialog();
    await expandRoles();
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"]'); row.querySelector('[data-testid="team-members-role-remove"]').click(); })()`);
    const cmd3 = await submitAndSettle();
    s = await waitFor(async () => { const cur = await browser.evaluate(snapshotState); return cur.alert && cur; }, "refusal shown in place");
    assert(roleInUseReason.test(s.alert) && s.open && s.roleRows.find((r) => r.id === "r_b")?.removed, `draft kept on refusal: ${JSON.stringify({ alert: s.alert, rows: s.roleRows.map((r) => [r.id, r.removed]) })}`);
    assert(host.commands.filter((c) => c.type === "session_group_member_update").length >= 3, "the refusal was a real command");
    // 6. Remove the archived-only role for real: succeeds, archived row keeps the snapshot label.
    host.refusals.length = 0;
    await browser.evaluate(`document.querySelector('dialog.team-members[open] header .icon-button').click()`);
    s = await openDialog();
    await expandRoles();
    await browser.evaluate(`(() => { const row = document.querySelector('[data-testid="team-members-role"][data-role-id="r_b"]'); row.querySelector('[data-testid="team-members-role-remove"]').click(); })()`);
    await waitFor(() => browser.evaluate(`document.querySelector('dialog.team-members[open] header .icon-button')?.disabled === false`) , "dialog interactive");
    const cmd4 = await submitAndSettle();
    assert(cmd4.roles?.remove?.[0] === "r_b", `archived-only role removal sent: ${JSON.stringify(cmd4)}`);
    await waitFor(() => !host.groups()[0].roles.some((r) => r.id === "r_b"), "role removed on the Host");
    await waitFor(() => browser.evaluate(`!document.querySelector('dialog.team-members[open]')`), "dialog closes");
    const final = await openDialog();
    assert(final.members.some((m) => m.name === "记录员-1" && m.role === "书记员"), `archived row keeps the removed role's snapshot: ${JSON.stringify(final.members)}`);
    await expandRoles();
    if (width <= 720) {
      const fits = await browser.evaluate(`(() => { const d = document.querySelector('dialog.team-members[open]'); const r = d.getBoundingClientRect(); return r.left >= -1 && r.right <= innerWidth + 1 && d.scrollWidth <= d.clientWidth + 1; })()`);
      assert(fits, "member dialog fits the narrow viewport");
    }
    if (process.env.TIMEM_WEB_SHOTS) {
      await mkdir(process.env.TIMEM_WEB_SHOTS, { recursive: true });
      const shot = await browser.call("Page.captureScreenshot", { format: "png" });
      await writeFile(join(process.env.TIMEM_WEB_SHOTS, `roles-${language}-${width}-${theme}.png`), Buffer.from(shot.data, "base64"));
    }
    console.log(`PASS team-roles-edit acceptance language=${language} width=${width} theme=${theme}`);
  } finally {
    await browser.close(); await host.close();
  }
}
main().catch((error) => { console.error(`FAIL team-roles-edit acceptance: ${error.stack ?? error}`); process.exit(1); });
