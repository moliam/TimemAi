import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { systemEntryKind } from "../src/user_message_history";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";

const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const styles = readFileSync(
  new URL("../src/styles.css", import.meta.url),
  "utf8",
);

describe("work stream supplement echo", () => {
  const protocol = readFileSync(new URL("../src/protocol.ts", import.meta.url), "utf8");

  it("carries the full user entry so attachments, roles and mailbox/timer heads render like the user frame", () => {
    // The work-stream echo used to receive only `detail: entry.text`, which
    // rendered a bare one-line version (or nothing for attachments/mail).
    expect(protocol).toContain("userEntry?: WebTurnUserEntry;");
    expect(main).toContain("userEntry: entry,");
    // Both surfaces must share one body renderer so they cannot drift apart.
    const uses = main.match(/<UserEntryContent entry=\{/g) ?? [];
    expect(uses.length).toBeGreaterThanOrEqual(2);
    expect(main).toContain("function UserEntryContent(");
  });

  it("keeps the user-font treatment on the supplement echo", () => {
    expect(main).not.toContain('turn-work-item thinking user-supplement');
    expect(styles).toMatch(
      /\.turn-work-item\.user-supplement \{[^}]*font-family: var\(--user-other-font\)/,
    );
  });
});

describe("mailbox system notices", () => {
  it.each([
    ["task", "ordinary message", null],
    ["task", "[timer:example] literal text", null],
    ["supplement", "[timer:example] literal text", null],
    ["mailbox_status", "receipt", "mailbox"],
    ["mailbox", "[timer:example] delivery", "mailbox"],
    ["resource_observation", "[timer:example] observation", "resource_observation"],
    ["timer", "prompt without a name or prefix", "timer"],
  ] as const)("classifies %s by source, not by the parsed text (%s)", (kind, text, expected) => {
    expect(systemEntryKind({ kind, text, created_at_ms: 0 })).toBe(expected);
  });

  it("keeps the mail glyph in the text flow rather than in a standalone badge", () => {
    expect(main).toContain('className="mailbox-entry-glyph"');
    expect(main).not.toContain('className="mailbox-entry-badge"');
    expect(styles).toMatch(/\.mailbox-entry-glyph \{[^}]*display: inline-block/);
  });

  it("uses the neutral system background and smaller type", () => {
    expect(styles).toMatch(
      /\.turn-user-content\.system-only \{[^}]*background: #cdd4da/,
    );
    expect(styles).toMatch(
      /:root\[data-theme="light"\] \.turn-user-content\.system-only \{[^}]*background: #e6eaee/,
    );
    expect(styles).toMatch(
      /\.turn-user-entry\.system-triggered \{[^}]*font-size: 12px/,
    );
  });

  it("renders a system-only frame without the user bubble background", () => {
    expect(main).toMatch(
      /turn-user-content\$\{systemOnlyFrame \? " system-only" : ""\}/,
    );
  });

  // The transparent treatment belongs to a frame whose entries are all mail;
  // a system frame that also carries a non-mail entry keeps the system fill,
  // so no entry is left as bare text on the page background.
  it("keeps the system fill when a mail frame also carries a non-mail entry", () => {
    expect(styles).toMatch(
      /\.turn-user-content\.system-only:has\(\.turn-user-entry\.mailbox\):not\(:has\(\.turn-user-entry:not\(\.mailbox\)\)\) \{ background: transparent/,
    );
    expect(styles).not.toMatch(
      /\.turn-user-content\.system-only:has\(\.turn-user-entry\.mailbox\) \{/,
    );
  });
});

describe("the viewed Agent's own mark on a mail card", () => {
  // The mark is a plain accessible text placed in the identity before the
  // name/id, as the visual review settled: no new colour block or icon.
  it("names the viewed Agent from the Host's mailbox snapshot only", () => {
    const pane = main.slice(main.indexOf("function SessionTimelinePane("));
    expect(pane).toMatch(/mailboxSelfName=\{mailboxBySession\[session\.session_id\]\?\.mailbox_name\}/);
    // The hook sits before any early return so the call order never changes.
    const message = main.slice(main.indexOf("function MailboxEntryMessage("));
    const hookAt = message.indexOf("useContext(MailboxSelfNameContext)");
    expect(hookAt).toBeGreaterThan(-1);
    expect(hookAt).toBeLessThan(message.indexOf("if (!mail) {"));
    expect(message).toMatch(/const markSelf = selfName !== undefined && !outgoing && card\?\.direction === "in";/);
    expect(message).toMatch(/self=\{markSelf && party\.id === selfName\}/);
    // No derivation from a session id or a display name anywhere in src.
    expect(main).not.toMatch(/selfName\s*=\s*[^;]*(session_id|display_name)/);
  });

  it("keeps the mark with the following name or id and leaves the phone id rules alone", () => {
    expect(styles).toMatch(/\.mail-party-self \{ white-space: nowrap; margin-inline-end: 4px; \}/);
    expect(styles).toMatch(/\.mail-party-self \+ \.mail-party-name::before, \.mail-party-self \+ \.mail-party-id::before \{ content: "\\2060"; \}/);
    // Forcing the id visible would undo the phone rule that hides a repeated id.
    expect(styles).not.toMatch(/\.mail-party-self[^\n]*!important/);
    expect(styles).not.toMatch(/\.mail-party-self[^{}]*\{[^}]*background/);
    expect(zh.mailbox.cardSelf).toBe("(我)");
    expect(en.mailbox.cardSelf).toBe("(me)");
  });
});
