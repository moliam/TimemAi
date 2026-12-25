import { ClientCommand } from "./protocol";

const UNCORRELATED_REQUESTS = new Set<ClientCommand["type"]>([
  "session_api_key_reveal",
  "history_page",
  "turn_history_page",
  "session_focus",
  "session_turns_load",
  "session_turn_locate",
  "tool_repo_search",
  "tool_repo_detail",
  "tool_repo_open_terminal",
  "mcp_server_secrets_reveal",
  "model_endpoint_secret_reveal",
  "model_endpoint_import_scan",
  "mem_temporary_items_list",
]);

/**
 * Returns whether a live, one-shot WebSocket command needs a correlation id.
 * This does not imply persistence, retry, replay, or browser ownership.
 */
export function commandNeedsReliableDelivery(command: ClientCommand) {
  return !UNCORRELATED_REQUESTS.has(command.type);
}

// ACK routing only: never retain the submitted text, tokens or endpoint draft.
// The Host queue has 32 slots; leave room for completed commands awaiting a
// browser frame. Never evict a live correlation to admit another command.
export const MAX_LIVE_CORRELATIONS = 256;
export function commandCorrelation(command: ClientCommand) {
  const session_id = "session_id" in command ? command.session_id : undefined;
  switch (command.type) {
    case "default_skills": return { type: command.type, op: command.action.op };
    case "choice_confirm": return { type: command.type, session_id, choice_id: command.choice_id };
    case "mcp_server_default_toggle": return { type: command.type, server_id: command.server_id };
    case "mem_switch": return { type: command.type, path: command.path, stop_running: command.stop_running };
    default: return { type: command.type, session_id };
  }
}

export function sendCorrelated(
  pending: Map<string, ReturnType<typeof commandCorrelation>>,
  id: string | undefined,
  command: ClientCommand,
  send: () => void,
): boolean {
  if (id && (pending.has(id) || pending.size >= MAX_LIVE_CORRELATIONS)) return false;
  send(); // Synchronous WebSocket.send; a throw must not reserve a slot.
  if (id) pending.set(id, commandCorrelation(command));
  return true;
}
