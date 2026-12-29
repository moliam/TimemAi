// 输入框左侧上下箭头的鼠标悬停历史面板：数据只从权威 Turn 投影派生，
// 顺序必须与 `[data-user-message-anchor]` 一一对应（每个可见用户气泡一条），
// 这样点击列表项就能直接复用现有的 anchor 滚动逻辑，不做第二套导航状态。
import type { WebTurn, WebTurnUserEntry } from "./protocol";

/** 面板里单条预览的最大字符数；完整文本留在 title 中。 */
export const USER_MESSAGE_HISTORY_PREVIEW_CHARS = 96;

const HIDDEN_USER_ENTRY_KINDS = new Set(["approval", "resume_directly"]);

export function isVisibleUserEntry(entry: WebTurnUserEntry): boolean {
  return !HIDDEN_USER_ENTRY_KINDS.has(entry.kind);
}

/** The bubble, work-stream echo and history must agree on the source.
 * A text parser can format a known timer but cannot identify one. */
export function systemEntryKind(
  entry: WebTurnUserEntry,
): "timer" | "resource_observation" | "choice_timeout" | "team_notice" | "mailbox" | null {
  if (
    entry.kind === "timer" ||
    entry.kind === "resource_observation" ||
    // The Host records an unanswered Agent question as a system-triggered
    // entry; the text is the Host's, not the user's. An admitted external
    // request (`external_request`) is deliberately not listed here: its text
    // is the requester's own message (the Host prefixes the source), so it
    // renders, and counts in the history, like hand-typed input.
    entry.kind === "choice_timeout" ||
    // A roster change the Host made (members added, archived) is reported to
    // the admin by a Host-started Turn: the text names the change, not a user.
    entry.kind === "team_notice"
  ) {
    return entry.kind;
  }
  // Only the Host's kind identifies mail. A "[mailbox] " prefix in the text
  // is not evidence: a hand-typed task that happens to start that way is the
  // user's message and stays in the bubble; a record from before kinds were
  // kept is shown as its plain text, never guessed into a mail card.
  if (
    entry.kind === "mailbox" ||
    entry.kind === "mailbox_out" ||
    entry.kind === "mailbox_out_status" ||
    entry.kind === "mailbox_status"
  ) {
    return "mailbox";
  }
  return null;
}

export function isSystemTriggeredUserEntry(entry: WebTurnUserEntry): boolean {
  return systemEntryKind(entry) !== null;
}

/** The direction of a mail entry: mail the Agent itself sent, or mail it
 * received (a delivery, a receipt or a status line). */
export function isOutgoingMailEntry(entry: WebTurnUserEntry): boolean {
  return entry.kind === "mailbox_out" || entry.kind === "mailbox_out_status";
}

/** Mail rendered in the work stream, not in the user bubble. Mail the Agent
 * sent is its own act, never user input, so it always sits in the work
 * stream next to the work that sent it. An incoming mail takes the user's
 * place only when the Host marked its card as the one that opened the Turn
 * (`mail_card.opened_turn === true`); every other incoming mail — one that
 * joined a running Turn, or a record from before the mark existed — stays
 * in the work stream. The mark is the only evidence: nothing is inferred
 * from the other entries, the order, the sequence number or the body. */
export function isStreamMailEntry(entry: WebTurnUserEntry): boolean {
  if (systemEntryKind(entry) !== "mailbox") return false;
  if (isOutgoingMailEntry(entry)) return true;
  return entry.mail_card?.opened_turn !== true;
}

export type UserMessageHistoryItem = {
  turnId: string;
  /** 完整文本，用于 title 与无障碍说明。 */
  text: string;
  /** 单行折叠后的预览文本。 */
  preview: string;
  createdAtMs: number;
  /** 该气泡内的可见条目数（补充输入会让它大于 1）。 */
  entryCount: number;
};

/**
 * 与 `TimemThread` 渲染用户气泡的条件保持一致：approval/resume_directly
 * 不渲染，所以也不能占用一条历史记录，否则点击索引会错位。
 */
export function userMessageHistoryItems(
  turns: readonly WebTurn[],
): UserMessageHistoryItem[] {
  const items: UserMessageHistoryItem[] = [];
  for (const turn of turns) {
    // The same predicate the bubble uses (`visibleUserEntries` in the
    // thread): a Turn whose entries all render in the work stream has no
    // bubble and must not take a history row, or the rows and the anchors
    // would drift apart.
    const entries = turn.user_entries.filter(
      (entry) => isVisibleUserEntry(entry) && !isStreamMailEntry(entry),
    );
    if (entries.length === 0) continue;
    const humanEntries = entries.filter(
      (entry) => !isSystemTriggeredUserEntry(entry),
    );
    // 混有真人输入时只展示真人部分；纯系统触发的轮次退化为通知文本，
    // 仍保留一条可跳转的目标，避免索引与 anchor 数不一致。
    const primary = humanEntries.length > 0 ? humanEntries : entries;
    const text = primary
      .map((entry) => entry.kind === "mailbox_out_status" ? "" : entry.text.trim())
      .filter(Boolean)
      .join("\n\n");
    items.push({
      turnId: turn.turn_id,
      text,
      preview: previewUserMessageText(text),
      createdAtMs: primary[0]?.created_at_ms || turn.created_at_ms,
      entryCount: entries.length,
    });
  }
  return items;
}

/** 压平换行与连续空白，按字符（而非 UTF-16 码元）截断。 */
export function previewUserMessageText(
  text: string,
  maxChars: number = USER_MESSAGE_HISTORY_PREVIEW_CHARS,
): string {
  const flattened = text.replace(/\s+/gu, " ").trim();
  if (!flattened) return "";
  const chars = Array.from(flattened);
  if (chars.length <= maxChars) return flattened;
  return `${chars.slice(0, maxChars).join("")}…`;
}
