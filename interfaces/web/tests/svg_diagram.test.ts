import { describe, expect, it } from "vitest";
import { confirmedDrawings, renderProbe, SVG_REVIEW, SVG_RESULT } from "../src/svg_diagram";
import type { CoreTopicEvent, WebTurnEvent } from "../src/protocol";

// The Core probe is a running topic whose request carries the exact bounded
// source; a waiting_user copy is an older Host that still expected a human.
const source = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 480 240"><rect width="480" height="240" fill="#ffffff"/><circle cx="100" cy="100" r="50" fill="#aa5544"/></svg>';
const probe = (over: Partial<CoreTopicEvent> = {}, payload: Record<string, unknown> = {}): CoreTopicEvent => ({
  session_id: "s1",
  worker_id: "w1",
  topic: { name: SVG_REVIEW },
  state: { name: "running" },
  payload: { kind: "diagram_render_probe", request_id: "svg_0123456789abcdef0123456789abcdef", safe_default: "confirmed", request: { source, width: 480, height: 240 }, ...payload },
  ...over,
});

describe("renderProbe", () => {
  it("accepts only a running scoped probe with a well-formed request", () => {
    const value = renderProbe(probe(), "t1");
    expect(value).toMatchObject({ sessionId: "s1", workerId: "w1", turnId: "t1", requestId: "svg_0123456789abcdef0123456789abcdef" });
    expect(value?.drawing).toEqual({ source, width: 480, height: 240 });
  });
  it("ignores user-decision topics, other topics, malformed ids and unsafe sources", () => {
    expect(renderProbe(probe({ state: { name: "waiting_user" } }))).toBeUndefined();
    expect(renderProbe(probe({ topic: { name: "core.action" } }))).toBeUndefined();
    expect(renderProbe(probe({}, { request_id: "svg_forged" }))).toBeUndefined();
    expect(renderProbe(probe({}, { request: { source: source.replace("</svg>", "<script/></svg>"), width: 480, height: 240 } }))).toBeUndefined();
    expect(renderProbe(probe({}, { request: { source, width: 4096, height: 240 } }))).toBeUndefined();
    expect(renderProbe(probe({}, { request: { source: source.replace('<circle cx="100" cy="100" r="50" fill="#aa5544"/>', ""), width: 480, height: 240 } }))).toBeDefined();
  });
});


describe("answer drawing authorization", () => {
  it("never promotes an optional draft, failed result or mismatched source to a delivered image", () => {
    const id = "svg_0123456789abcdef0123456789abcdef";
    const event = (extra: Record<string, unknown>): WebTurnEvent => ({
      event_id: "drawing", source: "core_topic", created_at_ms: 1,
      payload: { topic: { name: SVG_RESULT }, payload: {
        status: "confirmed", request_id: id, diagram: { source, width: 480, height: 240 }, ...extra,
      } },
    });
    const draft = confirmedDrawings([event({})]);
    expect(draft.has(id)).toBe(true);
    expect(draft.has(source)).toBe(false);
    const delivered = confirmedDrawings([event({ origin: "answer" })]);
    expect(delivered.get(source)?.source).toBe(source);
    expect(delivered.has(id)).toBe(false);
    expect(delivered.has(source.replace("#aa5544", "#aabbcc"))).toBe(false);
    expect(confirmedDrawings([event({ origin: "answer", status: "render_failed" })]).size).toBe(0);
    expect(confirmedDrawings([]).size).toBe(0);
  });
});
