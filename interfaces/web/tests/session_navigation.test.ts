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
const byId = (...sessions: Session[]) => new Map(sessions.map(s => [s.session_id, s]));
const ids = (rows: { id: string }[]) => rows.map(row => row.id);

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
    const rows = timelinePositions([], byId(b, c, a), groups, true);
    expect(ids(rows)).toEqual(["c", "a", "b"]);
    const changed = byId(b, { ...a, created_at_ms: noon + step + 10 }, c);
    expect(timelinePositions(rows, changed, groups, false)).toBe(rows);
    expect(ids(timelinePositions(rows, changed, groups, true))).toEqual(["c", "a", "b"]);
  });

  it("inserts and removes promptly without moving existing rows before a refresh", () => {
    const a = session("a", noon);
    const b = session("b", noon - step);
    const rows = timelinePositions([], byId(b, a, session("gone", noon)), [], true);
    const next = byId(session("new", noon + step), a, { ...b, created_at_ms: noon + step * 2 });
    const interim = timelinePositions(rows, next, [], false);
    expect(ids(interim)).toEqual(["new", "a", "b"]);
    expect(ids(timelinePositions(interim, next, [], true))).toEqual(["b", "new", "a"]);
  });

  it("keeps older and undated sessions in order across local midnight", () => {
    const midnight = new Date(2026, 5, 4).getTime();
    const rows = timelinePositions([], byId(
      session("unknown", 0), session("late", midnight - 1), session("midnight", midnight),
      session("today", noon), session("old", new Date(2023, 5, 4).getTime()),
    ), [], true);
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
    const sessions = byId(older, recent);
    const rows = timelinePositions([], sessions, [], true);
    expect(ids(rows)).toEqual(["recent", "older"]);
    older.messages.push({ id: "task", role: "user", text: "Restart", created_at_ms: noon + step });
    expect(ids(timelinePositions(rows, sessions, [], true))).toEqual(["older", "recent"]);
  });
});
