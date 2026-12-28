// The one-time confirmation of a team's roles: a team stored before roles
// existed (`version: 1`, `migration_required`) works again only after the
// user has assigned every member a role — exactly one admin — in one step.
// Nothing is migrated silently: the Host loads such a team unchanged, blocks
// every input and every edit for it, and projects its members under their
// original names; this dialog presents that projection, preselects the old
// lead (when there was one) as admin and the rest as workers, lets the user
// change any of them, previews each member's new name by role (the Host
// assigns the index), and submits one `session_group_roles_confirm`. An old
// empty team is settled here too: create its admin, or delete it.
//
// The choice is mandatory and team by team: the Host says which teams are
// pending and in which order; there is no "later", Escape and the backdrop
// do not close the dialog, and it goes away only when the Host's projection
// no longer reports the team as pending (another window may have confirmed
// it first — the conflict is read as "already done", never as a failure to
// retry blindly).
import { useEffect, useId, useMemo, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import { LoaderCircle, ShieldCheck, Trash2, UserCog } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { HOST_ROLE_NAME } from "./i18n/team_role_names";
import type {
  ClientCommand,
  SessionGroup,
  SessionGroupMember,
  TeamRole,
  WireEvent,
} from "./protocol";
import { isAckOnly, useTeamRequest, type AckOnly, type TeamTransport } from "./session_team_request";

export type RolesReply =
  | Extract<WireEvent, { type: "session_group_roles_confirmed" }>
  | { request_id: string; error: string };

export const TEAM_ROLES: readonly TeamRole[] = ["admin", "aesthetic", "worker", "quality"];

export function projectedRoleLabel(group: SessionGroup, role: import("./protocol").ProjectedRole, t: (key: StringKey) => string, snapshot?: string): string | undefined {
  const builtin = TEAM_ROLES.find((key) => key === role);
  if (builtin) return t(roleLabel(builtin));
  // A team-defined role's label is the Host's: the member's `role_name`
  // (current name, or the name a removed role had when it was removed) comes
  // first; `roles[]` serves members of roles that still exist.
  return snapshot ?? group.roles?.find(({ id }) => `custom:${id}` === role)?.name;
}

export function roleLabel(role: TeamRole): StringKey {
  switch (role) {
    case "admin": return "teamRoles.roleAdmin";
    case "aesthetic": return "teamRoles.roleAesthetic";
    case "worker": return "teamRoles.roleWorker";
    case "quality": return "teamRoles.roleQuality";
  }
}

function rolesErrorLabel(error: string): StringKey {
  switch (error) {
    case "session_group_roles_invalid": return "teamRoles.errorInvalid";
    case "session_group_roles_conflict": return "teamRoles.errorConflict";
    case "session_group_roles_empty": return "teamRoles.errorEmpty";
    case "session_group_migration_name_conflict": return "teamRoles.errorNameConflict";
    case "session_group_not_found": return "teamRoles.errorTeamGone";
    case "session_group_not_empty": return "teamRoles.errorNotEmpty";
    case "restoring": return "teamRoles.errorRestoring";
    default: return "teamRoles.errorUnconfirmed";
  }
}

/** The preselection the user sees first: the old lead as admin when the Host
 * still names one and that member is on the roster; otherwise no admin is
 * chosen (the user must pick one). Every other member is a worker. */
export function preselectRoles(group: SessionGroup): Map<string, TeamRole | undefined> {
  const draft = new Map<string, TeamRole | undefined>();
  const lead = group.lead_session_id ?? null;
  for (const member of group.members ?? []) {
    if (member.session_id === lead) draft.set(member.session_id, "admin");
    else draft.set(member.session_id, "worker");
  }
  return draft;
}

/** Why the current draft cannot be submitted, or `null` when it can. */
export function draftProblem(
  draft: ReadonlyMap<string, TeamRole | undefined>,
  members: readonly SessionGroupMember[],
): "noAdmin" | "twoAdmins" | "unassigned" | null {
  let admins = 0;
  let unassigned = 0;
  for (const member of members) {
    const role = draft.get(member.session_id);
    if (role === "admin") admins += 1;
    if (role === undefined) unassigned += 1;
  }
  if (unassigned > 0) return "unassigned";
  if (admins === 0) return "noAdmin";
  if (admins > 1) return "twoAdmins";
  return null;
}

/** The preview of each member's new name: the role's display name plus the
 * index the Host will assign (per role, from 1, in the order the members
 * are listed). The Host is the one that names; this is what the user is
 * about to confirm. */
export function previewNames(
  draft: ReadonlyMap<string, TeamRole | undefined>,
  members: readonly SessionGroupMember[],
  /** The product's wording of a role, exactly as the Host names members
   * (`管理员`, …); the Host assigns the index, the preview only counts. */
  roleDisplayName: (role: TeamRole) => string,
): Map<string, string> {
  const next = new Map<TeamRole, number>();
  const names = new Map<string, string>();
  for (const member of members) {
    const role = draft.get(member.session_id);
    if (!role) continue;
    const index = (next.get(role) ?? 0) + 1;
    next.set(role, index);
    names.set(member.session_id, `${roleDisplayName(role)}-${index}`);
  }
  return names;
}

export function TeamRolesConfirmDialog(props: {
  group: SessionGroup;
  transport: TeamTransport;
  /** The mapping was committed; the Host reports members whose worker did
   * not start this time (they start on the next restart). Never a failure. */
  onConfirmed?: (result: Extract<WireEvent, { type: "session_group_roles_confirmed" }>) => void;
}) {
  // The done callback only runs for the typed result (a rejection sets the
  // error instead), so the event variant is the one that arrives here.
  const onConfirmed = props.onConfirmed;
  const onDone = onConfirmed
    ? (reply: RolesReply) => {
      if ("type" in reply) onConfirmed(reply);
    }
    : undefined;
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const group = props.group;
  const members = useMemo(() => (group.members ?? []).filter((member) => !member.archived), [group.members]);
  const [draft, setDraft] = useState<Map<string, TeamRole | undefined>>(() => preselectRoles(group));
  // The draft is bound to the roster the user saw: a member who left (or a
  // team whose projection changed under the dialog) resets it from the Host's
  // current projection, so a stale preselection is never submitted.
  const rosterKey = members.map((member) => member.session_id).join("\n");
  const preselectedLead = group.lead_session_id ?? null;
  useEffect(() => {
    setDraft(preselectRoles({ ...group, lead_session_id: preselectedLead ?? undefined }));
    // Only the roster and the preselection the user saw reset the draft; an
    // unrelated change to the team (its name, another member's state) must
    // not throw away what the user already chose.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rosterKey, preselectedLead]);
  const request = useTeamRequest<RolesReply>(
    props.transport,
    "team-roles",
    (reply): reply is RolesReply =>
      typeof reply === "object" && reply !== null
      && (("error" in reply && "request_id" in reply)
        || ("type" in reply && (reply as { type: unknown }).type === "session_group_roles_confirmed")),
    rolesErrorLabel,
    "teamRoles.errorUnconfirmed",
  );
  // Deleting the empty team: the Host answers only an ACK (a refusal as a
  // rejected one); success is the team gone from the Host's list, which
  // unmounts this dialog. Until then the buttons stay locked.
  const deletion = useTeamRequest<AckOnly>(props.transport, "team-delete", isAckOnly, rolesErrorLabel, "teamRoles.errorUnconfirmed");
  const busy = request.busy || deletion.busy;
  const problem = members.length === 0 ? null : draftProblem(draft, members);
  // `t` is stable for a language; a language change re-renders with a new `t`
  // and the preview follows it.
  // The Host writes its own names whatever the client's language; the preview
  // uses the same literals so it never promises a name the Host will not write.
  const names = useMemo(() => previewNames(draft, members, (role) => HOST_ROLE_NAME[role]), [draft, members]);
  const empty = members.length === 0;

  const reopenIfClosed = () => {
    const node = dialog.current;
    if (node && node.isConnected && !node.open) node.showModal();
  };
  useEffect(() => { reopenIfClosed(); }, []);
  const confirm = () => {
    if (request.busy) return;
    if (empty) {
      request.submit({ type: "session_group_roles_confirm", group_id: group.id, mapping: [], version: 1, create_admin: true }, onDone);
      return;
    }
    if (problem) return;
    request.submit({
      type: "session_group_roles_confirm",
      group_id: group.id,
      version: 1,
      mapping: members.flatMap((member) => {
        const role = draft.get(member.session_id);
        return role ? [{ session_id: member.session_id, role }] : [];
      }),
    }, onDone);
  };
  const admins = members.filter((member) => draft.get(member.session_id) === "admin").length;

  return createPortal(<dialog ref={dialog} className="team-roles-confirm" aria-labelledby={titleId}
    closedby="none" onCancel={(event) => event.preventDefault()} onClose={reopenIfClosed}
    data-testid="team-roles-confirm" data-team-id={group.id}>
    <header className="team-roles-confirm-heading">
      <span className="team-roles-confirm-icon"><UserCog size={19} aria-hidden="true" /></span>
      <div>
        <h2 id={titleId}>{t(empty ? "teamRoles.emptyTitle" : "teamRoles.title", { name: group.name })}</h2>
        <p>{t(empty ? "teamRoles.emptyHint" : "teamRoles.hint")}</p>
      </div>
    </header>
    {empty ? (
      <div className="team-roles-confirm-empty">
        <p>{t("teamRoles.emptyBody")}</p>
        <div className="team-roles-confirm-empty-actions">
          <button type="button" className="primary" data-testid="team-roles-create-admin"
            disabled={props.transport.disabled || busy} onClick={confirm}>
            {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}
            {t("teamRoles.createAdmin")}
          </button>
          <button type="button" className="secondary danger" data-testid="team-roles-delete-team"
            disabled={props.transport.disabled || busy}
            onClick={() => { if (!deletion.busy) deletion.submit({ type: "session_group_delete", group_id: group.id }); }}>
            {deletion.busy ? <LoaderCircle className="spin" size={14} aria-hidden="true" /> : <Trash2 size={14} aria-hidden="true" />}
            {t("teamRoles.deleteTeam")}
          </button>
        </div>
      </div>
    ) : (
      <div className="team-roles-confirm-body">
        <div className="team-roles-confirm-columns" aria-hidden="true">
          <span>{t("teamRoles.columnCurrent")}</span><span>{t("teamRoles.columnRole")}</span><span>{t("teamRoles.columnNewName")}</span>
        </div>
        <ul className="team-roles-confirm-list" role="list">
          {members.map((member) => {
            const role = draft.get(member.session_id);
            const selectId = `${titleId}-${member.session_id}`;
            return <li key={member.session_id} className={`team-roles-confirm-row${role === "admin" ? " is-admin" : ""}`} data-session-id={member.session_id}>
              <span className="team-roles-confirm-current" dir="auto" title={member.display_name}>{member.display_name}</span>
              <div className="team-roles-confirm-select">
                <select id={selectId} value={role ?? ""} aria-label={t("teamRoles.roleFor", { name: member.display_name })}
                  disabled={props.transport.disabled || request.busy}
                  onChange={(event) => {
                    const next = new Map(draft);
                    const value = event.target.value as TeamRole | "";
                    next.set(member.session_id, value === "" ? undefined : value);
                    setDraft(next);
                    request.clearError();
                  }}>
                  <option value="" disabled>{t("teamRoles.pickRole")}</option>
                  {TEAM_ROLES.map((candidate) => <option key={candidate} value={candidate}>
                    {candidate === "admin" && admins === 1 && role !== "admin" ? t("teamRoles.adminTaken") : t(roleLabel(candidate))}
                  </option>)}
                </select>
              </div>
              <span className="team-roles-confirm-name" dir="auto" data-testid="team-roles-preview">
                {role ? names.get(member.session_id) : <span className="team-roles-confirm-unassigned">{t("teamRoles.unassigned")}</span>}
              </span>
            </li>;
          })}
        </ul>
        <p className="team-roles-confirm-rule" role="status" data-admins={admins} data-problem={problem ?? undefined}>
          <ShieldCheck size={14} aria-hidden="true" />
          {t(problem === "noAdmin" ? "teamRoles.ruleNoAdmin" : problem === "twoAdmins" ? "teamRoles.ruleTwoAdmins" : problem === "unassigned" ? "teamRoles.ruleUnassigned" : "teamRoles.ruleOk")}
        </p>
      </div>
    )}
    {request.error && <p className="team-roles-confirm-error" role="alert">{t(request.error)}</p>}
    {deletion.error && <p className="team-roles-confirm-error" role="alert">{t(deletion.error)}</p>}
    {!empty && <footer className="team-roles-confirm-actions">
      <button type="button" className="primary" data-testid="team-roles-confirm-submit"
        disabled={props.transport.disabled || request.busy || problem !== null} onClick={confirm}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamRoles.confirm")}
      </button>
    </footer>}
  </dialog>, document.body);
}
