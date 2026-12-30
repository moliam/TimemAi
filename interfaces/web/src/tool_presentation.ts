import type { StringKey } from "./i18n";
// Interface-only summaries derived from structured, already-redacted inputs.
// Never parse the human-readable argument string or infer execution outcomes.
export type FileSelector = { line_nr: number } | { byte_nr: number } | { match: string };
export type ReadFilePresentation = {
  path: string;
  starter?: FileSelector;
  ender?: FileSelector;
  tail: boolean;
  encoding?: string;
};
export type RunBashEditPresentation = { paths: string[] };
export type MemorySearchPresentation =
  | { kind: "search"; source: "raw_chat" | "scratch"; query: string }
  | { kind: "sql"; source: "durable" | "raw_chat" };
export type SelfToolPresentation =
  | { kind: "path" | "params" | "cwd" }
  | { kind: "change_cwd"; path: string };

const record = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === "object" && !Array.isArray(value);
const integer = (value: unknown, min: number) =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= min;
function selector(value: unknown): value is FileSelector {
  if (!record(value) || Object.keys(value).length !== 1) return false;
  return ("line_nr" in value && integer(value.line_nr, 1)) ||
    ("byte_nr" in value && integer(value.byte_nr, 0)) ||
    ("match" in value && typeof value.match === "string" && value.match.length > 0);
}

export function readFilePresentation(action: string, input: unknown): ReadFilePresentation | undefined {
  if (action !== "readfile" || !record(input) || typeof input.path !== "string" || !input.path.trim()) return;
  // max_bytes is retained only for historical activity compatibility. It is an
  // internal read budget, not useful primary-row information.
  const known = new Set(["path", "starter", "ender", "max_bytes", "tail_out", "encoding"]);
  // Unknown or malformed fields stay visible through the generic fallback.
  if (Object.keys(input).some(key => !known.has(key))) return;
  if (input.max_bytes !== undefined && (typeof input.max_bytes !== "number" || !integer(input.max_bytes, 1) || input.max_bytes > 32768)) return;
  if (input.starter !== undefined && !selector(input.starter)) return;
  if (input.ender !== undefined && !selector(input.ender)) return;
  if (input.tail_out !== undefined && typeof input.tail_out !== "boolean") return;
  if (input.encoding !== undefined && (typeof input.encoding !== "string" || !input.encoding.trim())) return;
  const starter = input.starter as FileSelector | undefined;
  const ender = input.ender as FileSelector | undefined;
  // Do not reorder an invalid range into a plausible successful read.
  if (starter && ender && (("line_nr" in starter && "line_nr" in ender && starter.line_nr > ender.line_nr) ||
    ("byte_nr" in starter && "byte_nr" in ender && starter.byte_nr > ender.byte_nr))) return;
  return { path: input.path, starter, ender, tail: input.tail_out === true,
    encoding: input.encoding as string | undefined };
}


export function runBashEditPresentation(
  action: string,
  input: unknown,
): RunBashEditPresentation | undefined {
  if (action !== "run_bash" || !record(input)) return;
  const paths = normalizeEditPaths(input.edit);
  if (!paths || paths.length === 0 || paths.some(path => !path.trim())) return;
  return { paths: paths.map(path => path.trim()) };
}

// The model sometimes stringify-declares the whole array (edit: "[]") or
// passes a single bare path. Parse the same shapes the runtime's
// json_string_list accepts, so a degenerate empty form never renders the call
// as an edit command with a path literally named "[]".
function normalizeEditPaths(edit: unknown): string[] | undefined {
  const raw = typeof edit === "string"
    ? parseStringifiedEditPaths(edit)
    : Array.isArray(edit) && edit.every((item) => typeof item === "string")
      ? edit.map((item) => item.trim())
      : undefined;
  if (!raw) return undefined;
  // 用户反馈：遍历下来没有真实、可定位的文件，就当作空——不渲染 edit、
  // 不把调用当成 edit 命令。展示层无法访问文件系统，用可定位形态近似：
  // 绝对路径、~、./ ../、含分隔符，或带扩展名的相对路径。
  const locatable = raw.filter(isLocatablePathShape);
  return locatable.length > 0 ? locatable : undefined;
}

function parseStringifiedEditPaths(text: string): string[] | undefined {
  const trimmed = text.trim();
  if (!trimmed) return undefined;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (Array.isArray(parsed)) {
      if (!parsed.every((item) => typeof item === "string")) return undefined;
      return parsed.map((item) => item.trim());
    }
  } catch {
    // Plain path text, not JSON.
  }
  return [trimmed];
}

function isLocatablePathShape(path: string): boolean {
  if (!path) return false;
  return /^(?:[A-Za-z]:[\\/]|~(?:\/|\b)|\.{1,2}\/)/.test(path)
    || path.includes("/")
    || path.includes("\\")
    || /\.[^./\\]+(?:$|[\\/])/.test(path);
}


export function memorySearchPresentation(
  action: string,
  input: unknown,
): MemorySearchPresentation | undefined {
  if (action !== "memmgr" || !record(input)) return;
  if (input.op === "search" && (input.type === "raw_chat" || input.type === "scratch")
    && typeof input.search_text === "string") {
    const allowed = input.type === "raw_chat"
      ? new Set(["type", "op", "search_text", "scope", "session_id", "after_ms", "before_ms", "limit"])
      : new Set(["type", "op", "search_text", "limit"]);
    if (Object.keys(input).some(key => !allowed.has(key))) return;
    if (input.limit !== undefined && (typeof input.limit !== "number" || !integer(input.limit, 1) || input.limit > 50)) return;
    if (input.type === "raw_chat") {
      if (input.scope !== undefined && input.scope !== "current_session" && input.scope !== "session" && input.scope !== "global") return;
      if (input.session_id !== undefined && (input.scope !== "session" || typeof input.session_id !== "string" || !input.session_id.trim())) return;
      if (input.scope === "session" && (typeof input.session_id !== "string" || !input.session_id.trim())) return;
      if (input.after_ms !== undefined && !integer(input.after_ms, 0)) return;
      if (input.before_ms !== undefined && !integer(input.before_ms, 0)) return;
    }
    return { kind: "search", source: input.type, query: input.search_text };
  }
  if (input.op === "sql" && (input.type === "durable" || input.type === "raw_chat")
    && typeof input.sql === "string" && input.sql.trim()) {
    const allowed = new Set(["type", "op", "sql", "params", "limit"]);
    if (Object.keys(input).some(key => !allowed.has(key))) return;
    if (input.limit !== undefined && (typeof input.limit !== "number" || !integer(input.limit, 1) || input.limit > 200)) return;
    if (input.params !== undefined && (!Array.isArray(input.params) || input.params.some(value =>
      typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean"))) return;
    return { kind: "sql", source: input.type };
  }
}

export function isMemorySearch(action: string, input: unknown): boolean {
  if (action !== "memmgr" || !record(input)) return false;
  return (input.op === "search" && (input.type === "raw_chat" || input.type === "scratch")) ||
    (input.op === "sql" && (input.type === "durable" || input.type === "raw_chat"));
}

export type TimerPresentation =
  | { kind: "new_once"; name?: string; prompt: string; afterMs?: number; at?: string }
  | { kind: "new_repeat"; name?: string; prompt: string; intervalMs: number; afterMs?: number; at?: string }
  | { kind: "new_trigger"; name?: string; prompt: string; triggerEvent: "session_idle" | "after_compression" }
  | { kind: "delete"; name: string };

const TIMER_AFTER_KEYS = new Set(["prompt", "name", "delay_ms", "at"]);
const TIMER_EVERY_KEYS = new Set(["prompt", "name", "interval_ms"]);
const TIMER_ON_KEYS = new Set(["prompt", "name", "event"]);
const TIMER_CANCEL_KEYS = new Set(["name"]);

function timerName(input: Record<string, unknown>): string | undefined | null {
  if (input.name === undefined || input.name === "") return undefined;
  if (typeof input.name !== "string" || !input.name.trim()) return null;
  return input.name.trim();
}

function timerPrompt(input: Record<string, unknown>): string | undefined {
  return typeof input.prompt === "string" && input.prompt.trim()
    ? input.prompt
    : undefined;
}

function timerMs(value: unknown, min: number): number | undefined | null {
  if (value === undefined) return undefined;
  if (typeof value !== "number" || !Number.isSafeInteger(value)
    || value < min || value > 3.2e12) return null;
  return value;
}

function timerAt(value: unknown): string | undefined | null {
  if (value === undefined || value === "") return undefined;
  return typeof value === "string" && !Number.isNaN(new Date(value).getTime())
    ? value
    : null;
}

function knownKeys(input: Record<string, unknown>, allowed: Set<string>): boolean {
  return Object.keys(input).every(key => allowed.has(key));
}

export function timerPresentation(
  action: string,
  input: unknown,
): TimerPresentation | undefined {
  if (!record(input)) return;
  const name = timerName(input);
  if (name === null) return;

  if (action === "timer_cancel") {
    if (!knownKeys(input, TIMER_CANCEL_KEYS) || name === undefined) return;
    return { kind: "delete", name };
  }

  if (action === "timer_after") {
    if (!knownKeys(input, TIMER_AFTER_KEYS)) return;
    const prompt = timerPrompt(input);
    if (!prompt) return;
    const afterMs = timerMs(input.delay_ms, 1);
    const at = timerAt(input.at);
    if (afterMs === null || at === null) return;
    if ((afterMs === undefined) === (at === undefined)) return; // exactly one
    return { kind: "new_once", name, prompt, afterMs, at };
  }

  if (action === "timer_every") {
    if (!knownKeys(input, TIMER_EVERY_KEYS)) return;
    const prompt = timerPrompt(input);
    if (!prompt) return;
    const intervalMs = timerMs(input.interval_ms, 1);
    if (intervalMs === undefined || intervalMs === null) return;
    return { kind: "new_repeat", name, prompt, intervalMs };
  }

  if (action === "timer_on") {
    if (!knownKeys(input, TIMER_ON_KEYS)) return;
    const prompt = timerPrompt(input);
    if (!prompt) return;
    const triggerEvent = input.event;
    if (triggerEvent !== "session_idle" && triggerEvent !== "after_compression") return;
    return { kind: "new_trigger", name, prompt, triggerEvent };
  }

  return;
}

export function isTimerActivityInput(action: string, input: unknown): boolean {
  return timerPresentation(action, input) !== undefined;
}

/** Split a duration into human units for localized delay/every labels. */
export function timerDelayParts(ms: number):
  | { unit: "seconds" | "minutes"; value: number }
  | { unit: "hours"; hours: number; minutes: number }
  | { unit: "days"; days: number; hours: number } {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return { unit: "seconds", value: seconds };
  const minutes = seconds / 60;
  if (minutes < 60)
    return { unit: "minutes", value: Number.isInteger(minutes) ? minutes : Math.round(minutes * 10) / 10 };
  const totalMinutes = Math.round(minutes);
  const hours = Math.floor(totalMinutes / 60);
  if (hours < 24) return { unit: "hours", hours, minutes: totalMinutes % 60 };
  const days = Math.floor(hours / 24);
  return { unit: "days", days, hours: hours % 24 };
}

/** Local wall-clock rendering for absolute fire instants. */
export function formatTimerAt(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const p2 = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${p2(date.getMonth() + 1)}-${p2(date.getDate())} `
    + `${p2(date.getHours())}:${p2(date.getMinutes())}:${p2(date.getSeconds())}`;
}

export function selfToolQueryKey(kind: Exclude<SelfToolPresentation["kind"], "change_cwd">): StringKey {
  return kind === "path" ? "tools.inspectRuntimePaths"
    : kind === "params" ? "tools.inspectRuntimeSettings" : "tools.inspectCurrentDirectory";
}

export function selfToolPresentation(
  action: string,
  input: unknown,
): SelfToolPresentation | undefined {
  if (action !== "self_tool" || !record(input)) return;
  if (Object.keys(input).some(key => key !== "type" && key !== "new_path")) return;
  if (input.type === "path" || input.type === "params") {
    if (input.new_path !== undefined) return;
    return { kind: input.type };
  }
  if (input.type !== "cwd") return;
  if (input.new_path === undefined) return { kind: "cwd" };
  if (typeof input.new_path !== "string" || !input.new_path.trim()) return;
  return { kind: "change_cwd", path: input.new_path.trim() };
}

// `send_team` / `send_multi` are presentation shapes derived from `to`, not
// tool action names: the tool only accepts `send`, and the UI splits its single
// ID, array and `all` forms so each keeps its own wording and icon.
export type MailboxPresentation =
  | { kind: "send"; to: string; msg: string }
  | { kind: "send_team"; msg: string }
  | { kind: "send_multi"; to: string[]; msg: string }
  | { kind: "reply"; mailId: string; msg: string }
  | { kind: "read"; mailId: string }
  | { kind: "search"; query: string }
  | { kind: "list" };

// Every field of the mailbox tool schema. A call the tool accepted must
// produce a banner: without one its row folds into "tools xN" and hides a
// mail the Agent sent or read.
const MAILBOX_KNOWN = new Set([
  "action", "to", "msg", "wakeup", "query", "mail_id", "count",
  "queue_timeout", "resp_timeout", "max_wait",
]);

/** The bare key behind a mailbox address: the Host's canonical `id_x` and a
 * local `x` are one mailbox, so two spellings collapse to the first one
 * seen (order kept, blanks dropped), exactly as the tool deduplicates. */
const bareMailboxId = (value: string) => value.trim().replace(/^id_/, "");
const dedupeAddresses = (items: string[]): string[] | undefined => {
  const seen = new Set<string>();
  const ids: string[] = [];
  for (const item of items) {
    const trimmed = item.trim();
    if (!trimmed) continue;
    const key = bareMailboxId(trimmed);
    if (seen.has(key)) continue;
    seen.add(key);
    ids.push(trimmed);
  }
  return ids.length ? ids : undefined;
};

/** The `to` of a send as the mailbox tool classifies it: one id, several
 * ids, or the whole team. A string holding a JSON array parses only when
 * every item is a string (the tool's `Vec<String>`); any other text is one
 * address, exactly as the tool reads it. `all` is a team send only as the
 * bare scalar (in any letter case); an `all` anywhere inside an array is
 * ambiguous and the tool refuses it, so the call has no presentation. An
 * array with a non-string item is outside the schema and never shown. */
function sendAddresses(value: unknown): { kind: "send"; to: string } | { kind: "send_team" } | { kind: "send_multi"; to: string[] } | undefined {
  const items: string[] = [];
  if (typeof value === "string") {
    const text = value.trim();
    if (!text) return undefined;
    if (/^all$/i.test(text)) return { kind: "send_team" };
    let parsed: unknown;
    try { parsed = text.startsWith("[") ? JSON.parse(text) : undefined; } catch { parsed = undefined; }
    if (Array.isArray(parsed) && parsed.every((item) => typeof item === "string")) items.push(...parsed);
    else items.push(text);
  } else if (Array.isArray(value)) {
    if (!value.every((item) => typeof item === "string")) return undefined;
    items.push(...value);
  } else return undefined;
  if (items.some((item) => /^all$/i.test(item.trim()))) return undefined;
  const to = dedupeAddresses(items);
  if (!to) return undefined;
  return to.length > 1 ? { kind: "send_multi", to } : { kind: "send", to: to[0] };
}

export function mailboxPresentation(
  action: string,
  input: unknown,
): MailboxPresentation | undefined {
  if (action !== "mailbox" || !record(input)) return;
  if (Object.keys(input).some(key => !MAILBOX_KNOWN.has(key))) return;
  if (input.count !== undefined
    && (typeof input.count !== "number" || !Number.isSafeInteger(input.count)
      || input.count < 1 || input.count > 100)) return;
  // Legacy field: accepted by the tool for older callers and ignored.
  if (input.wakeup !== undefined && input.wakeup !== "mention" && input.wakeup !== "all") return;
  const op = input.action === undefined ? "send" : input.action;
  const body = (input: { msg?: unknown }): string | undefined =>
    typeof input.msg === "string" && input.msg.trim() ? input.msg : undefined;
  if (op === "send") {
    const address = sendAddresses(input.to);
    if (!address) return;
    const msg = body(input);
    if (!msg) return;
    if (input.query !== undefined || input.mail_id !== undefined
      || input.count !== undefined) return;
    return { ...address, msg };
  }
  if (op === "reply") {
    if (typeof input.mail_id !== "string" || !input.mail_id.trim()) return;
    const msg = body(input);
    if (!msg) return;
    if (input.to !== undefined || input.query !== undefined || input.count !== undefined) return;
    return { kind: "reply", mailId: input.mail_id.trim(), msg };
  }
  if (op === "read") {
    if (typeof input.mail_id !== "string" || !input.mail_id.trim()) return;
    if (input.to !== undefined || input.msg !== undefined
      || input.query !== undefined || input.count !== undefined) return;
    return { kind: "read", mailId: input.mail_id.trim() };
  }
  if (op === "search") {
    if (typeof input.query !== "string" || !input.query.trim()) return;
    if (input.to !== undefined || input.msg !== undefined
      || input.mail_id !== undefined) return;
    return { kind: "search", query: input.query };
  }
  if (op === "list") {
    if (input.to !== undefined || input.msg !== undefined
      || input.query !== undefined || input.mail_id !== undefined) return;
    return { kind: "list" };
  }
  return;
}

export type FileEditOp = "created" | "modified" | "deleted" | "unchanged" | "skipped";
export type FileEditPresentation = {
  path: string;
  op: FileEditOp;
  diff: string | null;
  added_lines: number;
  removed_lines: number;
  truncated: boolean;
  skip_reason: string | null;
  /** Size at capture time; the only evidence a non-text edit can show. */
  size_bytes?: number | null;
};
export type FileEditsPresentation = FileEditPresentation[];

const FILE_EDIT_OPS = new Set<FileEditOp>([
  "created",
  "modified",
  "deleted",
  "unchanged",
  "skipped",
]);
const FILE_EDIT_SKIP_REASONS = new Set([
  "binary",
  "directory",
  "too_large",
  "missing",
  "unreadable",
  "not_captured",
  "budget_exhausted",
]);
// Cards that show no human-actionable change stay out of the panel: a no-op
// write ("unchanged") and the legacy "skipped" marker, which the runtime no
// longer emits (every real capture now carries created/modified/deleted plus a
// kind tag such as Binary or 文件夹).
const MAX_FILE_EDIT_ENTRIES = 16;
// The runtime clamps each file diff to 1 MiB; allow the truncation marker and
// UTF-16 length rounding without rejecting the whole edit list.
const MAX_FILE_EDIT_DIFF_CHARS = 1_100_000;

// Parses the runtime-provided `edits` array from the core.action finish
// payload. Strict all-or-nothing: any malformed entry rejects the whole
// payload so the generic fallback never shows half-trusted diff data.
export function fileEditsPresentation(
  value: unknown,
  options?: { maxEntries?: number },
): FileEditsPresentation | undefined {
  const maxEntries = options?.maxEntries ?? MAX_FILE_EDIT_ENTRIES;
  if (!Array.isArray(value) || value.length === 0 || value.length > maxEntries) return;
  const edits: FileEditsPresentation = [];
  for (const item of value) {
    if (!record(item)) return;
    if (typeof item.path !== "string" || !item.path.trim() || item.path.length > 512) return;
    if (typeof item.op !== "string" || !FILE_EDIT_OPS.has(item.op as FileEditOp)) return;
    if (item.diff !== null && typeof item.diff !== "string") return;
    if (typeof item.diff === "string" && item.diff.length > MAX_FILE_EDIT_DIFF_CHARS) return;
    const added = item.added_lines;
    if (typeof added !== "number" || !Number.isSafeInteger(added) || added < 0 || added > 1_000_000) return;
    const removed = item.removed_lines;
    if (typeof removed !== "number" || !Number.isSafeInteger(removed) || removed < 0 || removed > 1_000_000) return;
    if (typeof item.truncated !== "boolean") return;
    if (item.skip_reason !== null
      && (typeof item.skip_reason !== "string" || !FILE_EDIT_SKIP_REASONS.has(item.skip_reason))) return;
    if (item.size_bytes !== undefined
      && item.size_bytes !== null
      && (typeof item.size_bytes !== "number" || !Number.isSafeInteger(item.size_bytes) || item.size_bytes < 0)) return;
    if (Object.keys(item).some(key => !["path", "op", "diff", "added_lines", "removed_lines", "truncated", "skip_reason", "size_bytes"].includes(key))) return;
    if (item.op === "unchanged" || item.op === "skipped") continue;
    edits.push({
      path: item.path,
      op: item.op as FileEditOp,
      diff: item.diff,
      added_lines: added,
      removed_lines: removed,
      truncated: item.truncated,
      skip_reason: item.skip_reason,
      ...(typeof item.size_bytes === "number" ? { size_bytes: item.size_bytes } : {}),
    });
  }
  return edits;
}

export type DiffRowKind = "hunk" | "meta" | "add" | "del" | "ctx";
export type DiffRow = {
  kind: DiffRowKind;
  oldNo?: number;
  newNo?: number;
  text: string;
};

// Parses bounded unified diff text (as produced by the runtime) into table
// rows. Line numbers follow the standard 1-based numbering with 0 starts for
// empty ranges; unknown lines degrade to dimmed meta rows.
export function parseDiffRows(diff: string): DiffRow[] {
  const rows: DiffRow[] = [];
  let oldNo = 0;
  let newNo = 0;
  for (const line of diff.split("\n")) {
    if (line.startsWith("@@")) {
      const match = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
      if (match) {
        oldNo = Number(match[1]);
        newNo = Number(match[3]);
        rows.push({ kind: "hunk", text: line });
        continue;
      }
      rows.push({ kind: "meta", text: line });
      continue;
    }
    if (line.startsWith("--- ") || line.startsWith("+++ ") || line.startsWith("\\ ")) {
      rows.push({ kind: "meta", text: line });
      continue;
    }
    if (line.startsWith("+")) {
      rows.push({ kind: "add", newNo: newNo++, text: line.slice(1) });
      continue;
    }
    if (line.startsWith("-")) {
      rows.push({ kind: "del", oldNo: oldNo++, text: line.slice(1) });
      continue;
    }
    if (line.startsWith(" ")) {
      rows.push({ kind: "ctx", oldNo: oldNo++, newNo: newNo++, text: line.slice(1) });
      continue;
    }
    if (line === "") continue;
    rows.push({ kind: "meta", text: line });
  }
  return rows;
}


// ---- Built-in tool banners -------------------------------------------------
// Interface-only identity for system tools (timer, memo, mailbox, memory,
// compression). The banner headline names the operation in user terms and never
// embeds argument values; the disclosure keeps the redacted input for inspection.
// Malformed, unknown or vendor-shaped inputs yield no banner so the generic
// redacted argument string remains the only description.

export type MemoPresentation =
  | { kind: "create" | "update"; text: string }
  | { kind: "delete" };

export function memoPresentation(action: string, input: unknown): MemoPresentation | undefined {
  if (action !== "memo" || !record(input)) return;
  const op = input.op;
  if (op === "delete") {
    if (Object.keys(input).some(key => key !== "op")) return;
    return { kind: "delete" };
  }
  if (op !== "create" && op !== "update") return;
  if (Object.keys(input).some(key => key !== "op" && key !== "text")) return;
  if (typeof input.text !== "string" || !input.text.trim()) return;
  return { kind: op, text: input.text };
}

// Decode each field independently from redacted Host input. Missing reasons
// in persisted records retain the localized label, never a guessed reason.
export type WaitEventPresentation = { kind: "wait_event"; expect_event?: string; timeout_secs?: number };

export const WAIT_EVENT_MAX_TIMEOUT_SECS = 1800;

export function waitEventPresentation(action: string, input: unknown): WaitEventPresentation | undefined {
  if (action !== "wait_event") return;
  const wait: WaitEventPresentation = { kind: "wait_event" };
  if (!record(input)) return wait;
  const { expect_event, timeout_secs } = input;
  if (typeof expect_event === "string") {
    // Rust trim uses Unicode White_Space (not JS trim's BOM set). Scan
    // from the edges only, even for a malformed overlong history value.
    let start = 0, end = expect_event.length;
    while (start < end && /\p{White_Space}/u.test(expect_event[start])) start++;
    while (end > start && /\p{White_Space}/u.test(expect_event[end - 1])) end--;
    const reason = expect_event.slice(start, end);
    if (/^[^\p{Cc}\p{Cs}\p{Zl}\p{Zp}]{1,120}$/u.test(reason)) wait.expect_event = reason;
  }
  if (typeof timeout_secs === "number" && Number.isInteger(timeout_secs) && timeout_secs >= 1 && timeout_secs <= WAIT_EVENT_MAX_TIMEOUT_SECS) {
    wait.timeout_secs = timeout_secs;
  }
  return wait;
}

/** Exact whole-second durations: `Nmin` for whole minutes, `Ns` under a
 * minute, `Nmin Ms` otherwise. Never rounds or invents a duration. */
export function formatWaitTimeout(secs: number): string {
  const minutes = Math.floor(secs / 60);
  const seconds = secs % 60;
  if (minutes === 0) return `${seconds}s`;
  if (seconds === 0) return `${minutes}min`;
  return `${minutes}min ${seconds}s`;
}

export type BuiltInToolBannerKind =
  | "timer_new" | "timer_delete"
  | "memo_create" | "memo_update" | "memo_delete"
  | "mail_send" | "mail_send_team" | "mail_send_multi" | "mail_reply"
  | "mail_read" | "mail_search" | "mail_list"
  | "memory_search" | "memory_read" | "memory_write"
  | "compress" | "self_tool" | "change_cwd" | "task_finished";

export type BuiltInToolBanner = {
  kind: BuiltInToolBannerKind;
  /** Catalog key for the headline; resolved by the component, not here. */
  titleKey: StringKey;
  /** User-facing content from validated, redacted input; never a raw argument dump. */
  label?: string;
  /** Localize at render time when the summary is a category rather than a value. */
  labelKey?: StringKey;
};

type BannerPresentations = {
  timer?: TimerPresentation;
  mailbox?: MailboxPresentation;
  memory_search?: MemorySearchPresentation;
  self_tool?: SelfToolPresentation;
  memo?: MemoPresentation;
};

export function builtInToolBanner(
  action: string,
  input: unknown,
  presentations?: BannerPresentations,
): BuiltInToolBanner | undefined {
  // Callers that already computed the structured presentations pass them in so
  // schema validation runs once; otherwise derive them here.
  const p: BannerPresentations = presentations ?? {
    timer: timerPresentation(action, input),
    mailbox: mailboxPresentation(action, input),
    memory_search: memorySearchPresentation(action, input),
    self_tool: selfToolPresentation(action, input),
    memo: memoPresentation(action, input),
  };
  if (p.timer) {
    return p.timer.kind === "delete"
      ? { kind: "timer_delete", titleKey: "tools.bannerTimerDelete", label: p.timer.name }
      : { kind: "timer_new", titleKey: "tools.bannerTimerNew", label: p.timer.name ?? p.timer.prompt.trim() };
  }
  if (p.memo) {
    const titleKey = p.memo.kind === "delete" ? "tools.bannerMemoDelete"
      : p.memo.kind === "create" ? "tools.bannerMemoCreate" : "tools.bannerMemoUpdate";
    if (p.memo.kind === "delete") return { kind: "memo_delete", titleKey, labelKey: "tools.bannerCurrentSession" };
    return { kind: p.memo.kind === "create" ? "memo_create" : "memo_update", titleKey, label: p.memo.text.trim() };
  }
  if (p.mailbox) {
    const mailbox = p.mailbox;
    if (mailbox.kind === "send") return { kind: "mail_send", titleKey: "tools.bannerMailSend", label: mailbox.to };
    if (mailbox.kind === "send_team") return { kind: "mail_send_team", titleKey: "tools.bannerMailSendTeam", labelKey: "tools.bannerMailWholeTeam" };
    if (mailbox.kind === "send_multi") return { kind: "mail_send_multi", titleKey: "tools.bannerMailSendMulti", label: mailbox.to.join(", ") };
    if (mailbox.kind === "reply") return { kind: "mail_reply", titleKey: "tools.bannerMailReply", label: mailbox.mailId };
    if (mailbox.kind === "read") return { kind: "mail_read", titleKey: "tools.bannerMailRead", label: mailbox.mailId };
    if (mailbox.kind === "search") return { kind: "mail_search", titleKey: "tools.bannerMailSearch", label: mailbox.query };
    return { kind: "mail_list", titleKey: "tools.bannerMailList", labelKey: "tools.bannerRecentMail" };
  }
  if (action === "memmgr") {
    if (!record(input)) return;
    const labelKey = input.type === "durable" ? "tools.bannerDurableMemory"
      : input.type === "raw_chat" ? "tools.bannerChatHistory"
      : input.type === "scratch" ? "tools.bannerScratchMemory" : undefined;
    if (!labelKey) return;
    if (p.memory_search) {
      const label = p.memory_search.kind === "search" ? p.memory_search.query.trim() : undefined;
      return { kind: "memory_search", titleKey: "tools.bannerMemorySearch", label, labelKey: label ? undefined : labelKey };
    }
    const op = input.op;
    if (op === "read") return { kind: "memory_read", titleKey: "tools.bannerMemoryRead", labelKey };
    if (op === "schema") return { kind: "memory_read", titleKey: "tools.bannerMemorySchema", labelKey };
    if (op === "delete") return { kind: "memory_write", titleKey: "tools.bannerMemoryDelete", labelKey };
    if (op === "insert" || op === "upsert" || op === "update" || op === "write")
      return { kind: "memory_write", titleKey: "tools.bannerMemoryWrite", labelKey };
    return;
  }
  if (action === "context_compress")
    return { kind: "compress", titleKey: "tools.bannerCompress" };
  if (p.self_tool) {
    if (p.self_tool.kind === "change_cwd") return {
      kind: "change_cwd", titleKey: "tools.bannerChangeDirectory",
      label: p.self_tool.path,
    };
    return { kind: "self_tool", titleKey: "tools.bannerSelfTool", labelKey: selfToolQueryKey(p.self_tool.kind) };
  }
  if (action === "task_finished")
    return { kind: "task_finished", titleKey: "tools.bannerTaskFinished" };
  return;
}
