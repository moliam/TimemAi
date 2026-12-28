import { describe, expect, it } from "vitest";
import { readDockFold, writeDockFold, DOCK_FOLD_STORAGE_KEY } from "../src/dock_fold";

const EMPTY = { folded: [], manual: [], autoTurn: {}, manualTurn: {} };
const LIMIT = 64;

describe("dock fold memory", () => {
  // The module reads `window.localStorage` lazily; a stub on globalThis is enough.
  const store = new Map<string, string>();
  (globalThis as { window?: unknown }).window = { localStorage: {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => { store.set(k, v); },
  } };
  const reset = () => store.clear();

  it("keeps the auto-folded turn and the manual toggle apart from the fold itself", () => {
    reset();
    writeDockFold(new Set(["s1", "s2"]), new Set(["s2"]), { s1: "s1\u0000t9" }, { s2: "s2\u0000t9" });
    const read = readDockFold();
    expect(read.folded).toEqual(["s1", "s2"]);
    expect(read.manual).toEqual(["s2"]);
    expect(read.autoTurn).toEqual({ s1: "s1\u0000t9" });
    expect(read.manualTurn).toEqual({ s2: "s2\u0000t9" });
  });

  it("keeps an unfolded Agent's turn marks: 'folded now' and 'already auto-folded this turn' are separate facts", () => {
    reset();
    writeDockFold(new Set(), new Set(), { s1: "s1\u0000t1" }, { s1: "s1\u0000t1" });
    const read = readDockFold();
    expect(read).toEqual({ folded: [], manual: [], autoTurn: { s1: "s1\u0000t1" }, manualTurn: { s1: "s1\u0000t1" } });
    // A manual fold has no source turn; it is kept on its own.
    writeDockFold(new Set(["s9"]), new Set(["s9"]), {}, {});
    expect(readDockFold().folded).toEqual(["s9"]);
    expect(readDockFold().manual).toEqual(["s9"]);
  });

  it("evicts atomically: the active Agent's fold keeps its source, an evicted Agent loses fold and marks together", () => {
    reset();
    // 64 other Agents already own valid automatic folds; the active one folds now.
    const folded = new Set(Array.from({ length: LIMIT }, (_, i) => `o${i}`));
    const autoTurn = Object.fromEntries(Array.from({ length: LIMIT }, (_, i) => [`o${i}`, `o${i}\u0000t`]));
    folded.add("me");
    autoTurn.me = "me\u0000t";
    writeDockFold(folded, new Set(), autoTurn, {}, "me");
    const read = readDockFold();
    expect(read.folded).toHaveLength(LIMIT);
    expect(read.manual).toEqual([]);
    expect(read.folded).toContain("me");
    expect(read.autoTurn.me).toBe("me\u0000t");
    expect(Object.keys(read.autoTurn)).toHaveLength(LIMIT);
    // The Agent that did not fit (last in insertion order after the active
    // one) is gone from every list, not from the fold alone.
    const evicted = `o63`;
    expect(read.folded).not.toContain(evicted);
    expect(read.autoTurn[evicted]).toBeUndefined();
    expect(read.folded).toContain("o0");
    // Invariant: every non-manual fold has its source turn.
    for (const id of read.folded) expect(read.autoTurn[id], id).toBeTruthy();
  });

  it("bounds every list at the limit and keeps the lists consistent", () => {
    reset();
    const folded = new Set(Array.from({ length: 70 }, (_, i) => `f${i}`));
    const autoTurn = Object.fromEntries(Array.from({ length: 70 }, (_, i) => [`f${i}`, `f${i}\u0000t`]));
    const manualTurn = Object.fromEntries(Array.from({ length: 70 }, (_, i) => [`m${i}`, `m${i}\u0000t`]));
    writeDockFold(folded, new Set(), autoTurn, manualTurn);
    const read = readDockFold();
    expect(read.folded.length).toBeLessThanOrEqual(LIMIT);
    expect(Object.keys(read.autoTurn).length).toBeLessThanOrEqual(LIMIT);
    expect(Object.keys(read.manualTurn).length).toBeLessThanOrEqual(LIMIT);
    for (const id of read.folded) expect(read.autoTurn[id], id).toBeTruthy();
    // Nothing outside the kept set survives in any list.
    const kept = new Set([...read.folded, ...Object.keys(read.autoTurn), ...Object.keys(read.manualTurn)]);
    expect(kept.size).toBeLessThanOrEqual(LIMIT);
  });

  it("self-heals stale folds without a source on read and on write", () => {
    reset();
    // Old data: folded without manual mark and without autoTurn source.
    (globalThis as { window: { localStorage: { setItem(k: string, v: string): void } } }).window.localStorage.setItem(
      DOCK_FOLD_STORAGE_KEY,
      JSON.stringify({ folded: ["s1", "s2"], manual: ["s2"], autoTurn: {}, manualTurn: {} }),
    );
    const read = readDockFold();
    expect(read.folded).toEqual(["s2"]); // s1 dropped: nothing could ever unfold it
    expect(read.manual).toEqual(["s2"]);
    // Same on write: a fold whose source is missing is not persisted.
    writeDockFold(new Set(["s3"]), new Set(), {}, {});
    expect(readDockFold().folded).toEqual([]);
  });

  it("drops malformed entries and yields an empty memory for unusable storage", () => {
    reset();
    (globalThis as { window: { localStorage: { setItem(k: string, v: string): void } } }).window.localStorage.setItem(
      DOCK_FOLD_STORAGE_KEY,
      JSON.stringify({ folded: ["s1", 7, "s1", ""], manual: ["s9"], autoTurn: { s1: 7, s2: "", s3: "k" }, manualTurn: "x" }),
    );
    const read = readDockFold();
    expect(read.folded).toEqual([]); // s1 has no usable source (autoTurn.s1 is malformed)
    expect(read.manual).toEqual([]); // a manual fold is necessarily folded now
    expect(read.autoTurn).toEqual({ s3: "k" });
    expect(read.manualTurn).toEqual({});
    (globalThis as { window: { localStorage: { setItem(k: string, v: string): void } } }).window.localStorage.setItem(DOCK_FOLD_STORAGE_KEY, "{not json");
    expect(readDockFold()).toEqual(EMPTY);
    (globalThis as { window: { localStorage: { setItem(k: string, v: string): void } } }).window.localStorage.setItem(DOCK_FOLD_STORAGE_KEY, JSON.stringify({ folded: "x", autoTurn: [] }));
    expect(readDockFold()).toEqual(EMPTY);
  });

  it("drops empty turn keys when writing", () => {
    reset();
    writeDockFold(new Set(["s1"]), new Set(), { s1: "", s2: "k2" }, { s1: "", s3: "k3" });
    const read = readDockFold();
    expect(read.folded).toEqual([]); // s1's source was empty: the fold is not kept
    expect(read.autoTurn).toEqual({ s2: "k2" });
    expect(read.manualTurn).toEqual({ s3: "k3" });
  });
});
