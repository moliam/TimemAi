import { describe, expect, it } from "vitest";
import { adjacentUserMessageIndex, anchorScrollDelta, canScrollInDirection, classifyPinnedScrollChange, isNearScrollBottom, pickViewportTurnAnchor, pinFoldBottom, preservePrependScrollTop, resolveFollowLatest, resolveTurnJumpState, restoreSessionScrollTop, scrollEdgeFades, turnJumpTargetScrollTop, wheelDeltaPixels } from "../src/scroll";

describe("progressive history scroll anchoring", () => {
  it("keeps the same content under the viewport after older content is prepended", () => {
    expect(preservePrependScrollTop({ scrollTop: 5364.5, scrollHeight: 6002 }, 7388)).toBe(6750.5);
  });

  it("does not depend on a transient browser scrollTop reset", () => {
    const previous = { scrollTop: 420, scrollHeight: 1000 };
    expect(preservePrependScrollTop(previous, 1600)).toBe(1020);
  });

  it("does not move backward when layout height is unchanged or smaller", () => {
    const previous = { scrollTop: 240, scrollHeight: 900 };
    expect(preservePrependScrollTop(previous, 900)).toBe(240);
    expect(preservePrependScrollTop(previous, 800)).toBe(240);
  });

  it("follows new work only while the reader remains near the bottom", () => {
    expect(isNearScrollBottom({ scrollTop: 928, scrollHeight: 1600, clientHeight: 600 })).toBe(true);
    expect(isNearScrollBottom({ scrollTop: 700, scrollHeight: 1600, clientHeight: 600 })).toBe(false);
  });

  it("restores each session position without a cross-session scroll animation", () => {
    expect(restoreSessionScrollTop({ scrollTop: 480, followLatest: false }, 2400)).toBe(480);
    expect(restoreSessionScrollTop({ scrollTop: 480, followLatest: true }, 2400)).toBe(2400);
    expect(restoreSessionScrollTop(undefined, 2400)).toBe(2400);
    expect(restoreSessionScrollTop({ scrollTop: 3000, followLatest: false }, 2400)).toBe(2400);
  });
});


describe("scroll edge fades", () => {
  it("does not fade short content that has no hidden edge", () => {
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 300, clientHeight: 420 })).toEqual({ top: false, bottom: false });
  });

  it("fades only the edge that still has hidden content at each boundary", () => {
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: false, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 240, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: true, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 480, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: true, bottom: false });
  });

  it("absorbs fractional browser scroll offsets at the top and bottom", () => {
    expect(scrollEdgeFades({ scrollTop: 0.5, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: false, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 479.5, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: true, bottom: false });
  });

  it("treats content exactly fitting the viewport as having no hidden edge", () => {
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 420, clientHeight: 420 })).toEqual({ top: false, bottom: false });
  });

  it("does not expose false fades during browser rubber-band overscroll", () => {
    expect(scrollEdgeFades({ scrollTop: -24, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: false, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 520, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: true, bottom: false });
    expect(scrollEdgeFades({ scrollTop: 18, scrollHeight: 300, clientHeight: 420 })).toEqual({ top: false, bottom: false });
  });

  it("lets callers choose the boundary tolerance without accepting a negative tolerance", () => {
    expect(scrollEdgeFades({ scrollTop: 3, scrollHeight: 900, clientHeight: 420 }, 4)).toEqual({ top: false, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 477, scrollHeight: 900, clientHeight: 420 }, 4)).toEqual({ top: true, bottom: false });
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 421, clientHeight: 420 }, 2)).toEqual({ top: false, bottom: false });
    expect(scrollEdgeFades({ scrollTop: 0.1, scrollHeight: 900, clientHeight: 420 }, -4)).toEqual({ top: true, bottom: true });
  });

  it("recomputes cleanly when content changes size", () => {
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 900, clientHeight: 420 })).toEqual({ top: false, bottom: true });
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 300, clientHeight: 420 })).toEqual({ top: false, bottom: false });
    expect(scrollEdgeFades({ scrollTop: 0, scrollHeight: 1200, clientHeight: 420 })).toEqual({ top: false, bottom: true });
  });
});

describe("composer wheel ownership", () => {
  it("keeps wheel input inside a multiline composer while that direction can still scroll", () => {
    expect(canScrollInDirection({ scrollTop: 80, scrollHeight: 420, clientHeight: 140 }, -24)).toBe(true);
    expect(canScrollInDirection({ scrollTop: 80, scrollHeight: 420, clientHeight: 140 }, 24)).toBe(true);
  });

  it("hands wheel input back to the chat viewport at the matching textarea boundary", () => {
    expect(canScrollInDirection({ scrollTop: 0, scrollHeight: 420, clientHeight: 140 }, -24)).toBe(false);
    expect(canScrollInDirection({ scrollTop: 280, scrollHeight: 420, clientHeight: 140 }, 24)).toBe(false);
    expect(canScrollInDirection({ scrollTop: 0, scrollHeight: 120, clientHeight: 140 }, 24)).toBe(false);
    expect(canScrollInDirection({ scrollTop: 80, scrollHeight: 420, clientHeight: 140 }, 0)).toBe(false);
  });

  it("normalizes pixel, line, and page wheel deltas before moving the textarea", () => {
    expect(wheelDeltaPixels(12, 0, 140)).toBe(12);
    expect(wheelDeltaPixels(3, 1, 140)).toBe(48);
    expect(wheelDeltaPixels(-1, 2, 140)).toBe(-140);
  });
});


describe("user message navigation", () => {
  const anchorTops = [-420, -18, 164, 740];

  it("selects the closest prior and next user message around the viewport top", () => {
    expect(adjacentUserMessageIndex(anchorTops, 0, "previous")).toBe(1);
    expect(adjacentUserMessageIndex(anchorTops, 0, "next")).toBe(2);
  });

  it("skips the message already aligned with the viewport top", () => {
    expect(adjacentUserMessageIndex([-120, 2, 260], 0, "previous")).toBe(0);
    expect(adjacentUserMessageIndex([-120, 2, 260], 0, "next")).toBe(2);
  });

  it("reports boundaries when no user message exists in that direction", () => {
    expect(adjacentUserMessageIndex([12, 240], 0, "previous")).toBe(-1);
    expect(adjacentUserMessageIndex([-400, -20], 0, "next")).toBe(-1);
    expect(adjacentUserMessageIndex([], 0, "next")).toBe(-1);
  });
});

describe("hydration scroll anchoring", () => {
  it("anchors the first turn whose bottom edge reaches the viewport", () => {
    const turns = [
      { turnId: "a", top: -600, bottom: -100 },
      { turnId: "b", top: -100, bottom: 300 },
      { turnId: "c", top: 300, bottom: 900 },
    ];
    // Viewport top at document y=0: turn b is the first reaching it.
    const anchor = pickViewportTurnAnchor(turns, 0)!;
    expect(anchor).toEqual({ turnId: "b", viewportTop: -100 });
    expect(pickViewportTurnAnchor([], 0)).toBeNull();
  });

  it("skips turns entirely above the viewport, even fully scrolled past ones", () => {
    const turns = [{ turnId: "a", top: -2000, bottom: -50 }];
    expect(pickViewportTurnAnchor(turns, 0)).toBeNull();
  });

  it("reports a correction only when content above the anchor grew", () => {
    // Anchor captured at viewport y = 20; after the commit the same turn sits
    // at y = 1240 because an earlier turn hydrated and grew by 1220px.
    expect(anchorScrollDelta({ turnId: "t", viewportTop: 20 }, 1240)).toBe(1220);
    // Growth at or below the anchor leaves it in place: no correction.
    expect(anchorScrollDelta({ turnId: "t", viewportTop: 20 }, 20)).toBe(0);
    expect(anchorScrollDelta({ turnId: "t", viewportTop: 20 }, 20.5)).toBe(0);
  });
});

describe("streaming follow-latest detachment", () => {
  it("separates a user scroll-up from a layout shrink", () => {
    // Content height unchanged and the viewport moved up: the user scrolled.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 968, scrollHeight: 4000 },
      ),
    ).toBe("user-scroll-up");
    // Content above collapsed; the browser clamped scrollTop while the reader
    // was pinned to the bottom.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 870, scrollHeight: 3870 },
      ),
    ).toBe("layout-shrink");
    // Downward movement and sub-pixel jitter are neither.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 1040, scrollHeight: 4040 },
      ),
    ).toBe("none");
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 999.5, scrollHeight: 4000 },
      ),
    ).toBe("none");
  });

  it("keeps a pure clamp classified as layout shrink", () => {
    // The whole upward move is explained by content that disappeared.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 900, scrollHeight: 3900 },
      ),
    ).toBe("layout-shrink");
    // The move exceeds the shrink: the excess is the reader's own scroll.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 850, scrollHeight: 3900 },
      ),
    ).toBe("user-scroll-up");
  });

  it("treats a clamp caused by a taller viewport as layout shrink, not the reader", () => {
    // The composer grows or the window shrinks: the scroll range shrinks by
    // the clientHeight delta, the browser clamps a bottom-pinned scrollTop up
    // by exactly that much. The reader did not scroll; the follower must stay.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1737, scrollHeight: 2233, clientHeight: 496 },
        { scrollTop: 1514, scrollHeight: 2233, clientHeight: 719 },
      ),
    ).toBe("layout-shrink");
    // Content shrink and viewport growth in the same frame add up.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1737, scrollHeight: 2233, clientHeight: 496 },
        { scrollTop: 1464, scrollHeight: 2183, clientHeight: 719 },
      ),
    ).toBe("layout-shrink");
    // Beyond the range that disappeared it is still the reader's own scroll.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1737, scrollHeight: 2233, clientHeight: 496 },
        { scrollTop: 1400, scrollHeight: 2233, clientHeight: 719 },
      ),
    ).toBe("user-scroll-up");
    // A viewport that gets SHORTER widens the range: an upward move is then
    // never a clamp.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1514, scrollHeight: 2233, clientHeight: 719 },
        { scrollTop: 1500, scrollHeight: 2233, clientHeight: 496 },
      ),
    ).toBe("user-scroll-up");
    // Callers without a clientHeight keep the content-only classification.
    expect(
      classifyPinnedScrollChange(
        { scrollTop: 1000, scrollHeight: 4000 },
        { scrollTop: 968, scrollHeight: 4000 },
      ),
    ).toBe("user-scroll-up");
  });

  it("keeps a slow scroll-up detached even inside the near-bottom band", () => {
    // 10px from the bottom is still "near bottom" by threshold, but the user
    // asked to read: do not re-attach and pull the viewport back.
    expect(
      resolveFollowLatest({ holdOff: true, nearBottom: true, distanceToBottom: 10 }),
    ).toEqual({ follow: false, holdOff: true });
    // Slow steps never cross the band, so the hold must survive them.
    expect(
      resolveFollowLatest({ holdOff: true, nearBottom: true, distanceToBottom: 71 }),
    ).toEqual({ follow: false, holdOff: true });
  });

  it("re-attaches only at the real bottom or through an explicit jump", () => {
    expect(
      resolveFollowLatest({ holdOff: true, nearBottom: true, distanceToBottom: 0 }),
    ).toEqual({ follow: true, holdOff: false });
    expect(
      resolveFollowLatest({ holdOff: false, nearBottom: true, distanceToBottom: 12 }),
    ).toEqual({ follow: true, holdOff: false });
    expect(
      resolveFollowLatest({ holdOff: false, nearBottom: false, distanceToBottom: 900 }),
    ).toEqual({ follow: false, holdOff: false });
  });
});

describe("chat library turn jump", () => {
  // 用户反馈：点击收藏的回答跳转不过去。跨会话时目标会话的 turns 由
  // session_turns_load 异步回填；切换瞬间一次性 scrollIntoView 必然找不到目标，
  // 之后视口停在新会话底部。请求必须等到目标 Turn 渲染后再消费。
  const request = { sessionId: "session-b", turnId: "turn-old", nonce: 7 };

  it("waits while the target session still omits its turns and the turn has not arrived", () => {
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: true,
        renderedTurnIds: new Set(),
      }),
    ).toBe("pending");
  });

  it("consumes the request once the target turn is rendered", () => {
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: true,
        renderedTurnIds: new Set(["turn-old"]),
      }),
    ).toBe("consume");
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: false,
        renderedTurnIds: new Set(["turn-old"]),
      }),
    ).toBe("consume");
  });

  it("asks the Host to locate a turn older than the restored window once the session is loaded", () => {
    // 大会话只恢复最近 30 个 turn：会话 turns 已到齐却没有目标，不是「不存在」，
    // 而是要 Host 从索引定位该 Turn 并返回以它结尾的一页。
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: false,
        renderedTurnIds: new Set(["turn-other"]),
      }),
    ).toBe("locate");
  });

  it("gives up only once the Host confirmed the turn is missing, or the request is stale", () => {
    // Host 回 session_turn_located{found:false}（收藏指向已删除/轮转的内容）。
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: false,
        renderedTurnIds: new Set(["turn-other"]),
        locatedMissing: true,
      }),
    ).toBe("give-up");
    // 缺失标记不能盖过已渲染的目标（比如同一 Turn 刚被别处加载进来）。
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-b",
        turnsOmitted: false,
        renderedTurnIds: new Set(["turn-old"]),
        locatedMissing: true,
      }),
    ).toBe("consume");
    // 切到别的会话后残留的请求不属于当前时间线。
    expect(
      resolveTurnJumpState({
        request,
        activeSessionId: "session-c",
        turnsOmitted: true,
        renderedTurnIds: new Set(),
      }),
    ).toBe("give-up");
    expect(
      resolveTurnJumpState({
        request: null,
        activeSessionId: "session-b",
        turnsOmitted: false,
        renderedTurnIds: new Set(),
      }),
    ).toBe("give-up");
  });

  it("targets the turn top with the outline inset, clamped to the reachable range", () => {
    // 目标在视口上方：scrollTop 减去相对偏移，留出 24px 顶部内边距。
    expect(
      turnJumpTargetScrollTop({
        scrollTop: 3226,
        turnViewportTop: -3194,
        viewportTop: 0,
        maxScrollTop: 3226,
        offset: 24,
      }),
    ).toBe(8);
    // 目标在视口下方且短于视口：不能滚超过最大可达位置。
    expect(
      turnJumpTargetScrollTop({
        scrollTop: 0,
        turnViewportTop: 5000,
        viewportTop: 0,
        maxScrollTop: 3226,
        offset: 24,
      }),
    ).toBe(3226);
    // 视口自身被顶部工具栏偏移时，用相对几何而不是绝对坐标。
    expect(
      turnJumpTargetScrollTop({
        scrollTop: 100,
        turnViewportTop: 400,
        viewportTop: 50,
        maxScrollTop: 5000,
        offset: 24,
      }),
    ).toBe(426);
    // 非有限值回退到当前滚动位置，不产生 NaN。
    expect(
      turnJumpTargetScrollTop({
        scrollTop: 100,
        turnViewportTop: Number.NaN,
        viewportTop: 0,
        maxScrollTop: 5000,
        offset: 24,
      }),
    ).toBe(100);
  });
});

it("uses the fold pin rather than the prior event when a preview grows before scroll delivery", () => {
  const previous = { scrollTop: 1655, scrollHeight: 2374, clientHeight: 719 };
  const viewport = { ...previous, scrollHeight: 2441 };
  const pin = pinFoldBottom(viewport, 82);
  expect(viewport.scrollTop).toBe(1640);
  viewport.scrollHeight = 2551;
  expect(classifyPinnedScrollChange(previous, viewport)).toBe("user-scroll-up");
  expect(classifyPinnedScrollChange(pin, viewport)).toBe("none");
  const growth = viewport.scrollHeight - pin.scrollHeight;
  expect(isNearScrollBottom({ ...viewport, scrollHeight: viewport.scrollHeight - 82 - growth })).toBe(true);
  viewport.scrollTop -= 3;
  expect(classifyPinnedScrollChange(pin, viewport)).toBe("user-scroll-up");
});
