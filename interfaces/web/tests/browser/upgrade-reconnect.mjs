// Only the isolated test fixture may opt into a real UI click. Otherwise
// the harness owns the apply POST and this page strictly observes it.
import { startBrowser, waitFor } from "./isolated-chrome.mjs";

const port = Number(process.env.TIMEM_UPGRADE_SMOKE_PORT);
const version = process.env.TIMEM_UPGRADE_SMOKE_VERSION;
const token = process.env.TIMEM_UPGRADE_SMOKE_TOKEN;
if (!Number.isInteger(port) || port < 1 || port > 65535 || !/^\d+\.\d+\.\d+$/.test(version ?? "")) {
  throw new Error("isolated upgrade fixture required");
}
const click = process.env.TIMEM_UPGRADE_SMOKE_CLICK === "1";
const host = token ? "upgrade.test" : "127.0.0.1";
const url = new URL(`http://${host}:${port}/`);
if (token) url.searchParams.set("token", token);
const browser = await startBrowser("about:blank", [], [
  "--no-proxy-server", "--host-resolver-rules=MAP upgrade.test 127.0.0.1",
]);
try {
  // Observe the real application socket without replacing its event handlers.
  await browser.call("Page.addScriptToEvaluateOnNewDocument", { source: `
    window.upgradePosts = [];
    const originalFetch = window.fetch;
    window.fetch = function(input, init) {
      const path = new URL(input.url ?? input, location.href).pathname;
      if (path.startsWith('/api/upgrade/') && (init?.method ?? input.method) === 'POST') window.upgradePosts.push(path);
      return originalFetch.call(this, input, init);
    };
    window.WebSocket = class extends WebSocket {
      constructor(...args) {
        super(...args);
        this.addEventListener('open', () => {
          window.opens = (window.opens ?? 0) + 1;
          window.sameOriginSocket = new URL(this.url).host === location.host;
        });
      }
    };
  ` });
  await browser.call("Page.navigate", { url: url.href });
  await waitFor(() => browser.evaluate(`window.opens && window.sameOriginSocket &&
    !!document.querySelector('.sidebar-settings-button:not(:disabled) .settings-update-dot')`), "startup badge before settings", 25000);
  await browser.evaluate(`window.initialOpens = window.opens; document.querySelector('.sidebar-settings-button').click()`);
  await waitFor(() => browser.evaluate(`!!document.querySelector('.settings-center-nav')`), "settings");
  await browser.evaluate(`document.querySelector('.settings-center-nav button:last-child').click()`);
  await waitFor(() => browser.evaluate(`!!document.querySelector('.system-upgrade-button.primary')`), "available release");
  if (click && (version !== "999.0.0" || !await browser.evaluate(`document.querySelector('.system-upgrade-card')?.textContent.includes('v999.0.0')`))) {
    throw new Error("refusing to click outside the controlled release fixture");
  }
  console.log("ready");
  if (click) await browser.evaluate(`document.querySelector('.system-upgrade-button.primary').click()`);
  await waitFor(() => browser.evaluate(`window.opens > window.initialOpens && window.sameOriginSocket &&
    !!document.querySelector('.sidebar-settings-button:not(:disabled)') &&
    !document.querySelector('.settings-update-dot') &&
    document.querySelector('.system-upgrade-version')?.textContent === 'v${version}'`), "same document reconnect to successor", 90000);
  if (await browser.evaluate(`window.upgradePosts.join(',')`) !== (click ? "/api/upgrade/apply" : "")) {
    throw new Error("unexpected upgrade request count or explicit restart");
  }
  console.log("reconnected");
} finally {
  await browser.close();
}
