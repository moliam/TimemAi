import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { setLocale } from "../src/i18n";
import { ChoiceSettledRow, choiceOutcomeLabel } from "../src/choice_card";
import type { Choice } from "../src/protocol";

const choice = (state: Choice["state"], answer?: Choice["answer"]): Choice => ({
  id: "c1", session_id: "s", turn_id: "t", question: "要用哪个目录作为工作区？", options: ["甲", "乙"],
  deadline_ms: null, state, answer: answer ?? null,
});

describe("settled choice row", () => {
  it("is one line with the outcome and the question only in the title", () => {
    setLocale("zh");
    const html = renderToStaticMarkup(<ChoiceSettledRow choice={choice("answered", { option_index: 1 })} />);
    expect(html).toContain('class="choice-settled-row answered"');
    expect(html).toContain("已选：乙");
    expect(html).toContain('title="要用哪个目录作为工作区？"');
    expect(html).not.toContain("choice-card");
    expect(html).not.toContain("<h2");
    setLocale("en");
    expect(renderToStaticMarkup(<ChoiceSettledRow choice={choice("timed_out")} />)).toContain("timed out");
  });

  it("names an undelivered pick instead of implying the Agent received it", () => {
    setLocale("zh");
    expect(choiceOutcomeLabel(choice("cancelled", { option_index: 0 }), (k, p) => `${k}:${JSON.stringify(p ?? {})}`)).toBe('choice.notDeliveredOption:{"option":"甲"}');
    expect(choiceOutcomeLabel(choice("cancelled"), (k) => k)).toBe("choice.cancelled");
    expect(choiceOutcomeLabel(choice("pending"), (k) => k)).toBeNull();
  });
});
