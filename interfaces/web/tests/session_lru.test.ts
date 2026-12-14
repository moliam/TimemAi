import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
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
    // 响应经 mergeLoadedSessionTurns 与已有 live turn 合并（见下一个用例）。
    expect(main).toContain("? mergeLoadedSessionTurns(session, event.turns)");
    expect(main).toContain("sessionTurnsLoadInFlightRef.current.delete(event.session_id);");
    // 缺陷看护：在途拉取标记必须在重连（hello 基线）时清空，否则断线丢失的
    // session_turns 响应会让该会话永远不再重拉。
    expect(main).toContain("sessionTurnsLoadInFlightRef.current.clear();");
    expect(main).toContain("sessionTurnsLoadRetryRef.current.clear();");
  });

  it("shows a loading placeholder instead of an empty session while turns are omitted", () => {
    // 用户反馈：被省略 turns 的会话刷新后直接显示空会话欢迎页，连 load more 都没有，
    // 看起来像内容被删了。省略态必须显示加载占位；宽限期耗尽给显式重试。
    expect(main).toContain('(activeSession?.turns.length ?? 0) === 0 && !activeSession?.turns_omitted && (');
    expect(main).toContain('className="timeline-pending"');
    expect(main).toContain('t("timeline.turnsLoading")');
    expect(main).toContain('t("timeline.turnsLoadFailed")');
    expect(main).toContain("const TURNS_LOAD_GRACE_MS = 10_000;");
    // The grace timer restarts whenever the omitted session changes and is
    // cleared when the session stops being omitted (turns arrived).
    expect(main).toContain("const turnsOmittedKey = activeSession?.turns_omitted ? activeSession.session_id : null;");
    expect(main).toContain("setTurnsLoadExhaustedKey(null);");
    // Retry goes through the App-level loader with the attempt budget reset.
    expect(main).toContain("onRetrySessionTurns: (sessionId: string) => void;");
    expect(main).toContain("requestSessionTurns(sessionId, true);");
    expect(main).toContain("if (force) sessionTurnsLoadRetryRef.current.delete(sessionId);");
    for (const catalog of [zh, en]) {
      expect(catalog.timeline.turnsLoading).toBeTruthy();
      expect(catalog.timeline.turnsLoadFailed).toBeTruthy();
    }
    const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
    expect(styles).toContain(".timeline-pending {");
    expect(styles).toContain(':root[data-theme="light"] .timeline-pending {');
    // 用户反馈：不得让 session 因加载优化看起来"停了/空了"。省略 turns 的会话
    // 若已收到 live turn（流式输出中切过来），时间线显示最新输出；此时居中的
    // 全宽 spinner 会挂在输出下方像卡死，必须换成顶部的"更早记录加载中"横幅。
    expect(main).toContain(
      '{activeSession?.turns_omitted && (activeSession.turns.length ?? 0) === 0 && (',
    );
    expect(main).toContain(
      '{activeSession?.turns_omitted && (activeSession.turns.length ?? 0) > 0 && (',
    );
    expect(main).toContain('className={`timeline-history-loading${turnsLoadExhausted ? " exhausted" : ""}`}');
    expect(main).toContain('t("timeline.historyLoading")');
    for (const catalog of [zh, en]) expect(catalog.timeline.historyLoading).toBeTruthy();
    expect(styles).toContain(".timeline-history-loading {");
    expect(styles).toContain(':root[data-theme="light"] .timeline-history-loading {');
  });

  it("merges on-demand turns under newer live turns instead of replacing them", () => {
    // 命令响应与语义事件不是同一通道：响应是 Host 发送时刻的快照，到达前
    // turn_updated 可能已推进 live turn。整体替换会让正在阅读的流式内容倒退。
    expect(main).toContain("? mergeLoadedSessionTurns(session, event.turns)");
    expect(main).not.toContain("turns: event.turns, turns_omitted: false");
    const vm = readFileSync(new URL("../src/view_model.ts", import.meta.url), "utf8");
    const merge = vm.slice(vm.indexOf("export function mergeLoadedSessionTurns("));
    expect(merge).toContain('const terminal =\n      turn.state === "finished" || turn.state === "completed" || !!turn.completion;');
    expect(merge).toContain("if (terminal || turn.state === \"working\" || liveIds.has(turn.turn_id))");
    expect(merge).toContain("keepTurns.get(turn.turn_id) ?? turn");
    expect(merge).toContain("turns_omitted: false");
  });

  it("only marks a turns load in-flight after the command was accepted", () => {
    // 缺陷看护：刷新后 Hello/事件重放占满 socket 缓冲区时 sendCommand 会拒绝
    // 发送。先标记再发送会让失败的请求永久占用 in-flight 槽位，此后该会话
    // 再也不重拉，表现为"切换过去一直空白"。
    const request = main.slice(
      main.indexOf("const requestSessionTurns = useCallback((sessionId: string, force = false) => {"),
      main.indexOf("}, []);", main.indexOf("const requestSessionTurns = useCallback((sessionId: string, force = false) => {")),
    );
    expect(request).toContain("if (sessionTurnsLoadInFlightRef.current.has(sessionId)) return;");
    expect(request).toContain("if (attempts >= SESSION_TURNS_LOAD_MAX_ATTEMPTS) return;");
    // Accepted => mark in-flight; rejected => retry the same request later without
    // borrowing a React render to drive it.
    const accepted = request.indexOf("sessionTurnsLoadInFlightRef.current.add(sessionId);");
    const send = request.indexOf("sendCommandRef.current({");
    const retry = request.indexOf("sessionTurnsLoadRetryTimerRef.current.set(");
    expect(send).toBeGreaterThan(-1);
    expect(accepted).toBeGreaterThan(send);
    expect(retry).toBeGreaterThan(accepted);
    expect(request).not.toContain("setSessions(");
    expect(request).toContain("}, SESSION_TURNS_LOAD_RETRY_MS),");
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

  it("cancels pending turns-load retry timers on re-activation, Hello and unmount", () => {
    // 缺陷看护：被拒绝后的重试 timer 若不记录，Hello/卸载后仍会在新连接上
    // 对旧会话再发请求；同 session 的重试若不先清掉，会在恢复/手动重试时
    // 排出多个并发重试。每个挂起 timer 都必须可寻址、可取消。
    const clear = main.slice(
      main.indexOf("const clearSessionTurnsLoadRetryTimers = useCallback(() => {"),
      main.indexOf("}, []);", main.indexOf("const clearSessionTurnsLoadRetryTimers = useCallback(() => {")),
    );
    expect(clear).toContain("for (const timer of sessionTurnsLoadRetryTimerRef.current.values())");
    expect(clear).toContain("window.clearTimeout(timer);");
    expect(clear).toContain("sessionTurnsLoadRetryTimerRef.current.clear();");
    // Unmount.
    expect(main).toContain(
      "useEffect(() => clearSessionTurnsLoadRetryTimers, [clearSessionTurnsLoadRetryTimers]);",
    );
    // Hello: a new connection never inherits stale retries.
    const hello = main.slice(
      main.indexOf("clearSessionTurnsLoadRetryTimers();\n"),
      main.indexOf("clearSessionTurnsLoadRetryTimers();\n") + 600,
    );
    expect(main).toContain("sessionTurnsLoadRetryRef.current.clear();");
    // requestSessionTurns drops a pending timer for the same session before
    // re-evaluating attempts, so at most one retry is queued per session.
    const request = main.slice(
      main.indexOf("const requestSessionTurns = useCallback((sessionId: string, force = false) => {"),
      main.indexOf("}, []);", main.indexOf("const requestSessionTurns = useCallback((sessionId: string, force = false) => {")),
    );
    const dropPending = request.indexOf("window.clearTimeout(pendingTimer);");
    expect(dropPending).toBeGreaterThan(-1);
    expect(dropPending).toBeLessThan(request.indexOf("sessionTurnsLoadRetryRef.current.set(sessionId, attempts + 1);"));
    expect(dropPending).toBeLessThan(request.indexOf("sendCommandRef.current({"));
    // A user-initiated retry (force) bypasses a stale in-flight marker: a
    // response lost on a dead socket would otherwise make "Retry" a no-op.
    expect(dropPending).toBeLessThan(request.indexOf("sendCommandRef.current({"));
    const forceDrop = request.indexOf("if (force) sessionTurnsLoadInFlightRef.current.delete(sessionId);");
    expect(forceDrop).toBeGreaterThan(-1);
    expect(forceDrop).toBeLessThan(request.indexOf("if (sessionTurnsLoadInFlightRef.current.has(sessionId)) return;"));
    // The retry callback removes its own timer entry before re-requesting so a
    // fired timer is never cleared twice or mistaken for a pending one.
    expect(request).toContain("sessionTurnsLoadRetryTimerRef.current.delete(sessionId);\n        requestSessionTurns(sessionId);");
  });
});
