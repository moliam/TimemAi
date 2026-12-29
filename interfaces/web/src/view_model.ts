import { isArtifactId } from "./artifact_reference";
import { parseModelError } from "./model_error";
import { builtInToolBanner, fileEditsPresentation, mailboxPresentation, memorySearchPresentation, memoPresentation, readFilePresentation, runBashEditPresentation, selfToolPresentation, timerPresentation, waitEventPresentation } from "./tool_presentation";
import type { MarkdownOutlineItem } from "./markdown_outline";
import {
  Activity,
  ChatHistoryRecord,
  ChatMessage,
  Choice,
  ClientCommand,
  clientId,
  CoreTopicEvent,
  Decision,
  Session,
  TurnCompletion,
  VersionedTurnProjection,
  WebTurn,
  WebTurnEvent,
  UsageStats,
} from "./protocol";
import {
  humanizeToolStatus,
  TOOL_STATUS_BACKGROUND_RUNNING,
} from "./tool_status";
import { extractMarkdownOutline, markdownHeadingId, markdownHeadingText, MAX_OUTLINE_HEADINGS } from "./markdown_outline";
import { t } from "./i18n";

export const MAX_RENDERED_MESSAGES = 1000;
// The host delivers restored history in 200-turn pages.  Keep several pages in
// the browser so scrolling upward actually reveals the page just requested,
// while the thread component still renders only its visible window.
export const MAX_CLIENT_TURNS = 1200;

const USAGE_FIELDS = [
  "llm_calls",
  "repair_calls",
  "tool_calls",
  "mem_reads",
  "mem_writes",
  "prompt_tokens",
  "completion_tokens",
  "reasoning_tokens",
  "total_tokens",
  "cached_tokens",
  "cache_created_tokens",
  "shrunk_tokens",
] as const;

function sortMessagesStable<T extends { created_at_ms: number }>(
  messages: T[],
): T[] {
  if (messages.length < 2) return messages;
  return messages
    .map((message, index) => ({ message, index }))
    .sort(
      (left, right) =>
        left.message.created_at_ms - right.message.created_at_ms ||
        left.index - right.index,
    )
    .map((entry) => entry.message);
}

export function trimMessages<T>(messages: T[]) {
  return messages.length > MAX_RENDERED_MESSAGES
    ? messages.slice(-MAX_RENDERED_MESSAGES)
    : messages;
}

export function normalizeCopiedUserMessageText(text: string): string {
  return text.replace(/(?:\r?\n)+$/, "");
}

export function applyTurnProjection(
  session: Session,
  incoming: VersionedTurnProjection,
): Session {
  const currentRevision = session.turn_projection?.revision ?? 0;
  if (incoming.revision <= currentRevision) return session;
  return { ...session, turn_projection: incoming };
}

export function applySessionRuntimeProfile(
  session: Session,
  runtimeProfile: NonNullable<Session["runtime_profile"]>,
): Session {
  return {
    ...session,
    runtime_profile: runtimeProfile,
    max_llm_input_tokens: runtimeProfile.max_llm_input_tokens,
  };
}

export function trimTurns<T>(turns: T[]) {
  return turns.length > MAX_CLIENT_TURNS
    ? turns.slice(-MAX_CLIENT_TURNS)
    : turns;
}

export type TurnTimelinePlacement = {
  createdAtMs: number;
  resumedAfterRestart: boolean;
};

/**
 * Stream UI with stream retention (not folded/archived) renders a completed
 * turn's inline stream process directly, so slimmed restored events (the
 * `…[truncated]` preview skeleton) must be hydrated with full detail via
 * turn_history_page. Classic folded mode keeps previews until the user
 * expands, and hidden timeline panes wait until they become active.
 */
/// Restored turns above this pre-trim event count keep their bounded preview
/// instead of auto-hydrating: a genuinely long turn (thousands of steps) must
/// not stall the UI by pulling and rendering tens of megabytes on open.
export const MAX_AUTO_HYDRATE_EVENTS = 2000;

/// Client-side retention window for one turn's live event list. The complete
/// history stays on the Host; keeping only the tail bounds the per-event array
/// copy and derived projections, so a long-running Turn cannot slow down
/// quadratically as its event list grows.
export const MAX_CLIENT_TURN_EVENTS = 2000;

// Keep the Core results needed by diagram references inside the same event
// budget. This is retention, not validation: the viewer still checks the
// source and the turn-local reference. Normal live appends inspect one row.
export function boundedTurnEvents(events: WebTurnEvent[]): WebTurnEvent[] {
  let excess = events.length - MAX_CLIENT_TURN_EVENTS;
  if (excess <= 0) return events;
  const retained: WebTurnEvent[] = [];
  let index = 0;
  while (excess > 0) {
    const event = events[index++];
    const topic = event.payload as unknown as CoreTopicEvent;
    const name = topic.topic?.name;
    const image = name === "core.diagram.published" || (name === "core.diagram.result" && topic.payload?.status === "confirmed");
    if (event.source === "core_topic" && image && retained.length < 12) {
      retained.push(event);
    } else {
      excess--;
    }
  }
  return retained.length ? retained.concat(events.slice(index)) : events.slice(index);
}

export function turnNeedsFullEventFetch(
  turn: WebTurn,
  options: { streamUiMode: boolean; streamArchive: boolean; timelineActive: boolean },
): boolean {
  if (!options.streamUiMode || options.streamArchive) return false;
  if (!options.timelineActive) return false;
  if (turn.state === "working") return false;
  if ((turn.history_event_count ?? 0) > MAX_AUTO_HYDRATE_EVENTS) return false;
  return turn.events_slimmed === true;
}

/**
 * Slimmed-turn hydration priority: newest turn first. The landing view shows
 * the newest turn of the active timeline, and its reading outline depends on
 * hydrated free-talk detail; an oldest-first request order makes the most
 * visible directory wait behind every older turn's chained pages.
 */
export function turnHistoryHydrationOrder(
  turns: readonly WebTurn[],
  options: { streamUiMode: boolean; streamArchive: boolean; timelineActive: boolean },
): WebTurn[] {
  const ordered: WebTurn[] = [];
  for (let index = turns.length - 1; index >= 0; index -= 1) {
    const turn = turns[index]!;
    if (turnNeedsFullEventFetch(turn, options)) ordered.push(turn);
  }
  return ordered;
}

/**
 * Auto-hydration budget: only the newest visible turn streams its full process
 * on open. Older restored turns stay in their compact Thought/Action frame and
 * hydrate on demand when the reader expands them, so opening a long session
 * never chains full-history pages (and full DOM) for every historical turn.
 */
export function turnsToAutoHydrate(
  turns: readonly WebTurn[],
  options: { streamUiMode: boolean; streamArchive: boolean; timelineActive: boolean },
): WebTurn[] {
  const newest = turns[turns.length - 1];
  return newest ? turnHistoryHydrationOrder([newest], options) : [];
}

/**
 * Restored history defaults to the compact process frame. The newest turn
 * keeps its inline stream (the landing view), live turns always expand, and a
 * restored turn the user explicitly expanded stays expanded in TurnInteraction
 * state. `history_event_count` is only populated for restored turns.
 */
export function turnDefaultsToArchived(
  turn: WebTurn,
  isNewestTurn: boolean,
): boolean {
  if (isNewestTurn) return false;
  if (turn.state === "working") return false;
  return (turn.history_event_count ?? 0) > 0;
}

/**
 * Stream retention process chapters for the reading outline: only retained
 * free_talk blocks that carry a model-written markdown heading produce an
 * entry (titled and leveled by that heading); plain narrative blocks produce
 * none. Anchors are assigned positionally by the caller (the free_talk block
 * order in the retained stream presentation).
 */
export type StreamProcessOutlineSection = MarkdownOutlineItem & {
  /** Index among non-empty free_talk blocks; matches data-stream-chapter. */
  sourceIndex: number;
};

export function streamProcessOutlineSections(texts: readonly string[]): StreamProcessOutlineSection[] {
  const sections: StreamProcessOutlineSection[] = [];
  const occurrences = new Map<string, number>();
  let sourceIndex = -1;
  let lastTitle = "";
  for (const text of texts) {
    if (sections.length >= MAX_OUTLINE_HEADINGS) break;
    const trimmed = (text ?? "").trim();
    if (!trimmed) continue;
    sourceIndex += 1;
    // Chapters come only from model-written markdown headings. Plain narrative
    // blocks create none: one chapter per model turn would flood the outline.
    const heading = extractMarkdownOutline(trimmed)[0];
    if (!heading) continue;
    const title = markdownHeadingText(heading.title);
    // Consecutive same-title entries are snapshots of one growing thought;
    // anchor the chapter at the run start instead of stacking duplicates.
    if (!title || title === lastTitle) continue;
    lastTitle = title;
    sections.push({ id: markdownHeadingId(title, occurrences), level: heading.level, title, sourceIndex });
  }
  return sections;
}

/**
 * FNV-1a content-weight signature over the rendered timeline. `events.length`
 * alone cannot see restored-turn hydration (events_slimmed -> full events
 * keeps the count stable while the DOM grows), which would otherwise strand
 * the bottom follower mid-history after a restart.
 */
export function timelineEventsSignature(turns: readonly WebTurn[]): string {
  let hash = 0x811c9dc5;
  const mix = (text: string) => {
    for (let index = 0; index < text.length; index += 1) {
      hash = Math.imul(hash ^ text.charCodeAt(index), 0x01000193) >>> 0;
    }
  };
  for (const turn of turns) {
    mix(
      `${turn.turn_id}\u0000${turn.events.length}\u0000${turn.events_slimmed ? 1 : 0}\u0000` +
        `${turn.final_answer?.length ?? 0}\u0000${turn.user_entries.length}\u0000` +
        `${turn.completion ? 1 : 0}\u0000${turn.preview?.revision ?? 0}\u0000`,
    );
  }
  return hash.toString(16);
}

/**
 * Structural timeline shape that can move portaled outlines: completed
 * turns' hydration flag and event volume. Live streaming (preview revisions,
 * working-turn events) only grows the newest turn and never moves content
 * above it, so it stays out of the key; a restored-turn hydration commit or
 * a history prepend changes the key and must invalidate every outline's
 * measured geometry, because nothing inside those outline owners resizes.
 */
export function timelineOutlineShapeKey(turns: readonly WebTurn[]): string {
  let key = "";
  for (const turn of turns) {
    if (turn.state === "working") continue;
    key += `${turn.turn_id}:${turn.events_slimmed ? 1 : 0}:${turn.events.length};`;
  }
  return key;
}

export function turnShouldRenderInTimeline(turn: WebTurn): boolean {
  if (turn.state !== "pending") return true;
  return (
    // A Host-accepted user task is already an independent visible Turn even
    // while Core dispatch remains behind a private terminal barrier.
    turn.user_entries.some(
      (entry) => entry.kind === "task" && !!entry.text.trim(),
    ) ||
    // The idle manual-compaction resume turn has empty user text; it must
    // stay visible so the "compacting" notice keeps a timeline anchor.
    turn.user_entries.some((entry) => entry.kind === "resume_directly") ||
    turn.events.length > 0 ||
    turn.user_entries.some((entry) => entry.kind === "approval") ||
    !!turn.final_answer ||
    !!turn.completion
  );
}

export function turnTimelinePlacement(
  turn: WebTurn,
  restartMarkers: ChatMessage[],
): TurnTimelinePlacement {
  let resumedAtMs: number | undefined;
  for (const marker of restartMarkers) {
    if (marker.created_at_ms <= turn.created_at_ms) continue;
    const hasActivityAfterRestart =
      turn.state === "working" ||
      turn.user_entries.some(
        (entry) => entry.created_at_ms >= marker.created_at_ms,
      ) ||
      turn.events.some((event) => event.created_at_ms >= marker.created_at_ms);
    if (
      hasActivityAfterRestart &&
      (resumedAtMs === undefined || marker.created_at_ms > resumedAtMs)
    ) {
      resumedAtMs = marker.created_at_ms;
    }
  }
  return resumedAtMs === undefined
    ? { createdAtMs: turn.created_at_ms, resumedAfterRestart: false }
    : { createdAtMs: resumedAtMs, resumedAfterRestart: true };
}

export type TurnTimelineOrderItem = {
  type: "turn" | "restart";
  createdAtMs: number;
  resumedAfterRestart: boolean;
  id: string;
};

export function compareTurnTimelineItems(
  left: TurnTimelineOrderItem,
  right: TurnTimelineOrderItem,
): number {
  const timeOrder = left.createdAtMs - right.createdAtMs;
  if (timeOrder !== 0) return timeOrder;
  if (left.type !== right.type) {
    const turn = left.type === "turn" ? left : right;
    if (turn.resumedAfterRestart) return left.type === "restart" ? -1 : 1;
    return left.type === "turn" ? -1 : 1;
  }
  return left.id.localeCompare(right.id);
}

export type TurnStreamOrderItem = {
  timelineSeq?: number;
  createdAt: number;
  fallbackIndex: number;
};

/**
 * New live Turn entries carry an authoritative sequence. Legacy restored
 * entries do not; keep those in their stable timestamp order and place the
 * sequenced live suffix after them during migration.
 */
export function compareTurnStreamItems(
  left: TurnStreamOrderItem,
  right: TurnStreamOrderItem,
): number {
  const leftSequenced = left.timelineSeq !== undefined;
  const rightSequenced = right.timelineSeq !== undefined;
  if (leftSequenced && rightSequenced) {
    return left.timelineSeq! - right.timelineSeq! || left.fallbackIndex - right.fallbackIndex;
  }
  if (leftSequenced !== rightSequenced) return leftSequenced ? 1 : -1;
  return left.createdAt - right.createdAt || left.fallbackIndex - right.fallbackIndex;
}

export function visibleRuntimeRestartMarkers(
  turns: WebTurn[],
  markers: ChatMessage[],
): ChatMessage[] {
  const timeline = [
    ...turns.map((turn) => ({
      type: "turn" as const,
      createdAtMs: turn.created_at_ms,
      id: turn.turn_id,
    })),
    ...markers.map((marker) => ({
      type: "restart" as const,
      createdAtMs: marker.created_at_ms,
      id: marker.id,
      marker,
    })),
  ].sort(
    (left, right) =>
      left.createdAtMs - right.createdAtMs ||
      (left.type === right.type
        ? left.id.localeCompare(right.id)
        : left.type === "turn"
          ? -1
          : 1),
  );

  const visible: ChatMessage[] = [];
  let workSinceLastRestart = true;
  for (const item of timeline) {
    if (item.type === "turn") {
      workSinceLastRestart = true;
      continue;
    }
    if (!workSinceLastRestart && visible.length > 0) {
      visible[visible.length - 1] = item.marker;
    } else {
      visible.push(item.marker);
    }
    workSinceLastRestart = false;
  }
  return visible;
}

export function tailPath(path: string, maxChars = 28) {
  if (path.length <= maxChars) return path;
  return `…${path.slice(-(Math.max(2, maxChars) - 1))}`;
}

export type SuggestedWorkspace = {
  path: string;
  /** Number of sessions whose `current_dir` is this path. */
  inUse: number;
  /** True when at least one session on this path is currently working. */
  working: boolean;
  /** True when this is the directory of the session the user is looking at. */
  current: boolean;
};

type WorkspaceSession = Pick<Session,
  "session_id" | "current_dir" | "state" | "active_turn_id" | "workers"
>;

function workspaceBusy(session: WorkspaceSession) {
  return session.state === "working" || !!session.active_turn_id ||
    session.workers.some((worker) => worker.state === "working");
}

// A preview replaces its Session and turns array without changing the picker.
// Compare only the ordered inputs used below, not histories or worker details.
export function sameWorkspaceSessions(
  previous: readonly WorkspaceSession[],
  next: readonly WorkspaceSession[],
): boolean {
  return previous === next || (previous.length === next.length && previous.every((a, index) => {
    const b = next[index];
    return a === b || (
      a.session_id === b.session_id && a.current_dir === b.current_dir &&
      workspaceBusy(a) === workspaceBusy(b)
    );
  }));
}

/**
 * Directories a new session is likely to be created in: the cwd of every
 * session already in this Timem instance comes first, because users usually
 * continue in a directory they are already working in; configured workspace
 * dirs follow. Sessions on the same cwd are merged so each path appears once.
 */
export function suggestSessionWorkspaces(
  sessions: readonly WorkspaceSession[],
  knownDirs: string[],
  activeSessionId: string | null,
): SuggestedWorkspace[] {
  const byPath = new Map<string, SuggestedWorkspace>();
  const order = new Map<string, number>();
  const ensure = (path: string): SuggestedWorkspace => {
    let entry = byPath.get(path);
    if (!entry) {
      entry = { path, inUse: 0, working: false, current: false };
      byPath.set(path, entry);
      order.set(path, order.size);
    }
    return entry;
  };
  for (const session of sessions) {
    // The path is kept exactly as the Host projects it: two directories
    // that differ only in a trailing space are two directories, never merged.
    const dir = session.current_dir;
    if (!dir || dir.trim() === "") continue;
    const entry = ensure(dir);
    entry.inUse += 1;
    entry.working ||= workspaceBusy(session);
    entry.current ||= session.session_id === activeSessionId;
  }
  for (const dir of knownDirs) ensure(dir);
  return [...byPath.values()].sort((a, b) => {
    if (a.current !== b.current) return a.current ? -1 : 1;
    if (a.working !== b.working) return a.working ? -1 : 1;
    if (a.inUse !== b.inUse) return b.inUse - a.inUse;
    return (order.get(a.path) ?? 0) - (order.get(b.path) ?? 0);
  });
}

export function runtimeConnectionLabelKey(
  connected: boolean,
  snapshotReady: boolean,
  runtimeEverConnected: boolean,
  reconnectAttempt = 0,
) {
  if (!connected && runtimeEverConnected) {
    return reconnectAttempt >= 3
      ? "runtime.statusUnavailable"
      : "runtime.statusReconnecting";
  }
  if (!connected) return "runtime.statusConnecting";
  return snapshotReady ? "runtime.statusConnected" : "runtime.statusSyncing";
}

/** Which fact locks a control while the runtime is not usable. A stable key,
 * not copy: the interface renders it in the user's language. */
export type SessionInteractionLock =
  | "mem_switch"
  | "reconnecting"
  | "unavailable"
  | "loading";

export function sessionInteractionLockReason(
  pendingMemSwitch: boolean,
  connected: boolean,
  runtimeEverConnected: boolean,
  reconnectAttempt = 0,
): SessionInteractionLock {
  if (pendingMemSwitch) return "mem_switch";
  if (!connected && runtimeEverConnected) {
    return reconnectAttempt >= 3 ? "unavailable" : "reconnecting";
  }
  return "loading";
}

export type ComposerSendDecision =
  | {
      kind: "skip";
      reason:
        | "no_session"
        | "empty_text"
        | "cancelling"
        | "mem_switching"
        | "direct_resume_requires_idle"
        | "direct_resume_requires_empty_text"
        | "direct_resume_attachments_not_supported"
        | "direct_resume_supplement_not_supported";
    }
  | {
      kind: "send";
      command: Extract<
        ClientCommand,
        { type: "turn_submit" | "turn_supplement" }
      >;
      text: string;
      clearDraftOnSuccess: true;
    };

export type SessionRenameDecision =
  | {
      kind: "skip";
      reason: "no_session" | "empty_name" | "already_pending" | "mem_switching";
    }
  | {
      kind: "send";
      command: Extract<ClientCommand, { type: "session_rename" }>;
    };

export type SessionCreateDecision =
  | { kind: "skip"; reason: "empty_workspace" | "creating" | "mem_switching" }
  | {
      kind: "send";
      command: Extract<ClientCommand, { type: "session_create" }>;
      displayName: string;
      workspaceDir: string;
    };

export type DraftSubmissionLock = { current: boolean };
export type SessionDraftSubmissionLocks = { current: Set<string> };
export type SessionDrafts = Record<string, string>;

export function reserveDraftSubmission(
  lock: DraftSubmissionLock,
  draft: string,
): string | null {
  if (lock.current) return null;
  const text = draft.trim();
  if (!text) return null;
  lock.current = true;
  return text;
}

export function finishDraftSubmission(
  lock: DraftSubmissionLock,
  draft: string,
  submittedText: string | null,
  sent: boolean,
): string {
  lock.current = false;
  if (!sent || submittedText === null) return draft;
  return draft.trim() === submittedText ? "" : draft;
}

export function draftForSession(
  drafts: SessionDrafts,
  sessionId: string | undefined,
): string {
  return sessionId ? (drafts[sessionId] ?? "") : "";
}

export function setSessionDraft(
  drafts: SessionDrafts,
  sessionId: string | undefined,
  value: string,
): SessionDrafts {
  if (!sessionId) return drafts;
  if (!value) {
    const { [sessionId]: _removed, ...remaining } = drafts;
    return remaining;
  }
  return { ...drafts, [sessionId]: value };
}

export function reserveSessionDraftSubmission(
  locks: SessionDraftSubmissionLocks,
  sessionId: string | undefined,
  drafts: SessionDrafts,
): { sessionId: string; text: string } | null {
  if (!sessionId || locks.current.has(sessionId)) return null;
  const text = draftForSession(drafts, sessionId).trim();
  if (!text) return null;
  locks.current.add(sessionId);
  return { sessionId, text };
}

export function finishSessionDraftSubmission(
  locks: SessionDraftSubmissionLocks,
  drafts: SessionDrafts,
  sessionId: string,
  submittedText: string,
  sent: boolean,
): SessionDrafts {
  locks.current.delete(sessionId);
  const current = draftForSession(drafts, sessionId);
  if (!sent) return drafts;
  return current.trim() === submittedText
    ? setSessionDraft(drafts, sessionId, "")
    : drafts;
}

export function releaseSessionDraftSubmission(
  locks: SessionDraftSubmissionLocks,
  sessionId: string,
): boolean {
  return locks.current.delete(sessionId);
}

/**
 * Prunes session drafts, but drafts restored from browser-local storage
 * survive progressive session restore: the Host fills the session list
 * newest-first in the background, so a missing id is not proof the session
 * is gone. A restored draft is pruned only after its session was live once
 * and then disappeared; drafts typed in this visit keep the immediate prune.
 */
export function pruneSessionDrafts(
  drafts: SessionDrafts,
  liveSessionIds: Iterable<string>,
  restoredDraftSessionIds: ReadonlySet<string> | null = null,
  everLiveSessionIds: ReadonlySet<string> = new Set(),
): SessionDrafts {
  const live = new Set(liveSessionIds);
  let changed = false;
  const next: SessionDrafts = {};
  for (const [sessionId, draft] of Object.entries(drafts)) {
    const keep =
      live.has(sessionId) ||
      (restoredDraftSessionIds?.has(sessionId) === true &&
        !everLiveSessionIds.has(sessionId));
    if (keep) {
      next[sessionId] = draft;
    } else {
      changed = true;
    }
  }
  return changed ? next : drafts;
}

export function pruneSessionSubmissionLocks(
  locks: SessionDraftSubmissionLocks,
  liveSessionIds: Iterable<string>,
): boolean {
  const live = new Set(liveSessionIds);
  let changed = false;
  for (const sessionId of Array.from(locks.current)) {
    if (!live.has(sessionId)) {
      locks.current.delete(sessionId);
      changed = true;
    }
  }
  return changed;
}

export function resolveActiveSessionId(
  currentSessionId: string,
  sessions: Pick<Session, "session_id">[],
): string {
  if (
    currentSessionId &&
    sessions.some((session) => session.session_id === currentSessionId)
  ) {
    return currentSessionId;
  }
  return sessions[0]?.session_id ?? "";
}


export type TurnInteractionPhase =
  | { kind: "idle" }
  | { kind: "submit_persisted"; commandId: string }
  | { kind: "host_pending"; turnId: string; commandId?: string }
  | { kind: "working"; turnId?: string; commandId?: string }
  | { kind: "cancelling"; turnId?: string; commandId?: string };

export function turnCommandId(
  session: Session,
  turnId: string | null | undefined,
) {
  if (!turnId) return undefined;
  const turn = session.turns.find((candidate) => candidate.turn_id === turnId);
  return turn?.user_entries.find((entry) => entry.kind === "task")?.command_id;
}

export function sessionCancellationApplies(
  session: Session | undefined,
): boolean {
  const cancellingTurnId = session?.cancelling_turn_id;
  if (!cancellingTurnId) return false;
  const cancellingTurn = session.turns.find(
    (turn) => turn.turn_id === cancellingTurnId,
  );
  // A terminal Turn projection is authoritative for composer admission. Host
  // fields such as cancelling_turn_id may be cleared by a later projection,
  // but must not keep the browser in the Stop state after the chat is terminal.
  return (
    !cancellingTurn ||
    (cancellingTurn.state !== "finished" && !cancellingTurn.completion)
  );
}

export function shouldRenderTurnWorkFrame(
  turnState: WebTurn["state"],
  isCancelling: boolean,
  hasVisibleProcess: boolean,
): boolean {
  return (turnState === "working" && !isCancelling) || hasVisibleProcess;
}

export function turnElapsedMs(
  createdAtMs: number,
  nowMs: number,
  endedAtMs?: number | null,
): number {
  return Math.max(0, (endedAtMs ?? nowMs) - createdAtMs);
}

export type TurnWorkPhase = "model" | "local";

export type TurnWorkPhaseBoundary = {
  id: string;
  startedAtMs?: number;
};

/**
 * Return only the latest authoritative boundary for the current work segment.
 * A model request starts the current model wait; a model response starts the
 * current local-work segment. Before the first request, local work starts with
 * the Turn itself. We compare timestamps explicitly rather than trusting event
 * array order, so restored or paged history yields the same current boundary.
 */
export function turnWorkPhaseBoundary(
  turn: WebTurn,
  phase: TurnWorkPhase,
): TurnWorkPhaseBoundary {
  const laterEvent = (
    candidate: WebTurn["events"][number],
    current: WebTurn["events"][number] | undefined,
  ) => {
    if (!current) return true;
    if (candidate.created_at_ms !== current.created_at_ms)
      return candidate.created_at_ms > current.created_at_ms;
    if (candidate.timeline_seq !== undefined && current.timeline_seq !== undefined)
      return candidate.timeline_seq > current.timeline_seq;
    return false;
  };
  let latestRequest: WebTurn["events"][number] | undefined;
  let latestResponse: WebTurn["events"][number] | undefined;
  for (const event of turn.events) {
    if (event.source !== "worker_activity" || !Number.isFinite(event.created_at_ms))
      continue;
    if (event.payload.kind === "model_request" && laterEvent(event, latestRequest))
      latestRequest = event;
    if (event.payload.kind === "model_response" && laterEvent(event, latestResponse))
      latestResponse = event;
  }
  if (phase === "model") {
    return latestRequest
      ? { id: latestRequest.event_id, startedAtMs: latestRequest.created_at_ms }
      : { id: "pending:model" };
  }
  if (!latestRequest) {
    return { id: `turn:${turn.turn_id}`, startedAtMs: turn.created_at_ms };
  }
  if (latestResponse && laterEvent(latestResponse, latestRequest)) {
    return { id: latestResponse.event_id, startedAtMs: latestResponse.created_at_ms };
  }
  return { id: "pending:local" };
}

export function turnInteractionPhase(
  session: Session | undefined,
  localSubmitCommandId: string | undefined,
  isCancelling: boolean,
): TurnInteractionPhase {
  const pendingTurnId = session?.pending_turn_id ?? undefined;
  const activeTurnId = session?.active_turn_id ?? undefined;
  const turnId = pendingTurnId ?? activeTurnId;
  const commandId = session ? turnCommandId(session, turnId) : undefined;
  if (isCancelling || sessionCancellationApplies(session))
    return {
      kind: "cancelling",
      turnId,
      commandId: commandId ?? localSubmitCommandId,
    };
  const projectedTurn = session?.turns.find((turn) => turn.turn_id === turnId);
  if (projectedTurn?.state === "finished" || projectedTurn?.completion)
    return { kind: "idle" };
  if (pendingTurnId)
    return { kind: "host_pending", turnId: pendingTurnId, commandId };
  if (activeTurnId || session?.state === "working") {
    return { kind: "working", turnId: activeTurnId, commandId };
  }
  if (localSubmitCommandId) {
    const alreadyRecorded = session?.turns.some((turn) =>
      turn.user_entries.some(
        (entry) => entry.command_id === localSubmitCommandId,
      ),
    );
    const acceptedForFutureTurn = session?.message_queue?.items.some(
      (item) => item.command_id === localSubmitCommandId,
    );
    // Once Host projects the command in its Session-owned future-message FIFO,
    // it is accepted queued input, not an active/pending Turn that can be
    // stopped. The queue panel renders it and Host decides when it may start.
    if (!alreadyRecorded && !acceptedForFutureTurn)
      return { kind: "submit_persisted", commandId: localSubmitCommandId };
  }
  return { kind: "idle" };
}

export function composerPrimaryAction(
  phase: TurnInteractionPhase,
  text: string,
): "send" | "stop" {
  if (phase.kind === "cancelling") return "send";
  return phase.kind !== "idle" && !text.trim() ? "stop" : "send";
}

export function composerSendDecision(
  session: Pick<Session, "session_id" | "state"> | undefined,
  text: string,
  isCancelling: boolean,
  isMemSwitching = false,
  attachmentIds?: readonly string[],
  forceSupplement = false,
  forceNewTurn = false,
  resumeDirectly = false,
): ComposerSendDecision {
  if (!session) return { kind: "skip", reason: "no_session" };
  const trimmed = text.trim();
  if (resumeDirectly) {
    if (session.state === "working")
      return { kind: "skip", reason: "direct_resume_requires_idle" };
    if (trimmed)
      return { kind: "skip", reason: "direct_resume_requires_empty_text" };
    if (attachmentIds?.length)
      return {
        kind: "skip",
        reason: "direct_resume_attachments_not_supported",
      };
    if (forceSupplement && !forceNewTurn)
      return {
        kind: "skip",
        reason: "direct_resume_supplement_not_supported",
      };
  } else if (!trimmed) {
    return { kind: "skip", reason: "empty_text" };
  }
  if (isMemSwitching) return { kind: "skip", reason: "mem_switching" };
  return {
    kind: "send",
    text: trimmed,
    clearDraftOnSuccess: true,
    command:
      forceSupplement && !forceNewTurn
        ? {
            type: "turn_supplement",
            session_id: session.session_id,
            text: trimmed,
            ...(attachmentIds === undefined
              ? {}
              : { attachment_ids: [...attachmentIds] }),
          }
        : {
            type: "turn_submit",
            session_id: session.session_id,
            text: trimmed,
            ...(resumeDirectly
              ? { input_kind: "resume_directly" as const }
              : {}),
            ...(attachmentIds === undefined
              ? {}
              : { attachment_ids: [...attachmentIds] }),
          },
  };
}

export function manualToolGenCommand(
  sessionId: string,
  sourceTurnId: string,
  optionalGuidance: string,
): ClientCommand {
  return {
    type: "turn_submit",
    session_id: sessionId,
    input_kind: "toolgen",
    source_turn_id: sourceTurnId,
    text: optionalGuidance.trim(),
  };
}

export function sessionRenameDecision(
  sessionId: string | undefined,
  draftName: string,
  pendingSessionIds: ReadonlySet<string>,
  isMemSwitching = false,
): SessionRenameDecision {
  if (!sessionId) return { kind: "skip", reason: "no_session" };
  if (isMemSwitching) return { kind: "skip", reason: "mem_switching" };
  const displayName = draftName.trim();
  if (!displayName) return { kind: "skip", reason: "empty_name" };
  if (pendingSessionIds.has(sessionId))
    return { kind: "skip", reason: "already_pending" };
  return {
    kind: "send",
    command: {
      type: "session_rename",
      session_id: sessionId,
      display_name: displayName,
    },
  };
}

// An Agent is always created outside every team: team members are added by
// the team's roster dialog and the Host names them, so the command carries
// no team and the Host refuses one (`session_group_join_disabled`).
export function sessionCreateDecision(
  displayNameDraft: string,
  workspaceDirDraft: string,
  endpointId: string,
  creating: boolean,
  isMemSwitching = false,
): SessionCreateDecision {
  if (isMemSwitching) return { kind: "skip", reason: "mem_switching" };
  if (creating) return { kind: "skip", reason: "creating" };
  const workspaceDir = workspaceDirDraft.trim();
  if (!workspaceDir) return { kind: "skip", reason: "empty_workspace" };
  const displayName = displayNameDraft.trim();
  return {
    kind: "send",
    displayName,
    workspaceDir,
    command: {
      type: "session_create",
      ...(displayName ? { display_name: displayName } : {}),
      workspace_dir: workspaceDir,
      ...(endpointId ? { model_endpoint_id: endpointId } : {}),
    },
  };
}

function actionLifecycleKey(event: WebTurnEvent) {
  if (event.source !== "core_topic") return undefined;
  const topicEvent = event.payload as unknown as CoreTopicEvent;
  if (topicEvent.topic?.name !== "core.action") return undefined;
  const action =
    typeof topicEvent.payload.action === "string"
      ? topicEvent.payload.action
      : "";
  if (!action) return undefined;
  const actionId =
    typeof topicEvent.payload.action_id === "string"
      ? topicEvent.payload.action_id
      : typeof topicEvent.topic.attributes?.action_id === "string"
        ? topicEvent.topic.attributes.action_id
        : "";
  if (actionId) return `id:${actionId}`;
  return `${action}:${JSON.stringify(stableJsonValue(topicEvent.payload.input ?? null))}`;
}

function stableJsonValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(stableJsonValue);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, nested]) => [key, stableJsonValue(nested)]),
    );
  }
  return value;
}

function toolgenLifecycle(event: WebTurnEvent) {
  if (event.source !== "core_topic") return undefined;
  const topicEvent = event.payload as unknown as CoreTopicEvent;
  if (topicEvent.topic?.name !== "core.toolgen") return undefined;
  const phase =
    typeof topicEvent.payload.phase === "string"
      ? topicEvent.payload.phase
      : "";
  return phase
    ? { key: `toolgen:${topicEvent.context_id ?? "unknown"}`, phase }
    : undefined;
}

// 合并 start/finish 成稳定行时，仍须保留原始 Host 事件序列中的执行/结束位置。
// 用合并后的行号会丢掉同轮串行时序；finish 覆盖 execution_order 会让快照恢复后
// 折叠失效。不能按时间戳或批量 proposal start 推断实际执行。
export function coalesceActionLifecycle(events: WebTurnEvent[]) {
  const visible: (WebTurnEvent & { presentation_id?: string; presentation_created_at_ms?: number; execution_order?: number; settled_order?: number })[] = [];
  const preservePresentation = (previous: typeof visible[number], next: WebTurnEvent) => ({
    ...next,
    execution_order: (next as typeof visible[number]).execution_order ?? previous.execution_order,
    presentation_id: previous.presentation_id ?? previous.event_id,
    presentation_created_at_ms: previous.presentation_created_at_ms ?? previous.created_at_ms,
    timeline_seq: previous.timeline_seq ?? next.timeline_seq,
  });
  const pendingStarts = new Map<string, number[]>();
  const pendingBackgroundFinishes = new Map<string, number[]>();
  const pendingToolGen = new Set<string>();
  for (const [order, sourceEvent] of events.entries()) {
    const payload = sourceEvent.payload as unknown as CoreTopicEvent;
    const phase = payload?.payload?.event ?? payload?.topic?.attributes?.event;
    const event = { ...sourceEvent,
      ...(phase === "execution_start" ? { execution_order: order } : {}),
      ...(phase === "finish" ? { settled_order: order } : {}),
    };
    const toolgen = toolgenLifecycle(event);
    if (toolgen) {
      if (toolgen.phase === "started") {
        pendingToolGen.add(toolgen.key);
      } else {
        visible.push(event);
        pendingToolGen.delete(toolgen.key);
      }
      continue;
    }
    const key = actionLifecycleKey(event);
    if (!key) {
      visible.push(event);
      continue;
    }
    const topicEvent = event.payload as unknown as CoreTopicEvent;
    const lifecycle =
      typeof topicEvent.payload.event === "string"
        ? topicEvent.payload.event
        : topicEvent.topic.attributes?.event;
    if (lifecycle === "output") {
      // Live-only mid-run preview snapshots ride on the running start row:
      // they never create standalone rows and are dropped when their start
      // is missing (e.g. trimmed history). The authoritative finish event
      // later replaces the preview with the final bounded tail.
      const startIndexes = pendingStarts.get(key);
      const startIndex = startIndexes?.[0];
      const preview =
        typeof topicEvent.payload.tool_output_preview === "string"
          ? topicEvent.payload.tool_output_preview
          : undefined;
      if (startIndex !== undefined && preview !== undefined) {
        const started = visible[startIndex];
        const startedTopic = started.payload as unknown as CoreTopicEvent;
        visible[startIndex] = {
          ...started,
          payload: {
            ...started.payload,
            payload: { ...startedTopic.payload, tool_output_preview: preview },
          },
        };
      }
      continue;
    }
    if (lifecycle === "start") {
      const index = visible.push(event) - 1;
      pendingStarts.set(key, [...(pendingStarts.get(key) ?? []), index]);
      continue;
    }
    if (lifecycle === "execution_start") {
      const startIndexes = pendingStarts.get(key);
      const startIndex = startIndexes?.[0];
      if (startIndex !== undefined) {
        visible[startIndex] = preservePresentation(visible[startIndex], event);
      } else {
        const index = visible.push(event) - 1;
        pendingStarts.set(key, [index]);
      }
      continue;
    }
    if (lifecycle === "finish") {
      const status =
        typeof topicEvent.payload.status === "string"
          ? topicEvent.payload.status
          : "";
      const startIndexes = pendingStarts.get(key);
      const startIndex = startIndexes?.[0];
      if (startIndex !== undefined) {
        const started = visible[startIndex];
        const elapsedMs = event.created_at_ms - started.created_at_ms;
        // Prefer the authoritative elapsed_ms the host computed at the real
        // finish timestamp; the local diff includes topic delivery delay.
        const hostElapsed =
          typeof (topicEvent.payload as { elapsed_ms?: unknown }).elapsed_ms ===
          "number"
            ? ((topicEvent.payload as { elapsed_ms: number }).elapsed_ms)
            : elapsedMs;
        visible[startIndex] =
          preservePresentation(started, elapsedMs >= 0 ? withActionElapsed(event, hostElapsed) : event);
        if (status !== TOOL_STATUS_BACKGROUND_RUNNING) startIndexes?.shift();
      } else {
        // A trimmed history may no longer contain the action start. Only a
        // structured action id is unique enough to settle its background row;
        // legacy action+input keys can collide across repeated commands.
        const canSettleTrimmedBackground = key.startsWith("id:");
        const backgroundIndexes = canSettleTrimmedBackground
          ? pendingBackgroundFinishes.get(key)
          : undefined;
        const backgroundIndex = backgroundIndexes?.[0];
        if (
          status !== TOOL_STATUS_BACKGROUND_RUNNING &&
          backgroundIndex !== undefined
        ) {
          visible[backgroundIndex] = preservePresentation(visible[backgroundIndex], event);
          backgroundIndexes?.shift();
        } else {
          const index = visible.push(event) - 1;
          if (
            canSettleTrimmedBackground &&
            status === TOOL_STATUS_BACKGROUND_RUNNING
          ) {
            pendingBackgroundFinishes.set(key, [
              ...(backgroundIndexes ?? []),
              index,
            ]);
          }
        }
        if (backgroundIndexes?.length === 0)
          pendingBackgroundFinishes.delete(key);
      }
      if (startIndexes?.length === 0) pendingStarts.delete(key);
      continue;
    }
    visible.push(event);
  }
  return visible;
}

function withActionElapsed(
  event: WebTurnEvent,
  elapsedMs: number,
): WebTurnEvent {
  const topic = event.payload as unknown as CoreTopicEvent;
  return {
    ...event,
    payload: {
      ...event.payload,
      payload: {
        ...topic.payload,
        elapsed_ms: elapsedMs,
      },
    },
  };
}

export function boundSessionHistory(session: Session): Session {
  return {
    ...session,
    // Host may append a queued turn's user message only when it is dispatched
    // ("next bus"), which is later than its submit time. Present the message
    // stream by authoritative creation time so an earlier submitted question
    // never renders below a later one. Stable sort keeps equal-time order.
    messages: trimMessages(sortMessagesStable(session.messages)),
    // A snapshot Turn's end stamp is whatever the Host projected into
    // `completion.finished_at_ms`; nothing is re-derived from `events`.
    turns: trimTurns(session.turns).map((turn) => ({
      ...turn,
      events: boundedTurnEvents(turn.events),
    })),
  };
}

export function upsertSession(sessions: Session[], incoming: Session) {
  const bounded = boundSessionHistory(incoming);
  return sessions.some((session) => session.session_id === incoming.session_id)
    ? sessions.map((session) =>
        session.session_id === incoming.session_id ? bounded : session,
      )
    : [...sessions, bounded];
}

export function removePendingAttachment(
  session: Session,
  attachmentId: string,
): Session {
  return {
    ...session,
    attachments: session.attachments.filter(
      (attachment) => attachment.id !== attachmentId,
    ),
  };
}

export function upsertTurn(session: Session, incoming: WebTurn): Session {
  const previous = session.turns.find(
    (turn) => turn.turn_id === incoming.turn_id,
  );
  const previousIsTerminal = !!(
    previous &&
    (previous.state === "finished" ||
      previous.state === "completed" ||
      previous.completion)
  );
  // Turn state is monotonic. A delayed started/updated event from a cancelled
  // execution must not overwrite the terminal projection already shown by UI.
  // A terminal projection may still be replaced by another terminal projection:
  // restored turns (state "completed") gain late work-stream notices such as
  // Timem.md updates, and the Host snapshot stays authoritative.
  const incomingIsTerminal =
    incoming.state === "finished" ||
    incoming.state === "completed" ||
    !!incoming.completion;
  const boundedIncoming =
    previousIsTerminal && !incomingIsTerminal
      ? previous
      : { ...incoming, events: boundedTurnEvents(incoming.events) };
  const turns = trimTurns(
    previous
      ? session.turns.map((turn) =>
          turn.turn_id === incoming.turn_id ? boundedIncoming : turn,
        )
      : [...session.turns, boundedIncoming],
  );
  const started = boundedIncoming.state === "working" && !previousIsTerminal;
  const visuallyWorking = started && !session.cancelling_turn_id;
  const pending = incoming.state === "pending";
  return {
    ...session,
    state: visuallyWorking ? "working" : session.state,
    active_turn_id: started ? incoming.turn_id : session.active_turn_id,
    pending_turn_id: started
      ? null
      : pending
        ? incoming.turn_id
        : session.pending_turn_id,
    turns,
  };
}

export function applyChatMessageDeleted(
  session: Session,
  turnId: string,
  role: "user" | "assistant",
  roleIndex: number,
): Session {
  const previous = session.turns.find((turn) => turn.turn_id === turnId);
  if (!previous) return session;
  const deleted =
    role === "user"
      ? previous.user_entries[roleIndex] && {
          text: previous.user_entries[roleIndex].text,
          createdAtMs: previous.user_entries[roleIndex].created_at_ms,
        }
      : roleIndex === 0 && previous.final_answer
        ? { text: previous.final_answer, createdAtMs: previous.created_at_ms }
        : undefined;
  const updatedTurn =
    role === "user"
      ? {
          ...previous,
          user_entries: previous.user_entries.filter(
            (_entry, index) => index !== roleIndex,
          ),
        }
      : { ...previous, final_answer: null };
  const updated = {
    ...session,
    turns: session.turns.map((turn) =>
      turn.turn_id === turnId ? updatedTurn : turn,
    ),
  };
  if (!deleted) return updated;
  let candidate = -1;
  let candidateDistance = Number.POSITIVE_INFINITY;
  updated.messages.forEach((message, index) => {
    if (message.role !== role || message.text !== deleted.text) return;
    const distance = Math.abs(message.created_at_ms - deleted.createdAtMs);
    if (distance < candidateDistance) {
      candidate = index;
      candidateDistance = distance;
    }
  });
  if (candidate < 0) return updated;
  return {
    ...updated,
    messages: updated.messages.filter((_message, index) => index !== candidate),
  };
}

export function prependHistoryRecords(
  session: Session,
  records: ChatHistoryRecord[],
): Session {
  const historicalTurns = turnsFromHistoryRecords(records).map((turn) => ({
    ...turn,
    events: turn.events,
  }));
  const existingTurnIds = new Set(session.turns.map((turn) => turn.turn_id));
  const earlier = historicalTurns.filter(
    (turn) => !existingTurnIds.has(turn.turn_id),
  );
  const earlierTurnIds = new Set(earlier.map((turn) => turn.turn_id));
  const existingMessageIds = new Set(
    session.messages.map((message) => message.id),
  );
  const earlierMessages = messagesFromHistoryRecords(
    records.filter(
      (record) =>
        earlierTurnIds.has(record.turn_id) ||
        (record.type === "message" &&
          record.role === "system" &&
          record.kind === "runtime_restart"),
    ),
  ).filter((message) => !existingMessageIds.has(message.id));
  if (earlier.length === 0 && earlierMessages.length === 0) return session;
  return {
    ...session,
    turns: trimTurns([...earlier, ...session.turns]),
    messages: trimMessages([...earlierMessages, ...session.messages]),
  };
}

/** Every user entry kind the Host's history restore recognises
 * (`history_user_entry_kind`); any other kind reads as a plain task. */
const HOST_USER_ENTRY_KINDS: ReadonlySet<string> = new Set([
  "task", "supplement", "approval", "queued_interrupted", "timer", "mailbox",
  "mailbox_status", "mailbox_out", "mailbox_out_status", "resource_observation",
  "choice_timeout", "external_request", "team_notice",
]);

/** Attach the Host's end stamp (a typed `stats` history record's own
 * `created_at_ms`) to that record's completion; never invents one. */
function withFinishedAt(
  completion: unknown,
  finishedAtMs: number | null | undefined,
): TurnCompletion {
  const base =
    typeof completion === "object" && completion !== null
      ? (completion as TurnCompletion)
      : {};
  return typeof finishedAtMs === "number" && Number.isFinite(finishedAtMs)
    ? { ...base, finished_at_ms: finishedAtMs }
    : base;
}

export function turnsFromHistoryRecords(
  records: ChatHistoryRecord[],
): WebTurn[] {
  const turns = new Map<string, WebTurn>();
  for (const record of records) {
    if (record.type === "message" && record.role === "system") continue;
    const turn = turns.get(record.turn_id) ?? {
      turn_id: record.turn_id,
      state: "restored",
      created_at_ms: record.created_at_ms,
      user_entries: [],
      events: [],
      final_answer: null,
      completion: null,
    };
    turn.created_at_ms = Math.min(turn.created_at_ms, record.created_at_ms);
    if (record.type === "message") {
      if (record.role === "user") {
        // The kind is the one the Host wrote for the entry (its own restore
        // reads the same set); a record from before kinds, or with one the
        // Host does not know, is a task. Nothing is inferred from the text,
        // and the mail card is kept as stored: the client never rebuilds it.
        const kind = record.kind && HOST_USER_ENTRY_KINDS.has(record.kind) ? record.kind : "task";
        // A stored record carries no position and the client invents none.
        // Where a rebuilt Turn's mail renders is not decided here: the
        // placement rule reads the Host's own evidence only (a marker the
        // Host does not write yet); this function just keeps kind and card.
        turn.user_entries.push({
          kind,
          text: record.content,
          attachments: [],
          created_at_ms: record.created_at_ms,
          ...(record.mail_card ? { mail_card: record.mail_card } : {}),
          ...(record.command_id ? { command_id: record.command_id } : {}),
        });
      } else if (record.role === "assistant") {
        turn.final_answer = record.content;
      }
    } else if (record.type === "event") {
      // The Host writes one `stats` record per finished Turn, stamped with
      // the Turn's end. Its `completion` (flattened onto the record) is the
      // authoritative completion; the record time is the authoritative end.
      if (
        record.kind === "stats" &&
        typeof record.completion === "object" &&
        record.completion !== null
      ) {
        turn.state = "completed";
        turn.completion = withFinishedAt(record.completion, record.created_at_ms);
      }
      const payload =
        typeof record.payload === "object" && record.payload !== null
          ? (record.payload as Record<string, unknown>)
          : { kind: record.kind, content: record.content };
      const source =
        typeof record.source === "string" ? record.source : "history";
      turn.events.push({
        event_id: `history_event_${record.turn_id}_${record.created_at_ms}_${turn.events.length}`,
        source,
        payload,
        created_at_ms: record.created_at_ms,
      });
    }
    turns.set(record.turn_id, turn);
  }
  return Array.from(turns.values())
    .map((turn) => ({
      ...turn,
      user_entries: [...turn.user_entries].sort(
        (left, right) => left.created_at_ms - right.created_at_ms,
      ),
      events: [...turn.events].sort(
        (left, right) => left.created_at_ms - right.created_at_ms,
      ),
    }))
    .sort((left, right) => left.created_at_ms - right.created_at_ms);
}

const TIMER_ENTRY_PREFIX = /^\[timer:([^\]]*)\]\s*/;

/**
 * Timer-fired turns carry the Host-authored "[timer:name] prompt" prefix in
 * their entry text. Presentation splits it into the timer name and the bare
 * prompt without rewriting the stored history text.
 */
export function isTimerEntryText(text: string): boolean {
  return TIMER_ENTRY_PREFIX.test(text);
}

export function parseTimerEntryText(
  text: string,
): { name: string | null; prompt: string } {
  const match = TIMER_ENTRY_PREFIX.exec(text);
  if (!match) return { name: null, prompt: text };
  const name = match[1].trim();
  return { name: name.length > 0 ? name : null, prompt: text.slice(match[0].length) };
}

/**
 * Mailbox deliveries carry a runtime header "<sender> 发来 mail:" before the
 * actual body (legacy history keeps the "[mailbox] " prefix). Presentation
 * splits header from body without rewriting stored text; receipt/status
 * notices do not match this shape and yield null so they stay pure meta.
 */
export function parseMailboxEntryText(
  text: string,
): { sender: string; body: string } | null {
  const stripped = text.replace(/^\[mailbox\]\s*/, "");
  // "\u53d1\u6765" is the host protocol word anchoring the mail-delivery
  // header; escaped so no raw CJK literal ships inside view-model code.
  const match = /^(\S+) \u53d1\u6765 mail(?: \(also sent to: [^\r\n]*?\))?:\n?([\s\S]*)$/.exec(stripped);
  if (!match) return null;
  return { sender: match[1], body: match[2] };
}

type ChatMessageHistoryRecord = Extract<ChatHistoryRecord, { type: "message" }>;

function isChatMessageHistoryRecord(
  record: ChatHistoryRecord,
): record is ChatMessageHistoryRecord {
  return (
    record.type === "message" &&
    (record.role === "user" ||
      record.role === "assistant" ||
      (record.role === "system" && record.kind === "runtime_restart"))
  );
}

function fnv1a32Hex(text: string): string {
  // Mirrors the Rust implementation (fn history_message_id in
  // applications/timem/src/server.rs) so both sides derive the same identity
  // from the same history record.
  const FNV_OFFSET_BASIS = 0x811c9dc5;
  const FNV_PRIME = 0x01000193;
  let hash = FNV_OFFSET_BASIS;
  for (const byte of new TextEncoder().encode(text)) {
    hash = Math.imul(hash ^ byte, FNV_PRIME) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

function historyMessageId(record: ChatMessageHistoryRecord): string {
  // One Core Turn can record the initial task plus same-millisecond
  // supplements (all role "user"); the legacy
  // `history_msg_{turn}_{ms}_{role}` identity collided on those and duplicate
  // ids crashed the assistant-ui message repository (whole-page blank).
  // Including kind and a content digest keeps ids deterministic across
  // restarts while separating every distinct entry.
  return `history_msg_${record.turn_id}_${record.created_at_ms}_${record.role}_${record.kind ?? "none"}_${fnv1a32Hex(record.content)}`;
}

export function messagesFromHistoryRecords(
  records: ChatHistoryRecord[],
): ChatMessage[] {
  const seenIds = new Set<string>();
  return records
    .filter(isChatMessageHistoryRecord)
    .sort((left, right) => left.created_at_ms - right.created_at_ms)
    .map((record) => ({
      id: historyMessageId(record),
      role: record.role,
      text: record.content,
      created_at_ms: record.created_at_ms,
      kind: record.kind,
    }))
    // Identical duplicated records must collapse to one message: assistant-ui
    // message repositories treat duplicate ids as a fatal error.
    .filter((message) => {
      if (seenIds.has(message.id)) return false;
      seenIds.add(message.id);
      return true;
    });
}

export function appendActivityToCurrentTurn(
  session: Session,
  activity: Activity,
): Session {
  const turnId = session.active_turn_id ?? session.turns.at(-1)?.turn_id;
  if (!turnId) return session;
  return appendTurnEvent(session, turnId, {
    event_id: activity.id,
    source: "ui_activity",
    payload: { ...activity, sessionId: session.session_id },
    created_at_ms: activity.createdAt,
  });
}

export function appendTurnEvent(
  session: Session,
  turnId: string | null | undefined,
  event: WebTurnEvent,
): Session {
  if (!turnId) return session;
  if (!turnEventBelongsToSession(session, event)) return session;
  const turnIndex = session.turns.findIndex((turn) => turn.turn_id === turnId);
  if (turnIndex < 0) {
    // An over-budget hello omits the turn, not later activity. Retain just
    // the Host timestamp without loading history or fabricating a turn.
    if (session.turns_omitted && !event.local_timestamp && event.source !== "ui_activity" &&
        event.created_at_ms > (session.omitted_turn_activity_at_ms ?? 0)) {
      return { ...session, omitted_turn_activity_at_ms: event.created_at_ms };
    }
    return session;
  }
  const target = session.turns[turnIndex];
  if (target.events.some((existing) => existing.event_id === event.event_id))
    return session;
  const turns = [...session.turns];
  turns[turnIndex] = {
    ...target,
    final_answer:
      finalAnswerFromTurnEvent(session, event) ?? target.final_answer,
    events: boundedTurnEvents([...target.events, event]),
  };
  return {
    ...session,
    turns,
  };
}

function turnEventSessionId(event: WebTurnEvent) {
  const direct = event.payload.session_id;
  if (typeof direct === "string") return direct;
  const nested = event.payload.payload;
  if (nested && typeof nested === "object") {
    const sessionId = (nested as Record<string, unknown>).session_id;
    if (typeof sessionId === "string") return sessionId;
  }
  return undefined;
}

function turnEventBelongsToSession(
  session: Session,
  event: WebTurnEvent,
): boolean {
  if (event.source !== "core_topic") return true;
  const topicEvent = event.payload as unknown as CoreTopicEvent;
  if (topicEvent.session_id !== session.session_id) return false;
  const isLifecycle = topicEvent.topic?.name === "core.lifecycle";
  if (
    !isLifecycle &&
    topicEvent.worker_id &&
    !session.workers.some((worker) => worker.worker_id === topicEvent.worker_id)
  )
    return false;
  if (
    !isLifecycle &&
    topicEvent.context_id &&
    !session.contexts.some(
      (context) => context.context_id === topicEvent.context_id,
    )
  )
    return false;
  return true;
}


function finalAnswerFromTurnEvent(session: Session, event: WebTurnEvent) {
  if (event.source !== "core_topic") return undefined;
  const topic = event.payload.topic;
  const payload = event.payload.payload;
  if (
    !topic ||
    typeof topic !== "object" ||
    (topic as Record<string, unknown>).name !== "core.model.response"
  )
    return undefined;
  if (!payload || typeof payload !== "object") return undefined;
  if ((payload as Record<string, unknown>).runtime_phase === "toolgen")
    return undefined;
  const workerId = event.payload.worker_id;
  if (typeof workerId === "string" && workerId !== session.primary_worker_id)
    return undefined;
  const finalAnswer = (payload as Record<string, unknown>).final_answer;
  return typeof finalAnswer === "string" && finalAnswer.trim()
    ? finalAnswer
    : undefined;
}

export function sessionVisuallyWorking(session: Session): boolean {
  return session.state === "working" && !sessionCancellationApplies(session);
}

/** What the sidebar mark of an Agent may claim about external input, from
 * the Host's per-channel projection only. The client never infers a channel:
 * a projection it was not given (`undefined`, an older Host) yields
 * `legacy`, and the caller shows no channel mark for it: the single bit
 * says something accepts input but not which channel, and unknown is not
 * listening. A channel is "on" only when the Host says so. */
export type ExternalInputMark =
  /** Feishu: every saved binding is listening. */
  | { kind: "feishu"; listening: number; total: number; general_api: boolean }
  /** Feishu: some but not all saved bindings are listening. */
  | { kind: "feishu-partial"; listening: number; total: number; general_api: boolean }
  /** Saved Feishu bindings, none listening; the General API may still be open. */
  | { kind: "feishu-stopped"; total: number; general_api: boolean }
  /** No Feishu binding; the General API is open. */
  | { kind: "api" }
  /** Nothing admits a request. */
  | { kind: "none" }
  /** No per-channel projection (an older Host): the single bit says that
   * something accepts input but not which channel, so the mark claims
   * nothing and renders no channel icon. */
  | { kind: "legacy"; accepts: boolean };

export function externalInputMark(session: Session): ExternalInputMark {
  const projection = session.external_input;
  if (!projection) return { kind: "legacy", accepts: session.accepts_external_input === true };
  const { listening, total } = projection.feishu;
  if (total > 0 && listening >= total) return { kind: "feishu", listening, total, general_api: projection.general_api };
  if (listening > 0) return { kind: "feishu-partial", listening, total, general_api: projection.general_api };
  if (total > 0) return { kind: "feishu-stopped", total, general_api: projection.general_api };
  if (projection.general_api) return { kind: "api" };
  return { kind: "none" };
}

export function finishTurn(
  session: Session,
  turnId: string | null | undefined,
  completion: TurnCompletion,
  outcomeText?: string,
  summaries?: Pick<WebTurn, "work_diagrams" | "file_changes">,
  /** The Host's `turn_finished.created_at_ms`: the same wall-clock moment it
   * persisted with the Turn's stats record. Absent on an older Host; the
   * client never fills it with a local time. */
  finishedAtMs?: number | null,
): Session {
  const workers = session.workers.map((worker) =>
    worker.state === "working" ? { ...worker, state: "ready" } : worker,
  );
  const state = aggregateSessionState(workers, "ready");
  if (!turnId) return { ...session, workers, state };
  // A task_finished turn delivers its authoritative summary only via the
  // turn_finished outcome; the answer area renders turn.final_answer, so
  // materialize it here when no streamed final answer arrived.
  const summary = outcomeText?.trim() ?? "";
  const finished =
    typeof finishedAtMs === "number" && Number.isFinite(finishedAtMs)
      ? { ...completion, finished_at_ms: finishedAtMs }
      : completion;
  return {
    ...session,
    workers,
    state,
    active_turn_id:
      session.active_turn_id === turnId ? null : session.active_turn_id,
    pending_turn_id:
      session.pending_turn_id === turnId ? null : session.pending_turn_id,
    cancelling_turn_id:
      session.cancelling_turn_id === turnId ? null : session.cancelling_turn_id,
    turns: session.turns.map((turn) =>
      turn.turn_id === turnId
        ? {
            ...turn,
            state: "finished",
            completion: finished,
            final_answer: turn.final_answer ?? (summary || undefined),
            work_diagrams: summaries?.work_diagrams ?? turn.work_diagrams,
            file_changes: summaries?.file_changes ?? turn.file_changes,
          }
        : turn,
    ),
  };
}

export function updateSessionWorkerState(
  session: Session,
  workerId: string,
  state: string,
  turnId?: string | null,
): Session {
  if (state === "working" && session.cancelling_turn_id) return session;
  if (
    state === "working" &&
    turnId &&
    session.turns.some(
      (turn) =>
        turn.turn_id === turnId &&
        (turn.state === "finished" || !!turn.completion),
    )
  )
    return session;
  let found = false;
  let changed = false;
  const workers = session.workers.map((worker) => {
    if (worker.worker_id !== workerId) return worker;
    found = true;
    if (worker.state === state) return worker;
    changed = true;
    return { ...worker, state };
  });
  return found && changed
    ? {
        ...session,
        workers,
        state: aggregateSessionState(workers, session.state),
      }
    : session;
}

function aggregateSessionState(workers: Session["workers"], fallback: string) {
  if (workers.length === 0) return fallback;
  if (workers.some((worker) => worker.state === "working")) return "working";
  if (workers.some((worker) => worker.state === "error")) return "error";
  if (workers.every((worker) => worker.state === "stopped")) return "stopped";
  return fallback === "interrupted" ? "interrupted" : "ready";
}

function turnLiveUsageSince(
  turn: WebTurn,
  createdAtOrAfterMs?: number,
):
  | {
      total: import("./protocol").UsageStats;
      latest: import("./protocol").UsageStats;
    }
  | undefined {
  let latest: import("./protocol").UsageStats | undefined;
  const total: import("./protocol").UsageStats = {};
  for (const event of turn.events) {
    if (
      createdAtOrAfterMs !== undefined &&
      event.created_at_ms < createdAtOrAfterMs
    )
      continue;
    if (
      event.source !== "worker_activity" ||
      event.payload.kind !== "model_response"
    )
      continue;
    const usage = event.payload.usage;
    if (!usage || typeof usage !== "object") continue;
    const current = usage as import("./protocol").UsageStats;
    latest = current;
    for (const field of USAGE_FIELDS) {
      const value = current[field];
      if (typeof value === "number" && Number.isFinite(value))
        total[field] = (total[field] ?? 0) + value;
    }
  }
  return latest ? { total, latest } : undefined;
}

// `stats.tool_calls` counts one per executed tool action, excluding the
// `task_finished` / `turn_finished` control actions. Each executed action
// emits exactly one timestamped `core.action` `execution_start` topic, so the
// count can also be attributed to a time window while the turn is still
// running (or when the turn straddles the dashboard reset boundary).
function turnToolCallsSince(turn: WebTurn, createdAtOrAfterMs?: number): number {
  let count = 0;
  for (const event of turn.events) {
    if (createdAtOrAfterMs !== undefined && event.created_at_ms < createdAtOrAfterMs) continue;
    if (event.source !== "core_topic") continue;
    const topicEvent = event.payload as unknown as CoreTopicEvent;
    if (topicEvent.topic?.name !== "core.action") continue;
    const payload = topicEvent.payload as { event?: unknown; action?: unknown } | undefined;
    if (!payload || payload.event !== "execution_start") continue;
    const action = typeof payload.action === "string" ? payload.action : "";
    if (!action || action === "task_finished" || action === "turn_finished") continue;
    count += 1;
  }
  return count;
}

export function turnLiveUsage(turn: WebTurn):
  | {
      total: import("./protocol").UsageStats;
      latest: import("./protocol").UsageStats;
    }
  | undefined {
  return turnLiveUsageSince(turn);
}

// The ctx meter floor is the later of the latest runtime restart and the
// latest explicit context clear: usage events at or before it belong to a
// context that no longer exists.
function sessionContextUsageFloorMs(session: Session): number | undefined {
  const restart = sessionRuntimeRestartAtMs(session);
  const cleared = session.context_cleared_at_ms ?? undefined;
  if (restart === undefined) return cleared;
  if (cleared === undefined) return restart;
  return Math.max(restart, cleared);
}

const CORE_CONTEXT_COMPRESS_TOPIC = "core.context.compress";
const LEGACY_CORE_CONTEXT_COMPACT_TOPIC = "core.context.compact";

function isContextCompressTopic(name: string | undefined): boolean {
  return name === CORE_CONTEXT_COMPRESS_TOPIC || name === LEGACY_CORE_CONTEXT_COMPACT_TOPIC;
}

function sessionRuntimeRestartAtMs(session: Session): number | undefined {
  return session.messages.reduce<number | undefined>(
    (latest, message) =>
      message.role === "system" &&
      message.kind === "runtime_restart" &&
      (latest === undefined || message.created_at_ms > latest)
        ? message.created_at_ms
        : latest,
    undefined,
  );
}

/**
 * True while a manual context-compression request has been announced but no
 * completion notice has superseded it. Drives the "compressing..." menu item
 * so the user cannot double-submit.
 */
export function sessionContextCompressPending(session: Session): boolean {
  // Stale notices from before the latest runtime restart or context clear
  // do not describe the live compaction state; ignore them.
  const floorMs = sessionContextUsageFloorMs(session);
  let pending = false;
  let pendingAtMs = 0;
  for (const turn of session.turns) {
    for (const event of turn.events) {
      if (event.source !== "core_topic") continue;
      if (floorMs !== undefined && event.created_at_ms < floorMs) continue;
      const payload = event.payload as { topic?: { name?: string }; payload?: { phase?: string } };
      if (!isContextCompressTopic(payload.topic?.name)) continue;
      const phase = payload.payload?.phase;
      if (event.created_at_ms >= pendingAtMs) {
        pending = phase === "requested";
        pendingAtMs = event.created_at_ms;
      }
    }
    // Compaction only happens inside a turn. If the turn hosting the latest
    // "requested" notice reaches a terminal state without a completion
    // (e.g. the turn was cancelled), the compaction will never land and the
    // pending state must fall back so the menu does not stick on
    // "compacting...".
    if (pending && turn.completion) pending = false;
  }
  return pending;
}

export function sessionContextReading(session: Session): {
  usage: import("./protocol").UsageStats;
  composition?: import("./protocol").ContextComposition;
} | undefined {
  const floorMs = sessionContextUsageFloorMs(session);

  for (let turnIndex = session.turns.length - 1; turnIndex >= 0; turnIndex -= 1) {
    const turn = session.turns[turnIndex];
    if (turn.state === "restored") continue;

    // Event order is the authoritative observation order inside a Turn. A
    // completed compaction immediately replaces the previous prompt-token
    // reading; a later model response may replace it again.
    for (let eventIndex = turn.events.length - 1; eventIndex >= 0; eventIndex -= 1) {
      const event = turn.events[eventIndex];
      if (floorMs !== undefined && event.created_at_ms < floorMs) continue;
      if (event.source === "worker_activity" && event.payload.kind === "model_response") {
        const usage = event.payload.usage;
        if (usage && typeof usage === "object") {
          const stats = usage as import("./protocol").UsageStats;
          const split = event.payload.context_composition;
          return isContextComposition(split) && split.prompt_tokens === stats.prompt_tokens
            ? { usage: stats, composition: split }
            : { usage: stats };
        }
      }
      if (event.source !== "core_topic") continue;
      const topic = event.payload as {
        topic?: { name?: string };
        payload?: { phase?: string; estimated_after_tokens?: number };
      };
      const after = topic.payload?.estimated_after_tokens;
      if (
        isContextCompressTopic(topic.topic?.name) &&
        topic.payload?.phase === "completed" &&
        typeof after === "number" &&
        Number.isFinite(after) &&
        after >= 0
      ) {
        return { usage: { prompt_tokens: after } };
      }
    }

    // Completion telemetry has no independent timestamp. Use it only when no
    // timestamped observation in this Turn supersedes it and the Turn belongs
    // to the live runtime context.
    if (floorMs !== undefined && turn.created_at_ms < floorMs) continue;
    const latest = turn.completion?.latest_usage;
    if (latest) return { usage: latest };
  }
  const restored = session.restored_context_prompt_tokens;
  if (restored && restored > 0) return { usage: { prompt_tokens: restored } };
  return undefined;
}

export function sessionContextUsage(session: Session) {
  return sessionContextReading(session)?.usage;
}

function isContextComposition(value: unknown): value is import("./protocol").ContextComposition {
  if (!value || typeof value !== "object") return false;
  const candidate = value as { prompt_tokens?: unknown; parts?: unknown };
  const count = (n: unknown): n is number => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
  if (!count(candidate.prompt_tokens) || !Array.isArray(candidate.parts)) return false;
  const validParts = new Set(["system_prompt", "tool_descriptions", "work_guidance", "user_prompt", "team", "runtime", "skill_descriptions", "mcp", "thinking", "interaction"]);
  let total = 0;
  for (const item of candidate.parts) {
    if (!item || !validParts.delete(item.part) || !count(item.tokens) || !count(item.permille) || item.permille > 1000) return false;
    total += item.tokens;
  }
  return total === candidate.prompt_tokens;
}

export function sessionRuntimeUsage(
  session: Session,
): import("./protocol").UsageStats | undefined {
  // Whole-history accounting, matching sessionModelTelemetry (speed & TTFT):
  // restored turns and pre-restart requests still describe real model work,
  // so the token/call readout stays consistent with the telemetry readout
  // across runtime restarts instead of dropping to zero. The dashboard reset
  // button moves the boundary forward to start a fresh recording window.
  const resetAtMs = session.telemetry_reset_at_ms ?? undefined;
  const total: import("./protocol").UsageStats = {};
  let found = false;

  const add = (usage: import("./protocol").UsageStats | undefined) => {
    if (!usage) return;
    found = true;
    for (const field of USAGE_FIELDS) {
      const value = usage[field];
      if (typeof value === "number" && Number.isFinite(value))
        total[field] = (total[field] ?? 0) + value;
    }
  };

  const addLive = (turn: WebTurn, createdAtOrAfterMs?: number) => {
    const live = turnLiveUsageSince(turn, createdAtOrAfterMs);
    add(live?.total);
    // Per-request model usage never carries tool calls; the timestamped
    // action lifecycle events supply them for turns that are still running
    // or that straddle the reset boundary.
    const toolCalls = turnToolCallsSince(turn, createdAtOrAfterMs);
    if (toolCalls > 0) add({ tool_calls: toolCalls });
  };

  for (const turn of session.turns) {
    if (resetAtMs !== undefined && turn.created_at_ms < resetAtMs) {
      // The turn began before the recording window. Whole-turn completion
      // stats would drag pre-reset work back into the totals, so attribute
      // only the timestamped observations at/after the reset: a turn that
      // was running when the dashboard was cleared keeps adding token flow,
      // LLM calls, tool calls and cache figures instead of staying at zero.
      addLive(turn, resetAtMs);
      continue;
    }
    // Completed turns carry the authoritative whole-turn stats: per-request
    // model usage never tracks tool_calls, so the live feed alone would
    // always report zero tools. Live aggregation only bridges working turns.
    if (turn.state !== "working" && turn.completion?.stats) {
      add(turn.completion.stats);
      continue;
    }
    const live = turnLiveUsageSince(turn, resetAtMs);
    if (live) {
      add(live.total);
      const toolCalls = turnToolCallsSince(turn, resetAtMs);
      if (toolCalls > 0) add({ tool_calls: toolCalls });
      continue;
    }
    add(turn.completion?.stats);
  }
  return found ? total : undefined;
}

export function sessionCacheTokenTotals(session: Session): {
  prompt_tokens: number;
  completion_tokens: number;
} {
  const usage = sessionRuntimeUsage(session);
  return {
    prompt_tokens: usage?.prompt_tokens ?? 0,
    completion_tokens: usage?.completion_tokens ?? 0,
  };
}

function sessionCacheRateUsage(
  session: Session,
): import("./protocol").UsageStats | undefined {
  const runtimeRestartAtMs = sessionRuntimeRestartAtMs(session);
  // Without an explicit restart boundary there is no cold-start request to
  // exclude. Preserve the established aggregate, including completion-only
  // snapshots that have no per-request events.
  if (runtimeRestartAtMs === undefined) return sessionRuntimeUsage(session);

  const usages: Array<{
    createdAtMs: number;
    eventId: string;
    usage: import("./protocol").UsageStats;
  }> = [];
  for (const turn of session.turns) {
    if (turn.state === "restored") continue;
    for (const event of turn.events) {
      if (
        runtimeRestartAtMs !== undefined &&
        event.created_at_ms < runtimeRestartAtMs
      )
        continue;
      if (
        event.source !== "worker_activity" ||
        event.payload.kind !== "model_response"
      )
        continue;
      const usage = event.payload.usage;
      if (usage && typeof usage === "object")
        usages.push({
          createdAtMs: event.created_at_ms,
          eventId: event.event_id,
          usage: usage as import("./protocol").UsageStats,
        });
    }
  }

  // The first request after a runtime restart is a cold-cache bootstrap. It is
  // useful for input/output accounting, but including it in the cache ratio
  // permanently depresses the displayed rate even after every warm request is
  // healthy. Exclude exactly that one request; keep all later requests and keep
  // sessionRuntimeUsage() unchanged for token totals.
  usages.sort(
    (left, right) =>
      left.createdAtMs - right.createdAtMs || left.eventId.localeCompare(right.eventId),
  );
  if (runtimeRestartAtMs !== undefined && usages.length > 0) usages.shift();
  // The dashboard reset moves the recording window forward exactly like the
  // speed/TTFT telemetry: keep only per-request observations at/after it.
  const resetAtMs = session.telemetry_reset_at_ms ?? undefined;
  const windowed =
    resetAtMs === undefined
      ? usages
      : usages.filter((entry) => entry.createdAtMs >= resetAtMs);
  if (windowed.length === 0) return undefined;

  const total: import("./protocol").UsageStats = {};
  for (const entry of windowed) {
    const usage = entry.usage;
    for (const field of USAGE_FIELDS) {
      const value = usage[field];
      if (typeof value === "number" && Number.isFinite(value))
        total[field] = (total[field] ?? 0) + value;
    }
  }
  return total;
}

export function sessionCacheHitPercent(session: Session): number | undefined {
  const usage = sessionCacheRateUsage(session);
  const promptTokens = usage?.prompt_tokens ?? 0;
  if (promptTokens <= 0) return undefined;
  return Math.min(
    100,
    Math.max(0, ((usage?.cached_tokens ?? 0) * 100) / promptTokens),
  );
}

export function decisionKey(decision: Decision) {
  const requestId =
    typeof decision.event.payload.request_id === "string"
      ? decision.event.payload.request_id
      : "";
  return [
    decision.event.session_id,
    decision.event.context_id ?? "",
    decision.event.worker_id ?? "",
    decision.event.topic.name,
    requestId,
  ].join("\u0000");
}

export function enqueueDecision(decisions: Decision[], incoming: Decision) {
  const incomingKey = decisionKey(incoming);
  const exists = decisions.some((decision) => {
    return decisionKey(decision) === incomingKey;
  });
  return exists ? decisions : [...decisions, incoming];
}

export function resolveDiagramReview(decisions: Decision[], event: CoreTopicEvent) {
  return decisions.filter(({ event: item }) => !(item.topic.name === "core.diagram.review" &&
    item.session_id === event.session_id && item.payload.request_id === event.payload.request_id));
}

export const ENDPOINT_DECISION_REQUEST = "core.user.endpoint.request";
export const ENDPOINT_DECISION_RESOLVED = "core.user.endpoint.resolved";

export function resolveEndpointDecision(decisions: Decision[], event: CoreTopicEvent) {
  const id = event.payload.request_id;
  if (event.topic.name !== ENDPOINT_DECISION_RESOLVED || typeof id !== "string") return decisions;
  return decisions.filter(({ event: item }) => !(item.topic.name === ENDPOINT_DECISION_REQUEST &&
    item.session_id === event.session_id && item.worker_id === event.worker_id && item.payload.request_id === id));
}

export function decisionsFromSessions(sessions: readonly Session[]) {
  let decisions: Decision[] = [];
  for (const session of sessions) {
    for (const turn of session.turns) {
      if (turn.state !== "working") continue;
      for (const event of turn.events) {
        if (event.source !== "core_topic") continue;
        const topic = event.payload as unknown as CoreTopicEvent;
        if (topic.topic?.name === "core.diagram.result") {
          decisions = resolveDiagramReview(decisions, topic);
          continue;
        }
        if (topic.topic?.name === ENDPOINT_DECISION_RESOLVED) {
          decisions = resolveEndpointDecision(decisions, topic);
          continue;
        }
        const decision = requestDecision(topic, turn.turn_id);
        if (decision) decisions = enqueueDecision(decisions, decision);
      }
    }
  }
  return decisions;
}

export function sessionTurnKey(sessionId: string, turnId: string) {
  return `${sessionId}\u0000${turnId}`;
}

/// Cards that need the user's answer right now and therefore belong in the
/// dock above the composer instead of the turn's work frame.
///
/// The frame sits between the user's message and the streamed answer. In a
/// long working turn the answer area grows to tens of thousands of pixels and
/// pushes the frame (and the question inside it) far above the viewport while
/// the thread stays pinned to the latest output. A question that needs an
/// answer must not scroll away with the work, so while the asking turn is
/// working its pending cards are rendered by the dock; once the turn ends
/// (or the card is answered / timed out / cancelled) the existing
/// answer-following read-only placement takes over and the dock carries
/// nothing, so a card never exists twice.
///
/// Only the active session's working turn is docked: a backgrounded timeline
/// keeps its own frame cards. `decisions` are the session's decisions; SVG
/// review requests stay inline as before.
export type PendingInteractionDockItem =
  | { kind: "decision"; key: string; decision: Decision; position: number; total: number }
  | { kind: "choice"; key: string; choice: Choice };

export function pendingInteractionDockItems(
  sessionId: string,
  workingTurnId: string | null | undefined,
  decisions: readonly Decision[],
  choicesByTurn: ReadonlyMap<string, Choice[]>,
  excludedDecisionTopics: readonly string[],
): PendingInteractionDockItem[] {
  if (!workingTurnId) return [];
  const key = sessionTurnKey(sessionId, workingTurnId);
  const items: PendingInteractionDockItem[] = [];
  const turnDecisions = (decisionsByTurnFor(decisions, key)).filter(
    (decision) => !excludedDecisionTopics.includes(decision.event.topic.name),
  );
  turnDecisions.forEach((decision, index) =>
    items.push({ kind: "decision", key: decisionKey(decision), decision, position: index + 1, total: turnDecisions.length }),
  );
  for (const choice of choicesByTurn.get(key) ?? []) {
    if (choice.state !== "pending") continue;
    items.push({ kind: "choice", key: choice.id, choice });
  }
  return items;
}

/// One dock shows one card at a time; the rest are counted. This is the
/// whole stack in Host order: nothing dropped, nothing reordered.
export type DockStackLayout = {
  current: PendingInteractionDockItem | null;
  waiting: PendingInteractionDockItem[];
};

export function dockStackLayout(
  items: readonly PendingInteractionDockItem[],
): DockStackLayout {
  const [first, ...rest] = items;
  return { current: first ?? null, waiting: rest };
}

/// Queuing work while a question waits folds the dock so the composer stays
/// in reach. Once per turn: the caller keeps the turn that already folded,
/// and a manual fold is the user's call, so neither is decided here.
export function dockAutoCollapse(queueLength: number): boolean {
  return queueLength >= 1;
}

function decisionsByTurnFor(decisions: readonly Decision[], key: string): Decision[] {
  // Decisions of one turn only; the caller passes the session's list.
  return decisions.filter((decision) => {
    if (!decision.turnId) return false;
    return sessionTurnKey(decision.event.session_id, decision.turnId) === key;
  });
}

export function groupDecisionsBySessionTurn(decisions: Decision[]) {
  const grouped = new Map<string, Decision[]>();
  for (const decision of decisions) {
    if (!decision.turnId) continue;
    const key = sessionTurnKey(decision.event.session_id, decision.turnId);
    const current = grouped.get(key);
    if (current) current.push(decision);
    else grouped.set(key, [decision]);
  }
  return grouped;
}

export function clearDecisionsForSession(
  decisions: Decision[],
  sessionId: string,
) {
  return decisions.filter(
    (decision) => decision.event.session_id !== sessionId,
  );
}

export function clearDecisionsForWorker(
  decisions: Decision[],
  sessionId: string,
  workerId: string,
) {
  return decisions.filter(
    (decision) =>
      !(
        decision.event.session_id === sessionId &&
        decision.event.worker_id === workerId
      ),
  );
}

/**
 * The host broadcasts a session-aware topic stream so one browser can switch
 * between agents. This reducer is intentionally strict: an event can mutate
 * only the session named by the canonical core topic envelope.
 */
/**
 * Streaming preview frames are pure deltas after the first one: a frame that
 * carries `text` becomes the new base, every later frame carries only
 * `text_delta` plus the UTF-16 offset it continues from. Normalize here so all
 * downstream consumers keep reading one cumulative `text`.
 *
 * Returns null when a delta does not continue the local copy (this client
 * missed the base). The caller drops that frame rather than rendering a
 * corrupted prefix; the next base frame, or the turn snapshot, resynchronizes.
 */
export function resolvePreviewDelta(
  incoming: NonNullable<WebTurn["preview"]>,
  previous: WebTurn["preview"] | undefined,
): NonNullable<WebTurn["preview"]> | null {
  const response = incoming.response;
  if (!response) return incoming;
  if (typeof response.text === "string") return incoming;
  const delta = response.text_delta;
  if (typeof delta !== "string") return null;
  const previousResponse =
    previous && previous.attempt === response.attempt ? previous.response : null;
  const base = previousResponse?.text;
  if (typeof base !== "string" || base.length !== response.text_base_len) return null;
  return { ...incoming, response: { ...response, text: base + delta } };
}

export function applyCoreTopicToSession(
  session: Session,
  event: CoreTopicEvent,
  makeAssistantMessage: (text: string, id?: string) => ChatMessage,
  turnId?: string | null,
): Session {
  if (session.session_id !== event.session_id) return session;
  const isLifecycle = event.topic.name === "core.lifecycle";
  if (
    !isLifecycle &&
    event.worker_id &&
    !session.workers.some((worker) => worker.worker_id === event.worker_id)
  )
    return session;
  if (
    !isLifecycle &&
    event.context_id &&
    !session.contexts.some((context) => context.context_id === event.context_id)
  )
    return session;
  if (event.topic.name === "core.model.preview") {
    if (event.worker_id && event.worker_id !== session.primary_worker_id) return session;
    if (event.payload.runtime_phase === "toolgen") return session;
    const id = turnId ?? event.payload.turn_id;
    const preview = event.payload as unknown as NonNullable<WebTurn["preview"]>;
    if (!Number.isSafeInteger(preview.revision)) return session;
    // Streaming previews almost always target the newest turn; avoid scanning
    // the whole timeline on every revision.
    const lastIndex = session.turns.length - 1;
    const turnIndex =
      lastIndex >= 0 && session.turns[lastIndex].turn_id === id
        ? lastIndex
        : session.turns.findIndex((turn) => turn.turn_id === id);
    if (turnIndex < 0) return session;
    const target = session.turns[turnIndex];
    if (preview.revision <= (target.preview?.revision ?? 0)) return session;
    const resolved = resolvePreviewDelta(preview, target.preview);
    // A delta that does not continue the local copy means frames were missed;
    // the next snapshot frame resynchronizes instead of a corrupted prefix.
    if (!resolved) return session;
    const turns = [...session.turns];
    turns[turnIndex] = { ...target, preview: resolved };
    return { ...session, turns };
  }
  const contextState = event.payload.context_state;
  const reportedDir =
    contextState &&
    typeof contextState === "object" &&
    typeof (contextState as Record<string, unknown>).cwd === "string"
      ? (contextState as Record<string, string>).cwd
      : undefined;
  const targetContextId = event.context_id ?? session.active_context_id;
  let contexts = reportedDir
    ? session.contexts.map((context) =>
        context.context_id === targetContextId
          ? { ...context, current_dir: reportedDir }
          : context,
      )
    : session.contexts;
  const currentDir =
    reportedDir && targetContextId === session.active_context_id
      ? reportedDir
      : session.current_dir;
  let workers = session.workers;
  if (event.topic.name === "core.model.response") {
    if (event.payload.runtime_phase === "toolgen") return session;
    const finalAnswer =
      typeof event.payload.final_answer === "string"
        ? event.payload.final_answer.trim()
        : "";
    const messageId =
      typeof event.payload.ui_message_id === "string"
        ? event.payload.ui_message_id
        : undefined;
    const isPrimary =
      !event.worker_id || event.worker_id === session.primary_worker_id;
    const nextMessages =
      finalAnswer && isPrimary
        ? trimMessages([
            ...session.messages,
            makeAssistantMessage(finalAnswer, messageId),
          ])
        : session.messages;
    const updated = event.worker_id
      ? updateSessionWorkerState(
          session,
          event.worker_id,
          event.payload.continue_work === true ? "working" : "ready",
          turnId,
        )
      : {
          ...session,
          state:
            event.payload.continue_work === true &&
            !(
              turnId &&
              session.turns.some(
                (turn) =>
                  turn.turn_id === turnId &&
                  (turn.state === "finished" || !!turn.completion),
              )
            )
              ? "working"
              : "ready",
        };
    return {
      ...updated,
      contexts,
      current_dir: currentDir,
      messages: nextMessages,
    };
  }
  if (event.topic.name === "core.lifecycle") {
    const worker = event.payload.worker;
    if (event.worker_id && event.context_id) {
      const contextExists = contexts.some(
        (context) => context.context_id === event.context_id,
      );
      if (!contextExists) {
        contexts = [
          ...contexts,
          {
            context_id: event.context_id,
            current_dir: reportedDir ?? session.current_dir,
            worker_ids: [event.worker_id],
          },
        ];
      } else {
        contexts = contexts.map((context) =>
          context.context_id === event.context_id &&
          !context.worker_ids.includes(event.worker_id!)
            ? {
                ...context,
                worker_ids: [...context.worker_ids, event.worker_id!],
              }
            : context,
        );
      }
      if (!workers.some((item) => item.worker_id === event.worker_id)) {
        const workerPayload =
          worker && typeof worker === "object"
            ? (worker as Record<string, unknown>)
            : {};
        workers = [
          ...workers,
          {
            worker_id: event.worker_id,
            context_id: event.context_id,
            display_name:
              typeof workerPayload.display_name === "string"
                ? workerPayload.display_name
                : event.worker_id,
            ordinal:
              typeof workerPayload.ordinal === "number"
                ? workerPayload.ordinal
                : workers.length,
            state: "ready",
            parent_worker_id:
              typeof workerPayload.parent_worker_id === "string"
                ? workerPayload.parent_worker_id
                : null,
          },
        ];
      }
    }
    const displayName =
      worker &&
      typeof worker === "object" &&
      typeof (worker as Record<string, unknown>).display_name === "string"
        ? (worker as Record<string, string>).display_name
        : session.display_name;
    const maxLlmInputTokens =
      typeof event.payload.max_llm_input_tokens === "number"
        ? event.payload.max_llm_input_tokens
        : session.max_llm_input_tokens;
    workers = event.worker_id
      ? workers.map((item) =>
          item.worker_id === event.worker_id
            ? { ...item, display_name: displayName, state: "ready" }
            : item,
        )
      : workers;
    return {
      ...session,
      workers,
      contexts,
      current_dir: currentDir,
      max_llm_input_tokens: maxLlmInputTokens,
      state: aggregateSessionState(workers, session.state),
    };
  }
  return currentDir === session.current_dir && contexts === session.contexts
    ? session
    : { ...session, contexts, current_dir: currentDir };
}

/**
 * Attaches completion telemetry to the exact final answer produced by this
 * turn. When the Host finished the turn via a task_finished summary, the
 * authoritative answer message was created Host-side but never streamed as a
 * chat message; `outcomeText` then materializes it here so the summary shows
 * as the final answer instead of staying hidden in tool history.
 */
export function attachTurnCompletion(
  session: Session,
  messageId: string | null | undefined,
  completion: TurnCompletion,
  outcomeText?: string,
  makeAssistantMessage?: (text: string, id?: string) => ChatMessage,
): Session {
  const state = aggregateSessionState(session.workers, "ready");
  if (!messageId) return { ...session, state };
  let updated = false;
  const messages = session.messages.map((message) => {
    if (message.id !== messageId) return message;
    updated = true;
    return { ...message, completion };
  });
  const summary = outcomeText?.trim() ?? "";
  if (!updated && summary && makeAssistantMessage) {
    return {
      ...session,
      state,
      messages: [...messages, makeAssistantMessage(summary, messageId)],
    };
  }
  return updated ? { ...session, state, messages } : { ...session, state };
}

function protocolRepairDisplayReason(payload: Record<string, unknown>): string {
  const issue = typeof payload.issue === "string" ? payload.issue : "";
  const knownIssueKeys: Record<string, Parameters<typeof t>[0]> = {
    xml_recovered_final_answer_requires_retry: "repair.extra_after_final_answer",
    invalid_xml: "repair.invalid_xml",
    invalid_xml_response_root: "repair.invalid_xml_response_root",
    xml_response_root_missing: "repair.xml_response_root_missing",
    missing_response_root: "repair.missing_response_root",
    xml_response_root_unclosed: "repair.xml_response_root_unclosed",
    xml_content_before_response: "repair.xml_content_before_response",
    xml_content_after_response: "repair.xml_content_after_response",
    empty_response: "repair.empty_response",
    truncated_model_output: "repair.truncated_model_output",
    finish_confirm_required_before_final_answer: "repair.finish_confirm_required_before_final_answer",
    finish_confirm_prefix_invalid: "repair.finish_confirm_prefix_invalid",
  };
  const knownReason = knownIssueKeys[issue];
  if (knownReason) return t(knownReason);

  const reason =
    typeof payload.reason === "string" ? payload.reason.trim() : "";
  return reason || t("repair.fallback");
}

const COMPLETION_REPAIR_ISSUE_KEYS: Record<string, Parameters<typeof t>[0]> = {
  xml_recovered_final_answer_requires_retry:
    "completion.repairIssueExtraAfterFinalAnswer",
  invalid_xml: "completion.repairIssueInvalidXml",
  invalid_xml_response_root: "completion.repairIssueInvalidXmlResponseRoot",
  xml_response_root_missing: "completion.repairIssueXmlResponseRootMissing",
  missing_response_root: "completion.repairIssueMissingResponseRoot",
  xml_response_root_unclosed: "completion.repairIssueXmlResponseRootUnclosed",
  xml_content_before_response: "completion.repairIssueXmlContentBeforeResponse",
  xml_content_after_response: "completion.repairIssueXmlContentAfterResponse",
  empty_response: "completion.repairIssueEmptyResponse",
  truncated_model_output: "completion.repairIssueTruncatedModelOutput",
  finish_confirm_required_before_final_answer:
    "completion.repairIssueFinishConfirmRequiredBeforeFinalAnswer",
  finish_confirm_prefix_invalid: "completion.repairIssueFinishConfirmPrefixInvalid",
};

/** Terminal display text for the last protocol-repair issue of a turn. */
export function repairIssueText(issue: string): string {
  const trimmed = issue.trim();
  if (!trimmed) return t("completion.repairIssueFallback");
  const key = COMPLETION_REPAIR_ISSUE_KEYS[trimmed];
  return key ? t(key) : trimmed;
}

const COMPLETION_STOP_REASON_KEYS: Record<string, Parameters<typeof t>[0]> = {
  protocolrepairfailed: "completion.stopReasonProtocolRepairFailed",
  protocol_repair_failed: "completion.stopReasonProtocolRepairFailed",
  modelerror: "completion.stopReasonModelError",
  model_error: "completion.stopReasonModelError",
  outputlimitstoppedbyuser: "completion.stopReasonOutputLimitStoppedByUser",
  output_limit_stopped_by_user: "completion.stopReasonOutputLimitStoppedByUser",
  roundlimitreached: "completion.stopReasonRoundLimitReached",
  round_limit_reached: "completion.stopReasonRoundLimitReached",
  cancelledbyuser: "completion.stopReasonCancelledByUser",
  cancelled_by_user: "completion.stopReasonCancelledByUser",
  turnfinished: "completion.stopReasonTurnFinished",
  turn_finished: "completion.stopReasonTurnFinished",
};

/** Terminal display text for a turn stop reason; unknown codes stay verbatim. */
export function completionStopReasonText(reason: string): string {
  const trimmed = reason.trim();
  if (!trimmed) return trimmed;
  const key = COMPLETION_STOP_REASON_KEYS[trimmed.toLowerCase()];
  return key ? t(key) : trimmed;
}

export type SessionModelTelemetry = {
  tokensPerSecond?: number;
  ttftMeanSeconds?: number;
  ttftStdDevSeconds?: number;
  samples: number;
};

export type TurnModelTelemetry = {
  reasoningTokens?: number;
  ttftMs?: number;
  latencyMs?: number;
};

function finitePayloadNumber(
  payload: Record<string, unknown>,
  key: string,
): number | undefined {
  const value = payload[key];
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? value
    : undefined;
}

/** Pair timing and usage by their explicit Core round, never by event order. */
export function turnLatestModelTelemetry(
  turn: WebTurn,
  round?: number,
): TurnModelTelemetry | undefined {
  for (let index = turn.events.length - 1; index >= 0; index -= 1) {
    const event = turn.events[index];
    if (event.source !== "worker_activity" || event.payload.kind !== "model_response") continue;
    const usage = event.payload.usage;
    if (!usage || typeof usage !== "object") continue;
    const responseRound = finitePayloadNumber(event.payload, "round");
    if (round !== undefined && responseRound !== round) continue;
    const matchedRound = round ?? responseRound;
    let latencyMs: number | undefined;
    let ttftMs: number | undefined;
    if (matchedRound !== undefined) {
      for (const candidate of turn.events) {
        if (candidate.source !== "worker_activity" ||
            candidate.payload.kind !== "model_request_completed" ||
            finitePayloadNumber(candidate.payload, "round") !== matchedRound) continue;
        latencyMs = finitePayloadNumber(candidate.payload, "latency_ms");
        ttftMs = finitePayloadNumber(candidate.payload, "ttft_ms");
        break;
      }
    }
    return {
      reasoningTokens: finitePayloadNumber(usage as UsageStats, "reasoning_tokens"),
      latencyMs,
      ttftMs,
    };
  }
  return undefined;
}

/** Indexes `model_request_completed` events by round in one pass.
 *
 * Both telemetry helpers used to scan `turn.events` with `find` for every
 * model response, which is O(responses × events) per turn. Keeping the first
 * match per round preserves the previous `find` semantics for duplicated or
 * out-of-order rounds.
 */
export function completedModelEventsByRound(
  turn: WebTurn,
): Map<number, WebTurnEvent> {
  const completedByRound = new Map<number, WebTurnEvent>();
  for (const event of turn.events) {
    if (event.source !== "worker_activity") continue;
    if (event.payload.kind !== "model_request_completed") continue;
    const round = finitePayloadNumber(event.payload, "round");
    if (round === undefined || completedByRound.has(round)) continue;
    completedByRound.set(round, event);
  }
  return completedByRound;
}

/** Streaming Welford aggregation over completed model requests only. */
export function sessionModelTelemetry(session: Session): SessionModelTelemetry {
  const projection = session.model_telemetry;
  if (projection) {
    const result: SessionModelTelemetry = { samples: projection.samples };
    if (projection.tokens_per_second !== undefined) {
      result.tokensPerSecond = projection.tokens_per_second;
    }
    if (projection.ttft_mean_seconds !== undefined) {
      result.ttftMeanSeconds = projection.ttft_mean_seconds;
    }
    if (projection.ttft_std_dev_seconds !== undefined) {
      result.ttftStdDevSeconds = projection.ttft_std_dev_seconds;
    }
    return result;
  }
  let completionTokens = 0;
  let modelLatencyMs = 0;
  let samples = 0;
  let ttftMean = 0;
  let ttftM2 = 0;
  const resetAtMs = session.telemetry_reset_at_ms ?? undefined;
  for (const turn of session.turns) {
    const completedByRound = completedModelEventsByRound(turn);
    for (const response of turn.events) {
      if (resetAtMs !== undefined && response.created_at_ms < resetAtMs) continue;
      if (response.source !== "worker_activity" || response.payload.kind !== "model_response") continue;
      const round = finitePayloadNumber(response.payload, "round");
      if (round === undefined) continue;
      const usage = response.payload.usage;
      if (!usage || typeof usage !== "object") continue;
      const completed = completedByRound.get(round);
      if (!completed) continue;
      const latencyMs = finitePayloadNumber(completed.payload, "latency_ms");
      const outputTokens = finitePayloadNumber(usage as UsageStats, "completion_tokens");
      if (latencyMs !== undefined && latencyMs > 0 && outputTokens !== undefined) {
        completionTokens += outputTokens;
        modelLatencyMs += latencyMs;
      }
      const ttftMs = finitePayloadNumber(completed.payload, "ttft_ms");
      if (ttftMs !== undefined) {
        samples += 1;
        const seconds = ttftMs / 1000;
        const delta = seconds - ttftMean;
        ttftMean += delta / samples;
        ttftM2 += delta * (seconds - ttftMean);
      }
    }
  }
  return {
    tokensPerSecond: modelLatencyMs > 0 ? completionTokens * 1000 / modelLatencyMs : undefined,
    ttftMeanSeconds: samples > 0 ? ttftMean : undefined,
    ttftStdDevSeconds: samples > 0 ? Math.sqrt(ttftM2 / samples) : undefined,
    samples,
  };
}

/** Chronological per-request samples used by the Session Insights sparklines.
 * Only the newest `MODEL_PULSE_LIMIT` requests are retained, so rendering a
 * long session keeps a fixed-size working set instead of materializing every
 * historical request just to draw a short curve. */
export type SessionModelPulse = {
  /** Tokens/sec for the last `MODEL_PULSE_LIMIT` completed requests. */
  tokensPerSecond: number[];
  /** TTFT seconds for the last `MODEL_PULSE_LIMIT` completed requests. */
  ttftSeconds: number[];
  /** Cache-hit percent for the last `MODEL_PULSE_LIMIT` completed requests. */
  cacheHitPercent: number[];
};

const MODEL_PULSE_LIMIT = 15;

type ModelPulseSample = {
  createdAtMs: number;
  eventId: string;
  tokensPerSecond?: number;
  ttftSeconds?: number;
  cacheHitPercent?: number;
};

function compareModelPulseSamples(
  left: ModelPulseSample,
  right: ModelPulseSample,
): number {
  return left.createdAtMs - right.createdAtMs || left.eventId.localeCompare(right.eventId);
}

/** Inserts in chronological order and drops the oldest sample beyond the
 * fixed window. The working set is always at most MODEL_PULSE_LIMIT entries. */
function retainRecentModelPulseSample(
  samples: ModelPulseSample[],
  sample: ModelPulseSample,
): void {
  let insertAt = samples.length;
  while (
    insertAt > 0 &&
    compareModelPulseSamples(samples[insertAt - 1], sample) > 0
  ) {
    insertAt -= 1;
  }
  samples.splice(insertAt, 0, sample);
  if (samples.length > MODEL_PULSE_LIMIT) samples.shift();
}

export function sessionModelPulse(session: Session): SessionModelPulse {
  const projection = session.model_telemetry;
  if (projection) {
    return {
      tokensPerSecond: projection.pulse.tokens_per_second,
      ttftSeconds: projection.pulse.ttft_seconds,
      cacheHitPercent: projection.pulse.cache_hit_percent,
    };
  }
  const resetAtMs = session.telemetry_reset_at_ms ?? undefined;
  const recent: ModelPulseSample[] = [];
  for (const turn of session.turns) {
    const completedByRound = completedModelEventsByRound(turn);
    for (const response of turn.events) {
      if (resetAtMs !== undefined && response.created_at_ms < resetAtMs) continue;
      if (response.source !== "worker_activity" || response.payload.kind !== "model_response") continue;
      const round = finitePayloadNumber(response.payload, "round");
      if (round === undefined) continue;
      const usage = response.payload.usage;
      if (!usage || typeof usage !== "object") continue;
      const completed = completedByRound.get(round);
      if (!completed) continue;
      const latencyMs = finitePayloadNumber(completed.payload, "latency_ms");
      const outputTokens = finitePayloadNumber(usage as UsageStats, "completion_tokens");
      const ttftMs = finitePayloadNumber(completed.payload, "ttft_ms");
      const promptTokens = finitePayloadNumber(usage as UsageStats, "prompt_tokens");
      const cachedTokens = finitePayloadNumber(usage as UsageStats, "cached_tokens");
      retainRecentModelPulseSample(recent, {
        createdAtMs: response.created_at_ms,
        eventId: response.event_id,
        tokensPerSecond:
          latencyMs !== undefined && latencyMs > 0 && outputTokens !== undefined
            ? outputTokens * 1000 / latencyMs
            : undefined,
        ttftSeconds: ttftMs === undefined ? undefined : ttftMs / 1000,
        cacheHitPercent:
          promptTokens !== undefined && promptTokens > 0 && cachedTokens !== undefined
            ? Math.min(100, Math.max(0, (cachedTokens * 100) / promptTokens))
            : undefined,
      });
    }
  }
  return {
    tokensPerSecond: recent
      .map((sample) => sample.tokensPerSecond)
      .filter((value): value is number => value !== undefined),
    ttftSeconds: recent
      .map((sample) => sample.ttftSeconds)
      .filter((value): value is number => value !== undefined),
    cacheHitPercent: recent
      .map((sample) => sample.cacheHitPercent)
      .filter((value): value is number => value !== undefined),
  };
}

export type ActiveModelRetryStatus = {
  kind:
    | "network-error"
    | "response-timeout"
    | "rate-limited"
    | "service-error"
    | "retrying";
  label: string;
  progress?: string;
  detail: string;
  startedAtMs?: number;
};

type ModelSystemRetryDisplay = Pick<
  ActiveModelRetryStatus,
  "kind" | "label"
> & {
  summary: string;
};

function modelSystemRetryDisplay(error: string): ModelSystemRetryDisplay {
  const normalized = error.toLowerCase();
  // Read the class Core wrote into the canonical error header first; the text
  // fallbacks below only cover records written before the header existed.
  const { class: errorClass } = parseModelError(error);
  if (errorClass === "timeout") {
    return {
      kind: "response-timeout",
      label: t("retry.responseTimeout"),
      summary: t("retry.responseTimeoutSummary"),
    };
  }
  if (errorClass === "rate_limited" || errorClass === "quota") {
    return {
      kind: "rate-limited",
      label: t("retry.rateLimited"),
      summary: t("retry.rateLimitedSummary"),
    };
  }
  if (errorClass === "transport") {
    return {
      kind: "network-error",
      label: t("retry.networkError"),
      summary: t("retry.networkErrorSummary"),
    };
  }
  if (errorClass === "overloaded" || errorClass === "server_error") {
    return {
      kind: "service-error",
      label: t("retry.upstreamError"),
      summary: t("retry.upstreamErrorSummary"),
    };
  }
  if (
    normalized.startsWith("model_timeout") ||
    normalized.includes("operation timed out") ||
    normalized.includes("curl: (28)")
  ) {
    return {
      kind: "response-timeout",
      label: t("retry.responseTimeout"),
      summary: t("retry.responseTimeoutSummary"),
    };
  }
  if (normalized.startsWith("model_http_429")) {
    return {
      kind: "rate-limited",
      label: t("retry.rateLimited"),
      summary: t("retry.rateLimitedSummary"),
    };
  }
  if (/^model_http_(408|409|425|5\d\d)/.test(normalized)) {
    return {
      kind: "service-error",
      label: t("retry.upstreamError"),
      summary: t("retry.upstreamErrorSummary"),
    };
  }
  if (
    normalized.startsWith("model_network_error") ||
    normalized.startsWith("curl_failed") ||
    normalized.includes("curl:") ||
    normalized.includes("http2 framing") ||
    normalized.includes("connection reset") ||
    normalized.includes("could not resolve host")
  ) {
    return {
      kind: "network-error",
      label: t("retry.networkError"),
      summary: t("retry.networkErrorSummary"),
    };
  }
  return {
    kind: "service-error",
    label: t("retry.serviceError"),
    summary: t("retry.serviceErrorSummary"),
  };
}

function retryProgress(payload: Record<string, unknown>): string | undefined {
  const attempt =
    typeof payload.attempt === "number" ? payload.attempt : undefined;
  const maxAttempts =
    typeof payload.max_attempts === "number" ? payload.max_attempts : undefined;
  if (attempt === undefined) return undefined;
  return maxAttempts === undefined
    ? t("retry.attempt", { attempt })
    : `${attempt}/${maxAttempts}`;
}

export function activeModelRetryStatus(
  turn: WebTurn,
): ActiveModelRetryStatus | null {
  if (turn.state !== "working") return null;

  let status: ActiveModelRetryStatus | null = null;
  for (const event of turn.events) {
    if (event.source === "worker_activity") {
      const kind = event.payload.kind;
      if (kind === "model_response" || kind === "model_request_completed") {
        // `model_request_completed` 只在请求成功（Ok）路径发射（带 ttft），
        // 是「模型已正常返回」的最早信号；解析响应到达同理。两者都说明重试
        // 等待已结束，必须立刻清掉胶囊——否则被压缩抑制的响应轮（不发光
        // `model_response` 活动）会让错误胶囊一直挂到下一轮请求。
        status = null;
        continue;
      }
      if (kind === "model_request") {
        // A protocol-repair retry IS the following model request: keep the
        // repair status visible while that (often long) wait runs, and clear
        // it only when a response or a newer failure supersedes it. Transport
        // `model_retry` status still clears on the next request as before.
        if (status?.kind !== "retrying") {
          status = null;
        }
        continue;
      }
      if (kind !== "model_retry") continue;

      const progress = retryProgress(event.payload);
      const error =
        typeof event.payload.error === "string"
          ? event.payload.error.trim()
          : "";
      const display = modelSystemRetryDisplay(error);
      const delayMs =
        typeof event.payload.delay_ms === "number"
          ? event.payload.delay_ms
          : undefined;
      const detail = [
        display.summary,
        progress ? t("retry.progressLabel", { progress }) : "",
        delayMs !== undefined
          ? t("retry.nextAttemptIn", { seconds: Math.ceil(delayMs / 1000) })
          : "",
        error ? t("retry.errorDetail", { error }) : "",
      ]
        .filter(Boolean)
        .join("\n\n");
      status = {
        kind: display.kind,
        label: display.label,
        progress,
        detail,
        startedAtMs: event.created_at_ms,
      };
      continue;
    }

    if (event.source !== "core_topic") continue;
    const topic = event.payload as unknown as CoreTopicEvent;
    if (topic.topic?.name === "core.model.response") {
      // 流式内容/最终答案开始到达：即使该轮解析响应被压缩抑制（不发光
      // model_response 活动），这也是「模型已正常返回」的权威信号。
      status = null;
      continue;
    }
    if (topic.topic?.name === "core.model.preview") {
      // 流式预览是「模型正在响应」的最早信号：thinking/responding 阶段、
      // 首 token 计时、已计词或正文可见——重试与协议修复的等待此时都已
      // 结束，胶囊必须立刻清掉（否则 thinking 先行的响应会挂着错误胶囊
      // 直到整轮完成）。失败尝试的尾部预览也可能携带部分输出，但其后
      // 的 model_retry 事件会按时间序重新立起胶囊。
      const preview = topic.payload as Record<string, unknown>;
      const previewResponse = preview.response as { text?: unknown } | undefined;
      const responding =
        preview.stream_phase === "thinking" ||
        preview.stream_phase === "responding" ||
        typeof preview.ttft_ms === "number" ||
        (typeof preview.thinking_words === "number" && preview.thinking_words > 0) ||
        (typeof previewResponse?.text === "string" && previewResponse.text.trim().length > 0);
      if (responding) status = null;
      continue;
    }
    if (topic.topic?.name !== "core.model.repair") continue;

    const progress = retryProgress(topic.payload);
    status = {
      kind: "retrying",
      label: t("retry.retryingLabel"),
      progress,
      detail: [
        t("retry.repairIntro"),
        progress ? t("retry.repairProgress", { progress }) : "",
        protocolRepairDisplayReason(topic.payload),
      ]
        .filter(Boolean)
        .join("\n\n"),
    };
  }
  return status;
}

export function activityFromTopic(event: CoreTopicEvent): Activity | null {
  const payload = event.payload;
  const label = (value: unknown) => (typeof value === "string" ? value : "");
  switch (event.topic.name) {
    case "core.external.reply.recorded": {
      const { channel, phase } = payload;
      if ((channel !== "feishu" && channel !== "http") || (phase !== "progress" && phase !== "final")) return null;
      return {
        id: clientId(), sessionId: event.session_id, kind: "external_reply_notice",
        externalReply: { channel, phase }, title: "", tone: "notice", createdAt: Date.now(),
      };
    }
    case "core.diagram.published":
      return isArtifactId(payload.id) ? {
        id: clientId(), sessionId: event.session_id, kind: "published_diagram", artifactId: payload.id,
        title: "", tone: "notice", createdAt: Date.now(),
      } : null;
    case "core.model.response": {
      const finalAnswer = label(payload.final_answer).trim();
      if (finalAnswer && payload.runtime_phase !== "toolgen") return null;
      const freeTalk = label(payload.free_talk);
      const progress = label(payload.progress);
      const detail = [freeTalk, progress]
        .filter((text) => text.trim())
        .join("\n\n");
      return detail
        ? {
            id: clientId(),
            sessionId: event.session_id,
            tone: "thinking",
            kind: "free_talk",
            title: "",
            detail,
            createdAt: Date.now(),
          }
        : null;
    }
    case "core.model.repair":
      return null;
    case "core.action": {
      const action = label(payload.action) || "action";
      if (action === "task_finished" || action === "turn_finished" || action === "external_reply") return null;
      const status = label(payload.status) || label(payload.event) || "running";
      const statusText = humanizeToolStatus(status);
      const input =
        payload.input && typeof payload.input === "object"
          ? (payload.input as Record<string, unknown>)
          : undefined;
      const kind =
        payload.kind && typeof payload.kind === "object"
          ? (payload.kind as Record<string, unknown>)
          : undefined;
      const redactedInput = redactSensitiveToolValue("", input);
      const toolMode =
        typeof kind?.mode === "string"
          ? kind.mode
          : // Legacy polling record without a kind projection.
            typeof input?.loop_cmd === "string"
            ? "poll"
            : typeof input?.repeat === "number"
              ? "repeat"
              : undefined;
      const localShellAction =
        action === "run_bash" || action === "run_powershell";
      const command = localShellAction
        ? [input?.cmd, input?.loop_cmd, kind?.command].find(
            (value): value is string =>
              typeof value === "string" && value.trim().length > 0,
          )
        : undefined;
      const numericKindValue = (name: string) =>
        typeof kind?.[name] === "number" && Number.isFinite(kind[name])
          ? (kind[name] as number)
          : undefined;
      const detail = command ? "" : formatToolArguments(input);
      // Built-in system tools (timer, memo, mailbox, memory, compression) keep
      // their structured redacted input for the banner parameter disclosure.
      const presentations = {
        timer: timerPresentation(action, redactedInput),
        mailbox: mailboxPresentation(action, redactedInput),
        memory_search: memorySearchPresentation(action, redactedInput),
        self_tool: selfToolPresentation(action, redactedInput),
        memo: memoPresentation(action, redactedInput),
        wait_event: waitEventPresentation(action, redactedInput),
      };
      const banner = builtInToolBanner(action, redactedInput, presentations);
      return {
        id: clientId(),
        sessionId: event.session_id,
        tone: "action",
        title: `${toolActivityDisplayName(action, toolMode)} · ${statusText}`,
        tool_name: action,
        ...presentations,
        readfile: readFilePresentation(action, redactedInput),
        run_bash_edit: runBashEditPresentation(action, redactedInput),
        edits: fileEditsPresentation(payload.edits),
        tool_status: status,
        tool_mode: toolMode,
        elapsed_ms:
          typeof payload.elapsed_ms === "number"
            ? payload.elapsed_ms
            : undefined,
        tool_output_bytes:
          typeof payload.tool_output_bytes === "number" &&
          Number.isFinite(payload.tool_output_bytes)
            ? payload.tool_output_bytes
            : undefined,
        result_preview:
          typeof payload.tool_output_preview === "string" &&
          payload.tool_output_preview.trim().length > 0
            ? payload.tool_output_preview
            : undefined,
        timeout_ms: numericKindValue("timeout_ms"),
        repeat: repeatPresentation(kind?.repeat ?? input?.repeat, input),
        // Legacy polling records only.
        loop_timeout_ms: numericKindValue("loop_timeout_ms"),
        interval_ms: numericKindValue("interval_ms"),
        pid:
          typeof payload.pid === "number" && Number.isFinite(payload.pid)
            ? payload.pid
            : undefined,
        execution_started:
          payload.event === "execution_start" || payload.event === "finish",
        banner,
        tool_input: banner && isRecordValue(redactedInput) ? redactedInput : undefined,
        detail,
        code: command ? redactSensitiveDisplayText(command) : undefined,
        code_language: command
          ? action === "run_powershell"
            ? "powershell"
            : "bash"
          : undefined,
        createdAt: Date.now(),
      };
    }
    case CORE_CONTEXT_COMPRESS_TOPIC:
    case LEGACY_CORE_CONTEXT_COMPACT_TOPIC: {
      if (payload.phase === "requested") {
        return {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          kind: "context_compress",
          title: "Context compressing",
          compact_phase: "requested",
          estimated_prompt_tokens:
            typeof payload.estimated_prompt_tokens === "number"
              ? payload.estimated_prompt_tokens
              : undefined,
          detail: "",
          createdAt: Date.now(),
        };
      }
      if (payload.phase === "provider_fallback") {
        return {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          kind: "context_compress",
          compact_phase: "provider_fallback",
          title: "Native compaction unavailable",
          fallback_reason: typeof payload.reason === "string" ? payload.reason : undefined,
          detail: "",
          createdAt: Date.now(),
        };
      }
      const before =
        typeof payload.estimated_before_tokens === "number"
          ? payload.estimated_before_tokens
          : undefined;
      const after =
        typeof payload.estimated_after_tokens === "number"
          ? payload.estimated_after_tokens
          : undefined;
      const textBefore =
        typeof payload.estimated_text_before_tokens === "number"
          ? payload.estimated_text_before_tokens
          : undefined;
      const textAfter =
        typeof payload.estimated_text_after_tokens === "number"
          ? payload.estimated_text_after_tokens
          : undefined;
      const nativeBefore =
        typeof payload.estimated_native_before_tokens === "number"
          ? payload.estimated_native_before_tokens
          : undefined;
      const nativeAfter =
        typeof payload.estimated_native_after_tokens === "number"
          ? payload.estimated_native_after_tokens
          : undefined;
      return {
        id: clientId(),
        sessionId: event.session_id,
        tone: "notice",
        kind: "context_compress",
        compact_phase: "completed",
        title: "Conversation compressed",
        detail: `Conversation compression ${before ?? "?"} tokens → ${after ?? "?"} tokens`,
        before_tokens: before,
        after_tokens: after,
        text_before_tokens: textBefore,
        text_after_tokens: textAfter,
        native_before_tokens: nativeBefore,
        native_after_tokens: nativeAfter,
        createdAt: Date.now(),
      };
    }
    case "core.toolgen": {
      const phase = label(payload.phase);
      const tool =
        payload.tool && typeof payload.tool === "object"
          ? (payload.tool as Record<string, unknown>)
          : undefined;
      const toolName = tool ? label(tool.name) : "";
      const retrospect = label(payload.retrospect);
      const error = label(payload.error);
      const title =
        phase === "published"
          ? t("tools.generatedTool", { name: toolName || t("tools.reusableTool") })
          : phase === "started"
            ? t("tools.evaluating")
            : t("tools.generateFailed");
      return {
        id: clientId(),
        sessionId: event.session_id,
        tone:
          phase === "published" || phase === "started" ? "notice" : "warning",
        kind: "toolgen",
        toolgen_phase: phase,
        title,
        detail: error || retrospect,
        createdAt: Date.now(),
      };
    }
    case "core.work_instruction_load":
      return null;
    case "core.memo": {
      const op = label(payload.op) || "updated";
      if (op === "force_deleted") {
        return {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          kind: "memo_notice",
          title: "memo forcibly deleted by runtime",
          detail: "",
          createdAt: Date.now(),
        };
      }
      if (op === "stops_finish") {
        return {
          id: clientId(),
          sessionId: event.session_id,
          tone: "notice",
          kind: "memo_notice",
          title: "memo stops finish",
          detail: label(payload.text),
          createdAt: Date.now(),
        };
      }
      return {
        id: clientId(),
        sessionId: event.session_id,
        tone: "notice",
        kind: "memo_notice",
        title: `memo ${op}`,
        detail: op === "deleted" ? "" : redactSensitiveDisplayText(label(payload.text)),
        createdAt: Date.now(),
      };
    }
    default:
      return null;
  }
}

// core.memo reports the actual transition (a requested create can update an
// existing memo). Fold only the matching display copy, never state or guards.
// A truncated history with no banner must still show its standalone notice.
type TimelineActivity = { event: WebTurnEvent; activity: Activity | null };
export function isMemoBannerEcho(previous: TimelineActivity | undefined, item: TimelineActivity) {
  if (item.activity?.kind !== "memo_notice" || item.event.source !== "core_topic") return false;
  const action = previous?.activity;
  if (!action?.memo || !action.banner || previous?.event.source !== "core_topic" ||
      (action.tool_status !== "completed" && action.tool_status !== "running")) return false;
  const source = previous.event.payload as unknown as CoreTopicEvent;
  const notice = item.event.payload as unknown as CoreTopicEvent;
  if (source.topic.name !== "core.action" || notice.topic.name !== "core.memo" ||
      source.session_id !== notice.session_id || source.context_id !== notice.context_id ||
      source.worker_id !== notice.worker_id) return false;
  const { op, text } = notice.payload;
  if (action.memo.kind === "delete") return op === "deleted" && text == null;
  return (op === "created" || op === "updated") && typeof text === "string" &&
    action.memo.text.trim() === item.activity.detail?.trim();
}

/**
 * Expand one authoritative topic into its ordered presentation activities.
 * A memo-blocked finish contains both model-authored assistant text and a memo
 * notice. Keep them as two ordinary activity objects instead of a hybrid row
 * with hand-copied typography.
 */
export function activitiesFromTopic(event: CoreTopicEvent): Activity[] {
  const activity = activityFromTopic(event);
  if (event.topic.name !== "core.memo" || event.payload.op !== "stops_finish")
    return activity ? [activity] : [];
  const summary =
    typeof event.payload.summary === "string" ? event.payload.summary.trim() : "";
  return [
    ...(summary
      ? [{
          id: clientId(),
          sessionId: event.session_id,
          tone: "thinking" as const,
          kind: "free_talk" as const,
          title: "",
          detail: summary,
          createdAt: Date.now(),
        }]
      : []),
    ...(activity ? [activity] : []),
  ];
}

export function hasOnlyFreeTalkActivity(
  activities: Activity[],
  decisionCount: number,
) {
  return (
    activities.length > 0 &&
    activities.every((activity) => activity.tone === "thinking") &&
    decisionCount === 0
  );
}

function repeatPresentation(
  kindRepeat: unknown,
  input: Record<string, unknown> | undefined,
): import("./protocol").BashRepeatPresentation | undefined {
  // Authoritative projection from the host kind payload.
  if (kindRepeat && typeof kindRepeat === "object") {
    const repeat = kindRepeat as Record<string, unknown>;
    const maxAttempts = repeat.max_attempts;
    const intervalMs = repeat.interval_ms;
    if (typeof maxAttempts !== "number" || typeof intervalMs !== "number")
      return undefined;
    const until =
      repeat.until && typeof repeat.until === "object"
        ? (repeat.until as Record<string, unknown>)
        : undefined;
    return until
      ? { max_attempts: maxAttempts, interval_ms: intervalMs, until }
      : { max_attempts: maxAttempts, interval_ms: intervalMs };
  }
  // Fallback for records that only carry the raw model input.
  if (
    input &&
    typeof input.repeat === "number" &&
    typeof input.interval_ms === "number"
  ) {
    const until =
      input.until && typeof input.until === "object"
        ? (input.until as Record<string, unknown>)
        : undefined;
    return until
      ? { max_attempts: input.repeat, interval_ms: input.interval_ms, until }
      : { max_attempts: input.repeat, interval_ms: input.interval_ms };
  }
  return undefined;
}

export function toolActivityDisplayName(name: string, mode?: string) {
  if (
    (name === "run_bash" || name === "run_powershell") &&
    (mode === "repeat" || mode === "poll")
  )
    return "Repeat";
  return toolDisplayName(name);
}

export function toolDisplayName(name: string) {
  if (name === "run_bash") return "Bash";
  if (name === "run_powershell") return "PowerShell";
  if (name === "memmgr") return "MemMgr";
  if (name === "capmgr") return "CapMgr";
  if (name === "self_tool") return "Self Tool";
  if (name === "timer_after" || name === "timer_every" || name === "timer_on" || name === "timer_cancel") return "Timer";
  if (name === "wait_event") return t("tools.waitEventAction");
  return name;
}

function isRecordValue(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function formatToolArguments(input: Record<string, unknown> | undefined) {
  if (!input) return "";
  return Object.entries(input)
    .map(
      ([key, value]) =>
        `${key}=${formatToolValue(redactSensitiveToolValue(key, value))}`,
    )
    .join(" ");
}

function isSensitiveToolKey(key: string) {
  return /^(?:authorization|x-[\w-]*(?:token|key)|(?:[\w-]+[-_])?(?:api[-_]?key|access[-_]?token|refresh[-_]?token|auth[-_]?token|token|secret|password|credential|gwtoken))$/i.test(
    key,
  );
}

function redactSensitiveToolValue(key: string, value: unknown): unknown {
  if (isSensitiveToolKey(key)) return "****";
  if (Array.isArray(value))
    return value.map((item) => redactSensitiveToolValue("", item));
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>).map(
        ([nestedKey, nestedValue]) => [
          nestedKey,
          redactSensitiveToolValue(nestedKey, nestedValue),
        ],
      ),
    );
  }
  return typeof value === "string" ? redactSensitiveDisplayText(value) : value;
}

export function redactSensitiveDisplayText(text: string) {
  const sensitiveName =
    "authorization|x-[\\w-]*(?:token|key)|(?:[\\w-]+[-_])?(?:api[-_]?key|access[-_]?token|refresh[-_]?token|auth[-_]?token|token|secret|password|credential|gwtoken)";
  const quotedHeader = new RegExp(
    `(["'])(${sensitiveName})(\\s*[:=]\\s*)(?:bearer\\s+)?[^"']+\\1`,
    "gi",
  );
  const quotedAssignment = new RegExp(
    `\\b(${sensitiveName})\\b(\\s*[:=]\\s*)(["'])(?:bearer\\s+)?[^"']+\\3`,
    "gi",
  );
  const sensitiveAssignment = new RegExp(
    `\\b(${sensitiveName})\\b(\\s*[:=]\\s*)(?:bearer\\s+)?([^\\s"'\`;|&]+)`,
    "gi",
  );
  const sensitiveFlag =
    /(--(?:api[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|token|secret|password|credential)\s+)(["']?)([^\s"'`;|&]+)(["']?)/gi;
  return text
    .replace(
      quotedHeader,
      (_match, quote: string, key: string, separator: string) =>
        `${quote}${key}${separator}****${quote}`,
    )
    .replace(
      quotedAssignment,
      (_match, key: string, separator: string, quote: string) =>
        `${key}${separator}${quote}****${quote}`,
    )
    .replace(
      sensitiveAssignment,
      (_match, key: string, separator: string) => `${key}${separator}****`,
    )
    .replace(
      sensitiveFlag,
      (_match, flag: string, quote: string) => `${flag}${quote}****${quote}`,
    );
}

function formatToolValue(value: unknown): string {
  if (typeof value === "string") return JSON.stringify(value);
  if (value === null || typeof value === "boolean" || typeof value === "number")
    return String(value);
  return JSON.stringify(value);
}

export function requestDecision(
  event: CoreTopicEvent,
  turnId?: string | null,
): Decision | null {
  if (
    event.state.name !== "waiting_user" &&
    event.state.name !== "waiting_user_with_timeout"
  )
    return null;
  const payload = event.payload;
  const request =
    payload.request && typeof payload.request === "object"
      ? (payload.request as Record<string, unknown>)
      : {};
  const isLongRunningCommand =
    event.topic.name === "core.user.long_running_command.request";
  const workInstructionFiles = Array.isArray(request.file_names)
    ? request.file_names.filter(
        (name): name is string => typeof name === "string",
      )
    : [];
  const detail =
    isLongRunningCommand && typeof request.command === "string"
      ? formatLongRunningCommandDecision(request)
      : typeof request.command === "string"
        ? request.command
        : workInstructionFiles.length > 0
          ? `Load ${workInstructionFiles.join(", ")} from ${typeof request.directory === "string" ? request.directory : "this workspace"}?`
          : typeof request.message === "string"
            ? request.message
            : typeof payload.kind === "string"
              ? payload.kind
              : "Timem needs your decision before it can continue.";
  return {
    event,
    turnId: turnId ?? undefined,
    title: isLongRunningCommand ? "Long-running command" : event.topic.name === ENDPOINT_DECISION_REQUEST
      ? t("endpoints.confirmWrite") : "Decision required",
    detail,
  };
}

function formatLongRunningCommandDecision(
  request: Record<string, unknown>,
): string {
  const elapsed =
    typeof request.elapsed_ms === "number" &&
    Number.isFinite(request.elapsed_ms)
      ? formatDecisionDuration(request.elapsed_ms)
      : "an extended period";
  const timeout =
    typeof request.timeout_ms === "number" &&
    Number.isFinite(request.timeout_ms)
      ? `; timeout is ${formatDecisionDuration(request.timeout_ms)}`
      : "";
  return `The command has been running for ${elapsed}${timeout}.\nCommand: ${request.command}`;
}

function formatDecisionDuration(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return `${seconds}s`;
  return `${Math.floor(seconds / 60)}m${String(seconds % 60).padStart(2, "0")}s`;
}

// 按需拉取的 turns（Host 发送时刻的快照）到达时，流式输出可能已通过
// turn_started/turn_updated 事件把更新的 live turn 投影到了 UI。命令响应与语义
// 事件不是同一通道，顺序没有保证；整体替换会让正在阅读的流式内容"倒退"
// （文本变短、状态回退）。以响应为基底，但 live turn（working / 取消中 / 活动中）
// 保留客户端已收到的更新版本。非 live 的历史 turn 以 Host 响应为准。
export function mergeLoadedSessionTurns(
  session: Session,
  loadedTurns: WebTurn[],
): Session {
  const liveIds = new Set<string>();
  if (session.active_turn_id) liveIds.add(session.active_turn_id);
  if (session.cancelling_turn_id) liveIds.add(session.cancelling_turn_id);
  const keepTurns = new Map<string, WebTurn>();
  for (const turn of session.turns) {
    // Live: the client copy is ahead of the snapshot. Terminal: turn state is
    // monotonic (same rule as upsertTurn) — a stale working copy from the
    // snapshot must not reopen a turn the user already saw finish.
    const terminal =
      turn.state === "finished" || turn.state === "completed" || !!turn.completion;
    if (terminal || turn.state === "working" || liveIds.has(turn.turn_id))
      keepTurns.set(turn.turn_id, turn);
  }
  if (keepTurns.size === 0) {
    return { ...session, turns: loadedTurns, turns_omitted: false };
  }
  const merged = loadedTurns.map((turn) => keepTurns.get(turn.turn_id) ?? turn);
  const carried = new Set(loadedTurns.map((turn) => turn.turn_id));
  // A live turn that started after the Host snapshot was taken is appended in
  // its authoritative creation order (trimTurns in the caller bounds history).
  for (const turn of keepTurns.values()) {
    if (!carried.has(turn.turn_id)) merged.push(turn);
  }
  return { ...session, turns: trimTurns(merged), turns_omitted: false };
}
