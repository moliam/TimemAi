import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");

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
      /followThreadLatest\.current = true;\s*viewport\.scrollTop = streamContentScrollTop\(viewport\);\s*lastFollowPinRef\.current = viewport\.scrollTop;\s*const frame = window\.requestAnimationFrame/,
    );
    expect(source).toMatch(
      /if \(!followThreadLatest\.current \|\| historyPageAnchorRef\.current\) return;\s*viewport\.scrollTop = streamContentScrollTop\(viewport\);\s*lastFollowPinRef\.current = viewport\.scrollTop;/,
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
    expect(reset).toContain("followThreadLatest.current && !followHoldOffRef.current && !historyPageAnchorRef.current");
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
      "const historyPageAnchorRef = useRef",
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
      clientHeight: viewport.clientHeight,
    };`);
    // 视口变高（输入区收起、侧栏折叠、窗口缩放）同样会夹取 scrollTop：
    // 分类器必须拿到视口高度，否则把夹取当成用户上滚而永久脱钩。
    expect(handler).toContain("clientHeight: event.currentTarget.clientHeight,");
    // 工作面板内层滚动同样不能把上滚误当贴底。
    expect(source).toContain("const lastWorkScrollMetricsRef = useRef<ScrollMetrics | null>(null);");
    expect(source).toContain("followLatest.current = !userScrollUp && isNearScrollBottom(");
  });

  it("keeps following the tail through the activation settling window", () => {
    const armAt = source.indexOf("const armFollowSettleWatch = useCallback((deadlineMs: number | null) => {");
    const stopAt = source.indexOf("const stopFollowSettleWatch = useCallback(() => {");
    expect(armAt).toBeGreaterThan(stopAt);
    const arm = source.slice(armAt, source.indexOf("  }, []);", armAt));
    const stop = source.slice(stopAt, source.indexOf("  }, []);", stopAt));
    // The watch is driven by real geometry only: the pane's content box
    // (the pane itself is `display: contents`) and independent viewport
    // resizes, coalesced to one check per frame, and never polls. DOM
    // mutations are not a trigger: elapsed timers and digit flips mutate
    // the tree every second without changing any size, and each
    // mutation-driven scrollHeight read forced a full-tree layout.
    expect(arm).not.toContain("MutationObserver");
    expect(arm).toContain("new ResizeObserver(scheduleRePin)");
    expect(arm).toContain('const content = pane?.querySelector<HTMLElement>(".session-timeline-content") ?? null;');
    expect(arm).toContain("if (content) resize?.observe(content);");
    expect(arm).toContain("resize?.observe(viewport);");
    expect(arm).not.toContain("resize?.observe(pane);");
    expect(arm).toContain("scheduled = window.requestAnimationFrame(rePin);");
    expect(arm).toContain("if (scheduled) return;");
    // Arming tears the previous watch down first: re-activation and a turn
    // ending both re-arm, and a second observer pair would double re-pin.
    expect(arm.indexOf("stopFollowSettleWatch();")).toBeLessThan(
      arm.indexOf("restoredFollowWatchRef.current = {"),
    );
    // Same guards as the bottom follower: a detached viewport, a reader who
    // scrolled up, or a pending prepend must never be fought.
    expect(arm).toContain("!viewport.isConnected");
    expect(arm).toContain("!followThreadLatest.current");
    expect(arm).toContain("followHoldOffRef.current");
    expect(arm).toContain("historyPageAnchorRef.current");
    // Only ever moves down to the content bottom.
    expect(arm).toContain("const target = streamContentScrollTop(viewport);");
    expect(arm).toContain("if (target > viewport.scrollTop) viewport.scrollTop = target;");
    // Hard deadline: the watch always ends, so it cannot linger on big sessions.
    // A finite deadline always ends the watch (activation, turn end); only
    // the working phase passes null and keeps it armed until stop.
    expect(arm).toContain("deadline: deadlineMs === null ? 0 : window.setTimeout(stopFollowSettleWatch, deadlineMs)");
    expect(arm).not.toContain("setInterval");
    // Stop tears everything down (observers, timer, frame) and is idempotent.
    expect(stop).toContain("restoredFollowWatchRef.current?.resize.disconnect();");
    // The pane carries a real content box so the size watch has something
    // to observe; it is a plain block that does not change the pane layout.
    expect(styles).toContain(".session-timeline-content { display: block; }");
    // The wrapper may carry React props (focus tracking); only its presence
    // and class are the geometry invariant.
    expect(source).toMatch(/<div\s+className="session-timeline-content"[\s>]/);
    expect(stop).toContain("window.clearTimeout(restoredFollowWatchRef.current?.deadline ?? 0);");
    expect(stop).toContain("window.cancelAnimationFrame(");
    expect(stop).toContain("restoredFollowWatchRef.current = null;");
    // Every ref the arming callback closes over must be declared before it.
    for (const ref of [
      "const viewportRef = useRef",
      "const historyPageAnchorRef = useRef",
      "const followThreadLatest = useRef",
      "const followHoldOffRef = useRef(false);",
      "const restoredFollowFrameRef = useRef",
      "const restoredFollowWatchRef = useRef",
    ]) {
      const declaredAt = source.indexOf(ref);
      expect(declaredAt).toBeGreaterThan(-1);
      expect(declaredAt).toBeLessThan(stopAt);
    }
    expect(source).toContain("const ACTIVATION_FOLLOW_SETTLE_MS = 600;");

    const restoreStart = source.indexOf("renderedSessionIdRef.current = activeSessionId;");
    const restore = source.slice(
      restoreStart,
      source.indexOf("}, [activeSessionId]);", restoreStart),
    );
    // Armed only when the restored position follows the tail: a detached
    // reader keeps the exact position they left.
    expect(restore).toContain("armFollowSettleWatch(turnSettling ? null : ACTIVATION_FOLLOW_SETTLE_MS);");
    // The switch itself must tear the previous watch down before restoring.
    expect(restore.indexOf("stopFollowSettleWatch();")).toBeLessThan(restore.indexOf("viewport.scrollTop = restoreSessionScrollTop("));
    // A turn ending is a structural commit with the same settling as an
    // activation: the browser clamps scrollTop when the content shrinks before
    // the final frame lands, and the version-keyed follower does not re-run.
    // While the Session works the watch stays armed (no deadline): the
    // throttled preview, gap consumption and folds change geometry in
    // commits that carry no version change. A turn ending gets the bounded
    // window; a detached reader stops the watch.
    const settleAt = source.indexOf('const turnSettling = activeSession?.state === "working";');
    expect(settleAt).toBeGreaterThan(-1);
    const settle = source.slice(settleAt, source.indexOf("}, [turnSettling, armFollowSettleWatch, stopFollowSettleWatch]);", settleAt));
    expect(settle).toContain("if (!followThreadLatest.current) {");
    expect(settle).toContain("stopFollowSettleWatch();");
    expect(settle).toContain("armFollowSettleWatch(turnSettling ? null : ACTIVATION_FOLLOW_SETTLE_MS);");
    expect(settle).toContain("useLayoutEffect(");
    expect(source).toContain("}, [turnSettling, armFollowSettleWatch, stopFollowSettleWatch]);");
  });
});
