import { t } from "./i18n";
import { agentNameRejection } from "./agent_name_guard";

// Session creation must always end in a definite state. The host rejects an
// invalid workspace synchronously (non-existent directory, relative path), and
// a lost reply must not leave the dialog spinning: while `creating` is set the
// close button and backdrop are disabled, so a lost rejection froze the whole
// new-session dialog.
export const SESSION_CREATE_CONFIRM_TIMEOUT_MS = 10_000;

export type SessionCreateFailure = { title: string; detail: string };

/// Maps host rejection codes to a user-facing explanation. Unknown codes are
/// surfaced verbatim so diagnostics are never swallowed.
export function sessionCreateFailure(error: string | undefined): SessionCreateFailure {
  const code = error?.trim() ?? "";
  const title = t("sessions.createFailedTitle");
  // Name uniqueness and the restore window are shared with rename.
  const shared = agentNameRejection(code);
  if (shared) return { title, detail: shared };
  // The Host refuses a team on creation (members are added by the roster
  // dialog): say where to add members instead of surfacing the code.
  if (code === "session_group_join_disabled") {
    return { title, detail: t("newSession.standaloneAgent") };
  }
  if (code === "model_endpoint_not_found") {
    return { title: t("sessions.createFailedTitle"), detail: t("newSession.endpointMissing") };
  }
  const detail = code.startsWith("workspace_not_found")
    ? t("sessions.createErrorWorkspaceNotFound")
    : code.startsWith("workspace_must_be_absolute")
      ? t("sessions.createErrorWorkspaceMustBeAbsolute")
      : code.startsWith("workspace_not_directory")
        ? t("sessions.createErrorWorkspaceNotDirectory")
        : t("sessions.createErrorGeneric", { error: code || "unknown" });
  return { title: t("sessions.createFailedTitle"), detail };
}

/// The host never answered the create command (dead transport): give the user
/// a definite failure instead of an endless "Creating session…".
export function sessionCreateUnconfirmed(): SessionCreateFailure {
  return {
    title: t("sessions.createUnconfirmedTitle"),
    detail: t("sessions.createUnconfirmedDetail"),
  };
}
