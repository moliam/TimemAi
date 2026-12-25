import { useEffect, useId, useRef, useState, type MutableRefObject } from "react";
import { createPortal } from "react-dom";
import { FilePenLine, LoaderCircle, LockKeyhole, RotateCcw, X } from "lucide-react";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type WireEvent } from "./protocol";

const MAX_BYTES = 8192;
export type PromptReply = Extract<WireEvent, { type: "session_system_prompt_result" }> | { request_id: string; error: string };

type Props = {
  sessionId: string;
  sessionName: string;
  disabled: boolean;
  send: (command: ClientCommand, id: string) => boolean;
  forget: (id: string) => void;
  reply: MutableRefObject<((reply: PromptReply) => boolean) | null>;
  onOpen: () => void;
};

function errorLabel(error: string): StringKey {
  switch (error) {
    case "session_system_prompt_conflict": return "systemPrompt.conflict";
    case "user_system_prompt_invalid": return "systemPrompt.invalid";
    case "user_system_prompt_too_large": return "systemPrompt.tooLarge";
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

function PromptDialog({ sessionId, sessionName, disabled, send, forget, reply, onClose }: Props & { onClose: () => void }) {
  const t = useT();
  const titleId = useId();
  const detailId = useId();
  const inputId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const pending = useRef<{ id: string; timer: number; save: boolean; forget: Props["forget"] } | null>(null);
  const transport = useRef({ send, forget });
  transport.current = { send, forget };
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
      request.forget(request.id);
      pending.current = null;
    }
    return request;
  };
  const request = (text?: string, previous?: string) => {
    if (pending.current) return;
    const id = clientId("system-prompt");
    const save = text !== undefined && previous !== undefined;
    const command: ClientCommand = save ? { type: "session_system_prompt_update", session_id: sessionId, text, previous }
      : { type: "session_system_prompt_get", session_id: sessionId };
    setBusy(true);
    setError(undefined);
    setSaved(false);
    const timer = window.setTimeout(() => {
      stopWaiting();
      setBusy(false);
      setError("systemPrompt.unconfirmed");
    }, 10000);
    pending.current = { id, timer, save, forget: transport.current.forget };
    if (!transport.current.send(command, id)) {
      stopWaiting();
      setBusy(false);
      setError("systemPrompt.unconfirmed");
    }
  };
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    const receive = (response: PromptReply) => {
      if (response.request_id !== pending.current?.id || ("session_id" in response && response.session_id !== sessionId)) return false;
      const current = stopWaiting();
      setBusy(false);
      if ("error" in response) setError(errorLabel(response.error));
      else {
        setOriginal(response.text);
        setDraft(response.text);
        setSaved(current?.save === true);
      }
      return true;
    };
    reply.current = receive;
    request();
    return () => {
      if (reply.current === receive) reply.current = null;
      stopWaiting();
      node.close();
    };
    // Component lifetime is keyed to the current Host session.
  }, [reply, sessionId]);
  return createPortal(<dialog ref={dialog} className="session-system-prompt" aria-labelledby={titleId} aria-describedby={detailId}
    onCancel={event => { event.preventDefault(); onClose(); }}>
    <header className="session-system-prompt-heading">
      <span className="session-system-prompt-icon"><FilePenLine size={19} aria-hidden="true" /></span>
      <div><h2 id={titleId}>{t("systemPrompt.title")}</h2><p dir="auto">{sessionName}</p></div>
      <button type="button" className="icon-button" aria-label={t("common.close")} onClick={onClose}><X size={18} /></button>
    </header>
    <form className="session-system-prompt-form" onSubmit={event => {
      event.preventDefault();
      if (edited && !disabled && !busy && !mustReload && bytes <= MAX_BYTES) request(draft, original);
    }}>
      <p id={detailId} className="session-system-prompt-scope"><LockKeyhole size={14} aria-hidden="true" />{t("systemPrompt.scope")}</p>
      <label htmlFor={inputId}>{t("systemPrompt.label")}</label>
      <textarea id={inputId} dir="auto" rows={8} spellCheck={false} autoComplete="off" value={draft}
        placeholder={t("systemPrompt.placeholder")} disabled={disabled || original === undefined || busy}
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
    </form>
  </dialog>, document.body);
}
