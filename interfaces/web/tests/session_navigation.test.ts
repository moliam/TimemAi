import { describe, expect, it } from "vitest";
import { appendTurnEvent } from "../src/view_model";
import type { Session } from "../src/protocol";
import {
  activityWindow, ACTIVITY_WINDOW_MS as step, sessionActivity, timelinePositions,
} from "../src/session_navigation";

const noon = new Date(2026, 5, 4, 12).getTime();
const groups = [{ id: "g", name: "Team" }];
const session = (id: string, at: number, ordinal = 0, group?: string) => ({
  session_id: id, group_id: group, ordinal, created_at_ms: at, turns: [], messages: [],
} as unknown as Session);
const ids = (rows: ReturnType<typeof timelinePositions>) => rows.map(row => row.session.session_id);

describe("sidebar activity", () => {
  it("uses Host timestamps, not local topic fallbacks, UI notices or working state", () => {
    const s = session("a", 1);
    s.state = "working";
    s.messages = [
      { id: "1", role: "user", text: "", created_at_ms: 2 },
      { id: "2", role: "assistant", text: "", created_at_ms: 99, local_timestamp: true },
    ];
    expect(sessionActivity(s)).toBe(2);
    s.turns_omitted = true;
    s.omitted_turn_activity_at_ms = 3;
    expect(sessionActivity(s)).toBe(3);
    s.turns = [{
      turn_id: "turn", state: "working", created_at_ms: 4,
      user_entries: [{ kind: "supplement", text: "", created_at_ms: 5 }],
      events: [
        { event_id: "1", source: "worker_activity", created_at_ms: 6, payload: {} },
        { event_id: "late", source: "core_topic", created_at_ms: 1, payload: {} },
        { event_id: "2", source: "ui_activity", created_at_ms: 77, payload: {} },
        { event_id: "3", source: "core_topic", created_at_ms: 88, payload: {}, local_timestamp: true },
      ],
    }];
    expect(sessionActivity(s)).toBe(6);
    s.turns[0].interrupted_at_ms = 7;
    expect(sessionActivity(s)).toBe(7);
    s.message_queue = { items: [{ payload: { created_at_ms: 8 } }] } as Session["message_queue"];
    expect(sessionActivity(s)).toBe(8);
  });

  it("keeps live activity for a budget-omitted turn without inventing a row of history", () => {
    const omitted = { ...session("a", 1), turns_omitted: true, omitted_turn_activity_at_ms: 5 };
    const event = { event_id: "e", source: "worker_activity", created_at_ms: 6, payload: {} };
    const live = appendTurnEvent(omitted, "work", event);
    expect(sessionActivity(live)).toBe(6);
    expect(live.turns).toEqual([]);
    expect(appendTurnEvent(live, "work", { ...event, created_at_ms: 3 })).toBe(live);
    expect(appendTurnEvent(live, "work", { ...event, created_at_ms: 9, source: "ui_activity" })).toBe(live);
    expect(appendTurnEvent(live, "work", { ...event, created_at_ms: 9, local_timestamp: true })).toBe(live);
  });

  it("seeds ties by group and ordinal, then retains the last displayed order, not LRU", () => {
    expect(step).toBe(45 * 60_000);
    expect(activityWindow(noon + step - 1)).toBe(noon);
    const a = session("a", noon, 1, "g");
    const b = session("b", noon + step - 1, 2, "g");
    const c = session("c", noon + step, 0);
    const rows = timelinePositions([], [b, c, a], groups);
    expect(ids(rows)).toEqual(["c", "a", "b"]);
    const updated = { ...a, display_name: "Updated", omitted_turn_activity_at_ms: noon + step + 10 };
    const next = timelinePositions(rows, [b, updated, c], groups);
    expect(ids(next)).toEqual(["c", "a", "b"]);
    expect(next[1].session.display_name).toBe("Updated");
  });

  it("moves a session immediately on a new window, even with simultaneous additions and removals", () => {
    const a = session("a", noon);
    const b = session("b", noon - step);
    const rows = timelinePositions([], [b, a, session("gone", noon)], []);
    const active = { ...b, omitted_turn_activity_at_ms: noon + step * 2 };
    const next = timelinePositions(rows, [session("new", noon + step), a, active], []);
    expect(ids(next)).toEqual(["b", "new", "a"]);
  });

  it("uses Host activity, not elapsed wall time, to cross a 45-minute boundary", () => {
    const a = session("a", noon, 1);
    const b = { ...session("b", noon, 2), turns_omitted: true };
    const rows = timelinePositions([], [a, b], []);
    const event = { event_id: "e", source: "worker_activity", created_at_ms: noon + step - 1, payload: {} };
    const within = appendTurnEvent(b, "turn", event);
    const tied = timelinePositions(rows, [within, a], []);
    expect(ids(tied)).toEqual(["a", "b"]);
    expect(tied[1].session.omitted_turn_activity_at_ms).toBe(noon + step - 1);
    const crossed = appendTurnEvent(within, "turn", { ...event, event_id: "e2", created_at_ms: noon + step });
    expect(ids(timelinePositions(tied, [a, crossed], []))).toEqual(["b", "a"]);
  });

  it("keeps older and undated sessions in order across local midnight", () => {
    const midnight = new Date(2026, 5, 4).getTime();
    const rows = timelinePositions([], [
      session("unknown", 0), session("late", midnight - 1), session("midnight", midnight),
      session("today", noon), session("old", new Date(2023, 5, 4).getTime()),
    ], []);
    expect(ids(rows)).toEqual(["today", "midnight", "late", "old", "unknown"]);
  });

  it("looks past repeated runtime restarts to the last conversation activity", () => {
    const restart = (at: number) => ({
      id: `restart-${at}`, role: "system" as const, kind: "runtime_restart", text: "Restart", created_at_ms: at,
    });
    const older = session("older", noon - 5 * step);
    older.messages = [restart(noon), restart(noon + step)];
    expect(sessionActivity(older)).toBe(older.created_at_ms);
    older.messages.unshift({ id: "reply", role: "assistant", text: "Restart", created_at_ms: noon - 3 * step });
    expect(sessionActivity(older)).toBe(noon - 3 * step);
    const recent = session("recent", noon - step);
    const rows = timelinePositions([], [older, recent], []);
    expect(ids(rows)).toEqual(["recent", "older"]);
    const task = { id: "task", role: "user" as const, text: "Restart", created_at_ms: noon + step };
    const active = { ...older, messages: [...older.messages, task] };
    expect(ids(timelinePositions(rows, [active, recent], []))).toEqual(["older", "recent"]);
  });
});
