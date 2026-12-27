import { t } from "./i18n";

// Shared Host rejection codes for Agent names. The Host is the only
// authority on names: it trims, compares ASCII case-insensitively across
// teams, skips every taken name when auto-naming and excludes the renamed
// Agent itself when renaming. The Web never pre-checks against a roster; it
// only explains a rejection in the user's language.
export const AGENT_NAME_TAKEN = "Agent name already exists";
export const AGENTS_RESTORING = "Agents are still restoring; please retry";

/// Localized explanation, or null when `error` is not one of these codes so
/// the caller can keep its own domain-specific mapping (and never swallow an
/// unknown diagnostic).
export function agentNameRejection(error: string | undefined): string | null {
  const code = error?.trim() ?? "";
  if (code === AGENT_NAME_TAKEN) return t("sessions.errorNameTaken");
  if (code === AGENTS_RESTORING) return t("sessions.errorAgentsRestoring");
  return null;
}
