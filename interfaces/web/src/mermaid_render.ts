// Worker-only. No DOM, interaction plugins, user-supplied config or network loaders.
import mermaid from "@mermaid-js/mermaid-base";
import flowchart from "@mermaid-js/diagram-flowchart";
import sequence from "@mermaid-js/diagram-sequence";
import state from "@mermaid-js/diagram-state";
import classDiagram from "@mermaid-js/diagram-class";
import er from "@mermaid-js/diagram-er";
import mindmap from "@mermaid-js/diagram-mindmap";

const ready = mermaid.registerPlugins([flowchart, sequence, state, classDiagram, er, mindmap]);

export async function renderDiagram(source: string, dark: boolean) {
  if (/^[ \t]*---[ \t]*$/m.test(source) || source.includes("%%{")) throw new Error("diagram_config_disabled");
  await ready;
  const { svg, width, height } = await mermaid.render("diagram", source, {
    config: {
      theme: dark ? "dark" : "default", securityLevel: "stricter", linkSchemes: [],
      deterministic: true, output: { cssVariables: false },
      limits: { maxSourceLength: 12000, maxEdges: 160, maxNodes: 120, maxDepth: 10,
        maxOutputLength: 400000, maxLayoutWork: 50000 },
    },
  });
  if (!(width > 0 && height > 0 && width <= 8192 && height <= 8192 && width * height <= 8_000_000)) {
    throw new Error("diagram_dimensions");
  }
  // An image, never live markup: no DOM ids, links, scripts or external resources
  // from a diagram can participate in the surrounding chat document.
  return { src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`, width, height };
}
