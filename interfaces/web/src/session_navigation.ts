import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { getLocale, t } from "./i18n";
import type { Session, SessionGroup } from "./protocol";

export type SessionView = "grouped" | "timeline";
export const ACTIVITY_WINDOW_MS = 45 * 60_000;

// Align to local midnight, including in time zones whose UTC offset is not
// a multiple of 45 minutes. A stable tie can never straddle two date labels.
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
    if (message.local_timestamp) continue;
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

type Position = { id: string; windowStart: number };

// Keep only ids and coarse timestamps. Streaming changes to names, unread
// markers, etc. must render immediately without shuffling existing rows.
export function timelinePositions(
  previous: Position[],
  byId: Map<string, Session>,
  groups: SessionGroup[],
  refresh: boolean,
): Position[] {
  if (!refresh && previous.length === byId.size && previous.every(({ id }) => byId.has(id))) {
    return previous;
  }
  const position = (session: Session) => {
    const ms = sessionActivity(session);
    return { id: session.session_id, windowStart: ms ? activityWindow(ms) : 0 };
  };
  const remaining = new Map(byId);
  const rows: Position[] = [];
  for (const row of previous) {
    const session = remaining.get(row.id);
    if (!session) continue;
    rows.push(refresh ? position(session) : row);
    remaining.delete(row.id);
  }
  // Start ties in the existing group/manual order, not hello transport LRU.
  // Subsequent stable sorts keep the last visible order, even on catch-up.
  if (remaining.size) {
    const rank = new Map(groups.map(({ id }, index) => [id, index]));
    const groupRank = (s: Session) => rank.get(s.group_id ?? "") ?? groups.length;
    const additions = [...remaining.values()].sort((a, b) =>
      groupRank(a) - groupRank(b) || a.ordinal - b.ordinal || a.session_id.localeCompare(b.session_id),
    );
    for (const session of additions) rows.push(position(session));
  }
  return rows.sort((a, b) => b.windowStart - a.windowStart);
}

export function timelineHeadings(rows: Position[], now: number) {
  const today = new Date(now);
  const yesterday = new Date(now);
  yesterday.setDate(today.getDate() - 1);
  const headings = new Map<string, string>();
  let previousDay: string | undefined;
  for (const { id, windowStart } of rows) {
    const date = new Date(windowStart);
    const day = windowStart ? date.toDateString() : "";
    if (day === previousDay) continue;
    previousDay = day;
    const label = !day ? t("sessions.noActivityDate")
      : day === today.toDateString() ? t("sessions.today")
      : day === yesterday.toDateString() ? t("sessions.yesterday")
      : date.toLocaleDateString(getLocale(), {
          month: "short", day: "numeric",
          year: date.getFullYear() === today.getFullYear() ? undefined : "numeric",
        });
    headings.set(id, label);
  }
  return headings;
}

export function useSessionTimeline(space: string | null, sessions: Session[], groups: SessionGroup[]) {
  const [windowStart, setWindowStart] = useState(() => activityWindow(Date.now()));
  useEffect(() => {
    if (space === null) return;
    let timer: number;
    const schedule = () => {
      window.clearTimeout(timer);
      if (document.hidden) return;
      const now = Date.now();
      const start = activityWindow(now);
      setWindowStart(start);
      const midnight = new Date(now).setHours(24, 0, 0, 0);
      timer = window.setTimeout(schedule, Math.min(midnight, start + ACTIVITY_WINDOW_MS) - now);
    };
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      document.removeEventListener("visibilitychange", schedule);
      window.clearTimeout(timer);
    };
  }, [space]);

  const previous = useRef<{ space: string; windowStart: number; rows: Position[] } | null>(null);
  const timeline = useMemo(() => {
    if (space === null) return null;
    const last = previous.current?.space === space ? previous.current : null;
    const byId = new Map(sessions.map(session => [session.session_id, session]));
    const rows = timelinePositions(last?.rows ?? [], byId, groups, last?.windowStart !== windowStart);
    return { rows, sessions: rows.map(({ id }) => byId.get(id)!) };
  }, [space, sessions, groups, windowStart]);
  const rows = timeline?.rows;
  useLayoutEffect(() => {
    previous.current = rows && space !== null ? { space, windowStart, rows } : null;
  }, [rows, space, windowStart]);
  const locale = getLocale();
  const headings = useMemo(() => rows ? timelineHeadings(rows, windowStart) : null, [rows, windowStart, locale]);
  return { ordered: timeline?.sessions ?? [], headings };
}
