import { useEffect, useId, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import { FilePenLine, LoaderCircle, RotateCcw, Users, X } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type Session, type SessionGroup, type WireEvent } from "./protocol";
import type { AckOnly } from "./session_team_request";

const MAX_BYTES = 8192;
export type PromptReply =
  | Extract<WireEvent, { type: "session_system_prompt_result" }>
  | Extract<WireEvent, { type: "session_group_system_prompt_result" }>
  | Extract<WireEvent, { type: "session_group_roles_confirmed" }>
  | Extract<WireEvent, { type: "session_group_created" }>
  | Extract<WireEvent, { type: "session_group_member_result" }>
  // An ACK that only releases a team dialog's buttons (a deleted team's
  // success is its absence from the Host's list).
  | AckOnly
  | { request_id: string; error: string };

type Props = {
  sessionId: string;
  sessionName: string;
  /** The Agent's team per the Host's current projection; `undefined` when
   * it belongs to none. A change (move, leave) re-derives the tabs. The lead
   * fields come with the Host's projection only. */
  team?: SessionGroup;
  /** Every Agent, for the team's member list (filtered to the team on each
   * render; the Host's membership is the only source). */
  sessions: readonly Pick<Session, "session_id" | "display_name" | "group_id" | "ordinal">[];
  disabled: boolean;
  send: (command: ClientCommand, id: string) => boolean;
  forget: (id: string) => void;
  reply: MutableRefObject<Map<string, (reply: PromptReply) => boolean>>;
  onOpen: () => void;
};

/** Which prompt an editor edits. The Agent's own prompt comes first; the
 * team-wide prompt is the last tab and only exists inside a team. The key
 * is a string so the active tab survives re-renders and can be validated
 * against the Host's current team. */
type Scope = { kind: "agent"; key: string } | { kind: "team"; key: string; groupId: string };
const AGENT_SCOPE: Scope = { kind: "agent", key: "agent" };
function teamScope(groupId: string): Scope {
  return { kind: "team", key: `team:${groupId}`, groupId };
}

function errorLabel(error: string): StringKey {
  switch (error) {
    case "session_system_prompt_conflict":
    case "session_group_system_prompt_conflict": return "systemPrompt.conflict";
    case "user_system_prompt_invalid": return "systemPrompt.invalid";
    case "user_system_prompt_too_large": return "systemPrompt.tooLarge";
    case "session_group_system_prompt_not_member": return "systemPrompt.notMember";
    case "session_group_store_too_large": return "systemPrompt.storeTooLarge";
    case "session_group_system_prompt_restoring": return "systemPrompt.restoring";
    default: return "systemPrompt.unconfirmed";
  }
}

export function SessionSystemPromptButton(props: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" className={`icon-button system-prompt-button${open ? " selected" : ""}`}
      aria-label={t("systemPrompt.title")} title={t("systemPrompt.title")} aria-haspopup="dialog"
      disabled={props.disabled} onClick={() => { props.onOpen(); setOpen(true); }}>
      <FilePenLine size={17} aria-hidden="true" />
    </button>
    {open && <PromptDialog {...props} onClose={() => setOpen(false)} />}
  </>;
}

function PromptDialog({ sessionId, sessionName, team, sessions, onClose, ...transport }: Props & { onClose: () => void }) {
  const t = useT();
  const titleId = useId();
  const baseId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  // Scopes are derived from the Host's current membership on every render.
  const scopes: Scope[] = team ? [AGENT_SCOPE, teamScope(team.id)] : [AGENT_SCOPE];
  const [activeKey, setActiveKey] = useState(AGENT_SCOPE.key);
  // A team the Agent left or moved away from is gone from the list: fall back
  // to the Agent tab. The stale team editor unmounts with its draft and any
  // pending reply, so nothing of the old team lingers or can be saved.
  const active = scopes.find((scope) => scope.key === activeKey) ?? AGENT_SCOPE;
  const [notice, setNotice] = useState(false);
  useEffect(() => {
    if (activeKey !== AGENT_SCOPE.key && !scopes.some((scope) => scope.key === activeKey)) {
      setActiveKey(AGENT_SCOPE.key);
      setNotice(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [team?.id, activeKey]);
  const setActive = (scope: Scope) => { setActiveKey(scope.key); setNotice(false); };
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  return createPortal(<dialog ref={dialog} className="session-system-prompt" aria-labelledby={titleId}
    onCancel={event => { event.preventDefault(); onClose(); }}>
    <header className="session-system-prompt-heading">
      <span className="session-system-prompt-icon"><FilePenLine size={19} aria-hidden="true" /></span>
      <div><h2 id={titleId}>{t("systemPrompt.title")}</h2><p dir="auto">{sessionName}</p></div>
      <button type="button" className="icon-button" aria-label={t("common.close")} onClick={onClose}><X size={18} /></button>
    </header>
    {notice && <p className="session-system-prompt-error" role="status">{t("systemPrompt.teamChanged")}</p>}
    {scopes.length > 1 && <div className="system-prompt-tabs" role="tablist" aria-labelledby={titleId}>
      {scopes.map((scope, index) => {
        const selected = scope.key === active.key;
        const tabId = `${baseId}-tab-${index}`;
        return <button key={tabId} id={tabId} type="button" role="tab" aria-selected={selected}
          aria-controls={`${baseId}-panel-${scope.key}`} tabIndex={selected ? 0 : -1}
          onClick={() => setActive(scope)}
          onKeyDown={event => {
            // Left/Right move between tabs, Home/End jump; focus follows.
            const current = scopes.findIndex((candidate) => candidate.key === active.key);
            const next = event.key === "ArrowRight" ? (current + 1) % scopes.length
              : event.key === "ArrowLeft" ? (current - 1 + scopes.length) % scopes.length
              : event.key === "Home" ? 0 : event.key === "End" ? scopes.length - 1 : -1;
            if (next < 0) return;
            event.preventDefault();
            setActive(scopes[next]);
            document.getElementById(`${baseId}-tab-${next}`)?.focus();
          }}>
          {scope.kind === "team" && <Users size={14} aria-hidden="true" />}
          {scope.kind === "team" ? t("systemPrompt.teamTab", { name: team!.name }) : t("systemPrompt.agentTab")}
        </button>;
      })}
    </div>}
    {/* Every scope stays mounted (hidden, not unmounted) so switching tabs
        keeps each draft and any in-flight request; the panel id is derived
        from the scope key, never from a positional index. */}
    {scopes.map((scope) => {
      const selected = scope.key === active.key;
      return <div key={scope.key} id={`${baseId}-panel-${scope.key}`} role={scopes.length > 1 ? "tabpanel" : undefined}
        aria-labelledby={scopes.length > 1 ? `${baseId}-tab-${scopes.indexOf(scope)}` : undefined}
        hidden={!selected}>
        <PromptEditor scope={scope} team={team} selected={selected} transport={{ ...transport, sessionId }} />
      </div>;
    })}
  </dialog>, document.body);
}

type EditorProps = {
  scope: Scope;
  team?: Props["team"];
  /** Load only on first selection; pending replies survive tab changes. */
  selected: boolean;
  transport: Pick<Props, "disabled" | "send" | "forget" | "reply"> & { sessionId: string };
};

function PromptEditor({ scope, team, selected, transport: { disabled, send, forget, reply, sessionId } }: EditorProps) {
  const t = useT();
  const inputId = useId();
  const isTeam = scope.kind === "team";
  const groupId = isTeam ? scope.groupId : undefined;
  const pending = useRef<{ id: string; timer: number; save: boolean; forget: Props["forget"] } | null>(null);
  const transportRef = useRef({ send, forget });
  transportRef.current = { send, forget };
  const [original, setOriginal] = useState<string>();
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<StringKey>();
  const [saved, setSaved] = useState(false);
  const bytes = new TextEncoder().encode(draft).length;
  const edited = original !== undefined && draft !== original;
  const mustReload = error === "systemPrompt.conflict" || error === "systemPrompt.unconfirmed";
  const stopWaiting = () => {
    const request = pending.current;
    if (request) {
      window.clearTimeout(request.timer);
      reply.current.delete(request.id);
      request.forget(request.id);
      pending.current = null;
    }
    return request;
  };
  const request = (text?: string, previous?: string) => {
    if (pending.current) return;
    const id = clientId(isTeam ? "team-prompt" : "system-prompt");
    const save = text !== undefined && previous !== undefined;
    const command: ClientCommand = isTeam
      ? save ? { type: "session_group_system_prompt_update", session_id: sessionId, group_id: groupId!, text, previous }
        : { type: "session_group_system_prompt_get", session_id: sessionId, group_id: groupId! }
      : save ? { type: "session_system_prompt_update", session_id: sessionId, text, previous }
        : { type: "session_system_prompt_get", session_id: sessionId };
    setBusy(true);
    setError(undefined);
    setSaved(false);
    const timer = window.setTimeout(() => {
      stopWaiting();
      setBusy(false);
      setError("systemPrompt.unconfirmed");
    }, 10000);
    pending.current = { id, timer, save, forget: transportRef.current.forget };
    reply.current.set(id, receive);
    if (!transportRef.current.send(command, id)) {
      stopWaiting();
      setBusy(false);
      setError("systemPrompt.unconfirmed");
    }
  };
  // One registration per pending editor (Agent and optional team). Dispose on
  // completion, timeout or unmount, never merely because another tab is active.
  const receive = (response: PromptReply) => {
    if (response.request_id !== pending.current?.id) return false;
    // A reply for another target (the Agent switched teams, or the dialog
    // moved on) must never overwrite this editor's text.
    if ("session_id" in response && (isTeam || response.session_id !== sessionId)) return false;
    if ("group_id" in response && (!isTeam || response.group_id !== groupId)) return false;
    // An ACK (accepted or committed) only says the Host took the command; it
    // is not the typed result. Consuming it here disposed the wait and the
    // registration before the result arrived, so the editor stayed empty and
    // disabled with no error. The wait (and its timeout) goes on until the
    // Host's result or refusal.
    if ("accepted" in response) return false;
    const current = stopWaiting();
    setBusy(false);
    if ("error" in response) setError(errorLabel(response.error));
    else if ("text" in response) {
      setOriginal(response.text);
      setDraft(response.text);
      setSaved(current?.save === true);
    }
    // Any other reply shape (a lead result, never registered under this
    // editor's id) is ignored here; the request was disposed above.
    return true;
  };
  useEffect(() => {
    if (selected && original === undefined && !pending.current) request();
    // Component lifetime is keyed to the scope (Agent or team); the editor
    // stays mounted while hidden so its draft and in-flight request survive.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reply, sessionId, groupId, selected]);
  useEffect(() => () => { stopWaiting(); }, []);
  return <form className="session-system-prompt-form" onSubmit={event => {
    event.preventDefault();
    if (edited && !disabled && !busy && !mustReload && bytes <= MAX_BYTES) request(draft, original);
  }}>
    <label htmlFor={inputId}>{isTeam ? t("systemPrompt.teamLabel") : t("systemPrompt.label")}</label>
    <textarea id={inputId} dir="auto" rows={8} spellCheck={false} autoComplete="off" value={draft}
      placeholder={isTeam ? t("systemPrompt.teamPlaceholder") : t("systemPrompt.placeholder")}
      disabled={disabled || original === undefined || busy}
      aria-invalid={bytes > MAX_BYTES || error === "systemPrompt.invalid" || undefined}
      onChange={event => { setDraft(event.target.value); setSaved(false); if (!mustReload) setError(undefined); }} />
    <div className="session-system-prompt-meta">
      <span>{t("systemPrompt.clearHint")}</span>
      <span dir="ltr" data-over-limit={bytes > MAX_BYTES || undefined}>{bytes.toLocaleString()} / {MAX_BYTES.toLocaleString()} B</span>
    </div>
    {error && <p className="session-system-prompt-error" role="alert">{t(error)}</p>}
    <footer className="session-system-prompt-actions">
      <span role="status">{busy ? t(original === undefined ? "systemPrompt.loading" : "systemPrompt.saving") : saved ? t("systemPrompt.saved") : ""}</span>
      {mustReload && <button type="button" className="secondary" disabled={disabled || busy} onClick={() => request()}>
        <RotateCcw size={14} aria-hidden="true" />{t("systemPrompt.reload")}</button>}
      <button type="submit" className="primary" disabled={disabled || busy || mustReload || !edited || bytes > MAX_BYTES}>
        {busy && original !== undefined && <LoaderCircle className="spin" size={14} aria-hidden="true" />}{t("common.save")}
      </button>
    </footer>
  </form>;
}
