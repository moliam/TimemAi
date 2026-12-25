import { describe, expect, it } from "vitest";
import { commandNeedsReliableDelivery } from "../src/command_outbox";

describe("live command correlation", () => {
  it("correlates mutations without creating a browser outbox", () => {
    expect(
      commandNeedsReliableDelivery({
        type: "turn_submit",
        session_id: "s",
        text: "work",
      }),
    ).toBe(true);
    expect(
      commandNeedsReliableDelivery({ type: "session_delete", session_id: "s" }),
    ).toBe(true);
    expect(
      commandNeedsReliableDelivery({
        type: "system_include_reasoning_in_context_update",
        enabled: true,
      }),
    ).toBe(true);
    expect(
      commandNeedsReliableDelivery({
        type: "model_endpoint_upsert",
        endpoint: {
          name: "prod",
          model: "gpt",
          api_protocol: "openai-compatible",
          response_protocol: "xml",
          base_url: "https://api.example",
          max_llm_input_tokens: 200_000,
          max_llm_output_tokens: 20_000,
          stream: true,
          api_key: "secret",
        },
      }),
    ).toBe(true);
  });

  it("leaves request-scoped reads uncorrelated and best effort", () => {
    expect(
      commandNeedsReliableDelivery({ type: "history_page", session_id: "s" }),
    ).toBe(false);
    expect(
      commandNeedsReliableDelivery({
        type: "model_endpoint_secret_reveal",
        endpoint_id: "one",
      }),
    ).toBe(false);
    expect(
      commandNeedsReliableDelivery({
        type: "model_endpoint_import_scan",
        codex_dir: "~/.codex",
        claude_dir: "~/.claude",
      }),
    ).toBe(false);
  });

  it("correlates endpoint imports because they persist host state", () => {
    expect(
      commandNeedsReliableDelivery({
        type: "model_endpoint_import_apply",
        candidate_ids: ["codex_import_1"],
      }),
    ).toBe(true);
  });
});

import { commandCorrelation, MAX_LIVE_CORRELATIONS, sendCorrelated } from "../src/command_outbox";

it("bounds unresolved ACKs without evicting live requests or retaining their payloads", () => {
  const pending = new Map<string, ReturnType<typeof commandCorrelation>>();
  const command = { type: "turn_submit", session_id: "s", text: "private input" } as const;
  let sends = 0;
  const submit = (id: string | undefined) => sendCorrelated(pending, id, command, () => sends++);
  for (let i = 0; i < MAX_LIVE_CORRELATIONS; ++i) expect(submit(String(i))).toBe(true);
  expect(submit("overflow")).toBe(false);
  expect(sends).toBe(MAX_LIVE_CORRELATIONS);
  expect(pending.get("0")).toEqual({ type: "turn_submit", session_id: "s" });
  pending.delete("1");
  expect(submit("0")).toBe(false);
  expect(submit("next")).toBe(true);
  pending.clear();
  expect(() => sendCorrelated(pending, "failed", command, () => { throw Error("closed"); })).toThrow();
  expect(pending.size).toBe(0);
  expect(submit("0")).toBe(true);
});
