//! Session teams: the collaboration view of Session groups.
//!
//! A team *is* a `SessionGroup` on disk (`session_groups.json` plus each
//! Session's `group_id`); this module holds no storage of its own. It only
//! renders the Host-owned roster into the text Core places in its
//! `resident_team` delta after the four-role introduction, so every member's
//! next model request sees the current team and the mailbox address of every
//! member. The roster lists every active member including the reading
//! Session, whose line is marked `(you)` so each `Worker-N` knows which one
//! it is; member names are the Host's `role-index` (team-unique, reusable
//! across teams). The caller has already sorted the members (admin first,
//! then by role and index) and left archived members out.
//!
//! The role the Host has projected for the reader travels to Core as a fact
//! beside the roster; Core renders the reader's own role prompt from it. A
//! member of a team that has not confirmed its roles yet is not projected
//! into a roster at all, so nothing here can invent a role for it.

use crate::server::SessionRosterEntry;
pub use agent_core::TeamRole;

/// The roster Core renders for one team: the team name, then every member
/// as `- <role-index> (<mailbox>)`, the reader's own line marked `(you)`.
/// The reader's role is not written into the text: its own `role-index`
/// line already names it and Core renders the role prompt separately, so
/// the same member list reads identically for every member.
pub fn render_resident_team(team_name: &str, members: &[SessionRosterEntry]) -> String {
    // Every member is listed: the cap (`MAX_TEAM_ACTIVE_MEMBERS`) bounds new
    // additions only, and a member cut out here could be the reader itself.
    let mut out = format!("You are currently in team \"{team_name}\". Members:\n");
    for member in members {
        let you = if member.is_self { " (you)" } else { "" };
        out.push_str(&format!(
            "- {} ({}){you}\n",
            member.display_name, member.mailbox
        ));
    }
    if members.is_empty() {
        out.push_str("- (no members)\n");
    }
    out
}

#[cfg(test)]
#[path = "../tests/unit/session_teams_tests.rs"]
mod tests;
