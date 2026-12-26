import { createContext, use, useEffect, useRef, useState } from "react";
import { t, useT } from "./i18n";

type UpgradePhase =
  | { phase: "idle" }
  | { phase: "checking" }
  | { phase: "no_update"; current_version: string }
  | { phase: "update_available"; current_version: string; remote_version: string }
  | { phase: "downloading"; remote_version: string; percent: number }
  | { phase: "verifying"; remote_version: string }
  | { phase: "staging"; remote_version: string }
  | { phase: "applying"; remote_version: string }
  | { phase: "pending_restart"; current_version: string; pending_version: string }
  | { phase: "failed"; error: string };

type UpgradeStatus = { phase: UpgradePhase; current_version: string };

// Remote release tags carry a leading "v" (e.g. "v3.0.1") while Host-side
// current versions are bare; templates render their own "v" prefix, so
// normalize every version to bare form at the display boundary to avoid a
// doubled prefix ("vv3.0.1").
function bareVersion(version: string): string {
  return version.startsWith("v") || version.startsWith("V") ? version.slice(1) : version;
}

function upgradeUrl(path: string, token: string): string {
  const query = token ? `?token=${encodeURIComponent(token)}` : "";
  return `/api/upgrade/${path}${query}`;
}

export function hasConfirmedUpdate(status: UpgradeStatus | null) {
  const phase = status?.phase;
  return phase?.phase === "update_available" && typeof phase.remote_version === "string"
    && !!bareVersion(phase.remote_version.trim()) && !!status?.current_version
    && phase.current_version === status.current_version;
}

// One shared Host status reader. Outside About, take a snapshot on connect
// and foreground, then only follow an operation already in progress.
export function useUpgradeStatus(ready: boolean, about: boolean, token: string) {
  const [status, setStatus] = useState<UpgradeStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const [revision, refresh] = useState(0);
  const posting = useRef<AbortController | null>(null);
  // A POST belongs to the current connection. Stop waiting on disconnect;
  // only the successor's status can tell us what happened. Never replay it.
  useEffect(() => {
    setBusy(false);
    setError(false);
    setStatus(null);
    return () => {
      posting.current?.abort();
      posting.current = null;
    };
  }, [ready, token]);
  useEffect(() => {
    if (!ready || busy) {
      setStatus(null);
      return;
    }
    let failures = 0;
    let timer: number | undefined;
    let request: AbortController | undefined;
    const poll = async () => {
      window.clearTimeout(timer);
      request?.abort();
      const controller = new AbortController();
      request = controller;
      let data: UpgradeStatus | null = null;
      try {
        const response = await fetch(upgradeUrl("status", token), {
          cache: "no-store", signal: AbortSignal.any([controller.signal, AbortSignal.timeout(10000)]),
        });
        if (response.ok) data = await response.json();
      } catch { /* Unknown is never evidence of a new version. */ }
      if (controller.signal.aborted) return;
      if (!data?.phase?.phase || !data.current_version) {
        setStatus(null);
        // Retry only the local status read, never a release check or apply.
        if (failures < 3) timer = window.setTimeout(poll, 800 * 2 ** failures++);
        else if (about) timer = window.setTimeout(poll, 5000);
        return;
      }
      failures = 0;
      setStatus(data);
      const phase = data?.phase?.phase;
      const active = phase && ["checking", "downloading", "verifying", "staging", "applying"].includes(phase);
      if (active || about) timer = window.setTimeout(poll, active ? 800 : 5000);
    };
    const foreground = () => { if (!document.hidden) { failures = 0; void poll(); } };
    void poll();
    document.addEventListener("visibilitychange", foreground);
    return () => {
      document.removeEventListener("visibilitychange", foreground);
      request?.abort();
      window.clearTimeout(timer);
    };
  }, [ready, about, busy, revision, token]);

  const submit = async (path: "check" | "apply") => {
    if (!ready || posting.current) return;
    const controller = new AbortController();
    posting.current = controller;
    setBusy(true);
    setError(false);
    try {
      const response = await fetch(upgradeUrl(path, token), { method: "POST", signal: AbortSignal.any([controller.signal, AbortSignal.timeout(10000)]) });
      if (posting.current === controller) setError(!response.ok);
    } catch {
      if (posting.current === controller) setError(true);
    } finally {
      if (posting.current === controller) {
        posting.current = null;
        setBusy(false);
        refresh(value => value + 1);
      }
    }
  };
  return { status: ready ? status : null, busy: busy || !ready, error, submit };
}

export const UpgradeContext = createContext<ReturnType<typeof useUpgradeStatus> | null>(null);

export function SelfUpgradeSetting() {
  useT();
  const { status, busy, error, submit } = use(UpgradeContext)!;
  const onCheck = () => submit("check");
  const onApply = () => submit("apply");
  const phase = status?.phase;
  const phaseName = phase?.phase;
  const currentVersion = status?.current_version ?? "";
  const busyPhase =
    phaseName === "checking" ||
    phaseName === "downloading" ||
    phaseName === "verifying" ||
    phaseName === "staging" ||
    phaseName === "applying";

  return (
    <section className="settings-group system-upgrade-card">
      <div className="settings-group-heading">
        <div>
          <strong>{t("system.upgradeTitle")}</strong>
          <p>{t("system.upgradeDesc")}</p>
        </div>
        {currentVersion && <span className="system-upgrade-version">v{currentVersion}</span>}
      </div>
      <div className="system-upgrade-body">
        {error && phaseName !== "failed" && <span role="alert">{t("system.upgradeRequestFailed")}</span>}
        {!phase && !error && <span role="status">{t("system.upgradeWaiting")}</span>}
        {phaseName === "idle" && (
          <button
            type="button"
            className="system-upgrade-button"
            onClick={onCheck}
            disabled={busy}
          >
            {t("system.upgradeCheck")}
          </button>
        )}
        {phaseName === "checking" && (
          <span className="system-upgrade-status" role="status" aria-live="polite">
            {t("system.upgradeChecking")}
          </span>
        )}
        {phaseName === "no_update" && (
          <div className="system-upgrade-status ok" role="status" aria-live="polite">
            <span>{t("system.upgradeUpToDate", { version: currentVersion })}</span>
            <button
              type="button"
              className="system-upgrade-button"
              onClick={onCheck}
              disabled={busy}
            >
              {t("system.upgradeRecheck")}
            </button>
          </div>
        )}
        {phaseName === "update_available" && (
          <div className="system-upgrade-status" role="status" aria-live="polite">
            <span>
              {t("system.upgradeAvailable", {
                current: currentVersion,
                next: bareVersion(phase.remote_version),
              })}
            </span>
            <button
              type="button"
              className="system-upgrade-button primary"
              onClick={onApply}
              disabled={busy}
            >
              {t("system.upgradeApply")}
            </button>
          </div>
        )}
        {phaseName === "downloading" && (
          <div className="system-upgrade-status" role="status" aria-live="polite">
            <span>
              {t("system.upgradeDownloading", { version: bareVersion(phase.remote_version) })}
            </span>
            <span className="system-upgrade-progress">
              <span style={{ width: `${Math.min(100, Math.max(0, phase.percent))}%` }} />
            </span>
            <span className="system-upgrade-percent">{phase.percent}%</span>
          </div>
        )}
        {(phaseName === "verifying" || phaseName === "staging" || phaseName === "applying") && (
          <span className="system-upgrade-status" role="status" aria-live="polite">
            {phaseName === "verifying"
              ? t("system.upgradeVerifying")
              : phaseName === "staging"
                ? t("system.upgradeStaging")
                : t("system.upgradeApplying")}
          </span>
        )}
        {phaseName === "pending_restart" && (
          <div className="system-upgrade-status ok" role="status" aria-live="polite">
            <span>
              {t("system.upgradePendingRestart", { version: bareVersion(phase.pending_version) })}
            </span>
          </div>
        )}
        {phaseName === "failed" && (
          <div className="system-upgrade-status error" role="alert">
            <span>{t("system.upgradeFailed")}</span>
            <code className="system-upgrade-error">{phase.error}</code>
            <button
              type="button"
              className="system-upgrade-button"
              onClick={onCheck}
              disabled={busy}
            >
              {t("system.upgradeRecheck")}
            </button>
          </div>
        )}
        {busyPhase && <span className="system-setting-status">{t("system.saving")}</span>}
      </div>
    </section>
  );
}
