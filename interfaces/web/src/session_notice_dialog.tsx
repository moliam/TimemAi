// Small centered notices for the sidebar's own flows. The Host stays the
// only authority: a notice only presents a Host decision (or a local
// input check) and emits the user's close/confirm intent; it never decides
// the outcome itself. Both callers keep their flow state outside, so the
// same dialog can hand control straight back (a rejected rename returns to
// its editor, a first-Agent offer opens the existing create dialog).
//
// A native modal `<dialog>` keeps focus inside itself and gives the browser
// back the focus it took when it closes; `closedby` decides whether Escape
// is a way out (the first-Agent offer: yes; a rename the Host refused: the
// only exit is the one button, which returns to the editor).
import { useEffect, useId, useRef } from "react";
import { X } from "lucide-react";
import { createPortal } from "react-dom";
import { useT } from "./i18n";

export type SessionNoticeDialogProps = {
  title: string;
  detail: string;
  confirmLabel: string;
  onConfirm: () => void;
  /** Optional second way out ("later", or the X). Without it the X and
   * Escape still close, but run the same `onConfirm`: every exit is one
   * path back to what the user was doing. */
  dismissLabel?: string;
  onDismiss?: () => void;
};

export function SessionNoticeDialog({
  title,
  detail,
  confirmLabel,
  onConfirm,
  dismissLabel,
  onDismiss,
}: SessionNoticeDialogProps) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const later = dismissLabel && onDismiss ? onDismiss : undefined;
  // The browser's Escape on a modal dialog fires `cancel`; closing the node
  // then runs the same exit as the buttons, so there is exactly one path.
  const dismiss = () => {
    if (later) later();
    else onConfirm();
  };
  useEffect(() => {
    const node = dialog.current;
    if (node && !node.open) node.showModal();
  }, []);
  return createPortal(
    <dialog
      ref={dialog}
      className="session-notice"
      aria-labelledby={titleId}
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
    >
      <div className="modal-titlebar">
        <h2 id={titleId}>{title}</h2>
        <button
          type="button"
          className="icon-button"
          title={t("common.close")}
          aria-label={t("common.close")}
          onClick={dismiss}
        >
          <X size={16} />
        </button>
      </div>
      <p className="session-notice-detail">{detail}</p>
      <div className="decision-actions">
        {later ? (
          <button type="button" className="secondary" onClick={later}>
            {dismissLabel}
          </button>
        ) : null}
        <button type="button" className="primary" autoFocus onClick={onConfirm}>
          {confirmLabel}
        </button>
      </div>
    </dialog>,
    document.body,
  );
}
