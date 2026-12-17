import { renderDiagram } from "./mermaid_render";

self.onmessage = async ({ data }: MessageEvent<{ source: string; dark: boolean }>) => {
  try {
    self.postMessage(await renderDiagram(data.source, data.dark));
  } catch {
    // Parse diagnostics can contain private text. Show the original source in
    // the card rather than logging the diagram or displaying raw exceptions.
    self.postMessage(null);
  }
};
