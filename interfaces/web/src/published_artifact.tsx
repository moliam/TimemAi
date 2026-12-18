import { createContext, use, useEffect, useRef, useState } from "react";
import { CheckCheck, Copy } from "lucide-react";
import { useTimedClipboardCopy } from "./clipboard_copy";
import { useT } from "./i18n";
import { observeDiagram } from "./diagram_visibility";
import { DiagramSlot, MermaidDiagram } from "./mermaid_diagram";
import { drawing, SvgDiagram, type Drawing } from "./svg_diagram";
import { isArtifactId } from "./artifact_reference";

type Scope = { sessionId: string; token: string };
export const ArtifactScope = createContext<Scope | null>(null);
type Content = { format: "svg"; value: Drawing } | { format: "mermaid"; source: string };

async function resolveArtifact(url: string, id: string, signal: AbortSignal): Promise<Content | null> {
  const response = await fetch(url, { signal, cache: "no-store", mode: "same-origin", redirect: "error" });
  if (!response.ok) return null;
  const data = await response.json();
  if (data?.id !== id) return null;
  if (data.format === "svg") {
    const value = drawing(data);
    if (value) return { format: "svg", value };
  }
  if (data.format === "mermaid" && typeof data.source === "string" && data.source.trim() && data.source.length <= 12000)
    return { format: "mermaid", source: data.source };
  return null;
}

export function PublishedArtifact({ id }: { id: string }) {
  const scope = use(ArtifactScope);
  if (!scope?.sessionId || !isArtifactId(id)) return null;
  return <ArtifactView key={`${scope.sessionId}:${id}`} scope={scope} id={id} />;
}

function ArtifactView({ scope: { sessionId, token }, id }: { scope: Scope; id: string }) {
  const t = useT();
  const element = useRef<HTMLElement>(null);
  const [content, setContent] = useState<Content | null>();
  const { copy, copyLabel, copyClass, copyState } = useTimedClipboardCopy(id, {
    idle: t("diagram.copyId"), copied: t("diagram.copiedId"), failed: t("diagram.copyIdFailed"),
  });
  useEffect(() => {
    if (content !== undefined) return;
    return observeDiagram(element.current!, false, () => {
      const params = new URLSearchParams({ session_id: sessionId, id });
      if (token) params.set("token", token);
      const controller = new AbortController();
      const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(10000)]);
      void resolveArtifact(`/api/artifact?${params}`, id, signal).catch(() => null).then(result => {
        if (!controller.signal.aborted) setContent(result);
      });
      return () => controller.abort();
    });
  }, [sessionId, token, id, content]);
  return <figure ref={element} className="code-block published-artifact" data-artifact-id={id} aria-busy={content === undefined}>
    <figcaption><span title={id}>{content?.format ?? t("diagram.alt")} · {id.slice(0, 12)}</span>
      <button type="button" className={copyClass} onClick={() => void copy()} title={copyLabel} aria-label={copyLabel}>
        {copyState === "copied" ? <CheckCheck size={14} /> : <Copy size={14} />}
      </button></figcaption>
    <DiagramSlot>
      {content === undefined ? <span className="mermaid-status">{t("diagram.loading")}</span>
        : content === null ? <span className="mermaid-status" role="alert">{t("diagram.unavailable")}</span>
        : content.format === "svg" ? <SvgDiagram value={content.value} />
        : <MermaidDiagram source={content.source}><pre><code>{content.source}</code></pre></MermaidDiagram>}
    </DiagramSlot>
  </figure>;
}
