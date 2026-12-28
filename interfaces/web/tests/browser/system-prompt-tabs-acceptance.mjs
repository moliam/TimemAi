// System prompt dialog tabs acceptance: the Agent's own prompt is the first
// tab; inside a team a second, last tab edits the team-wide prompt through
// the dedicated group commands. A reply for another target never overwrites
// the open editor. Runs against the built dist through an in-process
// scripted host.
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
const makeSnapshot = () => ({
  server: {
    version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
    supports_session_system_prompt: true,
    mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
    runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
    model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
  },
  sessions: [session("s-lone", "Standalone"), session("s-member", "Team member", { group_id: "team-1" })],
  role_library: { roles: [], groups: [] },
  session_groups: [{ id: "team-1", name: "Timem dev", has_system_prompt: true }],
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

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  // The scripted Host answers the prompt commands directly; the team prompt is
  // the only text that must never appear in a list or snapshot.
  const agentPrompts = new Map([["s-lone", "LONE_AGENT_PROMPT"], ["s-member", "MEMBER_AGENT_PROMPT"]]);
  let finishTeamSave;
  const teamPrompts = new Map([["team-1", "TEAM_RULE_TEXT"]]);
  const membership = new Map([["s-member", "team-1"]]);
  const membersOf = (groupId) => [...membership].filter(([, g]) => g === groupId).map(([sid]) => sid);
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
      // Like the real Host: every prompt command is acknowledged `accepted`
      // first and its typed result follows. A client that treats the ACK as
      // the result disposes its wait before the result arrives (the editor
      // stayed empty and disabled); the delay makes that ordering certain.
      const ackThen = (result) => {
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        setTimeout(result, 80);
      };
      if (command.type === "session_system_prompt_get") { const text = agentPrompts.get(command.session_id) ?? ""; ackThen(() => reply({ type: "session_system_prompt_result", session_id: command.session_id, text })); }
      else if (command.type === "session_system_prompt_update") { agentPrompts.set(command.session_id, command.text); ackThen(() => reply({ type: "session_system_prompt_result", session_id: command.session_id, text: command.text })); }
      else if (command.type === "session_group_system_prompt_get") {
        // The Host checks the requester's membership before reading.
        if (!membersOf(command.group_id).includes(command.session_id)) reply({ type: "command_ack", command_id: command.command_id, status: "rejected", error: "session_group_system_prompt_not_member" });
        else { const text = teamPrompts.get(command.group_id) ?? ""; ackThen(() => reply({ type: "session_group_system_prompt_result", group_id: command.group_id, text })); }
      } else if (command.type === "session_group_system_prompt_update") {
        if (!membersOf(command.group_id).includes(command.session_id)) reply({ type: "command_ack", command_id: command.command_id, status: "rejected", error: "session_group_system_prompt_not_member" });
        else { teamPrompts.set(command.group_id, command.text); reply({ type: "command_ack", command_id: command.command_id, status: "accepted" }); finishTeamSave = () => reply({ type: "session_group_system_prompt_result", group_id: command.group_id, text: command.text }); }
      }
    });
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands, teamPrompts, membership, agentPrompts,
    finishTeamSave() { finishTeamSave(); },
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
        await rm(profile, { recursive: true, force: true });
      },
    };
  } catch (error) {
    child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true });
    throw error;
  }
}

const sessionButton = (name) => `[...document.querySelectorAll('button.session')].find(b => b.querySelector('.session-name')?.textContent === ${JSON.stringify(name)})`;
const dialog = `document.querySelector('dialog.session-system-prompt[open]')`;
const tabs = `[...${dialog}.querySelectorAll('[role="tab"]')]`;
// Both editors stay mounted (a hidden tab keeps its draft); every read goes
// through the visible panel only.
const panel = `(${dialog}.querySelector('[role="tabpanel"]:not([hidden])') || ${dialog})`;
const textarea = `${panel}.querySelector('textarea')`;
const scope = `${panel}.querySelector('.session-system-prompt-scope')`;
const status = `${panel}.querySelector('[role="status"]')`;
const errorText = `${panel}.querySelector('.session-system-prompt-error')`;
const saveButton = `${panel}.querySelector('button.primary')`;

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    await waitFor(() => browser.evaluate(`!!${sessionButton("Standalone")}`), "sessions listed");
    // Standalone Agent: no team, so no tablist at all; the editor is the Agent's.
    await browser.evaluate(`${sessionButton("Standalone")}.click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.system-prompt-button:not(:disabled)')`), "prompt button enabled for the standalone Agent");
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`!!${dialog}`), "dialog opens for a standalone Agent");
    assert(await browser.evaluate(`${dialog}.querySelectorAll('[role="tablist"]').length === 0`), "a standalone Agent has no tabs");
    await waitFor(() => browser.evaluate(`${textarea}.value === 'LONE_AGENT_PROMPT'`), "agent prompt loaded");
    // The ACK that precedes the result must not end the wait: the editor is
    // enabled once the real value is in (on the old build it stayed disabled).
    await waitFor(() => browser.evaluate(`!${textarea}.disabled`), "agent editor enabled after the result (not stuck on the ACK)");
    assert(await browser.evaluate(`!${dialog}.textContent.includes('TEAM_RULE_TEXT')`), "team text never shown for a standalone Agent");
    await browser.evaluate(`${dialog}.querySelector('.session-system-prompt-heading button.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${dialog}`), "dialog closes");

    // Team member: two tabs, the team tab is the LAST one and names the team.
    await browser.evaluate(`${sessionButton("Team member")}.click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.system-prompt-button:not(:disabled)')`), "prompt button enabled for the team member");
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`!!${dialog}`), "dialog opens for a team member");
    await waitFor(() => browser.evaluate(`${tabs}.length === 2`), "two tabs inside a team");
    const labels = await browser.evaluate(`${tabs}.map(t => t.textContent.trim())`);
    assert(labels[0] === "本 Agent", `first tab is the Agent's own prompt: ${labels}`);
    assert(labels[1] === "团队 · Timem dev", `last tab is the team prompt and names the team: ${labels}`);
    assert(await browser.evaluate(`${tabs}[0].getAttribute('aria-selected') === 'true'`), "the Agent tab is selected by default");
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "agent prompt loaded for the member");
    const sentAgentGet = await waitFor(() => host.commands.find((c) => c.type === "session_system_prompt_get" && c.session_id === "s-member"), "agent get sent");
    assert(sentAgentGet, "agent get sent");
    assert(await browser.evaluate(`${scope} === null`), "no personal scope sentence is rendered");

    // Switch to the team tab: it loads through the group command, shows the
    // team prompt, and never the Agent text or a scope sentence.
    await browser.evaluate(`${tabs}[1].click()`);
    await waitFor(() => browser.evaluate(`${tabs}[1].getAttribute('aria-selected') === 'true' && ${tabs}[0].getAttribute('aria-selected') === 'false'`), "team tab selected");
    await waitFor(() => browser.evaluate(`${textarea}.value === 'TEAM_RULE_TEXT'`), "team prompt loaded");
    // No scope sentence on either tab: the tab itself (label and users icon)
    // names the scope, and the editor references no removed text.
    assert(await browser.evaluate(`${scope} === null`), "no team scope sentence is rendered");
    assert(await browser.evaluate(`(() => { const ids = (${textarea}.getAttribute('aria-describedby') ?? '').split(/\\s+/).filter(Boolean); return ids.every((id) => document.getElementById(id) !== null); })()`), "the editor references only existing descriptions");
    assert(await browser.evaluate(`!${textarea}.value.includes('MEMBER_AGENT_PROMPT')`), "team editor never holds the Agent text");
    assert(await browser.evaluate(`${tabs}[1].querySelector('svg') !== null`), "team tab carries the users icon");

    // Saving the team prompt sends the group command with the previous text.
    // React's controlled textarea ignores a plain `.value =` assignment; go
    // through the native setter so the value tracker sees the change.
    await browser.evaluate(`(() => {
      const node = ${textarea};
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(node, 'TEAM_RULE_V2');
      node.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await waitFor(() => browser.evaluate(`!${saveButton}.disabled`), "save enabled after editing");
    await browser.evaluate(`${saveButton}.click()`);
    const update = await waitFor(() => host.commands.find((c) => c.type === "session_group_system_prompt_update"), "team update sent");
    assert(update.group_id === "team-1" && update.text === "TEAM_RULE_V2" && update.previous === "TEAM_RULE_TEXT", `team update payload: ${JSON.stringify(update)}`);
    assert(host.teamPrompts.get("team-1") === "TEAM_RULE_V2", "host received the team prompt");
    await browser.evaluate(`${tabs}[0].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "Agent tab while saving team");
    host.finishTeamSave();
    await waitFor(() => browser.evaluate(`${dialog}.querySelector('[role="tabpanel"][hidden] footer [role="status"]').textContent === '已保存'`), "hidden team editor received save result");
    assert(await browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "team reply did not overwrite Agent");
    await browser.evaluate(`${tabs}[1].click()`);
    await waitFor(() => browser.evaluate(`${status}.textContent === '已保存'`), "saved status");
    assert(!host.commands.some((c) => c.type === "session_system_prompt_update"), "editing the team prompt never touches the Agent prompt");

    // Back to the Agent tab: its draft is re-read from the Host, never the team text.
    await browser.evaluate(`${tabs}[0].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "agent prompt reloaded after switching back");
    // Keyboard: ArrowRight moves to the (last) team tab; End stays there.
    await browser.evaluate(`${tabs}[0].focus()`);
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
    await waitFor(() => browser.evaluate(`${tabs}[1].getAttribute('aria-selected') === 'true'`), "ArrowRight selects the team tab");

    // ④ Switching tabs keeps each draft: type into the Agent tab, switch to
    // the team tab and back; the draft is still there (editors stay mounted).
    await browser.evaluate(`${tabs}[0].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "agent editor back");
    await browser.evaluate(`(() => { const n = ${textarea}; Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(n, 'MEMBER_DRAFT'); n.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await browser.evaluate(`${tabs}[1].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'TEAM_RULE_V2'`), "team editor back");
    await browser.evaluate(`${tabs}[0].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_DRAFT'`), "agent draft survived the tab round trip");
    assert(await browser.evaluate(`!${saveButton}.disabled`), "the agent draft is still editable (not saved)");

    // ③ The Agent leaves its team in another window while the dialog is open:
    // the Host's projection drops the team tab, the dialog falls back to the
    // Agent tab, and the stale team editor cannot save.
    await browser.evaluate(`${tabs}[1].click()`);
    await waitFor(() => browser.evaluate(`${tabs}[1].getAttribute('aria-selected') === 'true'`), "team tab selected again");
    host.membership.delete("s-member");
    host.send({ type: "session_group_changed", session_id: "s-member", group_id: null });
    await waitFor(() => browser.evaluate(`${dialog}.querySelectorAll('[role="tablist"]').length === 0`), "the tabs disappear after leaving the team");
    assert(await browser.evaluate(`${dialog}.textContent.includes('已不在刚才的团队')`), "the user is told the team changed");
    assert(await browser.evaluate(`${textarea}.value === 'MEMBER_DRAFT'`), "the Agent editor is shown");
    assert(await browser.evaluate(`!${dialog}.textContent.includes('TEAM_RULE_V2')`), "the stale team text is gone");
    // Rejoin and verify a non-member save is refused by the Host itself.
    host.membership.set("s-member", "team-1");
    host.send({ type: "session_group_changed", session_id: "s-member", group_id: "team-1" });
    await waitFor(() => browser.evaluate(`${dialog}.querySelectorAll('[role="tab"]').length === 2`), "team tab returns after rejoining");
    assert(await browser.evaluate(`${tabs}[0].getAttribute('aria-selected') === 'true'`), "rejoining must not reactivate the previous team tab");
    await browser.evaluate(`${dialog}.querySelectorAll('[role="tab"]')[1].click()`);
    await waitFor(() => browser.evaluate(`${textarea}.value === 'TEAM_RULE_V2'`), "team prompt reloaded after rejoin");
    // A direct reply for another target must not overwrite the open editor:
    // the dialog is on the team tab, a bare session-targeted result with a
    // foreign request id arrives, and the team text stays as it was.
    await host.send({ type: "session_system_prompt_result", session_id: "s-lone", request_id: "not-pending", text: "LONE_AGENT_PROMPT" });
    await sleep(200);
    assert(await browser.evaluate(`${textarea}.value === 'TEAM_RULE_V2'`), "a foreign reply never overwrites the team editor");
    await browser.evaluate(`${dialog}.querySelector('.session-system-prompt-heading button.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${dialog}`), "dialog closes");

    // ⑤ The fixed defect, end to end on the member's own prompt with the real
    // ordering (ACK, then result): type Chinese, save, close, reopen: the
    // Host's value reads back. Then clear it: an empty prompt saves and reads
    // back empty; the editor is enabled for an empty value too.
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`!!${dialog} && ${tabs}.length === 2 && !${textarea}.disabled`), "dialog reopens with an enabled agent editor");
    // Closing the dialog discards an unsaved draft (as before); the reopened
    // editor reads the Host's value.
    await waitFor(() => browser.evaluate(`${textarea}.value === 'MEMBER_AGENT_PROMPT'`), "the reopened editor reads the Host's value, not the discarded draft");
    const typeInto = async (value) => browser.evaluate(`(() => { const n = ${textarea}; Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(n, ${JSON.stringify(value)}); n.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await typeInto("只回答中文，回答前先列出依据。");
    await waitFor(() => browser.evaluate(`!${saveButton}.disabled`), "save enabled for the Chinese draft");
    await browser.evaluate(`${saveButton}.click()`);
    await waitFor(() => browser.evaluate(`${status}.textContent === '已保存'`), "Chinese prompt saved");
    assert(host.agentPrompts.get("s-member") === "只回答中文，回答前先列出依据。", "host holds the Chinese prompt");
    assert(await browser.evaluate(`!${textarea}.disabled`), "the editor is enabled again after saving");
    await browser.evaluate(`${dialog}.querySelector('.session-system-prompt-heading button.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${dialog}`), "dialog closes after saving");
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`!!${dialog} && ${textarea}.value === '只回答中文，回答前先列出依据。'`), "reopened editor reads the saved Chinese prompt");
    assert(await browser.evaluate(`!${textarea}.disabled`), "reopened editor is enabled");
    await typeInto("");
    await waitFor(() => browser.evaluate(`!${saveButton}.disabled`), "save enabled for the cleared prompt");
    await browser.evaluate(`${saveButton}.click()`);
    await waitFor(() => browser.evaluate(`${status}.textContent === '已保存'`), "cleared prompt saved");
    assert(host.agentPrompts.get("s-member") === "", "host holds the empty prompt");
    await browser.evaluate(`${dialog}.querySelector('.session-system-prompt-heading button.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${dialog}`), "dialog closes after clearing");
    await browser.evaluate(`document.querySelector('.system-prompt-button').click()`);
    await waitFor(() => browser.evaluate(`!!${dialog} && ${textarea}.value === '' && !${textarea}.disabled`), "reopened editor is empty and enabled");
    console.log("PASS system prompt tabs acceptance: standalone has no tabs; team member shows [本 Agent, 团队 Timem dev] with the team tab last; team tab loads via session_group_system_prompt_get, saves via session_group_system_prompt_update with previous; Agent prompt never touched; ArrowRight moves tabs");
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => { console.error(error); process.exit(1); });
