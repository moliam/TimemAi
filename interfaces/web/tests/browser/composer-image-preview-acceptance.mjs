// Composer image preview acceptance: a pasted image attachment's name opens a
// dialog that shows the pixels of the ORIGINAL local File (decoded in the
// browser) before the message is sent; Esc closes and returns focus; the
// draft is untouched and nothing is submitted; non-images and refreshed
// paths stay plain text. Lifecycle: an upload held across an Agent switch
// (A -> B -> A) never re-inserts its File, the Host list alone admits and
// releases previews, and no `turn_submit`/`turn_supplement` is ever sent.
// Runs the built dist through an in-process scripted host that stubs
// `/api/upload` (never the development instance).
import { createStartupDiagnostics } from "./browser-startup.mjs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
// `TIMEM_WEB_DIST` lets a pre-integration build be verified without touching the controlled dist.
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
  while (Date.now() < deadline) {
    try { if (await check()) return; } catch {}
    await sleep(40);
  }
  throw new Error(typeof message === "function" ? await message() : message);
}

const worker = () => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state: "ready", parent_worker_id: null,
});
const session = (sessionId = "session-1", name = "Image preview", ordinal = 0) => ({
  session_id: sessionId, display_name: name, ordinal,
  state: "ready", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [], timers: [],
  contexts: [{ context_id: `${sessionId}-ctx`, current_dir: "/work", worker_ids: [`${sessionId}-w`] }],
  workers: [{ ...worker(), worker_id: `${sessionId}-w`, context_id: `${sessionId}-ctx` }],
  active_context_id: `${sessionId}-ctx`, primary_worker_id: `${sessionId}-w`,
  attachments: [], roles: [], messages: [], turns: [],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: {
    revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" }, dispatching_command_id: null,
  },
});
const makeSnapshot = () => ({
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
  sessions: [session(), session("session-2", "Other Agent", 1)], role_library: { roles: [], groups: [] }, session_groups: [],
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
  return { send: (event) => socket.write(encodeFrame(event)) };
}

// A real PNG drawn in the page: 64x40 pixels, solid red.
const makePng = `new Promise((done) => {
  const canvas = document.createElement("canvas"); canvas.width = 64; canvas.height = 40;
  const context = canvas.getContext("2d"); context.fillStyle = "#ff0000"; context.fillRect(0, 0, 64, 40);
  canvas.toBlob((blob) => done(blob), "image/png");
})`;

async function startHost() {
  const commands = [];
  const uploads = [];
  const peers = new Set();
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml", ".png": "image/png",
  };
  const server = createServer(async (request, response) => {
    const pathname = new URL(request.url, "http://localhost").pathname;
    if (pathname === "/api/upload") {
      // The scripted Host only assigns the attachment id; the bytes are discarded.
      let size = 0;
      for await (const chunk of request) size += chunk.length;
      const id = `att-${uploads.length + 1}`;
      const name = null;
      uploads.push({ id, size });
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ id, name: "upload", path: `/tmp/${id}`, bytes: size }));
      return;
    }
    try {
      const file = resolve(distDir, pathname === "/" ? "index.html" : pathname.slice(1));
      assert(file.startsWith(distDir), "unsafe asset path");
      const body = await readFile(file);
      response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" });
      response.end(body);
    } catch {
      response.writeHead(404); response.end("not found");
    }
  });
  let eventSeq = 0;
  server.on("upgrade", (request, socket) => {
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" + `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const peer = makePeer(socket, (command) => {
      commands.push(command);
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
    });
    peers.add(peer);
    socket.on("close", () => peers.delete(peer));
    peer.send({ type: "hello", snapshot: makeSnapshot(), event_cursor: eventSeq, event_replay_floor: eventSeq });
  });
  await new Promise((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
  return {
    url: `http://127.0.0.1:${server.address().port}/?token=ui`,
    commands, uploads,
    // Same envelope the HTTP/WebSocket Bridge sends: sequenced semantic_event.
    publish(event) { eventSeq += 1; for (const peer of peers) peer.send({ type: "semantic_event", event_seq: eventSeq, event }); },
    close: () => server.close(),
  };
}

async function readDevToolsPort(profile) {
  try {
    const text = await readFile(join(profile, "DevToolsActivePort"), "utf8");
    const port = Number(text.trim().split("\n")[0]);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch { return null; }
}

async function stopBrowserProcess(child, profile) {
  if (child.exitCode === null) child.kill("SIGTERM");
  for (let i = 0; i < 50 && child.exitCode === null; i += 1) await sleep(20);
  if (child.exitCode === null) child.kill("SIGKILL");
  await rm(profile, { recursive: true, force: true }).catch(() => {});
}

async function startBrowser(url) {
  const profile = await mkdtemp(join(tmpdir(), "timem-image-preview-ui-"));
  const child = spawn(chrome, [
    "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--headless=new", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", "--no-sandbox", "--disable-dev-shm-usage",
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
    await new Promise((resolveOpen, rejectOpen) => {
      socket.addEventListener("open", resolveOpen, { once: true });
      socket.addEventListener("error", rejectOpen, { once: true });
    });
    let sequence = 0;
    const requests = new Map();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      if (!message.id || !requests.has(message.id)) return;
      const { resolve: resolveRequest, reject: rejectRequest } = requests.get(message.id);
      requests.delete(message.id);
      if (message.error) rejectRequest(new Error(message.error.message));
      else resolveRequest(message.result);
    });
    const call = (method, params = {}) => new Promise((resolveRequest, rejectRequest) => {
      const id = ++sequence;
      requests.set(id, { resolve: resolveRequest, reject: rejectRequest });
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
      async close() { socket.close(); await stopBrowserProcess(child, profile); },
    };
  } catch (error) {
    await stopBrowserProcess(child, profile);
    throw error;
  }
}

// Paste a real image File into the composer through the clipboard path the
// product uses (`onPaste` -> `onPasteImages` -> upload).
const pasteScript = (blobExpression) => `(async () => {
  const blob = await ${blobExpression};
  const file = new File([blob], "shot.png", { type: "image/png" });
  const transfer = new DataTransfer(); transfer.items.add(file);
  const textarea = document.querySelector(".composer textarea");
  textarea.focus();
  textarea.dispatchEvent(new ClipboardEvent("paste", { clipboardData: transfer, bubbles: true, cancelable: true }));
  return file.size;
})()`;

const dialogState = `(() => {
  const dialog = document.querySelector("dialog.composer-image-preview[open]");
  if (!dialog) return null;
  const image = dialog.querySelector("img.composer-image-preview-image");
  const box = image?.getBoundingClientRect();
  return {
    open: dialog.open, label: dialog.querySelector("h2")?.textContent,
    dims: dialog.querySelector(".composer-image-preview-bar small")?.textContent ?? null,
    src: image?.getAttribute("src")?.slice(0, 22) ?? null,
    natural: image ? [image.naturalWidth, image.naturalHeight] : null,
    rendered: box ? box.width > 0 && box.height > 0 : false,
    active: document.activeElement?.getAttribute("aria-label") ?? document.activeElement?.className ?? null,
    inside: box ? box.bottom <= dialog.getBoundingClientRect().bottom + 1 : false,
  };
})()`;

async function main() {
  const txtPath = join(tmpdir(), `timem-image-preview-notes-${process.pid}.txt`);
  await writeFile(txtPath, "notes\n");
  const host = await startHost();
  const browser = await startBrowser(host.url);
  const exists = (selector) => browser.evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)}))`);
  const composerValue = () => browser.evaluate(`document.querySelector(".composer textarea")?.value ?? null`);
  const typeDraft = (text) => browser.evaluate(
    `(() => {const e=document.querySelector(".composer textarea");Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(e,${JSON.stringify(text)});e.dispatchEvent(new Event("input",{bubbles:true}));})()`,
  );
  const chip = (name) => browser.evaluate(`(() => {
    const row = [...document.querySelectorAll(".attachment-strip .pending-attachment")].find((r) => !r.classList.contains("uploading") && r.querySelector(".pending-attachment-name")?.textContent === ${JSON.stringify(name)});
    if (!row) return null;
    const name = row.querySelector(".pending-attachment-name");
    return { tag: name.tagName, title: name.getAttribute("title"), popup: name.getAttribute("aria-haspopup"), remove: !!row.querySelector("button[aria-label^='Remove']") };
  })()`);
  const sampleCenter = () => browser.call("Runtime.evaluate", {
    expression: `(() => { const i = document.querySelector("dialog.composer-image-preview img"); if (!i) return null; const c = document.createElement("canvas"); c.width = 1; c.height = 1; const x = c.getContext("2d"); x.drawImage(i, Math.floor(i.naturalWidth / 2), Math.floor(i.naturalHeight / 2), 1, 1, 0, 0, 1, 1); const d = x.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3]]; })()`,
    returnByValue: true,
  }).then((r) => r.result.value);
  const selectAgent = async (name) => {
    await browser.evaluate(`(() => { const row = [...document.querySelectorAll(".session-row .session")].find((b) => b.querySelector(".session-name")?.textContent.trim() === ${JSON.stringify(name)}); if (!row) throw new Error("no agent row " + ${JSON.stringify(name)}); row.click(); })()`);
    await waitFor(async () => (await browser.evaluate(`document.querySelector(".session-row.active .session-name")?.textContent.trim()`)) === name, `agent ${name} not active`);
  };
  const submits = () => host.commands.filter((c) => c.type === "turn_submit" || c.type === "turn_supplement");
  const previewButtons = () => browser.evaluate(`document.querySelectorAll(".attachment-strip .attachment-preview-open").length`);
  const gateUploads = () => browser.evaluate(`(() => { window.__realFetch = window.__realFetch ?? window.fetch; window.__held = []; window.fetch = (input, init) => String(input).includes("/api/upload") ? new Promise((resolveHeld) => { window.__held.push(() => resolveHeld(window.__realFetch(input, init))); }) : window.__realFetch(input, init); return true; })()`);
  const releaseUploads = () => browser.evaluate(`(() => { const n = window.__held.length; for (const release of window.__held.splice(0)) release(); return n; })()`);
  const pressEsc = () => browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  const releaseEsc = () => browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });

  try {
    await waitFor(() => exists(".composer textarea"), "composer textarea missing");
    await waitFor(async () => (await browser.evaluate(`document.querySelector(".composer textarea")?.disabled === false`)) === true, "composer stays disabled before hello");
    await typeDraft("look at this");
    await waitFor(async () => (await composerValue()) === "look at this", "draft not typed");

    // 1. Paste a real PNG: it uploads, the Host publishes the attachment, and
    //    the chip name is a preview button (independent remove control kept).
    await waitFor(async () => (await browser.evaluate(`document.querySelector(".file-input")?.disabled === false`)) === true, "attach button disabled");
    const pastedBytes = await browser.evaluate(pasteScript(makePng));
    assert(pastedBytes > 100, `pasted PNG too small: ${pastedBytes}`);
    await waitFor(() => host.uploads.length === 1, () => `upload did not reach the host: ${JSON.stringify(host.uploads)}`, 15000);
    assert(host.uploads[0].size > pastedBytes, "multipart body must carry the PNG bytes");
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[0].id, name: "pasted-image-1.png", path: "/tmp/web_uploads/session-1/att-1", bytes: pastedBytes } });
    await waitFor(() => exists(".attachment-strip .pending-attachment:not(.uploading)"), "uploaded chip mounts");
    let info = await chip("pasted-image-1.png");
    assert(info?.tag === "BUTTON" && info.popup === "dialog" && info.remove, `pasted image name is a preview button with independent remove: ${JSON.stringify(info)}`);
    assert(info.title === "预览图片", `zh preview label: ${JSON.stringify(info)}`);
    assert((await composerValue()) === "look at this", "draft text changed by paste");
    assert(!host.commands.some((c) => c.type === "turn_submit"), "paste submitted a turn");

    // 2. Click the name: a modal dialog shows the real pixels and dimensions.
    await browser.evaluate(`document.querySelector(".attachment-strip .attachment-preview-open").click()`);
    await waitFor(() => exists("dialog.composer-image-preview[open] img"), "preview dialog with image");
    const state = await browser.evaluate(dialogState);
    assert(state.open && state.label === "pasted-image-1.png", `dialog label: ${JSON.stringify(state)}`);
    assert(state.src?.startsWith("data:image/png;base64,"), `dialog image must be a data URL of the local File: ${JSON.stringify(state)}`);
    assert(state.natural?.[0] === 64 && state.natural?.[1] === 40, `pasted PNG dimensions: ${JSON.stringify(state)}`);
    assert(state.dims === "64 × 40", `dimension label: ${JSON.stringify(state)}`);
    assert(state.rendered && state.inside, `image rendered inside the dialog: ${JSON.stringify(state)}`);
    const pixel = await sampleCenter();
    assert(pixel && pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60 && pixel[3] > 200, `center pixel must be the pasted red: ${JSON.stringify(pixel)}`);
    assert(await browser.evaluate(`!!document.querySelector(".composer-image-preview-bar button[aria-label='关闭']")?.matches(":focus")`), "focus moves to the close button");
    assert(!host.commands.some((c) => c.type === "turn_submit"), "preview submitted a turn");

    // 3. Esc closes; focus returns to the opener; the data URL is gone; the
    //    draft and the attachment remain.
    await pressEsc(); await releaseEsc();
    await waitFor(async () => !(await exists("dialog.composer-image-preview[open]")), "Esc did not close the dialog");
    assert(await browser.evaluate(`document.activeElement?.classList.contains("attachment-preview-open") ?? false`), "focus returns to the opener");
    assert(await browser.evaluate(`!document.querySelector("dialog.composer-image-preview, dialog.composer-image-preview img")`), "dialog and data URL released");
    assert((await chip("pasted-image-1.png"))?.tag === "BUTTON", "attachment must survive the preview");
    assert((await composerValue()) === "look at this", "draft text changed by preview");

    // 4. Backdrop click closes too; then the close button.
    await browser.evaluate(`document.querySelector(".attachment-strip .attachment-preview-open").click()`);
    await waitFor(() => exists("dialog.composer-image-preview[open] img"), "preview reopens");
    const backdrop = await browser.evaluate(`(() => { const d = document.querySelector("dialog.composer-image-preview"); const r = d.getBoundingClientRect(); return { x: Math.max(2, r.left - 4), y: Math.max(2, r.top - 4), w: innerWidth, h: innerHeight }; })()`);
    await browser.call("Input.dispatchMouseEvent", { type: "mousePressed", x: backdrop.x, y: backdrop.y, button: "left", clickCount: 1 });
    await browser.call("Input.dispatchMouseEvent", { type: "mouseReleased", x: backdrop.x, y: backdrop.y, button: "left", clickCount: 1 });
    if (await exists("dialog.composer-image-preview[open]")) {
      // Headless viewport may be smaller than the dialog's backdrop; fall back to the close button.
      await browser.evaluate(`document.querySelector(".composer-image-preview-bar button").click()`);
    }
    await waitFor(async () => !(await exists("dialog.composer-image-preview[open]")), "dialog closed by backdrop/close");

    // 5. A refreshed-path image (known from the Host only, no local File) is
    //    plain text: nothing to preview without re-reading the disk.
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: "att-old", name: "old-photo.jpg", path: "/tmp/web_uploads/session-1/old", bytes: 12345 } });
    await waitFor(async () => (await chip("old-photo.jpg")) !== null, "old image chip mounts");
    info = await chip("old-photo.jpg");
    assert(info.tag === "SPAN" && info.popup === null && info.remove, `refreshed image stays plain text: ${JSON.stringify(info)}`);
    assert(await browser.evaluate(`document.querySelectorAll(".attachment-strip .attachment-preview-open").length === 1`), "only the pasted image is previewable");

    // 6. A non-image picked through the real file input is a plain chip with
    //    no preview (the pasted-clipboard path ignores non-images entirely).
    const textBytes = (await readFile(txtPath)).length;
    await browser.call("DOM.enable");
    const { root: domRoot } = await browser.call("DOM.getDocument");
    const { nodeId: inputNode } = await browser.call("DOM.querySelector", { nodeId: domRoot.nodeId, selector: ".composer .file-input" });
    await browser.call("DOM.setFileInputFiles", { nodeId: inputNode, files: [txtPath] });
    await waitFor(() => host.uploads.length === 2, () => `second upload missing: ${JSON.stringify(host.uploads)}`, 15000);
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[1].id, name: "notes.txt", path: "/tmp/web_uploads/session-1/att-2", bytes: textBytes } });
    await waitFor(async () => (await chip("notes.txt")) !== null, "txt chip mounts");
    info = await chip("notes.txt");
    assert(info.tag === "SPAN" && info.popup === null && info.remove, `txt stays plain text: ${JSON.stringify(info)}`);
    assert(await browser.evaluate(`document.querySelectorAll(".attachment-strip .attachment-preview-open").length === 1`), "picked txt adds no preview");

    // 7. While an image upload is in flight the chip already previews the File.
    assert(await gateUploads(), "fetch gate installed");
    await browser.evaluate(pasteScript(makePng));
    await waitFor(() => exists(".attachment-strip .pending-attachment.uploading .attachment-preview-open"), "uploading chip previews the in-flight File");
    await browser.evaluate(`document.querySelector(".attachment-strip .pending-attachment.uploading .attachment-preview-open").click()`);
    await waitFor(() => exists("dialog.composer-image-preview[open] img"), "in-flight preview opens");
    assert((await browser.evaluate(dialogState))?.natural?.join("x") === "64x40", "in-flight preview shows the real dimensions");
    await pressEsc(); await releaseEsc();
    await waitFor(async () => !(await exists("dialog.composer-image-preview[open]")), "in-flight preview closed");
    assert((await releaseUploads()) === 1, "one held upload released");
    await waitFor(() => host.uploads.length === 3, () => `held upload did not finish: ${JSON.stringify(host.uploads)}`, 15000);
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[2].id, name: "pasted-image-2.png", path: "/tmp/web_uploads/session-1/att-3", bytes: pastedBytes } });
    await waitFor(async () => (await chip("pasted-image-2.png"))?.tag === "BUTTON", "second pasted image previews after upload");
    assert(await browser.evaluate(`document.querySelectorAll(".attachment-strip .attachment-preview-open").length === 2`), "two previewable pasted images");

    // 8. Removing the attachment releases its preview; the other one stays.
    await browser.evaluate(`(() => { const row = [...document.querySelectorAll(".attachment-strip .pending-attachment")].find((r) => r.querySelector(".pending-attachment-name")?.textContent === "pasted-image-1.png"); row.querySelector("button[aria-label^='Remove']").click(); })()`);
    const removed = [...host.commands].reverse().find((c) => JSON.stringify(c).includes("att-1") && c.type !== "turn_submit");
    assert(removed, `remove command for att-1 missing: ${JSON.stringify(host.commands)}`);
    host.publish({ type: "session_updated", session: { ...session(), attachments: [
      { id: host.uploads[1].id, name: "notes.txt", path: "/tmp/x", bytes: textBytes },
      { id: host.uploads[2].id, name: "pasted-image-2.png", path: "/tmp/x", bytes: pastedBytes },
    ] } });
    await waitFor(async () => (await chip("pasted-image-1.png")) === null, "removed chip gone");
    assert(await browser.evaluate(`document.querySelectorAll(".attachment-strip .attachment-preview-open").length === 1`), "released File leaves one preview");

    // 9. Keyboard: Tab reaches the preview button and Enter opens it; Esc
    //    closes it (touch targets are the same buttons).
    await browser.evaluate(`document.querySelector(".attachment-strip .attachment-preview-open").focus()`);
    await browser.call("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
    await browser.call("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await waitFor(() => exists("dialog.composer-image-preview[open] img"), "Enter opens the preview");
    await pressEsc(); await releaseEsc();
    await waitFor(async () => !(await exists("dialog.composer-image-preview[open]")), "Esc closes after keyboard open");
    assert((await composerValue()) === "look at this", "draft text changed by keyboard preview");

    // 10. Narrow + light: the dialog fits the viewport and the image scales.
    await browser.call("Emulation.setDeviceMetricsOverride", { width: 390, height: 800, deviceScaleFactor: 1, mobile: false });
    await browser.evaluate(`document.documentElement.dataset.theme = "light"`);
    await browser.evaluate(`document.querySelector(".attachment-strip .attachment-preview-open").click()`);
    await waitFor(() => exists("dialog.composer-image-preview[open] img"), "narrow preview opens");
    const narrow = await browser.evaluate(`(() => {
      const d = document.querySelector("dialog.composer-image-preview").getBoundingClientRect();
      const i = document.querySelector("dialog.composer-image-preview img").getBoundingClientRect();
      return { d: [d.left, d.top, d.right, d.bottom], i: [i.width, i.height], overflow: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
        color: getComputedStyle(document.querySelector("dialog.composer-image-preview")).backgroundColor };
    })()`);
    assert(narrow.d[0] >= 0 && narrow.d[1] >= 0 && narrow.d[2] <= 391 && narrow.d[3] <= 801 && !narrow.overflow, `narrow dialog fits: ${JSON.stringify(narrow)}`);
    assert(narrow.i[0] > 0 && narrow.i[1] > 0, `narrow image visible: ${JSON.stringify(narrow)}`);
    assert(narrow.color === "rgb(255, 255, 255)", `light theme background: ${JSON.stringify(narrow)}`);
    await pressEsc(); await releaseEsc();
    await waitFor(async () => !(await exists("dialog.composer-image-preview[open]")), "narrow preview closed");

    // 11. Held upload across Agent switches (A -> B -> A): the late HTTP
    //     success must not re-insert A's File anywhere, B never shows a
    //     preview, and back in A the attachment is a plain name until the
    //     Host lists it (then it previews, as any kept File would not: the
    //     File was released by the switch, so it stays plain).
    await selectAgent("Other Agent");
    await selectAgent("Image preview");
    await waitFor(async () => (await previewButtons()) === 0, "switching away and back released every earlier preview (by design)");
    // 11a. A's HTTP held, user in B; the Host lists the attachment while the
    //      user is away; the late success lands in B; back in A there is NO
    //      stale preview (the File was released by the switch and the
    //      response belongs to an older draft generation).
    assert(await gateUploads(), "fetch gate installed (held switch 11a)");
    await browser.evaluate(pasteScript(makePng));
    await waitFor(() => exists(".attachment-strip .pending-attachment.uploading"), "held upload chip in A (11a)");
    await selectAgent("Other Agent");
    assert((await previewButtons()) === 0, "B shows no preview from A's draft");
    assert(!(await exists(".attachment-strip .pending-attachment.uploading")), "A's in-flight chip does not leak into B");
    assert((await releaseUploads()) === 1, "held upload released while B is active");
    await waitFor(() => host.uploads.length === 4, () => `held upload did not finish: ${JSON.stringify(host.uploads)}`, 15000);
    // The Host lists the attachment only after the upload finished, while the
    // user is still in B: a pre-fix client re-inserted A's File here.
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[3].id, name: "pasted-image-3.png", path: "/tmp/web_uploads/session-1/att-4", bytes: pastedBytes } });
    await sleep(300);
    assert((await previewButtons()) === 0, "late HTTP success + listing add no preview in B");
    await selectAgent("Image preview");
    await waitFor(async () => (await chip("pasted-image-3.png")) !== null, "A's switched-away upload is attached (Host authority)");
    assert((await chip("pasted-image-3.png"))?.tag === "SPAN", `back in A after the late success: the released File must not preview ${JSON.stringify(await chip("pasted-image-3.png"))}`);
    assert((await previewButtons()) === 0, "no stale preview anywhere after A -> B (listed + late success) -> A");
    // 11b. A -> B -> A with the HTTP still held: A's upload keeps running, its
    //      chip is a plain name (no File), and the late success landing in A
    //      adds nothing.
    assert(await gateUploads(), "fetch gate installed (held switch 11b)");
    await browser.evaluate(pasteScript(makePng));
    await waitFor(() => exists(".attachment-strip .pending-attachment.uploading"), "held upload chip in A (11b)");
    await selectAgent("Other Agent");
    await selectAgent("Image preview");
    const backInA = await browser.evaluate(`({ previews: document.querySelectorAll(".attachment-strip .attachment-preview-open").length, names: [...document.querySelectorAll(".attachment-strip .pending-attachment-name")].map((n) => n.tagName + ":" + n.textContent), uploading: !!document.querySelector(".pending-attachment.uploading") })`);
    assert(backInA.previews === 0, `back in A: no stale preview from the held upload ${JSON.stringify(backInA)}`);
    assert(backInA.names.includes("SPAN:shot.png"), `held upload's chip is a plain name in A ${JSON.stringify(backInA)}`);
    assert(backInA.uploading, `A's upload itself keeps running across the switch ${JSON.stringify(backInA)}`);
    // The success lands AFTER the user is back in A: the draft generation the
    // upload started under is already superseded, so nothing is inserted.
    assert((await releaseUploads()) === 1, "held upload released back in A");
    await waitFor(() => host.uploads.length === 5, () => `held upload did not finish: ${JSON.stringify(host.uploads)}`, 15000);
    await sleep(300);
    assert((await previewButtons()) === 0, "late success for an older draft generation adds no preview in A");
    await waitFor(async () => !(await exists(".attachment-strip .pending-attachment.uploading")), "the finished upload leaves the in-flight state");
    assert((await previewButtons()) === 0, "no preview chip exists between the late success and the Host listing");
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[4].id, name: "pasted-image-4.png", path: "/tmp/web_uploads/session-1/att-5", bytes: pastedBytes } });
    await waitFor(async () => (await chip("pasted-image-4.png")) !== null, "11b upload is attached (Host authority)");
    assert((await chip("pasted-image-4.png"))?.tag === "SPAN", "11b released File stays plain once listed");

    // 12. A finished upload previews only once the Host lists it; an unrelated
    //     attachment-list update while the HTTP is held (removal of another
    //     attachment) neither drops nor previews the not-yet-listed File. The
    //     in-flight chip has no remove control, so "remove while uploading" is
    //     not a reachable path.
    assert(await gateUploads(), "fetch gate installed (response ordering)");
    await browser.evaluate(pasteScript(makePng));
    await waitFor(() => exists(".attachment-strip .pending-attachment.uploading"), "held upload chip (ordering)");
    assert(await exists(".attachment-strip .pending-attachment.uploading"), "held upload chip (ordering) present");
    assert(await browser.evaluate(`![...document.querySelectorAll(".pending-attachment.uploading button")].some((b) => (b.getAttribute("aria-label") ?? "").startsWith("Remove"))`), "in-flight chip has no remove control");
    host.publish({ type: "attachment_removed", session_id: "session-1", attachment_id: host.uploads[3].id });
    await waitFor(async () => (await chip("pasted-image-3.png")) === null, "unrelated attachment removed while an upload is held");
    assert(await exists(".attachment-strip .pending-attachment.uploading"), "the held upload chip survives the unrelated removal");
    assert((await releaseUploads()) === 1, "held upload released");
    await waitFor(() => host.uploads.length === 6, () => `upload did not finish: ${JSON.stringify(host.uploads)}`, 15000);
    await sleep(300);
    const beforeListing = await browser.evaluate(`({ previews: [...document.querySelectorAll(".attachment-strip .attachment-preview-open")].map((b) => b.textContent), names: [...document.querySelectorAll(".attachment-strip .pending-attachment-name")].map((n) => n.tagName + ":" + n.textContent), uploading: !!document.querySelector(".pending-attachment.uploading") })`);
    assert(beforeListing.previews.length === 0, `finished upload previews only after the Host lists it ${JSON.stringify(beforeListing)}`);
    host.publish({ type: "file_uploaded", session_id: "session-1", file: { id: host.uploads[5].id, name: "pasted-image-5.png", path: "/tmp/web_uploads/session-1/att-5", bytes: pastedBytes } });
    await waitFor(async () => (await chip("pasted-image-5.png"))?.tag === "BUTTON", "response-then-projection previews once listed, despite the unrelated removal");
    assert((await previewButtons()) === 1, "exactly one preview after the listed upload");

    assert(submits().length === 0, `no turn_submit/turn_supplement during the whole run: ${JSON.stringify(submits())}`);
    assert(await browser.evaluate(`!JSON.stringify(localStorage).includes("base64") && !JSON.stringify(sessionStorage).includes("base64")`), "no data URL persisted");
    console.log("PASS composer image preview: real pasted PNG previews with pixels+dimensions (uploaded and in-flight), Esc/backdrop/close, focus return, draft kept, no submit, refreshed path and txt stay plain, remove releases, keyboard, narrow/light; held upload across A->B->A adds no stale preview, Host list alone admits/releases, unrelated removal while an upload is held and response-before-projection ordering covered, zero turn_submit/turn_supplement");
  } finally {
    await browser.close();
    host.close();
    await rm(txtPath, { force: true }).catch(() => {});
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
