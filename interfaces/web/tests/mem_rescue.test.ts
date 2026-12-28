import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { buildDiagnosticsDocument } from "../src/mem_rescue";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";

const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const rescue = readFileSync(new URL("../src/mem_rescue.tsx", import.meta.url), "utf8");
const protocol = readFileSync(new URL("../src/protocol.ts", import.meta.url), "utf8");

const item = {
  kind: "session_groups",
  file: "/home/u/.timem/mem/spaces/a/session_groups.json",
  backup_path: "/home/u/.timem/mem/spaces/a/session_groups.json.corrupt-backup-20261228-141500",
  message: "session_groups_parse_failed",
};

describe("diagnostics document", () => {
  it("carries the verdict and the quarantined files only — no content, token or conversation", () => {
    const doc = JSON.parse(buildDiagnosticsDocument({
      memStatus: "degraded", items: [item], version: "1.2.3", space: "a", now: new Date("2026-12-28T14:15:00Z"),
    }));
    expect(doc).toEqual({
      kind: "timem-mem-diagnostic",
      generated_at: "2026-12-28T14:15:00.000Z",
      timem_version: "1.2.3",
      space: "a",
      mem_status: "degraded",
      quarantined: [{ kind: item.kind, file: item.file, backup_path: item.backup_path, message: item.message }],
    });
    // Extra fields on an item never leak into the export.
    const extra = JSON.parse(buildDiagnosticsDocument({
      memStatus: "ok", items: [{ ...item, content: "SECRET", token: "abc" } as never], version: "v", space: "s",
    }));
    expect(JSON.stringify(extra)).not.toMatch(/SECRET|abc/);
    expect(extra.mem_status).toBe("ok");
  });
});

describe("banner and dialogs (source wiring)", () => {
  it("shows the banner whenever the Host lists quarantined files; hide is per connection and resets on hello", () => {
    expect(main).toContain("const memDiagnostic = server?.mem_diagnostic ?? [];");
    expect(main).toContain("const showMemDiagnosticBanner = memDiagnostic.length > 0 && !memDiagnosticHidden;");
    expect(main).toContain("onHide={() => setMemDiagnosticHidden(true)}");
    // Hide is per connection: every authoritative hello resets the flag, so
    // a same-document reconnect whose hello still lists files shows the
    // banner again; an empty list keeps it away through the derived condition.
    const clearAll = main.indexOf("const clearAllPendingCommands = useCallback(() => {");
    const helloReset = main.slice(clearAll, main.indexOf("}, [", clearAll));
    expect(helloReset).toContain("setMemDiagnosticHidden(false);");
    expect(main.match(/setMemDiagnosticHidden\(false\)/g)?.length).toBe(1);
    // Nothing keys the banner off `mem_status` alone: an `ok` start with
    // isolated endpoint/MCP/role files still shows it.
    const mount = main.slice(main.indexOf("{showMemDiagnosticBanner && server && ("), main.indexOf("{memSpacesOpen && ("));
    expect(mount).not.toMatch(/mem_status === "degraded" \?|mem_status === "ok" \?|&& server\.mem_status/);
    expect(rescue).toContain("const [detailsOpen, setDetailsOpen] = useState(items.length <= 3);");
    // The banner holds no hide state of its own: the flag lives in the parent
    // so a hello can reset it; the button only reports the intent.
    expect(rescue).not.toMatch(/\[hidden, setHidden\]|if \(hidden\) return null/);
    expect(rescue).toContain("onClick={onHide}");
    const banner = rescue.slice(rescue.indexOf("export function MemDiagnosticBanner("), rescue.indexOf("export type MemResetDialogProps"));
    expect(banner).toContain('role="status"');
    // The banner announces, it does not interrupt; only a refusal inside the
    // reset dialog is an alert.
    expect(banner).not.toMatch(/role="alert"/);
  });

  it("sends the Host's exact reset command and maps its refusals without clearing the typed name", () => {
    expect(protocol).toContain('| { type: "mem_reset"; confirm: string; stop_running?: boolean }');
    expect(main).toContain('sendCommand({ type: "mem_reset", confirm, ...(stopRunning ? { stop_running: true } : {}) })');
    expect(main).toContain('if (event.error === "mem_reset_confirm_mismatch") setMemResetRefusal("mismatch");');
    expect(main).toContain('else if (event.error === "mem_switch_active_sessions_confirmation_required") setMemResetRefusal("active");');
    // A refusal keeps the dialog open; only the Host's success path (a fresh
    // Hello after the in-place reload) ends the pending state.
    expect(main).toContain("setPendingMemReset(false);");
    expect(rescue).toContain('refusal={refusal}');
    expect(rescue).toContain("onChange={(event) => setTyped(event.target.value)}");
    expect(rescue).not.toMatch(/refusal === "mismatch"[\s\S]{0,200}setTyped\(""/);
  });

  it("shows the Host's confirmation name verbatim and never derives it from a path", () => {
    // A POSIX folder may legally hold a backslash: the Host projects the
    // exact `file_name()` and the client echoes it, no basename splitting.
    expect(rescue).not.toMatch(/workspaceFolderName|lastIndexOf\("\/"\)|lastIndexOf\("\\"\)/);
    expect(protocol).toContain("mem_reset_confirm_name?: string;");
    expect(main).toContain("confirmName={server.mem_reset_confirm_name ?? null}");
    const dialog = rescue.slice(rescue.indexOf("export function MemResetDialog("), rescue.indexOf("/** The workspace picker"));
    expect(dialog).toContain("const exact = folder !== null && typed === folder;");
    // Fail closed: without the Host's name the input and the action stay disabled.
    expect(dialog).toContain("disabled={pending || folder === null}");
    expect(dialog).toContain("disabled={pending || !exact || (needsStop && !stopRunning)}");
    expect(dialog).toContain('folder ?? t("memRescue.confirmNameUnavailable")');
    expect(zh.memRescue.confirmNameUnavailable).toContain("无法从 Timem 获取工作区名称");
    expect(en.memRescue.confirmNameUnavailable).toContain("unavailable from Timem");
  });

  it("never confirms a reset on Enter, defaults focus to Cancel and requires the exact folder name", () => {
    const dialog = rescue.slice(rescue.indexOf("export function MemResetDialog("), rescue.indexOf("/** The workspace picker"));
    expect(dialog).toContain("if (event.key === \"Enter\") event.preventDefault();");
    expect(dialog).toContain("useEffect(() => { cancelButton.current?.focus(); }, []);");
    expect(dialog).toContain("const exact = folder !== null && typed === folder;");
    expect(dialog).toContain("disabled={pending || !exact || (needsStop && !stopRunning)}");
    expect(dialog).toContain("if (needsStop && !stopRunning) { inputRef.current?.focus(); return; }");
    expect(dialog).toContain("onSubmit({ confirm: typed, stopRunning: needsStop && stopRunning });");
    // The folder name is shown as text; the input never starts pre-filled.
    expect(dialog).toContain('const [typed, setTyped] = useState("");');
    expect(dialog).not.toMatch(/defaultValue=\{folder\}|value=\{folder\}/);
  });

  it("lists every workspace through the Host and switches through the existing confirmed path", () => {
    expect(protocol).toContain('| { type: "mem_spaces_list" }');
    expect(protocol).toContain('| { type: "mem_spaces_listed"; spaces: MemSpaceInfo[]; error?: string }');
    expect(protocol).toContain("  healthy: boolean;\n  reason: string | null;\n  current: boolean;");
    expect(main).toContain('if (!sendCommand({ type: "mem_spaces_list" })) setMemSpacesLoading(false);');
    expect(main).toContain('if (event.type === "mem_spaces_listed") {');
    expect(main).toContain("onPick={(path) => { setMemSpacesOpen(false); switchMemWorkspace(path); }}");
    const picker = rescue.slice(rescue.indexOf("export function MemSpacesDialog("));
    // Unhealthy workspaces stay selectable; only the current one is disabled.
    expect(picker).toContain("disabled={space.current || loading}");
    expect(picker).not.toMatch(/disabled=\{[^}]*healthy/);
    expect(picker).toContain('t("memRescue.unhealthy", { reason: space.reason ?? "" })');
  });

  it("keeps the Host-side boundary: no path normalization or self-judgement in the interface", () => {
    for (const source of [main.slice(main.indexOf("const memDiagnostic = server?.mem_diagnostic"), main.indexOf("const sessionInteractionLockState")), rescue]) {
      expect(source).not.toMatch(/normalize\(|resolve\(|\.toLowerCase\(\)|readFile|fs\./);
    }
  });

  it("names the quarantine, the three actions and the refusals in both languages", () => {
    expect(zh.memRescue.bannerTitle).toBe("部分数据无法读取，已隔离");
    expect(zh.memRescue.reset).toBe("重置此工作区");
    expect(zh.memRescue.switch).toBe("切换到其他工作区");
    expect(zh.memRescue.download).toBe("下载诊断");
    expect(zh.memRescue.resetMismatch).toBe("目录名不匹配，请重新输入。");
    expect(zh.memRescue.resetConfirmLead).toBe("输入工作区目录名 {name} 以确认。");
    expect(zh.memRescue.unhealthy).toBe("数据无法读取：{reason}");
    expect(en.memRescue.bannerTitle).toBe("Some data couldn't be read and was quarantined");
    expect(en.memRescue.reset).toBe("Reset this workspace");
    expect(en.memRescue.resetMismatch).toBe("The folder name doesn't match. Try again.");
    expect(en.memRescue.unhealthy).toBe("Can't be read: {reason}");
    // Product naming: the entity is an Agent, never a Session, in UI copy.
    for (const catalog of [zh.memRescue, en.memRescue]) {
      for (const value of Object.values(catalog)) {
        expect(String(value)).not.toMatch(/\bSession\b|会话/);
      }
    }
  });
});
