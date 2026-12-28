// Browser-local memory for the question dock's fold state, per Agent. Pure
// presentation convenience like the queue panel's collapse: a fold is a UI
// choice, never business state, and the dock's contents are rebuilt from the
// Host snapshot on every load. Bounded and tolerant of malformed storage.

export const DOCK_FOLD_STORAGE_KEY = "timem-web-dock-fold-v1";

const MAX_FOLD_SESSIONS = 64;

export type DockFoldStore = {
  folded: string[];
  manual: string[];
  /** Per Agent, the working turn whose queue already auto-folded the dock.
   * Kept apart from `manual` so a reload can tell an automatic fold (undone
   * when the queue drains) from the user's own (kept until they unfold).
   * Independent of `folded`: it outlives the unfold, so the same turn never
   * auto-folds twice even across a reload. Cleared when the turn changes. */
  autoTurn: Record<string, string>;
  /** Per Agent, the working turn in which the user toggled the fold themselves.
   * Their decision wins for the rest of that turn: no automatic fold or
   * unfold touches the dock until the next turn. Cleared when the turn changes. */
  manualTurn: Record<string, string>;
};

function parseIds(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const ids: string[] = [];
  for (const id of value) {
    if (typeof id !== "string" || id.length === 0 || ids.includes(id)) continue;
    ids.push(id);
    if (ids.length >= MAX_FOLD_SESSIONS) break;
  }
  return ids;
}

/** Reads the remembered fold; anything malformed yields an empty memory. */
const EMPTY: DockFoldStore = { folded: [], manual: [], autoTurn: {}, manualTurn: {} };

/** Per-Agent turn keys; malformed entries are dropped, at most MAX_FOLD_SESSIONS kept. */
function parseTurnMarks(value: unknown): Record<string, string> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return {};
  const marks: Record<string, string> = {};
  for (const [sessionId, turnKey] of Object.entries(value as Record<string, unknown>)) {
    if (!sessionId || typeof turnKey !== "string" || !turnKey) continue;
    marks[sessionId] = turnKey;
    if (Object.keys(marks).length >= MAX_FOLD_SESSIONS) break;
  }
  return marks;
}

/** Reads the remembered fold; anything malformed yields an empty memory. */
export function readDockFold(): DockFoldStore {
  if (typeof window === "undefined") return EMPTY;
  try {
    const raw = window.localStorage.getItem(DOCK_FOLD_STORAGE_KEY);
    if (!raw) return EMPTY;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return EMPTY;
    const { folded, manual, autoTurn, manualTurn } = parsed as {
      folded?: unknown; manual?: unknown; autoTurn?: unknown; manualTurn?: unknown;
    };
    const storedFolded = parseIds(folded);
    // A manual fold is necessarily folded now; the turn marks are not tied to
    // the current fold and survive on their own.
    const manualIds = parseIds(manual).filter((id) => storedFolded.includes(id));
    const autoTurnMarks = parseTurnMarks(autoTurn);
    // An automatic fold is only remembered together with the turn that made
    // it (that is what lets a drained queue undo it after a reload). A fold
    // without a source and without a manual mark is stale data: drop it, or
    // the dock would stay folded with nothing left to unfold it.
    const foldedIds = storedFolded.filter((id) => manualIds.includes(id) || !!autoTurnMarks[id]);
    return { folded: foldedIds, manual: manualIds, autoTurn: autoTurnMarks, manualTurn: parseTurnMarks(manualTurn) };
  } catch {
    return EMPTY;
  }
}

/** Agents whose fold memory survives this write, most important first. */
function keptFoldSessionIds(
  folded: readonly string[],
  manual: ReadonlySet<string>,
  autoTurn: Readonly<Record<string, string>>,
  manualTurn: Readonly<Record<string, string>>,
  activeSessionId: string | undefined,
): Set<string> {
  const keep = new Set<string>();
  const add = (id: string | undefined): boolean => {
    if (!id || keep.has(id)) return false;
    keep.add(id);
    return true;
  };
  // The active Agent is never evicted; the rest follow insertion order until
  // the limit is reached.
  add(activeSessionId);
  for (const ids of [folded, Object.keys(autoTurn), Object.keys(manualTurn)]) {
    for (const id of ids) {
      if (keep.size >= MAX_FOLD_SESSIONS) return keep;
      add(id);
    }
  }
  return keep;
}

export function writeDockFold(
  folded: ReadonlySet<string>,
  manual: ReadonlySet<string>,
  autoTurn: Readonly<Record<string, string>>,
  manualTurn: Readonly<Record<string, string>>,
  activeSessionId?: string,
): void {
  if (typeof window === "undefined") return;
  try {
    // Eviction is atomic across the three lists: a kept automatic fold keeps
    // the turn that made it, and an evicted Agent loses its fold and marks
    // together, so the invariant "every non-manual fold has a source" holds.
    const keep = keptFoldSessionIds([...folded], manual, autoTurn, manualTurn, activeSessionId);
    const manualIds = [...manual].filter((id) => folded.has(id) && keep.has(id));
    // `keep` is already bounded; a kept fold must have its source unless it
    // is the user's own.
    const foldedIds = [...folded].filter((id) => keep.has(id) && (manualIds.includes(id) || !!autoTurn[id]));
    const keepMark = (marks: Readonly<Record<string, string>>): Record<string, string> => {
      const kept: Record<string, string> = {};
      for (const [sessionId, turnKey] of Object.entries(marks)) {
        if (!turnKey || !keep.has(sessionId) || Object.keys(kept).length >= MAX_FOLD_SESSIONS) continue;
        kept[sessionId] = turnKey;
      }
      return kept;
    };
    window.localStorage.setItem(DOCK_FOLD_STORAGE_KEY, JSON.stringify({ folded: foldedIds, manual: manualIds, autoTurn: keepMark(autoTurn), manualTurn: keepMark(manualTurn) }));
  } catch {
    // Storage may be unavailable (private mode, quota); the fold still works for this page.
  }
}
