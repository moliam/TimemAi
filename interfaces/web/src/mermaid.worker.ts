import { checkDiagram, renderDiagram } from "./mermaid_render";

if (typeof self === "undefined") {
  // A bare QuickJS context has neither Worker APIs nor host bindings.
  const offline = globalThis as typeof globalThis & {
    timemCheck: (source: string) => Promise<string>;
    timemRender: (source: string, dark: boolean) => Promise<string>;
  };
  offline.timemCheck = async source => JSON.stringify(await checkDiagram(source));
  offline.timemRender = async (source, dark) => (await renderDiagram(source, dark)).src;
} else self.onmessage = async ({ data }: MessageEvent<{ source: string; dark: boolean }>) => {
  try {
    self.postMessage(await renderDiagram(data.source, data.dark));
  } catch {
    // Parse diagnostics can contain private text. Show the original source in
    // the card rather than logging the diagram or displaying raw exceptions.
    self.postMessage(null);
  }
};
