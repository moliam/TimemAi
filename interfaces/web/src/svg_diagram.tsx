import { createContext, use } from "react";
import { useT } from "./i18n";
import { DiagramImage, useDiagram } from "./mermaid_diagram";
import type { CoreTopicEvent, WebTurnEvent } from "./protocol";

export const SVG_REVIEW = "core.diagram.review";
export const SVG_RESULT = "core.diagram.result";
// The only reply a client sends for a preview: an automatic render verdict.
// The user is never asked to confirm; taste is discussed in the chat afterwards.
export type DiagramReply = { result: "confirmed" | "render_failed" };
export type Drawing = { source: string; width: number; height: number };

// Only consume the typed Core projection. Never parse SVG out of Markdown,
// inject it into the document or relax the general Markdown URL policy.
export function drawing(value: unknown): Drawing | undefined {
  if (!value || typeof value !== "object") return;
  const { source, width, height } = value as Drawing;
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 64 || height < 64 ||
      width > 2048 || height > 2048 || width * height > 2_000_000 || typeof source !== "string" ||
      source.length > 16384 || new TextEncoder().encode(source).length > 16384 ||
      !/^\s*<svg\s/.test(source) || /<(?!\/?(?:svg|g|rect|circle|ellipse|line|polyline|polygon|path|text)[\s/>])|\s(?:on\w+|[\w:]*href|style)\s*=|url\s*\(/i.test(source)) return;
  return { source, width, height };
}

// Assistant prose may precede a tool call, be retained as history, or be
// the final answer. Index a given immutable turn projection at most once,
// only if a prose block references SVG. A delivered source and a legacy
// reference have distinct keys: a draft check cannot authorize raw Markdown.
const indexes = new WeakMap<readonly WebTurnEvent[], ReadonlyMap<string, Drawing>>();
export function confirmedDrawings(events: readonly WebTurnEvent[]): ReadonlyMap<string, Drawing> {
  const cached = indexes.get(events);
  if (cached) return cached;
  const result = new Map<string, Drawing>();
  for (const item of events) {
    if (item.source !== "core_topic") continue;
    const { topic, payload } = item.payload as unknown as CoreTopicEvent;
    if (topic?.name !== SVG_RESULT || payload?.status !== "confirmed" || typeof payload.request_id !== "string") continue;
    if (!/^svg_[0-9a-f]{32}$/.test(payload.request_id)) continue;
    const value = drawing(payload.diagram);
    if (!value) continue;
    if (payload.origin === "answer") result.set(value.source, value);
    else if (payload.origin == null) result.set(payload.request_id, value);
    if (result.size >= 12) break; // Six delivered drawings plus six optional previews.
  }
  indexes.set(events, result);
  return result;
}

const Confirmed = createContext<readonly WebTurnEvent[] | null>(null);
export const ConfirmedDiagrams = Confirmed.Provider;
export function useConfirmedDiagram(code: string) {
  // React 19's use() subscribes only closed reference blocks, not every
  // code sample or Mermaid in a streaming turn.
  const key = code.trim();
  const events = key && key.length <= 16384 ? use(Confirmed) : null;
  return events ? confirmedDrawings(events).get(key) : undefined;
}

export function useAssistantDiagram() {
  return use(Confirmed) !== null;
}

// Decode and paint the very image the user will see. A valid XML tree can still
// paint nothing (off-canvas, transparent or uniform background).
function paintsContent(image: HTMLImageElement, { width, height }: Drawing): boolean {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return false;
    ctx.drawImage(image, 0, 0, width, height);
    const pixels = new Uint32Array(ctx.getImageData(0, 0, width, height).data.buffer);
    return pixels.some(pixel => pixel !== pixels[0]);
  } catch {
    return false;
  }
}

export function SvgDiagram({ value }: { value: Drawing }) {
  const t = useT();
  const { source, width, height } = value;
  const { container, image, onError } = useDiagram(source, width, height);
  const fallback = <pre><code>{source}</code></pre>;
  return <div className="svg-diagram" ref={container} aria-busy={image === undefined}>
    {image === null ? <><span role="alert">{t("diagram.failed")}</span>{fallback}</> : image ?
      <DiagramImage image={image} onError={onError}>{fallback}</DiagramImage>
      : <span className="mermaid-status">{t("diagram.loading")}</span>}
  </div>;
}

// Background render probe for a preview the Core just accepted statically. It
// owns no UI and never waits for the user: decode, paint offscreen, answer once.
export function probeDiagram(value: Drawing): Promise<boolean> {
  return new Promise(resolve => {
    const image = new Image(value.width, value.height);
    image.decoding = "async";
    const timer = window.setTimeout(() => { image.onload = image.onerror = null; resolve(false); }, 3000);
    image.onerror = () => { window.clearTimeout(timer); resolve(false); };
    image.onload = () => {
      window.clearTimeout(timer);
      resolve(paintsContent(image, value));
    };
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(value.source)}`;
  });
}

export type RenderProbe = { sessionId: string; turnId: string | null | undefined; workerId: string | null | undefined;
  requestId: string; drawing: Drawing };
// Only a running probe with a scoped request may be answered; a waiting_user
// event is an older Host that still expects a human decision and is ignored.
export function renderProbe(topic: CoreTopicEvent, turnId?: string | null): RenderProbe | undefined {
  if (topic.topic.name !== SVG_REVIEW || topic.state.name !== "running") return;
  const { payload } = topic;
  const value = drawing(payload.request);
  const requestId = payload.request_id;
  if (!value || typeof requestId !== "string" || !/^svg_[0-9a-f]{32}$/.test(requestId)) return;
  return { sessionId: topic.session_id, turnId, workerId: topic.worker_id, requestId, drawing: value };
}
