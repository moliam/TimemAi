import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");

function rule(selector: string): string {
  const start = styles.indexOf(`${selector} {`);
  expect(start, `${selector} rule missing`).toBeGreaterThanOrEqual(0);
  return styles.slice(start, styles.indexOf("}", start));
}

describe("work stream typography follows the agent font choice", () => {
  it("gives the live stream area the agent font family and weight", () => {
    // 归档后的 Thought/Action 由 .turn-assistant-frame 提供 agent 字体；流式区不在
    // 那个容器里，必须自己声明，否则工具行会退回 :root 的 --ui-font。
    const stream = rule(".turn-stream-tools");
    expect(stream).toContain(
      "font-family: var(--agent-other-font), var(--agent-chinese-font), sans-serif;",
    );
    expect(stream).toContain("font-weight: var(--agent-font-weight)");
  });

  it("keeps the archived frame on the same agent typography", () => {
    const frame = rule(".turn-assistant-frame, .turn-final-delivery");
    expect(frame).toContain(
      "font-family: var(--agent-other-font), var(--agent-chinese-font), sans-serif;",
    );
    expect(frame).toContain("font-weight: var(--agent-font-weight)");
  });

  it("does not pin a UI font on rows inside the stream", () => {
    // 行级只允许覆盖等宽/字号；一旦写死 --ui-font 就会盖掉容器继承的 agent 字体。
    for (const selector of [".stream-tool-row", ".stream-tool-head", ".turn-work-item"]) {
      expect(rule(selector)).not.toContain("font-family: var(--ui-font)");
    }
  });

  it("renders the live stream inside the delivery that owns the agent font", () => {
    // 结构契约：StreamActivityPresentation 必须挂在 .turn-answer-delivery 下，
    // 与 .turn-final-delivery 同级，两边共用上面那条 agent 字体声明。
    expect(source).toContain('className="turn-stream-tools"');
    expect(source).toContain('className="turn-answer-delivery"');
  });


  it("keeps archived thought text on the agent font instead of the tool mono face", () => {
    // 用户反馈：流式时"思考"是 agent 字体，折叠进 run 后被工具面的 !important
    // 等宽规则改成等宽——"先对后错"。思考文本属于正文，必须排除在工具面之外。
    expect(styles).toContain(
      '.stream-tool-run :where(button, span, b, code, pre, div):not(.stream-thought-text):not(.stream-thought-text *)',
    );
    expect(styles).toContain(
      '.tool-activity-group :where(summary, span, b, code, pre, div):not(.stream-thought-text):not(.stream-thought-text *)',
    );
    expect(styles).toContain(
      '.tool-activity :where(summary, span, b, code, pre, div):not(.stream-thought-text):not(.stream-thought-text *)',
    );
    // The three tool-face carriers all still carry the mono rule with !important.
    expect(styles.match(/font-family: "IBM Plex Mono", "SFMono-Regular", Consolas, monospace !important;/g)?.length).toBe(1);
    // The answer delivery container inherits the agent face so no direct child
    // leaks the UI font while streaming or after archive.
    expect(styles).toContain('.turn-answer-delivery { margin-top: 15px; min-width: 0; font-family: var(--agent-other-font), var(--agent-chinese-font), sans-serif; font-weight: var(--agent-font-weight); }');
  });
});
