import { describe, expect, it } from "vitest";
import {
  TIMELINE_MOUNT_WINDOW,
  TIMELINE_WINDOW_OVERLAP,
  mountedTurnWindow,
  shiftTimelineWindowNewer,
  shiftTimelineWindowOlder,
  timelineWindowAroundTurn,
  timelineWindowHas,
} from "../src/scroll";

const turns = (count: number) =>
  Array.from({ length: count }, (_, index) => ({ turn_id: `t${index}` }));
const K = TIMELINE_MOUNT_WINDOW;

describe("bounded Turn mount window", () => {
  it("mounts everything when the data fits one window", () => {
    const window = mountedTurnWindow(turns(K), { kind: "latest" });
    expect(window).toMatchObject({ start: 0, end: K, hiddenOlder: 0, hiddenNewer: 0 });
  });

  it("the latest window is the newest K turns and a live append does not move a reader", () => {
    const before = mountedTurnWindow(turns(1200), { kind: "latest" });
    expect(before.start).toBe(1200 - K);
    expect(before.hiddenOlder).toBe(1200 - K);
    expect(before.hiddenNewer).toBe(0);
    // A live append (new Turn at the end): the latest window slides by one
    // row, which is correct for a reader at latest.
    const after = mountedTurnWindow(turns(1201), { kind: "latest" });
    expect(after.start).toBe(1201 - K);
    // The same reader anchored on a row keeps that row at the same offset.
    const anchored = { kind: "anchor" as const, turnId: "t1100", offsetFromTop: 4 };
    const a1 = mountedTurnWindow(turns(1200), anchored);
    const a2 = mountedTurnWindow(turns(1201), anchored);
    expect(turns(1200)[a1.start + 4].turn_id).toBe("t1100");
    expect(turns(1201)[a2.start + 4].turn_id).toBe("t1100");
    expect(a1.start).toBe(a2.start);
  });

  it("a Host prepend does not move an anchored reader either", () => {
    const anchored = { kind: "anchor" as const, turnId: "t1100", offsetFromTop: 4 };
    const a1 = mountedTurnWindow(turns(1200), anchored);
    const prepended = [{ turn_id: "p0" }, { turn_id: "p1" }, ...turns(1200)];
    const a2 = mountedTurnWindow(prepended, anchored);
    expect(prepended[a2.start + 4].turn_id).toBe("t1100");
  });

  it("an unknown anchor falls back to the latest window", () => {
    const window = mountedTurnWindow(turns(1200), { kind: "anchor", turnId: "gone", offsetFromTop: 0 });
    expect(window.view).toEqual({ kind: "latest" });
    expect(window.start).toBe(1200 - K);
  });

  it("Earlier keeps the current top row mounted as the anchor, one step down", () => {
    const data = turns(1200);
    let window = mountedTurnWindow(data, { kind: "latest" });
    const topBefore = data[window.start].turn_id;
    const view = shiftTimelineWindowOlder(data, window);
    expect(view).not.toBeNull();
    const next = mountedTurnWindow(data, view!);
    const step = K - TIMELINE_WINDOW_OVERLAP;
    expect(next.end - next.start).toBe(K);
    expect(next.start).toBe(window.start - step);
    expect(data[next.start + step].turn_id).toBe(topBefore);
    expect(next.hiddenOlder).toBe(window.hiddenOlder - step);
    expect(next.hiddenNewer).toBe(step);
  });

  it("repeated Earlier never exceeds K and stops at the oldest turn", () => {
    const data = turns(300);
    let window = mountedTurnWindow(data, { kind: "latest" });
    let clicks = 0;
    while (window.hiddenOlder > 0) {
      const view = shiftTimelineWindowOlder(data, window);
      expect(view).not.toBeNull();
      window = mountedTurnWindow(data, view!);
      expect(window.end - window.start).toBeLessThanOrEqual(K);
      clicks += 1;
      expect(clicks).toBeLessThan(50);
    }
    expect(window.start).toBe(0);
    expect(shiftTimelineWindowOlder(data, window)).toBeNull();
  });

  it("Newer lands on the first newly shown row and shows up whenever newer rows are hidden", () => {
    const data = turns(1200);
    let window = mountedTurnWindow(data, shiftTimelineWindowOlder(data, mountedTurnWindow(data, { kind: "latest" }))!);
    expect(window.hiddenNewer).toBeGreaterThan(0);
    const firstHiddenNewer = data[window.end].turn_id;
    const view = shiftTimelineWindowNewer(data, window)!;
    expect(view.turnId).toBe(firstHiddenNewer);
    expect(view.offsetFromTop).toBe(0);
    const next = mountedTurnWindow(data, view);
    // One step from the latest window is clamped to the latest window: a
    // full K rows must stay mountable, so the target sits at the overlap.
    expect(timelineWindowHas(next, data, firstHiddenNewer)).toBe(true);
    expect(next.end).toBe(1200);
    expect(next.hiddenNewer).toBe(0);
    expect(next.end - next.start).toBe(K);
    expect(shiftTimelineWindowNewer(data, next)).toBeNull();
    // From deeper in history the step lands the first hidden row on top.
    const deep = mountedTurnWindow(data, timelineWindowAroundTurn("t100"));
    const deepView = shiftTimelineWindowNewer(data, deep)!;
    const deepNext = mountedTurnWindow(data, deepView);
    expect(data[deepNext.start].turn_id).toBe(data[deep.end].turn_id);
    expect(deepNext.view).toEqual({ kind: "anchor", turnId: data[deep.end].turn_id, offsetFromTop: 0 });
  });

  it("a loaded-but-unmounted target is centred as the top row; an unmounted id is reported as such", () => {
    const data = turns(1200);
    const window = mountedTurnWindow(data, { kind: "latest" });
    expect(timelineWindowHas(window, data, "t1199")).toBe(true);
    expect(timelineWindowHas(window, data, "t1100")).toBe(false);
    expect(timelineWindowHas(window, data, "t3")).toBe(false);
    const jumped = mountedTurnWindow(data, timelineWindowAroundTurn("t3"));
    expect(data[jumped.start].turn_id).toBe("t3");
    expect(timelineWindowHas(jumped, data, "t3")).toBe(true);
    // An anchor beyond the data end clamps so the window stays full.
    const clamped = mountedTurnWindow(data, timelineWindowAroundTurn("t1199"));
    expect(clamped.end - clamped.start).toBe(K);
    expect(clamped.hiddenNewer).toBe(0);
  });

  it("a focused row immediately outside the range is the single explicit exception (K+1), never further", () => {
    const data = turns(1200);
    const adjacent = mountedTurnWindow(data, { kind: "latest" }, { focusTurnId: "t1139" });
    expect(adjacent.start).toBe(1139);
    expect(adjacent.end - adjacent.start).toBe(K + 1);
    expect(timelineWindowHas(adjacent, data, "t1139")).toBe(true);
    const far = mountedTurnWindow(data, { kind: "latest" }, { focusTurnId: "t1100" });
    expect(far.end - far.start).toBe(K);
    expect(timelineWindowHas(far, data, "t1100")).toBe(false);
  });
});
