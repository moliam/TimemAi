/** MEM self-rescue presentation: the quarantine banner and the workspace
 * reset dialog. The Host alone decides what was quarantined and validates a
 * reset; this module renders its verdict, collects an explicit confirmation
 * and emits intent. Nothing here reads, normalizes or judges paths. */
import { Check, Copy, TriangleAlert, X } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import type { MemDiagnosticItem, MemSpaceInfo } from "./protocol";
import { useT, type StringKey, type TFunction } from "./i18n";

const COPY_RESET_MS = 1500;

/** A redacted diagnostics document: verdict, quarantined files, build and
 * space name. Paths are the user's own and allowed; no file content, token
 * or conversation ever enters it. */
export function buildDiagnosticsDocument(input: {
  memStatus: string;
  items: MemDiagnosticItem[];
  version: string;
  space: string;
  now?: Date;
}): string {
  const { memStatus, items, version, space } = input;
  return JSON.stringify({
    kind: "timem-mem-diagnostic",
    generated_at: (input.now ?? new Date()).toISOString(),
    timem_version: version,
    space,
    mem_status: memStatus,
    quarantined: items.map(({ kind, file, backup_path, message }) => ({ kind, file, backup_path, message })),
  }, null, 2);
}

async function copyText(text: string): Promise<boolean> {
  if (navigator.clipboard?.writeText) {
    try { await navigator.clipboard.writeText(text); return true; } catch { /* fall through */ }
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    return ok;
  } catch {
    return false;
  }
}

const KIND_KEYS: Record<string, StringKey> = {
  session_record: "memRescue.fileKindSessionRecord",
  session_index: "memRescue.fileKindSessionIndex",
  session_groups: "memRescue.fileKindSessionGroups",
  mem_settings: "memRescue.fileKindMemSettings",
  temporary_maintenance: "memRescue.fileKindTemporaryMaintenance",
  model_endpoints: "memRescue.fileKindModelEndpoints",
  mcp_config: "memRescue.fileKindMcpConfig",
  role_library: "memRescue.fileKindRoleLibrary",
  message_queue: "memRescue.fileKindMessageQueue",
};

/** A kind the catalog does not know (a newer Host) reads as generic "data"
    rather than leaking its raw identifier into the sentence. */
function kindLabel(t: TFunction, kind: string): string {
  return t(KIND_KEYS[kind] ?? "memRescue.unknownKind");
}

/** The top banner: shown whenever the Host quarantined anything, in the `ok`
 * state too. Dismissing is the parent's flag (per connection): every hello
 * resets it, so a same-document reconnect whose hello still lists files shows
 * the banner again. The interface stays fully usable. */
export function MemDiagnosticBanner({ items, memStatus, confirmName, version, space, runningSessionCount, refusal = null, pending = false, onHide, onSwitch, onReset }: {
  items: MemDiagnosticItem[];
  memStatus: string;
  /** The Host's `mem_reset_confirm_name`, verbatim; `null` when the Host
      did not project it (older Host) — the reset is then refused, not guessed. */
  confirmName: string | null;
  version: string;
  space: string;
  runningSessionCount: number;
  refusal?: MemResetDialogProps["refusal"];
  pending?: boolean;
  onHide: () => void;
  onSwitch: () => void;
  onReset: (input: { confirm: string; stopRunning: boolean }) => void;
}) {
  const t = useT();
  const [detailsOpen, setDetailsOpen] = useState(items.length <= 3);
  const [resetOpen, setResetOpen] = useState(false);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);
  const titleId = useId();
  const folder = confirmName;
  useEffect(() => { setDetailsOpen(items.length <= 3); }, [items.length]);
  const copy = (path: string) => {
    void copyText(path).then((ok) => {
      if (!ok) return;
      setCopiedPath(path);
      window.setTimeout(() => setCopiedPath((current) => (current === path ? null : current)), COPY_RESET_MS);
    });
  };
  const download = () => {
    const blob = new Blob([buildDiagnosticsDocument({ memStatus, items, version, space })], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `timem-mem-diagnostic-${new Date().toISOString().replace(/[:.]/g, "-")}.json`;
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
  return (
    <>
      <section className="mem-diagnostic-banner" role="status" aria-labelledby={titleId} data-testid="mem-diagnostic-banner">
        <div className="mem-diagnostic-head">
          <TriangleAlert size={16} aria-hidden="true" />
          <div className="mem-diagnostic-lead">
            <strong id={titleId}>{t("memRescue.bannerTitle")}</strong>
            <span>{t("memRescue.bannerLead")}</span>
          </div>
          <button type="button" className="mem-diagnostic-details-toggle" aria-expanded={detailsOpen} onClick={() => setDetailsOpen((open) => !open)}>
            {detailsOpen ? t("memRescue.hideDetails") : t("memRescue.details", { count: items.length })}
          </button>
          <button type="button" className="icon-button" title={t("memRescue.hide")} aria-label={t("memRescue.hide")} onClick={onHide}>
            <X size={16} />
          </button>
        </div>
        {detailsOpen && (
          <ul className="mem-diagnostic-items">
            {items.map((item, index) => (
              <li key={`${item.file}:${index}`}>
                <div className="mem-diagnostic-item-head">
                  <span className="mem-diagnostic-kind">{kindLabel(t, item.kind)}</span>
                  <code className="mem-diagnostic-file" title={item.file}>{item.file}</code>
                </div>
                <div className="mem-diagnostic-backup">
                  <span>{t("memRescue.backupLabel")}</span>
                  {item.backup_path === null ? (
                    <span>{t("memRescue.noBackup")}</span>
                  ) : (
                    <>
                      <code className="mem-diagnostic-path">{item.backup_path}</code>
                      <button type="button" className="mem-diagnostic-copy" onClick={() => copy(item.backup_path ?? "")} aria-label={t("memRescue.copy")}>
                        {copiedPath === item.backup_path ? <Check size={13} /> : <Copy size={13} />}
                        {copiedPath === item.backup_path ? t("memRescue.copied") : t("memRescue.copy")}
                      </button>
                    </>
                  )}
                </div>
                {item.message && <p className="mem-diagnostic-message">{item.message}</p>}
              </li>
            ))}
          </ul>
        )}
        <div className="mem-diagnostic-actions">
          <button type="button" className="danger" onClick={() => setResetOpen(true)}>{t("memRescue.reset")}</button>
          <button type="button" className="secondary" onClick={onSwitch}>{t("memRescue.switch")}</button>
          <button type="button" className="secondary" onClick={download}>{t("memRescue.download")}</button>
        </div>
        <p className="mem-diagnostic-reset-lead">{t("memRescue.resetLead")}</p>
      </section>
      {resetOpen && (
        <MemResetDialog
          folder={folder}
          runningSessionCount={runningSessionCount}
          refusal={refusal}
          pending={pending}
          onClose={() => setResetOpen(false)}
          onSubmit={onReset}
        />
      )}
    </>
  );
}

export type MemResetDialogProps = {
  folder: string | null;
  runningSessionCount: number;
  /** Host refusals for the last submission: `mismatch` keeps the typed name,
   * `active` asks for the stop-running confirmation. */
  refusal?: "mismatch" | "active" | null;
  pending?: boolean;
  onClose: () => void;
  onSubmit: (input: { confirm: string; stopRunning: boolean }) => void;
};

/** The destructive boundary: the user types the folder name exactly as the
 * Host will compare it. Cancel holds the default focus and Enter never
 * confirms; a refusal keeps the typed text so it can be corrected. */
export function MemResetDialog({ folder, runningSessionCount, refusal = null, pending = false, onClose, onSubmit }: MemResetDialogProps) {
  const t = useT();
  const [typed, setTyped] = useState("");
  const [stopRunning, setStopRunning] = useState(false);
  const titleId = useId();
  const leadId = useId();
  const errorId = useId();
  const hintId = useId();
  const cancelButton = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => { cancelButton.current?.focus(); }, []);
  useEffect(() => { if (refusal === "mismatch") inputRef.current?.focus(); }, [refusal]);
  const exact = folder !== null && typed === folder;
  const needsStop = runningSessionCount > 0 || refusal === "active";
  const close = () => { if (!pending) onClose(); };
  const submit = () => {
    if (pending || !exact) return;
    if (needsStop && !stopRunning) { inputRef.current?.focus(); return; }
    onSubmit({ confirm: typed, stopRunning: needsStop && stopRunning });
  };
  return (
    <div className="modal-backdrop" role="presentation" onClick={close}>
      <section
        className="decision-modal mem-reset-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={leadId}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); }
          // Enter inside the dialog never confirms a destructive reset.
          if (event.key === "Enter") event.preventDefault();
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">MEM RESET</span>
            <h2 id={titleId}>{t("memRescue.reset")}</h2>
          </div>
          <button type="button" className="icon-button" disabled={pending} title={t("common.cancel")} aria-label={t("common.cancel")} onClick={close}>
            <X size={16} />
          </button>
        </div>
        <p id={leadId}>{t("memRescue.resetLead")}</p>
        <label className="settings-field">
          <span>{t("memRescue.workspaceName")}</span>
          <strong className="mem-reset-folder" data-testid="mem-reset-folder">{folder ?? t("memRescue.confirmNameUnavailable")}</strong>
          <input
            ref={inputRef}
            value={typed}
            disabled={pending || folder === null}
            spellCheck={false}
            autoComplete="off"
            aria-invalid={refusal === "mismatch" || undefined}
            aria-describedby={refusal ? `${errorId} ${hintId}` : `${leadId} ${hintId}`}
            onChange={(event) => setTyped(event.target.value)}
          />
          <small id={hintId}>{folder === null ? t("memRescue.confirmNameUnavailable") : t("memRescue.resetConfirmLead", { name: folder })}</small>
        </label>
        {needsStop && (
          <label className="mem-reset-stop">
            <input type="checkbox" checked={stopRunning} disabled={pending} onChange={(event) => setStopRunning(event.target.checked)} />
            <span>{t("memRescue.resetStopRunning")}</span>
          </label>
        )}
        {refusal === "mismatch" && <p id={errorId} className="session-delete-status" role="alert">{t("memRescue.resetMismatch")}</p>}
        {refusal === "active" && <p id={errorId} className="session-delete-status" role="alert">{t("memRescue.resetActive")}</p>}
        {pending && <p className="session-delete-status" role="status" aria-live="polite">{t("memRescue.resetPending")}</p>}
        <div className="decision-actions">
          <button ref={cancelButton} type="button" className="secondary" disabled={pending} onClick={close}>{t("common.cancel")}</button>
          <button type="button" className="danger" disabled={pending || !exact || (needsStop && !stopRunning)} onClick={submit}>
            {t("memRescue.resetConfirmAction")}
          </button>
        </div>
      </section>
    </div>
  );
}

/** The workspace picker fed by the Host's `mem_spaces_listed`: every space
 * is listed, unhealthy ones with the Host's reason, and any of them can be
 * chosen — switching into a broken one is how the user reaches its banner. */
export function MemSpacesDialog({ spaces, loading, error, onClose, onPick }: {
  spaces: MemSpaceInfo[] | null;
  loading: boolean;
  error: string | null;
  onClose: () => void;
  onPick: (path: string) => void;
}) {
  const t = useT();
  const titleId = useId();
  const close = () => { if (!loading) onClose(); };
  return (
    <div className="modal-backdrop" role="presentation" onClick={close}>
      <section
        className="decision-modal mem-spaces-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); }
        }}
      >
        <div className="modal-titlebar">
          <div>
            <span className="eyebrow">MEM SWITCH</span>
            <h2 id={titleId}>{t("memRescue.switch")}</h2>
          </div>
          <button type="button" className="icon-button" disabled={loading} title={t("common.cancel")} aria-label={t("common.cancel")} onClick={close}>
            <X size={16} />
          </button>
        </div>
        {loading && spaces === null && <p className="session-delete-status" role="status">{t("memRescue.spacesLoading")}</p>}
        {error && <p className="session-delete-status" role="alert">{error}</p>}
        {spaces !== null && spaces.length === 0 && !error && <p>{t("memRescue.spacesEmpty")}</p>}
        {spaces !== null && spaces.length > 0 && (
          <ul className="mem-spaces-list">
            {spaces.map((space) => (
              <li key={space.path}>
                <button
                  type="button"
                  className="mem-space-row"
                  disabled={space.current || loading}
                  aria-current={space.current ? "true" : undefined}
                  title={space.path}
                  onClick={() => onPick(space.path)}
                >
                  <span className="mem-space-name">{space.name}</span>
                  <code className="mem-space-path">{space.path}</code>
                  {space.current && <span className="mem-space-current">{t("memRescue.spaceCurrent")}</span>}
                  {!space.healthy && <span className="mem-space-unhealthy">{t("memRescue.unhealthy", { reason: space.reason ?? "" })}</span>}
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="mem-switch-alternative">{t("memRescue.spacesHint")}</p>
        <div className="decision-actions">
          <button type="button" className="secondary" disabled={loading} onClick={close}>{t("common.cancel")}</button>
        </div>
      </section>
    </div>
  );
}
