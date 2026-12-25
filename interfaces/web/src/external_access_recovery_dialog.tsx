import { useEffect, useId, useRef, useState } from "react";
import { CheckCircle2, LoaderCircle, X, XCircle } from "lucide-react";
import { useT } from "./i18n";
import "./external_access_panel.css";

type ExternalAccessRecoveryItem = {
  session_id: string;
  display_name: string;
  /** The general API is already enabled on the Host; shown read-only. */
  general: boolean;
  /** A Feishu binding was saved before the restart; it is off until re-confirmed. */
  feishu: boolean;
};

type ExternalAccessRecoveryResult =
  | { status: "skipped" }
  | { status: "unknown" }
  | { status: "sending" }
  | { status: "restored" }
  | { status: "failed"; error: string };

type Offer = { overflow?: boolean; limit: number; items: ExternalAccessRecoveryItem[]; ticket: string; mem_epoch: number };

async function post(body: object) {
  const response = await fetch("/api/external-access-recovery", {
    method: "POST", headers: { "content-type": "application/json" },
    mode: "same-origin", redirect: "error", cache: "no-store",
    signal: AbortSignal.timeout(45000), body: JSON.stringify(body),
  });
  const data = await response.json();
  return { ok: response.ok, data };
}

export default function ExternalAccessRecoveryDialog() {
  const t = useT();
  const headingId = useId();
  const descriptionId = useId();
  const statusId = useId();
  const modal = useRef<HTMLDialogElement>(null);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const [results, setResults] = useState<Record<string, ExternalAccessRecoveryResult>>({});
  const [pending, setPending] = useState(false);
  const submitted = useRef(false);
  const live = useRef(false);
  useEffect(() => {
    live.current = true;
    // Defer the one-shot claim until StrictMode's trial mount has cleaned up.
    const timer = window.setTimeout(async () => {
      try {
        const { ok, data } = await post({});
        if (!ok) throw new Error("claim unavailable");
        if (live.current && (data.overflow || (data.items?.length && data.ticket && Number.isSafeInteger(data.mem_epoch)))) setOffer(data);
      } catch {
        console.warn("External access recovery unavailable; use the Agent settings to reconnect.");
      }
    }, 0);
    return () => { live.current = false; window.clearTimeout(timer); };
  }, []);
  useEffect(() => {
    if (offer) modal.current?.showModal();
  }, [offer]);
  if (!offer) return null;
  const { items, ticket, mem_epoch } = offer;
  const close = () => { live.current = false; setOffer(null); };
  const informational = !items.some(item => item.feishu);
  const chosen = items.filter(item => item.feishu && selected.has(item.session_id));
  const decidedCount = Object.values(results).filter(r => r.status !== "sending" && r.status !== "skipped").length;
  const allDecided = submitted.current && !pending;
  const overLimit = chosen.length > offer.limit;
  const confirm = async () => {
    if (submitted.current || !chosen.length || overLimit) return;
    submitted.current = true;
    setPending(true);
    setResults(Object.fromEntries(items.filter(i => i.feishu && !selected.has(i.session_id)).map(i => [i.session_id, { status: "skipped" }])));
    for (const { session_id } of chosen) {
      if (!live.current) return;
      const update = (result: ExternalAccessRecoveryResult) => setResults(prev => ({ ...prev, [session_id]: result }));
      update({ status: "sending" });
      try {
        const { ok, data } = await post({ session_id, ticket, mem_epoch });
        if (ok && data?.feishu_running === true) update({ status: "restored" });
        else if (!ok && typeof data?.error === "string" && /^(feishu_|external_access_|session_not_found$|unauthorized$)/.test(data.error)) {
          update({ status: "failed", error: data.error });
        } else update({ status: "unknown" });
      } catch {
        // A lost response does not prove that the Host rejected activation.
        update({ status: "unknown" });
      }
    }
    setPending(false);
  };
  const toggle = (sessionId: string, next: boolean) => {
    setSelected((current) => {
      const nextSet = new Set(current);
      if (next) nextSet.add(sessionId);
      else nextSet.delete(sessionId);
      return nextSet;
    });
  };
  return (
      <dialog ref={modal} className="decision-modal external-access-recovery-dialog"
        aria-labelledby={headingId} aria-describedby={pending ? `${descriptionId} ${statusId}` : descriptionId}
        onCancel={event => { event.preventDefault(); close(); }}>
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">{t("externalAccess.recoveryEyebrow")}</span>
            <h2 id={headingId}>{t(informational ? "externalAccess.recoveryInfoTitle" : "externalAccess.recoveryTitle")}</h2>
          </div>
          <button
            type="button"
            className="icon-button"
            title={t("externalAccess.recoveryClose")}
            aria-label={t("externalAccess.recoveryClose")}
            onClick={close}
          >
            <X size={16} />
          </button>
        </div>
        <p id={descriptionId} className="external-access-recovery-body">
          {offer.overflow ? t("externalAccess.recoveryOverflow") : t(informational ? "externalAccess.recoveryInfoBody" : "externalAccess.recoveryBody")}
        </p>
        {!offer.overflow && <ul className="external-access-recovery-list">
          {items.map((item) => {
            const result = results[item.session_id];
            const locked = !!result || pending;
            return (
              <li
                key={item.session_id}
                className="external-access-recovery-row"
                data-session-id={item.session_id}
                data-result={result?.status ?? "undecided"}
                data-selected={selected.has(item.session_id) ? "true" : "false"}
              >
                <label className="external-access-recovery-agent">
                  {item.feishu && <input
                    type="checkbox"
                    checked={selected.has(item.session_id)}
                    disabled={locked}
                    onChange={(event) => toggle(item.session_id, event.target.checked)}
                  />}
                  <span className="external-access-recovery-name" title={item.display_name}>
                    {item.display_name}
                  </span>
                </label>
                <span className="external-access-recovery-flags">
                  {item.general && (
                    <span className="external-access-recovery-flag general">
                      {t("externalAccess.recoveryGeneralOn")}
                    </span>
                  )}
                  {item.feishu && (
                    <span className="external-access-recovery-flag feishu">
                      {t("externalAccess.recoveryFeishuBound")}
                    </span>
                  )}
                </span>
                <span className="external-access-recovery-result" role="status">
                  {result?.status === "sending" && (
                    <>
                      <LoaderCircle size={12} className="spin" /> {t("externalAccess.recoverySending")}
                    </>
                  )}
                  {result?.status === "restored" && (
                    <>
                      <CheckCircle2 size={12} /> {t("externalAccess.recoveryRestored")}
                    </>
                  )}
                  {result?.status === "skipped" && (
                    <span className="muted">{t("externalAccess.recoverySkipped")}</span>
                  )}
                  {result?.status === "unknown" && t("externalAccess.recoveryUnknown")}
                  {result?.status === "failed" && (
                    <span className="error" title={result.error}>
                      <XCircle size={12} /> {result.error === "feishu_profile_mismatch" ? t("externalAccess.feishuProbeMismatch") : t("externalAccess.recoveryFailed", { error: result.error })}
                    </span>
                  )}
                </span>
              </li>
            );
          })}
        </ul>}
        {overLimit && <p role="alert">{t("externalAccess.recoveryLimit", { limit: offer.limit })}</p>}
        {pending && (
          <p id={statusId} className="external-access-recovery-status" role="status" aria-live="polite">
            {t("externalAccess.recoveryProgress", { done: decidedCount, total: chosen.length })}
          </p>
        )}
        <div className="decision-actions">
          <button type="button" className="secondary" onClick={close}>
            {pending ? t("externalAccess.recoveryStop") : informational || allDecided ? t("common.close") : t("externalAccess.recoveryLater")}
          </button>
          {!informational && !allDecided && (
            <button type="button" className="primary" disabled={pending || !chosen.length || overLimit} onClick={confirm}>
              {t("externalAccess.recoveryConfirm")}
            </button>
          )}
        </div>
      </dialog>
  );
}
