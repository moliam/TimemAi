import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";

const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");

describe("runtime connection banner", () => {
  it("is the only outage surface: no modal, no countdown, nothing closes the page", () => {
    expect(main).not.toContain("RuntimeUnavailableDialog");
    expect(main).not.toContain("shutdownSeconds");
    expect(main).not.toContain("window.close()");
    expect(main).not.toContain('about:blank');
    expect(main).not.toMatch(/role="timer"/);
    expect(styles).not.toMatch(/\.runtime-unavailable/);
  });

  it("derives its three tones from Host connection facts only", () => {
    expect(main).toContain("const runtimeDisconnected = runtimeEverConnected && !connected;");
    expect(main).toContain("const runtimeUnavailable = runtimeDisconnected && reconnectAttempt >= 3;");
    // Never reached on this page load: the Host is likely not listening; the
    // page keeps reconnecting and offers no workspace reset.
    expect(main).toContain("const runtimeNeverConnected = !runtimeEverConnected && reconnectAttempt >= 3;");
    const banner = main.slice(main.indexOf("const runtimeBanner = "), main.indexOf("const memDiagnostic = "));
    expect(banner).toContain('tRuntime("runtime.connectTitle")');
    expect(banner).toContain('tRuntime("runtime.unavailableTitle")');
    expect(banner).toContain('tRuntime("runtime.disconnectedTitle")');
    expect(banner).not.toMatch(/mem_reset|mem_switch/);
  });

  it("reconnects on demand through the socket effect, never from the banner itself", () => {
    expect(main).toContain("const reconnectNowRef = useRef<(() => void) | null>(null);");
    expect(main).toContain("onRetry={() => reconnectNowRef.current?.()}");
    const effect = main.slice(main.indexOf("reconnectNowRef.current = () => {"), main.indexOf("reconnectNowRef.current = null;"));
    // A manual retry cancels the backoff and replaces a half-open socket; an
    // older socket's late close must not schedule a second connection.
    expect(effect).toContain("window.clearTimeout(retryTimer)");
    expect(effect).toContain("stale.close()");
    expect(effect).toContain("retryAttempt = 0;");
    expect(main).toContain("if (socket.current !== null) return; // a manual retry already owns the next connection");
    expect(main).toContain("reconnectNowRef.current = null;");
  });

  it("is a status line with a retry control, readable at 320px without a new colour", () => {
    const banner = main.slice(main.indexOf("function RuntimeBanner("), main.indexOf("function MailPartyRow("));
    expect(banner).toContain('role="status"');
    expect(banner).toContain('data-testid="runtime-banner"');
    expect(banner).toContain("{banner.tone !== \"lost\" && (");
    expect(banner).toContain('t("runtime.retryAria")');
    expect(styles).toMatch(/\.runtime-banner-retry \{[^}]*min-height: 24px/);
    expect(styles).toMatch(/@media \(max-width: 720px\) \{ \.runtime-banner-actions \{[^}]*width: 100%; \} \}/);
    // Colours stay those of .runtime-disconnect-banner; the new rules add none.
    const added = styles.slice(styles.indexOf("/* The runtime banner is the only outage surface"), styles.indexOf("/* MEM quarantine banner"));
    expect(added).not.toMatch(/#[0-9a-f]{3,8}\b/i);
  });

  it("names every tone in both languages, with the terminal hint only when the Host was never reached", () => {
    expect(zh.runtime.disconnectedTitle).toBe("连接已断开");
    expect(zh.runtime.unavailableTitle).toBe("Timem 暂时不可用");
    expect(zh.runtime.unavailableLead).toBe("正在重新连接。连接恢复后可以继续操作。");
    expect(zh.runtime.connectTitle).toBe("无法连接到 Timem");
    expect(zh.runtime.connectLead).toBe("Timem 没有在运行，或启动失败。");
    expect(zh.runtime.connectHint).toBe("请回到终端查看 Timem 的输出，然后重试。");
    expect(zh.runtime.retry).toBe("重试");
    expect(en.runtime.unavailableTitle).toBe("Timem is temporarily unavailable");
    expect(en.runtime.unavailableLead).toBe("Reconnecting. You can continue once the connection is back.");
    expect(en.runtime.connectTitle).toBe("Can't connect to Timem");
    expect(en.runtime.connectLead).toBe("Timem isn't running, or failed to start.");
    expect(en.runtime.connectHint).toBe("Check Timem's output in your terminal, then retry.");
    expect(en.runtime.retry).toBe("Retry");
    // Nothing in the catalog sends the user to source code or a rebuild.
    for (const catalog of [zh.runtime, en.runtime]) {
      for (const value of Object.values(catalog)) expect(value).not.toMatch(/cargo|源码|source code|rebuild|重新编译/i);
    }
  });
});
