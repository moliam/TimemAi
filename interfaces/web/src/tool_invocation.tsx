import { isToolActivityFailed, isToolActivityRunning } from "./tool_status";
import { DatabaseSearch } from "./database_search_icon";
import { CalendarClock, createLucideIcon, Database, Eye, Hourglass, Mail, PenLine } from "lucide-react";
import { t } from "./i18n";
import type { FileSelector, MailboxPresentation, MemorySearchPresentation, ReadFilePresentation, RunBashEditPresentation, SelfToolPresentation, TimerPresentation, WaitEventPresentation } from "./tool_presentation";
import { formatTimerAt, formatWaitTimeout, selfToolQueryKey, timerDelayParts } from "./tool_presentation";

const SquareText = createLucideIcon("SquareText", [
  ["rect", { width: "18", height: "18", x: "3", y: "3", rx: "2", key: "square" }],
  ["path", { d: "M7 8h8", key: "line-1" }],
  ["path", { d: "M7 12h10", key: "line-2" }],
  ["path", { d: "M7 16h6", key: "line-3" }],
]);

export function ReadFileIcon() {
  return <span className="file-tool-icon" title="readfile"><SquareText size={14} aria-hidden="true" /><span className="sr-only">readfile</span></span>;
}

function selectorLabel(value: FileSelector, start: boolean): string {
  if ("line_nr" in value) return t(start ? "tools.readFromLine" : "tools.readThroughLine", { value: value.line_nr });
  if ("byte_nr" in value) return t(start ? "tools.readFromByte" : "tools.readThroughByte", { value: value.byte_nr });
  return t(start ? "tools.readFromMatch" : "tools.readThroughMatch", { value: value.match });
}

export function readFileRangeLabel(file: ReadFilePresentation): string {
  const { starter: start, ender: end } = file;
  if (start && end && "line_nr" in start && "line_nr" in end)
    return t("tools.readLines", { start: start.line_nr, end: end.line_nr });
  if (start && end && "byte_nr" in start && "byte_nr" in end)
    return t("tools.readBytes", { start: start.byte_nr, end: end.byte_nr });
  return [start && selectorLabel(start, true), end && selectorLabel(end, false)].filter(Boolean).join(" · ");
}

export function ReadFileInvocation({ file }: { file: ReadFilePresentation }) {
  const range = readFileRangeLabel(file);
  const parts = [range, file.tail && t("tools.readTail"), file.encoding].filter(Boolean) as string[];
  const slash = Math.max(file.path.lastIndexOf("/"), file.path.lastIndexOf("\\"));
  const directory = file.path.slice(0, slash + 1);
  const name = file.path.slice(slash + 1) || file.path;
  return <span className="file-tool-preview tool-invocation-preview" title={[file.path, ...parts].join(" · ")}>
    <span className="file-tool-path" aria-label={file.path}>
      {directory && <span className="file-tool-directory" aria-hidden="true">{directory}</span>}
      <span className="file-tool-name" aria-hidden="true">{name}</span>
    </span>
    {parts.length > 0 && <span className="file-tool-range">{parts.join(" · ")}</span>}
  </span>;
}


export function RunBashEditIcon() {
  return <span className="bash-edit-icon" title="run_bash edit"><PenLine size={14} aria-hidden="true" /><span className="sr-only">run_bash edit</span></span>;
}

export function RunBashEditInvocation({ edit }: { edit: RunBashEditPresentation }) {
  const paths = edit.paths.join(", ");
  return <span className="bash-edit-preview tool-invocation-preview" title={paths}>{paths}</span>;
}


export function MemorySearchIcon() {
  return <span className="memory-search-icon" title={t("tools.memorySearch")}><DatabaseSearch size={14} aria-hidden="true" /><span className="sr-only">{t("tools.memorySearch")}</span></span>;
}


export function MemoryIcon() {
  return <span className="memory-tool-icon" title="memmgr"><Database size={14} aria-hidden="true" /><span className="sr-only">memmgr</span></span>;
}


export function MemorySearchInvocation({ search }: { search: MemorySearchPresentation }) {
  if (search.kind === "sql")
    return <span className="memory-search-preview tool-invocation-preview">{t("tools.queryMemoryIn")} <code>{search.source}</code></span>;
  if (search.source === "raw_chat")
    return <span className="memory-search-preview tool-invocation-preview">
      {search.query
        ? t("tools.searchConversationHistory", { query: search.query })
        : t("tools.searchAllConversationHistory")}
    </span>;
  return <span className="memory-search-preview tool-invocation-preview">
    {search.query ? <>{t("tools.searchMemory")} &quot;{search.query}&quot;</> : t("tools.searchAllMemory")} {t("tools.inMemory")} <code>{search.source}</code>
  </span>;
}

export function SelfToolIcon() {
  return <span className="self-tool-icon" title="self_tool"><Eye size={14} aria-hidden="true" /><span className="sr-only">self_tool</span></span>;
}

export function SelfToolInvocation({ operation }: { operation: SelfToolPresentation }) {
  if (operation.kind === "change_cwd")
    return <span className="self-tool-preview tool-invocation-preview">{t("tools.changeDirectoryTo")} <code>{operation.path}</code></span>;
  const key = selfToolQueryKey(operation.kind);
  return <span className="self-tool-preview tool-invocation-preview">{t(key)}</span>;
}


export function TimerToolIcon() {
  return <span className="timer-tool-icon" title="timer"><CalendarClock size={14} aria-hidden="true" /><span className="sr-only">timer</span></span>;
}

export function WaitEventIcon({ decorative = false }: { decorative?: boolean }) {
  const label = decorative ? undefined : t("tools.waitEventAction");
  return <span className="wait-event-tool-icon" title={label} aria-hidden={decorative || undefined}>
    <Hourglass size={14} aria-hidden="true" />{label && <span className="sr-only">{label}</span>}
  </span>;
}

function waitLimit(wait: WaitEventPresentation) {
  return wait.timeout_secs === undefined ? undefined : t("tools.waitEventLimit", { timeout: formatWaitTimeout(wait.timeout_secs) });
}

// The disclosure's aria-label replaces the visible children in the accessible name.
export function waitDisclosureLabel(wait: WaitEventPresentation | undefined, status: string, action: string) {
  if (!wait?.expect_event) return action;
  const state = status === "completed" ? t("tools.done") : status === "timeout" ? t("tools.statusTimeout")
    : isToolActivityRunning(status) ? t("tools.running") : isToolActivityFailed(status) ? t("tools.failed") : undefined;
  return [wait.expect_event, state, waitLimit(wait), action].filter(Boolean).join(" · ");
}

export function WaitEventInvocation({ wait }: { wait: WaitEventPresentation }) {
  if (wait.expect_event) {
    const limit = waitLimit(wait);
    return <span className="wait-event-tool-preview wait-event-reason">
      <bdi>{wait.expect_event}</bdi>{limit && <> <span className="wait-event-limit">{limit}</span></>}
    </span>;
  }
  const text = wait.timeout_secs === undefined
    ? t("tools.waitEventAction")
    : t("tools.waitEventTimeout", { timeout: formatWaitTimeout(wait.timeout_secs) });
  return <span className="wait-event-tool-preview tool-invocation-preview">{text}</span>;
}

function timerDelayLabel(afterMs: number): string {
  const parts = timerDelayParts(afterMs);
  switch (parts.unit) {
    case "seconds": return t("tools.timerDelaySeconds", { value: parts.value });
    case "minutes": return t("tools.timerDelayMinutes", { value: parts.value });
    case "hours": return parts.minutes === 0
      ? t("tools.timerDelayHoursWhole", { hours: parts.hours })
      : t("tools.timerDelayHours", { hours: parts.hours, minutes: parts.minutes });
    case "days": return parts.hours === 0
      ? t("tools.timerDelayDaysWhole", { days: parts.days })
      : t("tools.timerDelayDays", { days: parts.days, hours: parts.hours });
  }
}

function timerEveryLabel(intervalMs: number): string {
  const parts = timerDelayParts(intervalMs);
  switch (parts.unit) {
    case "seconds": return t("tools.timerEverySeconds", { value: parts.value });
    case "minutes": return t("tools.timerEveryMinutes", { value: parts.value });
    case "hours": return parts.minutes === 0
      ? t("tools.timerEveryHoursWhole", { hours: parts.hours })
      : t("tools.timerEveryHours", { hours: parts.hours, minutes: parts.minutes });
    case "days": return parts.hours === 0
      ? t("tools.timerEveryDaysWhole", { days: parts.days })
      : t("tools.timerEveryDays", { days: parts.days, hours: parts.hours });
  }
}

export function TimerInvocation({ timer }: { timer: TimerPresentation }) {
  if (timer.kind === "delete")
    return <span className="timer-tool-preview tool-invocation-preview" title={timer.name}>
      {t("tools.timerDelete")}：{timer.name}
    </span>;
  const name = timer.name ? `（${timer.name}）` : "";
  const mode = timer.kind === "new_once" ? t("tools.timerOnce") : timer.kind === "new_trigger" ? t("tools.timerTrigger") : t("tools.timerRepeat");
  const schedule = timer.kind === "new_once"
    ? timer.afterMs !== undefined
      ? timerDelayLabel(timer.afterMs)
      : t("tools.timerAtTime", { time: formatTimerAt(timer.at ?? "") })
    : timer.kind === "new_trigger"
      ? timer.triggerEvent === "after_compression" ? t("tools.timerEventAfterCompression") : t("tools.timerEventSessionIdle")
      : timerEveryLabel(timer.intervalMs);
  return <span
    className="timer-tool-preview tool-invocation-preview"
    title={[`${t("tools.timerNew")}${name}，${mode}，${schedule}`, `${t("tools.timerTask")}: ${timer.prompt}`].join("\n")}
  >
    {t("tools.timerNew")}{name}，{mode}，{schedule}，{t("tools.timerTask")}: {timer.prompt}
  </span>;
}


export function MailboxIcon() {
  return <span className="mailbox-tool-icon" title="mailbox"><Mail size={14} aria-hidden="true" /><span className="sr-only">mailbox</span></span>;
}

export function MailboxInvocation({ mailbox }: { mailbox: MailboxPresentation }) {
  if (mailbox.kind === "send")
    return (
      <span
        className="mailbox-tool-preview tool-invocation-preview"
        title={[t("tools.mailboxSendTo", { to: mailbox.to }), mailbox.msg].join("\n")}
      >
        <span className="mailbox-tool-action">{t("tools.mailboxSendTo", { to: mailbox.to })}</span>
        <span className="mailbox-tool-body">{mailbox.msg}</span>
      </span>
    );
  if (mailbox.kind === "send_team")
    return (
      <span className="mailbox-tool-preview tool-invocation-preview" title={[t("tools.mailboxSendTeam"), mailbox.msg].join("\n")}>
        <span className="mailbox-tool-action">{t("tools.mailboxSendTeam")}</span>
        <span className="mailbox-tool-body">{mailbox.msg}</span>
      </span>
    );
  if (mailbox.kind === "send_multi")
    return (
      <span
        className="mailbox-tool-preview tool-invocation-preview"
        title={[t("tools.mailboxSendTo", { to: mailbox.to.join(", ") }), mailbox.msg].join("\n")}
      >
        <span className="mailbox-tool-action">{t("tools.mailboxSendTo", { to: mailbox.to.join(", ") })}</span>
        <span className="mailbox-tool-body">{mailbox.msg}</span>
      </span>
    );
  if (mailbox.kind === "reply")
    return (
      <span
        className="mailbox-tool-preview tool-invocation-preview"
        title={[t("tools.mailboxReplyTo", { mailId: mailbox.mailId }), mailbox.msg].join("\n")}
      >
        <span className="mailbox-tool-action">{t("tools.mailboxReplyTo", { mailId: mailbox.mailId })}</span>
        <span className="mailbox-tool-body">{mailbox.msg}</span>
      </span>
    );
  if (mailbox.kind === "read")
    return (
      <span className="mailbox-tool-preview tool-invocation-preview" title={mailbox.mailId}>
        {t("tools.mailboxReadMail")}
      </span>
    );
  if (mailbox.kind === "search")
    return (
      <span className="mailbox-tool-preview tool-invocation-preview" title={mailbox.query}>
        {t("tools.mailboxSearchMail", { query: mailbox.query })}
      </span>
    );
  return <span className="mailbox-tool-preview tool-invocation-preview">{t("tools.mailboxListMail")}</span>;
}
