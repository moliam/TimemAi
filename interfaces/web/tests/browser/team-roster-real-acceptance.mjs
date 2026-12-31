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
import { mkdir, mkdtemp, readFile, realpath, rm } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const chromeCandidates = [process.env.CHROME_BIN, "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable", "/usr/bin/chromium", "/usr/bin/chromium-browser"].filter(Boolean);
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
/** System text of each model request, in arrival order (never logged). */
const modelSystems = [];
/** Shape of each model request (keys and roles only), for diagnostics. */
const modelShapes = [];
const promptsE2E = process.env.TIMEM_PROMPTS_E2E === "1";
const runtimeHeading = "runtime's additional system prompt";
const rolePromptHeading = "role's additional system prompt";
const residentHead = (text, name) => text.indexOf(`\nRESIDENT DELTA: ${name}\n`);
const residentBody = (text, name) => {
  const at = residentHead(text, name);
  if (at < 0) return "";
  const tail = text.slice(at + `\nRESIDENT DELTA: ${name}\n`.length);
  const next = tail.search(/\n(?:RESIDENT DELTA: |## RUNTIME\b|<RUNTIME>)/);
  return (next < 0 ? tail : tail.slice(0, next)).trimEnd();
};
const commonStart = "The Team Lead manages the team and coordinates its work.";
const leadStart = "You lead the team. The team has one goal:";
const aestheticStart = "You are the team’s specialist in visual design and user experience.";
const workerStart = "You are a Worker on the team.";
const qualityStart = "You are the team’s specialist in quality assurance, security, and integration.";
const qualityChallenge = "You should challenge the to-be-checked results' quality in terms of comprehensiveness, performance,  compliance with user requirements, and implementation elegance.";
const qualityBatchStart = "Lead the quality improvement process efficiently.";
const customerAcceptance = "Review the result as if you were the customer paying for it. Would you be fully satisfied with what you received? If not, explain what falls short and what needs to improve before you would accept it.";
const roleStarts = { admin: leadStart, aesthetic: aestheticStart, worker: workerStart, quality: qualityStart };
function checkRuntimeRole(prompt, role) {
  const body = residentBody(prompt, runtimeHeading);
  const paragraphs = body.split("\n\n");
  const paragraphStarts = (start) => paragraphs.filter((paragraph) => paragraph.startsWith(start)).length;
  const common = role !== "admin";
  check((body.startsWith(common ? commonStart : leadStart)) && paragraphStarts(commonStart) === Number(common), `${role}: runtime guidance opens with the expected lead or common member guidance`);
  for (const [other, marker] of Object.entries(roleStarts)) {
    check(prompt.split(marker).length - 1 === Number(other === role), `${role}: runtime guidance contains only its own ${other} specialization when applicable`);
  }
  check(prompt.split(customerAcceptance).length - 1 === Number(role === "quality"), `${role}: customer acceptance paragraph is exclusive to Quality`);
  check(prompt.split(qualityChallenge).length - 1 === Number(role === "quality"), `${role}: challenge is exclusive to Quality`);
  if (role === "quality") {
    const last = paragraphs.slice(-4);
    check(last[0]?.startsWith(qualityStart) && last[1] === qualityChallenge && last[2]?.startsWith(qualityBatchStart) && last[3] === customerAcceptance, "Quality runtime guidance ends with its four ordered specialization paragraphs");
  } else if (role === "worker") {
    check(paragraphs.at(-1)?.startsWith(workerStart), "Worker specialization follows common member guidance");
  }
}
const model = createServer(async (req, res) => {
  let body = ""; for await (const chunk of req) body += chunk;
  // The capability probe is not a model turn: only turns are recorded.
  if (!body.includes("timem_capability_probe")) {
    try {
      const parsedBody = JSON.parse(body);
      const parts = [];
      if (typeof parsedBody.system === "string") parts.push(parsedBody.system);
      else if (parsedBody.system) parts.push(JSON.stringify(parsedBody.system));
      if (Array.isArray(parsedBody.messages)) for (const m of parsedBody.messages) if (m.role === "system" || m.role === "developer") parts.push(typeof m.content === "string" ? m.content : JSON.stringify(m.content));
      // The user text of the turn identifies whose request this is (a unique
      // marker per ask), so a concurrent Agent's request is never mistaken for it.
      const userMessages = Array.isArray(parsedBody.messages) ? parsedBody.messages.filter((m) => m.role === "user") : [];
      const userText = userMessages.map((m) => typeof m.content === "string" ? m.content : JSON.stringify(m.content)).join("\n");
      // The protocol may carry the resident context in the first user message
      // rather than the system slot: the "prompt text" checked below is the
      // system message plus that first user message, which is what the model
      // reads before the user's own text.
      const firstUser = userMessages[0] ? (typeof userMessages[0].content === "string" ? userMessages[0].content : JSON.stringify(userMessages[0].content)) : "";
      // The ordered text the model reads: every message in request order.
      const ordered = (Array.isArray(parsedBody.messages) ? parsedBody.messages : []).map((m) => typeof m.content === "string" ? m.content : JSON.stringify(m.content)).join("\n");
      modelSystems.push({ system: ordered, user: userText });
      modelShapes.push({ keys: Object.keys(parsedBody).slice(0, 12), roles: Array.isArray(parsedBody.messages) ? parsedBody.messages.slice(0, 3).map((m) => m.role) : null, systemType: parsedBody.system === undefined ? "none" : typeof parsedBody.system });
    } catch { modelSystems.push({ system: "", user: "" }); }
  }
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
      try { const e = JSON.parse(m.params.response.payloadData); const inner = e.event ?? e; if (/session_group|command_ack/.test(inner.type)) {
        // The prompts of a creation are recorded as shape only (which fields, how many bytes): the text itself never reaches the log.
        const shape = inner.type === "session_group_create" && inner.prompts ? { team: inner.prompts.team_system !== undefined ? new TextEncoder().encode(inner.prompts.team_system).length : null, roles: Object.fromEntries(Object.entries(inner.prompts.roles ?? {}).map(([role, entry]) => [role, { user: entry.user_system !== undefined ? new TextEncoder().encode(entry.user_system).length : null, role: entry.role_system !== undefined ? new TextEncoder().encode(entry.role_system).length : null }])) } : null;
        // The initial directory is a path the test chose itself (never a user's): recorded as sent.
        const dir = inner.type === "session_group_create" ? { dir: inner.workspace_dir ?? null } : null;
        wire.push({ dir: m.method.endsWith("Received") ? "in" : "out", type: inner.type, id: inner.request_id ?? inner.command_id, status: inner.status, error: inner.error, ...(shape ? { prompts: shape } : {}), ...(dir ? { workspace: dir.dir } : {}) });
      } } catch {}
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
    // Enter carries its text ("\r") so the browser also performs the default
    // activation of a focused control (a disclosure summary, a button).
    const base = { key: name, code: name === "Enter" ? "Enter" : name, windowsVirtualKeyCode: keyCode || code, nativeVirtualKeyCode: keyCode || code, isKeypad: false, isSystemKey: false, unmodifiedText: name === "Enter" ? "\r" : name.length === 1 ? name : undefined, text: name === "Enter" && keyCode !== 229 ? "\r" : name.length === 1 ? name : undefined };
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
  space = await mkdtemp(join(await realpath(tmpdir()), "timem-team-roster-space-"));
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
    check((await count(`${create} .team-create-fixed .team-create-role-use, ${create} .team-create-stepper .team-create-role-use`)) === 4, "each role has a one-line use, the admin too");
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
    await domClick(`${create} [data-testid="team-customize"]`);
    await setValue(`${create} .team-create-name input`, name);
    if (label === "first" && promptsE2E) {
      // Prompt markers (ASCII, distinct per field): the wire shape and every
      // read-back are asserted by byte length / marker, never by printing.
      // Open each panel in place (the team name's and the roles' toggles).
      for (const key of ["team", "admin", "worker", "quality", "aesthetic"]) await domClick(`${create} [data-testid='team-create-prompt-${key}']`);
      await sleep(120);
      const panel = (key) => `${create} [data-testid='team-create-prompt-${key}-panel']`;
      await setValue(`${panel("team")} textarea`, "TEAM-MARK");
      await setValue(`${panel("admin")} label:nth-of-type(1) textarea`, "ADMIN-U");
      await setValue(`${panel("admin")} label:nth-of-type(2) textarea`, "ADMIN-R");
      await setValue(`${panel("worker")} label:nth-of-type(2) textarea`, "WORKER-R");
      await setValue(`${panel("quality")} label:nth-of-type(1) textarea`, "QUALITY-U");
      // aesthetic stays at its count 0 with a draft: kept, not sent.
      await setValue(`${panel("aesthetic")} label:nth-of-type(1) textarea`, "AESTH-U-DRAFT");
      const wireBeforeCreate = wire.length;
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => !(await exists(create)), "first WebUI not created");
      await sleep(300);
      const sent = wire.slice(wireBeforeCreate).find((f) => f.dir === "out" && f.type === "session_group_create");
      check(!!sent?.prompts, "the creation carried prompts", sent);
      check(sent?.prompts?.team === 9 && sent?.prompts?.roles?.admin?.user === 7 && sent?.prompts?.roles?.admin?.role === 7 && sent?.prompts?.roles?.worker?.role === 8 && sent?.prompts?.roles?.quality?.user === 9, "the prompts went as typed, by byte length", sent?.prompts);
      check(sent?.prompts?.roles && !("aesthetic" in sent.prompts.roles) && sent.prompts.roles.worker?.user === null && sent.prompts.roles.quality?.role === null, "a zero-count role and empty texts are not sent", sent?.prompts?.roles);
      const g0 = group(snapshot(client), "WebUI");
      const admin0 = who(g0, "admin"); const worker0 = who(g0, "worker", 1); const quality0 = who(g0, "quality");
      // Read-back through the existing per-Agent slot and team prompt.
      const userPromptOf = async (sessionId) => { const r = await command(client, "session_system_prompt_get", { session_id: sessionId }); return (await r((e) => e.type === "session_system_prompt_result" && e.session_id === sessionId))?.text; };
      check((await userPromptOf(admin0)) === "ADMIN-U", "the admin's own slot holds its user system prompt");
      check((await userPromptOf(worker0)) === "", "a member without a user system prompt has an empty slot");
      check((await userPromptOf(quality0)) === "QUALITY-U", "the quality member's slot holds its user system prompt");
      const teamPrompt = await command(client, "session_group_system_prompt_get", { session_id: admin0, group_id: g0.id });
      check((await teamPrompt((e) => e.type === "session_group_system_prompt_result" && e.group_id === g0.id))?.text === "TEAM-MARK", "the team prompt is the Host's team-wide source");
      // Inspect the actual runtime and stored prompts as separate Resident sections.
      const ask = async (sessionId, label) => {
        const before = modelSystems.length;
        const r = await command(client, "turn_submit", { session_id: sessionId, text: `ping ${label}` });
        await r((e) => e.type === "turn_completed" || e.type === "turn_finished" || e.type === "session_turn_finished" || /turn_(completed|finished)/.test(e.type), "turn did not finish");
        const marker = `ping ${label}`;
        const mine = await waitFor(() => modelSystems.slice(before).find((entry) => entry.user.includes(marker) && entry.system.length > 0), "the model received no request for this turn", 10000);
        return mine.system;
      };
      const adminSystem = await ask(admin0, "admin");
      checkRuntimeRole(adminSystem, "admin");
      const headRuntime = residentHead(adminSystem, runtimeHeading);
      const headRole = residentHead(adminSystem, rolePromptHeading);
      const skillsHead = residentHead(adminSystem, "skills");
      check(headRole > headRuntime && headRole < skillsHead && residentBody(adminSystem, rolePromptHeading) === "ADMIN-R", "the stored role system prompt is its own Resident section after the runtime guidance", { headRole, skillsHead });
      check(residentHead(adminSystem, "user's additional system prompt") >= 0 && adminSystem.includes("ADMIN-U") && residentHead(adminSystem, "team's additional system prompt") > residentHead(adminSystem, "user's additional system prompt") && adminSystem.includes("TEAM-MARK"), "the user slot and then the team prompt reach the model too");
      const workerSystem = await ask(worker0, "worker");
      checkRuntimeRole(workerSystem, "worker");
      check(residentBody(workerSystem, rolePromptHeading) === "WORKER-R" && !workerSystem.includes("ADMIN-R") && !workerSystem.includes("ADMIN-U") && !workerSystem.includes("QUALITY-U"), "a worker receives its own stored role prompt only, never another member's", { hasWorkerRole: workerSystem.includes("WORKER-R"), adminRoleLeak: workerSystem.includes("ADMIN-R"), adminUserLeak: workerSystem.includes("ADMIN-U") });
      const qualitySystem = await ask(quality0, "quality");
      checkRuntimeRole(qualitySystem, "quality");
      check(qualitySystem.includes("QUALITY-U") && !qualitySystem.includes("WORKER-R") && !qualitySystem.includes("ADMIN-R"), "the quality member receives its user prompt and no other member's prompts");
      check(modelSystems.every((entry) => !entry.system.includes("AESTH-U-DRAFT") && !entry.user.includes("AESTH-U-DRAFT")), "a zero-count role's draft never reaches any model request");
      // Restart the Host on the same space: the prompts persist.
      client.ws.close(); await stopHost(host); host = null;
      host = await startHost(binary, space); client = clientFor(host); await client.open(); await ownHost(client, space);
      await waitFor(() => hostRestored(client.inbox), "Host restore after restart did not finish", 90000);
      check((await userPromptOf(admin0)) === "ADMIN-U", "the admin's user system prompt survives a restart");
      const adminSystem2 = await ask(admin0, "admin-after-restart");
      checkRuntimeRole(adminSystem2, "admin");
      check(residentBody(adminSystem2, rolePromptHeading) === "ADMIN-R" && residentHead(adminSystem2, rolePromptHeading) > residentHead(adminSystem2, runtimeHeading), "the role system prompt survives a restart, in the same place");
      const workerSystem2 = await ask(worker0, "worker-after-restart");
      checkRuntimeRole(workerSystem2, "worker");
      check(residentBody(workerSystem2, rolePromptHeading) === "WORKER-R" && !workerSystem2.includes("ADMIN-R"), "a worker's role prompt survives a restart without leaking the admin's");
      // Re-enter the team's admin in the browser (the restart reloaded the page).
      await waitFor(async () => (await count(".session-team-block")) >= 1, "teams not listed after restart");
      continue;
    }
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
      const focusState = await evaluate(`(() => { const a = document.activeElement; return { tag: a?.tagName, cls: a?.className, inDialog: !!a?.closest("dialog.team-create"), sel: a?.selectionEnd - a?.selectionStart, value: a?.value }; })()`);
      check((await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(create + " .team-create-name input")})`)) && focusState.sel === "WebUI".length, "the name is focused with its text selected", focusState);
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
      // The dialog closes on the typed result; the roster projection can land
      // a frame later on this socket. Wait for the Host's list, not a timer.
      await waitFor(async () => !!group(snapshot(client), "WebUI Two"), "the renamed team must appear in the Host's list");
      check(!!group(snapshot(client), "WebUI Two"), "the renamed team exists", snapshot(client)?.session_groups?.map((x) => x.name));
    }
    // The creation result names the admin first; the other members' Sessions
    // arrive as their own events. Wait for the Host's facts, not for a timer.
    await waitFor(async () => { const v = snapshot(client); const g0 = group(v, "WebUI Two"); return !!g0 && live(g0).length === 4 && live(g0).every((m) => session(v, m.session_id)); }, "every created member's Session is projected");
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
    // No role badge under a member's name, for every role alike (the Host
    // already names the member by role); the role is spoken and in the tooltip.
    check((await count(`${block} .session-team-role`)) === 0, "no role badge under a member's name");
    {
      const rows = await evaluate(`[...document.querySelectorAll(${JSON.stringify(block + " .session-row")})].map((row) => { const identity = row.querySelector('.session-identity'); const name = row.querySelector('.session-name'); return { id: row.dataset.sessionId, nameLines: identity ? identity.children.length : -1, firstIsName: identity?.firstElementChild?.classList.contains('session-name') ?? false, text: name?.textContent ?? null, badges: identity ? [...identity.querySelectorAll('span')].filter((n) => !n.classList.contains('session-name')).map((n) => n.className) : [] }; })`);
      check(rows.length >= 4 && rows.every((row) => row.firstIsName && row.badges.length === 0), "every member row is one name line with no badge, admin and workers alike", rows);
      const adminRow = rows.find((row) => row.id === admin); const workerRow = rows.find((row) => row.id === w2);
      check(adminRow?.nameLines === workerRow?.nameLines, "the admin's row and a worker's row have the same line count", { adminRow, workerRow });
      const adminTitle = await attr(`${block} .session-row[data-session-id='${admin}'] button.session`, "title");
      const adminDesc = await attr(`${block} .session-row[data-session-id='${admin}'] button.session`, "aria-description");
      check(!!adminTitle && adminTitle.includes(adminRow.text) && /管理员|Admin/.test(adminTitle) && !!adminDesc && /管理员|Admin/.test(adminDesc), "the admin's role is still in its tooltip and spoken description", { adminTitle, adminDesc });
    }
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
    // The confirmation names the action on the member and promises the
    // consequence (rxtjar wording); the state wording comes only after submit.
    const expectedImpact = language === "zh"
      ? ["将 Worker-2 移出团队", "移出团队会停止所选 Agent 的工作。聊天记录会保留，只能查看，不能继续向这些 Agent 发送消息。"]
      : ["Remove Worker-2 from the team", "Removing the selected Agents from the team stops their work. You can still view their chat history, but you can no longer send them messages."];
    check(expectedImpact.every((line) => (impact ?? "").includes(line)), "impact names the member being removed and the consequence", { language, impact });
    const resultBefore = client.inbox.length;
    await domClick(`${edit} [data-testid='team-members-submit']`);
    // The Host's typed result for this exact request is the fact; the dialog
    // closes on it alone (the roster arrives separately, before it).
    const result = await waitFor(() => client.inbox.slice(resultBefore).find((e) => e.type === "session_group_member_result"), "the Host sent no member result", 10000);
    const updateId = wire.filter((f) => f.dir === "out" && f.type === "session_group_member_update").at(-1)?.id;
    // The browser's own WebSocket frame is reported by CDP asynchronously
    // after the Host sent it: wait for it (bounded), then assert.
    let browserResult = null;
    try { browserResult = await waitFor(() => wire.find((frame) => frame.dir === "in" && frame.type === "session_group_member_result" && frame.id === updateId) ?? null, "the browser's result frame", 5000); } catch {}
    check(!!browserResult, "the browser received the result of its own request", { updateId, wire: wire.filter((f) => /member/.test(f.type)) });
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
    check((await count(`${arch} [data-session-id='${w2}'] .session-archived-mark`)) === 1 && (await count(`${arch} .session-team-role`)) === 0, "an archived member keeps its archived mark and has no role badge");
    // After the Host applied the edit the row reads the removed state and
    // the read-only chat-history consequence in its spoken description.
    const mark = (await text(`${arch} [data-session-id='${w2}'] .session-archived-mark`)) ?? "";
    const described = (await attr(`${arch} [data-session-id='${w2}'] button.session`, "aria-description")) ?? "";
    const stateWording = language === "zh" ? "已移出团队" : "Removed from team";
    const readOnlyWording = language === "zh" ? "聊天记录只读" : "chat history read-only";
    check(mark === stateWording, "the removed member's row shows the removed state", { language, mark });
    check(described.includes(`${stateWording}，${readOnlyWording}`) || described.includes(`${stateWording}, ${readOnlyWording}`), "the removed member's description states the read-only history", { language, described });
    check((await count(`${block} .session-group-tracks > .session-row[data-session-id='${w2}']`)) === 0, "archived not in the active list");
    // Read-only history of the archived member.
    await click(`${arch} [data-session-id='${w2}'] button.session`);
    await waitFor(() => evaluate(`document.querySelector('.session-row[data-session-id="${w2}"] button.session[data-archived="true"][aria-current="page"]') !== null`), "archived member not entered");
    check((await count("textarea:enabled")) === 0, "no writable composer for an archived member");
    check((await count(".chat-message-delete:enabled")) === 0, "no message deletion for an archived member");
    // The pointer press and release must land on the same summary; entering the
    // archived member just before can still be re-laying out the sidebar, so a
    // click that did not toggle is repeated once (the fact asserted is the
    // collapse, not the click count).
    for (let attempt = 0; attempt < 2 && (await evaluate(`document.querySelector(${JSON.stringify(arch)}).open`)); attempt++) {
      await sleep(250);
      await click(`${arch} > summary`);
      await sleep(300);
    }
    try { await waitFor(() => evaluate(`!document.querySelector(${JSON.stringify(arch)}).open`), "archived did not collapse", 3000); }
    catch (error) {
      // Diagnostic: what the click actually hit (the disclosure may have
      // moved under the pointer between measuring and pressing).
      console.log("ARCHIVED", await evaluate(`(() => { const d = document.querySelector(${JSON.stringify(arch)}); const s = d.querySelector('summary'); const r = s.getBoundingClientRect(); const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return JSON.stringify({ open: d.open, rect: [r.left, r.top, r.width, r.height], hit: hit ? hit.tagName + "." + hit.className : null, inSummary: hit ? s.contains(hit) : false, active: document.querySelector('.session-row[data-archived="true"][aria-current="page"]') !== null, viewport: [innerWidth, innerHeight] }); })()`));
      throw error;
    }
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
    // Prompts in place: one "Prompts" toggle beside the team name and beside
    // each role's count (the admin too), all closed by default; a toggle
    // opens only its own two fields under it; drafts are kept when closed;
    // byte counts; a zero-count role keeps its draft but says it is not sent.
    {
      await click(".session-create-actions .split-button-arrow");
      await waitFor(() => exists(".split-button-menu"), "split menu");
      await click(".split-button-menu [role='menuitem']:last-child");
      await waitFor(() => exists(create), "create dialog");
      const toggle = (key) => `${create} [data-testid='team-create-prompt-${key}']`;
      const panel = (key) => `${create} [data-testid='team-create-prompt-${key}-panel']`;
      check((await count(`${create} .team-create-prompt-toggle`)) === 5, "five prompt toggles: the team name and each of the four roles", await count(`${create} .team-create-prompt-toggle`));
      check((await count(`${create} .team-create-prompt-panel`)) === 0 && (await count(`${create} textarea`)) === 0, "closed by default: no prompt field is on screen");
      check((await count(`${create} [data-testid='team-create-prompts-total']`)) === 0, "no prompts total line while nothing is open or filled");
      check((await Promise.all(["team", "admin", "aesthetic", "worker", "quality"].map((key) => attr(toggle(key), "aria-expanded")))).every((v) => v === "false"), "every toggle reports collapsed");
      // Each toggle has its own accessible name naming its owner.
      const names = await Promise.all(["team", "admin", "aesthetic", "worker", "quality"].map((key) => attr(toggle(key), "aria-label")));
      check(new Set(names).size === 5 && names.every((n) => !!n && /提示词|Prompts/.test(n)), "each toggle is named after what it belongs to", names);
      // The team toggle sits beside the name; a role's beside its count.
      const beside = await evaluate(`(() => { const r = (sel) => document.querySelector(sel).getBoundingClientRect(); const name = r(${JSON.stringify(create + " .team-create-name input")}); const team = r(${JSON.stringify(toggle("team"))}); return { teamRightOfName: team.left >= name.right - 1, teamSameRow: Math.abs(team.top + team.height / 2 - (name.top + name.height / 2)) < 20, nameRight: name.right, toggleLeft: team.left }; })()`);
      check(beside.teamRightOfName && beside.teamSameRow, "the team toggle sits beside the team name", beside);
      // One light note is always visible under the title, above the team name,
      // without opening anything: what the preset prompts are for and that
      // custom ones can be added. Nothing else is shown by default.
      const noteSel = `${create} [data-testid='team-create-note']`;
      // The wording itself is not bound here (a source-string assertion would
      // only freeze the copy); it is checked once by eye in both languages.
      check((await count(noteSel)) === 1 && (await text(noteSel)).trim().length > 0, "one note is present by default", await count(noteSel));
      // The bottom hint of the form stays as it was, apart from the new note.
      check((await evaluate(`(() => { const hints = [...document.querySelectorAll(${JSON.stringify(create + " .team-create-body .team-create-hint")})]; return hints.length >= 2 && hints[0].hasAttribute("data-testid") && hints.at(-1).textContent.trim().length > 0 && !hints.at(-1).hasAttribute("data-testid"); })()`)), "the note is first in the body and the form's own bottom hint is still last", await count(`${create} .team-create-hint`));
      for (const [w, h, tag] of [[1440, 1000, "desktop"], [320, 480, "320"]]) {
        await viewport(w, h); await sleep(150);
        const n = await evaluate(`(() => {
          const dialog = document.querySelector(${JSON.stringify(create)});
          const note = dialog.querySelector("[data-testid='team-create-note']");
          const body = dialog.querySelector(".team-create-body");
          const title = dialog.querySelector("h2");
          const name = dialog.querySelector(".team-create-name input");
          const r = (el) => el.getBoundingClientRect();
          const nr = r(note), br = r(body), tr = r(title), mr = r(name);
          const style = getComputedStyle(note);
          return { belowTitle: nr.top >= tr.bottom, aboveName: nr.bottom <= mr.top, inBody: nr.top >= br.top - 0.5 && nr.bottom <= br.bottom + 0.5, inBodyX: nr.left >= br.left - 0.5 && nr.right <= br.right + 0.5, noOverflowX: note.scrollWidth <= note.clientWidth + 1 && body.scrollWidth <= body.clientWidth + 1, visible: style.visibility === "visible" && style.display !== "none" && nr.height > 0, bodyHeight: Math.round(br.height), nameInDialog: mr.bottom <= r(dialog).bottom };
        })()`);
        check(n.visible && n.belowTitle && n.aboveName && n.inBody && n.inBodyX && n.noOverflowX, `${tag}: the note shows under the title and above the name without overflowing`, n);
        check(n.nameInDialog, `${tag}: the name input stays inside the dialog with the note above it`, n);
      }
      await viewport(1440, 1000); await sleep(100);
      await domClick(`${create} [data-testid="team-customize"]`);
      // Real layout at 1440 and at 320 (both languages): the name input and
      // its toggle never overlap; in every role row the stepper and its toggle
      // share one line, the toggle never alone at the left edge.
      const layout = async (label) => evaluate(`(() => {
        const rect = (el) => el.getBoundingClientRect();
        const sameRow = (a, b) => Math.abs(a.top + a.height / 2 - (b.top + b.height / 2)) < Math.max(a.height, b.height) / 2;
        const name = rect(document.querySelector(${JSON.stringify(create + " .team-create-name input")}));
        const team = rect(document.querySelector(${JSON.stringify(toggle("team"))}));
        const overlap = name.right > team.left + 0.5 && name.left < team.right && name.bottom > team.top && name.top < team.bottom;
        const labelEl = document.querySelector(${JSON.stringify(create + " .team-create-name")});
        const labelOverflow = labelEl.scrollWidth - labelEl.clientWidth;
        const adminRow = document.querySelector(${JSON.stringify(create + " [data-testid='team-create-admin-fixed']")});
        const adminToggle = rect(document.querySelector(${JSON.stringify(toggle("admin"))}));
        const adminRowRect = rect(adminRow);
        const rows = [...document.querySelectorAll(${JSON.stringify(create + " .team-create-stepper")})].map((row) => { const control = rect(row.querySelector(".team-create-stepper-control")); const tg = rect(row.querySelector(".team-create-prompt-toggle")); const use = row.querySelector(".team-create-role-use"); return { sameRow: sameRow(control, tg), toggleRightOfControl: tg.left >= control.right - 1, useAbove: use.getBoundingClientRect().bottom <= Math.min(control.top, tg.top) + 1 }; });
        return { overlap, labelOverflow, teamSameRow: sameRow(name, team), adminToggleInsideRow: adminToggle.left >= adminRowRect.left && adminToggle.right <= adminRowRect.right + 1, rows };
      })()`);
      for (const [w, h, tag] of [[1440, 1000, "desktop"], [320, 480, "320"]]) {
        await viewport(w, h); await sleep(150);
        const l = await layout(tag);
        check(!l.overlap && l.labelOverflow <= 1 && l.teamSameRow, `${tag}: the name input and its toggle do not overlap and share the row`, l);
        check(l.rows.length === 3 && l.rows.every((row) => row.sameRow && row.toggleRightOfControl && row.useAbove), `${tag}: every role keeps its stepper and toggle on one line under its use line`, l.rows);
        check(l.adminToggleInsideRow, `${tag}: the admin's toggle stays inside its row`, l.adminToggle);
      }
      await viewport(1440, 1000); await sleep(100);
      const groupsBefore = snapshot(client)?.session_groups?.length ?? 0;
      await setValue(`${create} .team-create-name input`, "InlineDraft");
      // Keyboard: Tab reaches the team toggle; Enter opens only the team field.
      await evaluate(`document.querySelector(${JSON.stringify(toggle("team"))}).focus()`);
      check((await focused())[1] === "team-create-prompt-toggle", "the toggle takes the focus", await focused());
      await trustedKey("Enter"); await sleep(120);
      check((await attr(toggle("team"), "aria-expanded")) === "true" && (await count(panel("team"))) === 1 && (await count(`${panel("team")} textarea`)) === 1, "Enter on the team toggle opens the team prompt alone");
      check((await count(`${create} .team-create-prompt-panel`)) === 1, "no other panel opened");
      await setValue(`${panel("team")} textarea`, "团队公共提示"); await sleep(80);
      check((await text(`${panel("team")} .team-create-prompt-bytes`)) === T("18 / 8192 字节", "18 / 8192 bytes"), "bytes are counted in UTF-8 (CJK = 3 bytes each)", await text(`${panel("team")} .team-create-prompt-bytes`));
      // A role: opens only its own two fields, under its own count.
      await domClick(toggle("admin")); await sleep(120);
      check((await count(`${panel("admin")} textarea`)) === 2 && (await count(`${create} .team-create-prompt-panel`)) === 2, "a role toggle opens its own two fields only", await count(`${create} .team-create-prompt-panel`));
      const hints = await evaluate(`[...document.querySelectorAll(${JSON.stringify(`${panel("admin")} .team-create-role-use`)})].map((n) => n.textContent)`);
      check(hints.length === 2 && /各得一份|gets a copy/.test(hints[0]) && /创建后不可修改|Not editable after creation/.test(hints[1]), "the two fields say what they do and whether they can change", hints);
      // The admin panel sits under the admin's row, not under the name.
      // The admin's panel is part of its row (it widens the row, as a role's
      // panel widens the stepper's grid area), under the count line.
      const under = await evaluate(`(() => { const panel = document.querySelector(${JSON.stringify(panel("admin"))}).getBoundingClientRect(); const row = document.querySelector(${JSON.stringify(create + " [data-testid='team-create-admin-fixed']")}).getBoundingClientRect(); const count = document.querySelector(${JSON.stringify(create + " .team-create-fixed-count")}).getBoundingClientRect(); const tg = document.querySelector(${JSON.stringify(toggle("admin"))}).getBoundingClientRect(); return { belowCount: panel.top >= count.bottom - 1, toggleBesideCount: Math.abs(tg.top + tg.height / 2 - (count.top + count.height / 2)) < 12 && tg.left >= count.right - 1, insideRow: panel.left >= row.left - 1 && panel.right <= row.right + 1 }; })()`);
      check(under.belowCount && under.insideRow, "the admin's panel opens under its count line, inside its row", under);
      check(under.toggleBesideCount, "the admin's toggle sits beside its fixed count on one line", under);
      await setValue(`${panel("admin")} label:nth-of-type(1) textarea`, "ADMIN-USER-MARK");
      await setValue(`${panel("admin")} label:nth-of-type(2) textarea`, "ADMIN-ROLE-MARK");
      await domClick(toggle("worker")); await sleep(100);
      await setValue(`${panel("worker")} label:nth-of-type(2) textarea`, "WORKER-ROLE-MARK");
      await domClick(toggle("aesthetic")); await sleep(100);
      await setValue(`${panel("aesthetic")} label:nth-of-type(1) textarea`, "AESTH-USER-MARK");
      // aesthetic's count to 0: its group says the draft is kept but not sent.
      await setValue(`${create} .team-create-stepper input`, "0"); await sleep(80);
      check((await count(`${panel("aesthetic")} .team-create-prompt-zero`)) === 1, "a role at 0 says its draft is kept and not submitted", await text(`${panel("aesthetic")} .team-create-prompt-zero`));
      // Close and reopen: drafts kept; the panel is gone while closed.
      await domClick(toggle("worker")); await sleep(80);
      check((await count(panel("worker"))) === 0, "closing removes the panel");
      await domClick(toggle("worker")); await sleep(80);
      check((await evaluate(`document.querySelector(${JSON.stringify(`${panel("worker")} label:nth-of-type(2) textarea`)}).value`)) === "WORKER-ROLE-MARK", "reopening keeps the draft");
      check((await count(`${create} [data-testid='team-create-prompts-total']`)) === 1, "the total line shows while panels are open");
      // Over the item cap (ASCII): the field is marked, the reason names it,
      // the submit is disabled; the open panel stays.
      await setValue(`${panel("worker")} label:nth-of-type(1) textarea`, "x".repeat(8193)); await sleep(80);
      check((await attr(`${panel("worker")} label:nth-of-type(1) textarea`, "aria-invalid")) === "true" && (await attr(`${create} [data-testid='team-create-submit']`, "disabled")) !== null, "an over-8 KiB prompt marks its field and disables the submit", await text(`${create} [data-testid='team-create-problem']`));
      check((await text(`${create} [data-testid='team-create-problem']`))?.includes(T("Worker", "Worker")) === true, "the reason names the oversized field", await text(`${create} [data-testid='team-create-problem']`));
      await setValue(`${panel("worker")} label:nth-of-type(1) textarea`, ""); await sleep(80);
      // The team prompt over the cap (CJK: 9000 bytes) names the team field;
      // a closed panel with an over-cap field opens itself.
      await domClick(toggle("team")); await sleep(80);
      check((await count(panel("team"))) === 0, "the team panel is closed");
      await domClick(toggle("team")); await sleep(80);
      await setValue(`${panel("team")} textarea`, "字".repeat(3000)); await sleep(80);
      await domClick(toggle("team")); await sleep(80);
      check((await count(panel("team"))) === 0, "the team panel closes on request even with an over-cap draft");
      await domClick(toggle("team")); await sleep(80);
      check((await attr(`${panel("team")} textarea`, "aria-invalid")) === "true" && (await text(`${create} [data-testid='team-create-problem']`))?.includes(T("团队公共提示", "Team prompt")) === true, "an over-cap team prompt marks the team field and names it", await text(`${create} [data-testid='team-create-problem']`));
      check((await attr(`${create} [data-testid='team-create-submit']`, "disabled")) !== null, "the over-cap team prompt disables the submit");
      await setValue(`${panel("team")} textarea`, "团队公共提示"); await sleep(80);
      check((await attr(`${create} [data-testid='team-create-submit']`, "disabled")) === null, "the submit is enabled again once every prompt fits");
      // Narrow screen: the panels fit and their text areas are usable.
      await viewport(320, 480); await sleep(150);
      const fits = await evaluate(`(() => { const d = document.querySelector(${JSON.stringify(create)}); const ta = document.querySelector(${JSON.stringify(`${panel("admin")} textarea`)}); const tg = document.querySelector(${JSON.stringify(toggle("admin"))}); const r = ta.getBoundingClientRect(); const dr = d.getBoundingClientRect(); const tr = tg.getBoundingClientRect(); return { inDialog: r.left >= dr.left && r.right <= dr.right + 1, w: r.width, toggleIn: tr.left >= dr.left && tr.right <= dr.right + 1, toggleH: tr.height }; })()`);
      check(fits.inDialog && fits.w >= 180 && fits.toggleIn && fits.toggleH >= 24, "at 320 the panels and toggles fit the dialog", fits);
      await viewport(1440, 1000); await sleep(100);
      // Cancel: nothing created; the drafts die with the dialog.
      await key("Escape"); await sleep(200);
      check(!(await exists(create)) && (snapshot(client)?.session_groups?.length ?? 0) === groupsBefore, "cancel after filling prompts creates nothing");
      check((await focused())[1] === "split-button-arrow", "focus returns to the entry after the prompts cancel", await focused());
    }
    // Initial workspace directory: empty by default (the Host's default, as
    // before, and nothing is sent); a picked or typed path goes as typed and
    // every member created now starts there; a refused directory is explained
    // at the field with every draft kept and nothing half-built; clearing
    // returns to the default. The directory is a synthetic one with spaces and
    // Chinese in its name; nothing of the real environment is touched.
    {
      const dirPath = join(space, "项目 目录 with spaces");
      await mkdir(dirPath, { recursive: true });
      // A standalone Agent already working there puts the directory among the suggestions.
      // (created directly in that directory: the suggestion list is derived from the Agents' current directories)
      await command(client, "session_create", { display_name: "目录侦察", workspace_dir: dirPath, model_endpoint_id: "roster" });
      await waitFor(() => (snapshot(client)?.sessions ?? []).some((s) => s.display_name === "目录侦察" && s.current_dir === dirPath), "scout session in the synthetic directory");
      const open = async () => { await click(".session-create-actions .split-button-arrow"); await waitFor(() => exists(".split-button-menu"), "split menu"); await click(".split-button-menu [role='menuitem']:last-child"); await waitFor(() => exists(create), "create dialog"); await sleep(150); };
      const dirInput = `${create} [data-testid='team-create-workspace'] input`;
      const clearBtn = `${create} [data-testid='team-create-workspace'] .team-create-workspace-clear`;
      const groupsN = () => snapshot(client)?.session_groups?.length ?? 0;
      await open();
      check((await count(`${create} [data-testid='team-create-workspace']`)) === 1 && (await evaluate(`document.querySelector(${JSON.stringify(dirInput)}).value`)) === "" && !(await exists(clearBtn)), "the directory field is empty by default with no clear button", await evaluate(`document.querySelector(${JSON.stringify(dirInput)}).value`));
      // The field sits under the name row and above the role summary, in the body's flow.
      const order = await evaluate(`(() => { const q = (sel) => document.querySelector(${JSON.stringify(create)}).querySelector(sel).getBoundingClientRect(); return { workspaceBelowName: q("[data-testid='team-create-workspace']").top >= q(".team-create-name-row").bottom - 1, rolesBelowWorkspace: q("[data-testid='team-role-summary']").top >= q("[data-testid='team-create-workspace']").bottom - 1 }; })()`);
      check(order.workspaceBelowName && order.rolesBelowWorkspace, "the directory sits under the team name and above the roles", order);
      // The suggestions list names the synthetic directory; picking it fills the field and shows the clear button.
      const items = await evaluate(`[...document.querySelectorAll(${JSON.stringify(`${create} .team-create-workspace-list .session-workspace-item`)})].map((b) => b.title)`);
      check(items.includes(dirPath), "the suggestions include the directory in use by an Agent", items);
      await click(`${create} .team-create-workspace-list .session-workspace-item[title=${JSON.stringify(dirPath)}]`); await sleep(100);
      check((await evaluate(`document.querySelector(${JSON.stringify(dirInput)}).value`)) === dirPath && (await exists(clearBtn)), "picking a suggestion fills the field and offers the clear button");
      await setValue(`${create} .team-create-name input`, "目录队"); await sleep(80);
      // Clearing only resets the directory: the name draft stays.
      await domClick(clearBtn); await sleep(80);
      check((await evaluate(`document.querySelector(${JSON.stringify(dirInput)}).value`)) === "" && !(await exists(clearBtn)) && (await evaluate(`document.querySelector(${JSON.stringify(`${create} .team-create-name input`)}).value`)) === "目录队", "clearing empties the directory only; the name draft stays");
      // A relative path is refused by the Host before anything is created; the field is marked, the reason shown, the drafts kept.
      const before0 = groupsN(); const members0 = snapshot(client).sessions.length;
      await setValue(dirInput, "relative/dir"); await sleep(80);
      const c0 = wire.filter((f) => f.dir === "out" && f.type === "session_group_create").length;
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => (await attr(dirInput, "aria-invalid")) === "true", "relative directory refused at the field");
      await sleep(300);
      const refused = wire.filter((f) => f.dir === "in" && f.type === "command_ack" && f.status === "rejected").at(-1);
      check(refused?.error === "workspace_must_be_absolute", "the Host refuses a relative path with its own code", refused);
      check(groupsN() === before0 && snapshot(client).sessions.length === members0 && !(await exists("[data-testid='team-entered-notice']")), "a refused directory creates nothing: no team, no member");
      check((await text(`${create} .team-create-error`))?.includes(T("绝对路径", "absolute")) === true, "the reason is shown in the page language", await text(`${create} .team-create-error`));
      check((await attr(dirInput, "aria-invalid")) === "true" && (await attr(dirInput, "aria-describedby")) !== null, "the field is marked and described by the reason");
      check((await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(dirInput)})`)) === true, "the refused directory field takes the focus");
      check((await evaluate(`document.querySelector(${JSON.stringify(dirInput)}).value`)) === "relative/dir" && (await evaluate(`document.querySelector(${JSON.stringify(`${create} .team-create-name input`)}).value`)) === "目录队", "the drafts survive the refusal");
      // The synthetic directory (spaces and Chinese): sent as typed, every member starts there.
      await setValue(dirInput, dirPath); await sleep(80);
      await domClick(`${create} [data-testid='team-create-submit']`);
      await waitFor(async () => !(await exists(create)), "create dialog closes after the directory creation");
      await sleep(300);
      const sent = wire.filter((f) => f.dir === "out" && f.type === "session_group_create").at(-1);
      check(sent?.workspace === dirPath, "the directory goes as typed (not trimmed into another path)", sent);
      const v1 = snapshot(client); const g1 = group(v1, "目录队");
      check(!!g1, "the team with the directory was created", v1?.session_groups?.map((x) => x.name));
      const dirs1 = g1 ? live(g1).map((m) => ({ role: m.role, dir: session(v1, m.session_id)?.current_dir })) : [];
      check(dirs1.length === 4 && dirs1.every((d) => d.dir === dirPath), "every member created now, admin and all three roles, starts in the chosen directory", dirs1);
      // Narrow screen: the directory row fits; the clear button is a 24px+ target.
      await open();
      await setValue(dirInput, dirPath); await sleep(100);
      for (const [w, h, tag] of [[1440, 1000, "desktop"], [320, 480, "320"]]) {
        await viewport(w, h); await sleep(150);
        const l = await evaluate(`(() => { const r = (el) => el.getBoundingClientRect(); const input = r(document.querySelector(${JSON.stringify(dirInput)})); const clear = r(document.querySelector(${JSON.stringify(clearBtn)})); const block = r(document.querySelector(${JSON.stringify(`${create} [data-testid='team-create-workspace']`)}) && document.querySelector(${JSON.stringify(`${create} [data-testid='team-create-workspace']`)})); const body = document.querySelector(${JSON.stringify(`${create} .team-create-body`)}); return { noOverlap: input.right <= clear.left + 0.5 || input.bottom <= clear.top, clearSize: [clear.width, clear.height], inputInsideBlock: input.left >= block.left - 0.5 && input.right <= block.right + 0.5, inputW: input.width, fitsX: body.scrollWidth <= body.clientWidth + 1, inDialog: block.bottom <= r(document.querySelector(${JSON.stringify(create)})).bottom }; })()`);
        check(l.noOverlap && l.clearSize[0] >= 24 && l.clearSize[1] >= 24 && l.inputInsideBlock && l.inputW >= 180 && l.fitsX, `${tag}: the directory input and its clear button fit without overflow`, l);
      }
      await viewport(1440, 1000); await sleep(100);
      await key("Escape"); await sleep(200);
      check(!(await exists(create)), "cancel after choosing a directory creates nothing");
    }
    // Custom roles go through the same modal and real Host as presets.
    {
      await click(".session-create-actions .split-button-arrow");
      await waitFor(() => exists(".split-button-menu"), "split menu");
      await click(".split-button-menu [role='menuitem']:last-child");
      await waitFor(() => exists(create), "custom role dialog");
      const customize = `${create} [data-testid="team-customize"]`;
      const role = `${create} .team-custom-role`;
      const field = (f) => `${role} [id$="-${f}"]`;
      const teamName = `${create} .team-create-name input`;
      const submit = `${create} [data-testid="team-create-submit"]`;
      check((await attr(customize, "aria-expanded")) === "false", "role configuration starts collapsed");
      await setValue(teamName, "WebUI"); // duplicate; must round-trip through Host
      await viewport(320, 690); await sleep(300);
      await click(customize);
      await click(`${create} .team-role-add`);
      check(await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(field("name"))})`), "new role focuses name");
      check((await attr(submit, "disabled")) !== null, "missing required role values block create");
      await setValue(field("name"), "ResearchCoordinatorLong");
      await setValue(field("duty"), "SHARED-DUTY-TEXT");
      await setValue(field("guidance"), "PRIVATE-GUIDANCE-TEXT");
      for (const theme of ["light", "dark"]) {
        check(await evaluate(`(() => { document.documentElement.dataset.theme = ${JSON.stringify(theme)}; const body = document.querySelector(${JSON.stringify(create + " .team-create-body")}); return body.scrollWidth <= body.clientWidth + 1; })()`), `320px ${theme}: no horizontal overflow`);
      }
      await domClick(`${role} .team-role-remove`);
      check(!(await exists(role)), "remove only changes the draft");
      await domClick(`${create} .team-role-list [role="status"] button`);
      check(await evaluate(`document.querySelector(${JSON.stringify(field("guidance"))}).value === "PRIVATE-GUIDANCE-TEXT"`), "undo restores guidance");
      await setValue(field("duty"), "");
      await domClick(`${role} .team-role-edit`);
      await domClick(customize);
      await click(`${create} .team-locate`);
      check(await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(field("duty"))})`), "error location opens both disclosures and focuses duty");
      await setValue(field("duty"), "SHARED-DUTY-TEXT");
      await setValue(field("guidance"), "界".repeat(2731));
      check((await attr(field("guidance"), "aria-invalid")) === "true" && (await attr(submit, "disabled")) !== null, "UTF-8 personal guidance is bounded");
      await setValue(field("guidance"), "PRIVATE-GUIDANCE-TEXT");
      await viewport(1440, 1000); await sleep(200);
      await domClick(submit);
      await waitFor(async () => (await attr(teamName, "aria-invalid")) === "true", "real Host duplicate refusal");
      check(await evaluate(`document.querySelector(${JSON.stringify(field("guidance"))}).value === "PRIVATE-GUIDANCE-TEXT"`), "Host refusal preserves custom drafts");
      await setValue(teamName, "WebCustomRoles");
      await domClick(submit);
      await waitFor(async () => !(await exists(create)), "custom team created");
      // The group and its member Sessions are separate Host projections.
      const customRoster = await waitFor(() => {
        const view = snapshot(client);
        const team = group(view, "WebCustomRoles");
        if (!team || !live(team).every((m) => session(view, m.session_id))) return false;
        return { view, team };
      }, "Host projected custom team and every active member Session", 10000);
      const { view: customView, team } = customRoster;
      check(team.version === 3 && team.roles?.[0]?.name === "ResearchCoordinatorLong" && team.roles?.[0]?.duty === "SHARED-DUTY-TEXT", "custom role definition round-trips", { version: team.version, roles: team.roles });
      check(!JSON.stringify(team).includes("PRIVATE-GUIDANCE-TEXT"), "guidance is absent from team projection");
      rosterCheck(customView, team, ["管理员-1", "Worker-1", "Worker-2", "质安员-1", "ResearchCoordinatorLong-1"]);
      const custom = who(team, `custom:${team.roles?.[0]?.id}`);
      check(!!custom, "member is linked by stable Host role ID");
      for (const [id, hasGuidance] of [[custom, true], [who(team, "admin"), false]]) {
        const marker = `verify custom role ${hasGuidance ? "member" : "admin"}`;
        await command(client, "turn_submit", { session_id: id, text: marker });
        const entry = await waitFor(() => modelSystems.find((item) => item.user.includes(marker)), "model receives first turn");
        check(entry.system.includes("SHARED-DUTY-TEXT") && entry.system.includes('ResearchCoordinatorLong-1') && entry.system.includes('["ResearchCoordinatorLong"]'), "team prompt links the named member to the shared duty");
        check(entry.system.includes("PRIVATE-GUIDANCE-TEXT") === hasGuidance, "only the matching member receives personal guidance");
        checkRuntimeRole(entry.system, hasGuidance ? "custom" : "admin");
      }
      const block = `.session-team-block[data-team-id="${team.id}"]`;
      await browser.hover(`${block} .session-group-heading`);
      await click(`${block} .session-group-members`);
      const edit = "dialog[data-testid='team-members-dialog'][open]";
      await waitFor(() => exists(edit), "custom team roster opens");
      const customSection = `${edit} .team-members-custom`;
      const customCount = `${customSection} .team-create-stepper input`;
      const customKey = `custom:${team.roles[0].id}`;
      check((await attr(customSection, "open")) === null, "custom additions start folded");
      await domClick(`${customSection} > summary`);
      await domClick(`${customSection} .team-members-duty > summary`);
      check((await text(`${customSection} .team-members-duty p`)).includes("SHARED-DUTY-TEXT"), "role duty opens beside the count");
      await viewport(320, 690); await sleep(300);
      check(await evaluate(`(() => { const b = document.querySelector(${JSON.stringify(edit + " .team-create-body")}); return b.scrollWidth <= b.clientWidth + 1; })()`), "custom additions fit at 320px");
      await setValue(customCount, "20");
      const next = `${edit} [data-testid="team-members-next"]`;
      check((await attr(next, "disabled")) !== null, "custom addition alone would exceed 24");
      await domClick(`${edit} [data-session-id="${custom}"] input[type=checkbox]`);
      check((await attr(next, "disabled")) === null, "archive and addition use the final active count");
      await setValue(customCount, "1");
      await domClick(next);
      const impact = `${edit} [data-testid="team-members-confirm"]`;
      check((await text(impact)).includes("ResearchCoordinatorLong-1") && (await count(`${impact} li`)) === 2, "review lists one addition and one archive separately");
      const beforeMixed = wire.length;
      await domClick(`${edit} [data-testid="team-members-submit"]`);
      await waitFor(async () => !(await exists(edit)), "mixed edit confirmed");
      const mixed = await waitFor(() => { const g = group(snapshot(client), team.id); return who(g, customKey, 2) && g; }, "new custom member receives next index");
      check(mixed.members.some((m) => m.session_id === custom && m.archived && m.role === customKey) && mixed.roles[0].duty === "SHARED-DUTY-TEXT", "mixed edit preserves the archived member and duty");
      check(wire.slice(beforeMixed).filter((f) => f.dir === "out" && f.type === "session_group_member_update").length === 1, "mixed changes send one command");
      await viewport(1440, 1000); await sleep(300);
      const openRoster = async () => {
        await browser.hover(`${block} .session-group-heading`);
        await click(`${block} .session-group-members`);
        await waitFor(() => exists(edit), "custom team roster reopens");
      };
      const second = who(mixed, customKey, 2);
      await click(`${block} .session-row[data-session-id="${second}"] button.session`);
      await waitFor(async () => (await attr(`${block} .session-row[data-session-id="${second}"] button.session`, "aria-current")) === "page", "new member reachable from sidebar");
      const marker = "verify later addition guidance isolation";
      await command(client, "turn_submit", { session_id: second, text: marker });
      const entry = await waitFor(() => modelSystems.find((item) => item.user.includes(marker)), "later member model request");
      check(entry.system.includes("SHARED-DUTY-TEXT") && !entry.system.includes("PRIVATE-GUIDANCE-TEXT"), "later member gets duty but never inherits guidance");
      await openRoster();
      await domClick(`${edit} [data-session-id="${second}"] input[type=checkbox]`);
      await domClick(next);
      await domClick(`${edit} [data-testid="team-members-submit"]`);
      await waitFor(async () => !(await exists(edit)), "archive-only edit confirmed");
      check(!live(group(snapshot(client), team.id)).some((m) => m.role === customKey), "custom role now has zero active members");
      await openRoster();
      await domClick(`${customSection} > summary`);
      await setValue(customCount, "1");
      await domClick(next);
      await domClick(`${edit} [data-testid="team-members-submit"]`);
      await waitFor(async () => !(await exists(edit)), "zero-active role addition confirmed");
      check(!!who(group(snapshot(client), team.id), customKey, 3), "zero-active role remains addable and does not reuse indices");
      await openRoster();
      await domClick(`${edit} .team-members-archived > summary`);
      await domClick(`${edit} [data-session-id="${custom}"] .team-members-open`);
      await waitFor(async () => (await count("textarea:enabled")) === 0, "archived custom history is read-only");
    }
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
