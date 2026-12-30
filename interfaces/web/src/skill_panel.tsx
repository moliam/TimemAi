import { ArrowLeft, Check, ChevronDown, Folder, FolderPlus, PackageOpen, RefreshCw, Search, Settings, Share2, Users, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type DefaultSkillAction, type SkillAction, type SkillCatalog, type SkillDirectory, type SkillEntry, type SkillInactive, type SkillResult, type WireEvent } from "./protocol";
import "./skill_panel.css";

export type SkillListener = (event: Extract<WireEvent, { type: "skill_result" | "skills_changed" | "default_skill_result" | "default_skills_changed" | "command_ack" }>) => void;
export type SkillCommand = Extract<ClientCommand, { type: "skills" | "default_skills" }>;
export type SkillTransport = {
  listener: RefObject<SkillListener | null>;
  send: (command: SkillCommand, id: string) => (() => void) | undefined;
};
type CatalogAction = SkillAction | DefaultSkillAction;
type Props = SkillTransport & { sessionId: string; supportsCount: boolean; supportsReload?: boolean; supportsRefresh?: boolean; supportsRepair?: boolean; onOpen: () => void; onDefaults?: () => void };
type Detail = Extract<SkillResult, { kind: "content" | "targets" | "reload_preview" }>;
type ApplyReport = Extract<SkillResult, { kind: "applied_all" }>["report"];
type ShareReport = Extract<SkillResult, { kind: "shared" | "shared_group" }>;
const errors = new Map<string, StringKey>([
  ["skill_directory_invalid", "skills.badDirectory"], ["skill_directory_duplicate", "skills.duplicate"],
  ["skill_limit", "skills.limit"], ["skill_prompt_limit", "skills.promptLimit"],
  ["skill_sessions_restoring", "skills.restoring"], ["skill_target_limit", "skills.targetLimit"],
  ["skill_builtin_managed", "skills.builtinManaged"], ["skill_stale", "skills.stale"], ["skill_target_invalid", "skills.targetInvalid"],
  ["skill_settings_read", "skills.settingsError"], ["skill_settings_write", "skills.settingsError"],
]);

// The review intent that stays armed after a request's own reply. The intent
// is bound to exactly one content request: only that request's successful,
// still-current reply may offer "enable this version" for the exact id it
// previewed. A plain preview (no intent), a reply that arrived after the
// catalog went stale, a rejection or a timeout authorises nothing.
export function armedReviewAfterReply(
  reply: { kind: "result" | "rejected"; op: CatalogAction["op"]; review?: string } | "timeout" | "stale" | "plain",
): string | undefined {
  if (reply === "timeout" || reply === "stale" || reply === "plain") return undefined;
  if (reply.kind === "rejected") return undefined;
  return reply.op === "content" ? reply.review : undefined;
}

export function reloadChoices(catalog?: SkillCatalog) {
  return (catalog?.inactive_details ?? []).flatMap(row =>
    row.reload_eligible && row.status.kind === "changed" && catalog?.inactive.includes(row.name)
      ? [{ name: row.name, id: row.status.current_id }] : []);
}

// The directory switch is also an entry to review, never a shortcut past it.
export function directoryAction(action: SkillAction, catalog?: SkillCatalog): [SkillAction, string?] {
  if (action.op !== "toggle" || !action.enabled) return [action];
  const changed = catalog?.inactive_details?.find(row => row.status.kind === "changed" &&
    row.status.current_id === action.id && catalog.inactive.includes(row.name));
  if (!changed) return [action];
  return changed.reload_eligible ? [{ op: "reload_preview", id: action.id }] : [{ op: "content", id: action.id }, action.id];
}

export function matchesPreview(result: SkillResult, expected: string | undefined, stale: boolean) {
  return !stale && !!expected && result.kind === "reload_preview" && result.id === expected
    && typeof result.previous_id === "string" && !!result.previous_id
    && typeof result.path === "string" && !!result.path && typeof result.text === "string" && !!result.text.trim();
}

// One request for the current session and working directory. The closed button
// needs only the count; an open panel already gets it from the full catalog.
function useSkillCatalog({ listener, send }: SkillTransport, open: boolean, sessionId: string | null, supportsCount = false, supportsReload = false) {
  const defaults = sessionId === null;
  const [inactiveCount, setInactiveCount] = useState(0);
  const [reloadReport, setReloadReport] = useState<ApplyReport>();
  const [count, setCount] = useState(0);
  const [catalog, setCatalog] = useState<(SkillCatalog & { enabledNames: Set<string> })>();
  const [detail, setDetail] = useState<Detail>();
  const [report, setReport] = useState<ShareReport>();
  const [applied, setApplied] = useState<ApplyReport>();
  const [recovered, setRecovered] = useState<string[]>();
  // The exact current id a local-only inactive row asked the user to review;
  // the preview offers "enable this version" for it and nothing else.
  const [reviewId, setReviewId] = useState<string>();
  const [error, setError] = useState<StringKey>();
  const [operation, setOperation] = useState<CatalogAction["op"]>();
  const [applyReceived, setApplyReceived] = useState(false);
  const busy = operation !== undefined;
  const [directory, setDirectory] = useState("");
  // One request at a time. `review` is the exact current id an unproven
  // inactive row asked the user to review, bound to this content request
  // alone: only its own successful reply may offer "enable this version".
  const pending = useRef<{ id: string; finish: () => void; op: CatalogAction["op"]; review?: string } | null>(null);
  const stale = useRef(true);
  const reread = useRef<(() => void) | undefined>(undefined);
  // Revoked synchronously on invalidation, even before React removes the old button.
  const reviewed = useRef<Extract<Detail, { kind: "reload_preview" }> | undefined>(undefined);
  const request = useCallback((action: CatalogAction, review?: string) => {
    if (pending.current) return;
    if (action.op === "reload_apply" && (stale.current || reviewed.current?.id !== action.id || reviewed.current.previous_id !== action.previous_id)) return;
    if (action.op === "reload_preview" || action.op === "reload_apply") {
      if (!supportsReload || defaults) return;
      reviewed.current = undefined;
      setDetail(undefined);
      setReviewId(undefined);
    }
    const id = clientId("skills");
    // The intent travels with the request, never as separate state set
    // before it: a plain preview (no intent) authorises nothing.
    const intent = action.op === "content" ? review : action.op === "reload_preview" ? action.id : undefined;
    if (action.op === "content" && !intent) setReviewId(undefined);
    setError(undefined);
    if (action.op !== "scan") {
      setReport(undefined);
      setApplied(undefined);
      setReloadReport(undefined);
    }
    if (action.op === "apply_all") setApplyReceived(false);
    const reading = action.op === "scan" || action.op === "enabled_count";
    let command: SkillCommand;
    if (defaults) {
      // The defaults view has no refresh: its template is not an Agent's
      // saved selection, and bulk reset is a separate revision-checked op.
      if (action.op !== "scan" && action.op !== "content" && action.op !== "toggle" && action.op !== "forget" && action.op !== "apply_all") return;
      command = { type: "default_skills", action };
    } else {
      if (action.op === "apply_all") return;
      command = { type: "skills", session_id: sessionId, action };
    }
    const release = send(command, id);
    if (!release) {
      if (reading) setCount(0);
      setOperation(undefined);
      setError("skills.failed");
      return;
    }
    if (reading) stale.current = false;
    setOperation(action.op);
    const bulk = action.op === "apply_all" || action.op === "reload_apply";
    const timer = window.setTimeout(() => {
      release();
      pending.current = null;
      if (reading || stale.current) setCount(0);
      setOperation(undefined);
      setReviewId(undefined);
      if (stale.current || action.op === "reload_apply") reread.current?.();
      setError(bulk ? "skills.applyUnconfirmed" : "skills.timeout");
    }, bulk ? 60000 : 15000);
    pending.current = { id, op: action.op, review: intent, finish: () => { window.clearTimeout(timer); release(); } };
  }, [send, sessionId, defaults, supportsReload]);
  useEffect(() => {
    if (sessionId === "") return;
    // A review belongs to one Agent's catalog: changing the selection
    // drops the intent before the new catalog arrives.
    setReviewId(undefined);
    let previewOnOpen = open && supportsReload && !defaults;
    const refresh = () => {
      if (open) request({ op: "scan" });
      else if (supportsCount) request({ op: "enabled_count" });
      else setCount(0);
    };
    reread.current = refresh;
    listener.current = event => {
      if ((event.type === "skill_result" || event.type === "skills_changed") && event.session_id !== sessionId) return;
      if (event.type === "default_skill_result" && !defaults) return;
      if (event.type === "skills_changed" || event.type === "default_skills_changed") {
        const lostPreview = reviewed.current || pending.current?.op === "reload_preview";
        if (lostPreview) {
          reviewed.current = undefined;
          setDetail(undefined);
        }
        setReviewId(undefined);
        if (pending.current) stale.current = true;
        else refresh();
        if (lostPreview) setError("skills.stale");
        return;
      }
      const current = pending.current;
      const id = event.type === "command_ack" ? event.command_id : event.request_id;
      if (!current || current.id !== id) return;
      if (event.type === "command_ack" && event.status !== "rejected") {
        // Receipt changes the waiting message only. Completion needs the private report.
        if (current.op === "apply_all") setApplyReceived(true);
        return;
      }
      current.finish();
      pending.current = null;
      setOperation(undefined);
      if (event.type === "command_ack") {
        if (current.op === "scan" || current.op === "enabled_count" || stale.current) setCount(0);
        setReviewId(undefined);
        if (stale.current || ((current.op === "reload_preview" || current.op === "reload_apply") && event.error === "skill_stale")) refresh();
        setError(errors.get(event.error ?? "") ?? "skills.failed");
        return;
      }
      const result = event.result;
      if (current.op === "reload_preview" && !matchesPreview(result, current.review, stale.current)) {
        if (stale.current) refresh();
        setError("skills.stale");
        return;
      }
      if (current.op === "reload_apply" && result.kind !== "reload_applied") {
        refresh();
        setError("skills.applyUnconfirmed");
        return;
      }
      switch (result.kind) {
        case "reload_preview":
          if (current.op !== "reload_preview") break;
          reviewed.current = result;
          setDetail(result);
          break;
        case "reload_applied":
          if (current.op !== "reload_apply") break;
          setReloadReport(result.report);
          stale.current = true;
          break;
        case "enabled_count":
          if (!stale.current) {
            setCount(result.count);
            setInactiveCount(result.inactive_count ?? 0);
          }
          break;
        case "catalog":
          if (current.op !== "scan") break;
          if (!stale.current) {
            const enabledNames = new Set(result.catalog.directories.flatMap(group =>
              group.entries.filter(entry => entry.enabled).map(entry => entry.name)));
            setCatalog({ ...result.catalog, enabledNames });
            setCount(enabledNames.size);
            setInactiveCount(result.catalog.inactive.length);
            if (previewOnOpen) {
              previewOnOpen = false;
              const choices = reloadChoices(result.catalog);
              if (choices.length === 1) request({ op: "reload_preview", id: choices[0].id });
            }
          }
          break;
        // Armed only by the reply of the very request that carried the
        // intent, and only while the catalog it referred to is still current.
        case "content": setDetail(result); setReviewId(armedReviewAfterReply(stale.current ? "stale" : { kind: "result", op: current.op, review: current.review })); break;
        case "targets": setDetail(result); break;
        case "applied_all": setApplied(result.report); break;
        case "shared": case "shared_group": setReport(result); setDetail(undefined); break;
        case "refreshed": {
          // The mutation is accepted and its outcome stands as history: the
          // recovered names are kept so the user sees what became usable.
          // The catalog in this reply is authoritative only while nothing
          // newer has invalidated it. Two tabs can have their mutations
          // serialized in the Host lane yet receive both change broadcasts
          // before this private result; then this catalog is already
          // obsolete, and applying it would show a state older than the
          // broadcasts. The matching follow-up Scan supplies catalog/count.
          setRecovered(result.recovered);
          if (stale.current) break;
          const enabledNames = new Set(result.catalog.directories.flatMap(group =>
            group.entries.filter(entry => entry.enabled).map(entry => entry.name)));
          setCatalog({ ...result.catalog, enabledNames });
          setCount(enabledNames.size);
          setInactiveCount(result.catalog.inactive.length);
          break;
        }
        case "changed":
          if (current.op === "add_directory") setDirectory("");
          stale.current = true;
          break;
      }
      if (stale.current) refresh();
    };
    setError(undefined);
    refresh();
    const onFocus = () => {
      if (pending.current) stale.current = true;
      else refresh();
    };
    if (supportsReload && !open) window.addEventListener("focus", onFocus);
    if (!open) {
      setCatalog(undefined);
      setDetail(undefined);
      setReport(undefined);
      setDirectory("");
      setReloadReport(undefined);
      setReviewId(undefined);
    }
    return () => {
      window.removeEventListener("focus", onFocus);
      reviewed.current = undefined;
      reread.current = undefined;
      listener.current = null;
      // Closing mid-request drops its reply, never its Host-side mutation.
      if (pending.current) {
        pending.current.finish();
        pending.current = null;
        stale.current = true;
      }
    };
  }, [listener, sessionId, request, open, supportsCount, defaults, supportsReload]);
  return { count, inactiveCount, reloadReport, supportsReload, catalog, detail, report, applied, recovered, reviewId, setReviewId, error, busy, operation, applyReceived, directory, setDirectory, request,
    back: () => { reviewed.current = undefined; setDetail(undefined); setReviewId(undefined); setError(undefined); } };
}

// One intelligible result per inactive name. The action follows the typed
// status from the Host; without a detail (older Host) only the legacy row is
// shown. The Host determines whether review can update existing consumers.
export function InactiveRow({ name, detail, request, busy, supportsReload }: {
  name: string; supportsReload?: boolean; detail?: SkillInactive; request: (action: SkillAction, review?: string) => void; busy: boolean;
}) {
  const t = useT();
  const forget = <button type="button" disabled={busy} onClick={() => request({ op: "forget", name })}>{t("skills.forget")}</button>;
  if (!detail) return <div className="skill-inactive"><span>{t("skills.inactive", { name })}</span>{forget}</div>;
  const status = detail.status;
  if (status.kind === "changed") {
    const eligible = supportsReload && detail.reload_eligible;
    const proven = detail.provenance === "proven";
    return <div className="skill-inactive" data-skill-state="changed" data-skill-provenance={proven ? "proven" : "unproven"}>
      <span>{t(proven || eligible ? "skills.inactiveChanged" : "skills.inactiveUnproven", { name })}</span>
      {eligible ? <button type="button" className="skill-primary" disabled={busy}
        onClick={() => request({ op: "reload_preview", id: status.current_id })}>{t("skills.previewUpdate")}</button> : proven && !supportsReload
        ? <button type="button" className="skill-primary" disabled={busy} title={t("skills.reloadHint")}
            onClick={() => request({ op: "toggle", id: status.current_id, enabled: true })}>{t("skills.reload")}</button>
        : <button type="button" className="skill-primary" disabled={busy} title={t("skills.reviewHint")}
            onClick={() => request({ op: "content", id: status.current_id }, status.current_id)}>{t("skills.review")}</button>}
      {forget}
    </div>;
  }
  if (status.kind === "invalid") return <div className="skill-inactive" data-skill-state="invalid">
    <span>{t("skills.inactiveInvalid", { name })}</span>
    <button type="button" disabled={busy} onClick={() => request({ op: "scan" })}>{t("skills.rescan")}</button>
    {forget}
  </div>;
  return <div className="skill-inactive" data-skill-state="unavailable"><span>{t("skills.inactive", { name })}</span>{forget}</div>;
}

function DirectoryGroup({ root, enabledNames, request, busy, filter, defaults, onlyEnabled }: {
  root: SkillDirectory; enabledNames: Set<string>; request: (action: SkillAction) => void;
  busy: boolean; filter: string; defaults: boolean; onlyEnabled: boolean;
}) {
  const t = useT();
  const [expanded, setExpanded] = useState(true);
  // "Enabled only" narrows the rows; the directory header (with its path)
  // stays so the user still sees where each enabled skill comes from.
  const visible = onlyEnabled ? root.entries.filter(e => e.enabled) : root.entries;
  const items = visible.filter(e => !filter || `${e.name} ${e.description}`.toLowerCase().includes(filter));
  if ((filter || onlyEnabled) && !items.length) return null;
  // Built-in skills are a product rule: always on, in every view (system
  // defaults and per-Agent alike), so they carry a mark instead of a switch.
  // The mark's text still follows the Host projection (`enabled`); it never
  // claims "always on" for a row the Host did not report as enabled.
  const systemManaged = root.scope === "builtin";
  const toggle = (entry: SkillEntry) => {
    if (!entry.enabled && enabledNames.has(entry.name) && !window.confirm(t("skills.switchConfirm", { name: entry.name }))) return;
    request({ op: "toggle", id: entry.id, enabled: !entry.enabled });
  };
  const folder = <button type="button" aria-expanded={expanded || !!filter} onClick={() => setExpanded(v => !v)}>
    <ChevronDown size={14} aria-hidden="true" />
    {root.scope === "builtin" ? <PackageOpen size={16} aria-hidden="true" /> : <Folder size={16} aria-hidden="true" />}
    <strong>{t(`skills.${root.scope}`)}</strong>
    <code dir="auto" title={root.path}><bdi>{root.path}</bdi></code>
    <span>{defaults ? t("skills.groupCount", {
      enabled: root.entries.filter(entry => entry.enabled).length, total: root.entries.length,
    }) : items.length}</span>
  </button>;
  return <section className="skill-group">
    <div className="skill-folder">
      {defaults ? <h4>{folder}</h4> : folder}
      {root.scope === "custom" && <button type="button" className="skill-icon" disabled={busy}
        aria-label={t("skills.remove", { path: root.path })} title={t("skills.remove", { path: root.path })}
        onClick={() => window.confirm(t("skills.removeConfirm")) && request({ op: "remove_directory", path: root.path })}><X size={15} /></button>}
    </div>
    {(expanded || filter) && <>
      {root.skipped > 0 && <p>{t("skills.skipped", { count: root.skipped })}</p>}
      {root.limited && <p>{t("skills.limited")}</p>}
      {!items.length && <p>{t(root.unavailable ? "skills.unavailable" : "skills.noEntries")}</p>}
      {items.map(entry => <div className="skill-row" key={entry.id}>
        <button className="skill-open" type="button" aria-label={t("skills.open", { name: entry.name })} title={`${entry.description}\n${entry.path}`}
          disabled={busy} onClick={() => request({ op: "content", id: entry.id })}>
          <strong dir="auto">{entry.name}</strong><span dir="auto">{entry.description}</span>
        </button>
        {systemManaged ? <span className="skill-managed" title={t("skills.builtinManaged")} aria-label={`${entry.name}: ${t(entry.enabled ? "skills.systemOn" : "skills.systemOff")}`}>{t(entry.enabled ? "skills.systemOn" : "skills.systemOff")}</span> : <button className="skill-switch session-toggle" type="button" role="switch" aria-checked={entry.enabled}
          aria-label={t(defaults ? "skills.toggleDefault" : "skills.toggle", { name: entry.name })} disabled={busy} onClick={() => toggle(entry)}><span className="session-toggle-thumb" aria-hidden="true" /></button>}
      </div>)}
    </>}
  </section>;
}

/// The exact wire action a share sends. The opt-in field is present only when
/// the Host advertised the capability AND the user ticked it, so an older
/// Host never receives a flag it would silently ignore.
export function shareAction(target: { kind: "one"; session_id: string } | { kind: "group" }, repair: boolean, supportsRepair: boolean): SkillAction {
  const opt = supportsRepair && repair ? { repair_stale: true } : {};
  return target.kind === "one"
    ? { op: "share", target_session_id: target.session_id, ...opt }
    : { op: "share_group", ...opt };
}

export function ShareTargets({ page, request, busy, supportsRepair = false }: {
  page: Extract<Detail, { kind: "targets" }>; request: (action: SkillAction) => void; busy: boolean; supportsRepair?: boolean;
}) {
  const t = useT();
  const [selected, setSelected] = useState("");
  const [repair, setRepair] = useState(false);
  // One rendered dialog at a time; the generated id keeps the native
  // checkbox tied to its own explanation without colliding with any other
  // panel instance a future layout might mount.
  const repairHintId = useId();
  const end = page.offset + page.targets.length;
  return <>
    <p className="skill-explain">{t("skills.mergeHint")}</p>
    <div className="skill-scroll">
      {page.targets.length === 0 && <p>{t("skills.noTargets")}</p>}
      {page.targets.map(item => <label key={item.session_id} className="skill-target">
        <input type="radio" name="skill-target" checked={selected === item.session_id} disabled={busy} onChange={() => setSelected(item.session_id)} />
        <span><strong>{item.display_name}</strong> <code>{item.session_id}</code><small dir="auto">{item.question || t("skills.noQuestion")}</small></span>
      </label>)}
    </div>
    <footer>
      {page.offset > 0 && <button type="button" disabled={busy} onClick={() => request({ op: "targets", offset: Math.max(0, page.offset - 50) })}>{t("skills.previous")}</button>}
      {page.targets.length > 0 && <span>{t("skills.page", { start: page.offset + 1, end, total: page.total })}</span>}
      {end < page.total && <button type="button" disabled={busy} onClick={() => request({ op: "targets", offset: end })}>{t("skills.next")}</button>}
      <button type="button" className="skill-primary" disabled={busy || !selected} onClick={() => request(shareAction({ kind: "one", session_id: selected }, repair, supportsRepair))}>
        <Share2 size={14} />{t("skills.merge")}
      </button>
    </footer>
    <footer>
      <button type="button" disabled={busy} onClick={() => request(shareAction({ kind: "group" }, repair, supportsRepair))}>
        <Users size={15} />{t("skills.shareGroup")}
      </button>
    </footer>
    {supportsRepair ? <>
      <label className="skill-repair">
        <input type="checkbox" checked={repair} disabled={busy} aria-describedby={repairHintId} onChange={e => setRepair(e.target.checked)} />
        <span>{t("skills.repairStale")}</span>
      </label>
      <p className="skill-explain" id={repairHintId}>{t("skills.repairHint")}</p>
    </> : null}
  </>;
}

// The Agent-panel header refresh is the one deliberate recovery control: on a
// Host that supports it, the click re-validates enabled choices and restores
// the eligible ones; an older Host gets exactly the read-only scan. There is
// no second refresh anywhere in the list, and every passive scan stays
// read-only.
export function SkillHeaderRefresh({ supportsRefresh, request, busy }: { supportsRefresh: boolean; request: (action: SkillAction) => void; busy: boolean }) {
  const t = useT();
  return supportsRefresh
    ? <button type="button" className="skill-icon" disabled={busy} title={t("skills.refreshHint")} aria-label={t("skills.refresh")} onClick={() => request({ op: "refresh" })}><RefreshCw size={16} /></button>
    : <button type="button" className="skill-icon" disabled={busy} title={t("skills.scan")} aria-label={t("skills.scan")} onClick={() => request({ op: "scan" })}><RefreshCw size={16} /></button>;
}

export function SkillButton(props: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const state = useSkillCatalog(props, open, props.sessionId, props.supportsCount, props.supportsReload);
  const { count } = state;
  const failed = props.supportsReload && state.inactiveCount > 0;
  const title = count > 0 ? `${t("skills.title")} · ${t("skills.count", { count })}` : t("skills.title");
  const label = failed ? `${title} · ${t("skills.loadError", { count: state.inactiveCount })}` : title;
  return <>
    <button type="button" className="icon-button skills-button" title={label} aria-label={label}
      aria-haspopup="dialog" aria-expanded={open} disabled={!props.sessionId}
      onClick={() => { props.onOpen(); setOpen(true); }}>
      <PackageOpen size={18} />
      {failed && <span className="skill-load-error" aria-hidden="true">!</span>}
      {count > 0 && <span className="header-count-badge" aria-hidden="true">{count}</span>}
    </button>
    {open && <SkillPanel state={state} supportsRefresh={props.supportsRefresh === true} supportsRepair={props.supportsRepair === true} onDefaults={props.onDefaults} onClose={() => setOpen(false)} />}
  </>;
}

function ReloadSelect({ choices, selected = "", request, busy }: {
  choices: ReturnType<typeof reloadChoices>; selected?: string; request: (action: SkillAction) => void; busy: boolean;
}) {
  const t = useT();
  return <select className="skill-reload-select" value={selected} disabled={busy}
    aria-label={t("skills.previewUpdate")} onChange={event => request({ op: "reload_preview", id: event.target.value })}>
    {!selected && <option value="" disabled>{t("skills.chooseUpdate", { count: choices.length })}</option>}
    {choices.map(({ id, name }, i) => <option key={id} value={id}>{i + 1} / {choices.length} · {name}</option>)}
  </select>;
}

export function ReloadPreview({ page, choices, request, busy }: {
  page: Extract<Detail, { kind: "reload_preview" }>; choices: ReturnType<typeof reloadChoices>;
  request: (action: SkillAction) => void; busy: boolean;
}) {
  const t = useT();
  const [local, setLocal] = useState(false);
  const scopeId = useId();
  const current = choices.find(item => item.id === page.id);
  if (!current) return <p role="alert" className="skill-error">{t("skills.stale")}</p>;
  return <>
    {choices.length > 1 ? <ReloadSelect choices={choices} selected={page.id} request={request} busy={busy} /> : <strong className="skill-reload-name" dir="auto">{current.name}</strong>}
    <code className="skill-path" dir="auto">{page.path}</code>
    <pre className="skill-scroll skill-source" tabIndex={0}>{page.text}</pre>
    <footer className="skill-reload-footer">
      <div>
        <label className="skill-reload-scope"><input type="checkbox" checked={local} disabled={busy}
          aria-describedby={scopeId} onChange={event => setLocal(event.target.checked)} />{t("skills.onlyHere")}</label>
        <p id={scopeId} aria-live="polite">{t(local ? "skills.updateLocal" : "skills.updateAll")}</p>
      </div>
      <button type="button" disabled={busy} className="skill-primary skill-reload-apply" aria-describedby={scopeId}
        onClick={() => request({ op: "reload_apply", id: page.id, previous_id: page.previous_id,
          scope: local ? "current_agent" : "all_consumers" })}>{t("skills.applyUpdate")}</button>
    </footer>
  </>;
}

function SkillPanel(props: { state: ReturnType<typeof useSkillCatalog>; supportsRefresh?: boolean; supportsRepair?: boolean; onClose: () => void; onDefaults?: () => void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const { catalog, detail, report, reloadReport, operation, error, busy, directory, setDirectory, request, back } = props.state;
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  return createPortal(<dialog className="skill-panel" aria-labelledby="skill-title" ref={dialog}
    onCancel={event => { event.preventDefault(); if (detail && !busy) back(); else props.onClose(); }}
    onClick={event => { if (event.target === dialog.current) props.onClose(); }}>
    <div className="skill-layout">
      <header>
        {detail ? <button type="button" className="skill-icon" disabled={busy} aria-label={t("skills.back")} onClick={back}><ArrowLeft size={18} /></button> : <PackageOpen size={20} />}
        <h2 id="skill-title">{t(detail?.kind === "reload_preview" ? "skills.previewUpdate" : detail?.kind === "content" ? "skills.preview" : detail ? "skills.choose" : "skills.catalog")}</h2>
        {!detail && <>
          <SkillHeaderRefresh supportsRefresh={props.supportsRefresh === true} request={request} busy={busy} />
          <button type="button" disabled={busy || !catalog} onClick={() => request({ op: "targets", offset: 0 })}><Share2 size={15} />{t("skills.share")}</button>
        </>}
        <button type="button" className="skill-icon" aria-label={t("common.close")} onClick={props.onClose}><X size={18} /></button>
      </header>
      {error && <p className="skill-error" role="alert">{t(error)} {props.state.supportsReload && !detail && <button type="button" disabled={busy} onClick={() => request({ op: "scan" })}>{t("skills.rescan")}</button>}</p>}
      {reloadReport && <p className={reloadReport.failed ? "skill-report skill-error" : "skill-report"} role={reloadReport.failed ? "alert" : "status"}>{t("skills.updateReport", reloadReport)}</p>}
      {report && <p className="skill-report" role="status"><Check size={16} />{report.kind === "shared_group"
        ? report.target_sessions > 0 ? t("skills.sharedGroup", { count: report.target_sessions, ...report.report }) : t("skills.sharedGroupNone")
        : t("skills.shared", { id: report.target_session_id, ...report.report })}{' '}
        {report.report.repaired ? t("skills.repaired", { count: report.report.repaired }) : null}</p>}
      {operation === "reload_preview" || operation === "reload_apply" ? <p role="status">{t(operation === "reload_apply" ? "skills.updating" : "common.loading")}</p>
        : detail?.kind === "reload_preview" ? <ReloadPreview key={detail.id} page={detail} choices={reloadChoices(catalog)} request={request} busy={busy} />
        : detail?.kind === "content" ? <>
        <code className="skill-path" dir="auto">{detail.path}</code>
        <pre className="skill-scroll skill-source" tabIndex={0}>{detail.text}</pre>
        {props.state.reviewId && <p className="skill-review-enable" role="group" aria-label={t("skills.reviewEnableHint")}>
          <span>{t("skills.reviewEnableHint")}</span>
          <button type="button" className="skill-primary" disabled={busy}
            onClick={() => { request({ op: "toggle", id: props.state.reviewId ?? "", enabled: true }); props.state.setReviewId(undefined); }}>{t("skills.enableThisVersion")}</button>
        </p>}
      </> : detail ? <ShareTargets key={detail.offset} page={detail} request={request} busy={busy} supportsRepair={props.supportsRepair === true} /> : <>
        <form onSubmit={event => { event.preventDefault(); if (directory.trim()) request({ op: "add_directory", path: directory }); }}>
          <input value={directory} maxLength={2048} disabled={busy} onChange={e => setDirectory(e.target.value)} placeholder={t("skills.placeholder")} aria-label={t("skills.placeholder")} />
          <button className="skill-primary" type="submit" disabled={busy || !directory.trim()}><FolderPlus size={15} />{t("skills.add")}</button>
        </form>
        {props.onDefaults && <div className="skill-defaults-link">
          <p>{catalog && t(catalog.follows_defaults ? "skills.following" : "skills.independent")}</p>
          <button type="button" disabled={busy} onClick={() => { props.onClose(); props.onDefaults?.(); }}>
            <Settings size={14} />{t("skills.openSystemSettings")}
          </button>
        </div>}
        <SkillList state={props.state} />
      </>}
    </div>
  </dialog>, document.body);
}

type SkillScope = "all" | "enabled";

function SkillList({ state, defaults = false }: { state: ReturnType<typeof useSkillCatalog>; defaults?: boolean }) {
  const t = useT();
  const [filter, setFilter] = useState("");
  const [scope, setScope] = useState<SkillScope>("all");
  const { catalog, busy, request, recovered } = state;
  const query = filter.toLowerCase().trim();
  const updates = state.supportsReload ? reloadChoices(catalog) : [];
  const entryRequest = (action: SkillAction) => request(...directoryAction(action, state.supportsReload ? catalog : undefined));
  const details = new Map((catalog?.inactive_details ?? []).map(d => [d.name, d]));
  const matchesName = (name: string) => !query || name.toLowerCase().includes(query);
  const inactiveVisible = catalog?.inactive.filter(matchesName).length ?? 0;
  // "All" matches every row; "enabled" only the enabled ones. The search box
  // applies inside the chosen scope.
  const entries = catalog?.directories.flatMap(group => group.entries) ?? [];
  const scoped = scope === "enabled" ? entries.filter(e => e.enabled) : entries;
  const matchesQuery = (item: SkillEntry) => `${item.name} ${item.description}`.toLowerCase().includes(query);
  return <>
    {updates.length > 1 && <ReloadSelect choices={updates} request={request} busy={busy} />}
    <div className="skill-tools">
      <label className="skill-search"><Search size={15} aria-hidden="true" />
        <input type="search" value={filter} placeholder={t("skills.filter")} aria-label={t("skills.filter")} onChange={e => setFilter(e.target.value)} />
      </label>
      {defaults && <button type="button" className="skill-icon" disabled={busy} onClick={() => request({ op: "scan" })}>
        <RefreshCw size={15} />{t("skills.scan")}
      </button>}
      <fieldset className="skill-scope" onChange={e => setScope((e.target as unknown as HTMLInputElement).value === "enabled" ? "enabled" : "all")}>
        <legend className="sr-only">{t("skills.scopeLegend")}</legend>
        {(["all", "enabled"] as const).map(value => <label key={value} className="skill-scope-option">
          <input type="radio" name={defaults ? "skill-scope-defaults" : "skill-scope-session"} value={value} checked={scope === value} />
          <span>{t(value === "all" ? "skills.scopeAll" : "skills.scopeEnabled", { count: value === "enabled" ? catalog?.enabledNames.size ?? 0 : 0 })}</span>
        </label>)}
      </fieldset>
    </div>
    <div className="skill-scroll" aria-busy={busy}>
      {defaults && busy && !catalog && <p role="status">{t("common.loading")}</p>}
      {catalog?.inactive.filter(name => matchesName(name)).map(name => <InactiveRow key={name} name={name} supportsReload={state.supportsReload} detail={details.get(name)} request={request} busy={busy} />)}
      {!!recovered?.length && <p className="skill-report" role="status"><Check size={16} />{t("skills.refreshed", { count: recovered.length, names: recovered.join(", ") })}</p>}
      {!!catalog?.disabled.length && <details className="skill-off">
        <summary>{t("skills.disabledChoices", { count: catalog.disabled.length })}</summary>
        {catalog.disabled.map(name => <div key={name} className="skill-inactive"><span>{name}</span>
          <button type="button" disabled={busy} onClick={() => request({ op: "forget", name })}>{t("skills.forget")}</button></div>)}
      </details>}
      {catalog?.directories.length === 0 && <p>{t(defaults ? "skills.defaultsEmpty" : "skills.empty")}</p>}
      {catalog && query && !scoped.some(matchesQuery) && !inactiveVisible && <p>{t("skills.noMatches")}</p>}
      {catalog && !query && scope === "enabled" && !scoped.length && <p>{t("skills.noEnabled")}</p>}
      {catalog?.directories.map(root => <DirectoryGroup defaults={defaults} key={root.path} root={root} enabledNames={catalog.enabledNames} filter={query} request={entryRequest} busy={busy} onlyEnabled={scope === "enabled"} />)}
    </div>
  </>;
}

function DefaultSkillHeading({ state, revision }: { state: ReturnType<typeof useSkillCatalog>; revision?: string }) {
  const t = useT();
  const { catalog, busy, operation, applyReceived, error, request } = state;
  const applying = operation === "apply_all";
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!applying) { setSlow(false); return; }
    const timer = window.setTimeout(() => setSlow(true), 2000);
    return () => window.clearTimeout(timer);
  }, [applying]);
  const [review, setReview] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const closeReview = useCallback(() => {
    setReview(false);
    trigger.current?.focus();
  }, []);
  useEffect(() => {
    if (!review) return;
    cancel.current?.focus();
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      closeReview();
    };
    document.addEventListener("keydown", escape, true);
    return () => document.removeEventListener("keydown", escape, true);
  }, [review, closeReview]);
  const names = catalog?.enabledNames;
  const userNames = catalog?.directories.filter(group => group.scope === "user").flatMap(group => group.entries.filter(entry => entry.enabled).map(entry => entry.name));
  const blocked = !!catalog?.inactive.length;
  return <>
    <header className="defaults-heading">
      <div>
        <h3>{t("skills.newSessions")}
          {names && <span>{t("skills.count", { count: names.size })}</span>}
        </h3>
        <p>{catalog && !revision ? t("skills.legacyDefaultsHint") : t("skills.defaultsHint")}</p>
      </div>
      {revision && <button ref={trigger} type="button" className="skill-apply" disabled={busy || !!error || blocked}
        aria-describedby={blocked ? "skill-apply-blocked" : undefined}
        aria-expanded={review} aria-controls={review ? "skill-apply-review" : undefined}
        onClick={() => setReview(!review)}>
        <Users size={15} />{t(!applying ? "skills.applyAll" : applyReceived ? "skills.waitResult" : "skills.waitReceipt")}
      </button>}
    </header>
    {applying && slow && <p role="status">{t(applyReceived ? "skills.slowResult" : "skills.slowReceipt")}</p>}
    {state.applied && !review && (state.applied.failed > 0
      ? <p className="skill-error" role="alert">{t("skills.applyPartial", state.applied)}</p>
      : <p className="skill-report" role="status"><Check size={16} />{t("skills.applied", state.applied)}</p>)}
    {blocked && revision && <p className="skill-error" id="skill-apply-blocked" role="alert">{t("skills.applyBlocked")}</p>}
    {review && !blocked && revision && userNames && <section id="skill-apply-review" aria-labelledby="skill-review-title" className="skill-review">
      <strong id="skill-review-title">{t(userNames.length ? "skills.applyConfirm" : "skills.applyEmpty")}</strong>
      {userNames.length > 0 && <ul tabIndex={0}>{userNames.map(name => <li key={name} dir="auto">{name}</li>)}</ul>}
      <p>{t("skills.applyScope")}</p>
      <footer>
        <button ref={cancel} type="button" onClick={closeReview}>{t("common.cancel")}</button>
        <button type="button" className="skill-primary" disabled={busy || !!error} onClick={() => {
          closeReview();
          request({ op: "apply_all", revision });
        }}>{t("skills.confirmApply")}</button>
      </footer>
    </section>}
  </>;
}

export function DefaultSkillSettings(props: SkillTransport) {
  const t = useT();
  const state = useSkillCatalog(props, true, null);
  const { detail, error, back, catalog } = state;
  const revision = catalog?.default_revision;
  return <section id="default-skills-pane" className="settings-pane default-skills-pane" role="tabpanel" aria-labelledby="defaults-skills-tab">
    <div className="skill-panel default-skills-list">
      {detail?.kind === "content" ? <header>
        <button type="button" onClick={back}><ArrowLeft size={15} />{t("skills.back")}</button>
        <h3>{t("skills.preview")}</h3>
      </header> : <DefaultSkillHeading key={catalog?.inactive.length ? "inactive" : revision} state={state} revision={revision} />}
      {error && <p className="skill-error" role="alert">{t(error)}</p>}
      {detail?.kind === "content" ? <>
        <code className="skill-path" dir="auto">{detail.path}</code>
        <pre className="skill-scroll skill-source" tabIndex={0}>{detail.text}</pre>
      </> : <SkillList state={state} defaults />}
    </div>
  </section>;
}
