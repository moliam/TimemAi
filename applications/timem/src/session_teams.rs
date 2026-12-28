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
use crate::session_groups::TeamCustomRole;
pub use agent_core::TeamRole;

/// The roster Core renders for one team: the team name, then every member as
/// `- <role-index> (<mailbox>)[ (you)]`, the reader's own line marked
/// `(you)`. A team of built-in roles only is exactly that: its text is what
/// it always was. A team that defines roles of its own adds two explicit
/// pieces of data: after each member's line its role label in brackets, and
/// after the member list every team-defined role with its duty, readable by
/// every member alike (a member's work guidance is never here: it lives only
/// in that member's own Agent prompt). Every piece of user text there is
/// quoted and escaped (`quoted`), so a role's name or duty can never close
/// its quoting, add a member line or start a section of its own. Core renders
/// the reader's built-in role prompt separately, so the same member list
/// reads identically for every member.
pub fn render_resident_team(
    team_name: &str,
    members: &[SessionRosterEntry],
    custom_roles: &[TeamCustomRole],
) -> String {
    // Every member is listed: the cap (`MAX_TEAM_ACTIVE_MEMBERS`) bounds new
    // additions only, and a member cut out here could be the reader itself.
    // A team of built-in roles only keeps the text it always had, byte for
    // byte; a team with roles of its own quotes every user-supplied field
    // through one helper, the team name included (a restored manifest may
    // carry anything in it, and it is rendered, never refused).
    let mut out = if custom_roles.is_empty() {
        format!("You are currently in team \"{team_name}\". Members:\n")
    } else {
        format!(
            "You are currently in team {}. Members:\n",
            quoted(team_name)
        )
    };
    for member in members {
        let you = if member.is_self { " (you)" } else { "" };
        if custom_roles.is_empty() {
            out.push_str(&format!(
                "- {} ({}){you}\n",
                member.display_name, member.mailbox
            ));
        } else {
            // The name carries the role's (user-given) name when the member
            // is of a team-defined role: it is quoted and escaped like the
            // rest, so no name can pose as a second address or a `(you)`
            // mark of its own.
            out.push_str(&format!(
                "- {} ({}){you} [{}]\n",
                quoted(&member.display_name),
                member.mailbox,
                quoted(&member.role_label)
            ));
        }
    }
    if members.is_empty() {
        out.push_str("- (no members)\n");
    }
    if !custom_roles.is_empty() {
        out.push_str("Custom roles in this team:\n");
        for role in custom_roles {
            out.push_str(&format!(
                "- {}: {}\n",
                quoted(&role.name),
                quoted(&role.duty)
            ));
        }
    }
    out
}

/// One field of user text inside the roster: quoted, with `\` and `"`
/// escaped and every control character and Unicode line/paragraph
/// separator written as `\uXXXX`, so the text stays on one line and can
/// neither close its own quoting nor be read as roster syntax of its own.
/// Role names and duties are already refused when a role is created or
/// read; a mixed team's restored manifest can carry any member name or
/// team name, and this is where such text is made safe to print.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            ch if ch.is_control() => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
#[path = "../tests/unit/session_teams_tests.rs"]
mod tests;
