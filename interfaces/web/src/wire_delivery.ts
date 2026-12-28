import { WireEvent } from "./protocol";

/**
 * Events which are intentionally connection-local and therefore bypass the
 * ordered semantic delivery stream. Everything else (apart from transport
 * envelopes) is authoritative state and arrives in a semantic_event envelope
 * on a sequence-capable Host.
 */
const DIRECT_EVENT_TYPES: ReadonlySet<WireEvent["type"]> = new Set([
  "command_ack",
  "skill_result",
  "default_skill_result",
  "host_error",
  "runtime_notice",
  "history_page",
  "turn_history_page",
  "turn_history_page_failed",
  "session_turns",
  "session_turn_located",
  "mem_temporary_items",
  // The workspace list answers its own command on this connection, like the
  // temporary-items list; it is a read result, not authoritative state.
  "mem_spaces_listed",
  "chat_search_result",
  "favorites_list",
  "favorite_created",
  "favorite_capacity_reached",
  "favorite_capacity_updated",
  "favorite_deleted",
  "mcp_group_share_result",
  "mcp_server_secrets_revealed",
  "model_endpoint_import_scanned",
  "model_endpoint_secret_revealed",
  "model_endpoint_share_exported",
  "model_endpoint_share_imported",
  "session_api_key_revealed",
  "session_system_prompt_result",
  "session_group_system_prompt_result",
  // The team dialogs' typed results answer their command's request id; the
  // roster itself arrives in the ordered stream (session_groups_updated).
  "session_group_created",
  "session_group_member_result",
  "session_group_roles_confirmed",
  "session_resource_usage",
  "tool_repo_detail",
  "tool_repo_search_result",
]);

export function enablesSemanticDelivery(event: WireEvent): boolean {
  return event.type === "semantic_event"
    || (event.type === "hello" && event.event_cursor !== undefined);
}

export function isDirectWireEvent(event: WireEvent): boolean {
  return DIRECT_EVENT_TYPES.has(event.type);
}

/**
 * Legacy Hosts have no cursor and deliver authoritative events directly. Once
 * a sequence-capable Host is detected, accepting a raw authoritative event
 * would apply the same mutation twice when its ordered envelope arrives.
 */
export function shouldReduceTopLevelWireEvent(event: WireEvent, semanticDelivery: boolean): boolean {
  if (!semanticDelivery) return true;
  return event.type === "hello"
    || event.type === "semantic_event"
    || isDirectWireEvent(event);
}
