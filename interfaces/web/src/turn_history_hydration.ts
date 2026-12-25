import { sessionTurnKey } from "./view_model";

/**
 * Slimmed-turn hydration scheduler.
 *
 * Stream-UI hydration fans `turn_history_page` chains out for every slimmed
 * restored turn at once. Each chain is sequential, but N parallel chains put N
 * commands in flight; with a large restored timeline that alone exceeds the
 * Host's per-connection command queue (capacity 32), which then rejects
 * uncued read commands with `browser_command_queue_full`. The scheduler keeps
 * at most TURN_HISTORY_HYDRATION_CONCURRENCY chains running and queues the
 * rest, so timeline hydration can never crowd out other live commands.
 */
export const TURN_HISTORY_HYDRATION_CONCURRENCY = 4;

/**
 * Retention misses and permanently oversized rows share a bounded cache.
 * Evict only the oldest entry: clearing it all would immediately retry the
 * oversized row that triggered eviction.
 */
export const TURN_HISTORY_MISSING_CACHE_LIMIT = 512;

export type TurnHistoryHydrationRequest = { sessionId: string; turnId: string; key: string };

export type TurnHistoryHydrationQueue = {
  waiting: TurnHistoryHydrationRequest[];
  activeKeys: Set<string>;
  scopedFailures: boolean;
};

export function createTurnHistoryHydrationQueue(scopedFailures = true): TurnHistoryHydrationQueue {
  return { waiting: [], activeKeys: new Set(), scopedFailures };
}

/**
 * Queue one hydration request unless its chain is already in flight, already
 * waiting, already tracked by the caller's pending map, or known to be missing
 * from stored history. `priority` (explicit user expansion) jumps the queue.
 */
export function enqueueTurnHistoryHydration(
  queue: TurnHistoryHydrationQueue,
  guards: { alreadyRequested: (key: string) => boolean; knownMissing: (key: string) => boolean },
  sessionId: string,
  turnId: string,
  priority = false,
): void {
  const key = sessionTurnKey(sessionId, turnId);
  if (guards.alreadyRequested(key) || guards.knownMissing(key)) return;
  if (queue.activeKeys.has(key)) return;
  const index = queue.waiting.findIndex((item) => item.key === key);
  if (index >= 0) {
    if (!priority) return;
    queue.waiting.splice(index, 1);
  }
  if (queue.waiting.length >= TURN_HISTORY_WAIT_LIMIT) {
    if (!priority) return; // Speculative only; keep the preview available.
    queue.waiting.pop();
  }
  const request = { sessionId, turnId, key };
  if (priority) queue.waiting.unshift(request);
  else queue.waiting.push(request);
}

/**
 * Start waiting chains while free slots remain. `start` owns the caller's
 * pending entry; returning false (socket send failed) releases the slot.
 */
export function pumpTurnHistoryHydration(
  queue: TurnHistoryHydrationQueue,
  start: (sessionId: string, turnId: string) => boolean,
): void {
  while (
    queue.waiting.length > 0
    // Legacy host_error has no coordinates: only one page can be outstanding.
    && queue.activeKeys.size < (queue.scopedFailures ? TURN_HISTORY_HYDRATION_CONCURRENCY : 1)
  ) {
    const request = queue.waiting.shift()!;
    if (queue.activeKeys.has(request.key)) continue;
    queue.activeKeys.add(request.key);
    if (!start(request.sessionId, request.turnId)) {
      queue.activeKeys.delete(request.key);
    }
  }
}

/** Release one finished or failed chain and immediately backfill its slot. */
export function finishTurnHistoryHydrationChain(
  queue: TurnHistoryHydrationQueue,
  key: string,
  start: (sessionId: string, turnId: string) => boolean,
): void {
  queue.activeKeys.delete(key);
  pumpTurnHistoryHydration(queue, start);
}

/**
 * Remember a turn that cannot hydrate (retention or a permanent size error).
 */
export function markTurnHistoryMissing(missing: Set<string>, key: string): void {
  missing.add(key);
  if (missing.size > TURN_HISTORY_MISSING_CACHE_LIMIT) {
    const oldest = missing.values().next();
    if (!oldest.done) missing.delete(oldest.value);
  }
}

export const TURN_HISTORY_WAIT_LIMIT = 512;
export const TURN_DETAIL_UNITS = 16 * 1024 * 1024;

// Count UTF-16 wire units once, before parsing, not the entire growing chain.
export function historyPageIssue(offset: number, count: number, next: number | null, units: number) {
  if (next !== null && (!count || next !== offset + count)) return "invalid";
  if (units > TURN_DETAIL_UNITS || offset + count > 16384) return "large";
  return null;
}
