import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Diagram } from "../src/diagram_render";

// A paused worker makes cancellation and the order of late replies controllable.
class PausedWorker {
  static requests: PausedWorker[] = [];
  source = "";
  terminated = false;
  onmessage?: (event: { data: Diagram | null }) => void;
  onerror?: () => void;
  terminate() { this.terminated = true; }
  postMessage({ source }: { source: string }) {
    this.source = source;
    PausedWorker.requests.push(this);
  }
  reply(src: string | null) {
    this.onmessage?.({ data: src === null ? null : { src, width: 200, height: 80 } });
  }
}

let render: typeof import("../src/diagram_render").requestDiagram;
beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  vi.stubGlobal("Worker", PausedWorker);
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("document", { hidden: false });
  PausedWorker.requests = [];
  render = (await import("../src/diagram_render")).requestDiagram;
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("bounded diagram rendering", () => {
  it("shares work, stops on the last unsubscribe and ignores a cancelled worker's late result", () => {
    const a = vi.fn(), b = vi.fn(), current = vi.fn();
    const first = render("A", false, a);
    const second = render("A", false, b);
    const [old] = PausedWorker.requests;
    expect(PausedWorker.requests).toHaveLength(1);
    first();
    expect(old.terminated).toBe(false);
    second();
    expect(old.terminated).toBe(true);
    render("A", false, current);
    old.reply("stale");
    expect(current).not.toHaveBeenCalled();
    PausedWorker.requests[1].reply("live");
    expect(a).not.toHaveBeenCalled();
    expect(b).not.toHaveBeenCalled();
    expect(current).toHaveBeenCalledWith(expect.objectContaining({ src: "live" }));
  });

  it("bounds concurrent and waiting work, rejects overflow, and never starts a withdrawn queued request", async () => {
    const accept = vi.fn();
    const cancel = Array.from({length:18}, (_, i) => render(String(i), true, accept));
    expect(PausedWorker.requests.map(w => w.source)).toEqual(["0", "1"]);
    const overflow = vi.fn();
    render("excess", true, overflow);
    expect(overflow).toHaveBeenCalledWith(null);
    cancel[0]();
    cancel[2]();
    await Promise.resolve();
    expect(PausedWorker.requests.map(w => w.source)).toEqual(["0", "1", "3"]);
    cancel.forEach(stop => stop());
    await Promise.resolve();
    expect(PausedWorker.requests.every(w => w.terminated)).toBe(true);
    expect(accept).not.toHaveBeenCalled();
  });

  it("does not poison later attempts on timeout, but reuses a deterministic parser failure", () => {
    const respond = vi.fn();
    render("bad", true, respond);
    vi.advanceTimersByTime(5001);
    expect(respond).toHaveBeenCalledWith(null);
    expect(PausedWorker.requests[0].terminated).toBe(true);
    render("bad", true, respond);
    PausedWorker.requests[1].reply(null);
    render("bad", true, respond);
    expect(respond).toHaveBeenCalledTimes(3);
    expect(PausedWorker.requests).toHaveLength(2);
  });

  it("evicts by recency and by byte budget, separates themes and never reuses a URL as an approval", () => {
    const respond = vi.fn();
    for (let i = 0; i < 24; i++) {
      render(String(i), false, respond);
      PausedWorker.requests.at(-1)!.reply(String(i));
    }
    render("0", false, respond);
    render("0", true, respond);
    PausedWorker.requests.at(-1)!.reply("dark");
    render("0", false, respond);
    expect(respond).toHaveBeenLastCalledWith(expect.objectContaining({src:"0"}));
    render("1", false, respond);
    expect(PausedWorker.requests).toHaveLength(26);
    PausedWorker.requests.at(-1)!.reply("x".repeat(1_200_000));
    render("2", true, respond);
    PausedWorker.requests.at(-1)!.reply("y".repeat(1_200_000));
    render("1", false, respond);
    expect(PausedWorker.requests).toHaveLength(28);
    render("1", {width:200, height:120}, respond);
    expect(respond).toHaveBeenLastCalledWith(expect.objectContaining({src:expect.stringMatching(/^data:image\/svg\+xml/)}));
  });
});
