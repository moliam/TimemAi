export type TimelineNavigationRequest = { request(): void } | null | undefined;

export type TimelineNavigationWork = {
  navigation: TimelineNavigationRequest;
  geometry: TimelineNavigationRequest;
  layout: TimelineNavigationRequest;
};

export type TimelineNavigationInvalidation = "scroll" | "content" | "layout";

// Image attachment/release and controls inside a size-contained diagram
// cannot move message or heading anchors. Insertion/removal of the slot
// itself still targets its parent; mixed batches must invalidate as usual.
export function observeTimelineContent(root: Element, invalidate: () => void) {
  const observer = new MutationObserver(records => {
    if (records.some(({ target }) => !(target instanceof Element && target.closest(".diagram-slot")))) {
      invalidate();
    }
  });
  observer.observe(root, { childList: true, subtree: true });
  return observer;
}

/**
 * Keeps the performance trade-off explicit:
 * - scroll may only derive navigation state from cached offsets;
 * - content changes may rebuild cached offsets;
 * - activation/size/outline layout changes may also remeasure floating layout.
 */
export function requestTimelineNavigationWork(
  invalidation: TimelineNavigationInvalidation,
  work: TimelineNavigationWork,
) {
  if (invalidation === "scroll") {
    work.navigation?.request();
    return;
  }
  work.geometry?.request();
  if (invalidation === "layout") work.layout?.request();
}
