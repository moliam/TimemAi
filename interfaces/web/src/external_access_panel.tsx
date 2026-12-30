import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ChevronRight, LoaderCircle, MessageSquareText, RefreshCw, X } from "lucide-react";
import { useT, type StringKey, type TParams } from "./i18n";
import { copyTextToClipboard, useTimedClipboardCopy } from "./clipboard_copy";
import { generalConnection, canSubmit, draftFrom, feishuState, runningSplit, isAppIdShape, notReadyMessageKey, probeFeishuAppId, probeMessageKey, projectedBindings, resolveAppId, toggleProfile, bindingScope, FEISHU_GROUP_LIMIT, savedScopes, sameScope, addsScopeIds, scopeChanges, scopeFromSelection, scopeIds, scopeGroupName, groupSaveMessageKey, type ExternalAccessError, type ExternalAccessProfile, type ExternalAccessProjection, type ExternalAccessSettings, type ExternalAccessBinding, type FeishuProbeResult, type FeishuScope, type ScopeDrafts } from "./external_access";
import { FeishuGroupsView } from "./feishu_groups_view";
import "./external_access_panel.css";
export type { ExternalAccessProfile, ExternalAccessProjection, ExternalAccessSettings } from "./external_access";

async function requestProjection(sessionId: string, init: RequestInit): Promise<{ status: number; body: ExternalAccessProjection | ExternalAccessError }> {
  const response = await fetch(`/api/external-access/${encodeURIComponent(sessionId)}`, {
    ...init, cache: "no-store", mode: "same-origin", redirect: "error",
    headers: { "Content-Type": "application/json", ...init.headers },
  });
  const body = await response.json().catch(() => null);
  return { status: response.status, body: body && typeof body === "object" ? body : { error: "" } };
}

type Tab = "general" | "feishu";
type GroupEdit = { profile: string; groups: Map<string, string>; confirmed: boolean };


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
  const [groupEdit, setGroupEdit] = useState<GroupEdit>();
  const [discardGroups, setDiscardGroups] = useState(false);
  const groupsHeading = useRef<HTMLHeadingElement>(null);
  const groupTrigger = useRef<HTMLButtonElement | null>(null);
  const discardKeep = useRef<HTMLButtonElement>(null);
  const groupBinding = groupEdit && projection ? projectedBindings(projection).find(binding => binding.profile === groupEdit.profile) : undefined;
  const savedGroupScope = groupBinding ? bindingScope(groupBinding) : undefined;
  const initialGroupEdit = groupEdit ? scopeDrafts[groupEdit.profile] : undefined;
  const requestedScope = groupEdit ? scopeFromSelection(groupEdit.groups) : undefined;
  const groupDirty = !!requestedScope && (!sameScope(requestedScope, initialGroupEdit?.scope ?? savedGroupScope) || groupEdit?.confirmed !== (initialGroupEdit?.confirmed ?? false));
  const scopesSupported = projection?.feishu_scopes_supported === true || projection?.feishu_multi_group_supported === true;
  const inGroups = !!groupBinding;
  useLayoutEffect(() => {
    if (inGroups) {
      if (discardGroups) discardKeep.current?.focus();
      else groupsHeading.current?.focus();
    } else if (groupTrigger.current) {
      groupTrigger.current.focus();
      groupTrigger.current = null;
    }
  }, [inGroups, discardGroups]);
  const alive = useRef(true);
  useEffect(() => () => { alive.current = false; }, []);
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);

  const apply = (next: ExternalAccessProjection, keepError = false) => {
    if (!alive.current) return;
    const prior = new Map((projection ? projectedBindings(projection) : []).map(binding => [binding.profile, bindingScope(binding)]));
    setProjection(next);
    setDraft(draftFrom(next));
    setScopeDrafts(current => {
      const merged: ScopeDrafts = {};
      const saved = new Map(projectedBindings(next).map(binding => [binding.profile, bindingScope(binding)]));
      for (const [profile, entry] of Object.entries(current)) {
        if (!saved.has(profile)) continue; // binding gone: its draft is moot
        if (sameScope(entry.scope, saved.get(profile))) continue; // saved as asked: nothing to send
        // A conflict can change which IDs this draft is adding. Consent was
        // for the old saved baseline, not for changes made in another client.
        merged[profile] = sameScope(prior.get(profile), saved.get(profile)) ? entry : { ...entry, confirmed: false };
      }
      return merged;
    });
    setLoadError(undefined);
    if (!keepError) setError(undefined);
  };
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
      } else if ("error" in body && groupSaveMessageKey(body.error)) {
        // Domain failures include identity (409), bounds (413/422), busy
        // (429) and discovery unavailability (503). None is a stale write.
        setError(groupSaveMessageKey(body.error)!);
      } else if (status === 409) {
        // Another client changed the settings: reload the Host's latest values
        // and keep the conflict notice visible above them.
        setError("externalAccess.conflict");
        await load(/* keepError */ true);
      } else {
        setError("externalAccess.saveFailed");
      }
    } catch {
      if (alive.current) setError("externalAccess.saveFailed");
    } finally {
      if (alive.current) setBusy(undefined);
    }
  };

  const close = () => { if (busy === "save") return; if (edited || scopeDelta.blocked) setConfirmClose(true); else props.onClose(); };
  const openGroups = (binding: ExternalAccessBinding, trigger: HTMLButtonElement) => {
    groupTrigger.current = trigger;
    const accepted = scopeDrafts[binding.profile];
    const current = accepted?.scope ?? bindingScope(binding);
    setDiscardGroups(false);
    setGroupEdit({ profile: binding.profile, groups: new Map(scopeIds(current).map(id => [id, scopeGroupName(current, id) ?? id])), confirmed: accepted?.confirmed ?? false });
  };
  const leaveGroups = () => { setDiscardGroups(false); setGroupEdit(undefined); };
  const back = () => { if (discardGroups) setDiscardGroups(false); else if (groupDirty) setDiscardGroups(true); else leaveGroups(); };
  const escape = () => { if (inGroups) back(); else if (confirmClose) setConfirmClose(false); else close(); };
  const keepGroups = () => {
    if (!groupEdit || !requestedScope || (addsScopeIds(requestedScope, savedGroupScope) && !groupEdit.confirmed)) return;
    setScopeDrafts(current => {
      const next = { ...current };
      if (sameScope(requestedScope, savedGroupScope)) delete next[groupEdit.profile];
      else next[groupEdit.profile] = { scope: requestedScope, confirmed: groupEdit.confirmed };
      return next;
    });
    leaveGroups();
  };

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

  return createPortal(<dialog ref={dialog} className={`external-access${inGroups ? " external-access-groups" : ""}`} aria-labelledby={inGroups ? `${titleId}-groups` : titleId}
    closedby="none"
    onKeyDown={event => {
      if (event.key !== "Escape" || event.nativeEvent.isComposing || event.defaultPrevented) return;
      // Native close requests are not always cancelable. Keep Escape on the
      // same explicit Back/discard path as the buttons, without closing the modal.
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) escape();
    }}
    onClick={event => { if (event.target === dialog.current && !inGroups) close(); }}>
    <div hidden={inGroups} inert={confirmClose}>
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
    {error && <p className="external-access-error" role="alert">{t(error, { limit: FEISHU_GROUP_LIMIT })}</p>}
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
          scopeDrafts={scopeDrafts} onOpenGroups={openGroups}
          probing={probing} probeResult={probeResult} onProbe={probe} onConnect={props.onConnect ?? (() => {})} />}
      </div>
    </>}
    {!projection && !loadError && <p className="external-access-loading" role="status">{busy === "load" ? t("externalAccess.loading") : ""}</p>}
    {scopeDelta.blocked && <p className="external-access-notice" role="status">{t("externalAccess.feishuScopeReviewDraft")}</p>}
    <footer className="external-access-actions">
      <button type="button" className="secondary" disabled={busy === "save"} onClick={close}>{t("common.close")}</button>
      <button type="button" className="primary" disabled={!canSave || busy !== undefined} onClick={() => { void save(); }}>
        {busy === "save" && <LoaderCircle className="spin" size={14} aria-hidden="true" />}
        {busy === "save" ? t("externalAccess.saving") : t("externalAccess.save")}
      </button>
    </footer>
    </div>
    {groupEdit && groupBinding && requestedScope && <div className="external-access-groups-layout">
      <header className="external-access-groups-heading">
        {!discardGroups && <button type="button" className="icon-button" onClick={back} aria-label={t("externalAccess.feishuGroupsBack")}><ArrowLeft size={18} aria-hidden="true" /></button>}
        <div><h2 id={`${titleId}-groups`} ref={groupsHeading} tabIndex={-1}>{t(discardGroups ? "externalAccess.feishuGroupsDiscardTitle" : "externalAccess.feishuGroupsTitle")}</h2>
          {!discardGroups && <p className="external-access-hint" dir="auto">{groupEdit.profile}</p>}</div>
      </header>
      <div className="external-access-groups-page" hidden={discardGroups}>
        <FeishuGroupsView key={groupEdit.profile} sessionId={props.sessionId} profile={groupEdit.profile}
          multi={projection?.feishu_multi_group_supported === true} groups={groupEdit.groups} confirmed={groupEdit.confirmed}
          addsGroups={addsScopeIds(requestedScope, savedGroupScope)}
          onChange={groups => setGroupEdit(current => current ? { ...current, groups, confirmed: false } : current)}
          onConfirm={confirmed => setGroupEdit(current => current ? { ...current, confirmed } : current)}
          onBack={back} onDone={keepGroups} />
      </div>
      {discardGroups && <>
        <p className="external-access-groups-discard">{t("externalAccess.feishuGroupsDiscardBody")}</p>
        <footer className="external-access-actions">
          <button type="button" className="primary" ref={discardKeep} onClick={() => setDiscardGroups(false)}>{t("externalAccess.keepEditing")}</button>
          <button type="button" className="secondary" onClick={leaveGroups}>{t("externalAccess.closeDiscard")}</button>
        </footer>
      </>}
    </div>}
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

function FeishuTab({ projection, draft, busy, setDraft, sessionId, onAskAgent, probing, probeResult, onProbe, onConnect, scopeDrafts, onOpenGroups }: {
  projection: ExternalAccessProjection; draft: ExternalAccessSettings; busy: boolean; setDraft: (next: ExternalAccessSettings) => void;
  sessionId: string; onAskAgent?: (sessionId: string, bots: DiscoveredBots) => void;
  probing: boolean; probeResult: FeishuProbeResult | undefined; onProbe: (appId: string) => void;
  onConnect: (sessionId: string, profile: string) => void;
  scopeDrafts: ScopeDrafts; onOpenGroups: (binding: ExternalAccessBinding, trigger: HTMLButtonElement) => void;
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
  const scopesSupported = projection.feishu_scopes_supported === true || projection.feishu_multi_group_supported === true;
  const toggle = (profile: string, on: boolean) => setDraft({ ...draft, feishu_profiles: toggleProfile(draft.feishu_profiles, profile, on) });

  return <fieldset className="external-access-fieldset" disabled={busy} aria-busy={probing}>
    <legend className="sr-only">{t("externalAccess.fieldFeishu")}</legend>
    {state === "listening" && <p className="external-access-status" role="status"><span className="external-access-dot listening" aria-hidden="true" />{t("externalAccess.feishuRunning")}</p>}
    {state === "saved" && <p className="external-access-status" role="status"><span className="external-access-dot saved" aria-hidden="true" />{t("externalAccess.feishuSavedNotRunning")}</p>}

    {/* Saved bindings: every one with its own status, removable individually. */}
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
            {inDraft && scopesSupported && <button type="button" className="secondary external-access-group-entry" disabled={disabled}
              onClick={event => onOpenGroups(binding, event.currentTarget)}
              aria-label={`${t("externalAccess.feishuManageGroups")} · ${binding.profile}`}>
              {t("externalAccess.feishuManageGroups")}<ChevronRight size={14} aria-hidden="true" />
            </button>}
          </span>
        </li>;
      })}
    </ul>}

    {/* 1. What this machine already has: check any number of ready profiles. */}
    {projection.profiles.length > 0
      ? <h3 className="external-access-feishu-section">{t("externalAccess.feishuLocalBots", { count: projection.profiles.length })}</h3>
      : <p className="external-access-hint">{t("externalAccess.feishuNoProfiles")}</p>}
    {projection.profiles.map(profile => <label key={profile.name} className={`external-access-option${candidates.includes(profile.name) ? " candidate" : ""}`}>
      <input type="checkbox" name="external-access-feishu" value={profile.name} checked={saved.has(profile.name)} disabled={disabled || !profile.ready}
        onChange={event => { toggle(profile.name, event.target.checked); setAppId(profile.app_id); }} />
      <span>
        <span className="external-access-profile-name">{profile.name}</span>
        <small>{t("externalAccess.feishuAppId", { id: profile.app_id })}</small>
        {!profile.ready && <small className="external-access-not-ready">{t(notReadyMessageKey(profile))}</small>}
      </span>
    </label>)}

    {/* 2. Connect a new bot by App ID: the Host checks the local Lark CLI before anything is saved. */}
    <div className="external-access-appid">
      <label htmlFor={appIdInput}>{t("externalAccess.feishuConnectNew")}</label>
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
    {onAskAgent && <button type="button" className="external-access-ask-button" disabled={disabled} onClick={() => onAskAgent(sessionId, projection.profiles.map(({ name, app_id, ready }) => ({ name, app_id, ready })))}>
        <MessageSquareText size={15} aria-hidden="true" />{t("externalAccess.feishuAskAgent")}
    </button>}
  </fieldset>;
}

/** The saved summary stays authoritative; a requested count is marked as unsaved. */
function ScopeLabel({ binding, draft }: { binding: ExternalAccessBinding; draft?: ScopeDrafts[string] }) {
  const t = useT();
  const label = (scope: FeishuScope) => {
    const count = scopeIds(scope).length;
    return count ? t(count === 1 ? "externalAccess.feishuScopeOneGroup" : "externalAccess.feishuScopeGroupCount", { count }) : t("externalAccess.feishuScopePrivate");
  };
  const saved = bindingScope(binding);
  return <small className="external-access-scope-label" data-testid="feishu-scope-label">
    {label(saved)}{draft && !sameScope(draft.scope, saved) && <span className="external-access-scope-draft">{t("externalAccess.feishuScopeDraft", { scope: label(draft.scope) })}</span>}
  </small>;
}
