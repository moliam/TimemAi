import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");

describe("thread latest-content following", () => {
  it("refreshes portaled answer outline geometry when the enclosing turn shrinks", () => {
    expect(source).toContain('const turnContainer = root.closest(".turn-interaction")');
    expect(source).toContain("if (turnContainer) observer?.observe(turnContainer)");
  });

  it("does not let empty-session restoration suppress the first turn scroll", () => {
    expect(source).toMatch(
      /restoredSessionIdRef\.current = latestTurn\?\.turn_id\s*\? activeSessionId\s*:\s*undefined/,
    );
  });

  it("invalidates portaled outline geometry when restored turns hydrate or prepend", () => {
    // Sibling-turn hydration moves outlines without resizing any observed
    // node; the thread must broadcast the shared event on those commits.
    expect(source).toContain("const timelineOutlineShape = timelineOutlineShapeKey(turns);");
    expect(source).toContain('window.dispatchEvent(new Event("markdown-outline-layout-change"));');
    expect(source).toContain("}, [timelineOutlineShape]);");
    expect(source).toContain('window.addEventListener("markdown-outline-layout-change", handleSharedLayoutChange);');
    expect(source).toContain('window.removeEventListener("markdown-outline-layout-change", handleSharedLayoutChange);');
  });

  it("remeasures the portaled outline synchronously on shared layout changes", () => {
    // The broadcast fires from layout effects before the committing paint; a
    // rAF-deferred remeasure would paint one stale outline top per commit,
    // and the connect-time hydration storm shows that backlog as flicker.
    expect(source).toMatch(/const handleSharedLayoutChange = \(\) => \{\s*update\(\);\s*outlineGeometryTaskRef\.current\?\.request\(\);\s*\};/);
  });

  it("aligns a new turn again after the welcome-to-working layout frame", () => {
    // 贴底目标一律是最新内容的底边（streamContentScrollTop），底部预留的空槽不算
    // 内容——否则空槽存在期间会多滚一段，等空槽被吃掉时又回弹。
    expect(source).toMatch(
      /followThreadLatest\.current = true;\s*viewport\.scrollTop = streamContentScrollTop\(viewport\);\s*const frame = window\.requestAnimationFrame/,
    );
    expect(source).toMatch(
      /if \(!followThreadLatest\.current \|\| previousScrollMetrics\.current\) return;\s*viewport\.scrollTop = streamContentScrollTop\(viewport\)/,
    );
    expect(source).toContain("window.cancelAnimationFrame(frame)");
  });


  it("re-pins the follower when a reserved bottom gap is cleared", () => {
    const reset = source.slice(
      source.indexOf("const resetStreamScrollGapFollowed = useCallback(() => {"),
      source.indexOf("}, []);", source.indexOf("const resetStreamScrollGapFollowed = useCallback(() => {")),
    );
    // Nothing to do when no gap is reserved: the content bottom did not move.
    expect(reset).toContain("if (streamScrollGap <= 0) return;");
    // Only a follower that the user has not detached from is re-pinned; a
    // pending history-prepend preservation owns the scroll position instead.
    expect(reset).toContain("followThreadLatest.current && !followHoldOffRef.current && !previousScrollMetrics.current");
    // The gap must be cleared before the target is computed so the content
    // bottom (gap excluded) is the new scroll position.
    expect(reset.indexOf("resetStreamScrollGap();")).toBeLessThan(reset.indexOf("if (pinned) viewport.scrollTop = streamContentScrollTop(viewport);"));
    // Both clearing paths (session switch, turn completion) go through it.
    expect(source).toContain("resetStreamScrollGapFollowed();\n  }, [activeSession?.session_id, resetStreamScrollGapFollowed]);");
    expect(source).toContain("if (activeSession?.state !== \"working\") resetStreamScrollGapFollowed();");
    // Constant cost: no rAF loop, no timeline measurement.
    expect(reset).not.toContain("requestAnimationFrame");
    expect(reset).not.toContain("getBoundingClientRect");
    // Every ref this callback closes over must be declared before it. A ref
    // declared later is still `undefined` at the first render (TDZ on the
    // const binding itself throws), so the activation effect would silently
    // skip the re-pin on the very frame it is needed for.
    const resetAt = source.indexOf("const resetStreamScrollGapFollowed = useCallback(() => {");
    for (const ref of [
      "const previousScrollMetrics = useRef",
      "const followThreadLatest = useRef",
      "const followHoldOffRef = useRef(false);",
    ]) {
      const declaredAt = source.indexOf(ref);
      expect(declaredAt).toBeGreaterThan(-1);
      expect(declaredAt).toBeLessThan(resetAt);
    }
    // No leftover debugging scaffolding.
    expect(source).not.toContain("beforeGap");
    expect(source).not.toContain("beforeTop");
  });

  it("detaches a scrollbar-drag scroll-up inside the near-bottom band", () => {
    // 滚动条拖动、辅助技术滚动不经过 wheel/touch/key；仅靠 nearBottom 会继续
    // 跟随，下一条流式内容就把视口拉回底部。
    expect(source).toContain("const lastScrollMetricsRef = useRef<ScrollMetrics | null>(null);");
    const handler = source.slice(
      source.indexOf("onScroll={(event) => {"),
      source.indexOf('requestTimelineNavigationWork("scroll"'),
    );
    expect(handler).toContain("classifyPinnedScrollChange(previousMetrics, currentMetrics)");
    expect(handler).toContain('=== "user-scroll-up"');
    expect(handler).toContain("followHoldOffRef.current = true;");
    expect(handler).toContain("followThreadLatest.current = false;");
    expect(handler).toContain("lastScrollMetricsRef.current = currentMetrics;");
    // 切会话恢复后的第一次 scroll 也要有正确基线。
    expect(source).toContain(`lastScrollMetricsRef.current = {
      scrollTop: viewport.scrollTop,
      scrollHeight: viewport.scrollHeight,
    };`);
    // 工作面板内层滚动同样不能把上滚误当贴底。
    expect(source).toContain("const lastWorkScrollMetricsRef = useRef<ScrollMetrics | null>(null);");
    expect(source).toContain("followLatest.current = !userScrollUp && isNearScrollBottom(");
  });

  it("keeps following the tail through the activation settling window", () => {
    const restore = source.slice(
      source.indexOf("renderedSessionIdRef.current = activeSessionId;"),
      source.indexOf("}, [activeSessionId]);", source.indexOf("renderedSessionIdRef.current = activeSessionId;")),
    );
    // Armed only when the restored position follows the tail: a detached
    // reader keeps the exact position they left.
    expect(restore).toContain("if (followThreadLatest.current) {");
    // The watch covers DOM changes and size changes of the active pane only,
    // coalesced to one check per frame, and never polls.
    expect(restore).toContain("new MutationObserver(scheduleRePin)");
    expect(restore).toContain("new ResizeObserver(scheduleRePin)");
    expect(restore).toContain("mutation?.observe(pane, {");
    expect(restore).toContain("resize?.observe(pane);");
    expect(restore).toContain("scheduled = window.requestAnimationFrame(rePin);");
    expect(restore).toContain("if (scheduled) return;");
    // Same guards as the bottom follower: never fight the user or a prepend.
    expect(restore).toContain("renderedSessionIdRef.current !== activeSessionId");
    expect(restore).toContain("!followThreadLatest.current");
    expect(restore).toContain("followHoldOffRef.current");
    expect(restore).toContain("previousScrollMetrics.current");
    // Only ever moves down to the content bottom.
    expect(restore).toContain("const target = streamContentScrollTop(viewport);");
    expect(restore).toContain("if (target > viewport.scrollTop) viewport.scrollTop = target;");
    // Hard deadline: the watch always ends, so it cannot linger on big sessions.
    expect(restore).toContain("deadline: window.setTimeout(stop, ACTIVATION_FOLLOW_SETTLE_MS)");
    expect(source).toContain("const ACTIVATION_FOLLOW_SETTLE_MS = 600;");
    // Re-activation tears the previous watch down (observers, timer, frame).
    expect(restore).toContain("restoredFollowWatchRef.current?.mutation.disconnect();");
    expect(restore).toContain("restoredFollowWatchRef.current?.resize.disconnect();");
    expect(restore).toContain("window.clearTimeout(restoredFollowWatchRef.current?.deadline ?? 0);");
    expect(restore).not.toContain("setInterval");
  });
});
