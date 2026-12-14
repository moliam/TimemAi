import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MarkdownContentFull as MarkdownContent } from "../src/markdown_pipeline";

function body(markdown: string) {
  return renderToStaticMarkup(createElement(MarkdownContent, { text: markdown }))
    .replace(/^<div class="markdown-body">/, "")
    .replace(/<\/div>$/, "");
}

describe("bold whose closing marker follows punctuation", () => {
  it("renders bold that CommonMark's flanking rules reject", () => {
    // User report (session 4o08qy): a bolded sentence ending with its own
    // period and continuing without a space showed literal `**`.
    expect(body("**对。**更准确的结论")).toBe("<p><strong>对。</strong>更准确的结论</p>");
    expect(body("**对.**more text")).toBe("<p><strong>对.</strong>more text</p>");
    expect(body("x **对。**y")).toBe("<p>x <strong>对。</strong>y</p>");
    expect(body("**对！**GEMM")).toBe("<p><strong>对！</strong>GEMM</p>");
    expect(body("**对，**GEMM")).toBe("<p><strong>对，</strong>GEMM</p>");
    expect(body("**(对)**GEMM")).toBe("<p><strong>(对)</strong>GEMM</p>");
    expect(body("**“对”**GEMM")).toBe("<p><strong>“对”</strong>GEMM</p>");
  });

  it("renders inside GFM table cells", () => {
    const html = body("| 说法 | 判断 |\n|---|---|\n| 支持 GEMM | **对。**GEMM 是通用算子。 |\n| 都能吃满 | **不成立。**效率不同。 |");
    expect(html).toContain("<td><strong>对。</strong>GEMM 是通用算子。</td>");
    expect(html).toContain("<td><strong>不成立。</strong>效率不同。</td>");
    expect(html).not.toContain("**");
  });

  it("leaves text CommonMark already accepted unchanged", () => {
    expect(body("**对。** 更准确")).toBe("<p><strong>对。</strong> 更准确</p>");
    expect(body("**对**。更准确")).toBe("<p><strong>对</strong>。更准确</p>");
    expect(body("**a.b**c")).toBe("<p><strong>a.b</strong>c</p>");
    expect(body("是**预算效率参数，不是实测效率**；算出")).toBe("<p>是<strong>预算效率参数，不是实测效率</strong>；算出</p>");
    expect(body("**粗体** 与 *斜体* 混排")).toBe("<p><strong>粗体</strong> 与 <em>斜体</em> 混排</p>");
  });

  it("leaves triple-star bold+italic leftovers fully literal instead of mangling them", () => {
    // `***…***` runs that CommonMark cannot close (punctuation before the
    // closing run, text right after it) must stay verbatim: re-pairing two
    // asterisks out of each three-star run used to surface stray `*`
    // characters around a mangled bold (`<strong>*对。</strong>*更`).
    expect(body("***对。***更准确的结论")).toBe("<p>***对。***更准确的结论</p>");
    expect(body("***Correct.***Next")).toBe("<p>***Correct.***Next</p>");
    expect(body("****更准确的结论")).toBe("<p>****更准确的结论</p>");
    // The `**` rescue still applies next to longer asterisk runs.
    expect(body("x ***a。***y **b。**z")).toBe("<p>x ***a。***y <strong>b。</strong>z</p>");
  });

  it("does not touch code, unpaired or space-padded markers", () => {
    expect(body("`**对。**x`")).toBe("<p><code>**对。**x</code></p>");
    expect(body("```\n**对。**x\n```")).toContain("**对。**x");
    expect(body("a ** b ** c")).toBe("<p>a ** b ** c</p>");
    expect(body("** 孤立 **")).toBe("<p>** 孤立 **</p>");
    expect(body("2 * 3 * 4 = 24")).toBe("<p>2 * 3 * 4 = 24</p>");
    expect(body("**未闭合")).toBe("<p>**未闭合</p>");
  });
});
