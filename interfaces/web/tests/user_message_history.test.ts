import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { WebTurn, WebTurnUserEntry } from "../src/protocol";
import {
  isOutgoingMailEntry,
  isStreamMailEntry,
  isSystemTriggeredUserEntry,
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

  it("moves mid-turn mail into the work stream when a human started the turn", () => {
    const t = turn("t1", [entry("fix the bug"), mail, status]);
    expect(isStreamMailEntry(mail, t)).toBe(true);
    expect(isStreamMailEntry(status, t)).toBe(true);
    expect(isStreamMailEntry(t.user_entries[0], t)).toBe(false);
  });

  it("keeps mail in the opening bubble when the mail itself started the turn", () => {
    const t = turn("t2", [mail, status]);
    expect(isStreamMailEntry(mail, t)).toBe(false);
    expect(isStreamMailEntry(status, t)).toBe(false);
  });

  // Mail the Agent sent is its own act in both scenes: it never takes a
  // place in the user bubble, whether or not a human started the Turn.
  it("always moves outgoing mail into the work stream", () => {
    const sent = entry("hi bob", "mailbox_out", 2);
    const receipt = entry("", "mailbox_out_status", 3);
    for (const t of [turn("t5", [entry("send it"), sent, receipt]), turn("t6", [sent, receipt])]) {
      expect(isStreamMailEntry(sent, t)).toBe(true);
      expect(isStreamMailEntry(receipt, t)).toBe(true);
      expect(isOutgoingMailEntry(sent)).toBe(true);
      expect(isOutgoingMailEntry(receipt)).toBe(true);
    }
    expect(isOutgoingMailEntry(mail)).toBe(false);
    expect(isOutgoingMailEntry(timer)).toBe(false);
  });

  it("does not move timers or legacy [mailbox] text without a human entry", () => {
    expect(isStreamMailEntry(timer, turn("t3", [timer]))).toBe(false);
    expect(isStreamMailEntry(timer, turn("t4", [entry("go"), timer]))).toBe(false);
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

  it("prefers human input over machine-triggered entries in a mixed bubble", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [
        entry("[mailbox] peer 发来 mail: 请继续", "mailbox"),
        entry("把结果整理一下", "task"),
      ]),
    ]);
    expect(items[0].text).toBe("把结果整理一下");
    expect(items[0].entryCount).toBe(2);
  });

  it("falls back to the notice text when the bubble is system-only", () => {
    const items = userMessageHistoryItems([
      turn("turn-1", [entry("[mailbox] peer 发来 mail: 请继续", "mailbox_status")]),
    ]);
    expect(items[0].text).toContain("请继续");
    expect(isSystemTriggeredUserEntry(entry("x", "mailbox_status"))).toBe(true);
    expect(isSystemTriggeredUserEntry(entry("[mailbox] legacy"))).toBe(true);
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
      // A frame that mixes the request with a notice keeps the request as the
      // human entry, exactly like a task would.
      expect(userMessageHistoryItems([t])[0].text).toBe(text);
      expect(userMessageHistoryItems([t])[0].entryCount).toBe(2);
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
