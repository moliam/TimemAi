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
const chromeCandidates = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) {
  throw new Error(
    `Chrome/Chromium not found; checked: ${chromeCandidates.join(", ")}`,
  );
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
async function waitFor(check, message, timeout = 10000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

async function waitForProcessExit(child, timeoutMs) {
  if (child.exitCode !== null) return true;
  return Promise.race([
    new Promise((resolve) => child.once("exit", () => resolve(true))),
    sleep(timeoutMs).then(() => false),
  ]);
}

async function removeBrowserProfile(profile) {
  const deadline = Date.now() + 5000;
  while (true) {
    try {
      await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
      return;
    } catch (error) {
      if (
        Date.now() >= deadline ||
        !["EBUSY", "ENOTEMPTY", "EPERM"].includes(error?.code)
      ) {
        throw error;
      }
      await sleep(100);
    }
  }
}

async function stopBrowserProcess(child, profile) {
  if (child.exitCode === null) child.kill("SIGTERM");
  if (!(await waitForProcessExit(child, 2500)) && child.exitCode === null) {
    child.kill("SIGKILL");
    await waitForProcessExit(child, 2500);
  }
  await removeBrowserProfile(profile);
}

async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8"))
      .trim()
      .split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch {
    return null;
  }
}

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-completion-clock-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",  "--no-sandbox", "--disable-dev-shm-usage",
    // English UI; the clock follows the viewer's own Intl zone, not --lang.
    "--lang=en-US", "--accept-lang=en-US",
    "--no-first-run", "--no-default-browser-check",
    "--disable-background-networking", "--disable-component-update", "--disable-sync",
    "--window-size=1440,1000", "about:blank",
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
    await call("Runtime.enable"); await call("Page.enable");
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate,
      async close() {
        socket.close();
        await stopBrowserProcess(child, profile);
      },
    };
  } catch (error) {
    await stopBrowserProcess(child, profile);
    throw error;
  }
}



// Real Host: the `timem` binary built from the tree under test (dist embedded
// at compile time), a fresh space, and a generic streaming OpenAI-compatible
// mock provider whose every request ends the Turn with task_finished. A Node
// WebSocket client drives the Host and captures the authoritative
// `turn_finished.created_at_ms`; real Chrome renders the same Host's UI.
const PORT = 0;
const hostBinary = process.env.TIMEM_COMPLETION_TEST_BINARY || resolve(root, "../../target/debug/timem");
const mem = await mkdtemp(join(tmpdir(), "timem-completion-clock-"));
const modelRequests = [];
const model = createServer(async (req, res) => {
  let body = "";
  for await (const chunk of req) body += chunk;
  if (body.includes("timem_capability_probe")) {
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ choices: [{ message: { content: "probe unsupported" } }] }));
    return;
  }
  modelRequests.push(body);
  res.writeHead(200, { "Content-Type": "text/event-stream" });
  const write = (payload) => res.write(`data: ${JSON.stringify(payload)}\n\n`);
  write({ choices: [{ delta: { content: "completion clock check done" } }] });
  write({ choices: [{ delta: { tool_calls: [{ index: 0, id: `call_${modelRequests.length}`, type: "function", function: { name: "task_finished", arguments: JSON.stringify({ summary: "completion clock check done" }) } }] } }] });
  res.write("data: [DONE]\n\n");
  res.end();
});

let child;
let hostPort = null;
let socket;
const received = [];
let logs = "";
const events = () => received;
const finishedEvents = () => received.filter((e) => e.type === "turn_finished");
const hostRestored = (list) => list.some((e) => e.type === "hello" && e.snapshot?.server?.restoring === false);

// The Host only binds 12345..=23456; ask the OS for a free one in that range
// (bind, read it, release) instead of guessing.
async function freeHostPort() {
  const probe = createServer();
  for (let attempt = 0; attempt < 20; attempt += 1) {
    const candidate = 12345 + Math.floor(Math.random() * (23456 - 12345 + 1));
    const port = await new Promise((resolvePort) => {
      probe.once("error", () => resolvePort(null));
      probe.listen(candidate, "127.0.0.1", () => {
        const bound = probe.address().port;
        probe.close(() => resolvePort(bound));
      });
    });
    if (port !== null) return port;
  }
  throw new Error("no free Host port in 12345..=23456");
}

async function startRealHost() {
  await new Promise((done) => model.listen(0, "127.0.0.1", done));
  const chosenPort = await freeHostPort();
  child = spawn(hostBinary, ["--no-open", "--space", mem, "--port", String(chosenPort)], {
    env: {
      PATH: process.env.PATH, HOME: mem,
      TIMEM_API_KEY: "dummy", TIMEM_API_PROTOCOL: "openai-compatible", TIMEM_RESPONSE_PROTOCOL: "xml",
      TIMEM_TOOL_CALL_MODE: "native", TIMEM_BASE_URL: `http://127.0.0.1:${model.address().port}/v1`,
      TIMEM_MODEL: "completion-clock-test", TIMEM_WORK_INSTRUCTIONS: "off",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (x) => { logs += x; });
  child.stderr.on("data", (x) => { logs += x; });
  hostPort = chosenPort;
  await waitFor(async () => { try { return (await fetch(`http://127.0.0.1:${hostPort}/`)).ok; } catch { return false; } }, "host did not start", 40000);
  socket = new WebSocket(`ws://127.0.0.1:${hostPort}/ws`);
  socket.addEventListener("message", ({ data }) => {
    let event = JSON.parse(String(data));
    if (event.type === "semantic_event") event = event.event;
    received.push(event);
  });
  await new Promise((done, fail) => {
    socket.addEventListener("open", done, { once: true });
    socket.addEventListener("error", fail, { once: true });
  });
  return hostPort;
}

async function stopRealHost() {
  try { socket?.close(); } catch {}
  if (child && child.exitCode === null) {
    child.kill("SIGTERM");
    if (!(await waitForProcessExit(child, 5000))) { child.kill("SIGKILL"); await waitForProcessExit(child, 5000); }
  }
  model.closeAllConnections();
  await new Promise((done) => model.close(done));
  await rm(mem, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => {});
}

async function main() {
  const port = await startRealHost();
  const send = (command) => socket.send(JSON.stringify(command));
  await waitFor(() => hostRestored(received), "Host restore did not finish", 30000);
  send({ type: "session_create", command_id: "cc-session", display_name: "Completion clock", workspace_dir: mem });
  let sessionId = null;
  let createRejection = null;
  const createDeadline = Date.now() + 30000;
  while (sessionId === null && createRejection === null && Date.now() < createDeadline) {
    for (const event of received) {
      if (event.type === "session_created") sessionId = event.session.session_id;
      if (event.type === "command_ack" && event.command_id === "cc-session" && (event.status === "rejected" || event.status === "failed")) createRejection = `${event.status}: ${event.error ?? ""}`;
    }
    if (sessionId === null && createRejection === null) await sleep(50);
  }
  assert(sessionId !== null, `session_create failed: ${createRejection ?? "no session_created"}\n${logs.slice(-1500)}`);

  const browser = await startBrowser(`http://127.0.0.1:${port}/`);
  const exists = (selector) => browser.evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
  const contains = (selector, text) => browser.evaluate(
    `[...document.querySelectorAll(${JSON.stringify(selector)})].some((node) => node.textContent?.includes(${JSON.stringify(text)}) === true)`,
  );
  const completionText = () => browser.evaluate(
    `document.querySelector('.completion-card[aria-label="Turn completion statistics"]')?.textContent ?? null`,
  );
  const completedFact = () => browser.evaluate(
    `[...document.querySelectorAll('.completion-card[aria-label="Turn completion statistics"] > span')].map((node) => ({ text: node.textContent, title: node.getAttribute('title') })).find((fact) => fact.text?.startsWith("Completed") || fact.text?.startsWith("Cancelled")) ?? null`,
  );
  const pageOverflow = () => browser.evaluate(
    `({ doc: document.documentElement.scrollWidth, win: window.innerWidth })`,
  );
  const setWidth = (width) => browser.call("Emulation.setDeviceMetricsOverride", { width, height: 1000, deviceScaleFactor: 1, mobile: false });
  const clockFor = (ms) => new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone }).format(ms);

  try {
    await waitFor(() => exists('textarea[aria-label="Message Timem"]'), "composer missing at startup");

    // 1. A real Turn ends on the real Host: the wire carries created_at_ms and
    //    the completion carries the same finished_at_ms.
    const before = finishedEvents().length;
    send({ type: "turn_submit", command_id: "cc-turn-1", session_id: sessionId, text: "completion clock check" });
    await waitFor(() => finishedEvents().length > before, "turn never finished", 60000);
    const terminal = finishedEvents().at(-1);
    const wireStamp = terminal.created_at_ms;
    const completionStamp = terminal.outcome?.completion?.finished_at_ms;
    assert(typeof wireStamp === "number", `wire turn_finished.created_at_ms missing: ${JSON.stringify(terminal).slice(0, 400)}`);
    assert(wireStamp === completionStamp, `wire ${wireStamp} != completion ${completionStamp}`);
    const expectedClock = clockFor(wireStamp);
    const iso = new Date(wireStamp).toISOString();

    // The browser must show the completion card for the finished Turn.
    await waitFor(() => contains('.completion-card', "Completed"), "live completion card missing", 20000);
    const liveText = await completionText();
    // textContent concatenates the icon facts ("1" = one LLM call) before the
    // Completed fact, so match the fact itself, not a word boundary.
    const liveFact = await completedFact();
    assert(liveFact, `Completed fact missing: ${JSON.stringify(liveText)}`);
    assert(new RegExp(`^Completed \\d+s \\(${expectedClock}\\)$`).test(liveFact.text), `live Completed fact is ${JSON.stringify(liveFact.text)}, expected clock (${expectedClock})`);
    const liveTitle = liveFact.title;
    assert(liveTitle?.includes(iso), `live title lacks ISO ${iso}: ${JSON.stringify(liveTitle)}`);
    assert(/^\d+ ms · \d{4}-\d{2}-\d{2}T/.test(liveTitle ?? ""), `live title should be "<elapsed> ms · <iso>": ${JSON.stringify(liveTitle)}`);
    const liveClock = liveFact.text.match(/\((\d{2}:\d{2})\)$/)[1];
    assert(liveClock === expectedClock, `live clock ${liveClock} != ${expectedClock}`);

    // 2. Reload: the Host snapshot restores the Turn with completion.finished_at_ms → same clock.
    await browser.call("Page.reload", { ignoreCache: true });
    await waitFor(() => contains('.completion-card', "Completed"), "restored completion card missing", 30000);
    const restoredText = await completionText();
    assert(restoredText.includes(`(${liveClock})`), `restored clock differs: ${JSON.stringify(restoredText)} vs ${liveClock}`);
    assert(restoredText.includes(`Completed ${liveFact.text.slice("Completed ".length)}`), `restored fact text differs: ${JSON.stringify(restoredText)} vs ${JSON.stringify(liveFact.text)}`);
    const restoredFact = await completedFact();
    assert(restoredFact?.title === liveTitle, `restored title differs: ${JSON.stringify(restoredFact?.title)} vs ${JSON.stringify(liveTitle)}`);

    // 3. Snapshot check from the Host side: the hello snapshot's Turn carries the same finished_at_ms.
    const probe = new WebSocket(`ws://127.0.0.1:${port}/ws`);
    const helloTurns = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("probe hello timeout")), 15000);
      probe.addEventListener("message", ({ data }) => {
        let event = JSON.parse(String(data));
        if (event.type === "semantic_event") event = event.event;
        if (event.type === "hello") {
          clearTimeout(timer);
          resolve(event.snapshot.sessions.find((s) => s.session_id === sessionId)?.turns ?? []);
        }
      });
      probe.addEventListener("open", () => {}, { once: true });
      probe.addEventListener("error", reject, { once: true });
    });
    probe.close();
    const snapTurn = helloTurns.find((t) => t.turn_id === terminal.turn_id);
    assert(snapTurn, `snapshot lacks the finished turn ${terminal.turn_id}`);
    assert(snapTurn.completion?.finished_at_ms === wireStamp, `snapshot finished_at_ms ${snapTurn.completion?.finished_at_ms} != wire ${wireStamp}`);

    // 4. 320px English: no horizontal overflow.
    await setWidth(320);
    await sleep(300);
    const narrow = await pageOverflow();
    assert(narrow.doc <= narrow.win + 1, `320px page overflows: ${JSON.stringify(narrow)}`);
    await setWidth(1440);

    console.log("PASS real Host + real Chrome completion clock acceptance");
    console.log(`- real Turn finished: wire created_at_ms === completion.finished_at_ms === ${wireStamp}`);
    console.log(`- live UI: ${JSON.stringify(liveText.trim())} title ${JSON.stringify(liveTitle)}`);
    console.log(`- reload: same clock (${liveClock}) and same ISO title`);
    console.log(`- hello snapshot turn.completion.finished_at_ms === wire stamp`);
    console.log(`- 320px English: no horizontal overflow (${JSON.stringify(narrow)})`);
    console.log(`- model requests: ${modelRequests.length}`);
  } finally {
    await browser.close();
    await stopRealHost();
  }
}

main().catch((error) => {
  console.error(error.stack || String(error));
  if (logs) console.error(`--- host logs (tail) ---\n${logs.slice(-3000)}`);
  stopRealHost().finally(() => process.exit(1));
});
