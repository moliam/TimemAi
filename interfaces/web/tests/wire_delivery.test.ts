import { describe, expect, it } from "vitest";
import { WireEvent } from "../src/protocol";
import { enablesSemanticDelivery, isDirectWireEvent, shouldReduceTopLevelWireEvent } from "../src/wire_delivery";

const authoritative = { type: "session_renamed", session_id: "session-a", display_name: "A2" } as const;

describe("production wire delivery contract", () => {
  it("keeps legacy raw authoritative events compatible before semantic delivery is advertised", () => {
    const hello = { type: "hello", snapshot: {} } as WireEvent;
    expect(enablesSemanticDelivery(hello)).toBe(false);
    expect(shouldReduceTopLevelWireEvent(authoritative, false)).toBe(true);
  });

  it("drops a raw authoritative duplicate on a cursor-capable Host", () => {
    const hello = { type: "hello", snapshot: {}, event_cursor: 0 } as WireEvent;
    expect(enablesSemanticDelivery(hello)).toBe(true);
    expect(shouldReduceTopLevelWireEvent(authoritative, true)).toBe(false);
    expect(shouldReduceTopLevelWireEvent({ type: "semantic_event", event_seq: 1, event: authoritative }, true)).toBe(true);
  });

  it("reduces an authoritative mutation exactly once when raw and semantic copies are both received", () => {
    const events: WireEvent[] = [
      { type: "hello", snapshot: {} as never, event_cursor: 0 },
      authoritative,
      { type: "semantic_event", event_seq: 1, event: authoritative },
      authoritative,
    ];
    let semanticDelivery = false;
    let mutationReductions = 0;
    for (const event of events) {
      if (enablesSemanticDelivery(event)) semanticDelivery = true;
      if (!shouldReduceTopLevelWireEvent(event, semanticDelivery)) continue;
      const reduced = event.type === "semantic_event" ? event.event : event;
      if (reduced.type === "session_renamed") mutationReductions += 1;
    }
    expect(mutationReductions).toBe(1);
  });

  it("also enables the duplicate gate when a semantic envelope is observed first", () => {
    const envelope = { type: "semantic_event", event_seq: 1, event: authoritative } as WireEvent;
    expect(enablesSemanticDelivery(envelope)).toBe(true);
    expect(shouldReduceTopLevelWireEvent(authoritative, enablesSemanticDelivery(envelope))).toBe(false);
  });

  it.each([
    { type: "model_endpoint_share_exported", request_id: "share", data: "c2VjcmV0" },
    { type: "model_endpoint_share_imported", request_id: "share", name: "mygpt1" },
    { type: "command_ack", command_id: "cmd-a", status: "committed" },
    { type: "host_error", message: "query_failed" },
    { type: "turn_history_page_failed", session_id: "session-a", turn_id: "turn-a", offset: 16, code: "turn_history_record_too_large" },
    { type: "runtime_notice", session_id: "session-a", level: "warning", title: "Runtime warning", message: "persist_failed" },
    { type: "history_page", session_id: "session-a", records: [], has_more: false },
    { type: "session_turn_located", session_id: "session-a", turn_id: "turn-a", found: false, records: [], has_more: false },
    { type: "mem_temporary_items", items: [{ id: "file:tmp/a.log", path: "tmp/a.log", kind: "temporary_file", bytes: 42, modified_at_ms: 1, deletable: true }] },
    { type: "mem_spaces_listed", spaces: [{ path: "/d/a", name: "a", healthy: true, reason: null, current: true }] },
    { type: "chat_search_result", query: "release", hits: [] },
    { type: "favorites_list", favorites: [], capacity: { used_bytes: 0, limit_bytes: 268435456, used_percent: 0 } },
    { type: "favorite_created", favorite: {} as never, capacity: { used_bytes: 1, limit_bytes: 268435456, used_percent: 1 }, nearing_limit: false },
    { type: "favorite_capacity_reached", capacity: { used_bytes: 268435456, limit_bytes: 268435456, used_percent: 100 } },
    { type: "favorite_capacity_updated", capacity: { used_bytes: 0, limit_bytes: null, used_percent: null } },
    { type: "favorite_deleted", favorite_id: "favorite-a" },
    { type: "session_system_prompt_result", session_id: "session-a", request_id: "r", text: "custom text" },
    { type: "session_group_system_prompt_result", group_id: "team-a", request_id: "r", text: "team text" },
    { type: "session_group_created", group_id: "team-a", admin_session_id: "session-a", request_id: "r" },
    { type: "session_group_member_result", group_id: "team-a", request_id: "r", notified: false },
    { type: "session_group_roles_confirmed", group_id: "team-a", request_id: "r" },
    { type: "session_api_key_revealed", session_id: "session-a", api_key: "secret" },
    { type: "default_skill_result", request_id: "r", result: { kind: "changed" } },
    { type: "skill_result", request_id: "r", session_id: "s", result: { kind: "content", path: "SKILL.md", text: "preview" } },
    { type: "mcp_group_share_result", request_id: "r", session_id: "s", added: 0 },
    { type: "mcp_server_secrets_revealed", server_id: "mcp-a", values: {} },
    { type: "model_endpoint_secret_revealed", endpoint_id: "endpoint-a", api_key: "secret" },
    { type: "model_endpoint_import_scanned", candidates: [], issues: [] },
    { type: "tool_repo_search_result", session_id: "session-a", query: "q", tools: [] },
    { type: "tool_repo_detail", session_id: "session-a", detail: {} },
    { type: "session_resource_usage", session_id: "session-a", sampled_at_ms: 1, usage: null },
  ] as WireEvent[])("continues reducing direct $type responses in semantic mode", (event) => {
    expect(isDirectWireEvent(event)).toBe(true);
    expect(shouldReduceTopLevelWireEvent(event, true)).toBe(true);
  });

  it.each([
    "session_created",
    "session_renamed",
    "session_deleted",
    "session_runtime_updated",
    "session_runtime_config_updated",
    "session_usage_reset",
    "session_model_telemetry_updated",
    "core_topic",
    "worker_activity",
    "turn_finished",
    "turn_started",
    "turn_updated",
    "host_config_updated",
    "file_uploaded",
    "attachment_removed",
    "tool_repo_updated",
    "mcp_updated",
    "mcp_defaults_changed",
    "skills_changed",
    "default_skills_changed",
  ] as WireEvent["type"][])("requires semantic envelopes for authoritative %s events", (type) => {
    const event = { type } as WireEvent;
    expect(isDirectWireEvent(event)).toBe(false);
    expect(shouldReduceTopLevelWireEvent(event, true)).toBe(false);
  });
});
