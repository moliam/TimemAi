import { useEffect, useId, useMemo, useRef, useState } from "react";
import { CheckCircle2, LoaderCircle, X, XCircle } from "lucide-react";
import type { Session } from "./protocol";
import { useT } from "./i18n";
import { externalAccessWrite, bindingScope, scopeIds, scopeGroupName, wireScope, type ExternalAccessBinding, type FeishuScope } from "./external_access";
import "./external_access_panel.css";

type ExternalAccessRecoveryItem = {
  session_id: string;
  display_name: string;
  /** The local profile of this Feishu binding; `null` on a read-only General row. */
  profile: string | null;
  /** The general API is already enabled on the Host; shown read-only. */
  general: boolean;
  /** A saved Feishu binding with no running child; it stays off until confirmed. */
  feishu: boolean;
  /** The App ID the user approves for this row. */
  app_id?: string | null;
  /** The signed-in user the Host verified for this row when the list was claimed;
   * the start is refused if the sign-in changes before the confirm. */
  owner?: string | null;
  /** The local profile could not be verified now; the row cannot be started. */
  unavailable?: boolean;
  /** Who this binding accepts requests from, as the Host projects it; a
   * combined row must be confirmed with exactly this scope (Start sends it
   * back wire-shaped, never a browser-chosen group). */
  scope?: FeishuScope | null;
};

/** One key per binding: an Agent with two saved bots has two rows. */
const rowKey = (item: Pick<ExternalAccessRecoveryItem, "session_id" | "profile">) => `${item.session_id}\u0000${item.profile ?? ""}`;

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
    ...externalAccessWrite,
    signal: AbortSignal.timeout(45000), body: JSON.stringify(body),
  });
  const data = await response.json();
  return { ok: response.ok, data };
}

/**
 * The connection confirmation list. Without a `request` it claims once on
 * mount (the startup offer). With a `request` (the settings panel's
 * "Connect" button) it opens on demand, claims a fresh list and preselects
 * that row; closing it without confirming starts nothing.
 */
export default function ExternalAccessRecoveryDialog({ request, onClose, sessions, sessionGroupNames }: {
  sessions: readonly Pick<Session, "session_id" | "display_name" | "group_id">[];
  sessionGroupNames: ReadonlyMap<string, string>;
  request?: { sessionId: string; profile: string } | null; onClose?: () => void;
}) {
  const t = useT();
  const headingId = useId();
  const descriptionId = useId();
  const statusId = useId();
  const modal = useRef<HTMLDialogElement>(null);
  const [manualState, setManualState] = useState<"loading" | "failed" | "empty" | null>(null);
  const [retry, setRetry] = useState(0);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const [results, setResults] = useState<Record<string, ExternalAccessRecoveryResult>>({});
  const [pending, setPending] = useState(false);
  const submitted = useRef(false);
  const live = useRef(false);
  // Claim once; returns the cleanup that cancels a claim still in flight.
  // The request itself is deferred until StrictMode's trial mount has
  // cleaned up. With a panel `request`, the named row is preselected when it
  // is startable (verified and offered without `unavailable`).
  const requestKey = request ? `${request.sessionId}\u0000${request.profile}` : null;
  const requested = useRef(false);
  useEffect(() => {
    // Closing a manual request does not trigger a second startup offer.
    if (!requestKey && requested.current) return;
    if (requestKey) requested.current = true;
    let cancelled = false;
    live.current = true;
    setOffer(null);
    setManualState(requestKey ? "loading" : null);
    setResults({}); setPending(false); submitted.current = false;
    setSelected(new Set());
    const timer = window.setTimeout(async () => {
      try {
        const { ok, data } = await post({ purpose: requestKey ? "manual" : "auto" });
        if (cancelled || !live.current) return;
        if (!ok || !Array.isArray(data?.items) || (!data.overflow && data.items.length &&
          (!data.ticket || !Number.isSafeInteger(data.mem_epoch)))) throw new Error("claim unavailable");
        if (!data.overflow && !data.items.length) {
          if (requestKey) setManualState("empty");
          return;
        }
        if (requestKey && data.items.some((item: ExternalAccessRecoveryItem) =>
          rowKey(item) === requestKey && item.feishu && !item.unavailable)) setSelected(new Set([requestKey]));
        setManualState(null);
        setOffer(data);
      } catch {
        if (cancelled || !live.current) return;
        if (requestKey) setManualState("failed");
        else console.warn("External access recovery unavailable; use the Agent settings to reconnect.");
      }
    }, 0);
    return () => { cancelled = true; live.current = false; window.clearTimeout(timer); };
  }, [requestKey, retry]);
  // Names are live presentation only. Never change the claimed binding, selection or ticket.
  const bySession = useMemo(() => offer && new Map(sessions.map(row => [row.session_id, row])), [offer, sessions]);
  const visible = !!offer || !!manualState;
  useEffect(() => {
    if (visible && !modal.current?.open) modal.current?.showModal();
  }, [visible]);
  const close = () => { live.current = false; setOffer(null); setManualState(null); setSelected(new Set()); onClose?.(); };
  if (manualState && request) return (
    <dialog ref={modal} className="decision-modal external-access-recovery-dialog" aria-labelledby={headingId}
      onCancel={event => { event.preventDefault(); close(); }}>
      <h2 id={headingId}>{t("externalAccess.recoveryTitle")} · <bdi>{request.profile}</bdi></h2>
      <p className="external-access-recovery-body" role={manualState === "loading" ? "status" : "alert"}>
        {t(manualState === "loading" ? "externalAccess.recoveryLoading" : manualState === "empty"
          ? "externalAccess.recoveryMissing" : "externalAccess.recoveryLoadFailed")}
      </p>
      <div className="decision-actions">
        <button type="button" className="secondary" onClick={close}>{t("common.close")}</button>
        {manualState !== "loading" && <button type="button" className="primary" onClick={() => setRetry(n => n + 1)}>{t("common.retry")}</button>}
      </div>
    </dialog>
  );
  if (!offer) return null;
  const { items, ticket, mem_epoch } = offer;
  const missing = requestKey && !offer.overflow && !items.some(item => item.feishu && rowKey(item) === requestKey);
  const informational = !items.some(item => item.feishu);
  const chosen = items.filter(item => item.feishu && !item.unavailable && selected.has(rowKey(item)));
  const decidedCount = Object.values(results).filter(r => r.status !== "sending" && r.status !== "skipped").length;
  const allDecided = submitted.current && !pending;
  const overLimit = chosen.length > offer.limit;
  const confirm = async () => {
    if (submitted.current || !chosen.length || overLimit) return;
    submitted.current = true;
    setPending(true);
    setResults(Object.fromEntries(items.filter(i => i.feishu && !selected.has(rowKey(i))).map(i => [rowKey(i), { status: "skipped" }])));
    for (const item of chosen) {
      if (!live.current) return;
      const { session_id, profile } = item;
      const key = rowKey(item);
      const update = (result: ExternalAccessRecoveryResult) => setResults(prev => ({ ...prev, [key]: result }));
      update({ status: "sending" });
      try {
        // A combined row is confirmed for the scope the list showed; the Host
        // refuses a stale or omitted scope (409) rather than connecting a
        // group the user never saw. Private rows send exactly what they did.
        const scope = item.scope && item.scope.mode !== "private_only" ? { feishu_scope: wireScope(item.scope) } : {};
        const { ok, data } = await post({ session_id, profile, ticket, mem_epoch, ...scope });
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
  const toggle = (key: string, next: boolean) => {
    setSelected((current) => {
      const nextSet = new Set(current);
      if (next) nextSet.add(key);
      else nextSet.delete(key);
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
        {missing && <p role="alert">{t("externalAccess.recoveryMissing")}</p>}
        {!offer.overflow && <ul className="external-access-recovery-list">
          {items.map((item) => {
            const key = rowKey(item);
            const session = bySession?.get(item.session_id);
            const team = session?.group_id && sessionGroupNames.get(session.group_id);
            const agent = session?.display_name ?? item.display_name;
            const name = team ? `${team} · ${agent}` : agent;
            const result = results[key];
            const locked = !!result || pending;
            const groupIds = scopeIds(item.scope);
            return (
              <li
                key={key}
                className="external-access-recovery-row"
                data-session-id={item.session_id}
                data-profile={item.profile ?? undefined}
                data-result={result?.status ?? "undecided"}
                data-selected={selected.has(key) ? "true" : "false"}
              >
                <label className="external-access-recovery-agent">
                  {item.feishu && <input
                    type="checkbox"
                    checked={selected.has(key)}
                    disabled={locked || !!item.unavailable}
                    onChange={(event) => toggle(key, event.target.checked)}
                  />}
                  <span className="external-access-recovery-name" title={item.profile ? `${name} · ${item.profile}` : name}>
                    {name}
                    {/* Each identity value names its field. The profile and the App
                        ID are one fact when they are the same non-empty text: one
                        labelled line, never two. An empty value renders nothing. */}
                    {item.profile && item.app_id && item.profile === item.app_id && (
                      <small className="external-access-recovery-profile">{t("externalAccess.recoveryProfileAndAppId", { value: item.profile })}</small>
                    )}
                    {item.profile && item.app_id !== item.profile && (
                      <small className="external-access-recovery-profile">{t("externalAccess.recoveryProfile", { profile: item.profile })}</small>
                    )}
                    {item.app_id && item.app_id !== item.profile && (
                      <small className="external-access-recovery-profile">{t("externalAccess.recoveryAppId", { appId: item.app_id })}</small>
                    )}
                    {item.feishu && item.scope && groupIds.length > 0 && (
                      <small className="external-access-recovery-scope" data-testid="recovery-scope">{groupIds.length === 1
                        ? t("externalAccess.feishuScopeGroupTag", { name: scopeGroupName(item.scope, groupIds[0]) ?? groupIds[0] })
                        : t("externalAccess.feishuScopeGroupCount", { count: groupIds.length })}</small>
                    )}
                    {item.feishu && <small className="external-access-recovery-owner">{item.unavailable ? t("externalAccess.recoveryOwnerUnverified") : t("externalAccess.recoveryOwner", { owner: item.owner ?? "" })}</small>}
                  </span>
                </label>
                {item.feishu && item.scope && groupIds.length > 1 && <details className="external-access-recovery-groups">
                  <summary>{t("externalAccess.feishuRecoveryScopeDetails")}</summary>
                  <ul>{groupIds.map(id => {
                    const name = scopeGroupName(item.scope!, id);
                    return <li key={id}><span dir="auto">{name ?? id}</span>{name && name !== id && <small dir="ltr">{id}</small>}</li>;
                  })}</ul>
                </details>}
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
