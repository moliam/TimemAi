// Sidebar notices as centered dialogs, against the built dist and an
// in-process scripted Host (the Host's own rename/team validation is covered
// by the Rust Host tests).
//
// ① Rename: Enter or blur hands the draft to the Host and the editor stays
//    open until the Host decides. A refusal opens a centered notice that
//    carries the refused draft; its one button, the X and Escape all return
//    the SAME Agent to its editor with that draft and the focus, so the user
//    retries at once; a blur after the retry never submits twice; a second
//    rename that the Host accepts closes the editor for good. A taken name is
//    one compact line; other Host reasons keep their own text. Nothing is
//    treated as a success before the Host's `session_renamed`.
// Runs alone on a clean page so no earlier menu or focus state interferes.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, sleep, waitFor } from "./isolated-chrome.mjs";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const distDir = process.env.TIMEM_WEB_DIST ? resolve(process.env.TIMEM_WEB_DIST) : resolve(root, "dist");
const assert = (condition, message) => { if (!condition) throw new Error(message); };

const now = Date.now();
const idleTurn = (id) => ({
  turn_id: `turn-${id}`, state: "finished", created_at_ms: now - 20_000,
  user_entries: [], events: [], final_answer: "done", completion: { stop_reason: "end_turn" },
});
const session = (id, display_name, extra) => ({
  session_id: id, display_name, ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: [`worker-${id}`] }],
  workers: [{ worker_id: `worker-${id}`, context_id: "context-1", display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null }],
  active_context_id: "context-1", primary_worker_id: `worker-${id}`, attachments: [], roles: [], messages: [], turns: [idleTurn(id)],
  history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
  accepts_external_input: false, ...extra,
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
      // Chrome pings the socket; without a pong it drops the connection.
      if (opcode === 0x9) { socket.write(Buffer.concat([Buffer.from([0x8a, payload.length]), payload])); return; }
      if (opcode === 0x1) { try { onJson(JSON.parse(payload.toString("utf8"))); } catch {} }
    }
  });
  return { send: (event) => socket.write(encodeFrame(event)), close: () => socket.end() };
}

async function startHost() {
  const commands = [];
  const peers = new Set();
  let eventSeq = 0;
  let hellos = 0;
  const helloLog = [];
  const names = new Map([["s-a", "Alice"], ["s-b", "Bob"], ["s-c", "Carol"]]);
  const ordinals = new Map([["s-a", 0], ["s-b", 1], ["s-c", 2]]);
  const groups = new Map();
  // Scripted knobs for the scenarios: which rename to refuse and why, and
  // whether a team creation is refused.
  const scripted = { refuseRename: new Map(), refuseTeam: false, dropTeams: false };
  const project = (group) => ({ id: group.id, name: group.name, has_system_prompt: false, needs_lead: group.needs_lead === true });
  const broadcast = (event) => {
    const frame = { type: "semantic_event", event_seq: ++eventSeq, event };
    for (const peer of peers) peer.send(frame);
  };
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
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      const reply = (event) => peer.send({ ...event, request_id: command.command_id });
      const ack = (status, error) => reply({ type: "command_ack", command_id: command.command_id, status, ...(error ? { error } : {}) });
      if (command.type === "session_rename") {
        const reason = scripted.refuseRename.get(command.session_id) ?? scripted.refuseRename.get("*");
        if (reason) { scripted.refuseRename.delete(command.session_id); ack("rejected", reason); return; }
        names.set(command.session_id, command.display_name);
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        broadcast({ type: "session_renamed", session_id: command.session_id, display_name: command.display_name });
      } else if (command.type === "session_group_create") {
        if (scripted.refuseTeam) { scripted.refuseTeam = false; ack("rejected", "session_group_name_taken"); return; }
        if (scripted.dropTeams) { scripted.dropTeams = false; ack("accepted"); return; }
        const id = `team-${groups.size + 1}`;
        groups.set(id, { id, name: command.name });
        reply({ type: "command_ack", command_id: command.command_id, status: "accepted" });
        broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) });
      } else if (command.type === "session_create") {
        const id = `s-${names.size + 1}`;
        names.set(id, command.display_name);
        ordinals.set(id, [...names.keys()].length);
        ack("accepted");
        broadcast({ type: "session_created", session: session(id, command.display_name, { group_id: command.group_id ?? null, ordinal: ordinals.get(id) }) });
      } else ack("accepted");
    });
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    const snapshot = {
      server: {
        version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
        supports_session_system_prompt: true, supports_session_create_endpoint: false,
        mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
        runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
        model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
      },
      sessions: [...names].map(([sid, name]) => session(sid, name, { ordinal: ordinals.get(sid) ?? 0 })),
      role_library: { roles: [], groups: [] },
      session_groups: [...groups.values()].map(project),
    };
    hellos += 1;
    helloLog.push({ hello: hellos, after: commands.slice(-2).map((c) => c.type), t: Date.now() % 100000 });
    // The cursor is the Host's real sequence: a reload must adopt the
    // current baseline, not see a gap and reconnect.
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: eventSeq });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands, names, groups, scripted,
    wsState: () => ({ peers: peers.size, hellos, helloLog }),
    /** A team list the Host sends for another reason (no creation by this client). */
    groupsUpdated() { broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) }); },
    /** The Host adds a member to a team (created elsewhere) and projects it. */
    addMember(sid, name, groupId) {
      names.set(sid, name);
      ordinals.set(sid, [...names.keys()].length);
      broadcast({ type: "session_created", session: session(sid, name, { group_id: groupId, ordinal: ordinals.get(sid) }) });
    },
    /** The Host's mandatory lead choice appears (a team now needs a lead). */
    needsLead(groupId) {
      groups.get(groupId).needsLead = true;
      broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) });
    },
    close() { for (const peer of peers) peer.close(); return new Promise((resolve) => server.close(resolve)); },
  };
}

const notice = `document.querySelector('dialog.session-notice[open]')`;
const renameInput = (sid) => `document.querySelector('.session-row[data-session-id="${sid}"] .session-rename-input')`;
const rowName = (sid) => `document.querySelector('.session-row[data-session-id="${sid}"] .session-name')?.textContent`;
const moreButton = (sid) => `document.querySelector('.session-row[data-session-id="${sid}"] .session-more-button')`;
const setValue = (el, value) => `(() => { const input = ${el}; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`;
const activeIs = (el) => `document.activeElement === ${el}`;

async function main() {
  const host = await startHost();
  const pageErrors = [];
  const browser = await startBrowser(host.url, pageErrors, ["--lang=zh-CN", "--accept-lang=zh-CN"]);
  const key = async (k, code, vk, text) => {
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: k, code, windowsVirtualKeyCode: vk, ...(text ? { text, unmodifiedText: text } : {}) });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk });
  };
  // A real pointer click: the row's "more" control only appears on hover.
  const click = async (selector) => {
    const point = await browser.evaluate(`(() => { const r = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return r && { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
    assert(point, `not clickable: ${selector}`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y });
    await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
  };
  const row = (sid) => `.session-row[data-session-id="${sid}"]`;
  const openRename = async (sid) => {
    // The row's controls only appear on hover.
    await browser.evaluate(`document.querySelector('${row(sid)}')?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))`);
    const center = await browser.evaluate(`(() => { const r = document.querySelector('${row(sid)}').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: center.x, y: center.y });
    await waitFor(() => browser.evaluate(`!!document.querySelector('${row(sid)} .session-more-button') && getComputedStyle(document.querySelector('${row(sid)} .session-more-button')).opacity === '1'`), "row controls on hover");
    await click(`${row(sid)} .session-more-button`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('${row(sid)} .session-rename-action')`), "rename action in the menu");
    await click(`${row(sid)} .session-rename-action`);
    await waitFor(() => browser.evaluate(`!!${renameInput(sid)}`), "rename editor");
    await waitFor(() => browser.evaluate(activeIs(renameInput(sid))), "editor focused");
  };
  try {
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-a"]')`), "rows", 15000).catch(async (error) => {
      throw new Error(`${error.message}; pageErrors=${JSON.stringify(pageErrors)} commands=${JSON.stringify(host.commands)} ws=${host.wsState()}`);
    });
    assert(!(await browser.evaluate(`!!${notice}`)), "no notice on a plain load");

    // ① The Host refuses the name (taken) -----------------------------
    host.scripted.refuseRename.set("s-a", "Agent name already exists");
    await openRename("s-a");
    await browser.evaluate(setValue(renameInput("s-a"), "alice-taken"));
    await key("Enter", "Enter", 13, "\r");
    await waitFor(() => host.commands.some((c) => c.type === "session_rename" && c.display_name === "alice-taken"), "rename sent");
    await waitFor(() => browser.evaluate(`!!${notice}`), "notice after the refusal", 6000).catch(async (error) => {
      throw new Error(`${error.message}; commands=${JSON.stringify(host.commands)} pageErrors=${JSON.stringify(pageErrors)}`);
    });
    assert(await browser.evaluate(`document.querySelectorAll('dialog.session-notice').length === 1`), "exactly one notice");
    const detail = await browser.evaluate(`${notice}.querySelector('.session-notice-detail').textContent`);
    assert(detail === "名称「alice-taken」已被占用，请换一个。", `compact taken copy: ${detail}`);
    assert(await browser.evaluate(`${notice}.querySelectorAll('.decision-actions button').length === 1`), "one button for a refused rename");
    assert(await browser.evaluate(`!document.querySelector('.session-rename-notice') && !document.querySelector('.session-team-offer')`), "no sidebar card remains");
    assert(await browser.evaluate(`${notice}.open && getComputedStyle(${notice}).position === 'fixed'`), "a real modal dialog");
    // Only one rename went out: Enter then the notice taking focus made the
    // editor blur, and that blur must not submit again.
    await sleep(250);
    assert(host.commands.filter((c) => c.type === "session_rename").length === 1, `blur after Enter did not submit twice: ${host.commands.filter((c) => c.type === "session_rename").length}`);
    // Tab stays inside the modal (native focus trap).
    await key("Tab", "Tab", 9);
    assert(await browser.evaluate(`${notice}.contains(document.activeElement)`), "Tab stays inside the notice");
    // Esc: the same Agent returns to its editor with the refused draft and focus.
    await key("Escape", "Escape", 27);
    await waitFor(() => browser.evaluate(`!${notice}`), "Esc closes the notice");
    await waitFor(() => browser.evaluate(`!!${renameInput("s-a")}`), "the same Agent is editing again");
    assert((await browser.evaluate(`${renameInput("s-a")}.value`)) === "alice-taken", "refused draft kept");
    await waitFor(() => browser.evaluate(activeIs(renameInput("s-a"))), "focus back in the editor");
    assert(await browser.evaluate(`${renameInput("s-a")}.readOnly === false`), "editable again");
    // Nothing was taken as a success: the Host still has the old name and no
    // second rename went out until the user answers.
    assert(host.names.get("s-a") === "Alice", "the Host still has the old name");
    assert(host.commands.filter((c) => c.type === "session_rename").length === 1, "still exactly one rename went out");
    // Retry with a name the Host accepts: Enter closes the editor for good.
    await browser.evaluate(setValue(renameInput("s-a"), "Alicia"));
    await key("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(rowName("s-a"))) === "Alicia", "Host projected the new name");
    await waitFor(() => browser.evaluate(`!${renameInput("s-a")} && !${notice}`), "editor closed after the commit");
    assert(host.names.get("s-a") === "Alicia", "the Host has the new name");

    // X (close) is the same way back; the button too ----------------------
    host.scripted.refuseRename.set("s-a", "Agents are still restoring; please retry");
    await openRename("s-a");
    await browser.evaluate(setValue(renameInput("s-a"), "Alba"));
    await browser.evaluate(`${renameInput("s-a")}.blur()`);
    await waitFor(() => browser.evaluate(`!!${notice}`), "notice after a blur submit");
    assert((await browser.evaluate(`${notice}.querySelector('.session-notice-detail').textContent`)).includes("恢复中"), "other Host reasons keep their text");
    await sleep(200);
    // (alice-taken refused, Alicia committed, Alba) — the blur sent exactly one.
    assert(host.commands.filter((c) => c.type === "session_rename").length === 3, `a blur submit is sent once: ${JSON.stringify(host.commands.filter((c) => c.type === "session_rename"))}`);
    await browser.evaluate(`${notice}.querySelector('.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${notice} && !!${renameInput("s-a")}`), "X returns to the editor");
    assert((await browser.evaluate(`${renameInput("s-a")}.value`)) === "Alba", "draft kept after X");
    await waitFor(() => browser.evaluate(activeIs(renameInput("s-a"))), "focus back in the editor after X");
    // A blank name is caught locally (nothing sent) and reported the same way.
    await browser.evaluate(setValue(renameInput("s-a"), "   "));
    await key("Enter", "Enter", 13, "\r");
    await waitFor(() => browser.evaluate(`!!${notice}`), "notice for a blank name");
    assert(host.commands.filter((c) => c.type === "session_rename").length === 3, "a blank name is not sent");
    await browser.evaluate(`${notice}.querySelector('.decision-actions .primary').click()`);
    await waitFor(() => browser.evaluate(`!${notice} && !!${renameInput("s-a")}`), "the button returns to the editor");
    // Escape in the editor gives the edit up without submitting.
    await waitFor(() => browser.evaluate(activeIs(renameInput("s-a"))), "focus back after the button");
    await key("Escape", "Escape", 27);
    await waitFor(() => browser.evaluate(`!${renameInput("s-a")} && !${notice}`), "Escape in the editor ends the edit");
    await sleep(200);
    assert(host.commands.filter((c) => c.type === "session_rename").length === 3, "Escape did not submit");
    const realErrors = pageErrors.filter((e) => !/^Failed to load resource/.test(e));
    assert(realErrors.length === 0, `page errors: ${JSON.stringify(realErrors)}`);
    console.log("PASS rename notice: refusal → centered notice (compact taken copy, one button, real modal, Tab trapped) → Esc/X/button return to the same editor with draft+focus; Enter-then-blur and blur send exactly one rename; retry commits via the Host; blank name is local; other Host reasons keep their text; Escape in the editor never submits");
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error); process.exit(1); });
