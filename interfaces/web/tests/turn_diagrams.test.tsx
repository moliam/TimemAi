import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { WebTurnEvent, WebWorkDiagrams } from "../src/protocol";
import { TurnDiagramsSummaryBox, turnWorkDiagrams } from "../src/turn_diagrams";
import { boundedTurnEvents, MAX_CLIENT_TURN_EVENTS } from "../src/view_model";

function event(name: string, payload: Record<string, unknown>, i = 0): WebTurnEvent {
  return { event_id: String(i), source: "core_topic", created_at_ms: i,
    payload: { topic: { name }, payload, session_id: "s" } };
}
const source = "flowchart LR\nA --> B";
const graph = "```mermaid\n" + source + "\n```";
const step = (free_talk: string) => event("core.model.response", { free_talk });
const diagram = (source: string, language: "mermaid" | "timem-svg" = "mermaid") => ({ language, source });
const projected = (...items: WebWorkDiagrams["items"]) => ({ items, truncated: false });

describe("work diagram summary", () => {
  it("keeps the Host order and original source when events are only a tail", () => {
    const work_diagrams = projected(diagram(source), diagram(source + "1"));
    const turn = { work_diagrams, events: [step("other tail")] };
    expect(turnWorkDiagrams(turn)).toEqual(work_diagrams);
    const markup = renderToStaticMarkup(<TurnDiagramsSummaryBox turn={turn} />);
    expect(markup).toContain('aria-expanded="false"');
    expect(markup).not.toContain("flowchart");
    expect(markup).not.toContain("<figure");
    expect(renderToStaticMarkup(<TurnDiagramsSummaryBox turn={{ events: [] }} />)).toBe("");
  });

  it("handles closed fences in older history, keeps revisions and ignores nested examples", () => {
    const newer = "flowchart LR\nA --> C";
    const events = [step(graph), step(graph), step("````text\n" + graph + "\n````"),
      event("core.model.response", { progress: "> ~~~Mermaid\r\n> flowchart LR\r\n> A --> C\r\n> ~~~" }),
      step("````mermaid\nincomplete\n```"), step("```mermaid\ninterrupted\n"),
      event("core.memo", { op: "stops_finish", summary: graph.replace("A --> B", "A --> D") })];
    expect(turnWorkDiagrams({ events })?.items.map(item => item.source)).toEqual([source, newer, source.replace("B", "D")]);
  });

  it("never turns a tool argument, preview, ordinary SVG, private field or final answer into a work diagram", () => {
    const events = [event("core.action", { input: { source }, free_talk: graph }),
      event("core.model.preview", { free_talk: graph }), event("core.model.response", { reasoning: graph, final_answer: graph }),
      step("```svg\n<svg/>\n```"), { ...step(graph), source: "worker_activity" }];
    expect(turnWorkDiagrams({ events })).toBeUndefined();
  });

  it("shows only referenced SVG from the same turn, de-duplicating by artwork", () => {
    const work_diagrams = projected(diagram("old-id", "timem-svg"), diagram(source), diagram("new-svg", "timem-svg"), diagram("unknown", "timem-svg"));
    const events = [event("core.diagram.result", { status: "confirmed" })];
    const confirmed = (input: readonly WebTurnEvent[]) => input !== events ? new Map() : new Map([
      ["old-id", { source: "new-svg" }], ["new-svg", { source: "new-svg" }], ["draft", { source: "unreferenced" }],
    ]);
    expect(turnWorkDiagrams({ events, work_diagrams }, confirmed)?.items).toEqual(work_diagrams.items.slice(0, 2));
    expect(turnWorkDiagrams({ events: [], work_diagrams }, confirmed)?.items).toEqual([diagram(source)]);
    expect(turnWorkDiagrams({ events }, confirmed)).toBeUndefined();
  });

  it("protects up to twelve confirmation records without growing the client history", () => {
    const confirmations = Array.from({ length: 13 }, (_, i) => event("core.diagram.result", { status: "confirmed" }, i));
    const tail = Array.from({ length: MAX_CLIENT_TURN_EVENTS }, (_, i) => event("core.action", {}, 100 + i));
    const result = boundedTurnEvents([event("core.diagram.result", { status: "render_failed" }), ...confirmations, ...tail]);
    expect(result).toHaveLength(MAX_CLIENT_TURN_EVENTS);
    expect(result.slice(0, 12)).toEqual(confirmations.slice(0, 12));
    expect(result[12]).toBe(tail[12]);
    expect(result.at(-1)).toBe(tail.at(-1));
  });
});
