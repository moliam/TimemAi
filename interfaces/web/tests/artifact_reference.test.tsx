import { renderToStaticMarkup } from "react-dom/server";
import { describe, it, expect } from "vitest";
import { MarkdownContent } from "../src/markdown_render";
import { ConfirmedDiagrams } from "../src/svg_diagram";
import { ArtifactScope } from "../src/published_artifact";
import { turnWorkDiagrams } from "../src/turn_diagrams";
import { boundedTurnEvents, MAX_CLIENT_TURN_EVENTS } from "../src/view_model";
import type { WebTurnEvent } from "../src/protocol";

const id = "art_" + "1".repeat(32);
const reference = "```timem-artifact\n" + id + "\n```";
const render = (text: string, assistant = true) => renderToStaticMarkup(
  <ArtifactScope value={{ sessionId: "s", token: "" }}>
    <ConfirmedDiagrams value={assistant ? [] : null}><MarkdownContent text={text} /></ConfirmedDiagrams>
  </ArtifactScope>,
);

describe("published Session artifacts", () => {
  it("recognizes only a complete standalone reference in assistant prose", () => {
    const text = `Before\n\n${reference}\n\nAfter`;
    const html = render(text);
    expect(html.indexOf("Before")).toBeLessThan(html.indexOf(`data-artifact-id="${id}"`));
    expect(html.indexOf(`data-artifact-id="${id}"`)).toBeLessThan(html.indexOf("After"));
    for (const example of [id, "`" + id + "`", reference.slice(0, -1), reference.slice(0, -3),
        reference.replace(id, id + "\ncaption"), reference.replace(id, id + "0"), reference.replace(id, "../" + id),
        reference.replace("artifact", "artifact extra"), "````md\n" + reference + "\n````",
        reference.replace(/^/gm, "> ")])
      expect(render(example)).not.toMatch(/data-artifact-id|class="mermaid-diagram"/);
    expect(render("```mermaid\nflowchart LR\nA --> B\n```")).toContain('class="mermaid-diagram"');
    expect(render(text, false)).not.toContain("data-artifact-id");
  });

  it("merges direct Mermaid and publications in work order, excluding references and drafts", () => {
    const event = (name: string, payload: Record<string, unknown>): WebTurnEvent => ({ event_id: name, source: "core_topic",
      created_at_ms: 0, payload: { topic: { name }, payload } });
    const source = "flowchart LR\nA --> B";
    const prose = event("core.model.response", { free_talk: "```mermaid\n" + source + "\n```\n\n" + reference });
    const publication = event("core.diagram.published", { id, format: "svg" });
    const draft = event("core.action", { id });
    const items = [{ artifact_id: id }, { language: "mermaid", source }, { artifact_id: id }];
    expect(turnWorkDiagrams({ events: [publication, prose, draft, publication] })?.items).toEqual(items);
    const events = boundedTurnEvents([publication, prose, publication, ...Array(MAX_CLIENT_TURN_EVENTS).fill(draft)]);
    expect(events.length).toBe(MAX_CLIENT_TURN_EVENTS);
    expect(turnWorkDiagrams({ events })?.items).toEqual([{ artifact_id: id }, { artifact_id: id }]);
    expect(turnWorkDiagrams({ events, work_diagrams: { items: [], truncated: false } })).toBeUndefined();
  });
});
