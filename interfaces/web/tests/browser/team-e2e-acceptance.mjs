// Team end-to-end acceptance: the real `timem` binary (embedded dist) + a
// local fake model that records every request body, driven through the real
// WebSocket protocol and a real Chrome. Verifies (team v2) that one
// `session_group_create` builds the team with its admin and that every model
// request carries the current `RESIDENT DELTA: team members` roster (a
// teammate's mailbox minted after the last membership event, dropped when the
// member is archived, absent for a teamless Agent); in Chrome the recent view
// with team blocks, the split button and the real creation dialog (the typed
// result names the admin the client enters; no first-Agent guide, no team
// picker, no lead choice), a cancelled creation, header rename Escape/Enter,
// delete mode, keyboard, narrow screen, light theme, the 4-member preview fold
// and connector geometry, and external access settings that hit the target
// Agent without starting a Turn.
import { createStartupDiagnostics, hostRestored } from "./browser-startup.mjs";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { chmod, copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const chromeCandidates = [process.env.CHROME_BIN, "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"].filter(Boolean);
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
  const failStart = join(mem, "fail-first-start");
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
    env: { PATH: `${mockBin}:${process.env.PATH}`, LARK_MOCK_REPLIES: replies, LARK_MOCK_CONSUMER_FAIL_FILE: failStart, HOME: mem, USERPROFILE: mem, TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "team-e2e", TIMEM_WORK_INSTRUCTIONS: "off", TIMEM_MAILBOX_RECEIPT_WAIT_MS: "0" },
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
    // Team through the real protocol (v2): one `session_group_create` builds
    // the team with its admin and the requested members, named by the Host.
    // One Worker is requested, so the roster is 管理员-1 (the admin, "Alice"
    // below) and Worker-1 ("Bob"); the probes address them by Session id.
    send(client.ws, { type: "session_group_create", command_id: "team", name: "E2E Team", members: { worker: 1 } });
    await waitFor(() => client.inbox.some((e) => e.type === "session_group_created" && e.request_id === "team"), async () => `creation result missing: ${JSON.stringify(client.inbox.filter((e) => /group|ack/.test(e.type)).slice(0, 8).map((e) => ({ type: e.type, status: e.status, error: e.error })))}`);
    const createdResult = client.inbox.find((e) => e.type === "session_group_created" && e.request_id === "team");
    const teamId = createdResult.group_id;
    assert(teamId, "team id");
    const roster = () => client.inbox.filter((e) => e.type === "session_groups_updated").at(-1)?.groups.find((g) => g.id === teamId);
    const sessionOfRole = (role) => roster()?.members.find((m) => m.role === role && !m.archived)?.session_id;
    await waitFor(() => sessionOfRole("admin") && sessionOfRole("worker"), async () => `both members projected: ${JSON.stringify(roster()?.members)}`);
    const alice = sessionOfRole("admin");
    const bob = sessionOfRole("worker");
    assert(alice === createdResult.admin_session_id, "the typed result names the admin the roster shows");
    // Both members use the Host's default endpoint (the environment's
    // TIMEM_BASE_URL points at the fake model), as a created member does.
    // A model request per Session: the roster each request saw, keyed by the
    // last user message (unique per probe).
    // The resident slots ride along the user message; the roster text is the
    // slice after the slot boundary. Empty string = no slot at all.
    // The roster block runs from its header to the next RESIDENT DELTA header.
    // A request is matched by its probe text, never by arrival order: a
    // roster edit can make another Session (an archived member, an admin
    // notice) send its own request in between.
    const requestFor = (probe) => requests.filter((b) => JSON.stringify(lastUser(b)).includes(probe)).at(-1);
    const rosterFor = (probe) => { const hit = requestFor(probe); if (!hit) return null; const whole = JSON.stringify(hit.messages.filter(m => m.role !== "system")); const at = whole.indexOf("RESIDENT DELTA: team members"); if (at < 0) return ""; const end = whole.indexOf("RESIDENT DELTA:", at + 10); return whole.slice(at, end < 0 ? undefined : end); };
    const probe = async (sessionId, text) => {
      const before = requests.length;
      const ackBefore = client.inbox.length;
      send(client.ws, { type: "turn_submit", command_id: `t-${text}`, session_id: sessionId, text, attachment_ids: null, input_kind: null, source_turn_id: null, role_id: null, role_ids: [] });
      await waitFor(() => requestFor(text), () => `no model request for ${text}: logs=${JSON.stringify(logs.slice(0, 1200))} ${JSON.stringify(client.inbox.slice(ackBefore).filter((e) => ["command_ack", "host_error", "turn_queued", "turn_started"].includes(e.type)).slice(0, 6))}`, 20000);
      await waitFor(() => client.inbox.slice(ackBefore).some((e) => e.type === "turn_finished"), () => `turn for ${text} did not finish: n=${requests.length} second=${JSON.stringify({ roles: (requests[before + 1]?.messages ?? []).map((m) => m.role), tail: (requests[before + 1]?.messages ?? []).slice(-2).map((m) => (typeof m.content === "string" ? m.content : JSON.stringify(m.content)).slice(-400)) })}`, 20000);
      return rosterFor(text);
    };
    // 1. Every member holds a real address from the first request (the Host
    //    assigns them at creation); the address is stable across a mail.
    // v2 roster lines are `- <Host name> (<mailbox>)` with `(you)` on the
    // reader's own line; the Host names the members, so the probes look for
    // the role names and the mailbox, never for "Alice"/"Bob".
    const r1 = await probe(alice, "alice-probe-1");
    assert(r1 && r1.includes("E2E Team") && /- 管理员-1 \([^)]*\) \(you\)/.test(r1) && /- Worker-1 \(/.test(r1), `roster before mint: ${r1}`);
    // v2: the Host assigns every member an address when it builds the team,
    // so even the first request already carries real addresses (never a
    // placeholder) on both lines.
    const addressOf = (roster, name) => roster?.match(new RegExp(`- ${name} \\(([^)]+)\\)`))?.[1] ?? null;
    const bobMailAtFirst = addressOf(r1, "Worker-1");
    assert(/- Worker-1 \(id_[a-z0-9]+\)/.test(r1), `the worker's line carries his real address from the first request: ${r1}`);
    assert(/- 管理员-1 \(id_[a-z0-9]+\) \(you\)/.test(r1), `the admin's line carries her real address from the first request: ${r1}`);
    // Bob's send is a Core topic; drive it through the real Host by having Bob
    // run a turn whose fake model output is a mailbox tool call.
    // Bob sends his first mail: mints his address. Native tool-call mode uses
    // the `mailbox` tool with `op: "send"`; resolve Alice's id from disk.
    // mailbox.json lives next to the Session metadata: <space>/sessions/<id>/.
    const mailboxName = async (sessionId) => { try { return JSON.parse(await readFile(join(mem, "sessions", sessionId, "mailbox.json"), "utf8")).mailbox_name ?? null; } catch { return null; } };
    // The address was assigned at creation; it is on disk next to the
    // Session metadata.
    await waitFor(async () => (await mailboxName(alice)) !== null && (await mailboxName(bob)) !== null, "member addresses were not persisted at creation", 10000);
    const aliceMail = await mailboxName(alice);
    assert(aliceMail === addressOf(r1, "管理员-1") && bobMailAtFirst === (await mailboxName(bob)), "the roster lines carry the persisted addresses");
    assert(aliceMail, `alice mailbox: ${logs.slice(-500)}`);
    nextToolCall = { probe: "bob-probe-mail", name: "mailbox", args: { action: "send", to: aliceMail, msg: "hi alice" } };
    send(client.ws, { type: "turn_submit", command_id: "t-bob-mail", session_id: bob, text: "bob-probe-mail", attachment_ids: null, input_kind: null, source_turn_id: null, role_id: null, role_ids: [] });
    await waitFor(() => client.inbox.some((e) => e.type === "turn_finished" && e.session_id === bob), "Bob's mail turn did not finish", 20000);
    const bobMail = await mailboxName(bob);
    assert(bobMail === bobMailAtFirst, "the address is stable across the first mail");
    const r2 = await probe(alice, "alice-probe-2");
    assert(r2 !== null, `no request captured for alice-probe-2; models=${JSON.stringify(requests.map((b) => b.model))} firsts=${JSON.stringify(requests.map((b) => lastUser(b).slice(0, 40)))} logs=${logs.slice(0, 1500)}`);
    assert(r2.includes(`- Worker-1 (${bobMail})`), `roster after mint: ${r2}`);
    // Delivery is the point of the send, not only the mint: Alice's mailbox
    // holds Bob's mail from him.
    const aliceBoxBefore = client.inbox.length;
    send(client.ws, { type: "mailbox_get", command_id: "alice-mailbox-after", session_id: alice });
    const delivered = () => client.inbox.slice(aliceBoxBefore).filter((e) => e.type === "mailbox_updated" && e.session_id === alice).map((e) => e.mailbox?.mails ?? []).find((mails) => mails.some((m) => m.from === bobMail && JSON.stringify(m).includes("hi alice")));
    await waitFor(() => delivered(), "Alice's mailbox does not hold Bob's mail");
    const aliceMails = delivered();
    assert(aliceMails.length === 1, `exactly one mail in Alice's mailbox: ${JSON.stringify(aliceMails)}`);
    // 3. Bob is removed through the real command (v2: removal is an archive,
    //    an atomic roster edit; a member never "leaves"): Alice's next request
    //    drops him and she is told there are no other members.
    send(client.ws, { type: "session_group_member_update", command_id: "remove-bob", group_id: teamId, remove: [bob] });
    await waitFor(() => client.inbox.some((e) => e.type === "session_group_member_result" && e.request_id === "remove-bob"), async () => `roster edit result missing: ${JSON.stringify(client.inbox.filter((e) => /group|ack/.test(e.type)).slice(-6).map((e) => ({ type: e.type, status: e.status, error: e.error })))}`);
    const r3 = await probe(alice, "alice-probe-3");
    assert(r3 && !r3.includes("- Worker-1") && /- 管理员-1 \([^)]*\) \(you\)/.test(r3), `roster after removal: ${r3}`);
    // 4. A teamless Agent has no roster slot at all: the default Session the
    //    Host created at startup is standalone, so its request carries none.
    const untitledId = client.inbox.findLast((e) => e.type === "hello")?.snapshot?.sessions?.find((x) => !x.group_id && /^Untitled \d+$/.test(x.display_name ?? ""))?.session_id;
    assert(untitledId, "the startup default Session is projected");
    const r4 = await probe(untitledId, "untitled-probe-4");
    assert(r4 === "", `a teamless Agent has no roster slot: ${r4}`);
    // 5. Deleting a non-empty team is refused by the real Host (the admin
    //    alone keeps it non-empty; the archived Bob does not come back).
    send(client.ws, { type: "session_group_delete", command_id: "delete-nonempty", group_id: teamId });
    await waitFor(() => client.inbox.some((e) => e.type === "command_ack" && e.command_id === "delete-nonempty" && (e.status === "rejected" || e.status === "failed")) || client.inbox.some((e) => e.type === "host_error" && JSON.stringify(e).includes("session_group_not_empty")), "deleting a non-empty team must be refused");
    assert(roster() && roster().id === teamId, "the team survives the refused delete");
    console.log("PASS real Host roster: real addresses from the first request → a member's mail is delivered → member removed → no slot for a teamless Agent; non-empty team delete refused");
    // 6. Chrome against the real Host: recent view, team block, counts,
    //    archived disclosure, split button, creation dialog, keyboard.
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
    // v2: Alice is the admin the Host named and sits in her team block;
    // Bob, removed above, is listed apart under the archived disclosure and
    // the team counts active members only (the admin).
    assert(await browser.evaluate(`(() => { const row = ${rowFor("管理员-1")}; return !!row && row.closest('.session-team-block')?.dataset.teamId === ${JSON.stringify(teamId)}; })()`), "the admin sits in her team block");
    assert(await browser.evaluate(`(() => { const block = document.querySelector('.session-team-block[data-team-id="${teamId}"]'); const arch = block.querySelector('details.session-team-archived'); return !!arch && arch.textContent.includes("Worker-1") && !arch.open; })()`), "the removed worker is under the collapsed archived disclosure");
    assert(!(await exists("dialog.team-lead-required[open]")), "no lead choice exists in v2");
    assert(!(await exists(".session-team-offer")), "no first-Agent offer after a creation");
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
    // New team (v2) via the menu + the real creation dialog: the default
    // counts (aesthetic 0 / Worker 2 / quality 1) build four members with the
    // admin; the Host's typed result names the admin, which the client enters
    // with the team open. No guide, no team picker, no lead choice.
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => exists(".split-button-menu"), "menu open");
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === 'New team')?.click()`);
    const createDialog = "dialog[data-testid='team-create-dialog'][open]";
    await waitFor(() => exists(createDialog), "creation dialog");
    // The dialog focuses the name on the next animation frame after opening.
    await waitFor(() => browser.evaluate(`document.activeElement === document.querySelector(${JSON.stringify(createDialog + " .team-create-name input")})`), "the team name takes the focus");
    await browser.evaluate(`(() => { const input = document.querySelector(${JSON.stringify(createDialog + " .team-create-name input")}); const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, 'Second'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    const createSent = () => client.inbox.filter((e) => e.type === "command_ack" && e.command_id && e.status === "accepted").length;
    await browser.evaluate(`document.querySelector(${JSON.stringify(createDialog + " [data-testid='team-create-submit']")}).click()`);
    await waitFor(() => exists("[data-testid='team-entered-notice']"), "the client enters the admin the typed result names");
    await waitFor(async () => !(await exists(createDialog)), "creation dialog closes on the result");
    await waitFor(async () => (await browser.evaluate(`(() => { const b = Array.from(document.querySelectorAll('.session-team-block')).find((x) => x.querySelector('.session-group-name')?.textContent === 'Second'); return b?.querySelector('.session-group-count')?.textContent; })()`)) === "4", "Second counts its four members");
    const secondBlock = `Array.from(document.querySelectorAll('.session-team-block')).find((x) => x.querySelector('.session-group-name')?.textContent === 'Second')`;
    const secondId = await browser.evaluate(`(${secondBlock}).dataset.teamId`);
    assert(secondId && secondId !== teamId, `a new team: ${secondId}`);
    // The entered admin is the Host's named admin, selected, with no offer
    // or notice dialog left open.
    assert(await browser.evaluate(`(() => { const block = (${secondBlock}); const admin = block.querySelector('[data-session-id] button.session[aria-current="page"]'); const name = admin?.closest('[data-session-id]')?.querySelector('.session-name')?.textContent; return block.querySelector('.session-team-archived') === null && name === '管理员-1'; })()`), "the Host-named admin is entered and the team is whole");
    assert(!(await exists("dialog.session-notice[open]")) && !(await exists(".session-team-offer")), "no guide or offer after the creation");
    assert(!(await exists(".new-session-backdrop .session-group-choice")), "no team picker exists for a new Agent");

    // 7. Edge cases on the real Host ----------------------------------------
    const teamBlock = (name) => `Array.from(document.querySelectorAll('.session-team-block')).find((b) => (b.querySelector('.session-group-name')?.textContent ?? b.querySelector('.session-group-name-editor input')?.value) === ${JSON.stringify(name)})`;
    const commandTypes = () => client.inbox.filter((e) => e.type === "command_ack").length;
    const key = async (k, code, vk, text) => { await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: k, code, windowsVirtualKeyCode: vk, ...(text ? { text, unmodifiedText: text } : {}) }); await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk }); };
    // Cancelling the creation builds nothing, and nothing survives a reload:
    // the entered-admin notice is UI state for the team just entered, never a
    // replayed command or a stored offer.
    await browser.evaluate(`document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => exists(".split-button-menu"), "menu open for a cancelled creation");
    await browser.evaluate(`Array.from(document.querySelectorAll('.split-button-item')).find((el) => el.textContent === 'New team')?.click()`);
    await waitFor(() => exists("dialog[data-testid='team-create-dialog'][open]"), "creation dialog for a cancelled creation");
    await browser.evaluate(`(() => { const input = document.querySelector("dialog[data-testid='team-create-dialog'][open] .team-create-name input"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'Cancelled'); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    const groupsBeforeCancel = client.inbox.filter((e) => e.type === "session_groups_updated").at(-1)?.groups.length ?? 0;
    await key("Escape", "Escape", 27);
    await waitFor(async () => !(await exists("dialog[data-testid='team-create-dialog'][open]")), "Escape closes the creation dialog");
    assert((client.inbox.filter((e) => e.type === "session_groups_updated").at(-1)?.groups.length ?? 0) === groupsBeforeCancel && !(await browser.evaluate(`Array.from(document.querySelectorAll('.session-group-name')).some((el) => el.textContent === 'Cancelled')`)), "a cancelled creation builds nothing");
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => exists(".session-team-block"), "reloaded");
    assert(!(await exists("[data-testid='team-entered-notice']")) && !(await exists("dialog.session-notice[open]")) && !(await exists(".session-team-offer")), "no notice, guide or offer comes back after a reload");
    // Team header rename: inline editor, Escape cancels, Enter commits to the
    // Host; the name is restored through the same path so later scenes keep
    // their fixture names.
    const teamById = (id) => `document.querySelector('.session-team-block[data-team-id="${id}"]')`;
    const renameTo = async (id, from, name) => {
      await browser.evaluate(`(${teamById(id)}).querySelector('.session-group-actions button[aria-label^="Rename"]').click()`);
      await waitFor(() => exists(".session-group-name-editor input"), async () => `rename editor: buttons=${JSON.stringify(await browser.evaluate(`Array.from((${teamById(id)}).querySelectorAll('.session-group-actions button')).map((b) => b.getAttribute('aria-label'))`))}`);
      await browser.evaluate(`(() => { const input = (${teamById(id)}).querySelector('.session-group-name-editor input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(name)}); input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    };
    await renameTo(teamId, "E2E Team", "Cancelled");
    await key("Escape", "Escape", 27);
    await waitFor(async () => !(await exists(".session-group-name-editor")), "Escape closes the rename editor");
    assert(await browser.evaluate(`!!(${teamBlock("E2E Team")})`) && !client.inbox.some((e) => e.type === "session_groups_updated" && e.groups.some((g) => g.id === teamId && g.name === "Cancelled")), "Escape must not rename");
    await renameTo(teamId, "E2E Team", "Renamed");
    await key("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(`!!(${teamBlock("Renamed")})`)) && !(await exists(".session-group-name-editor")), "Enter must commit the rename through the Host");
    assert(client.inbox.some((e) => e.type === "session_groups_updated" && e.groups.some((g) => g.id === teamId && g.name === "Renamed")), "Host confirmed the rename");
    await renameTo(teamId, "Renamed", "E2E Team");
    await key("Enter", "Enter", 13, "\r");
    await waitFor(async () => (await browser.evaluate(`!!(${teamBlock("E2E Team")})`)) && !(await exists(".session-group-name-editor")), "the fixture name is restored through the Host");
    // A non-empty team cannot be deleted: the button is disabled with the reason.
    assert(await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Delete"]').disabled`), "non-empty team delete is disabled");
    assert((await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Delete"]').title`)).includes("Only a team without members"), "disabled delete explains why");
    // Delete mode disables every creation/team control and hides the guide.
    await browser.evaluate(`document.querySelector('.session-delete-manage').click()`);
    await waitFor(() => exists(".session-management-actions.deleting"), "delete mode");
    assert(await browser.evaluate(`document.querySelector('.split-button-arrow').disabled && document.querySelector('.split-button-main').disabled`), "split button disabled in delete mode");
    assert(await browser.evaluate(`(${teamBlock("E2E Team")}).querySelector('.session-group-actions button[aria-label^="Rename"]').disabled && !(${teamBlock("E2E Team")}).querySelector('.session-group-new')`), "team header controls disabled in delete mode (no new-Agent button on a header in v2)");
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
      // Measure in one evaluate that yields null while the heading is in its
      // rename-editor state (no badge) and retry, so a transient editor
      // from the previous scene can never be read as geometry.
      let geometry = null;
      await waitFor(async () => { geometry = await browser.evaluate(`(() => {
        const team = ${teamBlock(team)};
        if (!team?.querySelector('.session-group-icon')) return null;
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
        // The stroke serves the active rows and the fold only; the archived
        // disclosure is history and is measured apart (below). By meaning,
        // not by a wrapper class, so an older build still reports the real
        // geometry instead of "no rows".
        const rows = [...team.querySelectorAll('.session-row:not(.session-team-archived *), .session-team-more')];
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
      })()`); return geometry; }, async () => `team block ${team} never showed its badge: ${await browser.evaluate(`JSON.stringify(Array.from(document.querySelectorAll('.session-team-block')).map((b) => [b.dataset.teamId, b.querySelector('.session-group-name')?.textContent, !!b.querySelector('.session-group-icon'), !!b.querySelector('.session-group-tracks')]))`)}`);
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
    // One active member and one archived: the archived disclosure lives
    // outside the row grid, so opening or closing it must not move the
    // stroke against the active row (the regression: its natural height
    // stole a grid track and bent the tail off the icon center). Measure
    // before, with the disclosure open, and after closing it again.
    {
      const block = teamBlock("E2E Team");
      const archivedToggle = `(${block})?.querySelector('details.session-team-archived > summary')`;
      const measure = async () => browser.evaluate(`(() => {
        const team = ${block};
        const details = team.querySelector('details.session-team-archived');
        const row = team.querySelector('.session-row:not(.session-team-archived *)');
        const icon = row.querySelector('.session-member-icon').getBoundingClientRect();
        const path = team.querySelector('.session-team-branches path');
        const box = path.getBoundingClientRect();
        const inverse = path.getScreenCTM().inverse();
        const point = path.ownerSVGElement.createSVGPoint();
        const onStroke = (x, y) => { point.x = x; point.y = y; return path.isPointInStroke(point.matrixTransform(inverse)); };
        const badge = team.querySelector('.session-group-icon').getBoundingClientRect();
        const spine = badge.left + badge.width / 2;
        // The reference is the active row itself: the disclosure sits below
        // the active rows (never between the heading and them) and the row
        // does not move when it opens or closes.
        const rowBox = row.getBoundingClientRect();
        return {
          open: details.open,
          iconLeft: icon.left, iconRight: icon.right, iconCenter: icon.top + icon.height / 2,
          lineLeft: box.left, lineRight: box.right,
          anchored: Math.abs(box.left - spine) < 1,
          elbow: onStroke(box.right - 1, icon.top + icon.height / 2),
          // The stroke never reaches into the icon's horizontal span.
          clear: box.right <= icon.left,
          rowHeight: rowBox.height,
          detailsBelow: details.getBoundingClientRect().top >= rowBox.bottom - 1,
        };
      })()`);
      const sameGeometry = (a, b) => ["anchored", "elbow", "clear", "detailsBelow"].every((key) => a[key] === b[key])
        && ["iconLeft", "iconRight", "iconCenter", "lineLeft", "lineRight", "rowHeight"].every((key) => Math.abs(a[key] - b[key]) < 1);
      const collapsed = await measure();
      assert(collapsed.anchored && collapsed.elbow && collapsed.clear && collapsed.detailsBelow, `collapsed archived disclosure, one active member: ${JSON.stringify(collapsed)}`);
      // Open, then close: the active row, the stroke and the grid must not
      // move in either direction (the disclosure only grows below the grid).
      for (const open of [true, false]) {
        await browser.evaluate(`${archivedToggle}.click()`);
        const disclosureOpen = () => browser.evaluate(`(${block})?.querySelector('details.session-team-archived')?.open`);
        await waitFor(async () => (await disclosureOpen()) === open, `archived disclosure ${open ? "opens" : "closes"}`);
        await browser.evaluate(`new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))`);
        const state = await measure();
        assert(state.open === open && sameGeometry(state, collapsed), `${open ? "open" : "re-closed"} archived disclosure keeps the stroke on the active row: ${JSON.stringify({ state, collapsed })}`);
      }
    }
    // Preview fold: 4 members show 3 + "1 more"; expanding shows all and folds back.
    const moreTeam = client.inbox.filter((e) => e.type === "session_groups_updated").at(-1).groups.find((g) => g.name === "Second");
    // Second was built with four members by the creation dialog above (v2:
    // members are never moved in from outside), so the preview folds it.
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
    // Compare rendered membership with the Host, including folded previews.
    const groups = client.inbox.findLast(e => e.type === 'session_groups_updated').groups;
    const owners = new Map(groups.flatMap(g => g.members.map(m => [m.session_id, g.id])));
    const rendered = await browser.evaluate(`(() => {
      const blocks = [...document.querySelectorAll('.session-list .session-team-block')];
      return {
        teams: blocks.map(b => ({ id: b.dataset.teamId, heading: !!b.querySelector('.session-group-heading'), nested: !!b.querySelector('.session-team-block') })),
        rows: [...document.querySelectorAll('.session-list [data-session-id]')].map(row => ({
          id: row.dataset.sessionId, team: row.closest('.session-team-block')?.dataset.teamId ?? null,
        })),
      };
    })()`);
    for (const id of [teamId, secondId]) {
      assert(rendered.teams.some(t => t.id === id && t.heading && !t.nested), `missing or nested team ${id}`);
      assert(rendered.rows.some(row => row.team === id), `no rendered members for ${id}`);
    }
    assert(new Set(rendered.rows.map(row => row.id)).size === rendered.rows.length, 'each Agent appears only once');
    for (const row of rendered.rows) {
      assert(row.team === (owners.get(row.id) ?? null), `wrong team for ${row.id}`);
    }
    // Real Chrome + embedded WebUI + real Host. Only model and lark-cli are mocked.
    const zoe = await browser.evaluate(`(${rowFor("Zoe")}).dataset.sessionId`);
    await browser.evaluate(`(${rowFor("管理员-1")}).querySelector('.session').click()`);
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
    const tab = async (n) => {
      const selector = `dialog.external-access [role=tab]:nth-child(${n}):enabled`;
      await waitFor(() => exists(selector), "settings ready to switch tabs");
      await browser.evaluate(`document.querySelector('${selector}').click()`);
      await waitFor(() => exists(`${selector}[aria-selected=true]`), "tab selected");
    };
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
    // The Feishu tab never submits an unrelated General draft.
    await save();
    await waitFor(async () => await status(zoe) === 404, "General disabled on Zoe");
    await tab(2);
    const feishuOff = () => browser.evaluate(`(() => {
      const inputs = [...document.querySelectorAll('dialog.external-access input[name="external-access-feishu"]')];
      return inputs.some(input => input.value === "smoke-profile") && inputs.every(input => !input.checked);
    })()`);
    assert(await feishuOff(), "Feishu initially off");
    await browser.evaluate(`(() => { const el = document.querySelector('dialog.external-access .external-access-appid input'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, 'cli_smoke'); el.dispatchEvent(new Event('input', { bubbles: true })); })()`);
    await waitFor(() => checked("external-access-feishu", "smoke-profile"), "CLI application ID selects local profile");
    // Save-and-connect starts a newly added bot. Fail the mock consumer
    // before ready to exercise the saved-but-idle recovery path explicitly.
    await writeFile(failStart, "smoke-profile");
    await save();
    await waitFor(() => exists("dialog.external-access .external-access-notice.connection-failed"), "saved binding reports the failed start");
    await rm(failStart);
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
    // The owner's event must start a Turn whose reply the mock records. If
    // the Host drops the event before its binding is adopted (a Host race:
    // the stream is consumed before `adopt` registers the binding), no model
    // request carries the owner frame; say so instead of a bare timeout.
    const ownerRequest = () => requests.filter((b) => JSON.stringify(b.messages.filter((m) => m.role === "user")).includes("hello from managed feishu")).length;
    await waitFor(async () => (await readFile(replies, "utf8")).split("\n").filter(Boolean).map(JSON.parse).some(r => r.message_id === "om_managed_owner" && r.text === "ok"), async () => {
      let recorded = []; try { recorded = (await readFile(replies, "utf8")).split("\n").filter(Boolean).map(JSON.parse); } catch {}
      return `Feishu mock receives reply from its own request: model requests carrying the owner event=${ownerRequest()} (0 = the Host admitted no Turn for the owner's event), replies recorded=${JSON.stringify(recorded.map((r) => [r.message_id, r.text]))}`;
    }, 15000);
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
    console.log("PASS edge cases: one default Session (never on reload), cancelled creation, no notice after reload, rename Escape/Enter, non-empty delete disabled, delete mode, Space/blur, narrow screen, light contrast");
    console.log("PASS Chrome vs real Host: team block/count/archived disclosure, split button keyboard, creation dialog → typed result names the admin → entered, no guide/picker/lead choice");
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
