import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MarkdownContent } from "../src/markdown_render";
import { MarkdownContentFull } from "../src/markdown_pipeline";
import { diagramScales } from "../src/mermaid_diagram";
import { renderDiagram } from "../src/mermaid_render";

describe("Mermaid in Markdown answers", () => {
  it("only opts in explicit, complete Mermaid blocks, before and after syntax highlighting", () => {
    for (const component of [MarkdownContent, MarkdownContentFull]) {
      const render = (text: string) => renderToStaticMarkup(createElement(component, { text }));
      const graph = "flowchart LR\nA[输入] --> B[结果]";
      for (const open of ["```mermaid", "~~~Mermaid", "````mermaid"]) {
        const partial = `${open}\n${graph}`;
        for (const tail of ["", "\n", "\n  `", "\n    ```", "\n> ```", "\n~~~ extra"]) {
          expect(render(partial + tail)).not.toContain('class="mermaid-diagram"');
        }
        const html = render(`Intro\n\n${partial}\n${open.slice(0, -7)}\n\nAfter`);
        expect(html).toContain('class="mermaid-diagram"');
        expect(html).toContain("A[输入] --&gt; B[结果]");
        expect(html).toContain("After");
      }
      expect(render("```mermaid\r\nflowchart LR\r\nA --> B\r\n````")).toContain('class="mermaid-diagram"');
      expect(render("> ```mermaid\n> flowchart LR\n> A --> B\n> ```")).toContain('class="mermaid-diagram"');
      for (const text of [graph, "`mermaid`", `\`\`\`text\n${graph}\n\`\`\``, `\`\`\`\n${graph}\n\`\`\``, `~~~~mermaid\n${graph}\n~~~`]) {
        expect(render(text)).not.toContain('class="mermaid-diagram"');
      }
    }
  });

  it.each([
    "flowchart LR\nA[提交申请] --> B[等待审批]",
    "sequenceDiagram\n用户->>助手: 画图",
    "stateDiagram-v2\nPending --> Ready",
    "classDiagram\nAnimal <|-- Dog",
    "erDiagram\nCUSTOMER ||--o{ ORDER : places",
    "mindmap\n  root((Root))\n    Branch",
  ])("renders the supported syntax locally without a document: %s", async source => {
    const result = await renderDiagram(source, false);
    expect(result.width).toBeGreaterThan(0);
    expect(result.height).toBeGreaterThan(0);
    expect(result.src.startsWith("data:image/svg+xml;")).toBe(true);
    const svg = decodeURIComponent(result.src.split(",")[1]);
    expect(svg).toMatch(/^<svg .*<text/s);
    if (source.includes("提交申请")) expect(svg).toContain("提交申请");
  });

  it("rejects invalid, unsupported, oversized and configuration-bearing inputs", async () => {
    for (const source of ["flowchart LR\nA -->", "not-a-diagram", "pie\n\"A\": 2", "flowchart TB\n" + "a".repeat(12001),
      "flowchart LR\n" + Array.from({ length: 125 }, (_, i) => `a${i}`).join(" --> "),
      "%%{init: {}}%%\nflowchart TD\nA --> B", "---\nconfig: {}\n---\nflowchart TD\nA --> B"]) {
      await expect(renderDiagram(source, true)).rejects.toThrow();
    }
  });
});

describe("Mermaid viewport", () => {
  it.each([[8192, 160], [120, 8192], [2400, 2600], [480, 240]])(
    "fits a %d × %d image in either orientation and permits zooming past fit",
    (width, height) => {
      for (const [w, h] of [[320, 700], [1440, 800]]) {
        const { fit, max, min } = diagramScales({ width, height }, w, h, true);
        expect(fit).toBeCloseTo(Math.min(w / width, h / height));
        expect(min).toBeGreaterThan(0);
        expect(min).toBeLessThan(fit);
        expect(max).toBeGreaterThan(fit);
        expect(max * Math.max(width, height)).toBeLessThanOrEqual(16384);
        expect(width * height * max ** 2).toBeLessThanOrEqual(32_000_001);
      }
    },
  );

  it("does not overstretch a small inline image and allows enlargement in the full viewer", () => {
    const image = { width: 180, height: 120 };
    expect(diagramScales(image, 900, 700, false).fit).toBe(1);
    expect(diagramScales(image, 900, 700, true).fit).toBeGreaterThan(1);
  });
});
