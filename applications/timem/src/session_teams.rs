//! Session teams: the collaboration view of Session groups.
//!
//! A team *is* a `SessionGroup` on disk (`session_groups.json` plus each
//! Session's `group_id`); nothing is renamed or migrated. This module only
//! renders the Host-owned roster into the text Core places in its
//! `resident_team` delta, so every member's next model request sees the
//! current team and the mailbox address of every peer. The roster lists
//! members; it never lists the reading Session itself. The team lead is
//! marked on its line (or announced when the reader is the lead): the lead
//! is a collaboration label, not a permission. The caller lists the lead
//! first among the peers, so the member cap never drops it.
//!
//! The role the Host has projected for the reader (team lead, or a member)
//! travels to Core as a fact beside the roster; Core renders the one-line
//! pointer to the matching built-in role guide, and only while that guide is
//! readable (the `timem-aboutme` skill is on). Nothing here names a guide:
//! a user who disabled the skill is never pointed at a path that would fail,
//! and the roster itself never changes with the skill switch.

use crate::server::SessionRosterEntry;

/// Upper bound on the rendered roster so a very large team cannot crowd the
/// prompt; members beyond it are summarised by count only.
pub const MAX_TEAM_ROSTER_MEMBERS: usize = 24;

/// The roster Core renders for one Session: team name, peers with mailbox
/// ids, the lead mark, and the closing collaboration rule. `None` when the
/// Session is in no team (Unsorted / no `group_id`). The role pointer is not
/// part of this text; Core adds it from the projected role and the skill
/// switch. `self_is_lead` marks the reader as the lead in the roster itself.
pub fn render_resident_team(
    team_name: &str,
    peers: &[SessionRosterEntry],
    self_is_lead: bool,
) -> String {
    let role = if self_is_lead {
        " You are the team lead."
    } else {
        ""
    };
    let mut out = format!("You are currently in team \"{team_name}\".{role} Other members:\n");
    for peer in peers.iter().take(MAX_TEAM_ROSTER_MEMBERS) {
        let lead = if peer.is_lead { " — team lead" } else { "" };
        out.push_str(&format!(
            "- {} ({}){lead}\n",
            peer.display_name, peer.mailbox
        ));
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
    // One sentence after the roster; the mailbox tool's own contract
    // (`resources/capabilities/tools/mailbox.yaml`) carries the group actions
    // and the wake rule, so the roster does not repeat them.
    out.push_str(
        "Fulfill your own responsibilities according to the team's role assignments (if any), and collaborate effectively with other agents.",
    );
    out
}

#[cfg(test)]
#[path = "../tests/unit/session_teams_tests.rs"]
mod tests;
