export type ScrollMetrics = {
  scrollTop: number;
  scrollHeight: number;
  /** Viewport height when known; a shorter scroll range (taller composer,
   * resized window) clamps scrollTop exactly like a content shrink does. */
  clientHeight?: number;
};

// A fold can clamp the viewport before its scroll event is dispatched. Capture
// the actual position immediately, not the geometry after the next preview.
export function pinFoldBottom(viewport: Pick<HTMLElement, "scrollTop" | "scrollHeight" | "clientHeight">, gap: number) {
  const { scrollHeight, clientHeight } = viewport;
  viewport.scrollTop = Math.max(0, scrollHeight - clientHeight - gap);
  return { scrollTop: viewport.scrollTop, scrollHeight, clientHeight };
}

export type SessionScrollPosition = {
  scrollTop: number;
  followLatest: boolean;
};

export function preservePrependScrollTop(previous: ScrollMetrics, nextScrollHeight: number) {
  return Math.max(0, previous.scrollTop + Math.max(0, nextScrollHeight - previous.scrollHeight));
}

export function isNearScrollBottom(metrics: ScrollMetrics & { clientHeight: number }, threshold = 72) {
  return metrics.scrollHeight - metrics.scrollTop - metrics.clientHeight <= threshold;
}

export function scrollEdgeFades(metrics: ScrollMetrics & { clientHeight: number }, epsilon = 1) {
  const threshold = Math.max(0, epsilon);
  const maxScrollTop = Math.max(0, metrics.scrollHeight - metrics.clientHeight);
  if (maxScrollTop <= threshold) return { top: false, bottom: false };
  const scrollTop = Math.max(0, Math.min(metrics.scrollTop, maxScrollTop));
  return {
    top: scrollTop > threshold,
    bottom: scrollTop < maxScrollTop - threshold,
  };
}

export function restoreSessionScrollTop(position: SessionScrollPosition | undefined, scrollHeight: number) {
  if (!position || position.followLatest) return scrollHeight;
  return Math.max(0, Math.min(position.scrollTop, scrollHeight));
}

export function canScrollInDirection(
  metrics: ScrollMetrics & { clientHeight: number },
  deltaY: number,
  epsilon = 1,
) {
  const maxScrollTop = Math.max(0, metrics.scrollHeight - metrics.clientHeight);
  if (deltaY < 0) return metrics.scrollTop > epsilon;
  if (deltaY > 0) return metrics.scrollTop < maxScrollTop - epsilon;
  return false;
}

export function wheelDeltaPixels(deltaY: number, deltaMode: number, clientHeight: number) {
  if (deltaMode === 1) return deltaY * 16;
  if (deltaMode === 2) return deltaY * Math.max(1, clientHeight);
  return deltaY;
}

export type UserMessageNavigationDirection = "previous" | "next";

export function adjacentUserMessageIndex(
  anchorTops: readonly number[],
  referenceTop: number,
  direction: UserMessageNavigationDirection,
  epsilon = 4,
) {
  if (direction === "previous") {
    for (let index = anchorTops.length - 1; index >= 0; index -= 1) {
      if (anchorTops[index] < referenceTop - epsilon) return index;
    }
    return -1;
  }
  return anchorTops.findIndex((top) => top > referenceTop + epsilon);
}

export type ViewportTurnAnchor = { turnId: string; viewportTop: number };

export type TurnJumpRequest = { sessionId: string; turnId: string; nonce: number };

export type TurnJumpResolution = "consume" | "pending" | "locate" | "give-up";

/**
 * Jump-to-turn (chat library favorites/search) across the async session
 * switch: the target Session may still be loading its omitted turns, and the
 * target Turn may be older than the restored window, so it is not necessarily
 * in the DOM (or even in the client's Session) when the request arrives.
 *  - consume: the Turn is rendered; the timeline scrolls now.
 *  - pending: the Session still omits its turns and the Turn has not arrived;
 *    wait for the session_turns response (bounded by the caller's deadline).
 *  - locate: the Session's turns are loaded but the Turn is not among them —
 *    it predates the restored window. Ask the Host for one history page
 *    ending at the Turn (session_turn_locate); the merged page makes the
 *    next pass consume. Sent once per request (tracked by the caller).
 *  - give-up: the Host reported no record of the Turn (deleted/rotated
 *    content), or the request belongs to another Session; drop it.
 */
export function resolveTurnJumpState(params: {
  request: TurnJumpRequest | null | undefined;
  activeSessionId: string;
  turnsOmitted: boolean;
  renderedTurnIds: ReadonlySet<string>;
  /** Set by the caller once `session_turn_locate` answered `turn_id: null`. */
  locatedMissing?: boolean;
}): TurnJumpResolution {
  const { request } = params;
  if (!request || request.sessionId !== params.activeSessionId) return "give-up";
  if (params.renderedTurnIds.has(request.turnId)) return "consume";
  if (params.turnsOmitted) return "pending";
  return params.locatedMissing ? "give-up" : "locate";
}

/**
 * ScrollTop that puts a Turn's top at the viewport top (same inset as the
 * reading-outline navigation). Falls back to the bottom-most reachable
 * position when the Turn is shorter than the viewport.
 */
export function turnJumpTargetScrollTop(params: {
  scrollTop: number;
  turnViewportTop: number;
  viewportTop: number;
  maxScrollTop: number;
  offset: number;
}): number {
  const { scrollTop, turnViewportTop, viewportTop, maxScrollTop, offset } = params;
  if (![scrollTop, turnViewportTop, viewportTop, maxScrollTop, offset].every(Number.isFinite))
    return scrollTop;
  return Math.max(0, Math.min(scrollTop + turnViewportTop - viewportTop - Math.max(0, offset), maxScrollTop));
}

/**
 * First restored turn whose bottom edge reaches the viewport. Anchoring its
 * top pins the reading position while later turns hydrate and grow: a
 * hydration commit that expands content above the anchored turn is cancelled
 * by an equal scrollTop correction, and expansion below it needs no change.
 */
export function pickViewportTurnAnchor(
  turns: ReadonlyArray<{ turnId: string; top: number; bottom: number }>,
  viewportTop: number,
  epsilon = 1,
): ViewportTurnAnchor | null {
  for (const turn of turns) {
    if (turn.bottom > viewportTop + epsilon) {
      return { turnId: turn.turnId, viewportTop: turn.top - viewportTop };
    }
  }
  return null;
}

/**
 * ScrollTop correction that pins the anchored turn back to its captured
 * viewport offset after a commit moved content above it. Returns 0 when the
 * anchor already sits where the reader left it.
 */
export function anchorScrollDelta(
  anchor: ViewportTurnAnchor,
  elementViewportTop: number,
  epsilon = 1,
): number {
  const delta = elementViewportTop - anchor.viewportTop;
  return Math.abs(delta) <= epsilon ? 0 : delta;
}

/**
 * 贴底跟随时，一次提交后滚动位置上移的两种可能：浏览器把 scrollTop 夹小（应补偿），
 * 或用户自己往上滚（必须立刻脱钩、不能拉回）。夹取来自可滚动范围变小：上方内容
 * 变矮（scrollHeight 减小）或视口变高（clientHeight 增大：输入区收起、侧栏折叠、
 * 窗口缩放）。用户上滚不会让可滚动范围变小，用这个区分。
 */
export type PinnedScrollChange = "none" | "user-scroll-up" | "layout-shrink";

export function classifyPinnedScrollChange(
  previous: ScrollMetrics,
  current: ScrollMetrics,
  epsilon = 1,
): PinnedScrollChange {
  const movedUp = previous.scrollTop - current.scrollTop;
  if (movedUp <= epsilon) return "none";
  const scrollRange = (metrics: ScrollMetrics) =>
    metrics.scrollHeight - (metrics.clientHeight ?? 0);
  const shrank = scrollRange(previous) - scrollRange(current);
  // A layout shrink can clamp scrollTop by at most the scroll range that
  // disappeared. Anything beyond that is the reader's own upward scroll, even
  // when both happen in the same frame.
  return movedUp > shrank + epsilon ? "user-scroll-up" : "layout-shrink";
}

/**
 * 是否继续贴底跟随。用户主动上滚会一直保持脱钩，哪怕仍在“底部附近”的阈值内；
 * 只有真正回到底部（或显式点“跳到最新”）才恢复，避免流式内容把慢滚拉回去。
 */
export function resolveFollowLatest(params: {
  holdOff: boolean;
  nearBottom: boolean;
  distanceToBottom: number;
  bottomEpsilon?: number;
}): { follow: boolean; holdOff: boolean } {
  const bottomEpsilon = params.bottomEpsilon ?? 2;
  const holdOff = params.holdOff && params.distanceToBottom > bottomEpsilon;
  return { follow: !holdOff && params.nearBottom, holdOff };
}
