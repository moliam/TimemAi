import { EventEmitter } from "node:events";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { waitForProcessExit } from "./browser/process-exit.mjs";

afterEach(() => vi.useRealTimers());

function child() {
  return Object.assign(new EventEmitter(), {
    exitCode: null as number | null,
    signalCode: null as NodeJS.Signals | null,
    exit(code: number | null, signal: NodeJS.Signals | null) {
      this.exitCode = code;
      this.signalCode = signal;
      this.emit("exit", code, signal);
    },
  });
}

describe("browser fixture child exit", () => {
  beforeEach(() => vi.useFakeTimers());
  const deadline = 100;

  it.each([[7, null], [null, "SIGTERM"]] as const)(
    "does not hold the test process until deadline after exit (%s, %s)",
    async (code, signal) => {
      const process = child();
      const observedExit = vi.fn();
      process.on("exit", observedExit);
      const waiting = waitForProcessExit(process, deadline);
      process.exit(code, signal);
      await expect(waiting).resolves.toBe(true);
      expect(vi.getTimerCount()).toBe(0);
      await expect(waitForProcessExit(process, deadline)).resolves.toBe(true);
      expect(vi.getTimerCount()).toBe(0);
      expect(observedExit).toHaveBeenCalledWith(code, signal);
    },
  );

  it("reports a stuck child at the deadline so the caller can force-kill and wait again", async () => {
    const process = child();
    const waiting = vi.fn();
    const attempt = waitForProcessExit(process, deadline).then(waiting);
    await vi.advanceTimersByTimeAsync(deadline - 1);
    expect(waiting).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await attempt;
    expect(waiting).toHaveBeenCalledWith(false);

    // A fixture can now escalate; the live registered callers own that policy.
    const retry = waitForProcessExit(process, deadline);
    process.exit(null, "SIGKILL");
    await expect(retry).resolves.toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  });
});
