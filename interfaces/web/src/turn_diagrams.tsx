import { useMemo } from "react";
import { Images } from "lucide-react";
import { fromMarkdown } from "mdast-util-from-markdown";
import { useT } from "./i18n";
import { CodeBlock, remarkMermaid } from "./markdown_render";
import type { CoreTopicEvent, WebTurn, WebTurnEvent, WebWorkDiagrams } from "./protocol";
import { isArtifactId } from "./artifact_reference";
import { PublishedArtifact } from "./published_artifact";
import { TurnSummary } from "./turn_summary";

const MAX_DIAGRAMS = 48;
const MAX_SOURCE = 128 * 1024;
type WorkTurn = Pick<WebTurn, "work_diagrams" | "events">;
type ConfirmedDrawings = (events: readonly WebTurnEvent[]) => ReadonlyMap<string, { source: string }>;

// Old Hosts and locally paged history can lack the summary. Read only public
// intermediate Markdown, not user input, previews, tool output or final text.
function legacyWorkDiagrams(events: WebTurnEvent[]): WebWorkDiagrams {
  const items: WebWorkDiagrams["items"] = [];
  let remaining = 256 * 1024;
  for (const event of events) {
    if (event.source !== "core_topic") continue;
    const { topic, payload } = event.payload as unknown as CoreTopicEvent;
    if (topic?.name === "core.diagram.published" && isArtifactId(payload?.id)) {
      if (items.length >= MAX_DIAGRAMS) return { items, truncated: true };
      items.push({ artifact_id: payload.id });
      continue;
    }
    const texts = topic?.name === "core.model.response" ? [payload?.free_talk, payload?.progress]
      : topic?.name === "core.memo" && payload?.op === "stops_finish" ? [payload.summary] : [];
    for (const text of texts) {
      if (typeof text !== "string" || !/(?:`{3}|~{3})[ \t]*(?:mermaid|timem-svg)\b/i.test(text)) continue;
      remaining -= text.length;
      if (remaining < 0) return { items, truncated: true };
      // Use the same CommonMark tree and closed-fence test as the answer.
      const tree = fromMarkdown(text);
      remarkMermaid()(tree, { value: text });
      const stack = [...tree.children].reverse();
      while (stack.length) {
        const node = stack.pop()!;
        if ("children" in node) {
          for (let i = node.children.length - 1; i >= 0; i--) stack.push(node.children[i]);
        } else if (node.type === "code") {
          const language = node.data?.hProperties?.["data-diagram"];
          if (language !== "mermaid" && language !== "timem-svg") continue;
          const source = node.value.replace(/\r\n?/g, "\n");
          if (!source.trim() || items.some(item => item.language === language && item.source === source)) continue;
          if (items.length >= MAX_DIAGRAMS) return { items, truncated: true };
          items.push({ language, source });
        }
      }
    }
  }
  return { items, truncated: false };
}

export function turnWorkDiagrams(turn: WorkTurn, confirmed?: ConfirmedDrawings): WebWorkDiagrams | undefined {
  const summary = turn.work_diagrams ?? legacyWorkDiagrams(turn.events);
  if (!Array.isArray(summary.items) || summary.items.length > MAX_DIAGRAMS) return;
  let remaining = MAX_SOURCE;
  let truncated = summary.truncated === true;
  const items: WebWorkDiagrams["items"] = [];
  const seen = new Set<string>();
  for (const item of summary.items) {
    if (isArtifactId(item?.artifact_id)) {
      items.push(item);
      continue;
    }
    if (!item || typeof item.source !== "string" || (item.language !== "mermaid" && item.language !== "timem-svg")) continue;
    const { language, source } = item;
    if (source.length > remaining) {
      truncated = true;
      continue;
    }
    // A reference is never an approval. Resolve against this turn only, and
    // collapse identical artwork even when two old IDs refer to one drawing.
    const artwork = language === "mermaid" ? source : confirmed?.(turn.events).get(source.trim())?.source;
    if (!artwork?.trim() || seen.has(artwork)) continue;
    seen.add(artwork);
    remaining -= source.length;
    items.push(item);
  }
  if (!items.length && !truncated) return;
  return { items, truncated };
}

export function TurnDiagramsSummaryBox({ turn, confirmed }: { turn: WorkTurn; confirmed?: ConfirmedDrawings }) {
  const t = useT();
  const summary = useMemo(() => turnWorkDiagrams(turn, confirmed), [turn.work_diagrams, turn.events, confirmed]);
  if (!summary) return null;
  const count = summary.items.length;
  return (
    <TurnSummary kind="diagrams" title={t("tools.turnDiagramsTitle")} badge={
      <span className="turn-diagrams-count"><Images size={12} aria-hidden="true" />
        {t(count === 1 ? "tools.turnDiagramOne" : "tools.turnDiagramCount", { count })}
      </span>
    }>
      <div className="turn-diagrams-list markdown-body">
        {summary.items.map(({ language, source, artifact_id }, index) => artifact_id
          ? <PublishedArtifact key={`${index}:${artifact_id}`} id={artifact_id} /> : (
          <CodeBlock key={index}><code className={`language-${language}`} data-diagram={language}>{source + "\n"}</code></CodeBlock>
        ))}
      </div>
      {summary.truncated && <div className="turn-summary-notice">{t("tools.turnDiagramsLimit")}</div>}
    </TurnSummary>
  );
}
