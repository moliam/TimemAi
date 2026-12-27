use super::*;
use serde_json::json;

fn member(
    name: &str,
    mailbox: &str,
    role: TeamRole,
    index: u32,
    is_self: bool,
) -> SessionRosterEntry {
    SessionRosterEntry {
        display_name: name.to_string(),
        mailbox: mailbox.to_string(),
        role,
        index,
        is_self,
    }
}

/// The roster is what the model reads under the four-role introduction:
/// the team name, then every member — the reader included — as
/// `role-index (mailbox)`, the reader's own line marked `(you)` so each
/// Worker knows which one it is. No lead mark, no collaboration sentence
/// and no guide pointer: the introduction and the role prompts are Core's,
/// and the guides are reachable through the About Me skill by themselves.
#[test]
fn resident_team_block_lists_every_member_with_mailbox_and_marks_the_reader() {
    let members = [
        member("管理员-1", "id_admin1", TeamRole::Admin, 1, false),
        member("Worker-1", "id_w1", TeamRole::Worker, 1, false),
        member("Worker-2", "id_w2", TeamRole::Worker, 2, true),
    ];
    let block = render_resident_team("Timem dev", &members);
    assert_eq!(
        block,
        "You are currently in team \"Timem dev\". Members:\n\
         - 管理员-1 (id_admin1)\n\
         - Worker-1 (id_w1)\n\
         - Worker-2 (id_w2) (you)\n"
    );
    assert!(
        !block.contains("team lead") && !block.contains("Fulfill your own responsibilities"),
        "no legacy lead mark or collaboration sentence: {block}"
    );
    assert!(
        !block.contains("Role guide") && !block.contains("timem://"),
        "{block}"
    );
}

/// The roster text depends on the member list only: every member reads the
/// same text, so a role never leaks into it.
#[test]
fn resident_team_block_is_the_same_text_whatever_the_reader() {
    let members = [
        member("管理员-1", "id_admin1", TeamRole::Admin, 1, true),
        member("审美家-1", "id_a1", TeamRole::Aesthetic, 1, false),
    ];
    let block = render_resident_team("T", &members);
    assert_eq!(block, render_resident_team("T", &members));
    assert!(block.contains("- 管理员-1 (id_admin1) (you)\n"), "{block}");
    assert!(block.contains("- 审美家-1 (id_a1)\n"), "{block}");
}

/// A team of one admin lists exactly that one line (the reader itself);
/// the cap on additions never cuts a member out of the text, because the
/// member cut could be the reader.
#[test]
fn resident_team_block_admits_a_lone_admin_and_never_truncates() {
    let solo = render_resident_team(
        "Solo",
        &[member("管理员-1", "id_solo", TeamRole::Admin, 1, true)],
    );
    assert_eq!(
        solo,
        "You are currently in team \"Solo\". Members:\n- 管理员-1 (id_solo) (you)\n"
    );
    let empty = render_resident_team("Empty", &[]);
    assert_eq!(
        empty,
        "You are currently in team \"Empty\". Members:\n- (no members)\n"
    );
    let many: Vec<SessionRosterEntry> = (0..crate::session_groups::MAX_TEAM_ACTIVE_MEMBERS + 3)
        .map(|i| {
            member(
                &format!("Worker-{i}"),
                &format!("id_{i}"),
                TeamRole::Worker,
                i as u32,
                i == 26,
            )
        })
        .collect();
    let block = render_resident_team("Big", &many);
    assert!(
        block.contains("- Worker-26 (id_26) (you)\n"),
        "the last member is listed: {block}"
    );
    assert!(!block.contains("more members"), "no truncation: {block}");
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "timem_team_store_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn no_members(_: &str) -> Vec<(String, String)> {
    Vec::new()
}

/// A team file written before roles existed is a pre-roles team: it loads
/// as version 1 awaiting the user's mapping, with nothing renamed or
/// assigned, and saving the store (another team changed) writes the old
/// record back byte-for-byte so its pre-selection and fields survive.
#[test]
fn session_groups_file_from_before_roles_loads_unchanged_and_is_never_rewritten() {
    use crate::session_groups::{load_session_groups, save_session_groups, session_groups_path};
    let dir = scratch_dir("legacy");
    let path = session_groups_path(&dir);
    std::fs::write(
        &path,
        serde_json::to_vec(&json!([
            {"id": "session_group_legacy1", "name": "Core", "lead_session_id": "s_lead", "lead_unled_legacy": false, "system_prompt": "keep me"}
        ]))
        .unwrap(),
    )
    .unwrap();
    let groups = load_session_groups(&dir, &|group| {
        if group == "session_group_legacy1" {
            vec![
                ("s_lead".to_string(), "Old Lead".to_string()),
                ("s2".to_string(), "Old Member".to_string()),
            ]
        } else {
            Vec::new()
        }
    })
    .unwrap();
    assert_eq!(groups.len(), 1);
    assert!(
        groups[0].migration_required(),
        "no version: awaits the mapping"
    );
    assert_eq!(
        groups[0].legacy_preselected_admin().as_deref(),
        Some("s_lead")
    );
    assert_eq!(
        groups[0].system_prompt, "keep me",
        "the team prompt is kept"
    );
    // Members are listed unmapped with their current names.
    assert_eq!(groups[0].members.len(), 2);
    assert!(groups[0]
        .members
        .iter()
        .all(|m| m.role.is_none() && m.index.is_none()));
    assert_eq!(
        groups[0].members[1].display_name.as_deref(),
        Some("Old Member")
    );
    let summary = crate::session_groups::SessionGroupSummary::from(&groups[0]);
    assert_eq!(summary.version, 1);
    assert!(summary.migration_required);
    assert_eq!(
        summary.lead_session_id.as_deref(),
        Some("s_lead"),
        "pre-selection travels"
    );
    // Saving the store (say, another team was created) leaves the old
    // record exactly as it was on disk.
    let mut all = groups.clone();
    let mut fresh =
        crate::session_groups::new_session_group("session_group_new".into(), "New".into());
    fresh.version = Some(crate::session_groups::SESSION_GROUP_VERSION);
    all.push(fresh);
    save_session_groups(&dir, &all).unwrap();
    let round_trip: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        round_trip[0],
        json!({"id": "session_group_legacy1", "name": "Core", "lead_session_id": "s_lead", "lead_unled_legacy": false, "system_prompt": "keep me"}),
        "a pre-roles record is written back untouched"
    );
    assert_eq!(
        round_trip[1]["version"],
        json!(2),
        "a new team is written with roles"
    );
    // Reload: the old team is still unmapped, the new one is mapped.
    let reloaded = load_session_groups(&dir, &no_members).unwrap();
    assert!(reloaded[0].migration_required());
    assert!(!reloaded[1].migration_required());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The record is branched on its `version` field, never by shape: a record
/// from a newer build is kept as-is and refused (never migrated, never
/// rewritten), and a corrupt v2 record is refused instead of being taken
/// for a pre-roles team.
#[test]
fn record_version_decides_how_a_team_is_read() {
    use crate::session_groups::{load_session_groups, save_session_groups, session_groups_path};
    let dir = scratch_dir("version");
    let path = session_groups_path(&dir);
    std::fs::write(
        &path,
        serde_json::to_vec(&json!([
            {"id": "g_future", "name": "Future", "version": 3, "members": [], "extra_field": {"x": 1}},
            {"id": "g_bad", "name": "Bad", "version": 2, "members": "not an array"}
        ]))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        load_session_groups(&dir, &no_members).unwrap_err(),
        "session_group_store_invalid",
        "a corrupt v2 record is refused, not mistaken for a pre-roles team"
    );
    std::fs::write(
        &path,
        serde_json::to_vec(&json!([
            {"id": "g_future", "name": "Future", "version": 3, "members": [], "extra_field": {"x": 1}}
        ]))
        .unwrap(),
    )
    .unwrap();
    let groups = load_session_groups(&dir, &|group| {
        if group == "g_future" {
            vec![("s9".to_string(), "Someone".to_string())]
        } else {
            Vec::new()
        }
    })
    .unwrap();
    assert_eq!(groups[0].unsupported_version, Some(3));
    // An unknown version is its own gate, apart from the mapping gate: the
    // user is never asked to map a team this build cannot read, and
    // admission refuses it before any work or mail.
    assert!(
        !groups[0].migration_required(),
        "a newer record is not offered for mapping"
    );
    assert_eq!(
        crate::session_groups::SessionGroupSummary::from(&groups[0]).version,
        3,
        "the summary tells the client which version it is"
    );
    // Saving writes the newer record back untouched, extra fields included.
    save_session_groups(&dir, &groups).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw[0]["extra_field"], json!({"x": 1}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Structural invariants of a mapped store: one admin exactly (unless the
/// team is empty), unique (role, index) inside a team, a Session in one
/// team only, and no index 0. A team above the member cap stays valid.
#[test]
fn mapped_store_invariants() {
    use crate::session_groups::{
        validate_session_groups, SessionGroup, TeamMember, MAX_TEAM_ACTIVE_MEMBERS,
    };
    fn member(id: &str, role: TeamRole, index: u32) -> TeamMember {
        TeamMember {
            session_id: id.to_string(),
            display_name: Some(crate::session_groups::member_name(role, index)),
            role: Some(role),
            index: Some(index),
            archived: false,
        }
    }
    fn mapped(id: &str, members: Vec<TeamMember>) -> SessionGroup {
        let mut group = crate::session_groups::new_session_group(id.to_string(), id.to_string());
        group.members = members;
        group.repair_next_index();
        group
    }
    let ok = mapped(
        "g1",
        vec![
            member("s1", TeamRole::Admin, 1),
            member("s2", TeamRole::Worker, 1),
        ],
    );
    assert!(validate_session_groups(std::slice::from_ref(&ok)).is_ok());
    assert_eq!(
        validate_session_groups(&[mapped("g1", vec![member("s2", TeamRole::Worker, 1)])])
            .unwrap_err(),
        "session_group_admin_missing"
    );
    assert_eq!(
        validate_session_groups(&[mapped(
            "g1",
            vec![
                member("s1", TeamRole::Admin, 1),
                member("s2", TeamRole::Admin, 2)
            ]
        )])
        .unwrap_err(),
        "session_group_admin_count_fixed",
        "two admins are never valid"
    );
    assert_eq!(
        validate_session_groups(&[mapped(
            "g1",
            vec![
                member("s1", TeamRole::Admin, 1),
                member("s2", TeamRole::Worker, 1),
                member("s3", TeamRole::Worker, 1)
            ]
        )])
        .unwrap_err(),
        "session_group_member_index_duplicate"
    );
    // An empty mapped team is valid (its admin is built in the same step).
    assert!(validate_session_groups(&[mapped("g_empty", vec![])]).is_ok());
    // Above the cap: still valid, never truncated.
    let many: Vec<TeamMember> = (1..=MAX_TEAM_ACTIVE_MEMBERS as u32 + 5)
        .map(|i| member(&format!("w{i}"), TeamRole::Worker, i))
        .collect();
    let mut big = mapped("g_big", many);
    big.members.insert(0, member("a1", TeamRole::Admin, 1));
    assert!(validate_session_groups(&[big]).is_ok());
    // The same Session in two teams is refused.
    let g1 = mapped("g1", vec![member("s1", TeamRole::Admin, 1)]);
    let g2 = mapped("g2", vec![member("s1", TeamRole::Admin, 1)]);
    assert_eq!(
        validate_session_groups(&[g1, g2]).unwrap_err(),
        "session_group_member_in_two_teams"
    );
}
