// Worker-only. No DOM, interaction plugins, user-supplied config or network loaders.
import mermaid from "@mermaid-js/mermaid-base";
import flowchart from "@mermaid-js/diagram-flowchart";
import sequence from "@mermaid-js/diagram-sequence";
import state from "@mermaid-js/diagram-state";
import classDiagram from "@mermaid-js/diagram-class";
import er from "@mermaid-js/diagram-er";
import mindmap from "@mermaid-js/diagram-mindmap";

import { clearerRoutes, measureRoutes, type Routes } from "./diagram_routes";

// A postLayout observer, scoped to one synchronous render in an isolated
// worker/VM. It keeps only counters, never the graph, labels or source.
let observed: Routes | undefined;
const ready = mermaid.registerPlugins([flowchart, sequence, state, classDiagram, er, mindmap, {
  kind: "extension", id: "timem-route-metrics",
  postLayout(result) {
    if (result.kind === "graph" && result.diagram === "flowchart") observed = measureRoutes(result.layout.edges.values());
    return result;
  },
}]);

function options(dark: boolean, spacing?: { nodeSpacing: number; rankSpacing: number }) {
  return {
    id: "diagram", config: {
      theme: dark ? "dark" as const : "default" as const, securityLevel: "stricter" as const, linkSchemes: [],
      deterministic: true, output: { cssVariables: false }, lineHops: "arc" as const,
      ...(spacing && { flowchart: spacing }),
      limits: { maxSourceLength: 12000, maxEdges: 160, maxNodes: 120, maxDepth: 10,
        maxOutputLength: 400000, maxLayoutWork: 50000 },
    },
  };
}

function layout(source: string, dark: boolean, spacing?: { nodeSpacing: number; rankSpacing: number }) {
  observed = undefined;
  const { svg, width, height, diagramType } = mermaid.renderSync(source, options(dark, spacing));
  if (!(width > 0 && height > 0 && width <= 8192 && height <= 8192 && width * height <= 8_000_000)) {
    throw new Error("diagram_dimensions");
  }
  return { svg, width, height, diagramType, routes: observed as Routes | undefined };
}

async function selectLayout(source: string, dark: boolean) {
  if (/^[ \t]*---[ \t]*$/m.test(source) || source.includes("%%{")) throw new Error("diagram_config_disabled");
  await ready;
  await mermaid.prepare(source, options(dark));
  let best = layout(source, dark);
  const first = best.routes;
  if (first && first.edges <= 48 && (first.crossings || first.detours || first.bends >= 8)) {
    // Try the renderer's own obstacle-aware routing, not a shortcut across
    // nodes. Changing spacing cannot change direction, syntax or semantics.
    for (const [nodeSpacing, rankSpacing] of [[32, 42], [46, 32]]) {
      try {
        const next = layout(source, dark, { nodeSpacing, rankSpacing });
        if (next.routes && best.routes && next.width <= best.width * 1.1 && next.height <= best.height * 1.1 &&
            clearerRoutes(next.routes, best.routes)) best = next;
      } catch {
        // A candidate may exceed layout limits. The validated original wins.
        break;
      }
    }
  }
  return best;
}

export async function renderDiagram(source: string, dark: boolean) {
  const { svg, width, height } = await selectLayout(source, dark);
  return { src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`, width, height };
}

// Also used by the product's isolated, offline checker. Never pass raw parser
// messages (which can contain labels or excerpts) across the tool boundary.
export async function checkDiagram(source: string) {
  try {
    const { width, height, diagramType, routes } = await selectLayout(source, false);
    const warnings = [];
    if (width > 1400 || height > 1800) warnings.push("Large diagram: split into overview and detail.");
    if (Math.max(width / height, height / width) > 4) warnings.push("Extreme aspect ratio: change layout direction or split.");
    if (routes?.crossings) warnings.push("Crossing runs: align siblings with destinations or separate secondary relationships.");
    if (routes?.detours || (routes && routes.bends > 2 * routes.edges)) warnings.push("Indirect routes: simplify groups, compare TD/LR or split the view.");
    return { ok: true, diagramType, width, height, routes, warnings };
  } catch (error) {
    const { code, message, line, column, limit } = (error ?? {}) as Record<string, unknown>;
    const location = (v: unknown) => Number.isSafeInteger(v) ? v : undefined;
    const hint = message === "diagram_config_disabled" ? "Remove front matter and config directives."
      : message === "diagram_dimensions" || limit != null ? "Layout or resource limit exceeded; split into smaller diagrams."
      : "Check the supported header, arrows, quotes and brackets near the reported location.";
    return { ok: false, code: typeof code === "string" && /^[A-Z_]{2,48}$/.test(code) ? code : "RENDER_ERROR",
      line: location(line), column: location(column), hint };
  }
}
