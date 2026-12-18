import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MarkdownContent } from "../src/markdown_render";
import { MarkdownContentFull } from "../src/markdown_pipeline";
import { diagramScales } from "../src/mermaid_diagram";
import { clearerRoutes, measureRoutes } from "../src/diagram_routes";
import { checkDiagram, renderDiagram } from "../src/mermaid_render";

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

describe("timem_diagram clean and clear layout", () => {
  it.each([
    "flowchart TD\n  A[\"提交订单\"] --> B{\"库存充足？\"}\n  B -->|是| C[\"预留库存\"]\n  B -->|否| D[\"提示缺货\"]\n  C --> E[\"创建支付单\"]",
    "sequenceDiagram\n  participant U as 用户\n  participant S as 服务\n  participant D as 数据库\n  U->>S: 查询订单\n  S->>D: 按编号读取\n  D-->>S: 返回记录\n  S-->>U: 展示结果",
    "stateDiagram-v2\n  [*] --> Draft\n  Draft --> Review: 提交\n  Review --> Draft: 退回\n  Review --> Published: 通过\n  Published --> [*]",
    "classDiagram\n  Reader <|-- FileReader\n  Reader <|-- StreamReader\n  Report --> Reader : uses",
    "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  ORDER ||--|{ LINE_ITEM : contains",
    "mindmap\n  root((发布准备))\n    验证\n      单元测试\n      回归测试\n    交付\n      发布说明\n      回滚方案",
  ])("uses the same dimensions for local checks and real rendering in both themes: %#", async source => {
    const light = await renderDiagram(source, false);
    const dark = await renderDiagram(source, true);
    expect(dark.src).not.toEqual(light.src);
    expect(await checkDiagram(source)).toMatchObject({ ok: true, width: light.width, height: light.height });
  });
  it("distinguishes a crossing from a junction and ignores redundant collinear waypoints", () => {
    const route = (...pairs: number[][]) => ({ points: pairs.map(([x,y]) => ({x,y})) });
    const bar = route([0,50],[40,50],[100,50]);
    const junction = measureRoutes([bar, route([40,0],[40,50])])!;
    expect(junction).toMatchObject({crossings:0, bends:0, length:150});
    const crossing = measureRoutes([bar, route([40,0],[40,100])])!;
    expect(crossing.crossings).toBe(1);
    const indirect = measureRoutes([route([0,0],[0,80],[70,80],[70,0])])!;
    expect(indirect).toMatchObject({detours:1, bends:2, excess:160});
    expect(clearerRoutes({ ...crossing, length:100 }, junction)).toBe(false);
    expect(clearerRoutes({ ...indirect, length:120, excess:50, detours:0 }, indirect)).toBe(true);
  });
  it("flags dense relationships, preserves the direction and never echoes source in diagnostics", async () => {
    const report = await checkDiagram("flowchart TD\nA & B & C --> D & E & F");
    expect(report.routes?.crossings).toBeGreaterThan(0);
    expect(report.warnings?.length).toBeGreaterThan(0);
    const failed = await checkDiagram("flowchart LR\nprivate_label -->");
    expect(failed.ok).toBe(false);
    expect(JSON.stringify(failed)).not.toContain("private_label");
  });
});
