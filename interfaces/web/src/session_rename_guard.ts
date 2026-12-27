import { t } from "./i18n";
import { AGENT_NAME_TAKEN, agentNameRejection } from "./agent_name_guard";

// The Host is the only authority on Agent names: it trims, compares ASCII
// case-insensitively across teams, skips every taken name when auto-naming
// and excludes the renamed Agent itself when renaming. The Web never
// pre-checks against a roster (a shadow check would drift from the Host and
// show a conflict the Host accepts, or hide one it rejects). It only has to
// end every rename in a definite state: a rejection must release the pending
// flag and explain the Host's decision in the user's language.
export type SessionRenameFailure = { title: string; detail: string };

// `name` is the refused draft: a taken name is reported in one compact line
// that repeats it (the create dialog's longer rule text stays its own).
export function sessionRenameFailure(error: string | undefined, name?: string): SessionRenameFailure {
  const title = t("sessions.renameFailedTitle");
  if (error?.trim() === AGENT_NAME_TAKEN) {
    return { title, detail: t("sessions.renameErrorNameTaken", { name: name?.trim() || "" }) };
  }
  const shared = agentNameRejection(error);
  if (shared) return { title, detail: shared };
  const code = error?.trim() ?? "";
  if (code === "rename_empty_name") return { title, detail: t("sessions.renameErrorEmpty") };
  if (code === "rename_disconnected") return { title, detail: t("sessions.renameErrorDisconnected") };
  if (code === "session_not_found") {
    return { title, detail: t("sessions.renameErrorNotFound") };
  }
  // Unknown codes are surfaced verbatim so diagnostics are never swallowed.
  return { title, detail: t("sessions.renameErrorGeneric", { error: code || "unknown" }) };
}
