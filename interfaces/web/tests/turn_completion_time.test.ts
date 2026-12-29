import { describe, expect, it } from "vitest";
import {
  completedClockTitle,
  formatCompletedClock,
} from "../src/turn_completion_time";

// 2026-12-28T00:21:00Z → 08:21 in UTC+8 (Asia/Shanghai), 19:21 in UTC-5
// (America/New_York, EST). Locale and zone are pinned so the calendar does
// not depend on the machine running the test.
const FINISHED_AT_MS = Date.UTC(2026, 11, 28, 0, 21, 0);
const EN_GB = "en-GB";

describe("formatCompletedClock", () => {
  it("renders the Host's end stamp as HH:mm in the given zone", () => {
    expect(formatCompletedClock(FINISHED_AT_MS, "Asia/Shanghai", EN_GB)).toBe("08:21");
    expect(formatCompletedClock(FINISHED_AT_MS, "America/New_York", EN_GB)).toBe("19:21");
  });

  it("pads the hour and keeps the zone boundary", () => {
    expect(
      formatCompletedClock(Date.UTC(2026, 11, 28, 16, 5, 0), "UTC", EN_GB),
    ).toBe("16:05");
    expect(
      formatCompletedClock(Date.UTC(2026, 11, 28, 23, 59, 0), "UTC", EN_GB),
    ).toBe("23:59");
  });

  it("returns empty (no clock segment) when the Host supplied no stamp", () => {
    expect(formatCompletedClock(undefined)).toBe("");
    expect(formatCompletedClock(null)).toBe("");
    expect(formatCompletedClock(Number.NaN)).toBe("");
  });
});

describe("completedClockTitle", () => {
  it("gives the full ISO instant for the fact title", () => {
    expect(completedClockTitle(FINISHED_AT_MS)).toBe("2026-12-28T00:21:00.000Z");
  });

  it("is undefined when the stamp is absent", () => {
    expect(completedClockTitle(undefined)).toBeUndefined();
    expect(completedClockTitle(null)).toBeUndefined();
  });
});
