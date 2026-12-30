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

async function waitForSubtreeIdle(browser, selector, message, timeout = 10000) {
  // A fixed sleep races the CSS transition duration (the fold transition is
  // 460ms including its delay); wait briefly for the transition to register,
  // then poll until the element subtree reports no running animations so
  // geometry captures stay deterministic under CI runner load.
  await sleep(120);
  await waitFor(() => browser.evaluate(`(() => {
    const root = document.querySelector(${JSON.stringify(selector)});
    return !!root && root.getAnimations().length === 0;
  })()`), message, timeout);
}

const worker = (state) => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state, parent_worker_id: null,
});
const turn = (id, text = "Long task") => ({
  turn_id: id, state: "working", created_at_ms: Date.now(),
  user_entries: [{
    kind: "task", text,
    ...(id === "turn-1" ? { command_id: "submit-original" } : {}),
    created_at_ms: Date.now(),
  }],
  events: [], final_answer: null, completion: null,
});
const makeSession = (extra = {}) => ({
  session_id: "session-1", display_name: "Stop acceptance", ordinal: 0,
  state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker("working")], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [], turns: [turn("turn-1")],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: "turn-1", cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" },
    dispatching_command_id: null,
  },
  ...extra,
});
const makeCancelledSession = (base = makeSession()) => ({
  ...base,
  state: "ready",
  workers: [worker("ready")],
  cancelling_turn_id: "turn-1",
  turns: base.turns.map((item) => item.turn_id === "turn-1"
    ? { ...item, state: "finished", completion: { stop_reason: "CancelledByUser" } }
    : item),
});
const makeSnapshot = (session) => ({
  server: {
    version: "ui-acceptance", protocol_version: 1, port: 0,
    bind_host: "127.0.0.1", public_access: false, debug_mode: false,
    performance_trace: false,
    mem: {
      space: "ui-test", data_dir: "/tmp", space_dir: "/tmp/timem-ui-test",
      memory_dir: "/tmp/timem-ui-test/memory", temporary_retention_days: 5,
      temporary_capacity_bytes: null, conversation_capacity_bytes: null,
    },
    runtime_options: [], session_env_defaults: {}, workspace_dirs: ["/work"],
    mcp_servers: [],
    model_endpoints: [{
      id: "endpoint-1", name: "Acceptance endpoint", model: "test-model",
      api_protocol: "openai-compatible", response_protocol: "xml",
      base_url: "http://127.0.0.1/model", max_llm_input_tokens: 100000,
      max_llm_output_tokens: 4096, stream: true, api_key_configured: true,
      http_headers: {},
    }],
  },
  sessions: [session], role_library: { roles: [], groups: [] }, session_groups: [],
});

function encodeFrame(event) {
  const payload = Buffer.from(JSON.stringify(event));
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x81, payload.length]), payload]);
  if (payload.length < 65536) {
    const header = Buffer.alloc(4);
    header[0] = 0x81; header[1] = 126; header.writeUInt16BE(payload.length, 2);
    return Buffer.concat([header, payload]);
  }
  // Large snapshots exceed the 16-bit extended length; use the 64-bit branch.
  const header = Buffer.alloc(10);
  header[0] = 0x81; header[1] = 127; header.writeBigUInt64BE(BigInt(payload.length), 2);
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
      if (length === 126) {
        if (buffer.length < 4) return;
        length = buffer.readUInt16BE(2); offset = 4;
      } else if (length === 127) {
        if (buffer.length < 10) return;
        length = Number(buffer.readBigUInt64BE(2)); offset = 10;
      }
      const masked = Boolean(buffer[1] & 0x80);
      const mask = masked ? buffer.subarray(offset, offset + 4) : null;
      if (masked) offset += 4;
      if (buffer.length < offset + length) return;
      const payload = Buffer.from(buffer.subarray(offset, offset + length));
      buffer = buffer.subarray(offset + length);
      if (mask) for (let i = 0; i < payload.length; i += 1) payload[i] ^= mask[i % 4];
      if (opcode === 0x8) { socket.end(); return; }
      if (opcode === 0x1) onJson(JSON.parse(payload.toString("utf8")));
    }
  });
  return { send: (event) => socket.write(encodeFrame(event)), disconnect: () => socket.destroy() };
}

async function startHost() {
  let authoritativeSession = makeSession();
  // A real Host normally has emitted events before a browser connects. A
  // reconnect baseline must therefore work from a non-zero sequence.
  let eventSequence = 40;
  let connectionCount = 0;
  const peers = new Set();
  const commands = [];
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      const file = resolve(root, "dist", pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(resolve(root, "dist")), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch {
      response.writeHead(404); response.end("not found");
    }
  });
  server.on("upgrade", (request, socket) => {
    connectionCount += 1;
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    let peer;
    peer = makePeer(socket, (command) => {
      commands.push(command);
      if (command.type === "turn_history_page") {
        const records = authoritativeSession.historyRecords ?? [];
        const end = Math.min(command.offset + 16, records.length);
        peer.send({ type: "turn_history_page", session_id: command.session_id, turn_id: command.turn_id,
          offset: command.offset, records: records.slice(command.offset, end), next_offset: end < records.length ? end : null });
        return;
      }
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
      if (command.type === "turn_submit" && authoritativeSession.state === "working") {
        authoritativeSession = {
          ...authoritativeSession,
          message_queue: {
            ...authoritativeSession.message_queue,
            revision: authoritativeSession.message_queue.revision + 1,
            items: [
              ...authoritativeSession.message_queue.items,
              {
                command_id: command.command_id,
                enqueue_seq: authoritativeSession.message_queue.items.length,
                payload: {
                  turn_id: `queued-${command.command_id}`,
                  text: command.text,
                  created_at_ms: Date.now(),
                  attachments: [],
                  worker_roles: [],
                },
              },
            ],
          },
        };
        eventSequence += 1;
        peer.send({
          type: "semantic_event",
          event_seq: eventSequence,
          event: {
            type: "message_queue_updated",
            session_id: authoritativeSession.session_id,
            message_queue: authoritativeSession.message_queue,
          },
        });
        // Transport acceptance is not business completion. The authoritative
        // Session queue projection nevertheless makes this future task visible
        // immediately, without browser-owned persistence or replay.
        return;
      }
      // Keep turn_cancel durable until authoritative TurnFinished. This
      // reproduces a reload that receives an older working snapshot while
      // cancellation is already accepted by Host.
      if (command.type !== "turn_cancel")
        peer.send({ type: "command_ack", command_id: command.command_id, status: "committed" });
    });
    peers.add(peer);
    // A headless browser may reset the loopback socket at any time (this
    // suite models reconnects explicitly), so peer resets are lifecycle
    // events, not crashes: drain the error and let the close handler clean up.
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({
      type: "hello", snapshot: makeSnapshot(authoritativeSession),
      event_cursor: eventSequence, event_replay_floor: 0,
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`, commands,
    send(event) {
      eventSequence += 1;
      const envelope = { type: "semantic_event", event_seq: eventSequence, event };
      for (const peer of peers) peer.send(envelope);
    },
    getSession() { return authoritativeSession; },
    disconnect() { for (const peer of peers) peer.disconnect(); },
    getConnectionCount() { return connectionCount; },
    setSession(session) { authoritativeSession = session; },
    close() { return new Promise((resolve) => server.close(resolve)); },
  };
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
  const profile = await mkdtemp(join(tmpdir(), "timem-stop-ui-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",  "--no-sandbox", "--disable-dev-shm-usage",
      "--lang=zh-CN", "--accept-lang=zh-CN",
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
    // Pin the media preference so assertions cannot inherit the host OS
    // accessibility setting (the macOS 26 runner image enables system
    // Reduce Motion, which silently disabled every entrance animation).
    await call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "no-preference" }] });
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


async function main() {
 const host=await startHost(); const browser=await startBrowser(host.url);
 const path='applications/timem/tests/unit/web_host_tests.rs';
 try {
  await waitFor(()=>browser.evaluate(`document.body.textContent.includes('Long task')`),'initial snapshot');
  for(const stream of [false,true]) {
   await browser.evaluate(`localStorage.setItem('timem-web-locale-v1','zh'); localStorage.setItem('timem-web-stream-ui-mode-v1',${JSON.stringify(String(stream))})`);
   const action={event_id:'file-read',source:'core_topic',created_at_ms:Date.now(),payload:{session_id:'session-1',state:{name:'running'},topic:{name:'core.action',attributes:{}},payload:{action:'readfile',action_id:'file-read',status:'completed',input:{ender:{line_nr:15244},path,starter:{line_nr:15190}},elapsed_ms:1200,tool_output_bytes:4096,tool_output_preview:"file tail"}}};
   const event=(id,name,payload)=>({...action,event_id:id,payload:{...action.payload,topic:{name},payload}});
   const tool=(id,action,input,meta={})=>event(id,'core.action',{action,action_id:id,status:'completed',input,...meta});
   const memoText='检查默认设置，确认保留每个会话的选择。'.repeat(5);
   const memoInput={op:'update',text:memoText};
   host.setSession(makeSession({turns:[{...turn('turn-1'),events:[
    tool('timer-new','timer_after',{name:'build-check',prompt:'检查 CI 构建结果并汇报',delay_ms:600000},{elapsed_ms:15}),
    tool('timer-del','timer_cancel',{name:'build-check'},{elapsed_ms:8}),
    tool('memo-start','memo',memoInput,{action_id:'memo1',event:'execution_start',status:'running'}),
    event('memo-changed','core.memo',{op:'updated',active:true,text:memoText}),
    tool('memo-finish','memo',memoInput,{action_id:'memo1',event:'finish',elapsed_ms:0,tool_output_bytes:172}),
    action,
    tool('memory-search','memmgr',{type:'raw_chat',op:'search',search_text:'project'},{elapsed_ms:100,tool_output_bytes:512,tool_output_preview:'search tail'}),
    tool('memory-delete','memmgr',{type:'scratch',op:'delete',id:'scratch-id'}),
    tool('self-inspect','self_tool',{type:'params'}),
    tool('self-change','self_tool',{type:'cwd',new_path:'/work/project with spaces/frontend'},{elapsed_ms:0,tool_output_bytes:128,tool_output_preview:'cwd tail'}),
    tool('script','run_bash',{cmd:"python3 - <<'PY'\nprint(1)\nPY"},{elapsed_ms:100,tool_output_bytes:8192,tool_output_preview:'script tail'}),
    tool('result-only','run_bash',undefined,{tool_output_preview:'result without arguments'}),
    tool('edit','run_bash',{cmd:'touch sample.txt'},{elapsed_ms:1400,edits:[{path:'sample.txt',op:'modified',diff:null,added_lines:0,removed_lines:0,truncated:false,skip_reason:'binary',size_bytes:512}]}),
    tool('file-failed','readfile',{path:'missing.txt'},{status:'failed'}),
   ]}]}));
   await browser.call('Page.reload');
   try { await waitFor(()=>browser.evaluate(`!!document.querySelector('.file-tool-preview')`),'file preview mode '+stream); } catch(error) { console.log(await browser.evaluate(`document.body.innerText`)); throw error; }
   assert(await browser.evaluate(`document.querySelectorAll('.memory-search-icon .lucide-database-search').length===1`),'memory search icon only for search');
   assert(await browser.evaluate(`document.querySelectorAll('.memory-tool-icon .lucide-database').length===1`),'other memory operations use Database');
   assert(await browser.evaluate(`document.querySelectorAll('.self-tool-icon .lucide-eye').length===1 && !document.querySelector('.self-tool-icon .lucide-info')`),'self_tool uses Eye');
   assert(await browser.evaluate(`(() => {
     const query=document.querySelector('[data-banner-kind=self_tool]');
     const change=document.querySelector('[data-banner-kind=change_cwd]');
     return query?.querySelector('.tool-banner-label')?.textContent==='查看运行设置' &&
       change?.querySelector('.tool-banner-title')?.textContent==='切换工作目录' &&
       change.querySelector('.tool-banner-label')?.title==='切换目录到 /work/project with spaces/frontend' &&
       !change.textContent.includes('查看') && !change.textContent.includes('new_path');
   })()`),'a directory change is an action, not runtime inspection');
   assert(await browser.evaluate(`document.querySelectorAll('.tool-failure-icon .lucide-circle-x').length===1 && !document.querySelector('.stream-tool-status,.tool-activity-status')`),'failed tool replaces its native icon with one CircleX and no extra verdict');
   assert(await browser.evaluate(`(() => {
     const rows=[...document.querySelectorAll('.stream-tool-head, .tool-activity > summary, .tool-activity-static')];
     const success=rows.find(row=>row.querySelector('.file-tool-icon'));
     const failure=rows.find(row=>row.querySelector('.tool-failure-icon'));
     if(!success||!failure) return false;
     const successIcon=success.querySelector(':scope > b')?.getBoundingClientRect();
     const failureIcon=failure.querySelector(':scope > b')?.getBoundingClientRect();
     const successContent=success.querySelector('.file-tool-preview')?.getBoundingClientRect();
     const failureContent=failure.querySelector('.file-tool-preview')?.getBoundingClientRect();
     return success.firstElementChild?.tagName==='B' && failure.firstElementChild?.tagName==='B' &&
       !!successIcon && !!failureIcon && !!successContent && !!failureContent &&
       Math.abs(successIcon.left-failureIcon.left)<1 && Math.abs(successContent.left-failureContent.left)<1;
   })()`),'successful and failed tools share the same icon/content columns');
   assert(await browser.evaluate(`!document.querySelector('.stream-tool-toggle > svg, .tool-activity > summary > .tool-activity-chevron')`),'no persistent disclosure glyph');
   // Both the working panel and the continuous process use the shared tool renderer.
   await waitFor(()=>browser.evaluate(`!!document.querySelector('${stream?'.stream-continuous-process':'.turn-work-panel'} .file-tool-preview')`),'active layout '+stream);
   const bytesSel='.stream-tool-bytes,.tool-activity-bytes';
   const badges=await browser.evaluate(`[...document.querySelectorAll('${bytesSel}')].map(e=>({text:e.textContent.trim(),label:e.getAttribute('aria-label')||e.title,meta:e.closest('.stream-tool-meta,.tool-activity-meta')?.textContent}))`);
   assert(badges.length===2 && badges[0].text==='4KB' && badges[0].label.includes('4KB') && badges[0].meta==='|4KB|1.2s' && badges[1].meta==='|8KB|0.1s', 'ordinary tool keeps size and elapsed '+JSON.stringify(badges));
   assert(await browser.evaluate(`document.querySelectorAll('[data-banner-kind=memo_update]').length===1 && !document.querySelector('.memo-notice')`),'memo action and matching Host notice share a single row');
   assert(await browser.evaluate(`!document.querySelector('.stream-tool-result-preview')`),'no automatic results by default');
   for (const [kind,content,elapsed,size,tail] of [['memo_update',memoText,'0s','172B'],['memory_search','project','0.1s','512B','search tail'],['change_cwd','切换目录到 /work/project with spaces/frontend','0s','128B','cwd tail']]) {
    const head=`document.querySelector('[data-banner-kind=${kind}]').closest('.stream-tool-head,summary')`;
    const body=`(${head}).parentElement.querySelector('.tool-banner-details')`;
    const summary=await browser.evaluate(`(()=>{const h=${head};return {label:h.querySelector('.tool-banner-label')?.textContent,meta:h.querySelector('.stream-tool-meta,.tool-activity-meta')?.textContent,bytes:h.textContent.includes('${size}'),details:!!(${body})}})()`);
    assert(summary.label===content && summary.meta===elapsed && !summary.bytes && !summary.details,'compact '+kind+' '+JSON.stringify(summary));
    await browser.evaluate(`(${head}).click()`);
    await waitFor(()=>browser.evaluate(`(${body})?.innerText.includes('${size}') && (${body}).innerText.includes(${JSON.stringify(content)}) && !!(${body}).querySelector('.tool-banner-params-json')`),'expand size and full content '+kind);
    const preview=`(${head}).parentElement.querySelector('.stream-tool-result-preview-body')`;
    assert(await browser.evaluate(`(${preview})?.textContent`)===tail,'banner discloses its own result '+kind);
    await browser.evaluate(`(${head}).click()`);
    await waitFor(()=>browser.evaluate(`!(${body}) && !(${preview})`),'collapse details and result '+kind);
   }
   for(const width of [1280,390]) {
    await browser.call('Emulation.setDeviceMetricsOverride',{width,height:1000,deviceScaleFactor:1,mobile:false});
    for(const theme of ['dark','light']) {
     await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
     const alignment=await browser.evaluate(`(() => {
       const times=[...document.querySelectorAll('.stream-tool-elapsed,.tool-activity-duration')];
       const edges=times.map(t=>t.getBoundingClientRect().right);
       const column=document.querySelector('.file-tool-preview').closest('.stream-tool-run,.tool-activity').getBoundingClientRect();
       const card=document.querySelector('.stream-tool-row:has(.file-edits-panel)').getBoundingClientRect();
       const right=document.querySelector('.file-tool-preview').parentElement.querySelector('.stream-tool-elapsed,.tool-activity-duration').getBoundingClientRect().right;
       const fullWidth=document.querySelector('.turn-stream-tools').getBoundingClientRect().right;
       const eyes=[...document.querySelectorAll('.turn-stream-tools .lucide-eye,.tool-activity .lucide-eye')];
       return {right,edges,inset:column.right-right,cardGap:fullWidth-card.right,extraEyes:eyes.filter(e=>!e.closest('.self-tool-icon')).length};
     })()`);
     assert(alignment.edges.length===8 && alignment.edges.every(x=>Math.abs(x-alignment.right)<1) &&
       alignment.inset>=0 && alignment.inset<16 && Math.abs(alignment.cardGap)<1 && alignment.extraEyes===0,
       'elapsed times end at the same edge without trailing eyes '+stream+' '+width+' '+theme+' '+JSON.stringify(alignment));
     const visual=await browser.evaluate(`(()=>{
       const logos=[...document.querySelectorAll('.tool-banner-logo')];
       const colors=new Set(logos.map(e=>[getComputedStyle(e.querySelector('svg')).color,getComputedStyle(e).backgroundColor].join('/')));
       const labels=[...document.querySelectorAll('.tool-banner-label')];
       return {icons:logos.length,colors:colors.size,aligned:labels.every(e=>{
         const title=e.previousElementSibling,a=title.getBoundingClientRect(),b=e.getBoundingClientRect(),head=e.closest('.stream-tool-head,summary');
         return b.width>0 && b.left>=a.right && Math.abs((a.top+a.bottom-b.top-b.bottom)/2)<2 && head.scrollWidth<=head.clientWidth+1 &&
           Number(getComputedStyle(title).fontWeight)>=600 && getComputedStyle(e).fontWeight==='400' && parseFloat(getComputedStyle(e).fontSize)<parseFloat(getComputedStyle(title).fontSize);
       })};
     })()`);
     assert(visual.icons>=6 && visual.colors===1 && visual.aligned,'one palette and one line '+stream+' '+width+' '+theme+' '+JSON.stringify(visual));
     const info=await browser.evaluate(`(()=>{const p=document.querySelector('.file-tool-preview');p.scrollIntoView({block:'center'});const r=p.getBoundingClientRect();const n=p.querySelector('.file-tool-name').getBoundingClientRect();const range=p.querySelector('.file-tool-range');const row=p.closest('.stream-tool-run,.tool-activity-group');const parent=row?.parentElement;const rowWidth=row?.getBoundingClientRect().width??0;const parentWidth=parent?.getBoundingClientRect().width??0;const style=getComputedStyle(p);return {width:r.width,inside:n.left>=r.left&&n.right<=r.right+1,overflow:p.scrollWidth>p.clientWidth+1,range:range.textContent,name:p.querySelector('.file-tool-name').textContent,title:p.title,icon:!!document.querySelector('.file-tool-icon .lucide-square-text'),font:style.fontFamily,fontSize:style.fontSize,rowRatio:parentWidth?rowWidth/parentWidth:0};})()`);
     const expectedRatio=width<=720?1:.9;
     assert(info.width>0 && info.inside && !info.overflow && info.icon && info.font.includes('IBM Plex Mono') && info.fontSize==='11.5px' && Math.abs(info.rowRatio-expectedRatio)<.015,'geometry/font/width '+stream+' '+width+' '+theme+' '+JSON.stringify(info));
     assert(info.range.includes('15190–15244') && info.name==='web_host_tests.rs' && info.title.includes(path),'semantic content');
     const badgeInfo=await browser.evaluate(`(()=>{const b=document.querySelector(${JSON.stringify('BYTESSEL')});if(!b)return null;const r=b.getBoundingClientRect();const row=b.closest('.stream-tool-head,summary,.tool-activity-static');const rr=row?row.getBoundingClientRect():null;return {w:r.width,inside:!!rr&&r.right<=rr.right+1&&r.left>=rr.left-1,text:b.textContent.trim()};})()`.replace('BYTESSEL',bytesSel));
     assert(badgeInfo&&badgeInfo.w>0&&badgeInfo.inside&&badgeInfo.text==='4KB','result-size badge geometry '+stream+' '+width+' '+theme+' '+JSON.stringify(badgeInfo));
    }
   }
   const script=`document.querySelector('.stream-tool-command-preview[title^=python3]').parentElement`;
   const scriptEdge=await browser.evaluate(`(${script}).querySelector('.stream-tool-elapsed').getBoundingClientRect().right`);
   await browser.evaluate(`(${script}).click()`);
   await waitFor(()=>browser.evaluate(`document.querySelector('.stream-tool-result-preview-body')?.textContent==='script tail'`),'see script output by clicking its row');
   const expanded=`document.querySelector('.stream-tool-result-preview').closest('.stream-tool-row').querySelector('.stream-tool-head')`;
   assert(await browser.evaluate(`Math.abs((${expanded}).querySelector('.stream-tool-elapsed').getBoundingClientRect().right-${scriptEdge})<1`),'time stays in place after opening the command');
   await browser.evaluate(`(${expanded}).click()`);
   await waitFor(()=>browser.evaluate(`!document.querySelector('.stream-tool-result-preview')`),'restore compact command row');
   // A Host result can be the only detail; the row itself must still work.
   const outputOnly=`[...document.querySelectorAll('.stream-tool-head')].find(h=>h.querySelector('.bash-tool-icon') && !h.querySelector('.tool-invocation-preview'))`;
   await browser.evaluate(`(${outputOnly}).click()`);
   await waitFor(()=>browser.evaluate(`document.querySelector('.stream-tool-result-preview-body')?.textContent==='result without arguments'`),'result-only row disclosure');
   await browser.evaluate(`document.querySelector('.stream-tool-result-preview-collapse').click()`);
   await waitFor(()=>browser.evaluate(`(${outputOnly}).getAttribute('aria-expanded')==='false' && !document.querySelector('.stream-tool-result-preview')`),'collapse result-only row');
   // Timer lifecycle rows stay standalone and user-readable in both modes.
   {
    await browser.evaluate(`document.querySelectorAll('[data-banner-kind^=timer_]').forEach(e=>e.closest('.stream-tool-head,summary').click())`);
    await waitFor(()=>browser.evaluate(`document.querySelectorAll('.timer-tool-preview').length===2`),'timer details');
    const rows=await browser.evaluate(`[...document.querySelectorAll('.timer-tool-preview')].map(e=>e.textContent.trim())`);
    assert(rows.length===2,'two timer rows in mode '+stream+': '+JSON.stringify(rows));
    assert(rows[0].includes('新建定时')&&rows[0].includes('build-check')&&rows[0].includes('单次')&&rows[0].includes('10 分钟后')&&rows[0].includes('任务')&&rows[0].includes('检查 CI 构建结果'),'timer new copy '+JSON.stringify(rows));
    assert(rows[0].indexOf('600000')===-1&&rows[0].indexOf('after_ms')===-1,'no raw ms params '+JSON.stringify(rows));
    assert(rows[1].includes('删除定时')&&rows[1].includes('build-check'),'timer delete copy '+JSON.stringify(rows));
    const standalone=await browser.evaluate(`(()=>{const icon=document.querySelector('.lucide-calendar-clock');if(!icon)return null;const row=icon.closest('.stream-tool-head,summary,.tool-activity-static');const group=row?.closest('.tool-activity-group details,.stream-tool-run');return {icon:!!icon,absorbed:!!group,visible:row?row.getBoundingClientRect().height>0:false};})()`);
    assert(standalone&&standalone.icon&&!standalone.absorbed&&standalone.visible,'timer row standalone in mode '+stream+': '+JSON.stringify(standalone));
   }
   // Let disclosures above the click target finish their layout transition.
   await browser.evaluate(`Promise.all(document.getAnimations().filter(a=>a.effect?.target?.closest('.stream-tool-fold')).map(a=>a.finished.catch(()=>{})))`);
   const selector='.stream-tool-toggle,.tool-activity > summary';
   const toolRow=`[...document.querySelectorAll(${JSON.stringify(selector)})].find(r=>r.querySelector('.file-tool-preview'))`;
   assert(await browser.evaluate(`(() => {const row=(${toolRow});if(!row)return false;const children=[...row.children];const tool=children.findIndex(e=>e.tagName==='B');const preview=children.findIndex(e=>e.matches('.file-tool-preview,.stream-tool-command-preview,.tool-activity-command'));const visibleStatus=children.find(e=>e.matches('.stream-tool-status-slot,.tool-activity-running-marker,.stream-tool-status,.tool-activity-status'));return !visibleStatus&&tool===0&&preview>tool&&!row.textContent.includes('✓');})()`),'completed tool removes status marker and shifts left');
   await browser.evaluate(`(${toolRow}).scrollIntoView({block:'center',behavior:'instant'})`);
   await waitFor(()=>browser.evaluate(`(()=>{const e=(${toolRow}),r=e.getBoundingClientRect();return e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))})()`),'pointer target in viewport');
   await browser.evaluate(`(${toolRow}).dispatchEvent(new MouseEvent('mouseover',{bubbles:true}))`);
   assert(await browser.evaluate(`getComputedStyle((${toolRow})).cursor==='pointer'`),'whole row has pointer affordance');
   const hit=await browser.evaluate(`(()=>{const e=(${toolRow}),r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2};})()`);
   for(const type of ['mousePressed','mouseReleased']) await browser.call('Input.dispatchMouseEvent',{type,x:hit.x,y:hit.y,button:'left',clickCount:1});
   const detailOf=`((${toolRow}).closest('details,.stream-tool-merged-item')?.querySelector('.stream-tool-detail,.tool-activity-body'))`;
   await waitFor(()=>browser.evaluate(`(${toolRow}).getAttribute('aria-expanded')==='true'`),'pointer expands details');
   assert(await browser.evaluate(`(${detailOf})?.textContent.includes('line_nr')===true`),'original parameters preserved');
   const output=`(${toolRow}).parentElement.querySelector('.stream-tool-result-preview-body')`;
   assert(await browser.evaluate(`(${output})?.textContent==='file tail'`),'pointer opens the read-only result with the parameters');
   await browser.call('Browser.grantPermissions',{origin:await browser.evaluate('location.origin'),permissions:['clipboardReadWrite','clipboardSanitizedWrite']});
   await browser.evaluate(`document.querySelector('.stream-tool-result-preview-copy').click()`);
   await waitFor(()=>browser.evaluate(`!!document.querySelector('.stream-tool-result-preview-copy.copy-success')`),'copy result succeeds');
   assert(await browser.evaluate('navigator.clipboard.readText()')==='file tail','copied only result text');
   await browser.evaluate(`(${toolRow}).focus()`);
   for(const type of ['keyDown','keyUp']) await browser.call('Input.dispatchKeyEvent',{type,key:' ',code:'Space',windowsVirtualKeyCode:32});
   await waitFor(()=>browser.evaluate(`(${toolRow}).getAttribute('aria-expanded')==='false' && !(${output})`),'keyboard collapses details and output');
   for(const type of ['keyDown','keyUp']) await browser.call('Input.dispatchKeyEvent',{type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
   await waitFor(()=>browser.evaluate(`(${output})?.textContent==='file tail'`),'keyboard reopens result');
  }
  // wait_event work card: one human header with the exact typed timeout, no
  // raw tool name or argument in the visible row or its accessibility labels,
  // the raw arguments only inside the expanded diagnostic details.
  const waitTool=(id,input,meta={})=>({event_id:id,source:'core_topic',created_at_ms:Date.now(),payload:{session_id:'session-1',state:{name:'running'},topic:{name:'core.action',attributes:{}},payload:{action:'wait_event',action_id:id,status:'completed',input,...meta}}});
  // One terminal frame, then silence. No handoff, reply, or Turn completion.
  for (const [stream, status, hold] of [[true,'completed',''],[false,'timeout',''],[true,'completed','focus'],[true,'failed','selection']]) {
   const id=`wait-${status}-${hold}`, input={expect_event:'Waiting for a reply',timeout_secs:600};
   const start=waitTool(id,input,{event:'execution_start',status:'running'});
   const ordinary=waitTool('adjacent',{cmd:'echo adjacent'},{action:'run_bash',event:'finish',elapsed_ms:20});
   host.setSession(makeSession({turns:[{...turn('turn-1'),events:[start,ordinary]}]}));
   await browser.evaluate(`localStorage.setItem('timem-web-stream-ui-mode-v1','${stream}')`);
   await browser.call('Page.reload');
   const item=`document.querySelector('.wait-event-reason')?.closest('.stream-tool-merged-item')`;
   await waitFor(()=>browser.evaluate(`!!(${item})?.querySelector('.stream-tool-dot') && !(${item}).inert && (${item}).offsetHeight>0`),'active wait visible');
   await browser.evaluate(`window.waitNode=(${item}); true`);
   if(hold==='focus') await browser.evaluate(`window.waitNode.querySelector('.stream-tool-head').focus()`);
   if(hold==='selection') await browser.evaluate(`window.getSelection().selectAllChildren(window.waitNode.querySelector('bdi'))`);
   if(hold) await browser.evaluate(`new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))`);
   const end=waitTool(id,input,{event:'finish',status,elapsed_ms:48,tool_output_preview:'event received'});
   host.send({type:'core_topic',session_id:'session-1',turn_id:'turn-1',turn_event_id:id+'-finish',created_at_ms:end.created_at_ms,event:end.payload});
   await waitFor(()=>browser.evaluate(`!!(${item}) && !(${item}).querySelector('.stream-tool-dot')`),'terminal delivered');
   if(hold) {
    assert(await browser.evaluate(`!window.waitNode.inert && (${item})===window.waitNode && ${hold==='focus'?"window.waitNode.contains(document.activeElement)":"getSelection().toString()==='Waiting for a reply'"}`),'interaction protected '+hold);
    await browser.evaluate(`getSelection().removeAllRanges(); document.querySelector('.stream-tool-run-toggle').focus()`);
   }
   const state=await browser.evaluate(`(()=>{const w=${item}, run=w.closest('.stream-tool-run'); return {same:w===window.waitNode,inert:w.inert,expanded:run.querySelector('.stream-tool-run-toggle')?.getAttribute('aria-expanded'),rows:run.querySelectorAll('.stream-tool-row').length,ordinary:!!run.querySelector('.stream-tool-merged-item:not(.merged) .bash-tool-icon')};})()`);
   console.log('WAIT TERMINAL',stream,status,hold,state);
   assert(state.same && state.inert && state.expanded==='false' && state.rows===2 && state.ordinary,'terminal wait alone folds without a next event');
   await waitFor(()=>browser.evaluate(`window.waitNode.offsetHeight===0`),'wait fully folded');
   await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click()`);
   await waitFor(()=>browser.evaluate(`!window.waitNode.inert && window.waitNode.offsetHeight>0`),'reopen same row');
   await browser.evaluate(`window.waitNode.querySelector('.stream-tool-head').click()`);
   await waitFor(()=>browser.evaluate(`window.waitNode.innerText.includes('timeout_secs=600') && window.waitNode.innerText.includes('event received')`),'restored wait details and result');
  }
  host.setSession(makeSession({turns:[{...turn('turn-1'),events:[
   waitTool('we-600',{timeout_secs:600},{elapsed_ms:1000,event:'finish'}),
   waitTool('we-1800',{timeout_secs:1800},{elapsed_ms:1000,event:'finish'}),
   waitTool('we-1801',{timeout_secs:1801},{elapsed_ms:1000,event:'finish'}),
   waitTool('we-65',{timeout_secs:65},{elapsed_ms:1000,event:'finish'}),
   waitTool('we-primitive',600,{elapsed_ms:1000,event:'finish'}),
   waitTool('we-failed',{timeout_secs:600},{elapsed_ms:1000,status:'failed',event:'finish'}),
   waitTool('we-running',{timeout_secs:600},{status:'running',event:'start'}),
  ]}]}));
  const waitRows=`[...document.querySelectorAll('.stream-tool-head')].filter(r=>r.querySelector('.wait-event-tool-icon,.tool-failure-icon'))`;
  for(const locale of ['zh','en']) {
   await browser.evaluate(`localStorage.setItem('timem-web-locale-v1',${JSON.stringify(locale)}); localStorage.setItem('timem-web-stream-ui-mode-v1','false')`);
   await browser.call('Page.reload');
   await waitFor(()=>browser.evaluate(`document.querySelectorAll('.wait-event-tool-icon').length===6`),'wait_event rows rendered '+locale);
   await browser.evaluate(`document.querySelector('.stream-tool-run-toggle[aria-expanded=false]')?.click()`);
   const copy=locale==='zh'
    ? {action:'等待工作更新',m600:'等待工作更新（超时: 10min）',m1800:'等待工作更新（超时: 30min）',m65:'等待工作更新（超时: 1min 5s）'}
    : {action:'Waiting for work updates',m600:'Waiting for work updates (timeout: 10min)',m1800:'Waiting for work updates (timeout: 30min)',m65:'Waiting for work updates (timeout: 1min 5s)'};
   for(const width of [1280,320]) {
    await browser.call('Emulation.setDeviceMetricsOverride',{width,height:1000,deviceScaleFactor:1,mobile:width<600});
    for(const theme of ['dark','light']) {
     await browser.evaluate(`document.documentElement.dataset.theme=${JSON.stringify(theme)}`);
     const info=await browser.evaluate(`(() => ${waitRows}.map(row => ({
       preview: row.querySelector('.wait-event-tool-preview')?.textContent ?? null,
       iconTitle: row.querySelector('.wait-event-tool-icon')?.getAttribute('title') ?? null,
       iconSr: row.querySelector('.wait-event-tool-icon .sr-only')?.textContent ?? null,
       iconSize: (() => { const svg=row.querySelector('.wait-event-tool-icon svg'); if(!svg) return null; const r=svg.getBoundingClientRect(); return [r.width,r.height]; })(),
       color: (() => { const i=row.querySelector('.wait-event-tool-icon'); return i?getComputedStyle(i).color:null; })(),
       circleX: !!row.querySelector('.tool-failure-icon .lucide-circle-x'),
       running: !!row.querySelector('.stream-tool-dot'),
       text: row.textContent.replace(/\\s+/g,' ').trim(),
       ariaLabel: row.getAttribute('aria-label') ?? '',
       overflow: row.scrollWidth > row.clientWidth + 1,
     })))()`);
     assert(info.length===7,'seven wait_event rows '+[locale,width,theme].join('/'));
     const previews=info.map(r=>r.preview);
     const count=t=>previews.filter(p=>p===t).length;
     assert(count(copy.m600)===3,'600 completed, failed and running rows read 10min '+[locale,width,theme].join('/'));
     assert(count(copy.m1800)===1,'1800 reads 30min '+[locale,width,theme].join('/'));
     assert(count(copy.m65)===1,'65 reads 1min 5s '+[locale,width,theme].join('/'));
     assert(count(copy.action)===2,'out-of-range 1801 and primitive input rows read the action without a duration '+[locale,width,theme].join('/'));
     assert(info.filter(r=>r.circleX).length===1,'failed row alone shows CircleX '+[locale,width,theme].join('/'));
     assert(info.filter(r=>r.running).length===1,'running row alone carries the running marker '+[locale,width,theme].join('/'));
     assert(info.every(r=>!/wait_event|timeout_secs/.test(r.text)&&!/wait_event|timeout_secs/.test(r.ariaLabel)),'no raw name or argument in visible text or aria-label '+[locale,width,theme].join('/'));
     assert(info.filter(r=>!r.circleX).every(r=>r.iconTitle===copy.action&&r.iconSr===copy.action),'icon title and sr-only carry the localized action '+[locale,width,theme].join('/'));
     assert(info.filter(r=>!r.circleX).every(r=>r.iconSize&&Math.abs(r.iconSize[0]-14)<0.6&&Math.abs(r.iconSize[1]-14)<0.6),'icon is 14px '+[locale,width,theme].join('/'));
     assert(info.every(r=>!r.overflow),'no horizontal overflow '+[locale,width,theme].join('/'));
     const expectedColor=theme==='dark'?'rgb(154, 167, 184)':'rgb(91, 107, 128)';
     assert(info.filter(r=>!r.circleX).every(r=>r.color===expectedColor),'icon colour follows the theme '+[locale,width,theme].join('/'));
    }
   }
   // The raw arguments stay available in the expanded diagnostic details.
   await browser.call('Emulation.setDeviceMetricsOverride',{width:1280,height:1000,deviceScaleFactor:1,mobile:false});
   const firstWait=`(${waitRows})[0]`;
   await browser.evaluate(`(${firstWait}).click()`);
   await waitFor(()=>browser.evaluate(`(${firstWait}).getAttribute('aria-expanded')==='true'`),'wait_event details expand '+locale);
   const waitDetail=`((${firstWait}).parentElement.innerText)`;
   assert(await browser.evaluate(`/${'timeout_secs=600'}/.test(${waitDetail})`),'expanded details keep timeout_secs=600 '+locale);
   assert(await browser.evaluate(`!/${'timeout_secs'}/.test((${firstWait}).innerText)`),'collapsed header never shows timeout_secs '+locale);
  }
  // Both the expanded work frame and retained stream use StreamToolRow.
  const longReason='正在等'+ '图'.repeat(113) + '上传完成';
  const reasons=['正在等图片上传完成','Waiting for <img> & details',longReason];
  const states=['completed','failed','running'];
  host.setSession(makeSession({turns:[{...turn('turn-1'),events:reasons.map((reason,i)=>
   waitTool('reason-'+i,{expect_event:' '+reason+' ',timeout_secs:65},{status:states[i],event:i===2?'start':'finish',...(i===2?{}:{elapsed_ms:1234})}))}]}));
  for(const stream of [false,true]) {
   const locale=stream?'en':'zh';
   await browser.evaluate(`localStorage.setItem('timem-web-locale-v1','${locale}'); localStorage.setItem('timem-web-stream-ui-mode-v1','${stream}')`);
   await browser.call('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:stream?'reduce':'no-preference'}]});
   await browser.call('Page.reload');
   await waitFor(()=>browser.evaluate(`document.querySelectorAll('.wait-event-reason').length===3`),'wait reasons restored '+locale);
   await browser.evaluate(`document.querySelector('.stream-tool-run-toggle[aria-expanded=false]')?.click()`);
   await waitFor(()=>browser.evaluate(`[...document.querySelectorAll('.wait-event-reason')].every(p=>p.getBoundingClientRect().height>0)`),'reasons visible');
   for(const width of [1280,320]) {
    await browser.call('Emulation.setDeviceMetricsOverride',{width,height:900,deviceScaleFactor:1,mobile:width===320});
    for(const theme of ['dark','light']) {
     await browser.evaluate(`document.documentElement.dataset.theme='${theme}'`);
     const info=await browser.evaluate(`Array.from(document.querySelectorAll('.wait-event-reason'),p=>{
       const row=p.closest('.stream-tool-head'), r=row.getBoundingClientRect(), box=p.getBoundingClientRect();
       const limit=p.querySelector('.wait-event-limit'), reason=p.querySelector('bdi');
       const rects=Array.from(reason.getClientRects()).concat(limit.getBoundingClientRect());
       return {reason:reason.textContent,text:row.textContent,label:row.getAttribute('aria-label'),limit:limit.textContent,
        state:row.querySelector('.stream-tool-dot')?'running':row.querySelector('.tool-failure-icon')?'failed':'completed',
        icon:!!row.querySelector('.wait-event-tool-icon svg'),plain:!p.querySelector('img'),framed:!!row.closest('.turn-work-panel'),
        primary:parseFloat(getComputedStyle(p).fontSize)>parseFloat(getComputedStyle(limit).fontSize),
        inside:box.width>0&&r.left>=-1&&r.right<=innerWidth+1&&row.scrollWidth<=row.clientWidth+1&&rects.every(t=>t.left>=box.left-1&&t.right<=box.right+1&&t.top>=r.top-1&&t.bottom<=r.bottom+1),
        lines:reason.getClientRects().length,w:box.width,h:box.height};
     })`);
     console.log('WAIT',locale,width,theme,JSON.stringify(info));
     for(const [i,reason] of reasons.entries()) {
      const item=info.find(r=>r.reason===reason);
      assert(item?.inside&&item.primary&&item.plain&&item.framed===!stream,'unclipped primary reason in correct layout');
      assert(item.state===states[i]&&item.icon===(i!==1),'wait state matches Host');
      assert(item.limit===(stream?'Timeout: 1min 5s':'超时: 1min 5s')&&item.label.includes(reason)&&item.label.includes(item.limit),'localized accessible wait');
      assert(item.text.split(reason).length===2&&!/等待工作更新|Waiting for work updates|expect_event|timeout_secs/.test(item.text+item.label),'one reason without generic or raw duplication');
      if(width===320&&i===2) assert(item.lines>1,'120 characters wrap');
     }
    }
   }
   const header=`document.querySelector('.wait-event-reason').closest('.stream-tool-head')`;
   await browser.evaluate(`(${header}).focus()`);
   for(const type of ['keyDown','keyUp']) await browser.call('Input.dispatchKeyEvent',{type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
   await waitFor(()=>browser.evaluate(`(${header}).getAttribute('aria-expanded')==='true'&&(${header}).parentElement.innerText.includes('expect_event=')&&(${header}).parentElement.innerText.includes('timeout_secs=65')`),'wait diagnostics by keyboard');
  }
  // A fresh hello must replace the running wait, not duplicate the old row.
  const count=host.getConnectionCount();
  host.setSession(makeSession({turns:[{...turn('turn-1'),events:[
   waitTool('reason-2',{expect_event:longReason,timeout_secs:65},{status:'completed',event:'finish',elapsed_ms:1750}),
  ]}]}));
  host.disconnect();
  await waitFor(()=>host.getConnectionCount()>count,'socket reconnect');
  await waitFor(()=>browser.evaluate(`document.querySelectorAll('.wait-event-reason').length===1 && document.querySelector('.wait-event-reason bdi')?.textContent===${JSON.stringify(longReason)} && !document.querySelector('.stream-tool-dot')`),'restored settled reason');
  // A fast standalone wait can start and finish in the same render batch.
  host.setSession(makeSession());
  await browser.call('Page.reload');
  await waitFor(()=>browser.evaluate(`document.body.innerText.includes('Long task') && !document.querySelector('.stream-tool-run')`),'empty working turn');
  const at=Date.now();
  for(const [phase,status,elapsed] of [['execution_start','running',0],['finish','completed',48]]) {
   const packet=waitTool('fast',{expect_event:'Waiting for a reply',timeout_secs:600},{event:phase,status,
    ...(elapsed?{elapsed_ms:elapsed,tool_output_preview:'event received'}:{})});
   host.send({type:'core_topic',session_id:'session-1',turn_id:'turn-1',turn_event_id:'fast-'+phase,created_at_ms:at+elapsed,event:packet.payload});
  }
  await waitFor(()=>browser.evaluate(`document.querySelectorAll('.stream-tool-row').length===1 && document.querySelector('.stream-tool-run.merged .stream-tool-merged-item[inert]')?.offsetHeight===0 && document.querySelector('.stream-tool-run-toggle[aria-expanded=false] .stream-tool-count')?.textContent==='x1'`),'fast standalone wait folds without a next event');
  await browser.evaluate(`document.querySelector('.stream-tool-run-toggle').click();`);
  await waitFor(()=>browser.evaluate(`document.querySelector('.stream-tool-merged-item:not([inert])')?.offsetHeight>0`),'fast wait reopens');
  await browser.evaluate(`document.querySelector('.stream-tool-head').click()`);
  await waitFor(()=>browser.evaluate(`document.querySelector('.stream-tool-row').innerText.includes('event received') && document.querySelector('.stream-tool-row').innerText.includes('timeout_secs=600')`),'fast wait diagnostics restored');
  console.log('PASS standalone 48ms wait: execution_start + finish only, x1 folded, restored arguments and result');
  console.log('PASS wait reasons: frame + retained, 120 scalars, keyboard diagnostics, reduced motion, socket reconnect');
  console.log('PASS tool presentation: ordinary/stream elapsed alignment, no trailing eyes, copy/reopen results, Eye self_tool, single CircleX failure icon, inline memo/search, single palette, size on disclosure, semantic summaries, standalone user-readable timer lifecycle rows, pointer/keyboard, light/dark, 390px, wait_event human header with exact timeout (zh/en, 1280/320, light/dark, raw args only in details)');
 } finally {await browser.close();await host.close();}
}
await main();
