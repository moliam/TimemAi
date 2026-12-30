import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ChevronRight, LoaderCircle, MessageSquareText, RefreshCw, X } from "lucide-react";
import { useT, type StringKey, type TParams } from "./i18n";
import { copyTextToClipboard, useTimedClipboardCopy } from "./clipboard_copy";
import { externalAccessWrite, generalConnection, canSubmit, draftFrom, feishuState, runningSplit, isAppIdShape, notReadyMessageKey, probeFeishuAppId, probeMessageKey, projectedBindings, resolveAppId, toggleProfile, bindingScope, FEISHU_GROUP_LIMIT, planAccessSave, rebaseAccessDraft, sameScope, addsScopeIds, scopeFromSelection, scopeIds, scopeGroupName, groupSaveMessageKey, type ExternalAccessError, type ExternalAccessProfile, type ExternalAccessProjection, type ExternalAccessSettings, type ExternalAccessBinding, type FeishuProbeResult, type FeishuScope } from "./external_access";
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

// A transport success alone is not evidence of a saved binding or listener.
function hasProjection(body: ExternalAccessProjection | ExternalAccessError, requireBindings: boolean): body is ExternalAccessProjection {
  if (!("api_available" in body) || typeof body.api_available !== "boolean" || !Array.isArray(body.profiles)
    || !(body.general_enabled === null || typeof body.general_enabled === "boolean")) return false;
  if (!body.feishu_bindings) return !requireBindings && (body.feishu_profile === null || typeof body.feishu_profile === "string")
    && typeof body.feishu_running === "boolean";
  return Array.isArray(body.feishu_bindings) && body.feishu_bindings.every(row => typeof row?.profile === "string" && typeof row.running === "boolean");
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
  const [unknownSave, setUnknownSave] = useState(false);
  const [confirmClose, setConfirmClose] = useState(false);
  const [retryProfiles, setRetryProfiles] = useState<string[]>([]);
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<FeishuProbeResult>();
  const [groupEdit, setGroupEdit] = useState<GroupEdit>();
  const [discardGroups, setDiscardGroups] = useState(false);
  const groupsHeading = useRef<HTMLHeadingElement>(null);
  const groupTrigger = useRef<HTMLButtonElement | null>(null);
  const discardKeep = useRef<HTMLButtonElement>(null);
  const groupBinding = groupEdit && projection ? projectedBindings(projection).find(binding => binding.profile === groupEdit.profile) : undefined;
  const savedGroupScope = groupBinding ? bindingScope(groupBinding) : undefined;
  const requestedScope = groupEdit ? scopeFromSelection(groupEdit.groups) : undefined;
  const groupDirty = !!requestedScope && !sameScope(requestedScope, savedGroupScope);
  const inGroups = !!groupEdit;
  const plan = projection && draft && !loadError && !unknownSave ? planAccessSave(projection, draft, groupEdit && requestedScope
    ? { profile: groupEdit.profile, scope: requestedScope, confirmed: groupEdit.confirmed } : tab) : undefined;
  const hideCleanSave = tab === "feishu" && projection?.feishu_save_and_connect_supported && !plan;
  const edited = !!draft && !!projection && canSubmit(draft, projection).edited;
  const saveLabel = unknownSave ? t("externalAccess.refreshStatus") : busy === "save" ? t("externalAccess.saving")
    : plan?.payload.save_and_connect || (groupEdit && projection?.feishu_save_and_connect_supported)
      ? t("externalAccess.saveAndConnect") : t("externalAccess.save");
  useLayoutEffect(() => {
    if (inGroups) {
      if (discardGroups) discardKeep.current?.focus();
      else groupsHeading.current?.focus();
    } else if (groupTrigger.current && !busy) {
      const trigger = groupTrigger.current;
      const replacement = Array.from(dialog.current?.querySelectorAll<HTMLButtonElement>(".external-access-group-entry") ?? []).find(button => button.getAttribute("aria-label") === trigger.getAttribute("aria-label"));
      (replacement ?? trigger).focus({ preventScroll: true });
      groupTrigger.current = null;
    }
  }, [inGroups, discardGroups, busy]);
  const alive = useRef(true);
  useEffect(() => () => { alive.current = false; }, []);
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);

  const apply = (next: ExternalAccessProjection, keepError = false) => {
    if (!alive.current) return;
    const sameMem = projection && next.mem_epoch === projection.mem_epoch;
    setProjection(next);
    const saved = draftFrom(next);
    if (sameMem && draft) {
      const before = draftFrom(projection);
      const rebased = rebaseAccessDraft(before, draft, saved);
      // A renamed/reassigned profile must be selected again by the user.
      rebased.feishu_profiles = rebased.feishu_profiles.filter(name => saved.feishu_profiles.includes(name)
        || next.profiles.some(p => p.ready && p.name === name && projection.profiles.some(old => old.name === name && old.app_id === p.app_id)));
      setDraft(rebased);
    } else setDraft(saved);
    setRetryProfiles([]);
    if (groupEdit && (keepError || unknownSave)) {
      const binding = projectedBindings(next).find(row => row.profile === groupEdit.profile);
      const appId = (value: ExternalAccessProjection) => value.profiles.find(row => row.name === groupEdit.profile)?.app_id;
      // Never carry audience approval across a stale write, or carry the
      // selection itself across a different bot, removal, or MEM switch.
      if (unknownSave && binding && sameScope(binding.scope, requestedScope)) setGroupEdit(undefined);
      else if (!sameMem || !!binding !== !!groupBinding || binding?.app_id !== groupBinding?.app_id || appId(next) !== appId(projection)) setGroupEdit(undefined);
      else setGroupEdit({ ...groupEdit, confirmed: false });
    }
    setUnknownSave(false);
    setLoadError(undefined);
    if (!keepError) setError(undefined);
  };
  const load = async (keepError = false) => {
    setBusy("load");
    setNotice(undefined);
    if (!keepError) setError(undefined);
    try {
      const { status, body } = await requestProjection(props.sessionId, { method: "GET" });
      if (status !== 200 || !hasProjection(body, !!projection?.feishu_save_and_connect_supported)) throw new Error("Invalid settings response");
      apply(body, keepError);
      return body;
    } catch {
      if (alive.current) {
        setLoadError("externalAccess.loadFailed");
        if (!unknownSave) setGroupEdit(undefined);
      }
    } finally {
      if (alive.current) setBusy(undefined);
    }
  };
  useEffect(() => { void load(); }, [props.sessionId]); // eslint-disable-line react-hooks/exhaustive-deps

  useLayoutEffect(() => {
    if (!inGroups && (error || notice || unknownSave)) dialog.current?.scrollTo(0, 0);
  }, [error, notice, inGroups, unknownSave]);

  const save = async () => {
    if (!plan || busy || probing || discardGroups) return;
    const { payload, targets } = plan;
    setBusy("save");
    setError(undefined);
    setNotice(undefined);
    try {
      const { status, body } = await requestProjection(props.sessionId, { ...externalAccessWrite, method: "PUT", body: JSON.stringify(payload) });
      if (!alive.current) return;
      if (status === 200 && hasProjection(body, !!payload.save_and_connect)) {
        if (payload.save_and_connect && !targets.every(name => body.feishu_bindings?.some(row =>
          row.profile === name && row.app_id === payload.expected_app_ids?.[name]
          && sameScope(row.scope, payload.feishu_scopes?.find(change => change.profile === name)?.scope)))) {
          setUnknownSave(true);
          return;
        }
        apply(body);
        setGroupEdit(undefined);
        setProbeResult(undefined);
        if (payload.save_and_connect) {
          const rows = projectedBindings(body);
          const failed = targets.filter(name => !rows.some(row => row.profile === name && row.running));
          setRetryProfiles(failed);
          setNoticeParam({ bots: (failed.length ? failed : targets).join(", ") });
          setNotice(failed.length ? "externalAccess.savedConnectFailed" : "externalAccess.savedConnected");
        } else {
          const split = runningSplit(body);
          if (targets.length && split.running === 0) setNotice("externalAccess.savedNotRunning");
          else if (targets.length && split.running < split.saved) { setNoticeParam({ running: split.running, inactive: split.notRunning }); setNotice("externalAccess.savedPartial"); }
          else setNotice("externalAccess.saved");
        }
      } else if (status < 400 || !("error" in body) || !body.error) {
        setUnknownSave(true);
      } else if (groupSaveMessageKey(body.error)) {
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
      if (alive.current) setUnknownSave(true);
    } finally {
      if (alive.current) setBusy(undefined);
    }
  };

  const unknownMessage = unknownSave ? t(loadError ?? "externalAccess.saveUnknown") : undefined;
  const primaryAction = () => { if (unknownSave) void load(); else void save(); };
  const close = () => { if (busy === "save") return; if (edited) setConfirmClose(true); else props.onClose(); };
  const openGroups = (binding: ExternalAccessBinding, trigger: HTMLButtonElement) => {
    groupTrigger.current = trigger;
    setError(undefined); setNotice(undefined);
    const current = bindingScope(binding);
    setDiscardGroups(false);
    setGroupEdit({ profile: binding.profile, groups: new Map(scopeIds(current).map(id => [id, scopeGroupName(current, id) ?? id])), confirmed: false });
  };
  const leaveGroups = () => { setError(undefined); setDiscardGroups(false); setGroupEdit(undefined); };
  const back = () => { if (busy) return; if (discardGroups) setDiscardGroups(false); else if (groupDirty) setDiscardGroups(true); else leaveGroups(); };
  const escape = () => { if (inGroups) back(); else if (confirmClose) setConfirmClose(false); else close(); };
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
        const latest = await load();
        if (!alive.current || !latest) return;
        if (!latest.profiles.some(p => p.name === result.profile.name && p.ready && p.app_id === appId.trim())) {
          setProbeResult(undefined);
          setError("externalAccess.feishuProbeMismatch");
          return;
        }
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
      <button type="button" hidden={unknownSave} className="icon-button" aria-label={t("externalAccess.refresh")} title={t("externalAccess.refresh")} disabled={!!busy || probing} onClick={() => { void load(); }}>
        <RefreshCw size={16} aria-hidden="true" />
      </button>
      <button type="button" className="icon-button" aria-label={t("common.close")} title={t("common.close")} onClick={close}>
        <X size={18} aria-hidden="true" />
      </button>
    </header>
    {(unknownMessage || loadError) && <p className="external-access-error" role="alert">{unknownMessage ?? t("externalAccess.loadFailed")}</p>}
    {!window.isSecureContext && <p className="external-access-notice" role="note">{t("externalAccess.connectionInsecureContext")}</p>}
    {!inGroups && error && <p className="external-access-error" role="alert">{t(error, { limit: FEISHU_GROUP_LIMIT })}</p>}
    {notice && <p className={notice === "externalAccess.savedConnectFailed" ? "external-access-notice connection-failed" : "external-access-notice"} role="status">{t(notice, noticeParam)}</p>}
    {projection && draft && <>
      <div className="external-access-tabs" role="tablist">
        {(["general", "feishu"] as const).map(value => <button key={value} type="button" role="tab" id={`${titleId}-${value}`}
          aria-selected={tab === value} aria-controls={`${titleId}-panel`} disabled={!!busy || probing} onClick={() => setTab(value)}>
          {t(value === "general" ? "externalAccess.generalTab" : "externalAccess.feishuTab")}
        </button>)}
      </div>
      <div className="external-access-panel" role="tabpanel" id={`${titleId}-panel`} aria-labelledby={`${titleId}-${tab}`}>
        {tab === "general" ? <GeneralTab projection={projection} draft={draft} busy={!!busy || unknownSave} setDraft={setDraft} /> : <FeishuTab projection={projection} draft={draft} busy={!!busy || unknownSave} setDraft={setDraft} sessionId={props.sessionId} onAskAgent={props.onAskAgent}
          retryProfiles={retryProfiles} onOpenGroups={openGroups}
          probing={probing} probeResult={probeResult} onProbe={probe} onConnect={props.onConnect ?? (() => {})} />}
      </div>
    </>}
    {!projection && !loadError && <p className="external-access-loading" role="status">{busy === "load" ? t("externalAccess.loading") : ""}</p>}
    <footer className="external-access-actions">
      <button type="button" className="secondary" disabled={busy === "save"} onClick={close}>{t("common.close")}</button>
      {(!hideCleanSave || unknownSave) && <button type="button" className="primary" disabled={(!plan && !unknownSave) || !!busy || probing} onClick={primaryAction}>
        {busy === "save" && <LoaderCircle className="spin" size={14} aria-hidden="true" />}
        {saveLabel}
      </button>}
    </footer>
    </div>
    {groupEdit && requestedScope && <div className="external-access-groups-layout">
      <header className="external-access-groups-heading">
        {!discardGroups && <button type="button" className="icon-button" disabled={!!busy} onClick={back} aria-label={t("externalAccess.feishuGroupsBack")}><ArrowLeft size={18} aria-hidden="true" /></button>}
        <div><h2 id={`${titleId}-groups`} ref={groupsHeading} tabIndex={-1}>{t(discardGroups ? "externalAccess.feishuGroupsDiscardTitle" : "externalAccess.feishuGroupsTitle")}</h2>
          {!discardGroups && <p className="external-access-hint" dir="auto">{groupEdit.profile}</p>}</div>
      </header>
      <div className="external-access-groups-page" hidden={discardGroups} inert={!!busy} aria-busy={!!busy}>
        <FeishuGroupsView key={groupEdit.profile} sessionId={props.sessionId} profile={groupEdit.profile}
          multi={projection?.feishu_multi_group_supported === true} groups={groupEdit.groups} confirmed={groupEdit.confirmed}
          addsGroups={addsScopeIds(requestedScope, savedGroupScope)}
          onChange={groups => { setError(undefined); setGroupEdit(current => current ? { ...current, groups, confirmed: false } : current); }}
          onConfirm={confirmed => setGroupEdit(current => current ? { ...current, confirmed } : current)}
          actionLabel={saveLabel} canAct={(!!plan || unknownSave) && !busy} refreshing={unknownSave}
          error={unknownMessage ?? (error ? t(error, { limit: FEISHU_GROUP_LIMIT }) : undefined)} onAction={primaryAction} />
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
      const response = await fetch(`/api/external-access/${encodeURIComponent(details.agent_id)}`, { method: "POST", ...externalAccessWrite, signal: AbortSignal.timeout(10000) });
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
  if (error === "feishu_profile_mismatch") return "externalAccess.feishuProbeMismatch";
  if (error === "feishu_gateway_capacity" || error === "feishu_gateway_limit") return "externalAccess.feishuGatewayLimit";
  if (error === "feishu_cli_incompatible") return "externalAccess.feishuListenerUnknown";
  return "externalAccess.feishuError";
}

function FeishuTab({ projection, draft, busy, setDraft, sessionId, onAskAgent, probing, probeResult, onProbe, onConnect, retryProfiles, onOpenGroups }: {
  projection: ExternalAccessProjection; draft: ExternalAccessSettings; busy: boolean; setDraft: (next: ExternalAccessSettings) => void;
  sessionId: string; onAskAgent?: (sessionId: string, bots: DiscoveredBots) => void;
  probing: boolean; probeResult: FeishuProbeResult | undefined; onProbe: (appId: string) => void;
  onConnect: (sessionId: string, profile: string) => void;
  retryProfiles: string[]; onOpenGroups: (binding: ExternalAccessBinding, trigger: HTMLButtonElement) => void;
}) {
  const t = useT();
  const appIdInput = useId();
  const listId = useId();
  const bindings = projectedBindings(projection);
  const state = feishuState(projection);
  const available = projection.feishu_save_and_connect_supported
    ? projection.profiles.filter(profile => !bindings.some(row => row.profile === profile.name)) : projection.profiles;
  const [appId, setAppId] = useState("");
  const resolution = resolveAppId(appId, projection.profiles);
  const candidates = probeResult?.status === "ambiguous" ? projection.profiles.filter(p => p.app_id === appId.trim()).map(p => p.name)
    : resolution?.kind === "ambiguous" ? resolution.names : resolution?.kind === "profile" ? [resolution.name] : [];
  const disabled = busy || probing;
  const saved = new Set(draft.feishu_profiles);
  const scopesSupported = projection.feishu_scopes_supported === true || projection.feishu_multi_group_supported === true;
  const toggle = (profile: string, on: boolean) => {
    const selected = new Set(toggleProfile(draft.feishu_profiles, profile, on));
    // Toggling a saved row off and back on must not create a reorder-only save.
    const original = bindings.map(row => row.profile);
    setDraft({ ...draft, feishu_profiles: [
      ...original.filter(name => selected.has(name)), ...Array.from(selected).filter(name => !original.includes(name)),
    ] });
  };

  return <fieldset className="external-access-fieldset" disabled={busy} aria-busy={probing}>
    <legend className="sr-only">{t("externalAccess.fieldFeishu")}</legend>
    {state === "listening" && <p className="external-access-status" role="status"><span className="external-access-dot listening" aria-hidden="true" />{t("externalAccess.feishuRunning")}</p>}
    {state === "saved" && <p className="external-access-status" role="status"><span className="external-access-dot saved" aria-hidden="true" />{t("externalAccess.feishuSavedNotRunning")}</p>}

    {/* Saved bindings: every one with its own status, removable individually. */}
    {bindings.length > 0 && <ul className="external-access-bindings" id={listId} aria-label={t("externalAccess.feishuBindingsLabel")}>
      {bindings.map(binding => {
        const inDraft = saved.has(binding.profile);
        const errorKey = bindingErrorKey(binding.error);
        const connectLabel = t(retryProfiles.includes(binding.profile) ? "externalAccess.retryConnection" : "externalAccess.feishuConnect");
        const profile = projection.profiles.find(p => p.name === binding.profile);
        return <li key={binding.profile} className={`external-access-binding${inDraft ? "" : " removed"}`}>
          <label className="external-access-option">
            <input type="checkbox" name="external-access-feishu" value={binding.profile} checked={inDraft} disabled={disabled}
              aria-describedby={errorKey ? `${listId}-${binding.profile}-status` : undefined}
              onChange={event => toggle(binding.profile, event.target.checked)} />
            <span>
              <span className="external-access-profile-name">{binding.profile}</span>
              {binding.app_id && <small>{t("externalAccess.feishuAppId", { id: binding.app_id })}</small>}
              <ScopeLabel binding={binding} />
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
                aria-label={connectLabel + " " + binding.profile}
                onClick={() => onConnect(sessionId, binding.profile)}>{connectLabel}</button>}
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
    {available.length > 0
      ? <h3 className="external-access-feishu-section">{t("externalAccess.feishuLocalBots", { count: available.length })}</h3>
      : bindings.length ? null : <p className="external-access-hint">{t("externalAccess.feishuNoProfiles")}</p>}
    {available.map(profile => <div key={profile.name} className="external-access-local"><label className={`external-access-option${candidates.includes(profile.name) ? " candidate" : ""}`}>
      <input type="checkbox" name="external-access-feishu" value={profile.name} checked={saved.has(profile.name)} disabled={disabled || !profile.ready}
        onChange={event => { toggle(profile.name, event.target.checked); setAppId(profile.app_id); }} />
      <span>
        <span className="external-access-profile-name">{profile.name}</span>
        <small>{t("externalAccess.feishuAppId", { id: profile.app_id })}</small>
        {!profile.ready && <small className="external-access-not-ready">{t(notReadyMessageKey(profile))}</small>}
      </span>
    </label>
      {projection.feishu_save_and_connect_supported && scopesSupported && saved.has(profile.name) && <button type="button"
        className="secondary external-access-group-entry" disabled={disabled}
        aria-label={`${t("externalAccess.feishuManageGroups")} · ${profile.name}`}
        onClick={event => onOpenGroups({ profile: profile.name, app_id: profile.app_id, running: false }, event.currentTarget)}>
        {t("externalAccess.feishuManageGroups")}<ChevronRight size={14} aria-hidden="true" />
      </button>}
    </div>)}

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

function ScopeLabel({ binding }: { binding: ExternalAccessBinding }) {
  const t = useT();
  const label = (scope: FeishuScope) => {
    const count = scopeIds(scope).length;
    return count ? t(count === 1 ? "externalAccess.feishuScopeOneGroup" : "externalAccess.feishuScopeGroupCount", { count }) : t("externalAccess.feishuScopePrivate");
  };
  const saved = bindingScope(binding);
  return <small className="external-access-scope-label" data-testid="feishu-scope-label">
    {label(saved)}
  </small>;
}
