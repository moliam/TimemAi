import { useLayoutEffect, useMemo, useRef } from "react";
import type { Session, SessionGroup } from "./protocol";

export type SessionView = "grouped" | "timeline";
export const ACTIVITY_WINDOW_MS = 45 * 60_000;

// Align to local midnight, including in time zones whose UTC offset is not
// a multiple of 45 minutes.
export function activityWindow(ms: number) {
  const midnight = new Date(ms).setHours(0, 0, 0, 0);
  return midnight + Math.floor((ms - midnight) / ACTIVITY_WINDOW_MS) * ACTIVITY_WINDOW_MS;
}

function timestamp(ms?: number | null) {
  return ms && ms > 0 && ms <= 8.64e15 ? ms : 0;
}

// Read only the Host's activity projections, never view focus, working state,
// local rendering time, or metadata saves. No history hydration for the list.
export function sessionActivity(session: Session) {
  const turn = session.turns.at(-1);
  let latest = Math.max(
    timestamp(session.created_at_ms),
    timestamp(session.omitted_turn_activity_at_ms),
    timestamp(turn?.created_at_ms),
    timestamp(turn?.interrupted_at_ms),
  );
  for (let i = session.messages.length - 1; i >= 0; i--) {
    const message = session.messages[i];
    // The Host appends a system restart marker to every restored session.
    // It separates history, but must not promote idle sessions.
    if (message.local_timestamp || message.role === "system") continue;
    latest = Math.max(latest, timestamp(message.created_at_ms));
    break;
  }
  if (turn) {
    for (const entry of turn.user_entries) {
      latest = Math.max(latest, timestamp(entry.created_at_ms));
    }
    // The last turn is bounded, but replay and paging can change event order.
    for (const event of turn.events) {
      if (event.source === "ui_activity" || event.local_timestamp) continue;
      latest = Math.max(latest, timestamp(event.created_at_ms));
    }
  }
  for (const item of session.message_queue?.items ?? []) {
    latest = Math.max(latest, timestamp(item.payload.created_at_ms));
  }
  return latest;
}

type Position = { session: Session; windowStart: number };

function position(session: Session): Position {
  const ms = sessionActivity(session);
  return { session, windowStart: ms ? activityWindow(ms) : 0 };
}

// 45 minutes is the sort key's resolution, not a refresh timer. Reuse the
// key for unchanged immutable projections; never hide new same-window data.
export function timelinePositions(previous: Position[], sessions: Session[], groups: SessionGroup[]) {
  const remaining = new Map(sessions.map(session => [session.session_id, session]));
  const rows: Position[] = [];
  let needsSort = false;
  for (const row of previous) {
    const session = remaining.get(row.session.session_id);
    if (!session) continue;
    const next = session === row.session ? row : position(session);
    if (next.windowStart !== row.windowStart) needsSort = true;
    rows.push(next);
    remaining.delete(session.session_id);
  }
  // Start ties in the existing group/manual order, not hello transport LRU.
  // Subsequent stable sorts keep the last visible order within each window.
  if (remaining.size) {
    const rank = new Map(groups.map(({ id }, index) => [id, index]));
    const groupRank = (s: Session) => rank.get(s.group_id ?? "") ?? groups.length;
    const additions = [...remaining.values()].sort((a, b) =>
      groupRank(a) - groupRank(b) || a.ordinal - b.ordinal || a.session_id.localeCompare(b.session_id),
    );
    for (const session of additions) rows.push(position(session));
    needsSort = true;
  }
  return needsSort ? rows.sort((a, b) => b.windowStart - a.windowStart) : rows;
}

export function useSessionTimeline(space: string | null, sessions: Session[], groups: SessionGroup[]) {
  const previous = useRef<{ space: string; rows: Position[] } | null>(null);
  const rows = useMemo(() => {
    if (space === null) return [];
    const last = previous.current?.space === space ? previous.current.rows : [];
    return timelinePositions(last, sessions, groups);
  }, [space, sessions, groups]);
  useLayoutEffect(() => {
    previous.current = space === null ? null : { space, rows };
  }, [rows, space]);
  return useMemo(() => rows.map(row => row.session), [rows]);
}
