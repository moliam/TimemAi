// The team creation dialog closes only on the Host's typed result of ITS
// command, against the built dist and an in-process scripted Host (the
// Host's own creation is covered by the real-Host team scripts).
//
// Typed-result isolation: an `accepted` ACK alone, the team's projection
//    (a member Session and a group list) without the result, or another
//    request's `session_group_created` never close the dialog, enter an
//    Agent or move the focus; only this request's result does (the admin
//    it names is entered and the header names the team); a reload does not
//    replay the command; a refusal keeps the dialog and the draft and names
//    the reason; a result that never comes is reported, not guessed.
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
  // The Session projections as the Host published them (a member keeps its
  // team across a reload).
  const published = new Map();
  const groups = new Map();
  // How the scripted Host answers the next creation. `ok` is the real v2
  // sequence: ACK, the admin's Session, the group list, then the typed
  // result. The others stop short or answer for someone else.
  const scripted = { refuseRename: new Map(), create: "ok" };
  const project = (group) => ({ id: group.id, name: group.name, version: 2, lead_session_id: group.admin, members: [{ session_id: group.admin, display_name: group.admin_name, role: "admin", index: 1 }] });
  const broadcasts = [];
  const results = [];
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
        const mode = scripted.create;
        scripted.create = "ok";
        if (mode === "refuse") { ack("rejected", "session_group_name_duplicate"); return; }
        ack("accepted");
        if (mode === "ack-only") return;
        const id = `team-${groups.size + 1}`;
        const adminId = `s-admin-${groups.size + 1}`;
        const admin = session(adminId, "管理员-1", { group_id: id, ordinal: [...names.keys()].length, team_role: "admin", team_index: 1 });
        names.set(adminId, "管理员-1");
        ordinals.set(adminId, [...names.keys()].length);
        published.set(adminId, admin);
        // The admin's Session and the group are background facts of the Host
        // (not this client's request), published before the result.
        broadcast({ type: "session_created", session: admin, user_initiated: false });
        groups.set(id, { id, name: command.name, admin: adminId, admin_name: "管理员-1" });
        broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) });
        if (mode === "projection-only") return;
        // The typed result is this peer's reply, not a broadcast.
        results.push({ request_id: command.command_id, group_id: id, admin_session_id: adminId, mode });
        const own = () => reply({ type: "session_group_created", group_id: id, admin_session_id: adminId });
        if (mode === "other-request") {
          // Another request's result arrives first; this request's own
          // result follows 700 ms later.
          results.push({ request_id: "someone-elses-request", group_id: id, admin_session_id: adminId, mode: "foreign" });
          peer.send({ type: "session_group_created", request_id: "someone-elses-request", group_id: id, admin_session_id: adminId });
          setTimeout(own, 700);
          return;
        }
        own();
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
      sessions: [...names].map(([sid, name]) => published.get(sid) ?? session(sid, name, { ordinal: ordinals.get(sid) ?? 0 })),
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
    url: `http://127.0.0.1:${server.address().port}/`, commands, names, groups, scripted, broadcasts, results,
    wsState: () => ({ peers: peers.size, hellos }),
    /** A team list the Host sends for another reason (no creation by this client). */
    groupsUpdated() { broadcast({ type: "session_groups_updated", groups: [...groups.values()].map(project) }); },
    close() { for (const peer of peers) peer.close(); return new Promise((resolve) => server.close(resolve)); },
  };
}


async function main() {
  const host = await startHost();
  const pageErrors = [];
  const browser = await startBrowser(host.url, pageErrors, ["--lang=zh-CN", "--accept-lang=zh-CN"]);
  const createDialog = "dialog[data-testid='team-create-dialog'][open]";
  const nameInput = `${createDialog} .team-create-name input`;
  const entered = "[data-testid='team-entered-notice']";
  const creates = () => host.commands.filter((c) => c.type === "session_group_create");
  const setValue = (el, value) => `(() => { const input = ${el}; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`;
  // The dialog is opened the way a user does (split menu), the name typed,
  // and the form submitted; the knobs decide what the Host answers.
  const openDialog = async () => {
    await waitFor(() => browser.evaluate(`!!document.querySelector('.split-button-arrow:not([disabled])')`), "split arrow ready");
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.split-button-menu')`), "split menu");
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === '新建团队')?.click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector(${JSON.stringify(createDialog)})`), "create dialog opens");
    // The dialog focuses its name field once it is open (a paint later).
    await waitFor(async () => (await browser.evaluate(`document.activeElement === document.querySelector(${JSON.stringify(nameInput)})`)) === true, "the name takes the focus on open", 4000);
  };
  const submit = async (name) => {
    await browser.evaluate(setValue(`document.querySelector(${JSON.stringify(nameInput)})`, name));
    await browser.evaluate(`document.querySelector(${JSON.stringify(createDialog + " [data-testid='team-create-submit']")}).click()`);
  };
  // Commands the client sends on its own after a result (selecting the admin
  // reads its usage/mailbox and focuses it) are reads, not writes.
  const writes = (list) => list.filter((c) => !["session_focus", "session_resource_usage_query", "mailbox_get", "turn_history_get", "session_get"].includes(c.type));
  const dialogState = () => browser.evaluate(`(() => { const d = document.querySelector(${JSON.stringify(createDialog)}); return { open: !!d, name: document.querySelector(${JSON.stringify(nameInput)})?.value ?? null, submitDisabled: d?.querySelector("[data-testid='team-create-submit']")?.disabled ?? null, error: d?.querySelector('.team-create-error')?.textContent ?? null }; })()`);
  // The entered Agent, by Session id (names are the Host's): the page opens
  // on the first listed Agent, and that is the baseline nothing may change.
  const activeRow = () => browser.evaluate(`document.querySelector('.session-row.active')?.dataset.sessionId ?? null`);
  const composerFocused = () => browser.evaluate(`document.activeElement?.closest('.composer, textarea') !== null || document.activeElement?.tagName === 'TEXTAREA'`);
  try {
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-a"]')`), "rows", 15000).catch(async (error) => {
      throw new Error(`${error.message}; pageErrors=${JSON.stringify(pageErrors)} commands=${JSON.stringify(host.commands)} ws=${JSON.stringify(host.wsState())}`);
    });
    await waitFor(async () => (await activeRow()) !== null, "a listed Agent is entered on a plain load");
    const baseline = await activeRow();
    assert(!(await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)), "no entered notice on a plain load");
    // The team list alone (another reason) never enters anything or opens
    // a dialog: it is a projection, not this client's result.
    host.groupsUpdated();
    await sleep(300);
    assert(!(await browser.evaluate(`!!document.querySelector(${JSON.stringify(createDialog)})`)) && (await activeRow()) === baseline && !(await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)), "a team list alone enters nothing");

    // ① An accepted ACK alone is not a result: the dialog stays, busy, with
    //    the draft; nothing is entered, nothing else is written. Then the
    //    Host's silence is reported (not guessed) and the draft survives.
    await openDialog();
    host.scripted.create = "ack-only";
    const before1 = host.commands.length;
    await submit("静默");
    await waitFor(() => creates().length === 1, "one session_group_create is sent");
    await sleep(700);
    let state = await dialogState();
    assert(state.open && state.name === "静默" && state.submitDisabled === true, `ACK alone keeps the dialog busy with the draft: ${JSON.stringify(state)}`);
    assert((await activeRow()) === baseline && !(await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)), "ACK alone enters no Agent and shows no entered notice");
    assert(writes(host.commands.slice(before1)).length === 1, `nothing else is written while waiting: ${JSON.stringify(writes(host.commands.slice(before1)))}`);
    await waitFor(async () => (await dialogState()).error !== null, "an unanswered creation is reported", 15000);
    state = await dialogState();
    assert(state.open && state.name === "静默" && state.submitDisabled === false && /无法确认操作结果/.test(state.error), `the unconfirmed result keeps the dialog and the draft: ${JSON.stringify(state)}`);
    assert((await activeRow()) === baseline && !(await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)), "the timeout enters nothing");
    // Retry with the real answer: the result (not the earlier ACK) closes
    // the dialog, enters the admin it names and the header names the team.
    const before2 = host.commands.length;
    await submit("回执");
    await waitFor(() => creates().length === 2, "the retry is sent");
    await waitFor(async () => !(await dialogState()).open, "the typed result closes the dialog");
    // The retry's own result is the one that closed the dialog: the first
    // (unanswered) creation never got one.
    assert(host.results.length === 1 && host.results[0].request_id === creates()[1].command_id, `the Host sent exactly the retry's typed result: ${JSON.stringify(host.results)}`);
    assert(writes(host.commands.slice(before2)).length === 1, `only the creation is written on success: ${JSON.stringify(writes(host.commands.slice(before2)))}`);
    const firstAdmin = [...host.groups.values()].find((g) => g.name === "回执")?.admin;
    await waitFor(async () => (await activeRow()) === firstAdmin, "the admin the result names is entered");
    assert((await browser.evaluate(`document.querySelector(${JSON.stringify(entered)})?.textContent ?? ''`)).includes("回执"), `the header names the team: ${await browser.evaluate(`document.querySelector(${JSON.stringify(entered)})?.textContent`)}`);
    await waitFor(async () => (await composerFocused()), "the composer takes the focus after the result", 8000);

    // ② The projection without the result (admin Session + group list) is
    //    not a confirmation either: the dialog stays open with its draft,
    //    the new admin is listed in the team but not entered, the focus
    //    stays in the dialog, and a reload replays nothing.
    await openDialog();
    host.scripted.create = "projection-only";
    const before3 = host.commands.length;
    await submit("仅投影");
    await waitFor(() => creates().length === 3, "the third creation is sent");
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-team-block[data-team-id="team-2"] .session-row')`), "the projected team and admin are listed");
    await sleep(500);
    state = await dialogState();
    // The projection names a new admin: entering it would switch the active
    // Agent and hand the composer the focus. Neither happens.
    assert(state.open && state.name === "仅投影" && (await activeRow()) === firstAdmin && !(await composerFocused()), `the projection alone keeps the dialog and the draft, enters nothing and leaves the focus alone: ${JSON.stringify({ ...state, active: await activeRow(), composer: await composerFocused() })}`);
    assert(writes(host.commands.slice(before3)).length === 1, `the projection alone writes nothing more: ${JSON.stringify(writes(host.commands.slice(before3)))}`);
    await waitFor(async () => (await dialogState()).error !== null, "the projection alone is not a confirmation", 15000);
    assert((await activeRow()) === firstAdmin && !(await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)), "the second admin is not entered: the active Agent is still the first one");
    // Reload: the dialog and its pending command are gone, the Host's team
    // stays listed (projection), nothing is replayed or entered.
    const createsBeforeReload = creates().length;
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-row[data-session-id="s-a"]')`), "reloaded");
    await sleep(500);
    assert(creates().length === createsBeforeReload, "a reload replays no creation");
    assert(!(await browser.evaluate(`!!document.querySelector(${JSON.stringify(createDialog)})`)), "no dialog after a reload");
    assert(await browser.evaluate(`!!document.querySelector('.session-team-block[data-team-id="team-2"] .session-row')`), "the Host's team is still listed after the reload");
    const secondAdmin = [...host.groups.values()].find((g) => g.name === "仅投影")?.admin;
    assert((await activeRow()) !== secondAdmin, "the reload does not enter the unanswered team's admin");

    // ③ Another request's typed result is left for its own consumer: the
    //    dialog waiting on this request does not take it.
    await openDialog();
    host.scripted.create = "other-request";
    const beforeOther = host.commands.length;
    await submit("他人回执");
    await waitFor(() => creates().length === createsBeforeReload + 1, "the fourth creation is sent");
    await waitFor(() => host.results.some((r) => r.mode === "foreign"), "the foreign result was sent", 8000);
    // Between the foreign result and its own: still open, busy, draft kept,
    // nothing entered.
    state = await dialogState();
    assert(state.open && state.name === "他人回执" && state.submitDisabled === true && (await activeRow()) === firstAdmin, `another request's result does not close this dialog: ${JSON.stringify(state)}`);
    assert(writes(host.commands.slice(beforeOther)).length === 1, `the foreign result writes nothing: ${JSON.stringify(writes(host.commands.slice(beforeOther)))}`);
    await waitFor(async () => !(await dialogState()).open, "its own result closes the dialog", 8000);
    const fourthAdmin = [...host.groups.values()].find((g) => g.name === "他人回执")?.admin;
    await waitFor(async () => (await activeRow()) === fourthAdmin, "its own result enters its admin");
    await waitFor(async () => (await browser.evaluate(`document.querySelector(${JSON.stringify(entered)})?.textContent ?? ''`)).includes("他人回执"), "the header names the fourth team");

    // ④ A refusal keeps the dialog and the draft, names the reason in the
    //    dialog (a modal notice is the rename's way, not this dialog's), and
    //    releases the buttons for a corrected retry.
    await openDialog();
    host.scripted.create = "refuse";
    await submit("重名");
    await waitFor(() => creates().length === createsBeforeReload + 2, "the fifth creation is sent");
    await waitFor(async () => (await dialogState()).error !== null, "the refusal is reported in the dialog");
    state = await dialogState();
    assert(state.open && state.name === "重名" && state.submitDisabled === false && /已有同名团队/.test(state.error), `the refusal keeps the draft and names the reason: ${JSON.stringify(state)}`);
    assert((await activeRow()) === fourthAdmin, "a refusal enters nothing: the active Agent is unchanged");
    // Cancel: nothing was created, the dialog is gone, the focus returns to
    // the entry (the split arrow).
    await browser.evaluate(`document.querySelector(${JSON.stringify(createDialog + " .team-create-actions .secondary")}).click()`);
    await waitFor(async () => !(await dialogState()).open, "Cancel closes the dialog");
    await waitFor(async () => (await browser.evaluate(`document.activeElement?.classList.contains('split-button-arrow') ?? false`)), "the focus returns to the entry", 4000);
    // A team list for another reason after the refusal matches nothing.
    const enteredBefore = await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`);
    host.groupsUpdated();
    await sleep(300);
    assert(!(await browser.evaluate(`!!document.querySelector(${JSON.stringify(createDialog)})`)) && (await browser.evaluate(`!!document.querySelector(${JSON.stringify(entered)})`)) === enteredBefore, "a later team list matches no pending creation");
    assert(creates().length === createsBeforeReload + 2, `exactly the scripted creations were sent: ${creates().length}`);
    const realErrors = pageErrors.filter((e) => !/^Failed to load resource/.test(e));
    assert(realErrors.length === 0, `page errors: ${JSON.stringify(realErrors)}`);
    // One page load + one reload: every other hello would be an unexpected reconnect.
    assert(host.wsState().hellos === 2, `unexpected reconnects: ${JSON.stringify(host.wsState())}`);
    console.log("PASS team creation typed-result isolation: ACK alone / projection alone / another request's result keep the dialog (busy, draft) and enter nothing; unconfirmed and refused results stay in the dialog with the reason; only this request's result closes it, enters the admin it names and focuses the composer; a reload replays nothing.");
  } finally {
    await browser.close();
    await host.close();
  }
}
main().catch((error) => { console.error(error); process.exit(1); });
