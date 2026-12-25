//! Session teams: the collaboration view of Session groups.
//!
//! A team *is* a `SessionGroup` on disk (`session_groups.json` plus each
//! Session's `group_id`); nothing is renamed or migrated. This module only
//! renders the Host-owned roster into the text Core places in its
//! `resident_team` delta, so every member's next model request sees the
//! current team and the mailbox address of every peer. The roster lists
//! members; it never lists the reading Session itself.

use crate::server::SessionRosterEntry;

/// Upper bound on the rendered roster so a very large team cannot crowd the
/// prompt; members beyond it are summarised by count only.
pub const MAX_TEAM_ROSTER_MEMBERS: usize = 24;

/// The resident block Core renders for one Session. `None` when the Session
/// is in no team (Unsorted / no `group_id`).
pub fn render_resident_team(team_name: &str, peers: &[SessionRosterEntry]) -> String {
    let mut out = format!("You are currently in team \"{team_name}\". Other members:\n");
    for peer in peers.iter().take(MAX_TEAM_ROSTER_MEMBERS) {
        out.push_str(&format!("- {} ({})\n", peer.display_name, peer.mailbox));
    }
    if peers.len() > MAX_TEAM_ROSTER_MEMBERS {
        out.push_str(&format!(
            "- ... and {} more members (not listed)\n",
            peers.len() - MAX_TEAM_ROSTER_MEMBERS
        ));
    }
    if peers.is_empty() {
        out.push_str("- (no other members yet)\n");
    }
    out.push_str(
        "When the user needs it, you can divide work effectively with the other team members: \
         use the mailbox tool (`send_team` to reach the whole team, `send_multi` to pick members, \
         `reply` to answer a mail in the shared thread). A team mail wakes only members it \
         @mentions (`@all` for everyone), so mention deliberately; otherwise they see it on \
         their next request.",
    );
    out
}

#[cfg(test)]
#[path = "../tests/unit/session_teams_tests.rs"]
mod tests;
