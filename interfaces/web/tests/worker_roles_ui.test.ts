import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { zh } from "../src/i18n/strings.zh";
import { en } from "../src/i18n/strings.en";
import { applyWorkerRoleMutation, replayWorkerRoleMutations } from "../src/worker_roles_ui";
import { WorkerRoleLibrary } from "../src/protocol";

const authoritative: WorkerRoleLibrary = {
  roles: [{ id: "role-existing", name: "Reviewer", description: "Review evidence." }],
  groups: [],
};

describe("optimistic worker role UI", () => {
  it("shows a client-identified create immediately without mutating authoritative state", () => {
    const visible = applyWorkerRoleMutation(authoritative, {
      type: "worker_role_create",
      session_id: "session-a",
      role_id: "role-client",
      name: " Builder ",
      description: " Build carefully. ",
    });

    expect(visible.roles).toEqual([
      authoritative.roles[0],
      { id: "role-client", name: "Builder", description: "Build carefully." },
    ]);
    expect(authoritative.roles).toHaveLength(1);
  });

  it("replays later pending edits over an authoritative acknowledgement", () => {
    const visible = replayWorkerRoleMutations(authoritative, [
      { type: "worker_role_update", session_id: "session-a", role_id: "role-existing", name: "Evidence reviewer", description: "Check logs." },
      { type: "worker_role_create", session_id: "session-a", role_id: "role-new", name: "Builder", description: "Build it." },
    ]);

    expect(visible.roles).toEqual([
      { id: "role-existing", name: "Evidence reviewer", description: "Check logs." },
      { id: "role-new", name: "Builder", description: "Build it." },
    ]);
  });

  it("can roll back a rejected mutation by replaying only remaining pending work", () => {
    const pending = new Map([
      ["rejected", { type: "worker_role_update", session_id: "session-a", role_id: "role-existing", name: "Rejected", description: "Rejected." } as const],
      ["remaining", { type: "worker_role_create", session_id: "session-a", role_id: "role-new", name: "Builder", description: "Build it." } as const],
    ]);
    pending.delete("rejected");

    expect(replayWorkerRoleMutations(authoritative, pending.values()).roles).toEqual([
      authoritative.roles[0],
      { id: "role-new", name: "Builder", description: "Build it." },
    ]);
  });
  it("wires optimistic create/edit reconciliation into the application event flow", () => {
    const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");

    expect(source).toContain('clientId("worker-role-command")');
    expect(source).toContain('role_id: command.role_id ?? clientId("role")');
    expect(source).toContain("pendingWorkerRoleMutationsRef.current.delete(event.command_id)");
    expect(source).toMatch(/replayWorkerRoleMutations\(\s*event\.library,\s*pendingWorkerRoleMutationsRef\.current\.values\(\),\s*\)/);
  });

  it("provides a coherent expanded editor for role descriptions and user messages", () => {
    const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
    const styles = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");

    expect(source).toContain('aria-label={t("roles.expandDescEditor")}');
    expect(source).toContain('expandLabel={t("composer.expandEditUserMessage")}');
    expect(source).toContain('title={expandLabel}');
    expect(source).toContain('aria-label={expandLabel}');
    expect(zh.roles.expandDescEditor).toBe("展开编辑 Role 描述");
    expect(zh.composer.expandEditUserMessage).toBe("展开编辑用户信息");
    // The note tells the user when an edit takes effect and that nothing is
    // saved or sent by itself; it no longer describes the one-shot sync.
    expect(zh.composer.editCommitNote).toBe("完成编辑即生效；不会自动保存或发送。");
    expect(en.composer.editCommitNote).not.toMatch(/sync/i);
    expect(source).toContain('const [draft, setDraft] = useState(value);');
    expect(source).toMatch(/const finish = \(\) => \{\s*onCommit\(draft\);\s*onClose\(\);\s*\};/);
    expect(source).toMatch(/spellCheck=\{false\}\s+placeholder=\{placeholder\}\s+onChange=\{\(event\) => setDraft\(event\.target\.value\)\}/);
    expect(source).toContain("onCommit={applyAuthoritativeComposerText}");
    expect(source).toMatch(/const applyAuthoritativeComposerText = useCallback\(\s*\(value: string\) => \{[\s\S]*?setSessionDraft\(current, activeSessionId, value\),/);
    expect(source).not.toContain('composerDraftBeforeExpand');
    expect(source).not.toContain('descriptionBeforeExpand');
    expect(styles).toContain('.worker-role-description-field textarea { padding-right: 40px; resize: none; }');
    expect(styles).toContain('.composer-text-field textarea { display: block; padding-right: 35px; resize: none; }');
    expect(styles).toContain('.expanded-text-editor > textarea');
    expect(styles).toContain('.expanded-text-backdrop { position: fixed; z-index: 40; inset: 0; display: grid; place-items: center; padding: clamp(14px, 3vw, 34px); contain: layout style; background: #050708f2; }');
    expect(styles).not.toContain('.expanded-text-backdrop { position: fixed; z-index: 40; inset: 0; display: grid; place-items: center; padding: clamp(14px, 3vw, 34px); background: #050708b8; backdrop-filter: blur(5px); }');
  });

  it("localizes the right sidebar title as 角色 in Chinese", () => {
    const source = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");

    expect(zh.roles.title).toBe("角色");
    expect(en.roles.title).toBe("Roles");
    expect(source).toContain('<BriefcaseBusiness size={16} /> {t("roles.title")}');
    expect(source).not.toContain('<BriefcaseBusiness size={16} /> Roles');
    expect(source).toContain('aria-label={t("roles.title")}');
    expect(source).toContain('title={t("roles.openPanel")}');
  });

});
