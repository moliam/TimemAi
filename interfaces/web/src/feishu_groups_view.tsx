import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import {
  FEISHU_GROUP_LIMIT, FEISHU_GROUP_SCAN_MS, FEISHU_GROUP_SCAN_PAGE_LIMIT,
  groupListMessageKey, groupSelectionState, listFeishuGroups,
  type FeishuGroupListFailure,
} from "./external_access";
import { useT } from "./i18n";

type Scan = {
  groups: Map<string, string>;
  cursor: string | null;
  visited: Set<string | null>;
  status: "loading" | "complete" | "paused" | "failed" | "incomplete";
  error?: FeishuGroupListFailure;
};
const newScan = (): Scan => ({ groups: new Map(), cursor: null, visited: new Set(), status: "loading" });

/** One read-only discovery for this binding/view. Resume and ordinary retry
 * continue at the same cursor. The only usable All cohort is a validated
 * chain that actually reached its end; no cap, pause, or error counts. */
function useGroupScan(sessionId: string, profile: string) {
  const [scan, setScan] = useState(newScan);
  const controller = useRef<AbortController | null>(null);
  const run = async (starting: Scan) => {
    controller.current?.abort();
    const current = new AbortController();
    controller.current = current;
    const budget = AbortSignal.timeout(FEISHU_GROUP_SCAN_MS);
    let page: Scan = { ...starting, status: "loading", error: undefined };
    setScan(page);
    while (true) {
      const result = await listFeishuGroups(sessionId, profile, page.cursor,
        AbortSignal.any([current.signal, budget, AbortSignal.timeout(20_000)]));
      if (current.signal.aborted) return;
      if (budget.aborted) { setScan({ ...page, status: "incomplete" }); return; }
      if (result.status === "failed") {
        setScan({ ...page, status: result.code === "malformed" ? "incomplete" : "failed", error: result.code });
        return;
      }
      const next = result.page.next_page_token ?? null;
      const visited = new Set(page.visited).add(page.cursor);
      // A repeated page/ID is not a proof of a complete cohort (e.g. the bot's
      // membership changed during pagination). Do not consume that page.
      if ((next !== null && visited.has(next)) || result.page.groups.some(group => page.groups.has(group.chat_id))) {
        setScan({ ...page, status: "incomplete" }); return;
      }
      const found = new Map(page.groups);
      for (const { chat_id, name } of result.page.groups) found.set(chat_id, name || chat_id);
      page = { groups: found, cursor: next, visited, status: next === null ? "complete" : visited.size >= FEISHU_GROUP_SCAN_PAGE_LIMIT ? "incomplete" : "loading" };
      setScan(page);
      if (page.status !== "loading") return;
    }
  };
  useEffect(() => {
    void run(newScan());
    return () => controller.current?.abort();
  }, [sessionId, profile]); // eslint-disable-line react-hooks/exhaustive-deps
  return {
    scan,
    pause: () => {
      controller.current?.abort();
      setScan(current => current.status === "loading" ? { ...current, status: "paused" } : current);
    },
    resume: () => void run(scan),
    restart: () => void run(newScan()),
  };
}

type Props = {
  sessionId: string;
  profile: string;
  multi: boolean;
  groups: ReadonlyMap<string, string>;
  confirmed: boolean;
  addsGroups: boolean;
  onChange: (groups: Map<string, string>) => void;
  onConfirm: (confirmed: boolean) => void;
  actionLabel: string;
  canAct: boolean;
  refreshing: boolean;
  error?: string;
  onAction: () => void;
};

export function FeishuGroupsView({ sessionId, profile, multi, groups, confirmed, addsGroups, onChange, onConfirm, actionLabel, canAct, refreshing, error, onAction }: Props) {
  const t = useT();
  const { scan, pause, resume, restart } = useGroupScan(sessionId, profile);
  const [query, setQuery] = useState("");
  const [selectedOnly, setSelectedOnly] = useState(false);
  const [showIds, setShowIds] = useState(false);
  const search = useRef<HTMLInputElement>(null);
  const allInput = useRef<HTMLInputElement>(null);
  const ids = useId();
  const complete = scan.status === "complete";
  const { all, mixed, canToggle, wouldSelect } = groupSelectionState(groups, scan.groups, complete);
  useLayoutEffect(() => { if (allInput.current) allInput.current.indeterminate = mixed; }, [multi, mixed]);
  const limit = multi ? FEISHU_GROUP_LIMIT : 1;
  const filter = query.trim().toLowerCase();
  const matches = ([id, name]: [string, string]) => !filter || name.toLowerCase().includes(filter) || id.toLowerCase().includes(filter);
  const missing = [...groups].filter(([id]) => !scan.groups.has(id)).filter(matches);
  const available = [...scan.groups].filter(entry => !selectedOnly || groups.has(entry[0])).filter(matches);
  const nameCounts = new Map<string, number>();
  for (const name of new Map([...groups, ...scan.groups]).values()) {
    nameCounts.set(name, (nameCounts.get(name) ?? 0) + 1);
  }
  const changeOne = (id: string, name: string) => {
    const next = new Map(groups);
    if (next.has(id)) {
      next.delete(id);
      if (selectedOnly || !scan.groups.has(id)) search.current?.focus({ preventScroll: true });
    }
    else if (!multi) { next.clear(); next.set(id, name); }
    else if (next.size < limit) next.set(id, name);
    else return;
    onChange(next);
  };
  const changeAll = () => {
    if (!canToggle) return;
    onChange(all ? new Map() : new Map([...groups, ...scan.groups]));
  };
  const row = ([id, name]: [string, string]) => <li key={id}>
    <label className="external-access-group-check">
      <input type="checkbox" value={id} checked={groups.has(id)} disabled={multi && !groups.has(id) && groups.size >= limit} onChange={() => changeOne(id, name)} />
      <span><span dir="auto">{name}</span>{name !== id && (showIds || (nameCounts.get(name) ?? 0) > 1) && <small dir="ltr">{id}</small>}</span>
    </label>
  </li>;
  return <>
    <div className="external-access-group-tools" inert={refreshing}>
      <input ref={search} type="search" autoComplete="off" aria-label={t("externalAccess.feishuGroupsSearch")} placeholder={t("externalAccess.feishuGroupsSearch")}
        value={query} onChange={event => setQuery(event.target.value)} />
      <div className="external-access-group-filter">
        {multi && <label className="external-access-group-check"><input type="checkbox" ref={allInput} checked={all} disabled={!canToggle}
          aria-describedby={`${ids}-all-hint`} onChange={changeAll} data-testid="feishu-group-all" />{t("externalAccess.feishuGroupsAll")}</label>}
        <label className="external-access-group-check"><input type="checkbox" checked={selectedOnly} onChange={event => setSelectedOnly(event.target.checked)} />{t("externalAccess.feishuGroupsSelectedOnly")}</label>
        <span role="status" data-testid="feishu-group-count">{t("externalAccess.feishuGroupsSelectedCount", { count: groups.size })}</span>
        <button type="button" className="external-access-group-ids" aria-pressed={showIds} onClick={() => setShowIds(value => !value)}>{t("externalAccess.feishuGroupsShowIds")}</button>
      </div>
      {multi && <span className="sr-only" id={`${ids}-all-hint`}>{t(!complete ? "externalAccess.feishuGroupsAllIncomplete" : all
        ? "externalAccess.feishuGroupsClearAll" : "externalAccess.feishuGroupsAllHint")}</span>}
      {multi && (groups.size >= limit || (complete && !all && wouldSelect > limit)) && <p className="external-access-hint" role="status">
        {t(groups.size >= limit ? "externalAccess.feishuGroupsAtLimit" : "externalAccess.feishuGroupsAllLimit", { limit })}
      </p>}
    </div>
    <div className="external-access-groups-scroll" inert={refreshing} data-testid="feishu-groups-scroll">
      <div className="external-access-group-progress">
        {scan.status === "loading" && <><p role="status">{t("externalAccess.feishuGroupsLoading", { count: scan.groups.size })}</p><button type="button" className="secondary" onClick={() => { search.current?.focus({ preventScroll: true }); pause(); }}>{t("externalAccess.feishuGroupsPause")}</button></>}
        {scan.status === "paused" && <><p role="status">{t("externalAccess.feishuGroupsPaused")}</p><button type="button" className="secondary" onClick={() => { search.current?.focus({ preventScroll: true }); resume(); }}>{t("externalAccess.feishuGroupsResume")}</button></>}
        {scan.status === "failed" && <><p role="alert">{t(groupListMessageKey(scan.error ?? "http"))}</p><button type="button" className="secondary" onClick={() => { search.current?.focus({ preventScroll: true }); resume(); }}>{t("common.retry")}</button></>}
        {scan.status === "incomplete" && <><p role="alert">{t("externalAccess.feishuGroupScanIncomplete")}</p><button type="button" className="secondary" onClick={() => { search.current?.focus({ preventScroll: true }); restart(); }}>{t("externalAccess.feishuGroupsRestart")}</button></>}
      </div>
      {missing.length > 0 && <section aria-labelledby={`${ids}-missing`}>
        <h3 id={`${ids}-missing`}>{t("externalAccess.feishuGroupsOutsideList")}</h3>
        <ul className="external-access-group-items">{missing.map(row)}</ul>
      </section>}
      {available.length > 0 && <section aria-labelledby={`${ids}-available`}>
        <h3 className="sr-only" id={`${ids}-available`}>{t(selectedOnly ? "externalAccess.feishuGroupsSelectedOnly" : "externalAccess.feishuGroupsAvailable")}</h3>
        <ul className="external-access-group-items">{available.map(row)}</ul>
      </section>}
      {!available.length && !missing.length && (complete || filter || selectedOnly) && <p className="external-access-hint" role="status">
        {t(filter ? "externalAccess.feishuGroupsNoMatches" : selectedOnly ? "externalAccess.feishuGroupsNoSelected" : "externalAccess.feishuGroupListEmpty")}
      </p>}
    </div>
    <footer className="external-access-actions external-access-group-actions">
      {addsGroups && !refreshing && <div className="external-access-group-risk" data-testid="feishu-group-risk">
        <p id={`${ids}-risk`}>{t("externalAccess.feishuGroupsRisk")}</p>
        <label className="external-access-group-check"><input type="checkbox" checked={confirmed} aria-describedby={`${ids}-risk`}
          onChange={event => onConfirm(event.target.checked)} />{t("externalAccess.feishuGroupsConfirm")}</label>
      </div>}
      {error && <p className="external-access-error" role="alert">{error}</p>}
      <button type="button" className="primary" data-refresh={refreshing || undefined} disabled={!canAct} onClick={onAction}>{actionLabel}</button>
    </footer>
  </>;
}
