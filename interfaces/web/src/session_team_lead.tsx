// Team lead: the explicit choice of which member leads a team, and the
// listing of that choice. The Host owns the fact (`lead_session_id` on the
// team projection, derived `needs_lead`, and the pre-existing-team marker);
// this module only renders the Host's projection and submits the user's
// explicit choice. Nothing here assigns a lead on its own, and the client
// never clears a lead: a non-empty team's lead is cleared by the Host alone,
// when the lead leaves.
import { useEffect, useId, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import { Crown, LoaderCircle } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type WireEvent, type Session, type SessionGroup } from "./protocol";

export type LeadReply =
  | Extract<WireEvent, { type: "session_group_lead_result" }>
  | { request_id: string; error: string };

type Member = Pick<Session, "session_id" | "display_name" | "group_id" | "ordinal">;

/** Members of `group` per the Host's current membership projection, in the
 * Host's own order (by `ordinal`). Derived on every render from the latest
 * snapshot/events, so a member who left disappears at once and can no longer
 * be chosen or submitted. */
export function teamMembers(sessions: readonly Member[], groupId: string): Member[] {
  return sessions
    .filter((session) => session.group_id === groupId)
    .sort((a, b) => a.ordinal - b.ordinal);
}

/** A draft choice bound to the lead the user saw when choosing. It is valid
 * only while that is still the Host's lead and the member is still in the
 * team; once it has become invalid it is dropped for good, so a member who
 * leaves and rejoins (same id) or a lead that flips back never resurrects a
 * preselection the user did not make against the current state. */
function useLeadChoice(lead: string | null, memberIds: Set<string>) {
  const [choice, setChoice] = useState<{ sessionId: string; lead: string | null } | null>(null);
  const valid = choice !== null && choice.lead === lead && memberIds.has(choice.sessionId);
  const chosen = valid ? choice!.sessionId : null;
  useEffect(() => {
    if (!valid && choice !== null) setChoice(null);
  }, [valid, choice]);
  return { chosen, pick: (sessionId: string) => setChoice({ sessionId, lead }), clear: () => setChoice(null) };
}

function leadErrorLabel(error: string): StringKey {
  switch (error) {
    case "session_group_lead_conflict": return "teamLead.conflict";
    case "session_group_lead_not_member": return "teamLead.notMember";
    case "session_group_lead_restoring": return "teamLead.restoring";
    case "session_not_found": return "teamLead.notMember";
    case "session_group_not_found": return "teamLead.teamGone";
    default: return "teamLead.unconfirmed";
  }
}

/** Shared request/response plumbing for the lead write. The reply map is the
 * one `main.tsx` routes `session_group_lead_result` (and a rejected ack)
 * into; the request is registered under its command id and disposed on
 * completion, timeout or unmount. */
function useLeadRequest(send: Transport["send"], forget: Transport["forget"], reply: Transport["reply"]) {
  const pending = useRef<{ id: string; timer: number } | null>(null);
  const transportRef = useRef({ send, forget });
  transportRef.current = { send, forget };
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<StringKey>();
  const stopWaiting = () => {
    const request = pending.current;
    if (request) {
      window.clearTimeout(request.timer);
      reply.current.delete(request.id);
      transportRef.current.forget(request.id);
      pending.current = null;
    }
  };
  const receive = (response: LeadReply) => {
    if (response.request_id !== pending.current?.id) return false;
    stopWaiting();
    setBusy(false);
    if ("error" in response) setError(leadErrorLabel(response.error));
    return true;
  };
  const submit = (command: ClientCommand) => {
    if (pending.current) return;
    const id = clientId("team-lead");
    setBusy(true);
    setError(undefined);
    const timer = window.setTimeout(() => {
      stopWaiting();
      setBusy(false);
      setError("teamLead.unconfirmed");
    }, 10000);
    pending.current = { id, timer };
    reply.current.set(id, receive);
    if (!transportRef.current.send(command, id)) {
      stopWaiting();
      setBusy(false);
      setError("teamLead.unconfirmed");
    }
  };
  useEffect(() => () => { stopWaiting(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  return { submit, busy, error, clearError: () => setError(undefined) };
}

type Transport = {
  disabled: boolean;
  send: (command: ClientCommand, id: string) => boolean;
  forget: (id: string) => void;
  /** The shared reply map; a lead reply consumer ignores any other reply. */
  reply: MutableRefObject<Map<string, (reply: never) => boolean>>;
};

/** The lead panel shown inside the team tab of a member's prompt dialog: who
 * leads, and an explicit choice among the current members. Changing a lead
 * that exists is cancellable; the choice is only ever submitted on Confirm. */
export function TeamLeadPanel(props: {
  group: SessionGroup;
  /** The member through whose dialog the choice is made (the requester). */
  requester: string;
  members: Member[];
  transport: Transport;
}) {
  const t = useT();
  const groupId = props.group.id;
  const lead = props.group.lead_session_id ?? null;
  const request = useLeadRequest(props.transport.send, props.transport.forget, props.transport.reply);
  const memberIds = new Set(props.members.map((member) => member.session_id));
  const { chosen, pick, clear } = useLeadChoice(lead, memberIds);
  const dirty = chosen !== null && chosen !== lead;
  const nameOf = (id: string) => props.members.find((member) => member.session_id === id)?.display_name ?? id;
  const confirm = () => {
    if (chosen === null || request.busy) return;
    request.submit({ type: "session_group_lead_set", requester: props.requester, group_id: groupId, session_id: chosen, ...(lead ? { previous: lead } : {}) });
    clear();
  };
  return <section className="team-lead" aria-labelledby={useId()}>
    <div className="team-lead-heading">
      <Crown size={15} aria-hidden="true" />
      <strong>{t("teamLead.title")}</strong>
      <span className="team-lead-current" role="status" data-lead={lead ?? undefined}>
        {lead ? t("teamLead.current", { name: nameOf(lead) }) : t("teamLead.none")}
      </span>
    </div>
    <p className="team-lead-hint">{t("teamLead.hint")}</p>
    <div className="team-lead-options" role="radiogroup" aria-label={t("teamLead.title")}>
      {props.members.map((member) => {
        const selected = chosen === member.session_id;
        return <label key={member.session_id} className={`team-lead-option${selected ? " selected" : ""}${member.session_id === lead ? " is-lead" : ""}`}>
          <input type="radio" name={`team-lead-${groupId}`} value={member.session_id}
            checked={selected} disabled={props.transport.disabled || request.busy}
            onChange={() => { pick(member.session_id); request.clearError(); }} />
          <span dir="auto">{member.display_name}</span>
          {member.session_id === lead && <span className="team-lead-badge">{t("teamLead.badge")}</span>}
          {member.session_id === props.requester && member.session_id !== lead && <span className="team-lead-you">{t("teamLead.you")}</span>}
        </label>;
      })}
    </div>
    {request.error && <p className="team-lead-error" role="alert">{t(request.error)}</p>}
    <footer className="team-lead-actions">
      {dirty && <button type="button" className="secondary" disabled={request.busy} onClick={() => { clear(); request.clearError(); }}>{t("common.cancel")}</button>}
      <button type="button" className="primary" data-testid="team-lead-confirm" disabled={props.transport.disabled || request.busy || !dirty} onClick={confirm}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamLead.confirm")}
      </button>
    </footer>
  </section>;
}

/** The mandatory choice for a team that must have a lead now: a non-empty
 * team without one whose gap is not a pre-existing one (a new member joined
 * an unled team, or the lead left). Shown even when the user is looking at
 * another Agent or team (the Host says which team needs a lead, not the
 * client). The choice must be made: there is no "later", Escape and the
 * backdrop do not close it, and when several teams need a lead they are
 * resolved in the Host's order, one after the other. Only the ordinary change
 * of an existing lead (in the team tab) is cancellable. No default is
 * preselected; the dialog stays open until the Host confirms the choice. */
export function TeamLeadRequiredDialog(props: {
  group: SessionGroup;
  /** The member through whose dialog the choice is made: the active Agent
   * when it belongs to the team, else the team's first member. */
  requester: string;
  members: Member[];
  transport: Transport;
}) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  // Same rule as the panel: the draft keeps the lead the user saw; a lead
  // set elsewhere or a departed member drops it for good.
  const lead = props.group.lead_session_id ?? null;
  const request = useLeadRequest(props.transport.send, props.transport.forget, props.transport.reply);
  const memberIds = new Set(props.members.map((member) => member.session_id));
  const { chosen, pick } = useLeadChoice(lead, memberIds);
  useEffect(() => {
    const node = dialog.current!;
    if (!node.open) node.showModal();
  }, []);
  // Fail closed: whatever closed the dialog (Escape on a browser whose cancel
  // event is not cancelable, a close request from the platform), the choice
  // is still mandatory while this team is mounted, so it is opened again.
  // `closedby="none"` asks the browser not to close on Escape at all.
  const reopenIfClosed = () => {
    const node = dialog.current;
    // `isConnected`: a `close` event can arrive after React detached the node
    // (unmount/re-render window); showModal() on a detached dialog would throw.
    if (node && node.isConnected && !node.open) node.showModal();
  };
  const confirm = () => {
    if (chosen === null || request.busy) return;
    request.submit({ type: "session_group_lead_set", requester: props.requester, group_id: props.group.id, session_id: chosen, ...(lead ? { previous: lead } : {}) });
  };
  // Escape is the browser's own cancel on a modal dialog; the choice is
  // mandatory, so it is swallowed where the cancel event is cancelable, the
  // browser is asked not to close on Escape (`closedby="none"`), and a close
  // that happens anyway reopens the dialog (the backdrop of a modal dialog
  // does not close it either). The dialog goes away only when the Host's
  // projection no longer reports this team as needing a lead.
  return createPortal(<dialog ref={dialog} className="team-lead-required" aria-labelledby={titleId}
    closedby="none" onCancel={event => event.preventDefault()} onClose={reopenIfClosed}>
    <header className="team-lead-required-heading">
      <span className="team-lead-required-icon"><Crown size={19} aria-hidden="true" /></span>
      <div><h2 id={titleId}>{t("teamLead.requiredTitle", { name: props.group.name })}</h2>
        <p dir="auto">{t("teamLead.requiredHint")}</p></div>
    </header>
    <div className="team-lead-options" role="radiogroup" aria-labelledby={titleId}>
      {props.members.map((member) => <label key={member.session_id} className={`team-lead-option${chosen === member.session_id ? " selected" : ""}`}>
        <input type="radio" name={`team-lead-required-${props.group.id}`} value={member.session_id}
          checked={chosen === member.session_id} disabled={props.transport.disabled || request.busy}
          onChange={() => { pick(member.session_id); request.clearError(); }} />
        <span dir="auto">{member.display_name}</span>
      </label>)}
    </div>
    {props.members.length === 0 && <p className="team-lead-hint">{t("teamLead.noMembers")}</p>}
    {request.error && <p className="team-lead-error" role="alert">{t(request.error)}</p>}
    <footer className="team-lead-actions">
      <button type="button" className="primary" data-testid="team-lead-required-confirm" disabled={props.transport.disabled || request.busy || chosen === null} onClick={confirm}>
        {request.busy && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("teamLead.confirm")}
      </button>
    </footer>
  </dialog>, document.body);
}
