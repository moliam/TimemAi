import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";

const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const protocol = readFileSync(new URL("../src/protocol.ts", import.meta.url), "utf8");
const outbox = readFileSync(new URL("../src/command_outbox.ts", import.meta.url), "utf8");
const wire = readFileSync(new URL("../src/wire_delivery.ts", import.meta.url), "utf8");

// 用户反馈：WebUI 每次加载都拉全量快照太慢。Host 按 session LRU 排序 + 8MB
// turns 预算下发 hello；超限 session 的 turns 省略，选中时按需拉取。重开页面
// 保持上次查看的 session（每设备 localStorage）并把选中上报为 view-focus。
describe("session LRU snapshot and selection persistence", () => {
  it("declares the view-focus and on-demand turns wire contract", () => {
    expect(protocol).toContain('type: "session_focus"');
    expect(protocol).toContain('type: "session_turns_load"');
    expect(protocol).toContain('type: "session_turns"');
    expect(protocol).toContain("turns_omitted?: boolean;");
    expect(outbox).toContain('"session_focus",');
    expect(outbox).toContain('"session_turns_load",');
    expect(wire).toContain('"session_turns",');
  });

  it("restores and persists the active session per device", () => {
    expect(main).toContain('const ACTIVE_SESSION_STORAGE_KEY = "timem.active-session.v1";');
    expect(main).toContain("current || readStoredActiveSessionId()");
    expect(main).toContain("storeActiveSessionId(activeSessionId);");
    expect(main).toContain('{ type: "session_focus", session_id: activeSessionId }');
  });

  it("fetches omitted turns on demand when the user selects the session", () => {
    expect(main).toContain("const sessionTurnsLoadInFlightRef = useRef(new Set<string>());");
    expect(main).toContain('type: "session_turns_load",');
    expect(main).toContain("{ ...session, turns: event.turns, turns_omitted: false }");
    expect(main).toContain("sessionTurnsLoadInFlightRef.current.delete(event.session_id);");
    // 缺陷看护：在途拉取标记必须在重连（hello 基线）时清空，否则断线丢失的
    // session_turns 响应会让该会话永远不再重拉。
    expect(main).toContain("sessionTurnsLoadInFlightRef.current.clear();");
    expect(main).toContain("sessionTurnsLoadRetryRef.current.clear();");
  });

  it("only marks a turns load in-flight after the command was accepted", () => {
    // 缺陷看护：刷新后 Hello/事件重放占满 socket 缓冲区时 sendCommand 会拒绝
    // 发送。先标记再发送会让失败的请求永久占用 in-flight 槽位，此后该会话
    // 再也不重拉，表现为"切换过去一直空白"。
    const request = main.slice(
      main.indexOf("const requestSessionTurns = useCallback((sessionId: string) => {"),
      main.indexOf("}, []);", main.indexOf("const requestSessionTurns = useCallback((sessionId: string) => {")),
    );
    expect(request).toContain("if (sessionTurnsLoadInFlightRef.current.has(sessionId)) return;");
    expect(request).toContain("if (attempts >= SESSION_TURNS_LOAD_MAX_ATTEMPTS) return;");
    // Accepted => mark in-flight; rejected => retry the same request later without
    // borrowing a React render to drive it.
    const accepted = request.indexOf("sessionTurnsLoadInFlightRef.current.add(sessionId);");
    const send = request.indexOf("sendCommandRef.current({");
    const retry = request.indexOf("window.setTimeout(() => requestSessionTurns(sessionId), SESSION_TURNS_LOAD_RETRY_MS)");
    expect(send).toBeGreaterThan(-1);
    expect(accepted).toBeGreaterThan(send);
    expect(retry).toBeGreaterThan(accepted);
    expect(request).not.toContain("setSessions(");
    expect(main).toContain("const SESSION_TURNS_LOAD_MAX_ATTEMPTS = 8;");
    expect(main).toContain("const SESSION_TURNS_LOAD_RETRY_MS = 400;");
    // The selection effect only delegates; it never marks in-flight itself.
    const effect = main.slice(
      main.indexOf("if (!session?.turns_omitted) return;"),
      main.indexOf("}, [activeSessionId, sessions, requestSessionTurns]);"),
    );
    expect(effect).toContain("requestSessionTurns(activeSessionId);");
    expect(effect).not.toContain("InFlightRef.current.add");
  });
});
