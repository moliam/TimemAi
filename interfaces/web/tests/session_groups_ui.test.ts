import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { en } from "../src/i18n/strings.en";
import { zh } from "../src/i18n/strings.zh";

const source = readFileSync(
  new URL("../src/main.tsx", import.meta.url),
  "utf8",
);
const styles = readFileSync(
  new URL("../src/styles.css", import.meta.url),
  "utf8",
);

describe("sortable Session group UI", () => {
  it("offers creation from every group heading without a Session count", () => {
    expect(source).toContain('className="session-group-new"');
    expect(source).toContain("openNewSessionDialog(event.currentTarget, bucket?.id ?? null)");
    // Never cache a localized fallback in the creation target. A real group
    // may itself be named "Unsorted" and must keep that name in both locales.
    expect(source).not.toContain('groupName: bucket?.name');
    expect(en.sessions.unsorted).toBe("No team");
    expect(zh.sessions.unsorted).toBe("未加入团队");
    expect(source).toContain("groupId={newSessionTarget.groupId}");
    expect(source).toContain("groups={sessionGroups}");
    expect(source).not.toContain("<small>{bucketSessions.length}</small>");
    expect(styles).toContain(".session-group-new {");
    expect(source).toContain("bucketSessions.length > 0");
    expect(source).toMatch(/bucketSessions\.length > 0\s*\? t\("sessions.emptyGroupFirst"\)/);
    expect(en.sessions.emptyGroupFirst).toContain("Move every session out of this team before deleting it");
    expect(source).toMatch(
      /\{bucket &&\s*sessionGroupEditor\?\.id !== bucket\.id && \(/,
    );
    expect(source).toMatch(
      /\.\.\.sessionGroups\.map[\s\S]*__ungrouped[\s\S]*group: undefined/,
    );
  });

  it("shows a collapsed Group dot only while at least one child Session has unread completed work", () => {
    expect(source).toMatch(
      /const hasUnreadCompletion = bucketSessions\.some\(\s*\(session\) =>/,
    );
    expect(source).toContain(
      "unreadCompletedSessionIds.has(session.session_id)",
    );
    expect(source).toContain(
      'className={`session-group ${collapsed ? "collapsed" : ""} ${hasUnreadCompletion ? "has-unread-completion" : ""}`}',
    );
    expect(source).toContain('className="session-group-chevron"');
    expect(source).toContain("{collapsed && hasUnreadCompletion && (");
    expect(source).toContain('className="session-group-unread-dot"');
    expect(source).toContain("aria-expanded={!collapsed}");
    expect(source).toMatch(/hasUnreadCompletion\s*\? "sessions.expandUnreadGroup"/);
    expect(en.sessions.expandUnreadGroup).toContain("contains unread completed work");
    expect(source).not.toContain("collapsed && bucketSessions.length > 0");
    expect(source).not.toContain("session-group-content-indicator");
    expect(styles).toMatch(
      /\.session-group-heading \{[^}]*margin: 1px 2px 0;[^}]*padding: 2px;/,
    );
    expect(styles).toContain(
      ".session-group:first-child .session-group-heading { margin-top: 0; }",
    );
    expect(styles).toContain(".session-group-unread-dot {");
    expect(styles).not.toContain(".session-group-content-indicator");
    expect(styles).toMatch(
      /\.session-group-list \{[^}]*min-height: 8px;[^}]*padding: 0;/,
    );
  });

  it("keeps independent unread Session ids so viewing one does not clear another", () => {
    expect(source).toContain(
      "for (const sessionId of completedAway) updated.add(sessionId);",
    );
    expect(source).toContain(
      "if (!current.has(activeSessionId)) return current;",
    );
    expect(source).toContain("next.delete(activeSessionId);");
    expect(source).not.toMatch(
      /setUnreadCompletedSessionIds\(new Set\(\)\);\s*}\s*, \[activeSessionId\]/,
    );
  });

  it("renames group and Session names from hover edit buttons into inline inputs", () => {
    expect(source).toContain('className="session-group-actions"');
    expect(source).toContain('className="session-group-name-editor"');
    expect(source).toContain('className="session-rename-button"');
    expect(source).toMatch(/onClick=\{\(\) =>\s*beginRename\(session\)\s*\}/);
    expect(source).toContain("onBlur={(event) => {");
    expect(source).toMatch(
      /event\.currentTarget\.dataset\s*\.cancelled === "true"/,
    );
    expect(source).toMatch(/finishRename\(\s*session\.session_id,?\s*\);/);
    expect(source).not.toContain('className="session-group-editor inline"');
    expect(styles).toContain(
      ".session-group-heading:hover .session-group-actions",
    );
    expect(styles).toContain(".session-row:hover .session-rename-button");
    expect(styles).toContain(".session-row.has-workers .session-rename-button");
  });

  it("uses symmetric compact sidebars while preserving stored layout preferences", () => {
    expect(source).toContain("leftWidth: 200,");
    expect(source).toContain("rightWidth: 200,");
    expect(source).toContain("Number(stored.leftWidth) || fallback.leftWidth");
    expect(source).toContain("Number(stored.rightWidth) || fallback.rightWidth");
    expect(source).toContain("const LEFT_SIDEBAR_MIN_WIDTH = 180;");
    expect(source).toContain("const RIGHT_SIDEBAR_MIN_WIDTH = 180;");
    expect(styles).toContain("var(--left-sidebar-width, 200px)");
    expect(styles).toContain("var(--right-sidebar-width, 200px)");
    expect(styles).not.toContain("var(--left-sidebar-width, 220px)");
    expect(styles).not.toContain("var(--right-sidebar-width, 286px)");
    expect(styles).toContain(
      ".settings-center-layout { flex: 1; min-height: 0; display: grid; grid-template-columns: 220px minmax(0, 1fr);",
    );
  });

  it("keeps Search, Favorite, and Settings visible beside a long Session list", () => {
    expect(source).toContain('className="session-list"');
    expect(source).toContain('className="sidebar-footer"');
    expect(source).toContain('title={t("nav.searchChats")}');
    expect(source).toContain('title={t("nav.favoriteAnswers")}');
    expect(source).toContain("title={settingsTitle}");
    expect(styles).toMatch(
      /\.app-shell \{[^}]*height: 100%;[^}]*grid-template-rows: minmax\(0, 1fr\);[^}]*overflow: hidden;/,
    );
    expect(styles).toMatch(
      /\.sidebar \{[^}]*min-height: 0;[^}]*overflow: hidden;/,
    );
    expect(styles).toMatch(
      /\.session-list \{[^}]*flex: 1 1 auto;[^}]*min-height: 0;[^}]*overscroll-behavior: contain;/,
    );
    expect(styles).toMatch(/\.sidebar-footer \{[^}]*flex: none;/);
    expect(source).toContain(
      '<div className="composer-wrap aui-thread-footer">',
    );
    expect(styles).toMatch(
      /\.session-row \{[^}]*min-height: 24px;[^}]*border-radius: 4px;/,
    );
    expect(styles).toMatch(
      /\.session-row \.session \{[^}]*min-height: 24px;[^}]*padding: 0 2px 0 34px;/,
    );
    expect(styles).toContain(".session-name { line-height: 1.15; }");
  });

  it("sorts only on drag end, keeps Unsorted fixed, and sends cross-team moves as commands", () => {
    expect(source).toContain(
      "activationConstraint: { delay: 200, tolerance: 5 }",
    );
    expect(source).toContain("onDragEnd={handleSessionNavigationDragEnd}");
    const navigationHandler = source.slice(
      source.indexOf("const handleSessionNavigationDragEnd"),
      source.indexOf(
        "useEffect(() =>",
        source.indexOf("const handleSessionNavigationDragEnd"),
      ),
    );
    expect(navigationHandler).toContain("(event: DragEndEvent)");
    expect(navigationHandler).not.toContain("DragOverEvent");
    expect(source).toContain('type: "session_groups_reorder"');
    expect(source).toContain('type: "session_reorder"');
    // Dropping onto a Session of another team, or onto a team heading, is a
    // move: one command, and only the Host's event places the Session.
    expect(navigationHandler).toContain(
      "if (activeGroupId !== (overSession.group_id ?? null)) {",
    );
    expect(navigationHandler).toContain(
      "moveSessionToTeam(\n        activeSessionId,\n        overSession.group_id ?? null,\n      );",
    );
    expect(navigationHandler).toContain(
      'if (activeId.startsWith("session:") && overId.startsWith("group:")) {',
    );
    expect(navigationHandler).toContain(
      "moveSessionToTeam(dragged.session_id, target);",
    );
    expect(source).toContain(
      'if (activeGroupId === "__ungrouped" || overGroupId === "__ungrouped")',
    );
    expect(source).toContain("setSessionGroups(reorderedGroups)");
    expect(source).toContain("setSessions((current) =>");
    expect(source).toContain('type: "session_group_move"');
    expect(source).toContain('className="session-team-button"');
    expect(source).toContain('className="session-team-menu"');
    expect(source).toContain('role="menuitemradio"');
    expect(styles).toContain(
      "/* Long-press sorting for Session navigation. */",
    );
    expect(styles).toContain(".session-row.dragging");
  });

  it("uses a compact destructive check inside the 24px Session row", () => {
    expect(styles).toMatch(
      /\.session-delete-select \{[^}]*width: 18px;[^}]*height: 18px;/,
    );
    expect(styles).toContain(
      ".session-delete-select svg { width: 11px; height: 11px;",
    );
  });
});
