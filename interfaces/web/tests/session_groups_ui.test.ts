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

describe("recent view with team blocks", () => {
  it("is the single sidebar view: no grouped/timeline switch, teams preview 3 members", () => {
    expect(source).toContain("useSessionTimelineBlocks(");
    expect(source).toContain("const TIMELINE_TEAM_PREVIEW_MEMBERS = 3;");
    expect(source).not.toMatch(/\bbyTime\b/);
    expect(source).not.toContain("session-view-switch");
    expect(source).not.toContain("toggleSessionView");
    expect(styles).not.toContain(".session-view-switch");
    // The block order comes from the pure helper; rows keep one renderer.
    expect(source).toMatch(
      /const renderSessionRows = \(rows: Session\[\]\) =>\s*rows\.map\(\(session\) => \{/,
    );
    expect(source).toContain('className="session-block session-block-single"');
    expect(source).toMatch(
      /const shown = expanded \? members : members\.slice\(0, TIMELINE_TEAM_PREVIEW_MEMBERS\);/,
    );
    expect(source).toContain('className="session-team-more"');
    expect(source).toContain('t("sessions.teamMore", { count: hidden })');
    // Team title shows a bare count, never a "members"/"人" wording.
    expect(source).toMatch(
      /<span className="session-group-count"[^>]*>\{members\.length\}<\/span>/,
    );
    expect(zh.sessions.teamMemberCount).not.toMatch(/人/);
    expect(en.sessions.teamMemberCount).not.toMatch(/members?/i);
    expect(styles).toContain(".session-team-block .session-group-toggle {");
    expect(styles).toContain(".session-group-count {");
    expect(styles).toContain(".session-team-more {");
  });

  it("offers creation from every team heading and from the split button", () => {
    expect(source).toContain('className="session-group-new"');
    expect(source).toContain("openNewSessionDialog(event.currentTarget, group.id)");
    // Never cache a localized fallback in the creation target. A real group
    // may itself be named "Unsorted" and must keep that name in both locales.
    expect(source).not.toContain("groupName: bucket?.name");
    expect(en.sessions.unsorted).toBe("No team");
    expect(zh.sessions.unsorted).toBe("未加入团队");
    expect(source).toContain("groupId={newSessionTarget.groupId}");
    expect(source).toContain("groups={sessionGroups}");
    expect(source).not.toContain("<small>{members.length}</small>");
    expect(styles).toContain(".session-group-new {");
    // Deleting a team is gated on the Host's membership: the button is
    // disabled while any Session is still inside.
    expect(source).toMatch(/disabled=\{runtimeLocked \|\| sessionDeleteMode \|\| members\.length > 0\}/);
    expect(source).toMatch(/members\.length > 0\s*\? t\("sessions.emptyGroupFirst"\)/);
    expect(en.sessions.emptyGroupFirst).toContain("Move every session out of this team before deleting it");
    // Split button: main = new Agent, menu = new Agent / new team.
    expect(source).toContain("function SplitButton(");
    expect(source).toMatch(/label=\{t\("sessions\.newAgent"\)\}/);
    expect(source).toContain('label: t("sessions.newGroup"),');
    expect(source).toContain('onSelect: () => setSessionGroupEditor({ name: "" }),');
    expect(styles).toContain(".split-button-menu {");
    expect(styles).toContain(".split-button-arrow {");
  });

  it("guides the first Agent into a team only after the Host confirms the team", () => {
    expect(source).toContain("if (!editor.id) pendingFirstAgentTeamRef.current = name;");
    expect(source).toMatch(
      /event\.type === "session_groups_updated"[\s\S]*pendingFirstAgentTeamRef\.current = null;[\s\S]*setFirstAgentTeam\(created\);/,
    );
    expect(source).toContain('className="session-team-offer"');
    expect(source).toMatch(
      /setFirstAgentTeam\(null\);\s*openNewSessionDialog\(event\.currentTarget, team\.id\);/,
    );
    expect(zh.sessions.createFirstAgent).toContain("{name}");
    expect(en.sessions.createFirstAgent).toContain("{name}");
  });

  it("shows a team dot only while at least one member Session has unread completed work", () => {
    expect(source).toMatch(/const hasUnreadCompletion = members\.some\(\(session\) =>/);
    expect(source).toContain("unreadCompletedSessionIds.has(session.session_id)");
    expect(source).toContain(
      'className={`session-group session-team-block ${hasUnreadCompletion ? "has-unread-completion" : ""}`}',
    );
    expect(source).toContain('className="session-group-unread-dot"');
    expect(source).not.toContain("session-group-content-indicator");
    expect(styles).toMatch(/\.session-group-heading \{[^}]*margin: 1px 2px 0;[^}]*padding: 2px;/);
    expect(styles).toContain(".session-group:first-child .session-group-heading { margin-top: 0; }");
    expect(styles).toContain(".session-group-unread-dot {");
    expect(styles).not.toContain(".session-group-content-indicator");
    expect(styles).toMatch(/\.session-group-list \{[^}]*min-height: 8px;/);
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

  it("sorts only on drag end: cross-team drops are moves, teams and in-team order are never dragged", () => {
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
    // Teams are not a sortable item any more (no manual team order); the
    // Host command stays for protocol compatibility but the navigation drag
    // no longer emits it.
    expect(navigationHandler).not.toContain('"session_groups_reorder"');
    expect(source).not.toContain('overId.startsWith("group:")');
    // Dropping onto a Session of another team is a move: one command, and
    // only the Host's event places the Session. Inside one team the recent
    // view orders members by activity, so a manual reorder would be invisible
    // and the drag sends nothing (no `session_reorder` from the sidebar).
    expect(navigationHandler).toContain(
      "if (activeGroupId !== (overSession.group_id ?? null)) {",
    );
    expect(navigationHandler).toContain(
      "moveSessionToTeam(\n        activeSessionId,\n        overSession.group_id ?? null,\n      );",
    );
    expect(navigationHandler).not.toContain('"session_reorder"');
    expect(source).not.toContain('if (activeGroupId === "__ungrouped" || overGroupId === "__ungrouped")');
    expect(source).not.toContain("setSessionGroups(reorderedGroups)");
    // Host order events still apply (another client may reorder).
    expect(source).toContain('if (event.type === "session_order_updated") {');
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
