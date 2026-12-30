import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { setLocale } from "../src/i18n";
import { ChoiceReplyReceipt, choiceCommandRef, choiceOutcomeLabel, choiceSettledForEntry } from "../src/choice_card";
import type { Choice, WebTurnUserEntry } from "../src/protocol";
import { sessionTurnKey } from "../src/view_model";

const question = "要用哪个目录作为工作区？";
const choice = (state: Choice["state"], answer?: Choice["answer"]): Choice => ({
  id: "c1", session_id: "s", turn_id: "t", question, options: ["甲", "乙"],
  deadline_ms: null, state, answer: answer ?? null,
});
const entry = (command_id?: string): Pick<WebTurnUserEntry, "command_id"> => ({ command_id });

describe("settled choice receipt", () => {
  it("shows the question as text with the outcome under it, no card frame", () => {
    setLocale("zh");
    const html = renderToStaticMarkup(<ChoiceReplyReceipt choice={choice("answered", { option_index: 1 })} />);
    expect(html).toContain('data-choice-receipt');
    expect(html).toContain(`>${question}</div>`);
    expect(html).toContain("已选：乙");
    expect(html).not.toContain("choice-card");
    expect(html).not.toContain("<h2");
    setLocale("en");
    expect(renderToStaticMarkup(<ChoiceReplyReceipt choice={choice("timed_out")} />)).toContain("timed out");
  });

  it("names an undelivered pick instead of implying the Agent received it", () => {
    setLocale("zh");
    expect(choiceOutcomeLabel(choice("cancelled", { option_index: 0 }), (k, p) => `${k}:${JSON.stringify(p ?? {})}`)).toBe('choice.notDeliveredOption:{"option":"甲"}');
    expect(choiceOutcomeLabel(choice("cancelled"), (k) => k)).toBe("choice.cancelled");
    expect(choiceOutcomeLabel(choice("pending"), (k) => k)).toBeNull();
  });
});

describe("choice reply correlation", () => {
  // The Host stamps `choice:{turn_id}:{card_id}` on the entry it records
  // (applications/timem/src/server/choice.rs). Only that id correlates.
  const choices = new Map([[sessionTurnKey("s", "t"), [choice("answered", { option_index: 1 }), choice("pending")]]]);

  it("reads the asking Turn and card out of the Host's command id only", () => {
    expect(choiceCommandRef(entry("choice:t:c1"))).toEqual({ turnId: "t", cardId: "c1" });
    expect(choiceCommandRef(entry("command-7f3c"))).toBeNull();
    expect(choiceCommandRef(entry("agent_api:choice:t:c1"))).toBeNull();
    expect(choiceCommandRef(entry())).toBeNull();
    expect(choiceCommandRef(entry("choice:t"))).toBeNull();
  });

  it("finds the settled card by the card's Turn, not the entry's, and never a pending one", () => {
    expect(choiceSettledForEntry(entry("choice:t:c1"), choices, "s")?.state).toBe("answered");
    // A reply recorded after its Turn ended is a new Turn's task entry: the
    // entry's own Turn must not matter, the id's Turn does.
    expect(choiceSettledForEntry(entry("choice:t:c1"), choices, "s")).toBe(choices.get(sessionTurnKey("s", "t"))![0]);
    expect(choiceSettledForEntry(entry("choice:t:c1"), choices, "other")).toBeNull();
    expect(choiceSettledForEntry(entry("choice:t:c2"), choices, "s")).toBeNull();
    expect(choiceSettledForEntry(entry("command-1"), choices, "s")).toBeNull();
    // A pending card is never a receipt: the reply has not been published yet.
    const pending = new Map([[sessionTurnKey("s", "t"), [choice("pending")]]]);
    expect(choiceSettledForEntry(entry("choice:t:c1"), pending, "s")).toBeNull();
  });
});
