// Creating a team, and editing its roster: one centered native dialog each.
// A team is created in one step with its one admin (fixed) and as many
// designers, workers and QA members as the user counts (defaults 0/2/1); the
// Host creates and names every member, and the creation result names the
// admin, where the client enters. Members are never picked from existing
// Agents and never dragged: a roster edit adds by role and archives the
// members the user ticks by name, submitted as one atomic command with the
// impact stated before it is sent. Both dialogs keep a local draft, submit
// once, and close only on the Host's result; an ACK is not a receipt.
import { useEffect, useId, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import { LoaderCircle, Minus, ArrowUpRight, Plus, Users, X } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type Session, type SessionGroup, type TeamRole, type WireEvent } from "./protocol";
import { TEAM_ROLES, roleLabel } from "./session_team_roles_confirm";
import { useTeamRequest, type TeamTransport } from "./session_team_request";

/** The Host's cap on active members of one team, admin included. */
export const TEAM_ACTIVE_MEMBER_CAP = 24;
/** Defaults of the creation form (the admin is fixed and not counted here). */
export const DEFAULT_MEMBER_COUNTS: Record<Exclude<TeamRole, "admin">, number> = { aesthetic: 0, worker: 2, quality: 1 };

export type TeamWriteReply =
  | Extract<WireEvent, { type: "session_group_created" }>
  | Extract<WireEvent, { type: "session_group_member_result" }>
  | { request_id: string; error: string };


function writeErrorLabel(error: string): StringKey {
  switch (error) {
    case "session_group_role_limit": return "teamEdit.errorRoleLimit";
    case "session_group_admin_exists": return "teamEdit.errorAdminExists";
    case "session_group_admin_immutable": return "teamEdit.errorAdminImmutable";
    case "session_group_admin_choose_required": return "teamEdit.errorAdminChooseRequired";
    case "session_group_team_limit": return "teamEdit.errorTeamLimit";
    case "session_group_name_invalid": return "teamEdit.errorNameInvalid";
    case "session_group_name_conflict": return "teamEdit.errorNameConflict";
    case "session_group_not_found": return "teamEdit.errorTeamGone";
    case "session_is_team_member": return "teamEdit.errorTeamMember";
    case "session_team_migration_required": return "teamEdit.errorMigrationRequired";
    case "restoring": return "teamEdit.errorRestoring";
    default: return "teamEdit.errorUnconfirmed";
  }
}

type TeamRefusal = { request_id: string; error: string };
/** The replies of the team commands with their type, a refusal apart. */
export type TypedTeamWriteReply = Exclude<TeamWriteReply, TeamRefusal>;
export type TeamCreatedReply = Extract<WireEvent, { type: "session_group_created" }>;
export type TeamMemberResultReply = Extract<WireEvent, { type: "session_group_member_result" }>;

function isTypedTeamWriteReply(reply: unknown): reply is TypedTeamWriteReply {
  return typeof reply === "object" && reply !== null && "type" in reply && "request_id" in reply;
}

export function isTeamWriteReply(reply: unknown): reply is TeamWriteReply {
  return typeof reply === "object" && reply !== null && "request_id" in reply;
}

/** One pending team write. The guard takes only the typed replies of this
 * dialog's command (a refusal is recognised by `useTeamRequest` before this
 * guard runs), so a result of another team command in flight is never
 * mistaken for this one's. */
function useTeamWrite<R extends TypedTeamWriteReply>(transport: TeamTransport, key: string, accept: (reply: TypedTeamWriteReply) => reply is R) {
  return useTeamRequest<R>(transport, key, (reply): reply is R =>
    isTypedTeamWriteReply(reply) && accept(reply), writeErrorLabel, "teamEdit.errorUnconfirmed");
}

/** A whole-number stepper between `min` and `max`, keyboard operable. */
function CountStepper(props: { id: string; label: string; hint?: string; value: number; min: number; max: number; disabled: boolean; onChange: (value: number) => void }) {
  const t = useT();
  const clamp = (next: number) => Math.max(props.min, Math.min(props.max, Number.isFinite(next) ? Math.trunc(next) : props.min));
  return <div className="team-create-stepper">
    <label htmlFor={props.id} title={props.hint}>{props.label}</label>
    <div className="team-create-stepper-control">
      <button type="button" className="secondary" aria-label={t("teamEdit.decrease", { label: props.label })} disabled={props.disabled || props.value <= props.min}
        onClick={() => props.onChange(clamp(props.value - 1))}><Minus size={12} aria-hidden="true" /></button>
      <input id={props.id} type="number" inputMode="numeric" min={props.min} max={props.max} step={1} value={props.value}
        aria-label={props.label} disabled={props.disabled}
        onChange={(event) => props.onChange(clamp(Number(event.target.value)))} />
      <button type="button" className="secondary" aria-label={t("teamEdit.increase", { label: props.label })} disabled={props.disabled || props.value >= props.max}
        onClick={() => props.onChange(clamp(props.value + 1))}><Plus size={12} aria-hidden="true" /></button>
    </div>
  </div>;
}

export function TeamCreateDialog(props: {
  transport: TeamTransport;
  /** The admin's Session id once the Host created the team: the caller
   * selects it and focuses the composer. */
  onCreated: (groupId: string, adminSessionId: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState("");
  const [counts, setCounts] = useState<Record<Exclude<TeamRole, "admin">, number>>({ ...DEFAULT_MEMBER_COUNTS });
  const request = useTeamWrite(props.transport, "team-create", (reply): reply is TeamCreatedReply => reply.type === "session_group_created");
  const total = 1 + counts.aesthetic + counts.worker + counts.quality;
  const nameOk = name.trim().length > 0 && name.trim().length <= 80 && name === name.trim();
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
    return () => { if (node?.open) node.close(); };
  }, []);
  const close = () => { if (!request.busy) props.onClose(); };
  const submit = () => {
    if (!nameOk || total > TEAM_ACTIVE_MEMBER_CAP || request.busy) return;
    request.submit({ type: "session_group_create", name: name.trim(), members: { ...counts } }, (result) => {
      props.onClose();
      props.onCreated(result.group_id, result.admin_session_id);
    });
  };
  return createPortal(<dialog ref={dialog} className="team-create" aria-labelledby={titleId}
    onCancel={(event) => { event.preventDefault(); close(); }} onClose={() => { if (!request.busy) props.onClose(); }}
    data-testid="team-create-dialog">
    <header className="team-create-heading">
      <span className="team-create-icon"><Users size={18} aria-hidden="true" /></span>
      <h2 id={titleId}>{t("teamEdit.createTitle")}</h2>
      <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} disabled={request.busy} onClick={close}><X size={16} /></button>
    </header>
    <div className="team-create-body">
      <label className="team-create-name" htmlFor={`${titleId}-name`}>
        <span>{t("teamEdit.teamName")}</span>
        <input id={`${titleId}-name`} autoFocus maxLength={80} value={name} disabled={props.transport.disabled || request.busy}
          placeholder={t("teamEdit.teamNamePlaceholder")} aria-invalid={name.length > 0 && !nameOk}
          onChange={(event) => { setName(event.target.value); request.clearError(); }}
          onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); submit(); } }} />
      </label>
      <div className="team-create-fixed" data-testid="team-create-admin-fixed">
        <span>{t("teamEdit.roleAdmin")}</span><strong>1</strong><small>{t("teamEdit.adminFixed")}</small>
      </div>
      {(["aesthetic", "worker", "quality"] as const).map((role) => <CountStepper key={role} id={`${titleId}-${role}`}
        label={t(roleLabel(role))} value={counts[role]} min={0} max={TEAM_ACTIVE_MEMBER_CAP - 1} disabled={props.transport.disabled || request.busy}
        onChange={(value) => { setCounts((current) => ({ ...current, [role]: value })); request.clearError(); }} />)}
      <p className="team-create-total" data-testid="team-create-total" data-over={total > TEAM_ACTIVE_MEMBER_CAP || undefined}>
        {t(total > TEAM_ACTIVE_MEMBER_CAP ? "teamEdit.totalOver" : "teamEdit.total", { count: total, cap: TEAM_ACTIVE_MEMBER_CAP })}
      </p>
      <p className="team-create-hint">{t("teamEdit.createHint")}</p>
    </div>
    {request.error && <p className="team-create-error" role="alert">{t(request.error)}</p>}
    <footer className="team-create-actions">
      <button type="button" className="secondary" disabled={request.busy} onClick={close}>{t("common.cancel")}</button>
      <button type="button" className="primary" data-testid="team-create-submit" disabled={props.transport.disabled || request.busy || !nameOk || total > TEAM_ACTIVE_MEMBER_CAP} onClick={submit}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamEdit.createAction")}
      </button>
    </footer>
  </dialog>, document.body);
}

/** The roster of one team as the Host projects it, active and archived
 * apart, in the Host's order. */
export function splitRoster(group: SessionGroup): { active: Array<NonNullable<SessionGroup["members"]>[number]>; archived: Array<NonNullable<SessionGroup["members"]>[number]> } {
  const all = group.members ?? [];
  return { active: all.filter((member) => !member.archived), archived: all.filter((member) => member.archived) };
}

export function TeamMembersDialog(props: {
  group: SessionGroup;
  sessions: readonly Session[];
  transport: TeamTransport;
  /** Opens an archived member's read-only history; the dialog closes. */
  onOpenSession: (sessionId: string) => void;
  /** The Host applied the edit; `notified: false` when it could not wake the
   * admin (the roster still changed, so the command is never repeated). */
  onEdited: (result: TeamMemberResultReply) => void;
  onClose: () => void;
}) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const [add, setAdd] = useState<Record<Exclude<TeamRole, "admin">, number>>({ aesthetic: 0, worker: 0, quality: 0 });
  const [remove, setRemove] = useState<Set<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const rosterKey = (props.group.members ?? []).map((member) => `${member.session_id}:${member.archived ? 1 : 0}`).join("\n");
  const request = useTeamWrite(props.transport, "team-members", (reply): reply is TeamMemberResultReply => reply.type === "session_group_member_result");
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
    return () => { if (node?.open) node.close(); };
  }, []);
  // The draft is bound to the roster the user saw: any change to it (a
  // member archived elsewhere, a member added) drops what was ticked.
  useEffect(() => {
    setRemove(new Set());
    setAdd({ aesthetic: 0, worker: 0, quality: 0 });
    setConfirming(false);
  }, [rosterKey]);
  const { active, archived } = splitRoster(props.group);
  const adding = add.aesthetic + add.worker + add.quality;
  const removable = active.filter((member) => member.role !== "admin");
  const nameOf = (id: string) => props.sessions.find((session) => session.session_id === id)?.display_name
    ?? props.group.members?.find((member) => member.session_id === id)?.display_name ?? id;
  const dirty = adding > 0 || remove.size > 0;
  // Only an addition is bounded, and by the roster as it will be after this
  // one submission: a swap at a full 24 is allowed, a pure removal always is.
  const projected = active.length - remove.size + adding;
  const over = adding > 0 && projected > TEAM_ACTIVE_MEMBER_CAP;
  const close = () => { if (!request.busy) props.onClose(); };
  const submit = () => {
    if (!dirty || over || request.busy) return;
    request.submit({
      type: "session_group_member_update",
      group_id: props.group.id,
      ...(adding > 0 ? { add } : {}),
      ...(remove.size > 0 ? { remove: [...remove] } : {}),
    }, (result) => {
      // The Host applied the edit: the dialog closes on that result alone and
      // reports it; the caller only decides whether a notice is needed.
      props.onClose();
      props.onEdited(result);
    });
  };
  return createPortal(<dialog ref={dialog} className="team-create team-members" aria-labelledby={titleId}
    onCancel={(event) => { event.preventDefault(); if (confirming) setConfirming(false); else close(); }}
    data-testid="team-members-dialog" data-team-id={props.group.id}>
    <header className="team-create-heading">
      <span className="team-create-icon"><Users size={18} aria-hidden="true" /></span>
      <h2 id={titleId}>{t("teamEdit.membersTitle", { name: props.group.name })}</h2>
      <button type="button" className="icon-button" title={t("common.close")} aria-label={t("common.close")} disabled={request.busy} onClick={close}><X size={16} /></button>
    </header>
    <div className="team-create-body">
      <section className="team-members-section" aria-label={t("teamEdit.activeMembers")}>
        <h3>{t("teamEdit.activeMembers")}</h3>
        <ul className="team-members-list" role="list">
          {active.map((member) => <li key={member.session_id} className="team-members-row" data-session-id={member.session_id} data-role={member.role}>
            <span className="team-members-role">{member.role ? t(roleLabel(member.role)) : ""}</span>
            <span className="team-members-name" dir="auto">{nameOf(member.session_id)}</span>
            {member.role === "admin" ? <span className="team-members-admin">{t("teamEdit.adminFixed")}</span>
              : <label className="team-members-remove">
                <input type="checkbox" checked={remove.has(member.session_id)} disabled={request.busy}
                  aria-label={t("teamEdit.removeMember", { name: nameOf(member.session_id) })}
                  onChange={(event) => {
                    const next = new Set(remove);
                    if (event.target.checked) next.add(member.session_id); else next.delete(member.session_id);
                    setRemove(next); setConfirming(false); request.clearError();
                  }} />
                {t("teamEdit.remove")}
              </label>}
          </li>)}
        </ul>
      </section>
      <section className="team-members-section" aria-label={t("teamEdit.addMembers")}>
        <h3>{t("teamEdit.addMembers")}</h3>
        {(["aesthetic", "worker", "quality"] as const).map((role) => <CountStepper key={role} id={`${titleId}-add-${role}`}
          label={t("teamEdit.addRole", { role: t(roleLabel(role)) })} value={add[role]} min={0} max={TEAM_ACTIVE_MEMBER_CAP}
          disabled={request.busy} onChange={(value) => { setAdd((current) => ({ ...current, [role]: value })); setConfirming(false); request.clearError(); }} />)}
      </section>
      {archived.length > 0 && <details className="team-members-archived" data-testid="team-members-archived">
        <summary>{t("teamEdit.archivedMembers", { count: archived.length })}</summary>
        <ul className="team-members-list" role="list">
          {archived.map((member) => <li key={member.session_id} className="team-members-row is-archived" data-session-id={member.session_id}>
            <span className="team-members-role">{member.role ? t(roleLabel(member.role)) : ""}</span>
            <button type="button" className="team-members-open" data-testid="team-members-open"
              aria-label={t("teamEdit.openArchived", { name: nameOf(member.session_id) })}
              onClick={() => { if (!request.busy) props.onOpenSession(member.session_id); }}>
              <span className="team-members-name" dir="auto">{nameOf(member.session_id)}</span><ArrowUpRight size={13} aria-hidden="true" />
            </button>
            <span className="team-members-admin">{t("teamEdit.archivedMark")}</span>
          </li>)}
        </ul>
      </details>}
      {over && <p className="team-create-error" role="alert">{t("teamEdit.totalOver", { count: projected, cap: TEAM_ACTIVE_MEMBER_CAP })}</p>}
    </div>
    {request.error && <p className="team-create-error" role="alert">{t(request.error)}</p>}
    {!confirming ? <footer className="team-create-actions">
      <button type="button" className="secondary" disabled={request.busy} onClick={close}>{t("common.cancel")}</button>
      <button type="button" className="primary" data-testid="team-members-next" disabled={props.transport.disabled || request.busy || !dirty || over} onClick={() => setConfirming(true)}>
        {t("teamEdit.review")}
      </button>
    </footer> : <footer className="team-create-actions team-members-confirm" data-testid="team-members-confirm">
      <p className="team-members-impact">
        {t("teamEdit.impact", {
          add: t("teamEdit.impactAdd", { count: adding, roles: (["aesthetic", "worker", "quality"] as const).filter((role) => add[role] > 0).map((role) => `${t(roleLabel(role))}×${add[role]}`).join("、") || "—" }),
          remove: remove.size > 0 ? [...remove].map(nameOf).join("、") : "—",
        })}
      </p>
      <button type="button" className="secondary" disabled={request.busy} onClick={() => setConfirming(false)}>{t("teamEdit.back")}</button>
      <button type="button" className="primary danger" data-testid="team-members-submit" disabled={props.transport.disabled || request.busy} onClick={submit}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamEdit.confirmEdit")}
      </button>
    </footer>}
  </dialog>, document.body);
}
