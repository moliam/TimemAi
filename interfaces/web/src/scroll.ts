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

// ---- Bounded mount window for the Turn timeline -------------------------
//
// The client may hold up to MAX_CLIENT_TURNS Turns of data, but only a window
// of them is mounted in the DOM. The window is a pure function of the data
// plus one render-driving view state per cached pane: either "the latest
// window" or "a window anchored on a stable Turn id". Never two
// newest-relative counters: a live append or a Host prepend must not move a
// reader to different content.

export const TIMELINE_MOUNT_WINDOW = 60;
/** Rows kept on the far side when the window shifts, so a retained boundary
 * row can anchor the reader's position (a full-window shift is disjoint). */
export const TIMELINE_WINDOW_OVERLAP = 8;

export type TimelineWindowView =
  | { kind: "latest" }
  /** `turnId` is mounted `offsetFromTop` rows below the window's top (0 = top
   * row; clamped at the data end). A positive offset is how "Earlier" keeps
   * the reader's row in place while earlier Turns appear above it. */
  | { kind: "anchor"; turnId: string; offsetFromTop: number };

export type TimelineWindow = {
  /** Index range [start, end) into the input turn array. */
  start: number;
  end: number;
  /** Loaded turns before the window (reachable through "Earlier"). */
  hiddenOlder: number;
  /** Loaded turns after the window (reachable through "Newer"/"Back to latest"). */
  hiddenNewer: number;
  /** The view the window was computed from, normalised (anchor unknown → latest). */
  view: TimelineWindowView;
};

/**
 * The mounted range for a pane. `focusTurnId` (the row holding keyboard
 * focus) is kept inside the window as one explicit exception: the range is
 * widened by one slot toward it when it would otherwise fall out. The active
 * (working) Turn is the caller's own single exception and is not part of this
 * range.
 */
export function mountedTurnWindow(
  turns: ReadonlyArray<{ turn_id: string }>,
  view: TimelineWindowView,
  options: { focusTurnId?: string | null; windowSize?: number } = {},
): TimelineWindow {
  const size = Math.max(1, options.windowSize ?? TIMELINE_MOUNT_WINDOW);
  const total = turns.length;
  if (total <= size) {
    return { start: 0, end: total, hiddenOlder: 0, hiddenNewer: 0, view: { kind: "latest" } };
  }
  let start = total - size;
  let resolved: TimelineWindowView = { kind: "latest" };
  if (view.kind === "anchor") {
    const index = turns.findIndex((turn) => turn.turn_id === view.turnId);
    if (index >= 0) {
      const offset = Math.min(Math.max(0, Math.round(view.offsetFromTop)), size - 1);
      start = Math.min(Math.max(0, index - offset), total - size);
      resolved = { kind: "anchor", turnId: view.turnId, offsetFromTop: index - start };
    }
  }
  let end = Math.min(start + size, total);
  // One explicit focus exception: a focused row immediately outside the range
  // (distance 1) is kept mounted, so the range grows to K+1 for that render
  // and never beyond. A focused row further away is not an exception — it is
  // a different window, which keyboard navigation never produces.
  if (options.focusTurnId) {
    const focus = turns.findIndex((turn) => turn.turn_id === options.focusTurnId);
    if (focus === start - 1) start = focus;
    else if (focus === end) end = focus + 1;
  }
  return {
    start,
    end,
    hiddenOlder: Math.max(0, start),
    hiddenNewer: Math.max(0, total - end),
    view: resolved,
  };
}

/**
 * Shift one step older. The anchor is the window's current top row, which the
 * shift keeps mounted (overlap), so the reader's viewport stays on the same
 * content while earlier Turns appear above it.
 */
export function shiftTimelineWindowOlder(
  turns: ReadonlyArray<{ turn_id: string }>,
  current: TimelineWindow,
): TimelineWindowView | null {
  if (current.hiddenOlder <= 0) return null;
  const step = Math.max(1, (current.end - current.start) - TIMELINE_WINDOW_OVERLAP);
  // The current top row moves `step` rows down inside the new window.
  return { kind: "anchor", turnId: turns[current.start].turn_id, offsetFromTop: step };
}

/** Select the first row beyond this window. Near latest the new range clamps,
 * so the target can be inside the mounted slice rather than at its start.
 * The caller positions the viewport by this ID after the commit. */
export function shiftTimelineWindowNewer(
  turns: ReadonlyArray<{ turn_id: string }>,
  current: TimelineWindow,
): TimelineWindowView | null {
  if (current.hiddenNewer <= 0) return null;
  return { kind: "anchor", turnId: turns[current.end].turn_id, offsetFromTop: 0 };
}

/** Window a loaded-but-unmounted target Turn (deep link, history panel). */
export function timelineWindowAroundTurn(turnId: string): TimelineWindowView {
  return { kind: "anchor", turnId, offsetFromTop: 0 };
}

/** Whether a Turn id is inside the mounted range. */
export function timelineWindowHas(
  current: TimelineWindow,
  turns: ReadonlyArray<{ turn_id: string }>,
  turnId: string,
): boolean {
  for (let index = current.start; index < current.end; index += 1) {
    if (turns[index]?.turn_id === turnId) return true;
  }
  return false;
}
