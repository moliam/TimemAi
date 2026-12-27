import { describe, expect, it } from "vitest";
import { appendTurnEvent } from "../src/view_model";
import type { Session } from "../src/protocol";
import {
  activityWindow, ACTIVITY_WINDOW_MS as step, sessionActivity, timelineBlocks, timelinePositions,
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

describe("timelineBlocks", () => {
  it("moves a team as one block placed at its most active member", () => {
    const a = session("a", noon, 1, "g");
    const b = session("b", noon - 3 * step, 2, "g");
    const lone = session("lone", noon - step);
    const other = session("other", noon - 2 * step, 3, "h");
    const teams = [...groups, { id: "h", name: "H" }];
    const rows = timelinePositions([], [b, lone, other, a], teams);
    expect(ids(rows)).toEqual(["a", "lone", "other", "b"]);
    const blocks = timelineBlocks(rows, teams);
    expect(blocks.map(block => block.kind === "team" ? `team:${block.group.id}` : block.session.session_id))
      .toEqual(["team:g", "lone", "team:h"]);
    expect(blocks[0]).toMatchObject({ kind: "team", group: { id: "g", name: "Team" }, sessions: [{ session_id: "a" }, { session_id: "b" }] });
    expect(blocks[2]).toMatchObject({ kind: "team", sessions: [{ session_id: "other" }] });
  });

  it("heads a team block with the Host's admin, falling back to the lead of a pre-roles team", () => {
    const teams = [...groups, { id: "h", name: "H" }];
    const rows = timelinePositions([], [
      session("newest", noon, 0, "g"), session("other", noon - step, 0, "h"),
      session("lone", noon - 2 * step), session("middle", noon - 3 * step, 1, "g"),
      session("old", noon - 4 * step, 2, "g"),
    ], teams);
    const view = (lead: string | null) => timelineBlocks(rows, [{ ...teams[0], lead_session_id: lead }, teams[1]])
      .map((block) => block.kind === "team" ? [block.group.id, ...block.sessions.map((s) => s.session_id)] : block.session.session_id);
    // Without roles the old lead rule applies unchanged.
    expect(view("old")).toEqual([["g", "old", "newest", "middle"], ["h", "other"], "lone"]);
    // With roles, the admin heads the block whatever the stale lead says.
    const withAdmin = rows.map((row) => row.session.session_id === "middle" ? { ...row, session: { ...row.session, team_role: "admin" } as Session } : row);
    const adminView = timelineBlocks(withAdmin, [{ ...teams[0], lead_session_id: "old" }, teams[1]])
      .map((block) => block.kind === "team" ? [block.group.id, ...block.sessions.map((s) => s.session_id)] : block.session.session_id);
    expect(adminView).toEqual([["g", "middle", "newest", "old"], ["h", "other"], "lone"]);
    expect(view(null)).toEqual([["g", "newest", "middle", "old"], ["h", "other"], "lone"]);
  });

  it("promotes only the current in-team lead without reordering blocks or other members", () => {
    const teams = [...groups, { id: "h", name: "H" }];
    const rows = timelinePositions([], [
      session("newest", noon, 0, "g"), session("other", noon - step, 0, "h"),
      session("lone", noon - 2 * step), session("middle", noon - 3 * step, 1, "g"),
      session("old", noon - 4 * step, 2, "g"),
    ], teams);
    const view = (lead: string | null) => timelineBlocks(rows, [{ ...teams[0], lead_session_id: lead }, teams[1]])
      .map((block) => block.kind === "team" ? [block.group.id, ...block.sessions.map((s) => s.session_id)] : block.session.session_id);
    expect(view("old")).toEqual([["g", "old", "newest", "middle"], ["h", "other"], "lone"]);
    expect(view("middle")).toEqual([["g", "middle", "newest", "old"], ["h", "other"], "lone"]);
    expect(view("other")).toEqual(view(null));
    expect(view(null)).toEqual([["g", "newest", "middle", "old"], ["h", "other"], "lone"]);
  });

  it("lists an empty team at the end so its header actions stay reachable", () => {
    const teams = [{ id: "g-empty", name: "Empty" }, { id: "g-full", name: "Full" }];
    const rows = timelinePositions([], [
      session("s1", noon, 0, "g-full"),
      session("s2", noon - step),
    ], teams);
    const blocks = timelineBlocks(rows, teams);
    expect(blocks.map(block => block.kind === "team" ? `team:${block.group.id}` : block.session.session_id))
      .toEqual(["team:g-full", "s2", "team:g-empty"]);
    expect(blocks.at(-1)).toMatchObject({ kind: "team", group: { id: "g-empty" }, sessions: [] });
  });

  it("keeps sessions whose group no longer exists on their own", () => {
    const orphan = session("orphan", noon, 0, "missing");
    const blocks = timelineBlocks(timelinePositions([], [orphan], groups), groups);
    expect(blocks[0]).toEqual({ kind: "session", session: orphan });
    // The fixture team has no member here, so it trails as an empty block.
    expect(blocks.slice(1)).toMatchObject([{ kind: "team", group: { id: "g" }, sessions: [] }]);
  });

  it("follows the stable flat order: an unrelated rename does not move blocks", () => {
    const a = session("a", noon, 1, "g");
    const b = session("b", noon - step);
    const rows = timelinePositions([], [b, a], groups);
    const before = timelineBlocks(rows, groups);
    const after = timelineBlocks(timelinePositions(rows, [b, { ...a, display_name: "renamed" }], groups), groups);
    expect(after.map(x => x.kind)).toEqual(before.map(x => x.kind));
    expect(after[0]).toMatchObject({ kind: "team", sessions: [{ session_id: "a" }] });
  });
});
