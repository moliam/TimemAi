// The implicit root intersects *all* clipping ancestors, including the actual
// scrolling transcript, collapsed panels and inactive session panes. No scroll
// listeners, overscan or per-frame DOM measurements of the history.
type Refresh = (intersects: boolean) => void;
const targets = new WeakMap<Element, Refresh>();
const visible = new Set<Refresh>();
let viewport: IntersectionObserver | undefined;
let theme: MutationObserver | undefined;
let mounted = 0;
function refreshVisible() {
  for (const refresh of visible) refresh(true);
}
// Cheap viewport test used only when the debounce fires: it does not model
// clipping ancestors (the observer still owns that and its late `false` stops
// whatever was activated), it only avoids starting work for a block that has
// plainly left the viewport.
function stillIntersectsViewport(node: Element): boolean {
  const rect = node.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return false;
  return rect.bottom > 0 && rect.top < window.innerHeight && rect.right > 0 && rect.left < window.innerWidth;
}

export function observeDiagram(node: Element, themed: boolean, activate: (dark: boolean) => () => void) {
  if (!mounted++) {
    viewport = new IntersectionObserver(entries => {
      for (const entry of entries) {
        targets.get(entry.target)?.(entry.isIntersecting && entry.intersectionRatio > 0);
      }
    }, { threshold: [0, 0.00001] }); // touching an edge isn't a visible pixel
    theme = new MutationObserver(refreshVisible);
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    document.addEventListener("visibilitychange", refreshVisible);
  }
  let active: boolean | undefined;
  let timer: number | undefined;
  let stop: (() => void) | undefined;
  function refresh(intersects: boolean) {
    if (intersects) visible.add(refresh);
    else visible.delete(refresh);
    const next = intersects && !document.hidden ? themed && document.documentElement.dataset.theme !== "light" : undefined;
    if (next === active) return;
    active = next;
    clearTimeout(timer);
    stop?.();
    stop = undefined;
    if (next !== undefined) {
      // Don't spin up workers or decode images while skimming past a block.
      // The debounce only defers the decision; when it fires the block may
      // already have been scrolled past again (a slow frame loop delivers the
      // observer's `false` after the 80 ms), so confirm the block still has a
      // visible pixel before paying for it. One rect read per activation, not
      // per frame.
      timer = window.setTimeout(() => {
        if (!node.isConnected || document.hidden || !stillIntersectsViewport(node)) return;
        stop = activate(next);
      }, 80);
    }
  }
  targets.set(node, refresh);
  viewport!.observe(node);
  return () => {
    refresh(false);
    targets.delete(node);
    viewport!.unobserve(node);
    if (!--mounted) {
      viewport!.disconnect();
      theme!.disconnect();
      document.removeEventListener("visibilitychange", refreshVisible);
    }
  };
}
