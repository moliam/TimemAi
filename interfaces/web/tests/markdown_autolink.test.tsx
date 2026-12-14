import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MarkdownContentFull as MarkdownContent } from "../src/markdown_pipeline";

function body(markdown: string) {
  return renderToStaticMarkup(createElement(MarkdownContent, { text: markdown }))
    .replace(/^<div class="markdown-body">/, "")
    .replace(/<\/div>$/, "");
}

// The `markdown-address-link` class marks a link whose label is the bare
// address, so the expectation shows both the href and the visible text.
function link(url: string, rest: string) {
  return `<a class="markdown-external-link markdown-address-link" href="${url}" target="_blank" rel="noopener noreferrer">${url}</a>${rest}`;
}

describe("bare URLs followed by full-width punctuation", () => {
  it("ends the autolink at the first Unicode punctuation and keeps the rest as text", () => {
    // User report (session tb1joy): the link ran through `（rev` up to the
    // next space.
    expect(
      body("《马赫 L100 演进思考》已写入 https://li.feishu.cn/wiki/LGBfwAXqLiKgCAk5NzbczVXsnHd（rev 9，8 章 4 表）。"),
    ).toBe(`<p>《马赫 L100 演进思考》已写入 ${link("https://li.feishu.cn/wiki/LGBfwAXqLiKgCAk5NzbczVXsnHd", "（rev 9，8 章 4 表）。")}</p>`);
    expect(body("见 https://example.com/doc，然后告诉我。")).toBe(
      `<p>见 ${link("https://example.com/doc", "，然后告诉我。")}</p>`,
    );
    expect(body("链接：https://example.com/x）结束")).toBe(`<p>链接：${link("https://example.com/x", "）结束")}</p>`);
    expect(body("参见 https://example.com/a。下一句")).toBe(`<p>参见 ${link("https://example.com/a", "。下一句")}</p>`);
    expect(body("见 https://example.com/doc（注释）。")).toBe(
      `<p>见 ${link("https://example.com/doc", "（注释）。")}</p>`,
    );
    // Non-ASCII symbols belong to the same class the parser uses for domains.
    expect(body("见 https://example.com/a→下一步")).toBe(`<p>见 ${link("https://example.com/a", "→下一步")}</p>`);
  });

  it("trims www literals while keeping their visible label, and leaves email literals alone", () => {
    // The parser links `www.` literals to `http://` but keeps the visible
    // label as the bare `www.` address; trimming must preserve that label.
    expect(body("见 www.example.com（注）。")).toBe(
      `<p>见 <a class="markdown-external-link" href="http://www.example.com" target="_blank" rel="noopener noreferrer">www.example.com</a>（注）。</p>`,
    );
    // GFM email literals stop before full-width punctuation on their own.
    expect(body("联系 foo@bar.com，谢谢。")).toBe(
      `<p>联系 <a class="markdown-external-link" href="mailto:foo@bar.com" target="_blank" rel="noopener noreferrer">foo@bar.com</a>，谢谢。</p>`,
    );
  });

  it("trims every autolink literal in a paragraph", () => {
    expect(body("见 https://a.example/x（一）与 https://b.example/y，完。")).toBe(
      `<p>见 ${link("https://a.example/x", "（一）与 ")}${link("https://b.example/y", "，完。")}</p>`,
    );
  });

  it("works inside headings, lists and table cells", () => {
    expect(body("## 文章 https://example.com/a（注）")).toBe(`<h2>文章 ${link("https://example.com/a", "（注）")}</h2>`);
    expect(body("- 见 https://example.com/a（注）")).toBe(`<ul>\n<li>见 ${link("https://example.com/a", "（注）")}</li>\n</ul>`);
    expect(body("| 文章 | 备注 |\n|---|---|\n| https://example.com/a（注） | b |")).toContain(`<td>${link("https://example.com/a", "（注）")}</td>`);
  });

  it("leaves ASCII-only URLs and half-width punctuation to the parser", () => {
    expect(body("见 https://example.com/doc (注释)。")).toBe(`<p>见 ${link("https://example.com/doc", " (注释)。")}</p>`);
    expect(body("见 https://example.com/doc, 然后")).toBe(`<p>见 ${link("https://example.com/doc", ", 然后")}</p>`);
    // No space after the comma: the parser keeps it inside the URL, as before.
    expect(body("见 https://example.com/doc,然后")).toBe(
      `<p>见 <a class="markdown-external-link markdown-address-link" href="https://example.com/doc,%E7%84%B6%E5%90%8E" target="_blank" rel="noopener noreferrer">https://example.com/doc,然后</a></p>`,
    );
    expect(body("见 https://example.com/doc, next")).toBe(`<p>见 ${link("https://example.com/doc", ", next")}</p>`);
    expect(body("见 https://example.com/(a)（注）。")).toBe(`<p>见 ${link("https://example.com/(a)", "（注）。")}</p>`);
    // Static markup escapes `&` in the attribute only.
    expect(body("见 https://x.com/?a=1&b=2，然后")).toBe(`<p>见 ${link("https://x.com/?a=1&amp;b=2", "，然后")}</p>`);
    // ASCII punctuation right before the cut is kept, as it is before a space.
    expect(body("见 https://example.com/a.（注）")).toBe(`<p>见 ${link("https://example.com/a.", "（注）")}</p>`);
  });

  it("keeps non-ASCII letters in the path and leaves explicit links alone", () => {
    // Non-ASCII letters are kept in the path; react-dom percent-encodes them
    // in the attribute, the visible label stays raw.
    const cjk = (url: string, rest: string) =>
      `<a class="markdown-external-link markdown-address-link" href="${encodeURI(url)}" target="_blank" rel="noopener noreferrer">${url}</a>${rest}`;
    expect(body("见 https://example.com/文章（注）")).toBe(`<p>见 ${cjk("https://example.com/文章", "（注）")}</p>`);
    expect(body("见 https://example.com/文章/第2页")).toBe(`<p>见 ${cjk("https://example.com/文章/第2页", "")}</p>`);
    // Explicit syntax: the user chose the destination, the text is a label.
    expect(body("见 [文档](https://example.com/a)（注）")).toBe(
      `<p>见 <a class="markdown-external-link" href="https://example.com/a" target="_blank" rel="noopener noreferrer">文档</a>（注）</p>`,
    );
    expect(body("见 [https://example.com/a](https://example.com/a)（注）")).toBe(
      `<p>见 <a class="markdown-external-link markdown-address-link" href="https://example.com/a" target="_blank" rel="noopener noreferrer">https://example.com/a</a>（注）</p>`,
    );
    expect(body("见 <https://example.com/a（注）>")).toBe(`<p>见 ${cjk("https://example.com/a（注）", "")}</p>`);
  });

  it("does not touch code", () => {
    expect(body("`https://example.com/a（注）`")).toBe("<p><code>https://example.com/a（注）</code></p>");
    expect(body("```\nhttps://example.com/a（注）\n```")).toContain("https://example.com/a（注）");
    expect(body("```\nhttps://example.com/a（注）\n```")).not.toContain("<a ");
  });
});
