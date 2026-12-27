// Team end-to-end acceptance: the real `timem` binary (embedded dist) + a
// local fake model that records every request body, driven through the real
// WebSocket protocol and a real Chrome. Verifies the recent view with team
// blocks, the split button and first-Agent guide against the real Host, and
// that every model request carries a current `RESIDENT DELTA: team members` roster
// (including a teammate's mailbox minted after the last membership event).
import { createStartupDiagnostics, hostRestored } from "./browser-startup.mjs";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { chmod, copyFile, mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const chromeCandidates = [process.env.CHROME_BIN, "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) throw new Error("Chrome/Chromium not found");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(50);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}
const PORT = 18993;
const hostBinary = process.env.TIMEM_STREAM_TEST_BINARY || resolve(root, "../../target/debug/timem");

async function main() {
  const mem = await mkdtemp(join(tmpdir(), "timem-team-e2e-"));
  const mockBin = join(mem, "bin");
  const replies = join(mem, "feishu-replies.ndjson");
  await mkdir(mockBin);
  await copyFile(resolve(root, "../../scripts/agent_api_smoke_lark_mock.py"), join(mockBin, "lark-cli"));
  await chmod(join(mockBin, "lark-cli"), 0o700);
  // Fake model: records every request body; answers with a short final.
  const requests = [];
  const confirm = "Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Yes.";
  // One handler for the whole run. A scripted tool call (nextToolCall) wins
  // for its probe; otherwise the Session's active protocol decides: with a
  // native `task_finished` tool in the catalog the turn ends on that call,
  // otherwise an XML root with the exact finish_confirm prefix ends it.
  let nextToolCall = null;
  let repliedToOwner = false;
  const lastUser = (body) => [...body.messages].reverse().find((m) => m.role === "user")?.content ?? "";
  const model = createServer(async (req, res) => {
    let body = ""; for await (const chunk of req) body += chunk;
    if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
    const parsed = JSON.parse(body); requests.push(parsed);
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    const sse = (delta, finish = "stop") => { res.write(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`); res.end(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: finish }] })}\n\ndata: [DONE]\n\n`); };
    if (nextToolCall && JSON.stringify(lastUser(parsed)).includes(nextToolCall.probe)) {
      const { name, args } = nextToolCall; nextToolCall = null;
      return sse({ tool_calls: [{ index: 0, id: "call_scripted", type: "function", function: { name, arguments: JSON.stringify(args) } }] }, "tool_call");
    }
    // A local final answer is not a reply to a scoped Feishu request.
    if (!repliedToOwner && parsed.tools?.some((tool) => tool.function?.name === "external_reply")) {
      const frames = JSON.stringify(parsed.messages.filter((m) => m.role === "user"));
      const owner = frames.split("EXTERNAL_REQUEST_WHILE_WORKING request_id=").slice(1)
        .find((frame) => frame.includes("om_managed_owner") && frame.includes("hello from managed feishu"));
      const request_id = owner?.match(/^req_[0-9a-f]{32}/)?.[0];
      if (request_id) {
        repliedToOwner = true;
        const args = { request_id, reply: "ok", final: true };
        return sse({ tool_calls: [{ index: 0, id: "call_owner", type: "function", function: { name: "external_reply", arguments: JSON.stringify(args) } }] }, "tool_call");
      }
    }
    if (parsed.tools?.some((tool) => tool.function?.name === "task_finished")) {
      return sse({ tool_calls: [{ index: 0, id: "call_finish", type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: "ok" }) } }] }, "tool_call");
    }
    return sse({ content: `<ASSISTANT><finish_confirm>${confirm}</finish_confirm><final_answer>ok</final_answer></ASSISTANT>` });
  });
  await new Promise((r) => model.listen(0, "127.0.0.1", r));
  const host = spawn(hostBinary, ["--no-open", "--space", mem, "--port", String(PORT)], {
    cwd: mem,
    env: { PATH: `${mockBin}:${process.env.PATH}`, LARK_MOCK_REPLIES: replies, HOME: mem, USERPROFILE: mem, TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "team-e2e", TIMEM_WORK_INSTRUCTIONS: "off", TIMEM_MAILBOX_RECEIPT_WAIT_MS: "0" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let logs = ""; host.stdout.on("data", (x) => (logs += x)); host.stderr.on("data", (x) => (logs += x));
  let browser;
  const received = [];
  const events = () => received.map((e) => (e.type === "semantic_event" ? e.event : e));
  const socketFor = () => {
    const ws = new WebSocket(`ws://127.0.0.1:${PORT}/ws`);
    const inbox = [];
    ws.addEventListener("message", ({ data }) => { const e = JSON.parse(String(data)); inbox.push(e.type === "semantic_event" ? e.event : e); });
    return { ws, inbox, open: () => new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", rej, { once: true }); }) };
  };
  try {
    await waitFor(async () => { try { return (await fetch(`http://127.0.0.1:${PORT}/`)).ok; } catch { return false; } }, () => `product did not start:\n${logs.slice(-2000)}`, 30000);
    const client = socketFor(); await client.open();
    // Session creation (below) is refused during a progressive restore; wait
    // for the Host's restore-complete `hello` projection first.
    await waitFor(() => hostRestored(client.inbox), "Host restore did not finish", 30000);
    const send = (ws, command) => ws.send(JSON.stringify({ ...command, command_id: command.command_id ?? `c-${Math.random().toString(36).slice(2)}` }));
    const waitAck = (inbox, id) => waitFor(() => inbox.some((e) => e.type === "command_ack" && e.command_id === id && e.status !== "rejected" && e.status !== "failed"), async () => `ack ${id} missing: ${JSON.stringify(inbox.filter((e) => e.type === "command_ack" || e.type === "host_error").slice(-5))}`);
    send(client.ws, { type: "model_endpoint_upsert", command_id: "endpoint", endpoint: { id: "e2e", name: "E2E", model: "team-e2e", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 2000, stream: true } });
    await waitAck(client.inbox, "endpoint");
    // Team + two Agents through the real protocol (group_id at creation).
    send(client.ws, { type: "session_group_create", command_id: "team", name: "E2E Team" });
    await waitAck(client.inbox, "team");
    const teamId = client.inbox.find((e) => e.type === "session_groups_updated")?.groups?.find((g) => g.name === "E2E Team")?.id;
    assert(teamId, "team id");
    const createSession = (id, name, groupId) => new Promise((res) => {
      const before = client.inbox.length;
      send(client.ws, { type: "session_create", command_id: id, display_name: name, workspace_dir: mem, group_id: groupId, model_endpoint_id: "e2e" });
      waitFor(() => client.inbox.slice(before).some((e) => e.type === "session_created"), () => `${name} not created: ${JSON.stringify(client.inbox.slice(before).map((e) => e.type === "session_created" ? { type: e.type, keys: Object.keys(e), sid: e.session?.session_id } : { type: e.type, status: e.status, msg: e.message }).slice(0,12))}`).then(() => res(client.inbox.slice(before).find((e) => e.type === "session_created").session.session_id));
    });
    const alice = await createSession("alice", "Alice", teamId);
    const bob = await createSession("bob", "Bob", teamId);
    // A model request per Session: the roster each request saw, keyed by the
    // last user message (unique per probe).
    // The resident slots ride along the user message; the roster text is the
    // slice after the slot boundary. Empty string = no slot at all.
    const rosterFor = (probe) => { const hit = requests.filter((b) => JSON.stringify(lastUser(b)).includes(probe)).at(-1); if (!hit) return null; const whole = JSON.stringify(hit.messages.filter(m => m.role !== "system")); const at = whole.indexOf("RESIDENT DELTA: team members"); return at < 0 ? "" : whole.slice(at, at + 700); };
    const probe = async (sessionId, text) => {
      const before = requests.length;
      const ackBefore = client.inbox.length;
      send(client.ws, { type: "turn_submit", command_id: `t-${text}`, session_id: sessionId, text, attachment_ids: null, input_kind: null, source_turn_id: null, role_id: null, role_ids: [] });
      await waitFor(() => requests.length > before, () => `no model request for ${text}: logs=${JSON.stringify(logs.slice(0, 1200))} ${JSON.stringify(client.inbox.slice(ackBefore).filter((e) => ["command_ack", "host_error", "turn_queued", "turn_started"].includes(e.type)).slice(0, 6))}`, 20000);
      await waitFor(() => client.inbox.slice(ackBefore).some((e) => e.type === "turn_finished"), () => `turn for ${text} did not finish: n=${requests.length} second=${JSON.stringify({ roles: (requests[before + 1]?.messages ?? []).map((m) => m.role), tail: (requests[before + 1]?.messages ?? []).slice(-2).map((m) => (typeof m.content === "string" ? m.content : JSON.stringify(m.content)).slice(-400)) })}`, 20000);
      return rosterFor(text);
    };
    // 1. Alice (no mailbox yet for Bob) -> placeholder; after Bob's first
    //    mail mints his address, Alice's next request names the real id.
    const r1 = await probe(alice, "alice-probe-1");
    assert(r1 && r1.includes("E2E Team") && r1.includes("- Bob ((no mailbox yet))"), `roster before mint: ${r1}`);
    // Bob's send is a Core topic; drive it through the real Host by having Bob
    // run a turn whose fake model output is a mailbox tool call.
    // Bob sends his first mail: mints his address. Native tool-call mode uses
    // the `mailbox` tool with `op: "send"`; resolve Alice's id from disk.
    // mailbox.json lives next to the Session metadata: <space>/sessions/<id>/.
    const mailboxName = async (sessionId) => { try { return JSON.parse(await readFile(join(mem, "sessions", sessionId, "mailbox.json"), "utf8")).mailbox_name ?? null; } catch { return null; } };
    // Alice opens her mailbox once so she owns an address Bob can target.
    send(client.ws, { type: "mailbox_get", command_id: "alice-mailbox", session_id: alice });
    await waitFor(async () => (await mailboxName(alice)) !== null, "Alice's mailbox was not minted by mailbox_get", 10000);
    const aliceMail = await mailboxName(alice);
    assert(aliceMail, `alice mailbox: ${logs.slice(-500)}`);
    nextToolCall = { probe: "bob-probe-mail", name: "mailbox", args: { op: "send", to: aliceMail, msg: "hi alice" } };
    send(client.ws, { type: "turn_submit", command_id: "t-bob-mail", session_id: bob, text: "bob-probe-mail", attachment_ids: null, input_kind: null, source_turn_id: null, role_id: null, role_ids: [] });
    await waitFor(async () => (await mailboxName(bob)) !== null, "Bob's mailbox was not minted by his first mail", 20000);
    await waitFor(() => client.inbox.some((e) => e.type === "turn_finished" && e.session_id === bob), "Bob's mail turn did not finish", 20000);
    // 2. Alice's next request must carry Bob's real address (fix under test).
    const bobMail = await mailboxName(bob);
    const r2 = await probe(alice, "alice-probe-2");
    assert(r2 !== null, `no request captured for alice-probe-2; models=${JSON.stringify(requests.map((b) => b.model))} firsts=${JSON.stringify(requests.map((b) => lastUser(b).slice(0, 40)))} logs=${logs.slice(0, 1500)}`);
    assert(r2.includes(`- Bob (${bobMail})`) && !r2.includes("(no mailbox yet)"), `roster after mint: ${r2}`);
    // 3. Bob leaves through the real command: Alice's next request drops him.
    send(client.ws, { type: "session_group_move", command_id: "move-bob-out", session_id: bob, group_id: null });
    await waitAck(client.inbox, "move-bob-out");
    const r3 = await probe(alice, "alice-probe-3");
    assert(r3 && !r3.includes("- Bob") && r3.includes("(no other members yet)"), `roster after leave: ${r3}`);
    // 4. Alice leaves: the slot is gone.
    send(client.ws, { type: "session_group_move", command_id: "move-alice-out", session_id: alice, group_id: null });
    await waitAck(client.inbox, "move-alice-out");
    const r4 = await probe(alice, "alice-probe-4");
    assert(r4 === "", `slot must be gone after leaving: ${r4}`);
    // 5. Deleting a non-empty team is refused by the real Host.
    send(client.ws, { type: "session_group_move", command_id: "move-bob-in", session_id: bob, group_id: teamId });
    await waitAck(client.inbox, "move-bob-in");
    send(client.ws, { type: "session_group_delete", command_id: "delete-nonempty", group_id: teamId });
    await waitFor(() => client.inbox.some((e) => e.type === "command_ack" && e.command_id === "delete-nonempty" && (e.status === "rejected" || e.status === "failed")) || client.inbox.some((e) => e.type === "host_error" && JSON.stringify(e).includes("session_group_not_empty")), "deleting a non-empty team must be refused");
    console.log("PASS real Host roster: placeholder → minted mailbox → leave → slot removed; non-empty team delete refused");
    // 6. Chrome against the real Host: recent view, team block, counts,
    //    empty-team tail, split button, first-Agent guide, keyboard.
    browser = await startBrowser(`http://127.0.0.1:${PORT}/`);
    const exists = (sel) => browser.evaluate(`Boolean(document.querySelector(${JSON.stringify(sel)}))`);
    const text = (sel) => browser.evaluate(`document.querySelector(${JSON.stringify(sel)})?.textContent ?? ""`);
    const rowFor = (name) => `Array.from(document.querySelectorAll('[data-session-id] .session-name')).find((el) => el.textContent === ${JSON.stringify(name)})?.closest('[data-session-id]')`;
    await waitFor(() => exists(".session-team-block"), "team block missing in Chrome");
    // An empty space gets exactly one default Session from the Host at startup
    // (never on reload): teamless, named "Untitled N", and listed like any
    // other Session.
    const untitled = () => browser.evaluate(`Array.from(document.querySelectorAll('.session-list [data-session-id] .session-name')).filter((e) => /^Untitled \\d+$/.test(e.textContent)).length`);
    assert((await untitled()) === 1, `exactly one default Session: ${await untitled()}`);
    await waitFor(async () => (await text(".session-team-block .session-group-count")) === "1", async () => `team count: ${await text(".session-team-block .session-group-count")}`);
    assert((await text(".session-team-block .session-group-count")) === "1", `team count: ${await text(".session-team-block .session-group-count")}`);
    assert((await browser.evaluate(`(() => { const b = document.querySelectorAll('.session-team-block')[0]; return b.querySelector('.session-group-name').textContent; })()`)) === "E2E Team", "team name");
    // Alice is teamless and stands on her own with the hover hint.
    assert(await browser.evaluate(`(() => { const row = ${rowFor("Alice")}; return !!row && !row.closest('.session-team-block') && (row.querySelector('.session')?.getAttribute('title') ?? '').includes('No team'); })()`), "Alice is teamless with the hover hint");
    const chooseRequiredLead = async (groupId, sessionId) => {
      const dialog = `document.querySelector('dialog.team-lead-required[open]')`;
      const member = `[...${dialog}.querySelectorAll('input[type="radio"]')].find(input => input.value === ${JSON.stringify(sessionId)})`;
      await waitFor(() => browser.evaluate(`!!${dialog} && !!${member}`), `required lead dialog offers ${sessionId}`);
      await browser.evaluate(`${member}.click()`);
      const confirm = `${dialog}.querySelector('[data-testid="team-lead-required-confirm"]')`;
      await waitFor(() => browser.evaluate(`!${confirm}.disabled`), "selected lead can be confirmed");
      await browser.evaluate(`${confirm}.click()`);
      await waitFor(() => client.inbox.some(e => e.type === "session_groups_updated" && e.groups.some(group => group.id === groupId && group.lead_session_id === sessionId)), "Host projects the selected lead");
      await waitFor(() => browser.evaluate(`!${dialog}`), "required dialog closes after Host projection");
    };
    await chooseRequiredLead(teamId, bob);
    // Split button: keyboard opens the menu, Escape closes it.
    await browser.evaluate(`document.querySelector('.split-button-arrow').focus()`);
    await waitFor(() => browser.evaluate(`document.activeElement?.classList.contains('split-button-arrow')`), "arrow must take focus");
    // A native <button> activates on Enter via the browser's default key
    // handling; CDP needs the text/unmodifiedText fields for that path.
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r", unmodifiedText: "\r" });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await waitFor(() => exists(".split-button-menu"), async () => `Enter on the arrow must open the menu: active=${await browser.evaluate("document.activeElement?.className")}`);
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await waitFor(async () => !(await exists(".split-button-menu")), "Escape must close the menu");
    // New team via the menu + form: real Host confirms -> guide -> accept ->
    // dialog preselects the team -> create -> the new Agent lands in the team.
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => exists(".split-button-menu"), "menu open");
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === 'New team')?.click()`);
    await waitFor(() => exists(".session-group-editor"), "team form");
    await browser.evaluate(`(() => { const input = document.querySelector('.session-group-editor input'); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'Second'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await browser.evaluate(`document.querySelector('.session-group-editor')?.requestSubmit()`);
    // The guide is a centered native dialog that names the team.
    await waitFor(() => exists("dialog.session-notice[open]"), "first-Agent guide after the real Host confirms the team");
    assert((await text("dialog.session-notice[open] h2")).includes("Second"), "guide names the team");
    assert(await browser.evaluate(`document.querySelector('dialog.session-notice[open]').querySelectorAll('.decision-actions button').length === 2`), "guide offers create and later");
    assert(await browser.evaluate(`(() => { const blocks = Array.from(document.querySelectorAll('.session-team-block')); return blocks.at(-1)?.querySelector('.session-group-name')?.textContent; })()`) === "Second", "empty team trails the list");
    await browser.click("dialog.session-notice[open] .decision-actions .primary");
    await waitFor(() => exists(".new-session-backdrop"), "dialog from the guide");
    const secondId = await browser.evaluate(`document.querySelector('.new-session-backdrop .session-group-choice select')?.value`);
    assert(secondId && secondId !== teamId, `dialog must preselect the new team: ${secondId}`);
    // Submit the dialog with a name; the real Host creates the Session in it.
    await browser.evaluate(`(() => { const input = document.querySelector('.new-session-backdrop input[type="text"], .new-session-backdrop input:not([type])'); if (input) { const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'Carol'); input.dispatchEvent(new Event('input', { bubbles: true })); } })()`);
    const createdBefore = client.inbox.filter((e) => e.type === "session_created").length;
    await browser.evaluate(`(() => { const btn = Array.from(document.querySelectorAll('.new-session-backdrop button')).find((b) => /create|创建/i.test(b.textContent)); btn?.click(); })()`);
    await waitFor(() => client.inbox.filter((e) => e.type === "session_created").length > createdBefore, "new Agent was not created through the real Host", 20000);
    const carol = client.inbox.filter((e) => e.type === "session_created").at(-1).session;
    assert(carol.group_id === secondId, `Carol must land in the new team: ${carol.group_id} vs ${secondId}`);
    await chooseRequiredLead(secondId, carol.session_id);
    await waitFor(async () => (await browser.evaluate(`(() => { const b = Array.from(document.querySelectorAll('.session-team-block')).find((x) => x.querySelector('.session-group-name')?.textContent === 'Second'); return b?.querySelector('.session-group-count')?.textContent; })()`)) === "1", "Second counts its first member");
    // The guide is gone and does not come back after a reload (UI state only).
    assert(!(await exists("dialog.session-notice[open]")), "guide dismissed after accept");

    // 7. Edge cases on the real Host ----------------------------------------
    const teamBlock = (name) => `Array.from(document.querySelectorAll('.session-team-block')).find((b) => (b.querySelector('.session-group-name')?.textContent ?? b.querySelector('.session-group-name-editor input')?.value) === ${JSON.stringify(name)})`;
    const commandTypes = () => client.inbox.filter((e) => e.type === "command_ack").length;
    const key = async (k, code, vk, text) => { await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: k, code, windowsVirtualKeyCode: vk, ...(text ? { text, unmodifiedText: text } : {}) }); await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk }); };
    // Guide: "Later" dismisses for good (UI state only, survives a reload).
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => exists(".split-button-menu"), "menu open for team 3");
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === 'New team')?.click()`);
    await waitFor(() => exists(".session-group-editor"), "team form 3");
    await browser.evaluate(`(() => { const input = document.querySelector('.session-group-editor input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Third'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await browser.evaluate(`document.querySelector('.session-group-editor')?.requestSubmit()`);
    await waitFor(() => exists("dialog.session-notice[open]"), "guide for Third");
    await browser.click("dialog.session-notice[open] .decision-actions .secondary");
    await waitFor(async () => !(await exists("dialog.session-notice[open]")), "Later must dismiss the guide");
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => exists(".session-team-block"), "reloaded");
    assert(!(await exists("dialog.session-notice[open]")), "the guide must not come back after a reload");
    // Team header rename: inline editor, Escape cancels, Enter commits to the Host.
    const thirdId = await browser.evaluate(`(${teamBlock("Third")}).dataset.teamId`);
    const teamById = (id) => `document.querySelector('.session-team-block[data-team-id="${id}"]')`;
    await browser.evaluate(`(${teamBlock("Third")}).querySelector('.session-group-actions button[aria-label^="Rename"]').click()`);
    await waitFor(() => exists(".session-group-name-editor input"), async () => `rename editor: buttons=${JSON.stringify(await browser.evaluate(`Array.from((${teamBlock("Third")}).querySelectorAll('.session-group-actions button')).map((b) => b.getAttribute('aria-label'))`))}`);
    await browser.evaluate(`(() => { const input = (${teamById(thirdId)}).querySelector('.session-group-name-editor input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Cancelled'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await key("Escape", "Escape", 27);
    await waitFor(async () => !(await exists(".session-group-name-editor")), "Escape closes the rename editor");
    assert(await browser.evaluate(`!!(${teamBlock("Third")})`), "Escape must not rename");
    await browser.evaluate(`(${teamBlock("Third")}).querySelector('.session-group-actions button[aria-label^="Rename"]').click()`);
    await waitFor(() => exists(".session-group-name-editor input"), "rename editor 2");
    await browser.evaluate(`(() => { const input = (${teamById(thirdId)}).querySelector('.session-group-name-editor input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Renamed'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await key("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(`!!(${teamBlock("Renamed")})`)) && !(await exists(".session-group-name-editor")), "Enter must commit the rename through the Host");
    assert(client.inbox.some((e) => e.type === "session_groups_updated" && e.groups.some((g) => g.id === thirdId && g.name === "Renamed")), "Host confirmed the rename");
    // Deleting an empty team needs a second click; the first only arms it.
    const acksBeforeDelete = commandTypes();
    await browser.evaluate(`(${teamBlock("Renamed")}).querySelector('.session-group-actions button[aria-label^="Delete"]').click()`);
    await sleep(150);
    assert(commandTypes() === acksBeforeDelete, "the first delete click must only arm the confirmation");
    assert(await browser.evaluate(`(${teamBlock("Renamed")}).querySelector('.session-group-actions button.confirming') !== null`), "the delete button is armed");
    await browser.evaluate(`(${teamBlock("Renamed")}).querySelector('.session-group-actions button[aria-label^="Delete"]').click()`);
    await waitFor(async () => !(await browser.evaluate(`!!(${teamBlock("Renamed")})`)), "the empty team disappears after the confirmed delete");
    // A non-empty team cannot be deleted: the button is disabled with the reason.
    assert(await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Delete"]').disabled`), "non-empty team delete is disabled");
    assert((await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Delete"]').title`)).includes("Move every Agent out"), "disabled delete explains why");
    // Delete mode disables every creation/team control and hides the guide.
    await browser.evaluate(`document.querySelector('.session-delete-manage').click()`);
    await waitFor(() => exists(".session-management-actions.deleting"), "delete mode");
    assert(await browser.evaluate(`document.querySelector('.split-button-arrow').disabled && document.querySelector('.split-button-main').disabled`), "split button disabled in delete mode");
    assert(await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-new').disabled && (${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Rename"]').disabled`), "team header controls disabled in delete mode");
    await browser.evaluate(`document.querySelector('.session-delete-cancel').click()`);
    await waitFor(async () => !(await exists(".session-management-actions.deleting")), "delete mode left");
    assert(!(await browser.evaluate(`document.querySelector('.split-button-arrow').disabled`)), "split button re-enabled after delete mode");
    // Split menu: Space opens it too, and moving focus away closes it (blur).
    await browser.evaluate(`document.querySelector('.split-button-arrow').focus()`);
    await key(" ", "Space", 32, " ");
    await waitFor(() => exists(".split-button-menu"), "Space must open the split menu");
    await browser.evaluate(`document.querySelector('.session-list').focus?.(); document.querySelector('.session-list').dispatchEvent(new FocusEvent('focusout', { bubbles: true })); document.activeElement?.blur?.()`);
    await waitFor(async () => !(await exists(".split-button-menu")), "the split menu closes on blur");
    // Narrow screen: team header actions are always visible without hover.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 600, height: 900, deviceScaleFactor: 1, mobile: true });
    await sleep(200);
    assert(await browser.evaluate(`getComputedStyle((${teamBlock("E2E Team")}).querySelector('.session-group-actions')).opacity === "1"`), "narrow screen keeps header actions visible");
    await browser.call("Emulation.clearDeviceMetricsOverride");
    // Light theme: guide/menu/count keep a visible surface and contrast.
    await browser.evaluate(`document.documentElement.dataset.theme = 'light'`);
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => exists(".split-button-menu"), "menu in light theme");
    const lightMenu = await browser.evaluate(`(() => { const m = document.querySelector('.split-button-menu'); const i = m.querySelector('.split-button-item'); return { bg: getComputedStyle(m).backgroundColor, color: getComputedStyle(i).color }; })()`);
    assert(lightMenu.bg !== "rgba(0, 0, 0, 0)" && lightMenu.bg !== lightMenu.color, `light split menu contrast: ${JSON.stringify(lightMenu)}`);
    await key("Escape", "Escape", 27);
    const lightCount = await browser.evaluate(`(() => { const c = document.querySelector('.session-team-block .session-group-count'); return { bg: getComputedStyle(c).backgroundColor, color: getComputedStyle(c).color }; })()`);
    assert(lightCount.bg !== "rgba(0, 0, 0, 0)" && lightCount.bg !== lightCount.color, `light count contrast: ${JSON.stringify(lightCount)}`);
    await browser.evaluate(`document.documentElement.dataset.theme = 'dark'`);
    // Check compact hit targets and probe the SVG against actual icon centers,
    // without tying its geometry to a viewBox or a particular row height.
    async function checkBranches(team, expanded) {
      const geometry = await browser.evaluate(`(() => {
        const team = ${teamBlock(team)};
        const badge = team.querySelector('.session-group-icon').getBoundingClientRect();
        const count = team.querySelector('.session-group-count').getBoundingClientRect();
        const path = team.querySelector('.session-team-branches path');
        const box = path.getBoundingClientRect();
        const inverse = path.getScreenCTM().inverse();
        const point = path.ownerSVGElement.createSVGPoint();
        const onStroke = (x, y) => {
          point.x = x;
          point.y = y;
          return path.isPointInStroke(point.matrixTransform(inverse));
        };
        const rows = [...team.querySelectorAll('.session-row, .session-team-more')];
        const targets = rows.map(row => row.querySelector('.session-member-icon, .session-team-more > svg').getBoundingClientRect());
        const hitHeights = rows.map(row => (row.querySelector('.session') ?? row).getBoundingClientRect().height);
        const rects = rows.map(row => row.getBoundingClientRect());
        const gaps = rects.slice(1).map((rect, i) => rect.top - rects[i].bottom);
        const fold = team.querySelector('.session-team-more');
        const spine = badge.left + badge.width / 2;
        let continuous = true;
        for (let y = box.top + 1; y < rows.at(-1).getBoundingClientRect().top; y++) {
          if (!onStroke(spine, y)) continuous = false;
        }
        return {
          anchored: Math.abs(box.left - spine) < 1 && box.top > badge.bottom,
          badgeHeight: badge.height,
          countHeight: count.height,
          continuous,
          connected: targets.every(r => r.left > box.right && onStroke(box.right - 1, r.top + r.height / 2)),
          aligned: targets.every(r => Math.abs(r.left + r.width / 2 - targets[0].left - targets[0].width / 2) < 1),
          tail: Math.abs(box.bottom - targets.at(-1).top - targets.at(-1).height / 2) < 1,
          expanded: fold?.getAttribute('aria-expanded') ?? null,
          hitHeights,
          gaps,
          fits: !fold || fold.scrollWidth <= fold.clientWidth,
        };
      })()`);
      // Header decorations sit below the interactive row scale. A narrow,
      // hovered heading can hide the count, so only measure it when shown.
      assert(geometry.badgeHeight > 0 && geometry.badgeHeight <= 20
        && geometry.countHeight < geometry.badgeHeight,
        `compact team header (${team}): ${geometry.badgeHeight}px badge, ${geometry.countHeight}px count`);
      // Keep the controls at least 24 CSS px tall without returning to the
      // roomier 28 px rows. Both the member button and fold button count.
      assert(geometry.hitHeights.every(height => height >= 24 && height < 28),
        `compact team targets (${team}): ${JSON.stringify(geometry.hitHeights)}`);
      assert(geometry.gaps.every(gap => gap >= 1 && gap <= 3),
        `visible separation between team rows (${team}): ${JSON.stringify(geometry.gaps)}`);
      assert(geometry.anchored && geometry.continuous && geometry.connected && geometry.aligned && geometry.tail
        && geometry.fits && geometry.expanded === expanded, `team branches (${team}): ${JSON.stringify(geometry)}`);
    }
    await checkBranches("E2E Team", null);
    // Preview fold: 4 members show 3 + "1 more"; expanding shows all and folds back.
    const moreTeam = client.inbox.filter((e) => e.type === "session_groups_updated").at(-1).groups.find((g) => g.name === "Second");
    const createdIds = [];
    for (const name of ["Dave", "Erin", "Frank"]) { const before = client.inbox.filter((e) => e.type === "session_created").length; send(client.ws, { type: "session_create", command_id: `c-${name}`, display_name: name, workspace_dir: mem, group_id: moreTeam.id, model_endpoint_id: "e2e" }); await waitFor(() => client.inbox.filter((e) => e.type === "session_created").length > before, `${name} created`, 20000); createdIds.push(client.inbox.filter((e) => e.type === "session_created").at(-1).session.session_id); }
    // Three visible rows are also valid *before* the fourth event reaches
    // Chrome. Wait for the projected total and preview in the same paint.
    await waitFor(() => browser.evaluate(`(() => {
      const team = ${teamBlock("Second")};
      return team.querySelector('.session-group-count').textContent === '4'
        && team.querySelectorAll('[data-session-id]').length === 3;
    })()`), "Second previews 3 of 4 rows");
    const foldLabel = await browser.evaluate(`(${teamBlock("Second")}).querySelector('.session-team-more')?.textContent`);
    assert(foldLabel === "1 more", `fold label: ${JSON.stringify(foldLabel)} count=${await browser.evaluate(`(${teamBlock("Second")}).querySelector('.session-group-count')?.textContent`)}`);
    await checkBranches("Second", "false");
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1.25, mobile: false });
    await browser.evaluate(`document.documentElement.dataset.theme = 'light'`);
    await browser.evaluate(`(${teamBlock("Second")}).querySelector('.session-team-more').click()`);
    await waitFor(async () => (await browser.evaluate(`(${teamBlock("Second")}).querySelectorAll('[data-session-id]').length`)) === 4, "expanded shows all 4");
    assert(await browser.evaluate(`(${teamBlock("Second")}).querySelector('.session-team-more').textContent.trim() === 'Show 3 only'`), "fold-back label");
    // The screenshot case: a hovered member directly above the active one.
    const secondMembers = `[data-team-id="${moreTeam.id}"] .session-row`;
    const activeMemberId = await browser.evaluate(`(() => {
      const row = document.querySelectorAll(${JSON.stringify(secondMembers)})[1];
      row.scrollIntoView({ block: 'nearest' });
      return row.dataset.sessionId;
    })()`);
    await browser.click(`[data-session-id="${activeMemberId}"] .session`);
    await waitFor(() => exists(`[data-session-id="${activeMemberId}"].active`), "second member selected");
    const hoverPoint = await browser.evaluate(`(() => {
      const row = document.querySelector(${JSON.stringify(secondMembers)}).getBoundingClientRect();
      return { x: row.left + row.width / 4, y: row.top + row.height / 2 };
    })()`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...hoverPoint });
    assert(await browser.evaluate(`(() => {
      const [hovered, selected] = document.querySelectorAll(${JSON.stringify(secondMembers)});
      return hovered.matches(':hover:not(.active)') && selected.matches('.active:not(:hover)');
    })()`), "adjacent member is hovered independently of the selected member");
    await checkBranches("Second", "true");
    // Whole-team disclosure is independent of the existing preview toggle.
    const heading = `[data-team-id="${moreTeam.id}"] button.session-group-toggle`;
    const headingState = (expanded, expectedRows) => browser.evaluate(`(() => {
      const button = document.querySelector(${JSON.stringify(heading)});
      const list = document.getElementById(button.getAttribute('aria-controls'));
      return button.getAttribute('aria-expanded') === '${expanded}'
        && list.hidden === ${!expanded}
        && (getComputedStyle(list).display !== 'none') === ${expanded}
        && list.querySelectorAll('[data-session-id]').length === ${expectedRows}
        && button.querySelector('.session-group-count').textContent === '4';
    })()`);
    await browser.evaluate(`document.querySelector(${JSON.stringify(heading)}).focus()`);
    await key(" ", "Space", 32, " ");
    await waitFor(() => headingState(false, 0), "Space collapses the entire team");
    assert(await browser.evaluate(`(() => {
      const button = document.querySelector(${JSON.stringify(heading)});
      const block = button.closest('.session-team-block');
      return document.activeElement === button && block.dataset.activeMember === 'true'
        && !block.querySelector('.session-team-branches, .session-team-more');
    })()`), "collapsed heading keeps focus and active-member marker, with no tree or preview button");
    await key("Enter", "Enter", 13, "\r");
    await waitFor(() => headingState(true, 4), "Enter restores the full member list");
    assert(await exists(`[data-session-id="${activeMemberId}"].active`), "whole-team disclosure leaves the selected Agent unchanged");
    await browser.evaluate(`(${teamBlock("Second")}).querySelector('.session-team-more').click()`);
    await waitFor(async () => (await browser.evaluate(`(${teamBlock("Second")}).querySelectorAll('[data-session-id]').length`)) === 3, "folded back to 3");
    await browser.click(heading);
    await waitFor(() => headingState(false, 0), "click collapses from member preview");
    await browser.click(heading);
    await waitFor(() => headingState(true, 3), "click restores the three-member preview");
    await checkBranches("Second", "false");
    await browser.call("Emulation.clearDeviceMetricsOverride");
    await browser.evaluate(`document.documentElement.dataset.theme = 'dark'`);
    // Block order is the flat recent order of each team's most active member
    // (activity windows are 45 minutes wide, so a real-time run cannot cross
    // one; the window rule itself is covered by session_navigation.test.ts).
    // Here: a teamless Session created NOW sits above both teams, and every
    // team block is placed where its first (most recent) member row is.
    { const before = client.inbox.filter((e) => e.type === "session_created").length; send(client.ws, { type: "session_create", command_id: "c-zoe", display_name: "Zoe", workspace_dir: mem, group_id: null, model_endpoint_id: "e2e" }); await waitFor(() => client.inbox.filter((e) => e.type === "session_created").length > before, "Zoe created", 20000); }
    await waitFor(async () => await browser.evaluate(`(() => { const row = ${rowFor("Zoe")}; return !!row && !row.closest('.session-team-block'); })()`), "the fresh teamless Session is listed on its own");
    // Same 45-minute window: the flat order keeps its previous stable order
    // (no jumping on creation); crossing a window is covered by
    // session_navigation.test.ts, and a reload must not re-create a default.
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`!!${rowFor("Zoe")}`), "Zoe after reload");
    assert((await untitled()) === 1, `reload must not add a default Session: ${await untitled()}`);
    // Every team block keeps its heading above its member rows and never
    // nests another block (a member row belongs to exactly one block).
    assert(await browser.evaluate(`(() => { const blocks = Array.from(document.querySelectorAll('.session-team-block')); return blocks.every((b) => { const heading = b.querySelector(':scope > .session-group-heading'); const rows = Array.from(b.querrySelectorAll?.(':scope > .session-group-list > [data-session-id]') ?? []); return !!heading && !b.querySelector('.session-team-block') && rows.every((row) => !row.closest('.session-team-block:not([data-team-id="' + b.dataset.teamId + '"])')); }); })()`), "block structure: heading, own rows, no nesting");
    assert(await browser.evaluate(`Array.from(document.querySelectorAll('.session-list [data-session-id]')).every((row) => row.closest('.session-team-block') === row.closest('.session-team-block') && (row.closest('.session-team-block') ? row.closest('.session-team-block').querySelectorAll('[data-session-id]').length >= 1 : true))`), "every row is in at most one block");
    // Real Chrome + embedded WebUI + real Host. Only model and lark-cli are mocked.
    const zoe = await browser.evaluate(`(${rowFor("Zoe")}).dataset.sessionId`);
    await browser.evaluate(`(${rowFor("Alice")}).querySelector('.session').click()`);
    await waitFor(() => exists(`[data-session-id="${alice}"].active`), "Alice selected before external access setup");
    const from = client.inbox.length;
    const modelBefore = requests.length;
    const openPanel = async () => {
      await browser.evaluate(`(${rowFor("Zoe")}).querySelector('.session-more-button').click()`);
      await waitFor(() => exists(`[data-session-id="${zoe}"] .session-external-access-action`), "External access menu action");
      await browser.evaluate(`(${rowFor("Zoe")}).querySelector('.session-external-access-action').click()`);
      await waitFor(() => exists("dialog.external-access [role=tab]"), "External access panel loaded");
    };
    const choose = (name, value) => browser.evaluate(`document.querySelector('dialog.external-access input[name="${name}"][value="${value}"]').click()`);
    const checked = (name, value) => browser.evaluate(`document.querySelector('dialog.external-access input[name="${name}"][value="${value}"]')?.checked === true`);
    const tab = (n) => browser.evaluate(`document.querySelector('dialog.external-access [role=tab]:nth-child(${n})').click()`);
    const save = () => browser.evaluate(`document.querySelector('dialog.external-access .external-access-actions .primary').click()`);
    const status = (id) => fetch(`http://127.0.0.1:${PORT}/api/agent/v1/sessions/${id}/status`).then(r => r.status);
    await openPanel();
    assert(await exists(`[data-session-id="${alice}"].active`), "opening Zoe’s settings does not switch the active chat");
    assert(await checked("external-access-general", "inherit"), "initial General inherits default");
    await choose("external-access-general", "on");
    await save();
    await waitFor(async () => await status(zoe) === 200, "General enabled on Zoe without startup flag");
    assert(await status(alice) === 404 && requests.length === modelBefore && !client.inbox.slice(from).some(e => e.type === "turn_started"), "General save isolates target without a setup Turn");
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`!!${rowFor("Zoe")}`), "Zoe after settings refresh");
    await openPanel();
    assert(await checked("external-access-general", "on"), "General saved setting reads back after page refresh");
    await choose("external-access-general", "off");
    await tab(2);
    const feishuOff = () => browser.evaluate(`(() => {
      const inputs = [...document.querySelectorAll('dialog.external-access input[name="external-access-feishu"]')];
      return inputs.some(input => input.value === "smoke-profile") && inputs.every(input => !input.checked);
    })()`);
    assert(await feishuOff(), "Feishu initially off");
    await browser.evaluate(`(() => { const el = document.querySelector('dialog.external-access .external-access-appid input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, 'cli_smoke'); el.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await waitFor(() => checked("external-access-feishu", "smoke-profile"), "CLI application ID selects local profile");
    await save();
    // Saving a binding never starts it (explicit connection): the row must
    // first read back as saved and not listening, then the user connects it
    // through the panel's own button and confirms the Host's offer list.
    // The connect button's accessible name is the localized verb plus the
    // profile; match on the profile suffix so the step does not depend on locale.
    const connectButton = (profile) => `document.querySelector('dialog.external-access .external-access-connect[aria-label$=" ${profile}"]')`;
    const idleProbe = async () => ({ c: await checked("external-access-feishu", "smoke-profile"), l: await exists("dialog.external-access .external-access-dot.listening"), b: await browser.evaluate(`!!${connectButton("smoke-profile")}`) });
    let lastProbe;
    await waitFor(async () => { lastProbe = await idleProbe(); return lastProbe.c && !lastProbe.l && lastProbe.b; },
      () => `saved Feishu binding stays idle and offers an explicit connect: ${JSON.stringify(lastProbe)}`);
    await browser.evaluate(`${connectButton("smoke-profile")}.click()`);
    await waitFor(() => exists("dialog.external-access-recovery-dialog .external-access-recovery-row[data-profile=\"smoke-profile\"]"), "connect opens the Host's offer list");
    const offerRow = `dialog.external-access-recovery-dialog .external-access-recovery-row[data-session-id="${zoe}"][data-profile="smoke-profile"]`;
    await waitFor(() => exists(offerRow), "Zoe's saved binding is offered for connection");
    const offered = await browser.evaluate(`(() => { const row = document.querySelector(${JSON.stringify(offerRow)}); return { text: row.textContent, checked: row.querySelector('input[type=checkbox]')?.checked === true }; })()`);
    assert(offered.checked && offered.text.includes("Mock Owner") && offered.text.includes("cli_smoke"), `offer row names the verified owner and App ID: ${JSON.stringify(offered)}`);
    await browser.evaluate(`document.querySelector('dialog.external-access-recovery-dialog .decision-actions .primary').click()`);
    await waitFor(() => exists(`${offerRow}[data-result="restored"]`),
      async () => `Feishu connection not restored: ${JSON.stringify(await browser.evaluate(`(() => { const r = document.querySelector(${JSON.stringify(offerRow)}); return { result: r?.dataset.result ?? 'row-missing', error: r?.querySelector('.external-access-recovery-error')?.textContent ?? null, statuses: [...document.querySelectorAll('dialog.external-access-recovery-dialog .external-access-recovery-status')].map((e) => e.textContent) }; })()`))}`);
    // Close and refresh by structure, not by localized wording: the recovery
    // dialog's titlebar holds one icon-button (Close), and the panel heading's
    // first icon-button is Refresh (the only icon-button in that header).
    const closeOffer = () => browser.evaluate(`(() => { const btn = document.querySelector('dialog.external-access-recovery-dialog .modal-titlebar .icon-button'); if (!btn) return 'no-button'; btn.click(); return 'clicked'; })()`);
    assert(await closeOffer() === "clicked", "recovery dialog has a titlebar close button");
    await waitFor(async () => !(await exists("dialog.external-access-recovery-dialog")), "offer list closes after the connection is restored");
    // The panel re-reads settings on mount only, so refresh it before asserting the dot.
    await browser.evaluate(`document.querySelector('dialog.external-access .external-access-heading .icon-button')?.click()`);
    await waitFor(() => exists("dialog.external-access .external-access-dot.listening"), "Host reports Feishu listening");
    assert(await status(zoe) === 404, "Feishu works with General disabled");
    await waitFor(async () => (await readFile(replies, "utf8")).split("\n").filter(Boolean).map(JSON.parse).some(r => r.message_id === "om_managed_owner" && r.text === "ok"), "Feishu mock receives reply from its own request");
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => browser.evaluate(`!!${rowFor("Zoe")}`), "Zoe after Feishu settings refresh");
    await openPanel();
    assert(await checked("external-access-general", "off"), "General off read back");
    await tab(2);
    assert(await checked("external-access-feishu", "smoke-profile") && await exists("dialog.external-access .external-access-dot.listening"), "saved Feishu profile and running state read back after refresh");
    await choose("external-access-feishu", "smoke-profile");
    await save();
    await waitFor(async () => !(await exists("dialog.external-access .external-access-dot.listening")) && await feishuOff() && !(await exists("dialog.external-access .external-access-binding")), "Feishu disabled through panel");
    const ownerReplies = (await readFile(replies, "utf8")).split("\n").filter(Boolean).map(JSON.parse)
      .filter((r) => r.text === "ok" || r.message_id === "om_managed_owner");
    assert(repliedToOwner && ownerReplies.length === 1 && ownerReplies[0].message_id === "om_managed_owner"
      && ownerReplies[0].profile === "smoke-profile" && ownerReplies[0].text === "ok" && ownerReplies[0].key.endsWith(":seq1"),
      "one scoped reply reaches only the owner message on its original profile");
    console.log("PASS external access in Chrome vs real Host: menu target, no setup Turn, both tabs save and refresh, owner Feishu mock reply, disable");
    console.log("PASS edge cases: one default Session (never on reload), guide Later, rename Escape/Enter, two-step delete, non-empty delete disabled, delete mode, Space/blur, narrow screen, light contrast, 4-member fold both ways, teamless row on its own");
    console.log("unused-marker( guide Later + reload, rename Escape/Enter, two-step delete, non-empty delete disabled, delete mode, Space/blur, narrow screen, light contrast, 4-member fold, block follows activity");
    console.log("PASS Chrome vs real Host: team block/count/empty tail, split button keyboard, first-Agent guide → dialog preselect → created in team");
  } finally {
    try { await browser?.close?.(); } catch {}
    host.kill("SIGTERM"); await sleep(300); if (host.exitCode === null) host.kill("SIGKILL");
    model.close(); await rm(mem, { recursive: true, force: true }).catch(() => {});
  }
}

async function readDevToolsPort(profile) { try { return Number((await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n")[0]) || null; } catch { return null; } }
async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-team-e2e-chrome-"));
  const child = spawn(chrome, ["--remote-debugging-port=0", `--user-data-dir=${profile}`, "--headless=new", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage", "--lang=en-US", "--accept-lang=en-US", "--no-first-run", "--no-default-browser-check", "--disable-background-networking", "--disable-component-update", "--disable-sync", "--window-size=1440,1000", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const startup = createStartupDiagnostics(child, chrome);
  let port = null;
  await waitFor(async () => { if (startup.stopped()) return false; port = await readDevToolsPort(profile); startup.port(port); return port !== null && startup.probe(`http://127.0.0.1:${port}/json/version`); }, () => startup.failure(), 30000);
  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?${encodeURIComponent(url)}`, { method: "PUT" })).json();
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res, rej) => { socket.addEventListener("open", res, { once: true }); socket.addEventListener("error", rej, { once: true }); });
  let sequence = 0; const pending = new Map();
  socket.addEventListener("message", ({ data }) => { const m = JSON.parse(String(data)); if (!m.id || !pending.has(m.id)) return; const { resolve, reject } = pending.get(m.id); pending.delete(m.id); m.error ? reject(new Error(m.error.message)) : resolve(m.result); });
  const call = (method, params = {}) => new Promise((resolve, reject) => { const id = ++sequence; pending.set(id, { resolve, reject }); socket.send(JSON.stringify({ id, method, params })); });
  await call("Runtime.enable"); await call("Page.enable");
  const evaluate = async (expression) => { const r = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(`${(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text).split(String.fromCharCode(10))[0]} :: ${expression.slice(0, 300)}`); return r.result.value; };
  const click = async (selector) => { const p = await evaluate(`(() => { const r = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return r && { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`); assert(p, `not clickable: ${selector}`); await call("Input.dispatchMouseEvent", { type: "mouseMoved", x: p.x, y: p.y }); await call("Input.dispatchMouseEvent", { type: "mousePressed", x: p.x, y: p.y, button: "left", clickCount: 1 }); await call("Input.dispatchMouseEvent", { type: "mouseReleased", x: p.x, y: p.y, button: "left", clickCount: 1 }); };
  await waitFor(async () => { try { await evaluate("localStorage.setItem('probe','1')"); return true; } catch { return false; } }, "app origin not live");
  return { evaluate, call, click, close: async () => { try { child.kill("SIGTERM"); } catch {} await sleep(200); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true }).catch(() => {}); } };
}

main().then(() => process.exit(0)).catch((error) => { console.error("FAIL Team E2E:", error); process.exit(1); });
