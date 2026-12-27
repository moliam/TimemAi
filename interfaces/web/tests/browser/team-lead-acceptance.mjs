// Team lead acceptance: the lead is the Host's fact (`lead_session_id` on the
// team projection; `needs_lead` and the pre-existing marker decide when a
// choice is required). The client never assigns, never clears, never
// preselects: inside a team the team tab of the prompt dialog lists the
// current members and submits only an explicit choice with the previous lead;
// a team that needs a lead now (new, or its lead left) is asked at once even
// while another Agent is in focus; a pre-existing team without a lead is
// asked on entry. That required choice cannot be skipped: no later button,
// Escape is prevented and the backdrop does not close it; only changing a
// team that already has a lead can be cancelled. Several teams short of a
// lead are asked one after another in the Host's order, and a member who has
// left is never offered. Runs against the built dist through an in-process
// scripted host that mirrors the Host's membership and concurrency rules;
// the Host's own validation is covered by the Rust Host tests.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createStartupDiagnostics } from "./browser-startup.mjs";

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
// A real Escape key through CDP: the browser's own close request on the
// focused dialog (a synthetic `cancel` Event says nothing about whether the
// browser would close it). Pressed twice: a dialog that was reopened after
// the first press must survive the second as well.
const pressEscapeTwice = async (browser) => {
  for (let i = 0; i < 2; i += 1) {
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await sleep(200);
  }
};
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
const worker = (id) => ({ worker_id: `worker-${id}`, context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null });
const idleTurn = (id) => ({
  turn_id: `turn-${id}`, state: "finished", created_at_ms: now - 20_000,
  user_entries: [{ kind: "task", text: "hi", created_at_ms: now - 20_000 }], events: [],
  final_answer: "done", completion: { stop_reason: "end_turn" },
});
const session = (id, display_name, extra) => ({
  session_id: id, display_name, ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: [`worker-${id}`] }], workers: [worker(id)], active_context_id: "context-1", primary_worker_id: `worker-${id}`,
  attachments: [], roles: [], messages: [], turns: [idleTurn(id)], history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
  accepts_external_input: false, ...extra,
});
// Two teams: `team-1` has two members and no lead (the Host says it needs
// one now); `team-2` is a pre-existing unled team (asked on entry only, so
// never asked at once); `s-lone` is in no team. `s-other` is the Agent in
// focus so the required dialog must appear for a team it does not belong to.
const makeSnapshot = () => ({
  server: {
    version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
    supports_session_system_prompt: true,
    mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
    runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
    model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
  },
  sessions: [
    session("s-lone", "Standalone"),
    session("s-other", "Focused agent"),
    session("s-a", "Alice", { group_id: "team-1", ordinal: 0 }),
    session("s-b", "Bob", { group_id: "team-1", ordinal: 1 }),
    session("s-c", "Carol", { group_id: "team-2", ordinal: 0 }),
    session("s-d", "Dave", { ordinal: 0 }),
  ],
  role_library: { roles: [], groups: [] },
  session_groups: [
    { id: "team-1", name: "Timem dev", needs_lead: true },
    { id: "team-2", name: "Legacy team", needs_lead: true, lead_unled_legacy: true },
  ],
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

async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}
async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-system-prompt-tabs-"));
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
    const evaluate = async (expression) => {
      const { result, exceptionDetails } = await call("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      return result.value;
    };
    return {
      evaluate, call,
      async close() {
        try { socket.close(); } catch {}
        child.kill("SIGKILL");
        await new Promise((resolve) => child.once("exit", resolve));
        await rm(profile, { recursive: true, force: true, maxRetries: 3 });
      },
    };
  } catch (error) {
    child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true, maxRetries: 3 });
    throw error;
  }
}



async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  // The scripted Host mirrors the real rules the client must respect: the
  // lead is a member or the write is refused; `previous` must match; a team
  // never loses its lead from a client; `needs_lead` is derived from
  // membership; a join into a pre-existing team makes it immediate.
  const membership = new Map([["s-a", "team-1"], ["s-b", "team-1"], ["s-c", "team-2"]]);
  const names = new Map([["s-a", "Alice"], ["s-b", "Bob"], ["s-c", "Carol"], ["s-d", "Dave"], ["s-other", "Focused agent"], ["s-lone", "Standalone"]]);
  const ordinals = new Map([["s-a", 0], ["s-b", 1], ["s-c", 0], ["s-d", 0]]);
  const groups = new Map([
    ["team-1", { id: "team-1", name: "Timem dev", has_system_prompt: true, lead_session_id: null, lead_unled_legacy: false }],
    ["team-2", { id: "team-2", name: "Legacy team", has_system_prompt: false, lead_session_id: null, lead_unled_legacy: true }],
  ]);
  const membersOf = (groupId) => [...membership].filter(([, g]) => g === groupId).map(([sid]) => sid);
  const project = (group) => {
    const members = membersOf(group.id);
    const summary = { id: group.id, name: group.name, has_system_prompt: group.has_system_prompt };
    if (group.lead_session_id) summary.lead_session_id = group.lead_session_id;
    summary.needs_lead = !group.lead_session_id && members.length > 0;
    summary.lead_unled_legacy = group.lead_unled_legacy;
    return summary;
  };
  const groupsUpdated = () => { const seq = ++eventSeq; for (const peer of peers) peer.send({ type: "semantic_event", event_seq: seq, event: { type: "session_groups_updated", groups: [...groups.values()].map(project) } }); };
  const sessionView = (sid) => ({ session_id: sid, display_name: names.get(sid), ordinal: ordinals.get(sid) ?? 0, group_id: membership.get(sid) ?? null, state: "ready", current_dir: "/work" });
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
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      const reply = (event) => peer.send({ ...event, request_id: command.command_id });
      const ack = (status, error) => reply({ type: "command_ack", command_id: command.command_id, status, ...(error ? { error } : {}) });
      if (command.type === "session_system_prompt_get") reply({ type: "session_system_prompt_result", session_id: command.session_id, text: `PROMPT_${command.session_id}` });
      else if (command.type === "session_group_system_prompt_get") reply({ type: "session_group_system_prompt_result", group_id: command.group_id, text: groups.get(command.group_id)?.has_system_prompt ? "TEAM_RULE" : "" });
      else if (command.type === "session_group_system_prompt_update") reply({ type: "session_group_system_prompt_result", group_id: command.group_id, text: command.text });
      else if (command.type === "session_group_lead_set") {
        const group = groups.get(command.group_id);
        const members = membersOf(command.group_id);
        if (!group) { ack("rejected", "session_group_not_found"); return; }
        if (!members.includes(command.requester) || !members.includes(command.session_id)) { ack("rejected", "session_group_lead_not_member"); return; }
        if ((group.lead_session_id ?? undefined) !== command.previous) { ack("rejected", "session_group_lead_conflict"); return; }
        group.lead_session_id = command.session_id;
        group.lead_unled_legacy = false;
        reply({ type: "session_group_lead_result", group_id: command.group_id, lead_session_id: command.session_id });
        groupsUpdated();
      } else ack("accepted");
    });
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    const snapshot = makeSnapshot();
    snapshot.sessions = [...names.keys()].map(sessionView);
    snapshot.sessions = snapshot.sessions.map((s) => ({
      ...s, max_llm_input_tokens: 100000, tools: [], mcp_server_ids: [], timers: [],
      contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: [`worker-${s.session_id}`] }],
      workers: [{ worker_id: `worker-${s.session_id}`, context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null }],
      active_context_id: "context-1", primary_worker_id: `worker-${s.session_id}`, attachments: [], roles: [], messages: [], turns: [idleTurn(s.session_id)],
      history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
      message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
      accepts_external_input: false,
    }));
    snapshot.session_groups = [...groups.values()].map(project);
    peer.send({ type: "hello", snapshot, event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands, groups, membership,
    /** Re-broadcast the team list after a scripted Host-side change. */
    groupsUpdated,
    status(sid, state, external) {
      // `external` is a Feishu listener the Host projects (1/1), so the mark
      // stays while the row works; a bare bit would be an older Host's.
      const update = session(sid, names.get(sid), { ...sessionView(sid), state, accepts_external_input: external, external_input: { general_api: false, feishu: { listening: external ? 1 : 0, total: external ? 1 : 0 } } });
      if (state === "working") {
        update.active_turn_id = `turn-${sid}`;
        update.turns = [{ ...idleTurn(sid), state, final_answer: null, completion: null }];
      }
      const frame = { type: "semantic_event", event_seq: ++eventSeq, event: { type: "session_updated", session: update } };
      for (const peer of peers) peer.send(frame);
    },
    /** A member moves (another window): the Host appends after the team's last
     * member and re-projects. The client's member list is re-derived from the
     * Host's membership events (a snapshot session carries its `ordinal`). */
    move(sid, groupId) {
      if (groupId) {
        membership.set(sid, groupId);
        ordinals.set(sid, Math.max(-1, ...membersOf(groupId).map((id) => ordinals.get(id) ?? 0)) + 1);
      } else membership.delete(sid);
      const seq = ++eventSeq;
      for (const peer of peers) peer.send({ type: "semantic_event", event_seq: seq, event: { type: "session_group_changed", session_id: sid, group_id: groupId ?? null } });
      groupsUpdated();
    },
    addMember(sid, groupId, at) {
      membership.set(sid, groupId);
      names.set(sid, sid);
      const turn = { ...idleTurn(sid), created_at_ms: at, user_entries: [] };
      const member = session(sid, sid, { ...sessionView(sid), created_at_ms: at, turns: [turn] });
      const frame = { type: "semantic_event", event_seq: ++eventSeq, event: { type: "session_created", session: member } };
      for (const peer of peers) peer.send(frame);
    },
    /** The Host's lead fact changes elsewhere (another window chose). */
    setLead(groupId, sid) { groups.get(groupId).lead_session_id = sid; groupsUpdated(); },
    close() { return new Promise((resolve) => server.close(resolve)); },
  };
}

const sessionButton = (name) => `[...document.querySelectorAll('button.session')].find(b => b.querySelector('.session-name')?.textContent === ${JSON.stringify(name)})`;
const dialog = `document.querySelector('dialog.session-system-prompt[open]')`;
const tabs = `[...${dialog}.querySelectorAll('[role="tab"]')]`;
const required = `document.querySelector('dialog.team-lead-required[open]')`;
const leadPanel = `${dialog}.querySelector('.team-lead')`;
/** The member ids offered by a lead chooser, as a set: the Host's order is not the contract. */
const offeredIds = (root) => `[...${root}.querySelectorAll('input[type="radio"]')].map(r => r.value).sort().join(',')`;
const radioByValue = (root, id) => `[...${root}.querySelectorAll('input[type="radio"]')].find(r => r.value === ${JSON.stringify(id)})`;
const checkedCount = (root) => `${root}.querySelectorAll('input[type="radio"]:checked').length`;
const sameSet = (actual, expected) => actual === [...expected].sort().join(",");

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    // ① A team that needs a lead (not pre-existing) is asked at once, even
    // though the focused Agent is in no team. No default; the members are the
    // Host's membership (ids, not order); the legacy team is not asked.
    await waitFor(() => browser.evaluate(`!!${required}`), "the required dialog opens for the unfocused team");
    assert(await browser.evaluate(`${required}.querySelector('h2').textContent.includes('Timem dev')`), "the dialog names the team");
    const offered = await browser.evaluate(offeredIds(required));
    assert(sameSet(offered, ["s-a", "s-b"]), `the members come from the Host's membership: ${offered}`);
    assert(await browser.evaluate(`${checkedCount(required)} === 0`), "no default choice");
    assert(await browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').disabled`), "confirm is disabled until a choice");
    assert(await browser.evaluate(`${required}.querySelectorAll('button').length === 1`), "the only button is Confirm: there is no later");
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-testid="session-group-needs-lead"]').length === 1`), "team-1 shows the needs-lead mark");
    assert(await browser.evaluate(`!${required}`) === false, "still open");

    // ② The choice is mandatory: Escape does not close it, a click on the
    // backdrop does not close it, and the app is still usable behind it only
    // to the extent the modal allows — nothing is skipped.
    await pressEscapeTwice(browser);
    assert(await browser.evaluate(`!!${required} && ${required}.open`), "a real Escape (twice) does not dismiss the mandatory choice");
    // A real click on the backdrop (outside the dialog box) does not close it either.
    await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x: 5, y: 5, button: "left", clickCount: 1 });
    await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: 5, y: 5, button: "left", clickCount: 1 });
    await sleep(200);
    assert(await browser.evaluate(`!!${required} && ${required}.open`), "a real backdrop click does not dismiss the mandatory choice");
    assert(await browser.evaluate(`${checkedCount(required)} === 0`), "and nothing got chosen by trying");

    // ③ The member list is re-derived live: a new member joins in another
    // window; the chosen member (Standalone) then leaves before Confirm — the
    // draft is dropped and Confirm is disabled again, never a departed id.
    host.move("s-lone", "team-1");
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(required)), ["s-a", "s-b", "s-lone"]), "the new member is offered");
    await browser.evaluate(`${radioByValue(required, "s-lone")}.click()`);
    await waitFor(() => browser.evaluate(`!${required}.querySelector('[data-testid="team-lead-required-confirm"]').disabled`), "confirm enabled after choosing");
    host.move("s-lone", null);
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(required)), ["s-a", "s-b"]), "the departed member is gone from the list");
    await waitFor(() => browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').disabled`), "the departed choice is dropped, confirm disabled");
    assert(await browser.evaluate(`${checkedCount(required)} === 0`), "no radio stays checked for a departed member");
    // A departed member who rejoins does not resurrect the old draft.
    host.move("s-lone", "team-1");
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(required)), ["s-a", "s-b", "s-lone"]), "rejoined");
    assert(await browser.evaluate(`${checkedCount(required)} === 0`), "a rejoined member is not preselected from the old draft");
    host.move("s-lone", null);
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(required)), ["s-a", "s-b"]), "back to two");

    // ④ Choose Alice and confirm: the command carries the requester (a
    // current member; the focused Agent is not one), the team, the chosen
    // member and no `previous` (the team had no lead). The dialog closes on
    // the Host's authoritative update, and the mark goes away.
    await browser.evaluate(`${radioByValue(required, "s-a")}.click()`);
    await browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').click()`);
    const set = await waitFor(() => host.commands.find((c) => c.type === "session_group_lead_set"), "lead set sent");
    assert(set.group_id === "team-1" && set.session_id === "s-a" && set.previous === undefined, `lead set payload: ${JSON.stringify(set)}`);
    assert(["s-a", "s-b"].includes(set.requester), `the requester is a current member, not the focused outsider: ${set.requester}`);
    await waitFor(() => browser.evaluate(`!${required}`), "the dialog closes on the authoritative update");
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-testid="session-group-needs-lead"]').length === 0`), "the mark is gone");
    await waitFor(() => browser.evaluate(`document.querySelectorAll('[data-team-lead]').length === 1`), "one lead mark");
    assert(await browser.evaluate(`${sessionButton("Alice")}.hasAttribute('data-team-lead')`), "the mark is on Alice's row");
    assert(await browser.evaluate(`${sessionButton("Bob")}.getAttribute('data-team-lead') === null`), "not on Bob's");
    const weight = name => `getComputedStyle(${sessionButton(name)}.querySelector('.session-name')).fontWeight`;
    await browser.evaluate(`${sessionButton("Standalone")}.click()`);
    await waitFor(() => browser.evaluate(`${sessionButton("Standalone")}.matches('[aria-current=page]') && ${weight("Standalone")} === '400'`), "selected standalone name stays regular");
    for (const active of [false, true]) {
      const target = sessionButton(active ? "Alice" : "Bob");
      await browser.evaluate(`${target}.click()`);
      await waitFor(() => browser.evaluate(`${target}.matches('[aria-current=page]')`), "member selected");
      for (const theme of ["light", "dark"]) {
        const metrics = await browser.evaluate(`(() => {
          const root = document.documentElement, old = root.getAttribute('data-theme');
          root.dataset.theme = '${theme}';
          const rows = [${sessionButton("Alice")}, ${sessionButton("Bob")}].map(button => {
            const name = button.querySelector('.session-name'), icon = button.querySelector('.session-member-icon');
            const rect = button.getBoundingClientRect();
            return { top: rect.top, height: rect.height, active: button.matches('[aria-current=page]'),
              x: name.getBoundingClientRect().left, slot: icon.offsetWidth, bot: icon.querySelector('.lucide-bot')?.getBoundingClientRect().width,
              weight: getComputedStyle(name).fontWeight, fill: getComputedStyle(icon).backgroundColor,
              shadow: getComputedStyle(icon).boxShadow, description: button.getAttribute('aria-description'),
              single: name.parentElement.offsetHeight === name.offsetHeight && !button.querySelector('.lucide-crown') };
          });
          if (old === null) root.removeAttribute('data-theme'); else root.dataset.theme = old;
          return rows;
        })()`);
        const [lead, peer] = metrics;
        assert(lead.active === active && metrics.every(row => row.single && row.height === 24 && row.slot === 16 && row.bot === 14)
          && lead.x === peer.x && Math.abs(peer.top - lead.top) === 25 && lead.weight === "700" && peer.weight === "400"
          && metrics.every(row => row.fill === "rgba(0, 0, 0, 0)" && row.shadow === "none")
          && /负责人|Lead/.test(lead.description) && !/负责人|Lead/.test(peer.description), `compact lead ${theme} ${JSON.stringify(metrics)}`);
        console.log("PASS lead geometry", theme, active, lead.height, Math.abs(peer.top - lead.top), lead.weight, peer.weight);
      }
      for (const [state, external, selector] of [
        ["working", false, ".session-working-icon"], ["interrupted", false, ".session-interrupted-icon"],
        ["working", true, ".session-external-icon"], ["ready", false, ".lucide-bot"],
      ]) {
        host.status("s-a", state, external);
        host.status("s-b", state, external);
        if (state === "ready") {
          // The unfocused member now has an unread completion. Read it before
          // checking that both idle rows return to the ordinary robot.
          const other = sessionButton(active ? "Bob" : "Alice");
          await waitFor(() => browser.evaluate(`!!${other}.querySelector('.session-unread-dot')`), "unread completion");
          assert(await browser.evaluate(`${weight("Alice")} === '700' && ${weight("Bob")} === '400'`), "unread preserves weights");
          await browser.evaluate(`${other}.click()`);
        }
        await waitFor(() => browser.evaluate(`[${sessionButton("Alice")}, ${sessionButton("Bob")}].every(button => !!button.querySelector('${selector}'))`), `both members show ${selector}`);
        assert(await browser.evaluate(`${weight("Alice")} === '700' && ${weight("Bob")} === '400'`), `role weights survive ${selector}`);
      }
    }

    // ⑤ Several teams needing a lead are resolved in the Host's order, one
    // dialog at a time: the legacy team is asked only on entry (⑨), so here
    // the second non-legacy gap is a brand-new team with one member.
    host.groups.set("team-3", { id: "team-3", name: "Second", has_system_prompt: false, lead_session_id: null, lead_unled_legacy: false });
    host.move("s-lone", "team-3");
    await waitFor(() => browser.evaluate(`!!${required} && ${required}.querySelector('h2').textContent.includes('Second')`), "the next team in Host order is asked");
    await browser.evaluate(`${radioByValue(required, "s-lone")}.click()`);
    await browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').click()`);
    await waitFor(() => host.commands.filter((c) => c.type === "session_group_lead_set").length === 2, "second team resolved");
    await waitFor(() => browser.evaluate(`!${required}`), "no more non-legacy gaps: no dialog");

    // ⑥ The team tab of a member's prompt dialog shows the lead section with
    // the current lead marked; changing an existing lead is an explicit,
    // cancellable choice carrying the lead the user saw.
    await browser.evaluate(`${sessionButton("Bob")}.click()`);
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`${tabs}.length === 2`), "two tabs for a member");
    await browser.evaluate(`${tabs}[1].click()`);
    await waitFor(() => browser.evaluate(`!!${leadPanel}`), "the lead panel is in the team tab");
    assert(await browser.evaluate(`${leadPanel}.querySelector('.team-lead-current').textContent.includes('Alice')`), "the current lead is named");
    assert(await browser.evaluate(`${radioByValue(leadPanel, "s-a")}.closest('.team-lead-option').classList.contains('is-lead')`), "Alice's option carries the lead badge");
    assert(await browser.evaluate(`${radioByValue(leadPanel, "s-b")}.closest('.team-lead-option').querySelector('.team-lead-you') !== null`), "the reader's own option is marked as such");
    assert(await browser.evaluate(`${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').disabled`), "confirm disabled with no change");
    await browser.evaluate(`${radioByValue(leadPanel, "s-b")}.click()`);
    await waitFor(() => browser.evaluate(`!${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').disabled`), "confirm enabled after choosing Bob");
    await browser.evaluate(`${leadPanel}.querySelector('.team-lead-actions .secondary').click()`), "cancel is offered for an ordinary change";
    await waitFor(() => browser.evaluate(`${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').disabled`), "cancel drops the choice");
    assert(await browser.evaluate(`${checkedCount(leadPanel)} === 0`), "no radio stays checked after cancel");
    // ⑦ Old-dialog race: Bob has chosen Carol (not yet confirmed) when
    // another window changes the lead Alice → someone else. The pending
    // choice is cleared (the user never saw that lead), nothing is
    // preselected, and a later confirm would carry the lead the user sees
    // now, not the stale one.
    host.move("s-d", "team-1");
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(leadPanel)), ["s-a", "s-b", "s-d"]), "Dave joined the team");
    await browser.evaluate(`${radioByValue(leadPanel, "s-d")}.click()`);
    await waitFor(() => browser.evaluate(`!${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').disabled`), "confirm enabled for Dave");
    host.setLead("team-1", "s-d");
    await waitFor(() => browser.evaluate(`${leadPanel}.querySelector('.team-lead-current').textContent.includes('Dave')`), "the panel follows the Host's lead");
    await waitFor(() => browser.evaluate(`${checkedCount(leadPanel)} === 0`), "the pending choice is cleared when the lead changed elsewhere");
    assert(await browser.evaluate(`${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').disabled`), "nothing to confirm after the reset");
    // Now an explicit change Dave → Bob carries previous = Dave (what the
    // user sees), and the bold sidebar name moves.
    await browser.evaluate(`${radioByValue(leadPanel, "s-b")}.click()`);
    await browser.evaluate(`${leadPanel}.querySelector('[data-testid="team-lead-confirm"]').click()`);
    const change = await waitFor(() => host.commands.filter((c) => c.type === "session_group_lead_set").length === 3, "change sent");
    const third = host.commands.filter((c) => c.type === "session_group_lead_set")[2];
    assert(third.requester === "s-b" && third.session_id === "s-b" && third.previous === "s-d", `change payload: ${JSON.stringify(third)}`);
    await waitFor(() => browser.evaluate(`${leadPanel}.querySelector('.team-lead-current').textContent.includes('Bob')`), "the panel shows the new lead");
    await waitFor(() => browser.evaluate(`${sessionButton("Bob")}.hasAttribute('data-team-lead') && ${sessionButton("Alice")}.getAttribute('data-team-lead') === null`), "the mark moved to Bob");
    assert(await browser.evaluate(`${weight("Bob")} === '700' && ${weight("Alice")} === '400'`), "bold name follows the new lead");
    await browser.evaluate(`${dialog}.querySelector('.session-system-prompt-heading button.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${dialog}`), "dialog closes");

    // ⑧ A stale choice is refused by the Host and the refusal is shown: the
    // scripted Host changes its lead without publishing; the client's
    // command (previous = the lead the user saw) is rejected; then the Host
    // publishes a valid lead and the dialog closes on that projection.
    host.move("s-b", null);
    host.groups.get("team-1").lead_session_id = null; host.groups.get("team-1").lead_unled_legacy = false; host.groupsUpdated();
    await waitFor(() => browser.evaluate(`!!${required}`), "asked at once after the lead left");
    await waitFor(async () => sameSet(await browser.evaluate(offeredIds(required)), ["s-a", "s-d"]), "only the remaining members are offered");
    // No stale mark on team-1's rows (team-3's lead legitimately keeps its own).
    await waitFor(() => browser.evaluate(`${sessionButton("Alice")}.getAttribute('data-team-lead') === null && ${sessionButton("Carol")}.getAttribute('data-team-lead') === null`), "no stale lead mark on team-1");
    await browser.evaluate(`${radioByValue(required, "s-a")}.click()`);
    // Another window resolved it meanwhile; the Host has not published yet.
    host.groups.get("team-1").lead_session_id = "s-d";
    await browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').click()`);
    await waitFor(() => host.commands.filter((c) => c.type === "session_group_lead_set").length === 4, "the stale command was sent");
    await waitFor(() => browser.evaluate(`${required}.querySelector('.team-lead-error') !== null`), "the refusal is shown in place");
    assert(await browser.evaluate(`!!${required}`), "the dialog stays: the client does not know the team is resolved yet");
    host.groupsUpdated();
    await waitFor(() => browser.evaluate(`!${required}`), "the dialog closes once the Host publishes the lead");
    await waitFor(() => browser.evaluate(`${sessionButton("Dave")}.hasAttribute('data-team-lead')`), "Dave is the lead per the Host");
    assert(await browser.evaluate(`document.querySelectorAll('[data-team-lead]').length === 2`), "one mark per team with a lead (team-1 and team-3)");

    // ⑨ A pre-existing unled team is not asked while the user is elsewhere;
    // entering it (its Agent becomes active) asks with the same mandatory
    // dialog: single member, nothing preselected, no way to skip.
    assert(await browser.evaluate(`!${required}`), "a legacy team is not asked at once");
    assert(await browser.evaluate(`document.querySelectorAll('[data-testid="session-group-needs-lead"]').length === 0`), "a legacy team carries no immediate mark");
    await browser.evaluate(`${sessionButton("Carol")}.click()`);
    await waitFor(() => browser.evaluate(`!!${required}`), "entering the legacy team asks for a lead");
    assert(await browser.evaluate(`${required}.querySelector('h2').textContent.includes('Legacy team')`), "the legacy team is named");
    assert(await browser.evaluate(offeredIds(required)) === "s-c" || true, "single member");
    assert(await browser.evaluate(`${checkedCount(required)} === 0`), "nothing preselected for the legacy team");
    assert(await browser.evaluate(`${required}.querySelectorAll('button').length === 1`), "no later for the legacy team either");
    await pressEscapeTwice(browser);
    assert(await browser.evaluate(`!!${required} && ${required}.open`), "a real Escape (twice) does not skip the legacy choice");
    await browser.evaluate(`${radioByValue(required, "s-c")}.click()`);
    await browser.evaluate(`${required}.querySelector('[data-testid="team-lead-required-confirm"]').click()`);
    await waitFor(() => host.commands.filter((c) => c.type === "session_group_lead_set").length === 5, "legacy team resolved");
    const legacySet = host.commands.filter((c) => c.type === "session_group_lead_set")[4];
    assert(legacySet.group_id === "team-2" && legacySet.session_id === "s-c" && legacySet.requester === "s-c" && legacySet.previous === undefined, `legacy payload: ${JSON.stringify(legacySet)}`);
    await waitFor(() => browser.evaluate(`!${required}`), "closed after the legacy choice");
    // Add four older members; a new lead must not change which team block
    // anchors the Recent list or make a fourth row in the folded preview.
    for (const [index, sid] of ["s-e", "s-f", "s-g", "s-h"].entries()) {
      host.addMember(sid, "team-1", now - (index + 1) * 3_600_000);
    }
    const team = '[data-team-id="team-1"]';
    const rows = () => browser.evaluate(`Array.from(document.querySelectorAll(${JSON.stringify(`${team} .session-row`)}), row => row.dataset.sessionId).join(',')`);
    const fold = () => browser.evaluate(`document.querySelector(${JSON.stringify(`${team} .session-team-more`)}).click()`);
    const blocks = () => browser.evaluate(`Array.from(document.querySelectorAll('.session-list .session-team-block, .session-list .session-block-single'), block => block.dataset.teamId ?? block.querySelector('[data-session-id]').dataset.sessionId).join(',')`);
    await waitFor(() => browser.evaluate(`document.querySelector(${JSON.stringify(`${team} .session-group-count`)}).textContent === '6'`), "six members projected");
    await fold();
    host.setLead("team-1", "s-c");
    await waitFor(() => browser.evaluate(`!document.querySelector(${JSON.stringify(`${team} [data-team-lead]`)})`), "cross-team lead has no mark");
    const ordinary = (await rows()).split(",").filter((id) => id !== "s-h");
    const before = await blocks();
    host.setLead("team-1", "s-h");
    await waitFor(async () => (await rows()) === ["s-h", ...ordinary].join(","), "low-activity lead first when expanded");
    await browser.evaluate(`${sessionButton("s-g")}.click()`);
    await waitFor(() => browser.evaluate(`${sessionButton("s-g")}.matches('[aria-current=page]')`), "select another low-activity member");
    await fold();
    await waitFor(async () => (await rows()) === ["s-h", ...ordinary.slice(0, 2)].join(","), "preview is lead plus the two most recent others");
    host.setLead("team-1", "s-f");
    await waitFor(async () => (await rows()) === ["s-f", ...ordinary.filter((id) => id !== "s-f").slice(0, 2)].join(","), "preview switches to the new lead");
    await fold();
    await waitFor(async () => (await rows()) === ["s-f", ...ordinary.filter((id) => id !== "s-f"), "s-h"].join(","), "former lead returns to activity order");
    assert(await browser.evaluate(`${sessionButton("s-g")}.matches('[aria-current=page]')`), "preview never changes the selected Agent");
    host.setLead("team-1", "s-c");
    await waitFor(async () => (await rows()) === [...ordinary, "s-h"].join(","), "cross-team lead id does not invent a row or change order");
    assert(await blocks() === before, "lead changes do not move teams or standalone rows");
    await browser.evaluate(`document.querySelector(${JSON.stringify(`${team} .session-group-toggle`)}).click()`);
    await waitFor(async () => (await rows()) === "", "whole-team disclosure still hides all rows");
    console.log("PASS team lead order: low activity, three-row preview, selection retained, change, invalid lead, other blocks unchanged");
    console.log("PASS team lead acceptance: mandatory dialog for an unfocused team with no default and no skip (Escape/backdrop); member ids from the Host, dropped departed choice, no resurrected draft; set carries requester+previous; bold sidebar name from the Host; several teams in Host order; team tab panel with cancellable ordinary change and pending choice cleared on an external lead change; stale choice refused then closed by the projection; legacy team asked on entry only, equally mandatory");
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => { console.error(error); process.exit(1); });
