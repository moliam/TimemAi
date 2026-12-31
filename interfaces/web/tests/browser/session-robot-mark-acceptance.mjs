// Session list robot mark acceptance: every Agent row in the sidebar carries the
// robot mark — standalone rows (idle -> robot, busy/interrupted/unread -> the
// status mark in the same slot) now share the team row's icon slot; a row that
// accepts external input shows the globe mark alone, which outranks every other
// mark. Runs against the built dist through an in-process scripted host.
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
const worker = (id) => ({ worker_id: `worker-${id}`, context_id: `context-1`, display_name: "Primary", ordinal: 0, state: "ready", parent_worker_id: null });
const idleTurn = (id) => ({
  turn_id: `turn-${id}`, state: "finished", created_at_ms: now - 20_000,
  user_entries: [{ kind: "task", text: "hi", created_at_ms: now - 20_000 }], events: [],
  final_answer: "done", completion: { stop_reason: "end_turn" },
});
function makeSnapshot() {
  const session = (id, display_name, extra) => ({
    session_id: id, display_name, ordinal: 0, group_id: null, state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
    tools: [], mcp_server_ids: [], timers: [], contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: [`worker-${id}`] }], workers: [worker(id)], active_context_id: "context-1", primary_worker_id: `worker-${id}`,
    attachments: [], roles: [], messages: [], turns: [idleTurn(id)], history_before_cursor: null, history_has_more: false, active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
    message_queue: { revision: 1, items: [], auto_send_enabled: true, continuation: { state: "idle" }, dispatching_command_id: null },
    accepts_external_input: false, ...extra,
  });
  // busy standalone row: a working turn keeps the spinner in the icon slot.
  const busy = session("s-busy", "Busy standalone");
  busy.state = "working"; busy.turns = [{ ...idleTurn("busy"), state: "working", final_answer: null, completion: null }]; busy.active_turn_id = "turn-busy";
  return {
    server: {
      version: "ui-acceptance", protocol_version: 1, port: 0, bind_host: "127.0.0.1", public_access: false, debug_mode: false, performance_trace: false,
      mem: { space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test", memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5, temporary_capacity_bytes: null, conversation_capacity_bytes: null, mailbox_capacity_bytes: null, model_tool_result_bytes: 16384, context_compress_threshold_percent: 90, restore_prompt_context_on_startup: false },
      runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"], mcp_servers: [],
      model_endpoints: [{ id: "endpoint-1", name: "Acceptance endpoint", model: "test-model", api_protocol: "openai-compatible", response_protocol: "xml", base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000, max_llm_output_tokens: 4096, stream: true, api_key_configured: true, http_headers: {} }],
    },
    sessions: [
      session("s-idle", "Standalone idle"),
      busy,
      session("s-team-busy", "Busy teammate", {
        group_id: "team-1", state: "working", active_turn_id: "turn-team-busy",
        turns: [{ ...idleTurn("team-busy"), state: "working", final_answer: null, completion: null }],
      }),
      session("s-member", "Team member", { group_id: "team-1" }),
      // A Feishu listener (every binding listening): the globe mark alone.
      session("s-external", "External input", { accepts_external_input: true, external_input: { general_api: false, feishu: { listening: 1, total: 1 } } }),
      // An older Host's single bit names no channel: the robot stays.
      session("s-legacy", "Older Host bit", { accepts_external_input: true }),
    ],
    role_library: { roles: [], groups: [] },
    session_groups: [{ id: "team-1", name: "Team" }],
  };
}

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
    const peer = makePeer(socket, (command) => commands.push(command));
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    // The client requires contiguous event_seq after the hello cursor.
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: 0, event_replay_floor: 0 });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    commands,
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
  const profile = await mkdtemp(join(tmpdir(), "timem-session-robot-"));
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
    await call("Runtime.enable"); await call("Page.enable");
    const evaluate = async (expression) => {
      const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
      return result.result.value;
    };
    return {
      call, evaluate,
      async close() { socket.close(); if (child.exitCode === null) child.kill("SIGKILL"); await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }); },
    };
  } catch (error) {
    if (child.exitCode === null) child.kill("SIGKILL");
    await rm(profile, { recursive: true, force: true }).catch(() => {});
    throw error;
  }
}



const rowState = `(() => {
  const rowFor = (name) => [...document.querySelectorAll('.session-row .session')].find((b) => b.querySelector('.session-name')?.textContent.trim() === name);
  const describe = (name) => {
    const button = rowFor(name); if (!button) return null;
    const marks = [...button.querySelectorAll(':scope > .session-member-icon')];
    return {
      marks: marks.length,
      svg: marks.map((m) => [...m.querySelectorAll('svg')].map((s) => s.getAttribute('class')).join('+')),
      box: marks.map((m) => { const r = m.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height)]; }),
      // Any status mark rendered as a sibling of the icon slot (the old layout).
      strayStatus: button.querySelectorAll(':scope > .session-working-icon, :scope > .session-interrupted-icon, :scope > .session-unread-dot').length,
      inTeam: !!button.closest('.session-team-block'),
    };
  };
  return { idle: describe('Standalone idle'), busy: describe('Busy standalone'), member: describe('Team member'), external: describe('External input'), legacy: describe('Older Host bit') };
})()`;

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url);
  try {
    await waitFor(() => browser.evaluate(`document.querySelectorAll('.session-row .session').length >= 6`), "session list renders six Agents");
    const state = await waitFor(async () => { const s = await browser.evaluate(rowState); return s.idle && s.busy && s.member && s.external && s.legacy && s; }, "all five rows found");
    console.log(JSON.stringify(state));
    // Standalone idle: the robot mark, in a 16px slot exactly like team rows.
    assert(state.idle.marks === 1 && state.idle.svg[0] === "lucide lucide-bot" && !state.idle.inTeam, `standalone idle carries the robot mark ${JSON.stringify(state.idle)}`);
    assert(state.idle.box[0][0] === 16 && state.idle.box[0][1] === 16, `standalone icon slot is 16px outside a team block ${JSON.stringify(state.idle.box)}`);
    // Team member keeps the same mark; both kinds of rows now agree.
    assert(state.member.inTeam && state.member.marks === 1 && state.member.svg[0] === "lucide lucide-bot", `team member keeps the robot mark ${JSON.stringify(state.member)}`);
    assert(JSON.stringify(state.member.box) === JSON.stringify(state.idle.box), `standalone and team icon slots have the same size ${JSON.stringify([state.idle.box, state.member.box])}`);
    // Busy standalone: the working spinner takes the slot (no stray sibling mark).
    assert(state.busy.marks === 1 && state.busy.svg[0] === "" && state.busy.strayStatus === 0 && await browser.evaluate(`!!document.querySelector('.session-row .session .session-member-icon .session-working-icon')`), `busy standalone keeps its spinner in the icon slot ${JSON.stringify(state.busy)}`);
    // External access outranks every other mark: globe alone, nothing beside it.
    assert(state.external.marks === 1 && state.external.svg[0] === "lucide lucide-globe-check" && state.external.strayStatus === 0, `external input shows the globe mark alone ${JSON.stringify(state.external)}`);
    // The older Host's bit is no proof of a listener: its row keeps the robot.
    assert(state.legacy.marks === 1 && state.legacy.svg[0] === "lucide lucide-bot", `older Host bit keeps the robot ${JSON.stringify(state.legacy)}`);
    assert(await browser.evaluate(`document.querySelectorAll('.session-row .session .session-member-icon svg.lucide-bot').length === 3`), "exactly the three ordinary rows show a robot");
    const checkBots = async active => {
      const metrics = await browser.evaluate(`(() => {
        const data = name => {
          const b = [...document.querySelectorAll('.session-row .session')].find(el => el.querySelector('.session-name')?.textContent.trim() === name);
          const bot = b.querySelector('.lucide-bot');
          const r = bot.getBoundingClientRect(), slot = bot.parentElement.getBoundingClientRect(), row = b.getBoundingClientRect();
          return { width:r.width, height:r.height, active:b.closest('.session-row').classList.contains('active'),
            centered: Math.abs(r.left+r.right-slot.left-slot.right)<0.1 && Math.abs(r.top+r.bottom-slot.top-slot.bottom)<0.1 && Math.abs(r.top+r.bottom-row.top-row.bottom)<0.1,
            fits: r.left >= row.left && r.right <= b.querySelector('.session-name').getBoundingClientRect().left && r.top >= row.top && r.bottom <= row.bottom && getComputedStyle(bot.parentElement).overflow === 'visible' };
        };
        return [data('Standalone idle'), data('Team member')];
      })()`);
      const [solo, member] = metrics;
      assert(member.width === 14 && member.height === 14 && solo.width === member.width * 1.25 && solo.height === member.height * 1.25 &&
        metrics.every(m => m.centered && m.fits) && metrics[active].active, `centered Bot geometry ${JSON.stringify(metrics)}`);
      console.log('Bot geometry', JSON.stringify(metrics));
    };
    const selectRow = async name => {
      const row = `[...document.querySelectorAll('.session-row .session')].find(el => el.querySelector('.session-name')?.textContent.trim() === '${name}')`;
      await browser.evaluate(`${row}.click()`);
      await waitFor(() => browser.evaluate(`${row}.closest('.session-row').classList.contains('active')`), `select ${name}`);
    };
    await selectRow('Team member');
    await checkBots(1);
    await selectRow('Standalone idle');
    await checkBots(0);
    const team = `document.querySelector('.session-team-block[data-team-id="team-1"]')`;
    await browser.evaluate(`${team}.querySelector('.session-group-toggle').click()`);
    await waitFor(() => browser.evaluate(`${team}.querySelector('.session-group-toggle').getAttribute('aria-expanded') === 'false'`), "team collapses");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] });
    const icon = `${team}.querySelector('.session-group-icon')`;
    for (const theme of ["dark", "light"]) {
      assert(await browser.evaluate(`(() => {
        document.documentElement.dataset.theme = '${theme}';
        const logo = ${icon};
        const animation = logo.getAnimations({subtree:true}).find(a => a.animationName === 'team-mark-breathe');
        if (!animation || animation.effect.pseudoElement !== '::before') return false;
        // Repainting an inset shadow here used to keep the main thread busy at display rate.
        const frames = animation.effect.getKeyframes();
        if (!frames.every(k => 'opacity' in k && !('boxShadow' in k) && !('backgroundColor' in k))) return false;
        // Seek synchronously without overriding CSS playback; a scripted pause
        // can leave a detached pseudo-element animation when motion is reduced.
        animation.currentTime = 0;
        const { backgroundColor, color } = getComputedStyle(logo);
        const tint = getComputedStyle(logo, '::before');
        if (tint.opacity !== '0') return false;
        animation.currentTime = animation.effect.getTiming().duration / 2;
        const peak = getComputedStyle(logo);
        const dot = document.querySelector('.session-row .session-working-icon');
        const blue = getComputedStyle(dot).backgroundColor;
        const actual = tint.backgroundColor;
        const expected = 'color-mix(in srgb, ' + blue + ' 30%, transparent)';
        if (!actual || !CSS.supports('color', actual) || !CSS.supports('color', expected)) return false;
        const ctx = document.createElement('canvas').getContext('2d');
        const rgba = value => {
          ctx.clearRect(0, 0, 1, 1);
          ctx.fillStyle = value;
          ctx.fillRect(0, 0, 1, 1);
          return ctx.getImageData(0, 0, 1, 1).data.join(',');
        };
        return peak.backgroundColor === backgroundColor && peak.color === color
          && tint.opacity === '1' && rgba(actual) === rgba(expected);
      })()`), `collapsed team logo breathes in ${theme}`);
    }
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    const background = `getComputedStyle(${icon}, '::before').backgroundColor`;
    const workingTint = await browser.evaluate(background);
    assert(await browser.evaluate(`getComputedStyle(${icon}, '::before').opacity === '1'`), "static tint is visible");
    assert(await browser.evaluate(`${icon}.getAnimations({subtree:true}).length === 0`), "reduced motion keeps a static team mark");
    host.send({ type: "turn_finished", session_id: "s-team-busy", turn_id: "turn-team-busy", outcome: { text: "Done", completion: { stop_reason: "TurnComplete" } } });
    await waitFor(async () => (await browser.evaluate(background)) !== workingTint, "last teammate finishing restores the idle tint");
    await browser.call("Emulation.setEmulatedMedia", { features: [] });
    assert(await browser.evaluate(`${icon}.getAnimations({subtree:true}).length === 0`), "busy standalone Agent does not animate idle team");
    await browser.evaluate(`${team}.querySelector('.session-group-toggle').click()`);
    await waitFor(() => browser.evaluate(`!!(${rowState}).member`), "team expands");
    for (const width of [1280, 390]) {
      await browser.call("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
      for (const theme of ["dark", "light"]) {
        await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
        await checkBots(0);
        const s = await browser.evaluate(rowState);
        assert(s.idle?.marks === 1 && s.external?.marks === 1 && s.idle.box[0][0] === 16, `geometry ${width} ${theme} ${JSON.stringify(s)}`);
      }
    }
    console.log("PASS session robot mark acceptance: standalone idle/busy rows carry the robot slot like team rows (16px, Lucide bot), a Feishu listener shows the globe mark alone and outranks status marks, an older Host's bit shows the robot, dark/light 1280/390");
  } finally {
    await browser.close();
    await host.close();
  }
}
await main();
