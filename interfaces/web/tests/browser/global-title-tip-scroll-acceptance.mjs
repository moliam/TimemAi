// Real-browser acceptance: the global instant title tooltip (GlobalTitleTip)
// must survive scroll-heavy regions. Autoscrolling areas (streaming thread
// output, anchored lists) emit scroll events every frame; hiding the tip on
// any scroll killed it within one activation frame, and with the pointer at
// rest no pointerover ever revived it, so hover hints silently disappeared in
// exactly those busy regions while click (focusin) still worked. The fix
// re-anchors the tip on scroll/resize: it follows the hovered element while
// the element stays under the pointer, hides when the element scrolls away,
// and keeps the plain pointerout and focusin paths intact.
import { startBrowser, sleep, waitFor } from "./isolated-chrome.mjs";
import { readFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const assert = (condition, message) => { if (!condition) throw new Error(message); };
const pageErrors = [];
const SESSION_NAME = "Scroll tip acceptance";
const SINGLE_TIP = `${SESSION_NAME}\nNo team\nID: session-1`;

const worker = (state) => ({
  worker_id: "worker-1", context_id: "context-1", display_name: "Primary",
  ordinal: 0, state, parent_worker_id: null,
});
const makeSession = () => ({
  session_id: "session-1", display_name: SESSION_NAME, ordinal: 0,
  state: "working", current_dir: "/work", max_llm_input_tokens: 100000,
  tools: [], mcp_server_ids: [],
  contexts: [{ context_id: "context-1", current_dir: "/work", worker_ids: ["worker-1"] }],
  workers: [worker("working")], active_context_id: "context-1", primary_worker_id: "worker-1",
  attachments: [], roles: [], messages: [], turns: [],
  history_before_cursor: null, history_has_more: false,
  active_turn_id: null, cancelling_turn_id: null, pending_turn_id: null,
  message_queue: { revision: 0, items: [], auto_send_enabled: true,
    continuation: { state: "awaiting_normal_completion" }, dispatching_command_id: null },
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
    mcp_servers: [], model_endpoints: [],
  },
  sessions: [makeSession()], role_library: { roles: [], groups: [] }, session_groups: [],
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
      if (masked) offset += offset === 4 ? 4 : 4;
      if (buffer.length < offset + length) return;
      const payload = buffer.subarray(offset, offset + length);
      buffer = buffer.subarray(offset + length);
      if (mask) for (let i = 0; i < payload.length; i += 1) payload[i] ^= mask[i % 4];
      if (opcode === 0x8) { socket.end(); return; }
      if (opcode === 0x1) onJson(JSON.parse(payload.toString("utf8")));
    }
  });
  return { disconnect: () => socket.destroy(), send: (event) => socket.write(encodeFrame(event)) };
}

async function startHost() {
  const peers = new Set();
  let cursor = 40;
  const upgrade = { phase: { phase: "checking" }, posts: [], reads: 0 };
  const mime = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8", ".woff": "font/woff", ".woff2": "font/woff2",
    ".ttf": "font/ttf", ".svg": "image/svg+xml",
  };
  const server = createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, "http://localhost").pathname;
      if (pathname.startsWith("/api/upgrade/")) {
        if (request.method === "POST") {
          upgrade.posts.push(pathname);
          upgrade.phase = { phase: "pending_restart", current_version: "1.0.0", pending_version: "v2.0.0" };
          response.writeHead(202).end();
        } else {
          upgrade.reads++;
          response.writeHead(200, { "content-type": "application/json" });
          response.end(JSON.stringify({ current_version: upgrade.phase.current_version ?? "1.0.0", phase: upgrade.phase }));
        }
        return;
      }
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
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`);
    let peer;
    peer = makePeer(socket, (command) => {
      if (!command.command_id) return;
      peer.send({ type: "command_ack", command_id: command.command_id, status: "accepted" });
      peer.send({ type: "command_ack", command_id: command.command_id, status: "committed" });
    });
    peers.add(peer);
    socket.on("error", () => peers.delete(peer));
    socket.on("close", () => peers.delete(peer));
    peer.send({
      type: "hello", snapshot: makeSnapshot(),
      event_cursor: cursor, event_replay_floor: 0,
    });
  });
  await new Promise((settle) => server.listen(0, "127.0.0.1", settle));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    upgrade,
    disconnect() { for (const peer of peers) peer.disconnect(); },
    publish(event) {
      const frame = { type: "semantic_event", event_seq: ++cursor, event };
      for (const peer of peers) peer.send(frame);
    },
    close() { return new Promise((settle) => server.close(settle)); },
  };
}

const centerOf = (browser, selector) => browser.evaluate(`(() => {
  const e = document.querySelector(${JSON.stringify(selector)});
  if (!e) return null;
  const r = e.getBoundingClientRect();
  return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
})()`);

const tip = (browser) => browser.evaluate(`(() => {
  const el = document.querySelector(".global-title-tip");
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return { text: el.textContent, top: r.top, left: r.left, height: r.height };
})()`);

async function main() {
  const host = await startHost();
  const browser = await startBrowser(host.url, pageErrors);
  try {
    await waitFor(() => browser.evaluate(`Boolean(document.querySelector(".session-name"))`), "session row rendered");

    const layoutKey = 'timem.sidebar-layout.v1';
    // Layouts from both sides of the view migration retain their width;
    // a legacy grouped setting cannot resurrect the retired view switch.
    for (const layout of [{ leftWidth: 246 }, { leftWidth: 200, sessionView: "grouped" }]) {
      await browser.evaluate(`localStorage.setItem('${layoutKey}', JSON.stringify(${JSON.stringify(layout)})); window.beforeViewReload = true`);
      await browser.call("Page.reload");
      await waitFor(() => browser.evaluate(`!window.beforeViewReload &&
        !!document.querySelector('.session-list .session-recent-heading') &&
        !!document.querySelector('.session-block-single .session-name')`), "recent view after reload");
      assert(await browser.evaluate(`!document.querySelector('.session-view-switch') &&
        document.querySelector('.app-shell').style.getPropertyValue('--left-sidebar-width') === '${layout.leftWidth}px'`),
        "recent view preserves the stored width");
    }

    const switchLanguage = (locale) => browser.evaluate(`(() => {
      const key = 'timem-web-locale-v1';
      localStorage.setItem(key, '${locale}');
      window.dispatchEvent(new StorageEvent('storage', { key }));
    })()`);
    await switchLanguage("en");

    const settings = `document.querySelector('.sidebar-settings-button')`;
    const hasDot = () => browser.evaluate(`!!${settings}.querySelector('.settings-update-dot')`);
    assert(!await hasDot(), "checking is not an available update");
    // Return a synthetic 503 once, without generating a browser network log error.
    await browser.evaluate(`(() => {
      const original = window.fetch;
      window.fetch = (url, init) => {
        if (String(url).includes('/api/upgrade/status')) {
          window.fetch = original;
          window.failedRead = true;
          return Promise.resolve(new Response(null, { status: 503 }));
        }
        return original(url, init);
      };
    })()`);
    await waitFor(() => browser.evaluate(`window.failedRead`), "transient status failure during checking");
    assert(!await hasDot(), "unknown status has no badge");
    host.upgrade.phase = { phase: "update_available", current_version: "1.0.0", remote_version: "v2.0.0" };
    await waitFor(hasDot, "update visible without opening settings");
    assert(!host.upgrade.posts.length, "viewing the sidebar never initiates a check or an upgrade");
    await browser.evaluate(`${settings}.focus()`);
    await waitFor(async () => (await tip(browser))?.text === "System update available: a new version is ready", "keyboard update hint");
    await switchLanguage("zh");
    await waitFor(async () => (await tip(browser))?.text === "有系统更新，有新版本", "localized update hint");
    await browser.evaluate(`${settings}.blur()`);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...await centerOf(browser, ".settings-gear"), button: "none", buttons: 0 });
    await waitFor(async () => (await tip(browser))?.text === "有系统更新，有新版本", "hover update hint");
    await browser.evaluate(`${settings}.click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.settings-center-nav')`), "settings opens normally");
    await browser.evaluate(`document.querySelector('.settings-center-nav button:last-child').click()`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.system-upgrade-button.primary')`), "upgrade action");
    await browser.evaluate(`document.querySelector('.system-upgrade-button.primary').click()`);
    await waitFor(() => browser.evaluate(`document.querySelector('.system-upgrade-card')?.textContent.includes('正在自动重启')`), "automatic restart status");
    assert(!await hasDot() && host.upgrade.posts.join() === "/api/upgrade/apply", "one apply, no second action or restart POST");
    assert(!await browser.evaluate(`!!document.querySelector('.system-upgrade-card button')`), "no restart button");
    host.upgrade.phase = { phase: "no_update", current_version: "2.0.0" };
    await browser.evaluate(`document.dispatchEvent(new Event('visibilitychange'))`);
    await waitFor(() => browser.evaluate(`!!document.querySelector('.system-upgrade-button')`), "recheck after restart");
    // Simulate an old Host response that ignores cancellation and arrives after reconnect.
    await browser.evaluate(`(() => {
      const original = window.fetch;
      window.checkPosts = 0;
      window.fetch = (url, init) => {
        if (String(url).includes('/api/upgrade/check')) {
          window.checkPosts++;
          return new Promise((_, reject) => { window.failOldPost = () => reject(new Error('old Host')); });
        }
        return original(url, init);
      };
      document.querySelector('.system-upgrade-button').click();
    })()`);
    await waitFor(() => browser.evaluate(`window.checkPosts === 1`), "check submitted once");
    host.upgrade.phase = { phase: "no_update", current_version: "3.0.0" };
    host.disconnect();
    await waitFor(() => browser.evaluate(`document.querySelector('.system-upgrade-version')?.textContent === 'v3.0.0'`), "fresh status before stale POST settles", 8000);
    await browser.evaluate(`window.failOldPost()`);
    await browser.evaluate(`new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))`);
    assert(await browser.evaluate(`window.checkPosts === 1 && !document.querySelector('.system-upgrade-card [role=alert]') &&
      document.querySelector('.system-upgrade-version')?.textContent === 'v3.0.0'`), "old failure neither pollutes successor nor replays POST");
    await browser.evaluate(`document.querySelector('.settings-center-header button').click()`);
    await switchLanguage("en");
    console.log("PASS upgrade: Host-only badge before settings, bilingual focus/hover and one-click apply");

    // 1. A pointer that lands directly on a titled element shows the tip at once.
    const center = await centerOf(browser, ".session-name");
    assert(center, "session-name present");
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 900, y: 950, button: "none", buttons: 0 });
    await sleep(120);
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: center.x, y: center.y, button: "none", buttons: 0 });
    await waitFor(async () => (await tip(browser))?.text === SINGLE_TIP, "tip appears on hover");

    // 2. The regression: scroll bursts from autoscrolling regions must not kill the tip.
    await browser.evaluate(`(() => {
      for (let i = 0; i < 12; i += 1) setTimeout(() => document.documentElement.dispatchEvent(new Event("scroll")), i * 25);
      return true;
    })()`);
    await sleep(450);
    const afterBurst = await tip(browser);
    assert(afterBurst && afterBurst.text === SINGLE_TIP, "tip survives injected scroll bursts");

    // 3. A real in-place scroll shifts the element but keeps it under the pointer:
    //    the tip must re-anchor to the moved rect (gap 8px above the element).
    const follow = await browser.evaluate(`(() => {
      const list = document.querySelector(".session-list");
      if (!list) return null;
      list.style.overflowY = "auto";
      list.style.maxHeight = "320px";
      const filler = document.createElement("div");
      filler.style.flex = "0 0 900px";
      filler.style.height = "900px";
      list.appendChild(filler);
      const before = document.querySelector(".session-name").getBoundingClientRect().top;
      list.scrollTop = 5;
      const after = document.querySelector(".session-name").getBoundingClientRect().top;
      return { scrolled: list.scrollTop, shift: before - after };
    })()`);
    assert(follow && follow.scrolled > 0 && Math.abs(follow.shift - follow.scrolled) < 2,
      `list actually scrolled (scrollTop=${follow?.scrolled}, shift=${follow?.shift})`);
    // Scroll delivery and the React re-render that repositions the tip are
    // asynchronous; on a loaded runner they can land after a fixed delay.
    // Wait for the UI to acknowledge the moved rect instead of guessing a
    // sleep budget.
    await waitFor(async () => {
      const followed = await tip(browser);
      if (!followed || followed.text !== SINGLE_TIP) return false;
      const buttonTop = await browser.evaluate(`document.querySelector("button.session").getBoundingClientRect().top`);
      // The tip floats 8px above the element: its bottom edge tracks rect.top.
      return Math.abs((followed.top + followed.height + 8) - buttonTop) <= 3;
    }, "tip re-anchored above the moved element");
    const followed = await tip(browser);
    assert(followed && followed.text === SINGLE_TIP, "tip survives a real in-place scroll");
    const buttonTop = await browser.evaluate(`document.querySelector("button.session").getBoundingClientRect().top`);
    assert(Math.abs((followed.top + followed.height + 8) - buttonTop) <= 3,
      `tip re-anchored above the moved element (tip.bottom=${followed.top + followed.height}, expected=${buttonTop - 8})`);

    // 4. Once the element scrolls away from the resting pointer, the tip hides.
    await browser.evaluate(`(() => { document.querySelector(".session-list").scrollTop += 60; return true; })()`);
    await waitFor(async () => !(await tip(browser)), "tip hides once the element scrolls away from the pointer");

    // 5. Plain pointer path still works: re-entry revives, leaving hides.
    await browser.evaluate(`(() => { document.querySelector(".session-list").scrollTop = 0; return true; })()`);
    await sleep(150);
    const recenter = await centerOf(browser, ".session-name");
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: recenter.x, y: recenter.y, button: "none", buttons: 0 });
    await waitFor(async () => (await tip(browser))?.text === SINGLE_TIP, "tip revives on re-entry");
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 900, y: 950, button: "none", buttons: 0 });
    await waitFor(async () => !(await tip(browser)), "tip hides on pointerout");

    // 6. The focusin path (what users resorted to) still shows the tip. A real
    //    click on the brand toggle also collapses the sidebar, whose relayout
    //    correctly hides the tip once the button leaves the pointer; programmatic
    //    focus isolates the activation path itself (same event a keyboard user
    //    produces via Tab navigation).
    await browser.evaluate(`document.querySelector(".brand-logo-toggle").focus()`);
    await waitFor(async () => (await tip(browser))?.text === "Hide Agent navigation", "tip appears via focusin");

    // The portal temporarily borrows the title. A language change while
    // focused must not leave the old text visible or put it back on blur.
    await switchLanguage("zh");
    await waitFor(async () => (await tip(browser))?.text === "隐藏 Agent 导航", "focused tip follows the new language");
    await browser.evaluate(`document.querySelector(".brand-logo-toggle").blur()`);
    await waitFor(() => browser.evaluate(`document.querySelector(".brand-logo-toggle").title === "隐藏 Agent 导航"`), "localized title restored on blur");

    const hover = async (selector, expected) => {
      const point = await centerOf(browser, selector);
      assert(point, `${selector} present`);
      await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", ...point, button: "none", buttons: 0 });
      await waitFor(async () => expected.test((await tip(browser))?.text ?? ""), `localized tip for ${selector}`);
    };
    await hover(".new-session-group", /新建 Agent/);
    // The split button is now the persistent keyboard-operated menu in Recent.
    // Its focused title must track a locale switch without pointer movement.
    const arrow = ".session-create-actions .split-button-arrow";
    await hover(arrow, /更多操作/);
    const point = await centerOf(browser, arrow);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await browser.call("Input.dispatchMouseEvent", { type, ...point, button: "left", clickCount: 1 });
    }
    await waitFor(() => browser.evaluate(`!!document.querySelector('.split-button-menu')`), "new agent/team menu");
    await switchLanguage("en");
    await waitFor(async () => (await tip(browser))?.text === "More actions", "localized split button tip");
    assert(await browser.evaluate(`document.activeElement.matches('${arrow}') && document.activeElement.ariaExpanded === 'true'
      && document.activeElement.ariaLabel === 'More actions'`), "menu keeps keyboard focus and announces its state");
    await browser.call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    for (const type of ["keyDown", "keyUp"]) {
      await browser.call("Input.dispatchKeyEvent", { type, key: " ", code: "Space", windowsVirtualKeyCode: 32 });
    }
    await waitFor(() => browser.evaluate(`document.activeElement.ariaExpanded === 'false' && !document.querySelector('.split-button-menu')`),
      "keyboard toggles the same control");
    await browser.evaluate(`new Promise((resolveFrame) => requestAnimationFrame(() => requestAnimationFrame(resolveFrame)))`);
    assert(await browser.evaluate(`document.querySelector('${arrow}').getAnimations({ subtree: true }).length === 0`),
      "reduced motion toggles the menu without animation");
    await browser.call("Emulation.setEmulatedMedia", { features: [] });
    await switchLanguage("zh");
    await hover(".session-name", /^Scroll tip acceptance\n未加入团队\nID: session-1$/);
    await hover(".session-copy-id", /^复制 Agent ID$/);
    await hover(".session-more-button", /^更多操作$/);
    await hover(".mcp-button", /MCP.*已连接/);
    assert(await browser.evaluate(`(() => {
      const button = document.querySelector('.mcp-button');
      return button.querySelector('svg') && !/MCP/i.test(button.textContent) &&
        button.getAttribute('aria-label').includes('MCP');
    })()`), "MCP keeps an accessible icon without a visible wordmark");
    await switchLanguage("en");
    await waitFor(async () => (await tip(browser))?.text.includes("Manage MCP servers"), "hovered MCP tip switches back to English");

    // A membership change moves the row into a new block. Re-enter it there;
    // subsequent team renames and locale changes must update a stationary tip.
    await switchLanguage("zh");
    const expectTeam = (label, endpoint) => waitFor(
      async () => (await tip(browser))?.text === `${SESSION_NAME}\n${label}\nID: session-1\n${endpoint}`,
      `team tooltip: ${label}`,
    );
    await hover(".session-name", /未加入团队/);
    // v2: a member never moves into an existing team; the Host projects the
    // team with its admin (session-1) and the row renders in the team block.
    const groups = name => host.publish({ type: "session_groups_updated", groups: [{ id: "g1", name, version: 2, lead_session_id: "session-1", members: [{ session_id: "session-1", display_name: SESSION_NAME, role: "admin", index: 1 }] }] });
    groups("Client A");
    host.publish({ type: "session_group_changed", session_id: "session-1", group_id: "g1" });
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-team-block .session-name')`), "session joined team");
    // The header names its team in every control: the rename button (the
    // v1 "new Agent" header button is gone; members are added at creation).
    await hover('.session-group-actions button[aria-label^="重命名团队"]', /Client A/);
    await hover(".session-name", /团队: Client A/);
    await expectTeam("团队: Client A", "接入点: 未配置");
    groups("项目 Alpha");
    await expectTeam("团队: 项目 Alpha", "接入点: 未配置");
    assert(await browser.evaluate(`document.querySelector('.session-list .session-recent-heading')?.textContent === '最近'`),
      "the recent heading is shown in Chinese");
    await switchLanguage("en");
    await expectTeam("Team: 项目 Alpha", "Endpoint: Not configured");
    assert(await browser.evaluate(`document.querySelector('.session-list .session-recent-heading')?.textContent === 'Recent'`),
      "the recent heading follows the live language switch");
    await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 900, y: 950, button: "none", buttons: 0 });
    await browser.evaluate(`document.querySelector('button.session').focus()`);
    await expectTeam("Team: 项目 Alpha", "Endpoint: Not configured");
    host.publish({ type: "session_groups_updated", groups: [] });
    await waitFor(() => browser.evaluate(`!!document.querySelector('.session-block-single button.session')`), "session left team");
    await browser.evaluate(`document.querySelector('button.session').focus()`);
    await waitFor(async () => (await tip(browser))?.text === SINGLE_TIP, "focus now names no team");

    assert(pageErrors.length === 0, `unexpected page errors: ${pageErrors.slice(0, 3).join(" | ")}`);
    console.log("PASS global-title-tip-scroll-acceptance: hover tip appears, survives scroll bursts, re-anchors on real scroll, hides when the element scrolls away or the pointer leaves, and reappears on click focus.");
  } finally {
    await browser.close();
    await host.close();
  }
}

main().catch((error) => {
  console.error("FAIL global-title-tip-scroll-acceptance:", error?.message ?? error);
  process.exit(1);
});
