// Team roster acceptance (team simplification v2) against the REAL `timem`
// binary with its embedded dist: a local fake model, the real WebSocket
// protocol for the Host facts, and a real Chrome driven through CDP for the
// clicks. Covered: a team is created in one step (name + counts, admin fixed)
// and the Host's result names the admin, which the client enters with the
// composer focused; the Host names the members and the client offers no rename
// or move for them; one mixed roster edit (archive one member, add one) is one
// atomic submission after an impact confirmation; the header counts active
// members only; archived members are listed apart and their disclosure is
// expanded, collapsed and reopened by real clicks without a page error; the
// archived member's history is read-only; the admin's notice is a system entry.
// Old teams need a pre-v2 binary (`TIMEM_LEGACY_BIN`, optional): the same space
// is laid down by the old binary (`session_group_move` + `session_group_lead_set`)
// and the new binary confirms the roles member by member with the Host's
// preselected admin and its own name preview.
//   node tests/browser/team-roster-real-acceptance.mjs [zh|en]
// Env: TIMEM_STREAM_TEST_BINARY (real binary, default target/debug/timem),
//      TIMEM_LEGACY_BIN (pre-v2 binary for the migration part), CHROME_BIN.
import { createStartupDiagnostics, hostRestored } from "./browser-startup.mjs";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const chromeCandidates = [process.env.CHROME_BIN, "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) throw new Error("Chrome/Chromium not found");
const binary = process.env.TIMEM_STREAM_TEST_BINARY || resolve(root, "../../target/debug/timem");
const legacyBinary = process.env.TIMEM_LEGACY_BIN && resolve(process.env.TIMEM_LEGACY_BIN);
const language = process.argv[2] || "zh";
if (!["zh", "en"].includes(language)) throw new Error("language must be zh or en");
const T = (zh, en) => (language === "zh" ? zh : en);
const PORT = 18997;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const issues = [];
const check = (ok, what, detail = "") => { if (!ok) { issues.push(what); console.log("FAIL", what, JSON.stringify(detail).slice(0, 400)); } else console.log("ok", what); };
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { const value = await check(); if (value) return value; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const confirm = "Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Yes.";
// One fake model for both binaries: a short final, or the native task_finished tool.
const model = createServer(async (req, res) => {
  let body = ""; for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) { res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] })); return; }
  const parsed = JSON.parse(body);
  res.writeHead(200, { "Content-Type": "text/event-stream" });
  const sse = (delta, finish = "stop") => { res.write(`data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`); res.end(`data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: finish }] })}\n\ndata: [DONE]\n\n`); };
  if (parsed.tools?.some((tool) => tool.function?.name === "task_finished")) {
    return sse({ tool_calls: [{ index: 0, id: "call_finish", type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: "ok" }) } }] }, "tool_call");
  }
  return sse({ content: `<ASSISTANT><finish_confirm>${confirm}</finish_confirm><final_answer>ok</final_answer></ASSISTANT>` });
});

async function startHost(bin, space) {
  const env = { PATH: "/usr/bin:/bin", HOME: space, USERPROFILE: space, XDG_RUNTIME_DIR: space, TMPDIR: space,
    TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml", TIMEM_TOOL_CALL_MODE: "native",
    TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`, TIMEM_MODEL: "team-roster", TIMEM_WORK_INSTRUCTIONS: "off",
    TIMEM_MAILBOX_RECEIPT_WAIT_MS: "0", TIMEM_FEISHU_CLI_PATH: join(space, "nonexistent-cli"), TIMEM_UPGRADE_BASE_URL: "http://127.0.0.1:1" };
  const host = spawn(bin, ["--no-open", "--space", space, "--port", String(PORT)], { cwd: space, env, stdio: ["ignore", "pipe", "pipe"] });
  const state = { child: host, logs: "", exited: false };
  host.stdout.on("data", (x) => (state.logs = (state.logs + x).slice(-6000)));
  host.stderr.on("data", (x) => (state.logs = (state.logs + x).slice(-6000)));
  state.closed = new Promise((done) => host.once("close", () => { state.exited = true; done(); }));
  // Only the child's own ready line proves the port is ours: a bare fetch on a
  // fixed port could reach another Host already bound to it.
  state.url = await waitFor(() => { if (state.exited) throw new Error(`Host exited:\n${state.logs}`); return state.logs.match(/(?:Local access: |Timem Web is ready at\s+)(http:\/\/127\.0\.0\.1:\d+\/)/)?.[1] ?? null; }, () => `Host did not start:\n${state.logs}`, 30000);
  return state;
}
async function stopHost(state) {
  if (!state || state.exited) return;
  state.child.kill("SIGTERM");
  const killer = setTimeout(() => state.child.kill("SIGKILL"), 5000);
  await state.closed; clearTimeout(killer);
}
// One protocol client per Host: plain JSON frames here (the Host answers this
// connection uncompressed); a gzip frame is still accepted.
function clientFor(host) {
  const ws = new WebSocket(`${host.url.replace("http:", "ws:")}ws`);
  ws.binaryType = "arraybuffer";
  const inbox = [];
  ws.addEventListener("message", ({ data }) => {
    try { const buf = Buffer.from(data); const raw = JSON.parse((buf.subarray(0, 4).toString() === "GZ1\n" ? gunzipSync(buf.subarray(4)) : buf).toString()); inbox.push(raw.type === "semantic_event" ? raw.event : raw); } catch {}
  });
  return { ws, inbox, open: () => new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", rej, { once: true }); }) };
}
let sequence = 0;
// The space this run owns: every command goes only to a Host whose hello
// names it, so a port clash can never write into another space.
async function ownHost(client, space) {
  const hello = await waitFor(() => client.inbox.findLast((e) => e.type === "hello"), "no hello");
  const dir = hello.snapshot?.server?.mem?.space_dir;
  if (!dir || resolve(dir) !== resolve(space)) throw new Error(`refusing: Host serves ${dir}, expected ${space}`);
  return hello;
}
async function command(client, type, fields) {
  const id = `roster-${++sequence}`;
  const before = client.inbox.length;
  client.ws.send(JSON.stringify({ type, ...fields, command_id: id }));
  const ack = await waitFor(() => client.inbox.slice(before).find((e) => e.type === "command_ack" && e.command_id === id && !["accepted"].includes(e.status)), () => `ack ${type}: ${JSON.stringify(client.inbox.slice(before).map((e) => e.type))}`);
  if (ack.status === "rejected" || ack.status === "failed") throw new Error(`${type} refused: ${JSON.stringify(ack)}`);
  return (predicate, label) => waitFor(() => client.inbox.slice(before).find(predicate), () => `${label ?? type}: ${JSON.stringify(client.inbox.slice(before).map((e) => e.type))}`);
}
// The Host's current projection: the latest hello snapshot overlaid with the
// newer `session_groups_updated` / `session_updated` events on this connection.
function snapshot(client) {
  const helloIndex = client.inbox.findLastIndex((e) => e.type === "hello");
  if (helloIndex < 0) return undefined;
  const base = client.inbox[helloIndex].snapshot;
  const groupsEvent = client.inbox.findLast((e) => e.type === "session_groups_updated");
  const sessions = [...base.sessions];
  for (const event of client.inbox.slice(helloIndex)) {
    if (event.type === "session_created" && !sessions.some((s) => s.session_id === event.session.session_id)) sessions.push(event.session);
    if (event.type === "session_updated") {
      const index = sessions.findIndex((s) => s.session_id === event.session.session_id);
      if (index >= 0) sessions[index] = event.session; else sessions.push(event.session);
    }
    if (event.type === "session_archived") {
      const index = sessions.findIndex((s) => s.session_id === event.session_id);
      if (index >= 0) sessions[index] = { ...sessions[index], archived: true };
    }
  }
  return { ...base, sessions, session_groups: groupsEvent ? groupsEvent.groups : base.session_groups };
}
const group = (view, key) => view.session_groups.find((g) => [g.name, g.id].includes(key));
const session = (view, id) => view.sessions.find((s) => s.session_id === id);
const live = (g) => g.members.filter((m) => !m.archived);
const who = (g, role, index = 1) => live(g).find((m) => m.role === role && m.index === index)?.session_id;
function rosterCheck(view, g, expected) {
  const ms = live(g);
  const got = ms.map((m) => session(view, m.session_id)?.display_name).sort();
  check(got.join(",") === [...expected].sort().join(","), `names ${g.name}`, got);
  check(ms.every((m) => { const s = session(view, m.session_id); return s?.group_id === g.id && !s.archived && s.team_role === m.role && s.team_index === m.index; }) && ms.filter((m) => m.role === "admin").length === 1, `consistent roster ${g.name}`);
}
async function createSession(client, name) {
  const since = await command(client, "session_create", { display_name: name, workspace_dir: space, model_endpoint_id: "roster" });
  return (await since((e) => e.type === "session_created" && e.session?.display_name === name))?.session.session_id;
}
let space;

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-team-roster-"));
  const child = spawn(chrome, ["--remote-debugging-port=0", `--user-data-dir=${profile}`, "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
    `--lang=${language === "zh" ? "zh-CN" : "en-US"}`, `--accept-lang=${language === "zh" ? "zh-CN" : "en-US"}`, "--window-size=1440,1000",
    "--no-first-run", "--no-default-browser-check", "--disable-background-networking", "--disable-component-update", "--disable-sync", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const startup = createStartupDiagnostics(child, chrome);
  let port = null;
  await waitFor(async () => { if (startup.stopped()) return false; try { port = Number((await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n")[0]) || null; } catch { port = null; } return port !== null && startup.probe(`http://127.0.0.1:${port}/json/version`); }, () => startup.failure(), 30000);
  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res, rej) => { socket.addEventListener("open", res, { once: true }); socket.addEventListener("error", rej, { once: true }); });
  let seq = 0; const pending = new Map(); const pageErrors = [];
  socket.addEventListener("message", ({ data }) => {
    const m = JSON.parse(String(data));
    if (m.method === "Runtime.exceptionThrown") pageErrors.push(m.params?.exceptionDetails?.exception?.description ?? m.params?.exceptionDetails?.text ?? "exception");
    if (!m.id || !pending.has(m.id)) return;
    const { resolve: ok, reject } = pending.get(m.id); pending.delete(m.id);
    if (m.error) reject(new Error(m.error.message)); else ok(m.result);
  });
  const call = (method, params = {}) => new Promise((ok, reject) => { const id = ++seq; pending.set(id, { resolve: ok, reject }); socket.send(JSON.stringify({ id, method, params })); });
  await call("Runtime.enable"); await call("Page.enable"); await call("Network.enable");
  // A headless target is not the focused page by default; the dialogs and the
  // composer focus behave like a real, focused window only with focus emulation.
  await call("Emulation.setFocusEmulationEnabled", { enabled: true });
  const wire = [];
  socket.addEventListener("message", ({ data }) => {
    const m = JSON.parse(String(data));
    if (m.method === "Network.webSocketFrameReceived" || m.method === "Network.webSocketFrameSent") {
      try { const e = JSON.parse(m.params.response.payloadData); const inner = e.event ?? e; if (/session_group|command_ack/.test(inner.type)) wire.push({ dir: m.method.endsWith("Received") ? "in" : "out", type: inner.type, id: inner.request_id ?? inner.command_id, status: inner.status, error: inner.error }); } catch {}
    }
  });
  const evaluate = async (expression) => { const r = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(`${(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text).split("\n")[0]} :: ${expression.slice(0, 200)}`); return r.result.value; };
  const center = (selector) => evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return null; el.scrollIntoView({ block: "nearest" }); const r = el.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
  const mouse = async (type, p, extra = {}) => call("Input.dispatchMouseEvent", { type, x: p.x, y: p.y, ...extra });
  const hover = async (selector) => { const p = await waitFor(() => center(selector), `not found: ${selector}`); await mouse("mouseMoved", p); return p; };
  const click = async (selector) => { const p = await hover(selector); await sleep(60); await mouse("mousePressed", p, { button: "left", buttons: 1, clickCount: 1 }); await mouse("mouseReleased", p, { button: "left", buttons: 0, clickCount: 1 }); };
  // Repository convention for dialog controls: a DOM click / value set through
  // React's own event path. Real mouse clicks are kept for the sidebar
  // disclosure (the P0 regression area) and the split menu.
  const domClick = (selector) => evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) throw new Error("not found: " + ${JSON.stringify(selector)}); el.click(); return true; })()`);
  const setValue = (selector, value) => evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) throw new Error("not found: " + ${JSON.stringify(selector)}); const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(proto, "value").set.call(el, ${JSON.stringify(value)}); el.dispatchEvent(new Event("input", { bubbles: true })); return true; })()`);
  const dblclick = async (selector) => { const p = await hover(selector); for (let i = 1; i <= 2; i += 1) { await mouse("mousePressed", p, { button: "left", buttons: 1, clickCount: i }); await mouse("mouseReleased", p, { button: "left", buttons: 0, clickCount: i }); } };
  const key = async (name) => { for (const type of ["keyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, key: name, code: name, windowsVirtualKeyCode: name === "Escape" ? 27 : name === "Enter" ? 13 : 0 }); };
  const typeText = async (text) => call("Input.insertText", { text });
  // A trusted key event as the browser delivers it (an IME's Enter is a real
  // Enter with isComposing / keyCode 229; a synthetic KeyboardEvent is not).
  const trustedKey = async (name, { composing = false, keyCode = 0 } = {}) => {
    const code = name === "Enter" ? 13 : name === "Escape" ? 27 : name === "ArrowDown" ? 40 : name === "ArrowUp" ? 38 : 0;
    const base = { key: name, code: name === "Enter" ? "Enter" : name, windowsVirtualKeyCode: keyCode || code, nativeVirtualKeyCode: keyCode || code, isKeypad: false, isSystemKey: false, unmodifiedText: name.length === 1 ? name : undefined, text: name.length === 1 ? name : undefined };
    for (const type of ["keyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, ...base, ...(composing ? { isComposing: true, commands: ["insertCompositionText"] } : {}) });
  };
  const compose = async (text, selectionStart, selectionEnd) => call("Input.imeSetComposition", { text, selectionStart, selectionEnd });
  const viewport = (width, height) => call("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  const hitTest = async (selector) => evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return null; const r = el.getBoundingClientRect(); const cx = r.left + r.width / 2, cy = r.top + r.height / 2; const hit = document.elementFromPoint(cx, cy); return { x: cx, y: cy, w: r.width, h: r.height, ok: !!hit && (hit === el || el.contains(hit)) }; })()`);
  const focused = () => evaluate("[document.activeElement?.tagName, document.activeElement?.className, document.activeElement?.getAttribute('data-testid'), document.activeElement?.getAttribute('role')]");
  const text = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? null`);
  const count = (selector) => evaluate(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
  const exists = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)}) !== null`);
  const attr = (selector, name) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.getAttribute(${JSON.stringify(name)}) ?? null`);
  const fill = async (selector, value) => { await click(selector); await evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); el.focus(); el.select?.(); })()`); await call("Input.insertText", { text: value }); };
  // Locale before the app loads; then navigate.
  await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem('timem-web-locale-v1', ${JSON.stringify(language)});
` });
  await call("Page.navigate", { url });
  await waitFor(async () => { try { return (await count("button")) > 0 && (await exists(".session-management-actions")); } catch { return false; } }, "app did not render");
  await sleep(400);
  return { evaluate, call, click, domClick, dblclick, hover, key, trustedKey, compose, viewport, hitTest, focused, typeText, text, count, exists, attr, fill, setValue, pageErrors, wire,
    close: async () => { try { socket.close(); } catch {} try { child.kill("SIGTERM"); } catch {} await sleep(200); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true }).catch(() => {}); } };
}

async function main() {
  space = await mkdtemp(join(tmpdir(), "timem-team-roster-space-"));
  await new Promise((r) => model.listen(0, "127.0.0.1", r));
  let host = null; let browser = null; let client = null;
  const old = {};
  try {
    if (legacyBinary) {
      // A pre-v2 space: two standalone Agents joined by `session_group_move`,
      // one of them the lead the new Host preselects as the admin.
      host = await startHost(legacyBinary, space); client = clientFor(host); await client.open(); await ownHost(client, space);
      await waitFor(() => hostRestored(client.inbox), "legacy Host restore did not finish", 30000);
      await command(client, "model_endpoint_upsert", { endpoint: { id: "roster", name: "Roster", model: "team-roster", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 8192, max_context_tokens: 200000 } }, "endpoint");
      for (const label of ["PastLead", "PastOne"]) old[label] = await createSession(client, label);
      const legacyGroup = await command(client, "session_group_create", { name: "LegacyOne" });
      const legacyId = (await legacyGroup((e) => e.type === "session_groups_updated" && e.groups.some((g) => g.name === "LegacyOne")))?.groups.find((g) => g.name === "LegacyOne")?.id;
      for (const id of Object.values(old)) await command(client, "session_group_move", { session_id: id, group_id: legacyId }, "move");
      const lead = await command(client, "session_group_lead_set", { requester: old.PastOne, group_id: legacyId, session_id: old.PastLead });
      await lead((e) => e.type === "session_group_lead_result", "lead");
      client.ws.close(); await stopHost(host); host = null;
    }
    host = await startHost(binary, space); client = clientFor(host); await client.open(); await ownHost(client, space);
    await waitFor(() => hostRestored(client.inbox), "Host restore did not finish", 30000);
    await command(client, "model_endpoint_upsert", { endpoint: { id: "roster", name: "Roster", model: "team-roster", api_protocol: "openai-compatible", response_protocol: "xml", base_url: `http://127.0.0.1:${model.address().port}/v1`, api_key: "dummy", max_llm_input_tokens: 100000, max_llm_output_tokens: 8192, max_context_tokens: 200000 } }, "endpoint");
    await createSession(client, "Standalone");
    // The binary serves its own embedded dist; the page under test is the
    // delivered product, not a copy.
    browser = await startBrowser(host.url);
    const { click, domClick, dblclick, key, trustedKey, compose, viewport, hitTest, focused, typeText, text, count, exists, attr, setValue, pageErrors, evaluate, wire } = browser;

    if (legacyBinary) {
      // The mandatory confirmation: preselected admin, Host literal preview, Escape ignored.
      const dialog = "dialog.team-roles-confirm[open]";
      await waitFor(() => exists(dialog), "roles dialog");
      const rows = await evaluate(`[...document.querySelectorAll(${JSON.stringify(dialog + " .team-roles-confirm-row")})].map((row) => [row.dataset.sessionId, row.querySelector('select').value, row.querySelector('[data-testid="team-roles-preview"]').textContent])`);
      check(rows.length === 2 && rows.some(([id, role, name]) => id === old.PastLead && role === "admin" && name === "管理员-1"), "legacy preselection and Host literal preview", rows);
      await key("Escape"); await sleep(150);
      check(await exists(dialog), "Escape does not dismiss the confirmation");
      await domClick(`${dialog} [data-testid="team-roles-confirm-submit"]`);
      await waitFor(async () => !(await exists(dialog)), "confirmation did not close");
      const view = snapshot(client); const lg = group(view, "LegacyOne");
      check(lg?.version === 2 && live(lg).length === 2 && !lg.migration_required, "legacy team confirmed to v2", lg);
      console.log("note: members_not_started is not exercised here (needs a failing worker start)");
    } else {
      console.log("note: TIMEM_LEGACY_BIN not set; the pre-v2 confirmation part was skipped");
    }

    // New team through the dialog: defaults 0/2/1, empty name refused, admin entered.
    await click(".session-create-actions .split-button-arrow");
    await waitFor(() => exists(".split-button-menu"), "split menu");
    await click(".split-button-menu [role='menuitem']:last-child");
    const create = "dialog[data-testid='team-create-dialog'][open]";
    await waitFor(() => exists(create), "create dialog");
    check((await evaluate(`[...document.querySelectorAll(${JSON.stringify(create + " .team-create-stepper input")})].map((n) => n.value).join(',')`)) === "0,2,1", "defaults 0/2/1");
    check((await evaluate(`document.querySelector(${JSON.stringify(create + " .team-create-stepper input")}).type`)) === "text", "counts are text drafts (type=text, numeric inputMode)");
    check((await attr(`${create} [data-testid='team-create-submit']`, "disabled")) !== null, "empty name refused");
    check((await attr(`${create} [data-testid='team-create-submit']`, "aria-describedby")) === (await attr(`${create} [data-testid='team-create-problem']`, "id")) && (await attr(`${create} [data-testid='team-create-problem']`, "role")) === "alert", "disabled submit names its visible reason");
    // Focus: the name on open; the role lines describe each role.
    check((await focused())[1] === "team-create-name" || (await evaluate(`document.activeElement?.closest('.team-create-name') !== null`)) === true, "name focused on open", await focused());
    check((await count(`${create} .team-create-role-use`)) === 4, "each role has a one-line use, the admin too");
    // Keyboard into the dialog: Escape closes only the dialog and returns focus to the entry.
    {
      const groupsBefore = snapshot(client)?.session_groups?.length ?? 0;
      await key("Escape"); await sleep(200);
      check(!(await exists(create)), "Escape closes the creation dialog");
      const a = await focused();
      check(a[1] === "split-button-arrow", "focus returns to the entry after Escape", a);
      check((snapshot(client)?.session_groups?.length ?? 0) === groupsBefore, "Escape created nothing");
    }
    // Keyboard menu: ArrowDown on the arrow opens and lands on the first item; ↓/↑ move; Esc returns to the arrow.
    {
      await evaluate(`document.querySelector('.session-create-actions .split-button-arrow').focus()`);
      await trustedKey("ArrowDown"); await sleep(150);
      check((await exists(".split-button-menu")) && (await focused())[1] === "split-button-item", "ArrowDown opens the menu on its first item", await focused());
      const first = await text(".split-button-menu [role='menuitem']:first-child");
      await trustedKey("ArrowDown"); await sleep(80);
      const second = await evaluate("document.activeElement.textContent");
      check(second !== first && (await focused())[1] === "split-button-item", "ArrowDown moves to the next item", second);
      await trustedKey("ArrowUp"); await sleep(80);
      check((await evaluate("document.activeElement.textContent")) === first, "ArrowUp moves back");
      await trustedKey("Escape"); await sleep(120);
      check(!(await exists(".split-button-menu")) && (await focused())[1] === "split-button-arrow", "Escape in the menu returns to the arrow, not BODY", await focused());
    }
    // Reopen; IME: a composition and its Enter never create, a deliberate Enter creates once.
    await click(".session-create-actions .split-button-arrow");
    await waitFor(() => exists(".split-button-menu"), "split menu");
    await click(".split-button-menu [role='menuitem']:last-child");
    await waitFor(() => exists(create), "create dialog");
    {
      const groupsBefore = snapshot(client)?.session_groups?.length ?? 0;
      const creates = () => wire.filter((f) => f.dir === "out" && f.type === "session_group_create").length;
      const c0 = creates();
      await typeText("设计"); await sleep(50);
      // An active composition, then the Enter that picks its candidate.
      await compose("zu", 2, 2); await sleep(50);
      await trustedKey("Enter"); await sleep(120);
      const c1 = creates();
      // The IME commits the composed text, then reports the composition key
      // (keyCode 229) as real IMEs do; neither may create.
      await typeText("组"); await sleep(50);
      await trustedKey("Enter", { keyCode: 229 }); await sleep(120);
      const c2 = creates();
      check((await exists(create)) && c1 === c0 && c2 === c0, "the composition Enter (13 while composing) and the 229 key create nothing", { c0, c1, c2 });
      const draft = await evaluate(`document.querySelector(${JSON.stringify(create + " .team-create-name input")}).value`);
      check(draft === "设计组", "the draft keeps the committed composition text", draft);
      const c3 = creates();
      await trustedKey("Enter"); await sleep(300);
      await waitFor(async () => !(await exists(create)), "create dialog did not close after the deliberate Enter");
      check(creates() === c3 + 1, "a deliberate Enter creates exactly once", { c3, now: creates() });
      await sleep(300);
      const v = snapshot(client); const g = group(v, "设计组");
      check(!!g, "team created by the deliberate Enter", v?.session_groups?.map((x) => x.name));
      const notice = await text("[data-testid='team-entered-notice']");
      check(!!notice && notice.includes("设计组") && /管理员-1/.test(notice), "the entered notice names the team and the admin", notice);
    }
    // Duplicate name: the Host refuses; the form stays, the name field is
    // invalid, described by the reason, focused with its text selected.
    // "WebUI" exists first (created once through the dialog); the counts 25
    // draft is part of the same form.
    for (const [label, name] of [["first", "WebUI"], ["duplicate", "WebUI"]]) {
    await click(".session-create-actions .split-button-arrow");
    await waitFor(() => exists(".split-button-menu"), "split menu");
    await click(".split-button-menu [role='menuitem']:last-child");
    await waitFor(() => exists(create), "create dialog");
    await setValue(`${create} .team-create-name input`, name);
    if (label === "first") {
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => !(await exists(create)), "first WebUI not created");
      await sleep(300);
      check(!!group(snapshot(client), "WebUI"), "first WebUI created", snapshot(client)?.session_groups?.map((x) => x.name));
      continue;
    }
      const groupsBefore = snapshot(client)?.session_groups?.length ?? 0;
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => (await attr(`${create} .team-create-name input`, "aria-invalid")) === "true", "the duplicate was not bound to the name field", 10000);
      const described = await attr(`${create} .team-create-name input`, "aria-describedby");
      const reason = await evaluate(`document.getElementById(${JSON.stringify(described)})?.textContent ?? null`);
      check(!!reason && /同名|already exists/i.test(reason ?? ""), "the duplicate reason is shown at the name", reason);
      check((await exists(create)) && (await evaluate(`[...document.querySelectorAll(${JSON.stringify(create + " .team-create-stepper input")})].map((n) => n.value).join(',')`)) === "0,2,1", "the form and its counts are kept after the duplicate");
      check((await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(create + " .team-create-name input")}) && document.activeElement.selectionEnd - document.activeElement.selectionStart`)) === "WebUI".length, "the name is focused with its text selected");
      check((snapshot(client)?.session_groups?.length ?? 0) === groupsBefore, "the duplicate created nothing");
      // Counts: clearing shows a reason and disables; an unparsable draft too.
      await setValue(`${create} .team-create-stepper input:nth-of-type(1)`, "");
      await sleep(50);
      check((await attr(`${create} [data-testid='team-create-submit']`, "disabled")) !== null && (await count(`${create} [data-testid='team-create-problem']`)) === 1, "a cleared count disables the submit with one reason", await text(`${create} [data-testid='team-create-problem']`));
      await setValue(`${create} .team-create-stepper-control input`, "25");
      await sleep(50);
      const overReason = await text(`${create} [data-testid='team-create-problem']`);
      check(!!overReason && /最多 24|cap of 24|24/.test(overReason) && (await evaluate(`document.querySelector(${JSON.stringify(create + " .team-create-stepper-control input")}).value`)) === "25", "25 stays 25 and is explained, never silently lowered", overReason);
      check((await evaluate(`document.querySelector(${JSON.stringify(create + " [data-testid='team-create-problem']")}).getBoundingClientRect().bottom <= document.querySelector(${JSON.stringify(create + " .team-create-actions")}).getBoundingClientRect().top + 1`)), "the reason sits in the fixed row above the actions");
      // Step keys from the out-of-range draft: ↓ → 24, ↑ → 23 (the cap).
      await evaluate(`document.querySelector(${JSON.stringify(create + " .team-create-stepper-control input")}).focus()`);
      const drafts = () => evaluate(`[...document.querySelectorAll(${JSON.stringify(create + " .team-create-stepper input")})].map((n) => n.value).join(',')`);
      await trustedKey("ArrowDown"); await sleep(50);
      check((await drafts()).split(",")[0] === "24", "ArrowDown from 25 goes to 24", await drafts());
      // 24 is still over the cap: ↑ is unavailable there (it would only go
      // further over); ↓ goes on one at a time.
      check((await attr(`${create} .team-create-stepper-control button:last-child`, "disabled")) !== null, "+ disabled above the cap");
      await trustedKey("ArrowUp"); await sleep(50);
      check((await drafts()).split(",")[0] === "24", "ArrowUp above the cap does nothing", await drafts());
      await trustedKey("ArrowDown"); await sleep(50);
      check((await drafts()).split(",")[0] === "23", "ArrowDown 24 → 23", await drafts());
      check((await attr(`${create} .team-create-stepper-control button:last-child`, "disabled")) !== null, "+ stays disabled at the cap (23)");
      // Rename after the duplicate: created exactly once.
      await setValue(`${create} .team-create-stepper-control input`, "0");
      check((await attr(`${create} .team-create-stepper-control button:last-child`, "disabled")) === null, "+ enabled at 0");
      const wireBefore = wire.length;
      await setValue(`${create} .team-create-name input`, "WebUI Two");
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => !(await exists(create)), "create dialog did not close after the rename");
      check(wire.slice(wireBefore).filter((f) => f.dir === "out" && f.type === "session_group_create").length === 1, "the renamed team is created exactly once", wire.slice(wireBefore).filter((f) => /group/.test(f.type)));
      check(!!group(snapshot(client), "WebUI Two"), "the renamed team exists", snapshot(client)?.session_groups?.map((x) => x.name));
    }
    let view = snapshot(client); const g = group(view, "WebUI Two");
    check(!!g, "team created", view?.session_groups?.map((x) => x.name));
    rosterCheck(view, g, ["管理员-1", "Worker-1", "Worker-2", "质安员-1"]);
    const admin = who(g, "admin"); const w2 = who(g, "worker", 2);
    check((await attr(`.session-row[data-session-id='${admin}'] button.session`, "aria-current")) === "page", "admin entered after creation");
    // The composer takes the focus once it can (the dialog's own focus
    // hand-back comes first; a new Agent's composer mounts a few frames later).
    let focusedComposer = false;
    for (let i = 0; i < 40 && !focusedComposer; i += 1) { await sleep(50); focusedComposer = (await evaluate("document.activeElement.tagName === 'TEXTAREA' || document.activeElement.isContentEditable === true")); }
    check(focusedComposer, "composer focused after creation", await evaluate("[document.activeElement.tagName, document.activeElement.isContentEditable]"));
    const block = `.session-team-block[data-team-id='${g.id}']`;
    // Members: no in-place rename, no rename/move action.
    await dblclick(`${block} .session-row[data-session-id='${w2}'] .session-name`); await sleep(150);
    check(!(await exists(`${block} .session-rename-input`)), "member not renamed in place");
    await click(`${block} .session-row[data-session-id='${w2}'] .session-more-button`); await sleep(150);
    check((await count(".session-actions-menu .session-rename-action, .session-actions-menu .session-move-action")) === 0, "no rename/move for a member");
    await key("Escape"); await sleep(100);
    // Roster edit: archive Worker-2 and add one worker in one submission.
    await browser.hover(`${block} .session-group-heading`);
    await click(`${block} .session-group-members`);
    const edit = "dialog[data-testid='team-members-dialog'][open]";
    await waitFor(() => exists(edit), "members dialog");
    check((await count(`${edit} input[type=checkbox]`)) === 3, "admin not removable");
    await domClick(`${edit} [data-session-id='${w2}'] input`);
    await setValue(`${edit} input[id$='-add-worker']`, "1");
    await domClick(`${edit} [data-testid='team-members-next']`);
    await sleep(300);
    const impact = await text(`${edit} [data-testid='team-members-confirm']`);
    check(impact.includes("Worker-2") && /归档|只读|read.only|archiv/i.test(impact ?? ""), "impact names the member and the consequence", impact);
    const resultBefore = client.inbox.length;
    await domClick(`${edit} [data-testid='team-members-submit']`);
    // The Host's typed result for this exact request is the fact; the dialog
    // closes on it alone (the roster arrives separately, before it).
    const result = await waitFor(() => client.inbox.slice(resultBefore).find((e) => e.type === "session_group_member_result"), "the Host sent no member result", 10000);
    const updateId = wire.filter((f) => f.dir === "out" && f.type === "session_group_member_update").at(-1)?.id;
    check(!!wire.find((frame) => frame.dir === "in" && frame.type === "session_group_member_result" && frame.id === updateId), "the browser received the result of its own request", { updateId, wire: wire.filter((f) => /member/.test(f.type)) });
    try { await waitFor(async () => !(await exists(edit)), "the members dialog stayed open after the Host's result", 5000); }
    catch (error) { console.log("DIALOG", await evaluate(`JSON.stringify({ error: document.querySelector(${JSON.stringify(edit + " .team-create-error")})?.textContent ?? null, open: document.querySelector(${JSON.stringify(edit)})?.open })`)); throw error; }
    check(result.group_id === g.id, "the result names the team", result);
    view = snapshot(client); const g2 = group(view, g.name);
    rosterCheck(view, g2, ["管理员-1", "Worker-1", "Worker-3", "质安员-1"]);
    check(session(view, w2)?.archived === true, "archived by the Host");
    check((await text(`${block} .session-group-count`)) === "4", "header counts active members only", await text(`${block} .session-group-count`));
    // Archived disclosure by real clicks: expand → history → collapse → reopen.
    const arch = `${block} details[data-testid='session-team-archived']`;
    check((await count(arch)) === 1, "archived listed apart");
    check((await evaluate(`document.querySelector(${JSON.stringify(arch)}).open`)) === false, "archived collapsed initially");
    await click(`${arch} > summary`);
    await waitFor(() => evaluate(`document.querySelector(${JSON.stringify(arch)}).open`), "archived did not expand");
    await sleep(300);
    check((await count(`${arch} [data-session-id='${w2}']`)) === 1, "archived row visible once expanded");
    check((await count(`${block} .session-group-list > div > .session-row[data-session-id='${w2}'], ${block} .session-group-list > div > div > .session-row[data-session-id='${w2}']`)) === 0, "archived not in the active list");
    // Read-only history of the archived member.
    await click(`${arch} [data-session-id='${w2}'] button.session`);
    await waitFor(() => evaluate(`document.querySelector('.session-row[data-session-id="${w2}"] button.session[data-archived="true"][aria-current="page"]') !== null`), "archived member not entered");
    check((await count("textarea:enabled")) === 0, "no writable composer for an archived member");
    check((await count(".chat-message-delete:enabled")) === 0, "no message deletion for an archived member");
    await click(`${arch} > summary`);
    await waitFor(() => evaluate(`!document.querySelector(${JSON.stringify(arch)}).open`), "archived did not collapse");
    check((await evaluate(`document.querySelector(${JSON.stringify(`${arch} [data-session-id="${w2}"] button.session`)}).checkVisibility() === false`)), "archived row hidden once collapsed");
    await click(`${arch} > summary`);
    await waitFor(() => evaluate(`document.querySelector(${JSON.stringify(arch)}).open`), "archived did not reopen");
    check(await evaluate(`document.querySelector(${JSON.stringify(`${arch} [data-session-id="${w2}"] button.session`)}).checkVisibility()`), "archived reopens and shows the member");
    check((await count(".session-team-block")) >= 2, "sidebar still rendered after the toggles");
    check(pageErrors.length === 0, "no page error during the archived toggles", pageErrors);
    // The New Agent dialog offers no team.
    await click(".split-button-main"); await waitFor(() => exists(".new-session-backdrop"), "new Agent dialog");
    check((await count(".session-group-choice")) === 0, "no team choice on creation");
    await key("Escape");
    console.log(`checks failed ${issues.length} ${JSON.stringify(issues)}`);
    if (issues.length) process.exitCode = 1;
  } finally {
    await browser?.close();
    client?.ws.close(); await stopHost(host);
    model.closeAllConnections(); await new Promise((r) => model.close(r));
    await rm(space, { recursive: true, force: true }).catch(() => {});
  }
}
main().then(() => process.exit(process.exitCode ?? 0)).catch((error) => { console.error("FAIL team roster (real Host):", error); process.exit(1); });
