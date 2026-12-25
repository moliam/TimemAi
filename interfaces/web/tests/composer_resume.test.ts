import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../src/i18n/strings.zh";
import { isVisibleUserEntry } from "../src/user_message_history";

const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");

describe("composer direct resume", () => {
  it("shows state-specific Chinese guidance", () => {
    expect(source).toContain('t("composer.placeholderQueue")');
    expect(source).toContain('t("composer.placeholderDirect")');
    expect(zh.composer.placeholderQueue).toBe("在 Timem思考时继续输入补充对话...");
    expect(zh.composer.placeholderDirect).toBe("输入问题，或按发送直接继续...");
  });

  it("requires confirmation before an idle empty submit and sends explicit intent", () => {
    expect(source).toContain('window.confirm(t("composer.emptyContinueConfirm"))');
    expect(zh.composer.emptyContinueConfirm).toBe("未输入内容，是否让Timem直接继续");
    expect(source).toMatch(
      /activeSession\.state !== "working" && !liveDraft\.trim\(\)[\s\S]*onSendForSession\([\s\S]*clientId\("resume"\)[\s\S]*true,\s*true,/,
    );
    expect(source).not.toMatch(
      /className="send-button"[\s\S]{0,500}!hasDraftText/,
    );
  });

  it("keeps the internal resume instruction out of user message bubbles", () => {
    const entries = ["resume_directly", "task", "approval", "supplement"].map((kind) => ({
      kind, text: "same text", created_at_ms: 1,
    }));
    expect(entries.filter(isVisibleUserEntry).map((entry) => entry.kind)).toEqual([
      "task", "supplement",
    ]);
  });
});
