import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { setLocale } from "../src/i18n";
import { AGENTS_RESTORING, AGENT_NAME_TAKEN, agentNameRejection } from "../src/agent_name_guard";
import { sessionCreateFailure } from "../src/session_create_guard";
import { sessionRenameFailure } from "../src/session_rename_guard";

describe("Agent name rejection copy", () => {
  it("explains a taken name and the restore window in the user's language", () => {
    setLocale("zh");
    expect(agentNameRejection(AGENT_NAME_TAKEN)).toBe(
      "这个名称已被其他 Agent 使用。名称不区分大小写，所有团队内都不能重名，请换一个。",
    );
    expect(agentNameRejection(AGENTS_RESTORING)).toContain("恢复中");
    setLocale("en");
    expect(agentNameRejection(AGENT_NAME_TAKEN)).toMatch(/case-insensitive[\s\S]*across all teams/);
    expect(agentNameRejection(AGENTS_RESTORING)).toMatch(/restoring[\s\S]*try again/);
  });

  it("tolerates surrounding whitespace the transport may add", () => {
    setLocale("en");
    expect(agentNameRejection(`  ${AGENT_NAME_TAKEN}\n`)).toBe(agentNameRejection(AGENT_NAME_TAKEN));
  });

  it("returns null for other codes so each surface keeps its own mapping", () => {
    expect(agentNameRejection("session_not_found")).toBeNull();
    expect(agentNameRejection("some_new_host_code")).toBeNull();
    expect(agentNameRejection(undefined)).toBeNull();
  });

  it("create and rename both surface localized copy, never the raw Host code", () => {
    setLocale("zh");
    for (const failure of [sessionCreateFailure(AGENT_NAME_TAKEN), sessionRenameFailure(AGENT_NAME_TAKEN, "Bob")]) {
      expect(failure.detail).not.toContain(AGENT_NAME_TAKEN);
      expect(failure.detail).toContain("已被");
    }
    for (const failure of [sessionCreateFailure(AGENTS_RESTORING), sessionRenameFailure(AGENTS_RESTORING)]) {
      expect(failure.detail).not.toContain(AGENTS_RESTORING);
      expect(failure.detail).toContain("恢复中");
    }
    // Each surface keeps its own domain code and never swallows diagnostics.
    expect(sessionCreateFailure("session_group_join_disabled").detail).not.toContain("session_group_join_disabled");
    expect(sessionRenameFailure("session_not_found").detail).not.toContain("session_not_found");
    expect(sessionCreateFailure("brand_new").detail).toContain("brand_new");
    expect(sessionRenameFailure("brand_new").detail).toContain("brand_new");
  });

  it("a taken name is one compact line that repeats the refused draft", () => {
    setLocale("en");
    const failure = sessionRenameFailure(AGENT_NAME_TAKEN, "  Bob ");
    expect(failure.title).toBe("Could not rename Agent");
    expect(failure.detail).toBe('The name "Bob" is already taken. Choose another.');
    expect(failure.detail).not.toContain("case-insensitive");
  });
});

describe("rename rejection releases the editor", () => {
  it("clears the pending rename flag and reports the Host's decision", () => {
    // Before this change only the committed `session_renamed` projection
    // released the flag; a rejection left the rename spinner on forever.
    const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
    const branch = main.match(
      /if \(completed\?\.type === "session_rename"\) \{([\s\S]*?)\n\s*if \(completed\?\.type === "(session_group_create|session_create)"\)/,
    )?.[1];
    expect(branch).toBeDefined();
    expect(branch).toContain("removePendingKey(");
    expect(branch).toContain("pendingRenameSessionIdsRef");
    expect(branch).toContain("sessionRenameFailure(event.error");
    // The refused draft travels with the failure so the notice can put it back.
    expect(branch).toContain("draft: renameDraftRef.current");
  });

  it("never pre-checks names against the roster: the Host is the only authority", () => {
    // A client-side uniqueness check would be a shadow authority that drifts
    // from the Host's trim + case-insensitive cross-team rule.
    const vm = readFileSync(new URL("../src/view_model.ts", import.meta.url), "utf8");
    const decision = vm.match(/export function sessionRenameDecision[\s\S]*?\n\}/)?.[0] ?? "";
    expect(decision).not.toMatch(/toLowerCase|sessions\b.*some\(|already\s*exists/i);
  });
});
