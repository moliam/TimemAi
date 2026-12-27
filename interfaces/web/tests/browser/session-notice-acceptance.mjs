// Sidebar notices as centered dialogs, against the built dist and an
// in-process scripted Host (the Host's own rename/team validation is covered
// by the Rust Host tests).
//
// First Agent: after the Host confirms a NEW team this client created, a
//    centered notice offers its first Agent: "create" opens the existing
//    dialog with the team preselected; "later"/X/Escape create nothing; it
//    does not return after a reload or a reconnect; it never covers another
//    modal (the mandatory lead choice); a refused team creation or a team
//    list that arrives for another reason never opens it.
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
  const names = new Map([["s-a", "Alice"], ["s-b", "Bob"], ["s-c", "Carol"]]);
  const ordinals = new Map([["s-a", 0], ["s-b", 1], ["s-c", 2]]);
  const groups = new Map();
  // Scripted knobs for the scenarios: which rename to refuse and why, and
  // whether a team creation is refused.
  const scripted = { refuseRename: new Map(), refuseTeam: false, dropTeams: false };
  const project = (group) => ({ id: group.id, name: group.name, has_system_prompt: false, needs_lead: group.needs_lead === true });
  const broadcasts = [];
  const broadcast = (event) => {
    const frame = { type: "semantic_event", event_seq: ++eventSeq, event };
    broadcasts.push({ seq: eventSeq, type: event.type, peers: peers.size, names: event.groups?.map((g) => g.name) });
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
    // The cursor is the Host's real sequence: a reload must adopt the
    // current baseline, not see a gap and reconnect.
    peer.send({ type: "hello", snapshot, event_cursor: eventSeq, event_replay_floor: eventSeq });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands, names, groups, scripted, broadcasts,
    wsState: () => ({ peers: peers.size, hellos }),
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
      groups.get(groupId).needs_lead = true;
      broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) });
    },
    close() { for (const peer of peers) peer.close(); return new Promise((resolve) => server.close(resolve)); },
  };
}

const notice = `document.querySelector('dialog.session-notice[open]')`;
const moreButton = (sid) => `document.querySelector('.session-row[data-session-id="${sid}"] .session-more-button')`;
const setValue = (el, value) => `(() => { const input = ${el}; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`;

async function main() {
  const host = await startHost();
  const pageErrors = [];
  const browser = await startBrowser(host.url, pageErrors, ["--lang=zh-CN", "--accept-lang=zh-CN"]);
  const key = async (k, code, vk, text) => {
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: k, code, windowsVirtualKeyCode: vk, ...(text ? { text, unmodifiedText: text } : {}) });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk });
  };
  // A real pointer click: the row's "more" control only appears on hover.
  try {
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-a"]')`), "rows", 15000).catch(async (error) => {
      throw new Error(`${error.message}; pageErrors=${JSON.stringify(pageErrors)} commands=${JSON.stringify(host.commands)} ws=${host.wsState()}`);
    });
    assert(!(await browser.evaluate(`!!${notice}`)), "no notice on a plain load");

    // ② First Agent: the Host confirms the team this client created --------
    // The team form is opened from the sidebar's split button; the pointer
    // path to it is covered by the team acceptance scripts. Here the form is
    // driven through its own inputs so the notice's trigger (the Host's
    // confirmation of THIS client's creation) is what is under test.
    // The sidebar's split button is a native button: Enter on it opens the
    // menu through the browser's own key handling (as in team-e2e).
    const createTeam = async (name) => {
      // The menu opens and the form's own focus then closes it; sample the
      // timeline once so a regression here is diagnosable.
      const arrowState = () => browser.evaluate(`JSON.stringify({ disabled: document.querySelector('.split-button-arrow')?.disabled, listBusy: document.querySelector('.session-list')?.getAttribute('aria-busy'), reconnect: !!document.querySelector('.reconnect, .connection-lost, [data-reconnecting]'), header: document.querySelector('.chat-header')?.innerText.slice(0, 80) })`);
      await waitFor(async () => !(JSON.parse(await arrowState()).disabled), async () => `split button disabled: ${await arrowState()}`, 8000);
      await browser.evaluate(`(() => { const a = document.querySelector('.split-button-arrow'); window.__menuOpen = false; const probe = setInterval(() => { if (document.querySelector('.split-button-menu')) { window.__menuOpen = true; clearInterval(probe); } }, 20); a.click(); })()`);
      // The form takes focus and the menu closes again: what must hold is
      // that the menu opened and the form appeared.
      await waitFor(() => browser.evaluate(`!!document.querySelector('.session-group-editor input') || window.__menuOpen === true`), async () => `the split menu never opened: ${await arrowState()}`, 6000);
      await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === '新建团队')?.click()`);
      await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === '新建团队')?.click()`);
      await waitFor(() => browser.evaluate(`!!document.querySelector('.session-group-editor input')`), "team form");
      await browser.evaluate(setValue(`document.querySelector('.session-group-editor input')`, name));
      await browser.evaluate(`document.querySelector('.session-group-editor')?.requestSubmit()`);
    };
    await createTeam("Notice team");
    await waitFor(() => browser.evaluate(`!!${notice}`), "first-Agent notice after the Host confirms the team");
    assert((await browser.evaluate(`${notice}.querySelector('h2').textContent`)) === "团队「Notice team」已创建", "the notice names the team");
    assert(await browser.evaluate(`${notice}.querySelectorAll('.decision-actions button').length === 2`), "create and later");
    assert(await browser.evaluate(`${notice}.open`), "a real modal dialog");
    await key("Tab", "Tab", 9);
    assert(await browser.evaluate(`${notice}.contains(document.activeElement)`), "Tab stays inside the notice");
    // Escape = later: nothing is created, and it does not come back.
    await key("Escape", "Escape", 27);
    await waitFor(() => browser.evaluate(`!${notice}`), "Escape dismisses the notice");
    assert(!host.commands.some((c) => c.type === "session_create"), "Escape created nothing");
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-a"]')`), "reloaded");
    await sleep(300);
    assert(!(await browser.evaluate(`!!${notice}`)), "the notice does not return after a reload");
    // A team list that arrives for another reason never opens it.
    host.groupsUpdated();
    await sleep(300);
    assert(!(await browser.evaluate(`!!${notice}`)), "a team list alone opens nothing");
    // A refused team creation never opens it (and clears the pending key).
    host.scripted.refuseTeam = true;
    await createTeam("Refused");
    await waitFor(() => host.commands.some((c) => c.type === "session_group_create" && c.name === "Refused"), "team create sent");
    await sleep(400);
    assert(!(await browser.evaluate(`!!${notice}`)), "a refused team opens no notice");
    host.groupsUpdated();
    await sleep(300);
    assert(!(await browser.evaluate(`!!${notice}`)), "the refused creation is not matched by a later team list");
    // An accepted creation with no team in the list (older Host / race) is
    // not mistaken for a confirmation either.
    host.scripted.dropTeams = true;
    await createTeam("Dropped");
    await waitFor(() => host.commands.some((c) => c.type === "session_group_create" && c.name === "Dropped"), "Dropped sent");
    await sleep(400);
    assert(!(await browser.evaluate(`!!${notice}`)), "no team in the list, no notice");
    // Create: the existing dialog opens with the team preselected.
    await browser.evaluate(`window.__noticeLog = []; window.__noticeProbe = setInterval(() => { window.__noticeLog.push([Date.now() % 100000, document.querySelectorAll('dialog.session-notice').length, document.querySelector('dialog.session-notice h2')?.textContent ?? null]); }, 25);`);
    await createTeam("Second");
    await waitFor(() => browser.evaluate(`!!${notice}`), "notice for Second", 6000).catch(async (error) => {
      const log = await browser.evaluate(`JSON.stringify((window.__noticeLog || []).filter((e) => e[1] > 0).slice(0, 10))`);
      console.log("NOTICE LOG (open samples):", log, "broadcasts:", JSON.stringify(host.broadcasts.slice(-4)), "hellos:", host.wsState());
      const debug = await browser.evaluate(`JSON.stringify({ creates: ${JSON.stringify(host.commands.filter((c) => c.type === "session_group_create").map((c) => c.name))}, groups: ${JSON.stringify([...host.groups.values()].map((g) => g.name))}, arrowDisabled: document.querySelector('.split-button-arrow')?.disabled, editor: !!document.querySelector('.session-group-editor'), teamBlocks: [...document.querySelectorAll('.session-group-name')].map((e) => e.textContent) })`);
      throw new Error(`${error.message}; ${debug}`);
    });
    const secondId = [...host.groups].find(([, g]) => g.name === "Second")?.[0];
    await browser.evaluate(`${notice}.querySelector('.decision-actions .primary').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.new-session-backdrop .session-group-choice select')`), "create dialog from the notice");
    assert((await browser.evaluate(`document.querySelector('.new-session-backdrop .session-group-choice select')?.value`)) === secondId, "the team is preselected");
    assert(!(await browser.evaluate(`!!${notice}`)), "the notice is gone once the dialog opens");
    await browser.evaluate(setValue(`document.querySelector('.new-session-backdrop input[type="text"], .new-session-backdrop input:not([type])')`, "Dan"));
    await browser.evaluate(`Array.from(document.querySelectorAll('.new-session-backdrop button')).find((b) => /create|创建/i.test(b.textContent))?.click()`);
    await waitFor(() => host.commands.some((c) => c.type === "session_create" && c.group_id === secondId), "created in the team");
    await waitFor(() => browser.evaluate(`!document.querySelector('.new-session-backdrop')`), "dialog closed");
    // Never on top of the mandatory lead choice: a team that needs a lead
    // is asked first; the notice waits and shows once that is resolved.
    await createTeam("Third");
    await waitFor(() => host.commands.some((c) => c.type === "session_group_create" && c.name === "Third"), "Third sent");
    const thirdId = [...host.groups].find(([, g]) => g.name === "Third")?.[0];
    host.addMember("s-e", "Eve", thirdId);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-e"]')`), "Eve projected in the team");
    host.needsLead(thirdId);
    await waitFor(() => browser.evaluate(`!!document.querySelector('dialog.team-lead-required[open]')`), "the lead choice is asked", 8000).catch(async (error) => {
      const debug = await browser.evaluate(`JSON.stringify({ third: [...document.querySelectorAll('.session-team-block')].map((b) => [b.dataset.teamId, b.querySelector('.session-group-name')?.textContent]), eve: !!document.querySelector('.session-row[data-session-id="s-e"]'), notice: !!document.querySelector('dialog.session-notice[open]') })`);
      throw new Error(`${error.message}; ${debug}`);
    });
    await sleep(300);
    assert(!(await browser.evaluate(`!!${notice}`)), "the first-Agent notice waits behind the lead choice");
    // Resolve the lead the way the Host does; the notice then takes its turn.
    host.groups.get(thirdId).needs_lead = false;
    host.groups.get(thirdId).lead_session_id = "s-e";
    host.groupsUpdated();
    await waitFor(() => browser.evaluate(`!document.querySelector('dialog.team-lead-required[open]')`), "lead choice closed");
    await waitFor(() => browser.evaluate(`!!${notice}`), "the notice shows after the lead choice");
    assert((await browser.evaluate(`${notice}.querySelector('h2').textContent`)).includes("Third"), "it is the waiting team's notice");
    // X = later.
    await browser.evaluate(`${notice}.querySelector('.icon-button').click()`);
    await waitFor(() => browser.evaluate(`!${notice}`), "X dismisses");
    assert(host.commands.filter((c) => c.type === "session_create").length === 1, "later created nothing");
    // Narrow screen: the notice fits and stays centered.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 780, deviceScaleFactor: 1, mobile: true });
    await createTeam("Narrow");
    await waitFor(() => browser.evaluate(`!!${notice}`), "notice for Narrow");
    const box = await browser.evaluate(`(() => { const r = ${notice}.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, vw: innerWidth, vh: innerHeight }; })()`);
    assert(box.left >= 0 && box.right <= box.vw && box.top >= 0 && box.bottom <= box.vh, `notice fits: ${JSON.stringify(box)}`);
    assert(Math.abs((box.left + box.right) / 2 - box.vw / 2) < 2 && Math.abs((box.top + box.bottom) / 2 - box.vh / 2) < 2, `centered: ${JSON.stringify(box)}`);
    await browser.evaluate(`${notice}.querySelector('.decision-actions .secondary').click()`);
    await waitFor(() => browser.evaluate(`!${notice}`), "Later dismisses on the narrow screen");
    await browser.call("Emulation.clearDeviceMetricsOverride");
    const realErrors = pageErrors.filter((e) => !/^Failed to load resource/.test(e));
    assert(realErrors.length === 0, `page errors: ${JSON.stringify(realErrors)}`);
    // One page load + one reload: every other hello would be an unexpected reconnect.
    assert(host.wsState().hellos === 2, `unexpected reconnects: ${JSON.stringify(host.wsState())}`);
    console.log("PASS first-Agent notice: after the Host confirms this client's team → centered dialog (create + later, Tab trapped); Escape/later/X create nothing and it does not return after a reload; a team list alone, a refused creation and a creation without a team in the list never open it; create opens the existing dialog with the team preselected; it waits behind the mandatory lead choice; narrow screen centered");
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error); process.exit(1); });
