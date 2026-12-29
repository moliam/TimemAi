import { useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { LoaderCircle, MessageSquareText, RefreshCw, X } from "lucide-react";
import { useT, type StringKey, type TParams } from "./i18n";
import { copyTextToClipboard, useTimedClipboardCopy } from "./clipboard_copy";
import { generalConnection, canSubmit, draftFrom, feishuState, runningSplit, isAppIdShape, notReadyMessageKey, probeFeishuAppId, probeMessageKey, projectedBindings, resolveAppId, toggleProfile, bindingScope, savedScopes, scopeChanges, draftHasGroup, groupSelected, groupSaveMessageKey, listFeishuGroups, groupListMessageKey, type ExternalAccessError, type ExternalAccessProfile, type ExternalAccessProjection, type ExternalAccessSettings, type ExternalAccessBinding, type FeishuProbeResult, type FeishuScope, type FeishuGroup, type ScopeDrafts } from "./external_access";
import "./external_access_panel.css";
export type { ExternalAccessProfile, ExternalAccessProjection, ExternalAccessSettings } from "./external_access";

const TIMEOUT_MS = 15000;

async function requestProjection(sessionId: string, init: RequestInit): Promise<{ status: number; body: ExternalAccessProjection | ExternalAccessError }> {
  const response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}`, {
    ...init, cache: "no-store", mode: "same-origin", redirect: "error",
    headers: { "Content-Type": "application/json", ...init.headers },
  });
  return { status: response.status, body: (await response.json()) as ExternalAccessProjection | ExternalAccessError };
}

type Tab = "general" | "feishu";

export type DiscoveredBots = { name: string; app_id: string; ready: boolean }[];
type Props = {
  sessionId: string; sessionName: string; onClose: () => void;
  onAskAgent?: (sessionId: string, bots: DiscoveredBots) => void;
  /** Opens the connection confirmation for one saved binding; nothing starts until confirmed there. */
  onConnect?: (sessionId: string, profile: string) => void;
};

export function ExternalAccessPanel(props: Props) {
  const t = useT();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const [projection, setProjection] = useState<ExternalAccessProjection>();
  const [loadError, setLoadError] = useState<StringKey>();
  const [draft, setDraft] = useState<ExternalAccessSettings>();
  const [tab, setTab] = useState<Tab>("general");
  const [busy, setBusy] = useState<"load" | "save">();
  const [notice, setNotice] = useState<StringKey>();
  const [noticeParam, setNoticeParam] = useState<TParams>();
  const [error, setError] = useState<StringKey>();
  const [confirmClose, setConfirmClose] = useState(false);
  // Per-binding scope drafts (UI-transient). Re-based on the Host projection
  // whenever it is applied: a binding whose saved scope now equals the draft
  // drops out of the draft; anything the user still changes stays.
  const [scopeDrafts, setScopeDrafts] = useState<ScopeDrafts>({});
  const scopesSupported = projection?.feishu_scopes_supported === true;
  const alive = useRef(true);
  useEffect(() => () => { alive.current = false; }, []);
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);

  const apply = (next: ExternalAccessProjection, keepError = false) => {
    if (!alive.current) return;
    setProjection(next);
    setDraft(draftFrom(next));
    setScopeDrafts(current => {
      const merged: ScopeDrafts = {};
      const saved = new Map(projectedBindings(next).map(binding => [binding.profile, bindingScope(binding)]));
      for (const [profile, entry] of Object.entries(current)) {
        if (!saved.has(profile)) continue; // binding gone: its draft is moot
        if (sameScopeEntry(entry.scope, saved.get(profile))) continue; // saved as asked: nothing to send
        merged[profile] = entry;
      }
      return merged;
    });
    setLoadError(undefined);
    if (!keepError) setError(undefined);
  };
  const sameScopeEntry = (a: FeishuScope, b: FeishuScope | undefined) => !!b && ((a.mode === "private_only" && b.mode === "private_only") || (a.mode === "private_and_group" && b.mode === "private_and_group" && a.chat_id === b.chat_id));
  const load = async (keepError = false) => {
    setBusy("load");
    setNotice(undefined);
    if (!keepError) setError(undefined);
    try {
      const { status, body } = await requestProjection(props.sessionId, { method: "GET" });
      if (status === 200 && "api_available" in body) apply(body, keepError);
      else if (alive.current) { setLoadError("externalAccess.loadFailed"); setProjection(undefined); setDraft(undefined); }
    } catch {
      if (alive.current) { setLoadError("externalAccess.loadFailed"); setProjection(undefined); setDraft(undefined); }
    } finally {
      if (alive.current) setBusy(undefined);
    }
  };
  useEffect(() => { void load(); }, [props.sessionId]); // eslint-disable-line react-hooks/exhaustive-deps

  // Saving only saves: a binding that is not running is connected with the
  // row's Connect action, which opens the confirmation list. An unchanged
  // draft has nothing to submit.
  // Only bindings the settings draft still retains take part: an unticked
  // binding cannot carry a scope edit, and its stale draft blocks nothing.
  const scopeDelta = projection && draft ? scopeChanges(scopeDrafts, projection, draft.feishu_profiles) : { changes: [], blocked: false };
  const edited = draft && projection ? canSubmit(draft, projection).edited || scopeDelta.changes.length > 0 : false;
  // A group broadening without the audience confirmation blocks Save; the
  // draft stays, the user confirms, nothing is sent in between.
  const canSave = edited && !scopeDelta.blocked;

  const save = async () => {
    if (!draft || !projection || busy || !canSave) return;
    setBusy("save");
    setError(undefined);
    setNotice(undefined);
    // The Host compares `previous` with the saved list; a stale picture is a 409, never a silent overwrite.
    const previous: ExternalAccessSettings = draftFrom(projection);
    const payload: ExternalAccessSettings & { previous: ExternalAccessSettings & { feishu_scopes?: ReturnType<typeof savedScopes> }; feishu_scopes?: typeof scopeDelta.changes; mem_epoch?: number } = { ...draft, previous };
    if (projection.mem_epoch !== undefined) payload.mem_epoch = projection.mem_epoch;
    // Scope commands go only to a Host that advertised them, and only as the
    // delta; `previous.feishu_scopes` is the complete saved list so the Host
    // can refuse a stale picture (409) instead of overwriting silently.
    if (scopesSupported && scopeDelta.changes.length > 0) {
      payload.feishu_scopes = scopeDelta.changes;
      payload.previous = { ...previous, feishu_scopes: savedScopes(projection) };
    }
    try {
      const { status, body } = await requestProjection(props.sessionId, { method: "PUT", body: JSON.stringify(payload) });
      if (!alive.current) return;
      if (status === 200 && "api_available" in body) {
        apply(body);
        // The Host decides whether a reconnect actually happened: a 200 whose
        // projection still reports the gateway not running is "saved, not
        // running", never a reconnect.
        const split = runningSplit(body);
        if (split.saved > 0 && split.running === 0) setNotice("externalAccess.savedNotRunning");
        else if (split.running > 0 && split.running < split.saved) { setNoticeParam({ running: split.running, inactive: split.notRunning }); setNotice("externalAccess.savedPartial"); }
        else setNotice("externalAccess.saved");
      } else if (status === 409) {
        // Another client changed the settings: reload the Host's latest values
        // and keep the conflict notice visible above them.
        setError("externalAccess.conflict");
        await load(/* keepError */ true);
      } else if (status === 422 && "error" in body && groupSaveMessageKey(body.error)) {
        // The Host refused the group (not the draft): name the reason, keep the
        // draft and the authoritative connection untouched.
        setError(groupSaveMessageKey(body.error)!);
      } else {
        setError("externalAccess.saveFailed");
      }
    } catch {
      if (alive.current) setError("externalAccess.saveFailed");
    } finally {
      if (alive.current) setBusy(undefined);
    }
  };

  const close = () => { if (edited) setConfirmClose(true); else props.onClose(); };

  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<FeishuProbeResult>();
  const probe = async (appId: string) => {
    if (!isAppIdShape(appId) || probing) return;
    setProbing(true);
    setProbeResult(undefined);
    try {
      const result = await probeFeishuAppId(props.sessionId, appId);
      if (!alive.current) return;
      setProbeResult(result);
      if (result.status === "ready") {
        // Re-read the Host projection first so the bot's row reflects reality, then select it.
        await load();
        if (!alive.current) return;
        // load() re-applied the projection (which may not list the bot yet); select on top of it.
        setDraft(current => current ? { ...current, feishu_profiles: toggleProfile(current.feishu_profiles, result.profile.name, true) } : current);
        setProbeResult(result);
      }
    } catch {
      if (alive.current) setProbeResult({ status: "failed", reason: "network", hint: "cli" });
    } finally {
      if (alive.current) setProbing(false);
    }
  };

  return createPortal(<dialog ref={dialog} className="external-access" aria-labelledby={titleId}
    onCancel={event => { event.preventDefault(); close(); }}
    onClick={event => { if (event.target === dialog.current) close(); }}>
    <header className="external-access-heading">
      <h2 id={titleId}>{t("externalAccess.title")}</h2>
      <button type="button" className="icon-button" aria-label={t("externalAccess.refresh")} title={t("externalAccess.refresh")} disabled={busy !== undefined} onClick={() => { void load(); }}>
        <RefreshCw size={16} aria-hidden="true" />
      </button>
      <button type="button" className="icon-button" aria-label={t("common.close")} title={t("common.close")} onClick={close}>
        <X size={18} aria-hidden="true" />
      </button>
    </header>
    {loadError && <p className="external-access-error" role="alert">{t(loadError)}</p>}
    {!window.isSecureContext && <p className="external-access-notice" role="note">{t("externalAccess.connectionInsecureContext")}</p>}
    {error && <p className="external-access-error" role="alert">{t(error)}</p>}
    {notice && <p className="external-access-notice" role="status">{t(notice, noticeParam)}</p>}
    {projection && draft && <>
      <div className="external-access-tabs" role="tablist">
        {(["general", "feishu"] as const).map(value => <button key={value} type="button" role="tab" id={`${titleId}-${value}`}
          aria-selected={tab === value} aria-controls={`${titleId}-panel`} disabled={busy !== undefined} onClick={() => setTab(value)}>
          {t(value === "general" ? "externalAccess.generalTab" : "externalAccess.feishuTab")}
        </button>)}
      </div>
      <div className="external-access-panel" role="tabpanel" id={`${titleId}-panel`} aria-labelledby={`${titleId}-${tab}`}>
        {tab === "general" ? <GeneralTab projection={projection} draft={draft} busy={busy !== undefined} setDraft={setDraft} /> : <FeishuTab projection={projection} draft={draft} busy={busy !== undefined} setDraft={setDraft} sessionId={props.sessionId} onAskAgent={props.onAskAgent}
          scopeDrafts={scopeDrafts} setScopeDrafts={setScopeDrafts}
          probing={probing} probeResult={probeResult} onProbe={probe} onConnect={props.onConnect ?? (() => {})} />}
      </div>
    </>}
    {!projection && !loadError && <p className="external-access-loading" role="status">{busy === "load" ? t("externalAccess.loading") : ""}</p>}
    <footer className="external-access-actions">
      <button type="button" className="secondary" onClick={close}>{t("common.close")}</button>
      <button type="button" className="primary" disabled={!canSave || busy !== undefined} onClick={() => { void save(); }}>
        {busy === "save" && <LoaderCircle className="spin" size={14} aria-hidden="true" />}
        {busy === "save" ? t("externalAccess.saving") : t("externalAccess.save")}
      </button>
    </footer>
    {confirmClose && <div className="external-access-confirm" role="alertdialog" aria-modal="true" aria-labelledby={`${titleId}-confirm`}>
      <p id={`${titleId}-confirm`}><strong>{t("externalAccess.closeUnsavedTitle")}</strong>{t("externalAccess.closeUnsavedBody")}</p>
      <div>
        <button type="button" className="secondary" autoFocus onClick={() => setConfirmClose(false)}>{t("externalAccess.keepEditing")}</button>
        <button type="button" className="primary" onClick={props.onClose}>{t("externalAccess.closeDiscard")}</button>
      </div>
    </div>}
  </dialog>, document.body);
}

function GeneralTab({ projection, draft, busy, setDraft }: { projection: ExternalAccessProjection; draft: ExternalAccessSettings; busy: boolean; setDraft: (next: ExternalAccessSettings) => void }) {
  const t = useT();
  // api_available is the Host flag: it only decides what "inherit" resolves to.
  // An explicit choice works regardless of the flag.
  const connection = generalConnection(projection, window.location.origin);
  const inheritLabel = t("externalAccess.generalInherit", { state: t(projection.api_available ? "externalAccess.generalOn" : "externalAccess.generalOff") });
  return <fieldset className="external-access-fieldset" disabled={busy}>
    <legend>{t("externalAccess.fieldGeneral")}</legend>
    <p className="external-access-hint">{t("externalAccess.generalHint") + " " + t("externalAccess.generalBindHint")}</p>
    {([
      ["inherit", null], ["on", true], ["off", false],
    ] as const).map(([value, enabled]) => <label key={value} className="external-access-option">
      <input type="radio" name="external-access-general" value={value} checked={draft.general_enabled === enabled}
        disabled={busy}
        onChange={() => setDraft({ ...draft, general_enabled: enabled })} />
      <span>{value === "inherit" ? inheritLabel : t(enabled ? "externalAccess.generalOn" : "externalAccess.generalOff")}</span>
    </label>)}
    {connection && <GeneralConnection details={connection} />}
  </fieldset>;
}

function GeneralConnection({ details }: { details: NonNullable<ReturnType<typeof generalConnection>> }) {
  const t = useT();
  const title = useId();
  const auth = t(details.auth_mode === "loopback" ? "externalAccess.connectionLocal" : "externalAccess.connectionRemote");
  const loopbackPage = /^(localhost|127(?:\.\d{1,3}){3}|\[::1\])$/.test(window.location.hostname);
  const remote = details.auth_mode === "webui_token";
  const [exportStatus, setExportStatus] = useState<"idle" | "pending" | "done" | "unavailable" | "no-remote" | "failed">("idle");
  const remoteHint = remote && loopbackPage ? t("externalAccess.connectionRemoteAddress") : "";
  const prompt = JSON.stringify({ text: t("externalAccess.connectionQuestion") });
  const exampleFor = (requests: string, token?: string) => {
    const authorization = token ? `\nAuthorization: Bearer ${token}` : "";
    return `POST ${requests}${authorization}\nContent-Type: application/json\n\n${prompt}\n\nGET ${requests}/<request_id>?wait_ms=30000${details.scoped ? "&after_reply_seq=0" : ""}${authorization}`;
  };
  const example = exampleFor(details.requests, remote ? "<WEBUI_TOKEN>" : undefined);
  const tips = t(details.scoped ? "externalAccess.connectionScoped" : "externalAccess.connectionLegacy");
  const baseLabel = t("externalAccess.connectionBase");
  const scope = t("externalAccess.connectionScope");
  const packageFor = (base: string, requests: string, token?: string) => [`${baseLabel}: ${base}`, `Agent ID: ${details.agent_id}`, scope, auth, exampleFor(requests, token), tips].join("\n\n");
  const copy = useTimedClipboardCopy(packageFor(details.base, details.requests), {
    idle: t("externalAccess.connectionCopy"), copied: t("externalAccess.connectionCopied"), failed: t("externalAccess.connectionCopyFailed"),
  });
  // The Host's `advertised_origin` is an authoritative fact: null or a loopback
  // origin means this Host publishes no remote address. That is reported as
  // such and never disguised as a clipboard failure, and the clipboard is not
  // touched at all in that case.
  async function copyRemote() {
    setExportStatus("pending");
    let token: string;
    let base: string;
    try {
      const response = await fetch(`/api/external-access/${encodeURIComponent(details.agent_id)}`, { method: "POST", mode: "same-origin", redirect: "error", cache: "no-store", signal: AbortSignal.timeout(10000) });
      if (!response.ok) { setExportStatus("unavailable"); return; }
      const data = await response.json() as { token?: string; advertised_origin?: string | null };
      if (!data.token || !/^[A-Za-z0-9_-]+$/.test(data.token)) { setExportStatus("unavailable"); return; }
      token = data.token;
      const advertised = loopbackPage ? data.advertised_origin : window.location.origin;
      let origin: URL | null = null;
      try { origin = advertised ? new URL(advertised) : null; } catch { origin = null; }
      if (!origin || !/^https?:$/.test(origin.protocol) || /^(localhost|127(?:\.\d{1,3}){3}|\[::1\])$/.test(origin.hostname)) {
        setExportStatus("no-remote");
        return;
      }
      base = new URL("/api/agent/v1", origin).href;
    } catch { setExportStatus("unavailable"); return; }
    try {
      await copyTextToClipboard(packageFor(base, `${base}/sessions/${encodeURIComponent(details.agent_id)}/requests`, token));
      setExportStatus("done");
    } catch { setExportStatus("failed"); }
  }
  return <section className="external-access-connection" aria-labelledby={title}>
    <h3 id={title}>{t("externalAccess.connectionTitle")}</h3>
    <p>{baseLabel}: <code>{details.base}</code></p>
    <p>Agent ID: <code>{details.agent_id}</code></p>
    <p>{scope} {auth} {remoteHint}</p>
    <pre>{example}</pre>
    <p>{tips}</p>
    {remote ? <><button type="button" className="secondary" disabled={exportStatus === "pending"} onClick={copyRemote}>{t("externalAccess.connectionCopyCredential")}</button>
      {exportStatus === "done" && <p role="status">{t("externalAccess.connectionCopied")}</p>}
      {exportStatus === "unavailable" && <p role="alert">{t("externalAccess.connectionExportUnavailable")}</p>}
      {exportStatus === "no-remote" && <p role="alert">{t("externalAccess.connectionExportNoRemote")}</p>}
      {exportStatus === "failed" && <p role="alert">{t("externalAccess.connectionExportFailed")}</p>}</>
      : <button type="button" className="secondary" onClick={copy.copy}>{copy.copyLabel}</button>}
  </section>;
}

function bindingErrorKey(error: string | null | undefined): StringKey | null {
  if (!error) return null;
  if (error === "feishu_gateway_exited") return "externalAccess.feishuExited";
  if (error === "feishu_consumer_conflict" || error === "feishu_app_in_use" || error === "feishu_duplicate_binding") return "externalAccess.feishuListenerConflict";
  if (error === "feishu_gateway_limit") return "externalAccess.feishuGatewayLimit";
  if (error === "feishu_cli_incompatible") return "externalAccess.feishuListenerUnknown";
  return "externalAccess.feishuError";
}

function FeishuTab({ projection, draft, busy, setDraft, sessionId, onAskAgent, probing, probeResult, onProbe, onConnect, scopeDrafts, setScopeDrafts }: {
  projection: ExternalAccessProjection; draft: ExternalAccessSettings; busy: boolean; setDraft: (next: ExternalAccessSettings) => void;
  sessionId: string; onAskAgent?: (sessionId: string, bots: DiscoveredBots) => void;
  probing: boolean; probeResult: FeishuProbeResult | undefined; onProbe: (appId: string) => void;
  onConnect: (sessionId: string, profile: string) => void;
  scopeDrafts: ScopeDrafts; setScopeDrafts: (next: ScopeDrafts | ((current: ScopeDrafts) => ScopeDrafts)) => void;
}) {
  const t = useT();
  const appIdInput = useId();
  const listId = useId();
  const bindings = projectedBindings(projection);
  const state = feishuState(projection);
  const [appId, setAppId] = useState("");
  const resolution = resolveAppId(appId, projection.profiles);
  const candidates = probeResult?.status === "ambiguous" ? projection.profiles.filter(p => p.app_id === appId.trim()).map(p => p.name)
    : resolution?.kind === "ambiguous" ? resolution.names : resolution?.kind === "profile" ? [resolution.name] : [];
  const disabled = busy || probing;
  const saved = new Set(draft.feishu_profiles);
  const selectedProfile = bindings[0]?.profile;
  const scopesSupported = projection.feishu_scopes_supported === true;
  const toggle = (profile: string, on: boolean) => setDraft({ ...draft, feishu_profiles: toggleProfile(draft.feishu_profiles, profile, on) });

  return <fieldset className="external-access-fieldset" disabled={busy} aria-busy={probing}>
    <legend>{t("externalAccess.fieldFeishu")}</legend>
    <p className="external-access-hint">{t("externalAccess.feishuMultiHint")}</p>
    {state === "listening" && <p className="external-access-status" role="status"><span className="external-access-dot listening" aria-hidden="true" />{t("externalAccess.feishuRunning")}</p>}
    {state === "saved" && <p className="external-access-status" role="status"><span className="external-access-dot saved" aria-hidden="true" />{t("externalAccess.feishuSavedNotRunning")}</p>}

    {/* Saved bindings: every one with its own status, removable individually. */}
    {bindings.some(binding => saved.has(binding.profile) && !binding.running) && <p className="external-access-hint">{t("externalAccess.feishuConnectHint")}</p>}
    {bindings.length > 0 && <ul className="external-access-bindings" id={listId} aria-label={t("externalAccess.feishuBindingsLabel")}>
      {bindings.map(binding => {
        const inDraft = saved.has(binding.profile);
        const errorKey = bindingErrorKey(binding.error);
        const profile = projection.profiles.find(p => p.name === binding.profile);
        return <li key={binding.profile} className={`external-access-binding${inDraft ? "" : " removed"}`}>
          <label className="external-access-option">
            <input type="checkbox" name="external-access-feishu" value={binding.profile} checked={inDraft} disabled={disabled}
              aria-describedby={errorKey ? `${listId}-${binding.profile}-status` : undefined}
              onChange={event => toggle(binding.profile, event.target.checked)} />
            <span>
              <span className="external-access-profile-name">{binding.profile}</span>
              {binding.app_id && <small>{t("externalAccess.feishuAppId", { id: binding.app_id })}</small>}
              <ScopeLabel binding={binding} draft={inDraft ? scopeDrafts[binding.profile] : undefined} />
            </span>
          </label>
          {inDraft && scopesSupported && <ScopeControl binding={binding} draft={scopeDrafts[binding.profile]} sessionId={sessionId} disabled={disabled}
            onChange={entry => setScopeDrafts(current => { const next = { ...current }; if (entry) next[binding.profile] = entry; else delete next[binding.profile]; return next; })} />}
          <span className="external-access-binding-state" id={`${listId}-${binding.profile}-status`} role="status">
            {!inDraft ? <span className="muted">{t("externalAccess.feishuBindingRemoved")}</span>
              : binding.running ? <><span className="external-access-dot listening" aria-hidden="true" />{t("externalAccess.feishuBindingRunning")}</>
              : errorKey ? <span className="external-access-warning">{t(errorKey, errorKey === "externalAccess.feishuError" ? { error: binding.error ?? "" } : undefined)}</span>
              : profile && !profile.ready ? <span className="external-access-warning">{t(notReadyMessageKey(profile))}</span>
              : <><span className="external-access-dot saved" aria-hidden="true" />{t("externalAccess.feishuBindingSaved")}</>}
            {inDraft && !binding.running && profile?.ready !== false
              && <button type="button" className="secondary external-access-connect" disabled={disabled || !inDraft}
                aria-label={t("externalAccess.feishuConnect") + " " + binding.profile}
                onClick={() => onConnect(sessionId, binding.profile)}>{t("externalAccess.feishuConnect")}</button>}
          </span>
        </li>;
      })}
    </ul>}

    {/* 1. What this machine already has: check any number of ready profiles. */}
    <p className="external-access-hint">
      {projection.profiles.length === 0 ? t("externalAccess.feishuNoProfiles")
        : t(projection.profiles.length === 1 ? "externalAccess.feishuDiscoveredOne" : "externalAccess.feishuDiscovered", { count: projection.profiles.length })}
    </p>
    {projection.profiles.map(profile => <label key={profile.name} className={`external-access-option${candidates.includes(profile.name) ? " candidate" : ""}`}>
      <input type="checkbox" name="external-access-feishu" value={profile.name} checked={saved.has(profile.name)} disabled={disabled || !profile.ready}
        onChange={event => { toggle(profile.name, event.target.checked); setAppId(profile.app_id); }} />
      <span>
        <span className="external-access-profile-name">{profile.name}</span>
        <small>{t("externalAccess.feishuAppId", { id: profile.app_id })}</small>
        <small className={profile.ready ? "external-access-ready" : "external-access-not-ready"}>
          {profile.ready ? t("externalAccess.feishuReadyAnonymous") : t(notReadyMessageKey(profile))}
        </small>
      </span>
    </label>)}
    {draft.feishu_profiles.length === 0 && <p className="external-access-hint">{t("externalAccess.feishuOffHint")}</p>}

    {/* 2. Connect a new bot by App ID: the Host checks the local Lark CLI before anything is saved. */}
    <div className="external-access-appid">
      <label htmlFor={appIdInput}>{t("externalAccess.feishuConnectNew")}</label>
      <p className="external-access-hint">{t("externalAccess.feishuConnectNewHint")}</p>
      <div className="external-access-appid-row">
        <input id={appIdInput} type="text" value={appId} spellCheck={false} autoComplete="off" placeholder="cli_" disabled={disabled}
          aria-describedby={probeResult ? `${appIdInput}-result` : undefined}
          onChange={event => {
            const next = event.target.value;
            setAppId(next);
            // A typed App ID that names exactly one ready local profile selects it at once;
            // ambiguous, unknown or unready input leaves the draft untouched.
            const match = resolveAppId(next, projection.profiles);
            if (match?.kind === "profile" && projection.profiles.find(profile => profile.name === match.name)?.ready) {
              toggle(match.name, true);
            }
          }} />
        <button type="button" className="external-access-probe" disabled={disabled || !isAppIdShape(appId)} onClick={() => onProbe(appId)}>
          {probing && <LoaderCircle className="spin" size={14} aria-hidden="true" />}
          {probing ? t("externalAccess.feishuProbing") : t("externalAccess.feishuProbe")}
        </button>
      </div>
      {probeResult && <p id={`${appIdInput}-result`} className={probeResult.status === "ready" ? "external-access-ready" : "external-access-warning"} role="status">
        {t(probeMessageKey(probeResult), probeResult.status === "ready" ? { name: probeResult.profile.name } : undefined)}
      </p>}
      {!probeResult && appId && !isAppIdShape(appId) && <p className="external-access-warning" role="status">{t("externalAccess.feishuProbeInvalid")}</p>}
    </div>

    {/* 3. Not sure? The Agent explains and asks, one step at a time; the user still confirms here. */}
    {onAskAgent && <div className="external-access-ask">
      <p className="external-access-hint">{t("externalAccess.feishuAskAgentHint")}</p>
      <button type="button" className="external-access-ask-button" disabled={disabled} onClick={() => onAskAgent(sessionId, projection.profiles.map(({ name, app_id, ready }) => ({ name, app_id, ready })))}>
        <MessageSquareText size={15} aria-hidden="true" />{t("externalAccess.feishuAskAgent")}
      </button>
    </div>}
    {selectedProfile && <p className="external-access-hint">{t("externalAccess.feishuProfileHint")}</p>}
  </fieldset>;
}

/** The saved scope of a binding as a quiet label; while a draft differs it
 * shows what Save would store, marked as pending. Older Host: private only. */
function ScopeLabel({ binding, draft }: { binding: ExternalAccessBinding; draft?: { scope: FeishuScope; confirmed: boolean } }) {
  const t = useT();
  const show = draft?.scope ?? bindingScope(binding);
  const text = show.mode === "private_and_group"
    ? (show.group_name ? t("externalAccess.feishuScopeGroupTag", { name: show.group_name }) : t("externalAccess.feishuScopeGroupUnknownTag"))
    : t("externalAccess.feishuScopePrivate");
  return <small className="external-access-scope-label">{text}{draft ? " · " + t("externalAccess.feishuScopePending") : ""}</small>;
}

/** Per-binding scope control. The draft is UI-transient; the group comes from
 * the Host's on-demand list by stable ID, the audience confirmation is a
 * required checkbox, and nothing is saved here. */
function ScopeControl({ binding, draft, sessionId, disabled, onChange }: {
  binding: ExternalAccessBinding; draft?: { scope: FeishuScope; confirmed: boolean }; sessionId: string; disabled: boolean;
  onChange: (entry: { scope: FeishuScope; confirmed: boolean } | undefined) => void;
}) {
  const t = useT();
  const groupId = useId();
  const saved = bindingScope(binding);
  const current = draft?.scope ?? saved;
  const setScope = (scope: FeishuScope) => {
    // Back to exactly the saved scope: drop the draft entirely.
    const same = (scope.mode === "private_only" && saved.mode === "private_only") || (scope.mode === "private_and_group" && saved.mode === "private_and_group" && scope.chat_id === saved.chat_id);
    onChange(same ? undefined : { scope, confirmed: !!(draft?.confirmed && scope.mode === "private_and_group" && draft.scope.mode === "private_and_group" && draft.scope.chat_id === scope.chat_id) });
  };
  return <div className="external-access-scope" data-testid="feishu-scope">
    <span className="external-access-scope-label" id={`${groupId}-label`}>{t("externalAccess.feishuScopeLabel")}</span>
    <div role="radiogroup" aria-labelledby={`${groupId}-label`} className="external-access-scope-radios">
      <label className="external-access-option"><input type="radio" name={`${groupId}-mode`} checked={current.mode === "private_only"} disabled={disabled} onChange={() => setScope({ mode: "private_only" })} /><span>{t("externalAccess.feishuScopePrivate")}</span></label>
      <label className="external-access-option"><input type="radio" name={`${groupId}-mode`} checked={current.mode === "private_and_group"} disabled={disabled} onChange={() => setScope(current.mode === "private_and_group" ? current : saved.mode === "private_and_group" ? saved : { mode: "private_and_group", chat_id: "" })} /><span>{t("externalAccess.feishuScopePrivateGroup")}</span></label>
    </div>
    {current.mode === "private_and_group" && <>
      <p className="external-access-hint">{t("externalAccess.feishuScopeHint")}</p>
      <GroupPicker sessionId={sessionId} profile={binding.profile} selected={current.chat_id || null} selectedName={current.group_name ?? null} disabled={disabled}
        onPick={group => onChange({ scope: { mode: "private_and_group", chat_id: group.chat_id, group_name: group.name }, confirmed: false })} />
      <GroupRisk confirmed={draft?.confirmed ?? false} disabled={disabled} selectable={groupSelected(current)} onConfirm={confirmed => onChange({ scope: current.chat_id ? current : { mode: "private_and_group", chat_id: "" }, confirmed: groupSelected(current) ? confirmed : false })} />
      <p className="external-access-hint">{t("externalAccess.feishuGroupSavedHint")}</p>
    </>}
  </div>;
}

/** The explicit audience confirmation; Save stays disabled until it is ticked
 * for a group that is not yet saved as confirmed. */
function GroupRisk({ confirmed, disabled, selectable, onConfirm }: { confirmed: boolean; disabled: boolean; selectable: boolean; onConfirm: (confirmed: boolean) => void }) {
  const t = useT();
  // Consent is tied to an actual selected group: without one the box cannot
  // be ticked, so a blank chat_id can never leave the browser confirmed.
  const canTick = !disabled && selectable;
  return <div className="external-access-group-risk" data-testid="feishu-group-risk">
    <p className="external-access-group-risk-title">{t("externalAccess.feishuGroupRiskTitle")}</p>
    <p>{t("externalAccess.feishuGroupRisk")}</p>
    <label className="external-access-option">
      <input type="checkbox" checked={confirmed} disabled={!canTick} onChange={event => onConfirm(event.target.checked)} />
      <span>{t("externalAccess.feishuGroupRiskConfirm")}</span>
    </label>
    {!confirmed && <p className="external-access-hint">{t(selectable ? "externalAccess.feishuGroupRiskPending" : "externalAccess.feishuGroupRiskNoGroup")}</p>}
  </div>;
}

/** On-demand group list: one page per request, "Load more" only while the
 * Host offers a next page (bounded), select one group by its stable ID. */
function GroupPicker({ sessionId, profile, selected, selectedName, disabled, onPick }: {
  sessionId: string; profile: string; selected: string | null; selectedName: string | null; disabled: boolean; onPick: (group: FeishuGroup) => void;
}) {
  const t = useT();
  const listId = useId();
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [pages, setPages] = useState<FeishuGroup[][]>([]);
  const [next, setNext] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ key: ReturnType<typeof groupListMessageKey>; cursor: string | null } | null>(null);
  // A response that lands after the picker closed, or for a profile other
  // than the one now shown, is dropped: it describes neither this list nor
  // this binding. The cursor is also what identifies the request, so a late
  // answer for a cursor the user already left is ignored too.
  const request = useRef(0);
  const currentProfile = useRef(profile);
  useEffect(() => {
    if (currentProfile.current !== profile) { currentProfile.current = profile; request.current += 1; setPages([]); setNext(null); setFailure(null); setOpen(false); }
  }, [profile]);
  useEffect(() => () => { request.current += 1; }, []);
  const MAX_PAGES = 3;
  const groups = pages.flat();
  // One request per cursor, in order: the first page, then the cursor the
  // Host handed back. A failure records the cursor it was for and counts as
  // no page; Retry asks for exactly that cursor again, so a failed page 2
  // never re-fetches page 1 (which would duplicate rows and spend the cap).
  const load = async (cursor: string | null = next) => {
    if (loading) return;
    const ticket = ++request.current;
    setLoading(true); setFailure(null);
    const result = await listFeishuGroups(sessionId, profile, cursor ?? undefined);
    if (ticket !== request.current) return; // superseded or closed
    setLoading(false);
    if (result.status === "ok") { setPages(current => [...current, result.page.groups]); setNext(result.page.next_page_token ?? null); }
    else setFailure({ key: groupListMessageKey(result.code), cursor });
  };
  return <div className="external-access-group-picker" data-testid="feishu-group-picker">
    <div className="external-access-group-picker-row">
      <button type="button" className="secondary" disabled={disabled || loading} aria-expanded={open} aria-controls={listId} onClick={() => { setOpen(true); if (pages.length === 0) void load(); }}>
        {t(selected ? "externalAccess.feishuChangeGroup" : "externalAccess.feishuPickGroup")}
      </button>
      {selected && <span className="external-access-group-selected" data-testid="feishu-group-selected">{selectedName ?? selected}<small>{selected}</small></span>}
    </div>
    {open && <div id={listId} className="external-access-group-list">
      <p className="external-access-hint">{t("externalAccess.feishuPickGroupHint")}</p>
      {loading && <p className="external-access-hint" role="status">{t("externalAccess.feishuGroupLoading")}</p>}
      {failure && <p className="external-access-warning" role="alert">{t("externalAccess.feishuGroupListError", { reason: t(failure.key) })}</p>}
      {!loading && !failure && groups.length === 0 && <p className="external-access-hint">{t("externalAccess.feishuGroupListEmpty")}</p>}
      {groups.length > 0 && <ul role="radiogroup" aria-label={t("externalAccess.feishuPickGroup")} className="external-access-group-items">
        {groups.map(group => { const id = `${listId}-${group.chat_id}`; return <li key={group.chat_id}><label className="external-access-option">
          <input type="radio" name={`${listId}-group`} value={group.chat_id} checked={selected === group.chat_id} disabled={disabled} onChange={() => { onPick(group); }} />
          <span><span className="external-access-profile-name">{group.name}</span><small>{group.chat_id}</small></span>
        </label></li>; })}
      </ul>}
      {next && !failure && pages.length < MAX_PAGES && <button type="button" className="secondary" disabled={disabled || loading} onClick={() => void load(next)}>{t("externalAccess.feishuGroupLoadMore")}</button>}
      {next && pages.length >= MAX_PAGES && <p className="external-access-hint">{t("externalAccess.feishuGroupListEnd")}</p>}
      {!next && groups.length > 0 && <p className="external-access-hint">{t("externalAccess.feishuGroupListEnd")}</p>}
      {failure && <button type="button" className="secondary" disabled={disabled || loading} onClick={() => void load(failure.cursor)}>{t("common.retry")}</button>}
      <button type="button" className="secondary" disabled={disabled} onClick={() => { request.current += 1; setLoading(false); setOpen(false); }}>{t("common.close")}</button>
    </div>}
  </div>;
}
