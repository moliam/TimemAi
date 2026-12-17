import { ArrowLeft, Check, ChevronDown, Folder, FolderPlus, PackageOpen, RefreshCw, Search, Share2, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useT, type StringKey } from "./i18n";
import { clientId, type ClientCommand, type SkillAction, type SkillCatalog, type SkillDirectory, type SkillEntry, type SkillResult, type WireEvent } from "./protocol";
import "./skill_panel.css";

export type SkillListener = (event: Extract<WireEvent, { type: "skill_result" | "skills_changed" | "command_ack" }>) => void;
type Props = {
  sessionId: string;
  listener: RefObject<SkillListener | null>;
  supportsCount: boolean;
  send: (command: Extract<ClientCommand, { type: "skills" }>, id: string) => (() => void) | undefined;
  onOpen: () => void;
};
type Detail = Extract<SkillResult, { kind: "content" | "targets" }>;
type ShareReport = Extract<SkillResult, { kind: "shared" }>;
const errors = new Map<string, StringKey>([
  ["skill_directory_invalid", "skills.badDirectory"], ["skill_directory_duplicate", "skills.duplicate"],
  ["skill_limit", "skills.limit"], ["skill_prompt_limit", "skills.promptLimit"],
  ["skill_stale", "skills.stale"], ["skill_target_invalid", "skills.targetInvalid"],
  ["skill_settings_read", "skills.settingsError"], ["skill_settings_write", "skills.settingsError"],
]);

// One request for the current session and working directory. The closed button
// needs only the count; an open panel already gets it from the full catalog.
function useSkillCatalog({ sessionId, listener, send, supportsCount }: Props, open: boolean) {
  const [count, setCount] = useState(0);
  const [catalog, setCatalog] = useState<(SkillCatalog & { enabledNames: Set<string> })>();
  const [detail, setDetail] = useState<Detail>();
  const [report, setReport] = useState<ShareReport>();
  const [error, setError] = useState<StringKey>();
  const [busy, setBusy] = useState(false);
  const [directory, setDirectory] = useState("");
  const pending = useRef<{ id: string; finish: () => void; op: SkillAction["op"] } | null>(null);
  const stale = useRef(true);
  const request = useCallback((action: SkillAction) => {
    if (pending.current) return;
    const id = clientId("skills");
    setError(undefined);
    if (action.op !== "scan") setReport(undefined);
    const reading = action.op === "scan" || action.op === "enabled_count";
    const release = send({ type: "skills", session_id: sessionId, action }, id);
    if (!release) {
      if (reading) setCount(0);
      setBusy(false);
      setError("skills.failed");
      return;
    }
    if (reading) stale.current = false;
    setBusy(true);
    const timer = window.setTimeout(() => {
      release();
      pending.current = null;
      if (reading || stale.current) setCount(0);
      setBusy(false);
      setError("skills.timeout");
    }, 15000);
    pending.current = { id, op: action.op, finish: () => { window.clearTimeout(timer); release(); } };
  }, [send, sessionId]);
  useEffect(() => {
    if (!sessionId) return;
    const refresh = () => {
      if (open) request({ op: "scan" });
      else if (supportsCount) request({ op: "enabled_count" });
      else setCount(0);
    };
    listener.current = event => {
      if (event.type !== "command_ack" && event.session_id !== sessionId) return;
      if (event.type === "skills_changed") {
        if (pending.current) stale.current = true;
        else refresh();
        return;
      }
      const current = pending.current;
      const id = event.type === "command_ack" ? event.command_id : event.request_id;
      if (!current || current.id !== id) return;
      if (event.type === "command_ack" && event.status !== "rejected") return;
      current.finish();
      pending.current = null;
      setBusy(false);
      if (event.type === "command_ack") {
        if (current.op === "scan" || current.op === "enabled_count" || stale.current) setCount(0);
        setError(errors.get(event.error ?? "") ?? "skills.failed");
        return;
      }
      const result = event.result;
      switch (result.kind) {
        case "enabled_count":
          if (!stale.current) setCount(result.count);
          break;
        case "catalog":
          if (!stale.current) {
            const enabledNames = new Set(result.catalog.directories.flatMap(group =>
              group.entries.filter(entry => entry.enabled).map(entry => entry.name)));
            setCatalog({ ...result.catalog, enabledNames });
            setCount(enabledNames.size);
          }
          break;
        case "content": case "targets": setDetail(result); break;
        case "shared": setReport(result); setDetail(undefined); break;
        case "changed":
          if (current.op === "add_directory") setDirectory("");
          stale.current = true;
          break;
      }
      if (stale.current) refresh();
    };
    if (open || stale.current) refresh();
    if (!open) {
      setCatalog(undefined);
      setDetail(undefined);
      setReport(undefined);
      setDirectory("");
    }
    return () => {
      listener.current = null;
      // Closing mid-request drops its reply, never its Host-side mutation.
      if (pending.current) {
        pending.current.finish();
        pending.current = null;
        stale.current = true;
      }
    };
  }, [listener, sessionId, request, open, supportsCount]);
  return { count, catalog, detail, report, error, busy, directory, setDirectory, request,
    back: () => { setDetail(undefined); setError(undefined); } };
}

function DirectoryGroup({ root, enabledNames, request, busy, filter }: {
  root: SkillDirectory; enabledNames: Set<string>; request: (action: SkillAction) => void;
  busy: boolean; filter: string;
}) {
  const t = useT();
  const [expanded, setExpanded] = useState(true);
  const items = root.entries.filter(e => !filter || `${e.name} ${e.description}`.toLowerCase().includes(filter));
  if (filter && !items.length) return null;
  const toggle = (entry: SkillEntry) => {
    if (!entry.enabled && enabledNames.has(entry.name) && !window.confirm(t("skills.switchConfirm", { name: entry.name }))) return;
    request({ op: "toggle", id: entry.id, enabled: !entry.enabled });
  };
  return <section className="skill-group">
    <div className="skill-folder">
      <button type="button" aria-expanded={expanded || !!filter} onClick={() => setExpanded(v => !v)}>
        <ChevronDown size={14} /><Folder size={15} />
        <strong>{t(`skills.${root.scope}`)}</strong><code dir="auto">{root.path}</code><span>{items.length}</span>
      </button>
      {root.scope === "custom" && <button type="button" className="skill-icon" disabled={busy}
        aria-label={t("skills.remove", { path: root.path })} title={t("skills.remove", { path: root.path })}
        onClick={() => window.confirm(t("skills.removeConfirm")) && request({ op: "remove_directory", path: root.path })}><X size={15} /></button>}
    </div>
    {(expanded || filter) && <>
      {root.skipped > 0 && <p>{t("skills.skipped", { count: root.skipped })}</p>}
      {root.limited && <p>{t("skills.limited")}</p>}
      {!items.length && <p>{t(root.unavailable ? "skills.unavailable" : "skills.noEntries")}</p>}
      {items.map(entry => <div className="skill-row" key={entry.id}>
        <button className="skill-open" type="button" aria-label={t("skills.open", { name: entry.name })} title={entry.path}
          disabled={busy} onClick={() => request({ op: "content", id: entry.id })}>
          <strong dir="auto">{entry.name}</strong><span dir="auto">{entry.description}</span>
        </button>
        <button className="skill-switch session-toggle" type="button" role="switch" aria-checked={entry.enabled}
          aria-label={t("skills.toggle", { name: entry.name })} disabled={busy} onClick={() => toggle(entry)}><span className="session-toggle-thumb" aria-hidden="true" /></button>
      </div>)}
    </>}
  </section>;
}

function ShareTargets({ page, request, busy }: {
  page: Extract<Detail, { kind: "targets" }>; request: (action: SkillAction) => void; busy: boolean;
}) {
  const t = useT();
  const [selected, setSelected] = useState("");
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
      <button type="button" className="skill-primary" disabled={busy || !selected} onClick={() => request({ op: "share", target_session_id: selected })}>
        <Share2 size={14} />{t("skills.merge")}
      </button>
    </footer>
  </>;
}

export function SkillButton(props: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const state = useSkillCatalog(props, open);
  const { count } = state;
  const label = count > 0 ? `${t("skills.title")} · ${t("skills.count", { count })}` : t("skills.title");
  return <>
    <button type="button" className="icon-button skills-button" title={label} aria-label={label}
      aria-haspopup="dialog" aria-expanded={open} disabled={!props.sessionId}
      onClick={() => { props.onOpen(); setOpen(true); }}>
      <PackageOpen size={18} />
      {count > 0 && <span className="header-count-badge" aria-hidden="true">{count}</span>}
    </button>
    {open && <SkillPanel state={state} onClose={() => setOpen(false)} />}
  </>;
}

function SkillPanel(props: { state: ReturnType<typeof useSkillCatalog>; onClose: () => void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const [filter, setFilter] = useState("");
  const { catalog, detail, report, error, busy, directory, setDirectory, request, back } = props.state;
  const entries = catalog?.directories.flatMap(group => group.entries) ?? [];
  const query = filter.toLowerCase().trim();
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
        <h2 id="skill-title">{t(detail?.kind === "content" ? "skills.preview" : detail ? "skills.choose" : "skills.catalog")}</h2>
        {!detail && <>
          <button type="button" className="skill-icon" disabled={busy} title={t("skills.scan")} aria-label={t("skills.scan")} onClick={() => request({ op: "scan" })}><RefreshCw size={16} /></button>
          <button type="button" disabled={busy || !catalog} onClick={() => request({ op: "targets", offset: 0 })}><Share2 size={15} />{t("skills.share")}</button>
        </>}
        <button type="button" className="skill-icon" aria-label={t("common.close")} onClick={props.onClose}><X size={18} /></button>
      </header>
      {error && <p className="skill-error" role="alert">{t(error)}</p>}
      {report && <p className="skill-report" role="status"><Check size={16} />{t("skills.shared", { id: report.target_session_id, ...report.report })}</p>}
      {detail?.kind === "content" ? <>
        <code className="skill-path" dir="auto">{detail.path}</code>
        <pre className="skill-scroll skill-source" tabIndex={0}>{detail.text}</pre>
      </> : detail ? <ShareTargets key={detail.offset} page={detail} request={request} busy={busy} /> : <>
        <form onSubmit={event => { event.preventDefault(); if (directory.trim()) request({ op: "add_directory", path: directory }); }}>
          <input value={directory} maxLength={2048} disabled={busy} onChange={e => setDirectory(e.target.value)} placeholder={t("skills.placeholder")} aria-label={t("skills.placeholder")} />
          <button className="skill-primary" type="submit" disabled={busy || !directory.trim()}><FolderPlus size={15} />{t("skills.add")}</button>
        </form>
        <div className="skill-tools"><Search size={15} />
          <input type="search" value={filter} placeholder={t("skills.filter")} aria-label={t("skills.filter")} onChange={e => setFilter(e.target.value)} />
          <span aria-live="polite">{busy ? t("common.loading") : catalog && t("skills.count", { count: catalog.enabledNames.size })}</span>
        </div>
        <div className="skill-scroll" aria-busy={busy}>
          {catalog?.inactive.map(name => <div key={name} className="skill-inactive"><span>{t("skills.inactive", { name })}</span>
            <button type="button" disabled={busy} onClick={() => request({ op: "forget", name })}>{t("skills.forget")}</button></div>)}
          {!!catalog?.disabled.length && <details className="skill-off">
            <summary>{t("skills.disabledChoices", { count: catalog.disabled.length })}</summary>
            {catalog.disabled.map(name => <div key={name} className="skill-inactive"><span>{name}</span>
              <button type="button" disabled={busy} onClick={() => request({ op: "forget", name })}>{t("skills.forget")}</button></div>)}
          </details>}
          {catalog?.directories.length === 0 && <p>{t("skills.empty")}</p>}
          {catalog && query && !entries.some(item => `${item.name} ${item.description}`.toLowerCase().includes(query)) && <p>{t("skills.noMatches")}</p>}
          {catalog?.directories.map(root => <DirectoryGroup key={root.path} root={root} enabledNames={catalog.enabledNames} filter={query} request={request} busy={busy} />)}
        </div>
      </>}
    </div>
  </dialog>, document.body);
}
