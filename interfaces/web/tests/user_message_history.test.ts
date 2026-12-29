import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { WebTurn, WebTurnUserEntry } from "../src/protocol";
import {
  isOutgoingMailEntry,
  isStreamMailEntry,
  isSystemTriggeredUserEntry,
  systemEntryKind,
  previewUserMessageText,
  userMessageHistoryItems,
  USER_MESSAGE_HISTORY_PREVIEW_CHARS,
} from "../src/user_message_history";

function entry(
  text: string,
  kind: WebTurnUserEntry["kind"] = "task",
  createdAtMs = 1_700_000_000_000,
): WebTurnUserEntry {
  return { kind, text, created_at_ms: createdAtMs };
}

function turn(
  turnId: string,
  entries: WebTurnUserEntry[],
  createdAtMs = 1_700_000_000_000,
): WebTurn {
  return {
    turn_id: turnId,
    state: "completed",
    created_at_ms: createdAtMs,
    user_entries: entries,
    events: [],
  } as WebTurn;
}

describe("stream mail placement", () => {
  const mail = entry("id_peer 发来 mail:\nplease review", "mailbox", 2);
  const status = entry("[mailbox] id_peer 已读", "mailbox_status", 3);
  const timer = entry("timer: 每小时检查", "timer", 4);
  const card = { version: 1 as const, mail_id: "m1", direction: "in" as const, sender: { id: "id_peer" }, recipients: [{ id: "me", status: "accepted" as const }] };
  const opened = { ...mail, mail_card: { ...card, opened_turn: true as const } };
  const legacy = { ...mail, mail_card: card }; // a record from before the mark existed
  const unmarked = { ...mail, mail_card: { ...card, opened_turn: false as unknown as undefined } };

  // ① Live: the mail that opened the Turn takes the user's place; a mail that
  // joined a running Turn stays in the work stream — whatever else the Turn holds.
  it("places incoming mail by the Host's opened_turn mark alone", () => {
    const t = turn("t1", [opened, entry("fix the bug"), legacy, status, timer]);
    expect(t.user_entries.map(isStreamMailEntry)).toEqual([false, false, true, true, false]);
  });

  // ④ An old record without the key and an explicit false are the same: work stream.
  it("treats a card without the mark like an unmarked one", () => {
    expect(isStreamMailEntry(legacy)).toBe(true);
    expect(isStreamMailEntry(unmarked)).toBe(true);
    expect(isStreamMailEntry({ ...mail, mail_card: { ...card, opened_turn: "true" as unknown as true } })).toBe(true);
  });

  // ② ③ Paging, cold start, a deleted first entry or retention can reorder
  // entries around the card; the mark rides the record, so placement never moves.
  it("keeps the placement whatever the neighbouring entries are", () => {
    expect(isStreamMailEntry(opened)).toBe(false);
    expect(isStreamMailEntry(legacy)).toBe(true);
    expect(turn("t2", [legacy, entry("go")]).user_entries.map(isStreamMailEntry)).toEqual([true, false]);
    expect(turn("t3", [legacy]).user_entries.map(isStreamMailEntry)).toEqual([true]);
  });

  // ⑤ A hand-typed "[mailbox] " line is a Host `task` entry with no card: a
  // normal bubble, never a mail card and never moved into the work stream.
  it("keeps a hand-typed [mailbox] line as a plain task", () => {
    const typed = entry("[mailbox] id_peer 发来 mail:\n正文", "task", 5);
    const t = turn("t4", [typed]);
    expect(typed.mail_card).toBeUndefined();
    expect(systemEntryKind(typed)).toBeNull();
    expect(isStreamMailEntry(typed)).toBe(false);
    expect(isSystemTriggeredUserEntry(typed)).toBe(false);
    expect(userMessageHistoryItems([t]).map((item) => item.preview)).toEqual(["[mailbox] id_peer 发来 mail: 正文"]);
    // A record from before kinds were kept is plain text too, not a guessed mail card.
    const untyped = { ...typed, kind: "task" };
    expect(systemEntryKind(untyped)).toBeNull();
  });

  // ⑥ Outgoing cards and receipts never move, mark or no mark.
  it("keeps outgoing cards and receipts in the work stream", () => {
    const sent = { ...entry("id_peer 发来 mail:\nsent", "mailbox_out", 6), mail_card: { ...card, direction: "out" as const, opened_turn: true as const } };
    const receipt = entry("[mailbox] id_peer 已读", "mailbox_out_status", 7);
    expect(isStreamMailEntry(sent)).toBe(true);
    expect(isStreamMailEntry(receipt)).toBe(true);
    expect(isOutgoingMailEntry(sent)).toBe(true);
    expect(isOutgoingMailEntry(receipt)).toBe(true);
  });

  it("leaves non-mail system entries in the bubble", () => {
    expect(isStreamMailEntry(timer)).toBe(false);
    expect(isStreamMailEntry(entry("go"))).toBe(false);
  });

  // The same renderer serves the user bubble and the work stream, and the
  // card's direction comes from the entry alone — never from the container
  // it happens to be placed in. Colours, face and alignment of both
  // directions are verified in a real browser (timer-ui-acceptance.mjs).
  it("renders one mail card whose direction is the entry's, in either place", () => {
    const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
    expect(source).toContain('if (systemKind === "mailbox") return <MailboxEntryMessage entry={entry} />;');
    const mailboxMessage = source.slice(source.indexOf("function MailboxEntryMessage("), source.indexOf("function renderUserEntryMessage("));
    expect(mailboxMessage).toContain("const outgoing = isOutgoingMailEntry(entry);");
    expect(mailboxMessage).not.toMatch(/turn-user-frame|user-supplement|closest\(/);
    // The party card and the one-line notice both carry that direction.
    expect(mailboxMessage.match(/data-direction=\{outgoing \? "out" : "in"\}/g)?.length).toBe(2);
    expect(mailboxMessage).not.toContain('kind === "mailbox_out_status"');
  });
});

describe("user message history", () => {
  it("emits one item per rendered user bubble and keeps turn order", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [entry("第一条")], 1000),
      turn("turn-2", [entry("第二条")], 2000),
      turn("turn-3", [entry("第三条")], 3000),
    ]);
    expect(items.map((item) => item.turnId)).toEqual([
      "turn-1",
      "turn-2",
      "turn-3",
    ]);
    expect(items.map((item) => item.preview)).toEqual([
      "第一条",
      "第二条",
      "第三条",
    ]);
  });

  it("drops turns whose entries are never rendered as user bubbles", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [entry("真实输入")]),
      turn("turn-2", [entry("批准", "approval")]),
      turn("turn-3", [entry("直接继续", "resume_directly")]),
      turn("turn-4", []),
    ]);
    expect(items.map((item) => item.turnId)).toEqual(["turn-1"]);
  });

  it("keeps supplements inside their turn instead of creating extra steps", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [
        entry("主体问题", "task", 1000),
        entry("补充说明", "supplement", 2000),
      ]),
    ]);
    expect(items).toHaveLength(1);
    expect(items[0].entryCount).toBe(2);
    expect(items[0].text).toBe("主体问题\n\n补充说明");
    expect(items[0].createdAtMs).toBe(1000);
  });

  // A mail that joined a human-requested Turn renders in the work stream, so
  // it is not part of the bubble and does not count as a bubble entry.
  it("counts only bubble entries of a mixed Turn", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [
        entry("[mailbox] peer 发来 mail: 请继续", "mailbox"),
        entry("把结果整理一下", "task"),
      ]),
    ]);
    expect(items[0].text).toBe("把结果整理一下");
    expect(items[0].entryCount).toBe(1);
  });

  // The opening mail is the bubble: one row, its text, the whole card as entry.
  it("counts the opening mail as the bubble entry", () => {
    const opened = { ...entry("[mailbox] peer 发来 mail: 请继续", "mailbox"), mail_card: { version: 1 as const, mail_id: "m", direction: "in" as const, sender: { id: "peer" }, recipients: [], opened_turn: true as const } };
    const items = userMessageHistoryItems([turn("turn-1", [opened])]);
    expect(items).toHaveLength(1);
    expect(items[0].text).toContain("请继续");
    expect(items[0].entryCount).toBe(1);
  });

  // A Turn made only of stream mail has no bubble and therefore no history row.
  it("gives a stream-only Turn no history row", () => {
    expect(userMessageHistoryItems([turn("turn-1", [entry("[mailbox] peer 发来 mail: 请继续", "mailbox")])])).toEqual([]);
    expect(userMessageHistoryItems([turn("turn-1", [entry("[mailbox] peer 已读", "mailbox_status")])])).toEqual([]);
    expect(isSystemTriggeredUserEntry(entry("x", "mailbox_status"))).toBe(true);
    // No kind, no evidence: a bare "[mailbox] " text is not a system entry.
    expect(isSystemTriggeredUserEntry(entry("[mailbox] legacy"))).toBe(false);
    expect(isSystemTriggeredUserEntry(entry("普通输入"))).toBe(false);
  });

  // An admitted external request (Feishu / General API) is the requester's
  // own message: it is not a runtime notice, so the bubble renders it like
  // hand-typed input and the history lists it as human input, in either
  // language of the Host's source line.
  it("counts an external request as human input, not a system notice", () => {
    for (const text of [
      "飞书请求来源: {\"platform\":\"feishu\"}\n\ntimem 团队进展汇报一下",
      "Request source: {\"platform\":\"http\"}\n\nsummarize the team's progress",
    ]) {
      const external = entry(text, "external_request", 2);
      expect(isSystemTriggeredUserEntry(external)).toBe(false);
      const t = turn("turn-ext", [external, entry("[mailbox] peer 发来 mail: 请继续", "mailbox_status", 3)]);
      // The request is the bubble; the receipt renders in the work stream.
      expect(userMessageHistoryItems([t])[0].text).toBe(text);
      expect(userMessageHistoryItems([t])[0].entryCount).toBe(1);
    }
  });

  it("collapses whitespace and truncates by character count", () => {
    expect(previewUserMessageText("  a\n\n b\tc  ")).toBe("a b c");
    expect(previewUserMessageText("   ")).toBe("");
    const long = "记".repeat(USER_MESSAGE_HISTORY_PREVIEW_CHARS + 10);
    const preview = previewUserMessageText(long);
    expect(Array.from(preview)).toHaveLength(
      USER_MESSAGE_HISTORY_PREVIEW_CHARS + 1,
    );
    expect(preview.endsWith("…")).toBe(true);
    expect(previewUserMessageText("12345", 3)).toBe("123…");
  });
});
