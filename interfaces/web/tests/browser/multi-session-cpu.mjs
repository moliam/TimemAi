import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const args = process.argv.slice(2);
const arg = (name, fallback) => {
  const index = args.indexOf(`--${name}`);
  return index >= 0 ? args[index + 1] : fallback;
};
const dist = resolve(arg("dist", resolve(here, "../../dist")));
const label = arg("label", "run");
const sessionCount = Number(arg("sessions", "4"));
const seconds = Number(arg("seconds", "8"));
const intervalMs = Number(arg("interval-ms", "25"));
const turnsPerSession = Number(arg("turns", "60"));
const chromeCandidates = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const chrome = chromeCandidates.find((candidate) => existsSync(candidate));
if (!chrome) throw new Error("Chrome/Chromium not found");

const waitFor = async (check, message, timeout = 15000) => {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try {
      if (await check()) return;
    } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
};

const now = Date.now();
const worker = (index) => ({
  worker_id: `worker-${index}`,
  context_id: `context-${index}`,
  display_name: `Worker ${index}`,
  ordinal: 0,
  state: "working",
  parent_worker_id: null,
});
const markdown = (index, turn) =>
  `## Result ${index}-${turn}\n\n` +
  `Paragraph ${turn} with **bold**, \`inline code\`, and a list:\n\n` +
  Array.from({ length: 8 }, (_, line) => `- item ${line} for session ${index} turn ${turn}`).join("\n") +
  `\n\n\`\`\`bash\necho session-${index}-turn-${turn}\n\`\`\`\n`;
const makeSession = (index) => {
  const turns = Array.from({ length: turnsPerSession }, (_, turnIndex) => {
    const working = turnIndex === turnsPerSession - 1;
    const createdAt = now - (turnsPerSession - turnIndex) * 60_000;
    return {
      turn_id: `turn-${index}-${turnIndex}`,
      state: working ? "working" : "finished",
      created_at_ms: createdAt,
      user_entries: [
        { kind: "task", text: `Task ${turnIndex} for session ${index}`, created_at_ms: createdAt },
      ],
      events: [],
      final_answer: working ? null : markdown(index, turnIndex),
      completion: working ? null : { stop_reason: "Completed" },
    };
  });
  return {
    session_id: `session-${index}`,
    display_name: `Session ${index}`,
    ordinal: index,
    state: "working",
    current_dir: "/work",
    max_llm_input_tokens: 100000,
    tools: [],
    mcp_server_ids: [],
    contexts: [{ context_id: `context-${index}`, current_dir: "/work", worker_ids: [`worker-${index}`] }],
    workers: [worker(index)],
    active_context_id: `context-${index}`,
    primary_worker_id: `worker-${index}`,
    attachments: [],
    roles: [],
    messages: [],
    turns,
    history_before_cursor: null,
    history_has_more: false,
    active_turn_id: `turn-${index}-${turnsPerSession - 1}`,
    cancelling_turn_id: null,
    pending_turn_id: null,
    message_queue: {
      revision: 0,
      items: [],
      auto_send_enabled: true,
      continuation: { state: "awaiting_normal_completion" },
      dispatching_command_id: null,
    },
  };
};
const sessions = Array.from({ length: sessionCount }, (_, index) => makeSession(index));
const snapshot = {
  server: {
    version: "cpu-benchmark",
    protocol_version: 1,
    supports_session_create_endpoint: true,
    port: 0,
    bind_host: "127.0.0.1",
    public_access: false,
    debug_mode: false,
    performance_trace: false,
    mem: {
      space: "cpu-benchmark",
      data_dir: "/tmp",
      space_dir: "/tmp/timem-cpu-benchmark",
      memory_dir: "/tmp/timem-cpu-benchmark/memory",
      temporary_retention_days: 5,
      temporary_capacity_bytes: null,
      conversation_capacity_bytes: null,
      mailbox_capacity_bytes: null,
      model_tool_result_bytes: 16384,
      context_compress_threshold_percent: 90,
      restore_prompt_context_on_startup: false,
    },
    runtime_options: [],
    session_env_defaults: {},
    workspace_dirs: ["/work", "/projects/beta/src", "/"],
    mcp_servers: [],
    model_endpoints: [
      {
        id: "endpoint-1",
        name: "Benchmark endpoint",
        model: "benchmark-model",
        api_protocol: "openai-compatible",
        response_protocol: "xml",
        base_url: "http://127.0.0.1/model",
        max_llm_input_tokens: 100000,
        max_llm_output_tokens: 4096,
        stream: true,
        api_key_configured: true,
        http_headers: {},
      },
    ],
  },
  sessions,
  role_library: { roles: [], groups: [] },
  session_groups: [],
};

function encodeFrame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  // The default 4-session benchmark hello snapshot exceeds 64 KiB, so the
  // 16-bit length branch must not be used for large payloads.
  if (payload.length < 65536) {
    const header = Buffer.alloc(4);
    header[0] = 0x81;
    header[1] = 126;
    header.writeUInt16BE(payload.length, 2);
    return Buffer.concat([header, payload]);
  }
  const header = Buffer.alloc(10);
  header[0] = 0x81;
  header[1] = 127;
  header.writeBigUInt64BE(BigInt(payload.length), 2);
  return Buffer.concat([header, payload]);
}
let createCommand;
let reorderCommands = 0;
function makePeer(socket) {
  let buffer = Buffer.alloc(0);
  socket.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    while (buffer.length >= 2) {
      const opcode = buffer[0] & 0x0f;
      let length = buffer[1] & 0x7f;
      let offset = 2;
      if (length === 126) {
        if (buffer.length < 4) return;
        length = buffer.readUInt16BE(2);
        offset = 4;
      } else if (length === 127) {
        if (buffer.length < 10) return;
        length = Number(buffer.readBigUInt64BE(2));
        offset = 10;
      }
      const masked = Boolean(buffer[1] & 0x80);
      const mask = masked ? buffer.subarray(offset, offset + 4) : null;
      if (masked) offset += 4;
      if (buffer.length < offset + length) return;
      const payload = Buffer.from(buffer.subarray(offset, offset + length));
      buffer = buffer.subarray(offset + length);
      if (mask) for (let i = 0; i < payload.length; i += 1) payload[i] ^= mask[i % 4];
      if (opcode === 0x1) {
        const command = JSON.parse(payload.toString());
        if (command.type === "session_create") createCommand = command;
        if (["session_groups_reorder", "session_reorder", "session_group_move"].includes(command.type)) reorderCommands++;
      }
      if (opcode === 0x8) {
        socket.end();
        return;
      }
    }
  });
  return { send: (event) => socket.write(encodeFrame(event)), close: () => socket.destroy() };
}

let peers = new Set();
const server = createServer(async (request, response) => {
  try {
    const pathname = new URL(request.url, "http://localhost").pathname;
    if (request.method === "GET" && pathname === "/api/upgrade/status") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ phase: { phase: "idle" }, current_version: "1.0.0" }));
      return;
    }
    const file = resolve(dist, pathname === "/" ? "index.html" : pathname.slice(1));
    if (!file.startsWith(resolve(dist))) throw new Error("unsafe");
    const body = await readFile(file);
    const mime = {
      ".html": "text/html; charset=utf-8",
      ".js": "text/javascript; charset=utf-8",
      ".css": "text/css; charset=utf-8",
      ".woff": "font/woff",
      ".woff2": "font/woff2",
      ".ttf": "font/ttf",
      ".svg": "image/svg+xml",
      ".png": "image/png",
    };
    response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end("not found");
  }
});
server.on("upgrade", (request, socket) => {
  const accept = createHash("sha1")
    .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
    .digest("base64");
  socket.write(
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
  );
  const peer = makePeer(socket);
  peers.add(peer);
  socket.on("error", () => peers.delete(peer));
  socket.on("close", () => peers.delete(peer));
  peer.send({
    type: "hello",
    snapshot,
    event_cursor: 40,
    event_replay_floor: 0,
  });
});
await new Promise((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
const url = `http://127.0.0.1:${server.address().port}/`;

async function readDevToolsPort(profile) {
  try {
    const [portLine] = (await readFile(join(profile, "DevToolsActivePort"), "utf8")).trim().split("\n");
    const port = Number(portLine);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch {
    return null;
  }
}
const profile = await mkdtemp(join(tmpdir(), "timem-cpu-bench-"));
const child = spawn(chrome, [
  "--remote-debugging-port=0",
  `--user-data-dir=${profile}`,
  "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",
  "--no-sandbox",
  "--disable-dev-shm-usage",
  "--no-first-run",
  "--no-default-browser-check",
  "--disable-background-networking",
  "--disable-component-update",
  "--disable-sync",
  "--disable-background-timer-throttling",
  "--disable-renderer-backgrounding",
  "--disable-backgrounding-occluded-windows",
  "--no-proxy-server",
  "--window-size=1440,1000",
  "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
// An uncaught exception inside async socket callbacks bypasses the finally
// cleanup and would orphan the spawned Chrome. Kill it before rethrowing.
process.on("uncaughtException", (error) => {
  try { if (child.exitCode === null) child.kill("SIGKILL"); } catch {}
  throw error;
});
let socket;
let browser;
try {
  let port = null;
  await waitFor(async () => {
    port = await readDevToolsPort(profile);
    return port !== null;
  }, "Chrome DevTools did not start", 30000);
  let target = null;
  await waitFor(async () => {
    const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    target = targets.find((item) => item.type === "page") ?? null;
    return target !== null;
  }, "benchmark page target did not appear", 20000);
  socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolveOpen, rejectOpen) => {
    socket.addEventListener("open", resolveOpen, { once: true });
    socket.addEventListener("error", rejectOpen, { once: true });
  });
  let sequence = 0;
  const requests = new Map();
  const pageErrors = [];
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(String(data));
    if (message.method === "Runtime.exceptionThrown") {
      pageErrors.push(message.params?.exceptionDetails?.text ?? "exception");
    } else if (message.method === "Log.entryAdded" && message.params?.entry?.level === "error") {
      pageErrors.push(message.params.entry.text);
    }
    if (!message.id || !requests.has(message.id)) return;
    const { resolve: resolveRequest, reject: rejectRequest } = requests.get(message.id);
    requests.delete(message.id);
    if (message.error) rejectRequest(new Error(message.error.message));
    else resolveRequest(message.result);
  });
  const call = (method, params = {}) =>
    new Promise((resolveRequest, rejectRequest) => {
      const id = ++sequence;
      requests.set(id, { resolve: resolveRequest, reject: rejectRequest });
      socket.send(JSON.stringify({ id, method, params }));
    });
  const evaluate = async (expression) => {
    const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text);
    return result.result.value;
  };
  browser = { call, evaluate, async close() { socket.close(); } };
  await call("Runtime.enable");
  await call("Page.enable");
  await call("Log.enable");
  await call("Performance.enable");
  const navigation = await call("Page.navigate", { url });
  console.error(`benchmark navigation: ${JSON.stringify(navigation)}`);
  await waitFor(
    async () => (await evaluate("location.href")) === url && (await evaluate("document.readyState")) === "complete",
    async () => `benchmark page did not finish loading: ${JSON.stringify({ pageErrors, state: await evaluate(`({ href: location.href, ready: document.readyState, body: document.body?.innerText.slice(0, 600), root: document.querySelector("#root")?.innerHTML.slice(0, 400) })`) })}`,
    20000,
  );
  await waitFor(
    () => evaluate(`document.querySelectorAll(".session-row").length === ${sessionCount}`),
    async () =>
      `session sidebar did not render the benchmark sessions: ${JSON.stringify(
        await evaluate(`({
          rows: document.querySelectorAll(".session-row").length,
          href: location.href,
          ready: document.readyState,
          body: document.body.innerText.slice(0, 1200),
          root: document.querySelector("#root")?.innerHTML.slice(0, 800),
        })`),
      )}`,
    20000,
  );
  await waitFor(() => evaluate(`Boolean(document.querySelector(".chat-scroll"))`), "chat did not render");
  assert.equal(await evaluate(`document.querySelectorAll('.session-view-switch').length`), 0, "the sidebar has a single recent view");
  await evaluate(`window.__benchLongTasks = 0; new PerformanceObserver((list) => { window.__benchLongTasks += list.getEntries().length; }).observe({ entryTypes: ["longtask"] }); true`);

  let eventSequence = 40;
  const revisions = new Array(sessionCount).fill(0);
  const texts = new Array(sessionCount).fill("");
  let eventsSent = 0;
  const tick = (firstSession = 0) => {
    for (let index = firstSession; index < sessionCount; index += 1) {
      revisions[index] += 1;
      const token = `token-${index}-${revisions[index]} `;
      texts[index] = (texts[index] + token).slice(-4000);
      const revision = revisions[index];
      const event = {
        type: "semantic_event",
        event_seq: ++eventSequence,
        event: {
          type: "core_topic",
          turn_id: `turn-${index}-${turnsPerSession - 1}`,
          turn_event_id: `preview-${index}-${revision}`,
          timeline_seq: revision,
          created_at_ms: Date.now(),
          event: {
            session_id: `session-${index}`,
            topic: { name: "core.model.preview", attributes: {} },
            state: { name: "waiting_model" },
            payload: {
              turn_id: `turn-${index}-${turnsPerSession - 1}`,
              attempt: 1,
              round: 1,
              revision,
              response: { attempt: 1, revision, text: texts[index], status: "streaming" },
              thinking_words: 0,
              thinking_elapsed_ms: 10,
              ttft_ms: 120,
              reasoning_tokens: 0,
              stream_phase: "responding",
            },
          },
        },
      };
      for (const peer of peers) peer.send(event);
      eventsSent += 1;
    }
  };
  const timer = setInterval(tick, intervalMs);
  await sleep(2000);
  const metrics = async () => {
    const result = await call("Performance.getMetrics");
    return Object.fromEntries(result.metrics.map((metric) => [metric.name, metric.value]));
  };
  const before = await metrics();
  const startedAt = Date.now();
  await sleep(seconds * 1000);
  const wallMs = Date.now() - startedAt;
  const after = await metrics();
  clearInterval(timer);
  const longTasks = await evaluate("window.__benchLongTasks");
  const delta = (name) => Number((((after[name] ?? 0) - (before[name] ?? 0)) * 1000).toFixed(1));
  const taskMs = delta("TaskDuration");
  console.log(
    `RESULT ${JSON.stringify({
      label,
      dist,
      sessions: sessionCount,
      turnsPerSession,
      seconds,
      intervalMs,
      eventsSent,
      wallMs,
      taskMs,
      scriptMs: delta("ScriptDuration"),
      layoutMs: delta("LayoutDuration"),
      styleMs: delta("RecalcStyleDuration"),
      longTasks,
      cpuRatio: Number((taskMs / wallMs).toFixed(3)),
    })}`,
  );
  // Regression budgets calibrated on Apple Silicon (macOS 26, Chrome 156):
  // typical taskMs is ~1.9s with cpuRatio ~0.25 and 0-1 long tasks. These are
  // generous regression ceilings, not performance guarantees; investigate a
  // failure instead of raising the limits to pass.
  if (pageErrors.length > 0) {
    throw new Error(`benchmark page errors: ${pageErrors.join(" | ")}`);
  }
  if (longTasks > 5) {
    throw new Error(`benchmark long-task budget exceeded: ${longTasks} > 5`);
  }
  if (taskMs >= 6000) {
    throw new Error(`benchmark main-thread budget exceeded: taskMs=${taskMs} >= 6000`);
  }

  // Keep the original CPU window independent of the modal check. Only the
  // other sessions stream here; a real cwd update must still reach the list.
  if (sessionCount > 1) {
    await call("Page.bringToFront");
    await waitFor(() => evaluate(`!!document.querySelector(".new-session-group")`), "create control did not appear");
    await evaluate(`document.querySelector(".new-session-group").click()`);
    await waitFor(
      () => evaluate(`document.activeElement === document.querySelector(".session-modal input")`),
      () => evaluate(`"new session focus: " + (document.activeElement?.outerHTML ?? "none").slice(0, 180)`),
    );
    await call("Input.insertText", { text: "draft" });
    // Count DOM work rather than wall time: unrelated preview frames should
    // not repeatedly reconcile an idle field. Restore before interacting.
    await evaluate(`(() => {
      const field = document.querySelector('.session-modal input');
      const own = Object.getOwnPropertyDescriptor(field, 'value');
      const descriptor = own ?? Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
      let reads = 0;
      Object.defineProperty(field, 'value', {
        ...descriptor, get() { reads++; return descriptor.get.call(this); },
      });
      window.finishFieldProbe = () => {
        if (own) Object.defineProperty(field, 'value', own);
        else delete field.value;
        return reads;
      };
    })()`);
    for (let i = 0; i < 8; i++) {
      tick(1);
      await evaluate(`new Promise(resolve => requestAnimationFrame(() => resolve(true)))`);
    }
    const fieldReads = await evaluate(`window.finishFieldProbe()`);
    const other = sessions[1];
    const otherDir = "/workspaces/development/long-project-name/packages/client/projects/alpha/src";
    const update = {
      type: "semantic_event", event_seq: ++eventSequence,
      event: { type: "session_updated", session: {
        ...other, current_dir: otherDir,
        contexts: other.contexts.map(context => ({ ...context, current_dir: otherDir })),
      } },
    };
    for (const peer of peers) peer.send(update);
    await waitFor(() => evaluate(`!!document.querySelector('.session-modal button[title="${otherDir}"]')`), "cwd update did not reach the open dialog");
    const result = await evaluate(`(() => {
      const dialog = document.querySelector('.session-modal');
      const name = dialog.querySelector('input');
      const dir = dialog.querySelector('input[list]');
      const draftKept = name.value === 'draft' && document.activeElement === name && dir.value === '/work';
      const filter = getComputedStyle(dialog.parentElement).backdropFilter;
      const other = dialog.querySelector('button[title="${otherDir}"]');
      other.click();
      return { draftKept, filter };
    })()`);
    await waitFor(() => evaluate(`document.querySelector('.session-modal input[list]').value === '${otherDir}'`), "choosing a directory did not update the form");
    // Same leaf, different parents. Check the rendered text bounds, not a
    // particular shortening algorithm: the left side may clip, never the end.
    const checkPaths = async () => {
      const paths = await evaluate(`(() => {
        const list = document.querySelector('.session-workspace-list');
        const frame = list.closest('fieldset');
        const panel = list.closest('.session-modal-scroll');
        const label = list.querySelector('[aria-pressed="true"] .session-workspace-path');
        const node = document.createTreeWalker(label, NodeFilter.SHOW_TEXT).nextNode();
        const start = node.data.lastIndexOf('/projects/alpha/src');
        const range = document.createRange();
        range.selectNodeContents(node);
        if (start >= 0) range.setStart(node, start);
        const tail = range.getBoundingClientRect();
        const box = label.getBoundingClientRect();
        return {
          labels: Array.from(list.querySelectorAll('.session-workspace-path'), el => el.textContent),
          hintSize: parseFloat(getComputedStyle(panel.querySelector('.mem-hint')).fontSize),
          pathSize: parseFloat(getComputedStyle(label).fontSize),
          framed: frame && parseFloat(getComputedStyle(frame).borderLeftWidth) > 0,
          fits: list.scrollWidth <= list.clientWidth && panel.scrollWidth <= panel.clientWidth,
          tailVisible: start >= 0 && tail.left >= box.left && tail.right <= box.right + 1,
        };
      })()`);
      assert.ok(paths.labels.includes('/projects/beta/src') && paths.labels.includes('/'), JSON.stringify(paths));
      assert.ok(paths.labels.includes(otherDir), JSON.stringify(paths));
      assert.ok(paths.framed && paths.fits && paths.tailVisible, JSON.stringify(paths));
      assert.ok(paths.hintSize < paths.pathSize, `Workspace guidance should be quieter than the paths: ${JSON.stringify(paths)}`);
    };
    await checkPaths();
    await call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    await checkPaths();
    await call("Emulation.clearDeviceMetricsOverride");
    console.log("PASS workspace choices: framed, distinct path tails on desktop and mobile");
    const colors = await evaluate(`(() => {
      const root = document.documentElement;
      const theme = root.dataset.theme;
      const dialog = document.querySelector('.session-modal');
      const samples = [];
      for (const mode of ['light', 'dark']) {
        root.dataset.theme = mode;
        for (const row of dialog.querySelectorAll('.session-workspace-item, .session-workspace-tag')) {
          const style = getComputedStyle(row);
          samples.push({ mode, background: style.backgroundColor, text: style.color });
        }
      }
      root.dataset.theme = theme;
      return samples;
    })()`);
    const luminance = (rgb) => {
      const [r, g, b] = rgb.match(/[\d.]+/g).map(channel => Number(channel) / 255)
        .map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
      return r * 0.2126 + g * 0.7152 + b * 0.0722;
    };
    const badColors = colors.filter(({ mode, background, text }) => {
      const bg = luminance(background), fg = luminance(text);
      const contrast = (Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05);
      return (mode === "light" ? bg <= fg : bg >= fg) || contrast < 4.5;
    });
    if (fieldReads > 1 || !result.draftKept || result.filter !== "none" || !colors.length || badColors.length) {
      throw new Error(`new session under streaming: ${JSON.stringify({ fieldReads, ...result, badColors })}`);
    }
    console.log("PASS new session: live directory change, draft and focus, theme contrast and static veil");

    // Switch the language of the *open* form, as when another tab changes
    // Settings. Labels should change, not drafts or user-defined endpoint names.
    const picker = await evaluate(`(() => {
      const form = document.querySelector('.session-modal');
      const endpoint = form.querySelector('select');
      return { fields: form.querySelectorAll('input, select').length, value: endpoint?.value,
        names: Array.from(endpoint?.options ?? [], option => option.text) };
    })()`);
    assert.equal(picker.fields, 3, "New Session only asks for name, directory and endpoint");
    assert.equal(picker.value, "");
    assert.ok(picker.names.includes("Benchmark endpoint"));
    await evaluate(`(() => {
      const endpoint = document.querySelector('.session-modal select');
      endpoint.value = 'endpoint-1';
      endpoint.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    for (const locale of ["zh", "en", "zh"]) {
      const ui = await evaluate(`(async () => {
        const key = 'timem-web-locale-v1';
        localStorage.setItem(key, '${locale}');
        window.dispatchEvent(new StorageEvent('storage', { key }));
        await new Promise(requestAnimationFrame);
        const form = document.querySelector('.session-modal');
        const name = form.querySelector('input');
        const dir = form.querySelector('input[list]');
        const endpoint = form.querySelector('select');
        return {
          name: name.labels[0].innerText.trim(), title: form.querySelector('h2').innerText,
          group: form.querySelector('p').innerText,
          history: form.querySelector('legend')?.innerText,
          eyebrow: form.querySelector('.eyebrow').innerText,
          open: document.querySelector('.new-session-group').getAttribute('aria-label'),
          draft: [name.value, dir.value, endpoint.value, endpoint.selectedOptions[0].text],
          labels: [name.placeholder, dir.labels[0].innerText, dir.placeholder,
            form.querySelector('.icon-button').getAttribute('aria-label'),
            endpoint.labels[0].firstChild.textContent, endpoint.options[0].text,
            ...Array.from(form.querySelectorAll('.decision-actions button'), el => el.innerText),
          ],
        };
      })()`);
      const zh = locale === "zh";
      assert.equal(ui.name, zh ? "名称" : "Name");
      assert.equal(ui.history, zh ? "最近使用" : "Recently used");
      assert.equal(ui.title, zh ? "新建 Agent" : "New Agent");
      assert.equal(ui.eyebrow, zh ? "Agent" : "NEW AGENT");
      assert.deepEqual(ui.draft, ["draft", otherDir, "endpoint-1", "Benchmark endpoint"]);
      assert.ok(ui.group.includes(zh ? "未加入团队" : "No team"), ui.group);
      assert.equal(ui.open, zh ? "新建 Agent" : "New Agent");
      for (const label of ui.labels) {
        assert.ok(label?.trim() && /\p{Script=Han}/u.test(label) === zh, `${locale}: ${label}`);
      }
    }
    console.log("PASS new session: live Chinese/English switch with draft, directory and endpoint preserved");
    const updateEndpoints = endpoints => {
      const event = { type: "model_endpoints_updated", endpoints };
      const update = { type: "semantic_event", event_seq: ++eventSequence, event };
      for (const peer of peers) peer.send(update);
    };
    updateEndpoints([]);
    await waitFor(() => evaluate(`!!document.querySelector('.session-modal .primary:disabled')`), "deleted endpoint must not silently become the default");
    await evaluate(`document.querySelector('.session-modal input').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
    updateEndpoints([{ ...snapshot.server.model_endpoints[0], id: "endpoint-2", name: "Other" }]);
    await waitFor(() => evaluate(`!!document.querySelector('.session-modal option[value="endpoint-2"]')`), "new endpoint not offered");
    assert.ok(!createCommand);
    await evaluate(`(() => {
      const endpoint = document.querySelector('.session-modal select');
      endpoint.value = 'endpoint-2';
      endpoint.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await waitFor(() => evaluate(`!!document.querySelector('.session-modal .primary:enabled')`), "endpoint choice unblocks creation");
    await evaluate(`document.querySelector('.session-modal .primary').click()`);
    await waitFor(() => createCommand, "missing create command");
    assert.equal(createCommand.model_endpoint_id, "endpoint-2");
    assert.equal(createCommand.display_name, "draft");
    assert.equal(createCommand.workspace_dir, otherDir);
    assert.ok(!("env" in createCommand), "endpoint settings belong to the Host");
    console.log("PASS new session: stale choice blocked; single endpoint ID sent without overrides");

    // Drive the views through WebSocket projections outside the CPU measurement.
    // Only activity timestamps change; ordering must not wait for a timer.
    const send = event => {
      const frame = { type: "semantic_event", event_seq: ++eventSequence, event };
      for (const peer of peers) peer.send(frame);
    };
    const check = (expr, message) => waitFor(() => evaluate(expr), message, 4000);
    const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const names = `Array.from(document.querySelectorAll('.session-row .session-name'), n => n.textContent).join(',')`;
    const group = ".session-group-choice select";
    const selectGroup = id => evaluate(`(() => {
      const field = document.querySelector('${group}');
      field.value = '${id}';
      field.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    const start = await evaluate(`new Date(2026, 5, 4, 12).getTime()`);
    await evaluate(`document.querySelector('.app-shell').style.setProperty('--left-sidebar-width', '180px')`);
    const row = (id, at, group_id) => ({
      ...sessions[0], session_id: id, display_name: id, group_id,
      state: "ready", turns: [], active_turn_id: null, created_at_ms: at,
      // The Host restores all sessions with a fresh restart notice, including idle ones.
      messages: [{ id: `restart-${id}`, role: "system", kind: "runtime_restart", text: "Restart", created_at_ms: start }],
    });
    const team = { id: "team", name: "Unsorted" };
    const archive = { id: "archive", name: "Archive" };
    const hour = 3_600_000;
    const older = row("Older", start - 24 * hour, team.id);
    const recent = row("Recent", start - hour, team.id);
    const peerRow = row("Peer", start - hour + 1_000, null);
    send({ type: "session_created", session: older });
    createCommand = null;
    const projected = { ...snapshot, sessions: [peerRow, older, recent], session_groups: [team, archive] };
    for (const peer of peers) peer.send({ type: "hello", snapshot: projected, event_cursor: eventSequence, event_replay_floor: 0 });
    // One recent view: a team is a single block sitting where its most active
    // member would sit, every other member follows it, and standalone Sessions
    // keep their own activity order. The restart notice (at `start`, newest)
    // must not promote Older.
    await check(`${names} === 'Recent,Older,Peer'`, "team block at its most active member, then standalone Sessions by activity");
    assert.deepEqual(await evaluate(`[document.querySelectorAll('.session-team-block').length, document.querySelectorAll('.session-block-single').length, document.querySelectorAll('.session-view-switch').length, Array.from(document.querySelectorAll('.session-list .session-recent-heading'), n => n.textContent)]`),
      [2, 1, 0, ["最近"]], "two team blocks (one empty), one standalone block, no view switch, one Recent heading");
    const teamToggle = ".session-team-block[data-team-id='team'] .session-group-toggle";
    await click(teamToggle);
    await check(`${names} === 'Peer'`, "team header hides only its members");
    assert.equal(await evaluate(`document.querySelector(${JSON.stringify(teamToggle)}).getAttribute('aria-expanded')`), "false");
    await click(teamToggle);
    await check(`${names} === 'Recent,Older,Peer'`, "reopening preserves team order");
    await click(".session-group-new");
    await check(`document.querySelector('${group}').value === 'team'`, "team action did not preselect its own ID");
    assert.deepEqual(await evaluate(`Array.from(document.querySelector('${group}').options, o => o.text)`),
      ["未加入团队", "Unsorted", "Archive"], "only the built-in no-team option is translated");
    await selectGroup("");
    await check(`document.querySelector('${group}').value === ''`, "no-team option did not stick");
    await click(".session-modal .secondary");
    assert.equal(await evaluate(`document.querySelectorAll('.session-management-actions button').length`), 3,
      "create (main + arrow) and delete");
    // The toolbar is its own row under the brand; the create split button leads
    // the right-aligned cluster and delete closes it. Native tab order follows
    // the visible layout, also while delete mode adds a cancel button.
    const fits = `(() => {
      const bar = document.querySelector('.session-management-actions');
      const brand = document.querySelector('.brand');
      const bounds = bar.getBoundingClientRect();
      const controls = [...bar.querySelectorAll('button')];
      const buttons = controls.map(button => button.getBoundingClientRect());
      const remove = buttons.at(-1);
      const min = matchMedia('(pointer: coarse), (max-width: 720px)').matches ? 32 : 24;
      return bar.scrollWidth <= bar.clientWidth && controls[0].matches('.split-button-main.new-session-group') &&
        controls[1].matches('.split-button-arrow') && controls.at(-1).matches('.session-delete-manage') &&
        bounds.right - remove.right < remove.width / 2 && bounds.top >= brand.getBoundingClientRect().bottom - 1 &&
        // The split arrow is a 16px segment of the 42px create button, not a
        // standalone target; every other control meets the minimum size.
        buttons.every((r,i) => r.width >= (controls[i].matches('.split-button-arrow') ? 12 : min) && r.height >= min && (!i || r.left >= buttons[i-1].right));
    })()`;
    assert.equal(await evaluate(`document.querySelector('.sidebar').offsetWidth`), 180);
    assert.ok(await evaluate(fits), "toolbar: right-aligned cluster below the brand");    // The arrow menu must stay inside the sidebar at its narrowest width.
    // Focus like a real click, so the later focus move fires blur.
    await evaluate(`document.querySelector('.split-button-arrow').focus(); document.querySelector('.split-button-arrow').click()`);
    await waitFor(() => evaluate(`!!document.querySelector('.split-button-menu')`), "arrow menu did not open");
    assert.ok(await evaluate(`(() => { const m = document.querySelector('.split-button-menu').getBoundingClientRect(); const s = document.querySelector('.sidebar').getBoundingClientRect(); return m.left >= s.left && m.right <= s.right; })()`), "arrow menu escapes the sidebar");
    assert.deepEqual(await evaluate(`Array.from(document.querySelectorAll('.split-button-item'), b => b.textContent)`), ["新建 Agent", "新建团队"]);
    await evaluate(`document.querySelector('.session-delete-manage').focus()`);
    await waitFor(() => evaluate(`!document.querySelector('.split-button-menu')`), "arrow menu did not close when focus left it");
    await click(".session-delete-manage");
    await check(`!!document.querySelector('.session-delete-cancel')`, "missing delete cancel");
    assert.ok(await evaluate(fits), "toolbar overflow while deleting");
    assert.ok(await evaluate(`document.querySelector('.split-button-main').disabled && document.querySelector('.split-button-arrow').disabled`), "create controls must not disrupt delete selection");
    await click(".session-delete-cancel");
    await evaluate(`document.querySelectorAll('.session-row .session')[1].click()`);
    await check(`document.querySelector('.session-row.active .session-name').textContent === 'Older'`, "selection changed");
    const withMessage = (session, name, at) => ({
      ...session, display_name: name,
      messages: [...session.messages, { id: `msg-${name}`, role: "user", text: "hello", created_at_ms: at }],
    });
    const live = withMessage(older, "Live", start);
    send({ type: "session_updated", session: live });
    await check(`${names} === 'Live,Recent,Peer'`, "a newer activity window must promote the session immediately");
    const sameWindow = withMessage(peerRow, "Peer updated", start + 45 * 60_000 - 1);
    send({ type: "session_updated", session: sameWindow });
    await check(`${names} === 'Live,Recent,Peer updated'`, "the updated peer joins the current window without passing the team block");
    const nextWindow = withMessage(sameWindow, "Peer", start + 45 * 60_000);
    send({ type: "session_updated", session: nextWindow });
    await check(`${names} === 'Peer,Live,Recent'`, "crossing the boundary by 1 ms must reorder without advancing the clock");
    const many = Array.from({ length: 60 }, (_, i) => row(`Many-${i}`, start - 2 * hour, null));
    projected.sessions = [live, peerRow, recent, ...many];
    for (const peer of peers) peer.send({ type: "hello", snapshot: projected, event_cursor: eventSequence, event_replay_floor: 0 });
    await check(`document.querySelectorAll('.session-row').length === 63`, "long list missing");
    const scroll = `document.querySelector('.session-list').scrollTop`;
    await evaluate(`${scroll} = 260`);
    await check(`${scroll} === 260`, "long list not scrollable");
    await call("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    await click(".mobile-session-button");
    await check(`!!document.querySelector('.sidebar.mobile-open')`, "mobile sidebar did not open");
    assert.ok(await evaluate(fits), "mobile toolbar overflow");
    await click(".session-create-actions button");
    await check(`document.querySelector('${group}').value === ''`, "toolbar creation must default to no team");
    assert.ok(await evaluate(`document.querySelector('.session-modal').scrollWidth <= document.querySelector('.session-modal').clientWidth`));
    await selectGroup("archive");
    send({ type: "session_groups_updated", groups: [team, { ...archive, name: "Renamed" }] });
    await check(`document.querySelector('${group}').selectedOptions[0].text === 'Renamed'`, "group name stale during creation");
    send({ type: "session_groups_updated", groups: [team] });
    await check(`!!document.querySelector('.session-modal .primary:disabled') && document.querySelector('${group}').ariaInvalid === 'true'`, "deleted group silently fell back");
    await evaluate(`document.querySelector('.session-modal input').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
    await selectGroup("team");
    await check(`!!document.querySelector('.session-modal .primary:enabled')`, "valid group did not unblock submission");
    assert.ok(!createCommand);
    await click(".session-modal .primary");
    await waitFor(() => createCommand, "no grouped creation command");
    assert.equal(createCommand.group_id, team.id);
    assert.equal(reorderCommands, 0);
    assert.deepEqual(pageErrors, []);
    console.log("PASS session views: restart-safe recent order with team blocks, immediate updates in stable 45-minute windows, compact toolbar and arrow menu, live team choice and removal");
  }
} finally {
  try { browser?.close(); } catch {}
  for (const peer of peers) { try { peer.close(); } catch {} }
  peers = new Set();
  if (child.exitCode === null) child.kill("SIGKILL");
  server.closeAllConnections?.();
  await Promise.race([new Promise((resolveClose) => server.close(resolveClose)), sleep(2000)]);
  await rm(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }).catch(() => {});
}
