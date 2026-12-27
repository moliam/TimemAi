use super::*;
use serde_json::json;

fn peer(name: &str, mailbox: &str) -> SessionRosterEntry {
    SessionRosterEntry {
        display_name: name.to_string(),
        mailbox: mailbox.to_string(),
        is_lead: false,
    }
}

/// The roster is what the model reads: team name first, then every peer with
/// the mailbox address, then exactly one collaboration sentence. The group
/// actions and the wake rule belong to the `mailbox` tool contract and are
/// not repeated here.
#[test]
fn resident_team_block_names_peers_with_mailbox_ids_and_the_collaboration_rule() {
    let block = render_resident_team(
        "Timem dev",
        &[peer("Frontend", "id_front1"), peer("Backend", "id_back01")],
        false,
    );
    assert!(
        block.starts_with("You are currently in team \"Timem dev\". Other members:\n"),
        "{block}"
    );
    assert!(
        block.contains("- Frontend (id_front1)\n") && block.contains("- Backend (id_back01)\n"),
        "{block}"
    );
    let (_, tail) = block
        .split_once("- Backend (id_back01)\n")
        .expect("the last member line");
    // The collaboration sentence is the last line of the roster. The role
    // pointer to a guide is Core's (it depends on the skill switch), so the
    // Host's text never names a guide.
    let mut lines = tail.lines();
    assert_eq!(
        lines.next(),
        Some("Fulfill your own responsibilities according to the team's role assignments (if any), and collaborate effectively with other agents."),
        "the line right after the last member is the one collaboration sentence"
    );
    assert_eq!(
        lines.next(),
        None,
        "the roster ends with that sentence: {tail}"
    );
    assert!(
        !block.contains("Role guide") && !block.contains("timem-aboutme/guides/"),
        "{block}"
    );
    assert!(!block.contains("no other members"), "{block}");
}

/// The roster is the same text whatever role the reader has (apart from the
/// lead mark) and whatever skills are enabled: the role guide pointer is
/// rendered by Core from the projected role, gated on the guide being
/// readable. Nothing here names a guide or inlines guide text.
#[test]
fn resident_team_block_carries_no_guide_pointer_whatever_the_role() {
    let lead = render_resident_team("Timem dev", &[peer("Frontend", "id_front1")], true);
    let member = render_resident_team("Timem dev", &[peer("Frontend", "id_front1")], false);
    for block in [&lead, &member] {
        assert!(
            !block.contains("Role guide") && !block.contains("timem://"),
            "the Host roster names no guide: {block}"
        );
        assert!(
            !block.contains("## Splitting work") && !block.contains("## Reporting back"),
            "no guide body inlined: {block}"
        );
        assert!(
            block
                .trim_end()
                .ends_with("collaborate effectively with other agents."),
            "the collaboration sentence closes the roster: {block}"
        );
    }
    assert!(lead.contains("You are the team lead."), "{lead}");
    assert!(!member.contains("You are the team lead."), "{member}");
}

#[test]
fn resident_team_block_summarises_large_teams_and_admits_empty_ones() {
    let peers: Vec<SessionRosterEntry> = (0..MAX_TEAM_ROSTER_MEMBERS + 2)
        .map(|i| peer(&format!("m{i}"), &format!("id_{i}")))
        .collect();
    let block = render_resident_team("Big", &peers, false);
    assert!(
        block.contains("... and 2 more members (not listed)"),
        "{block}"
    );
    assert!(
        !block.contains("- m24 "),
        "members past the cap are not listed: {block}"
    );
    let empty = render_resident_team("Lonely", &[], false);
    assert!(empty.contains("- (no other members yet)"), "{empty}");
}

/// MEM compatibility: the on-disk team format is exactly the group format
/// that predates this feature, and a group file written before teams existed
/// loads unchanged. Nothing in the team feature adds a field to it.
#[test]
fn session_groups_file_from_before_teams_loads_as_teams_unchanged() {
    let dir = std::env::temp_dir().join(format!(
        "timem_team_compat_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let legacy = json!([{"id": "session_group_legacy1", "name": "Core"}]);
    std::fs::write(
        crate::session_groups::session_groups_path(&dir),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    let groups = crate::session_groups::load_session_groups(&dir).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Core");
    // A pre-existing team without a lead is marked as such, so the UI asks
    // on entry instead of at once.
    assert!(
        groups[0].lead_unled_legacy,
        "an old store is a pre-existing unled team"
    );
    // An older binary still understands the saved file: the only new key is
    // the lead marker, which an unknown-field-tolerant reader skips.
    crate::session_groups::save_session_groups(&dir, &groups).unwrap();
    let round_trip: serde_json::Value = serde_json::from_slice(
        &std::fs::read(crate::session_groups::session_groups_path(&dir)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        round_trip,
        json!([{
            "id": "session_group_legacy1",
            "name": "Core",
            "lead_unled_legacy": true,
        }]),
        "team persistence adds only the lead marker"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "timem_team_lead_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn group(id: &str, lead: Option<&str>, legacy: bool) -> crate::session_groups::SessionGroup {
    crate::session_groups::SessionGroup {
        id: id.to_string(),
        name: id.to_string(),
        system_prompt: String::new(),
        lead_session_id: lead.map(str::to_string),
        lead_unled_legacy: legacy,
    }
}

/// A store written before leads existed has no lead marker. Such a team is
/// a pre-existing team without a lead (ask on entry). A store written by
/// this build always carries the marker, and a team whose lead left is
/// saved as `false`: a restart must not mistake it for a pre-existing team
/// and defer the choice. A record that names a lead is never legacy.
#[test]
fn lead_marker_distinguishes_pre_existing_unled_teams_from_lost_leads() {
    use crate::session_groups::{load_session_groups, save_session_groups, session_groups_path};
    let dir = scratch_dir("marker");
    let path = session_groups_path(&dir);

    std::fs::write(&path, br#"[{"id":"g_old","name":"Old"}]"#).unwrap();
    let loaded = load_session_groups(&dir).unwrap();
    assert!(
        loaded[0].lead_session_id.is_none() && loaded[0].lead_unled_legacy,
        "an old store is a pre-existing unled team"
    );

    // A record naming a lead is never legacy, whatever the marker says.
    std::fs::write(
        &path,
        br#"[{"id":"g_led","name":"Led","lead_session_id":"s1","lead_unled_legacy":true}]"#,
    )
    .unwrap();
    let loaded = load_session_groups(&dir).unwrap();
    assert_eq!(loaded[0].lead_session_id.as_deref(), Some("s1"));
    assert!(
        !loaded[0].lead_unled_legacy,
        "a team with a lead is not an unled legacy team"
    );

    // A team that lost its lead is saved with the marker `false` and stays
    // so across a restart.
    let lost = vec![group("g_lost", None, false)];
    save_session_groups(&dir, &lost).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        raw[0]["lead_unled_legacy"],
        json!(false),
        "the marker is always written"
    );
    let reloaded = load_session_groups(&dir).unwrap();
    assert!(
        !reloaded[0].lead_unled_legacy,
        "a lost lead is not deferred after a restart"
    );

    // The lead is persisted by stable id and round-trips.
    let led = vec![group("g_led", Some("s1"), false)];
    save_session_groups(&dir, &led).unwrap();
    let reloaded = load_session_groups(&dir).unwrap();
    assert_eq!(reloaded[0].lead_session_id.as_deref(), Some("s1"));
    assert!(!reloaded[0].lead_unled_legacy);

    // A lead id must be a plausible stable id: never empty, bounded.
    assert_eq!(
        save_session_groups(&dir, &[group("g_bad", Some(""), false)]).unwrap_err(),
        "session_group_lead_invalid"
    );
    assert_eq!(
        save_session_groups(&dir, &[group("g_bad", Some(&"x".repeat(161)), false)]).unwrap_err(),
        "session_group_lead_invalid"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The roster keeps the lead visible in a team larger than the member cap:
/// the caller lists the lead first, and the renderer must mark it before
/// the cap cuts the list. The reading Session that is the lead is told so
/// in the first line; a peer lead is marked on its line.
#[test]
fn resident_team_block_keeps_the_lead_visible_past_the_member_cap() {
    // A team one over the cap whose lead sorts last by name: the caller
    // (`resident_team_for`) lists the lead first, so it survives the cap.
    let mut peers: Vec<SessionRosterEntry> = (0..MAX_TEAM_ROSTER_MEMBERS)
        .map(|i| peer(&format!("m{i:02}"), &format!("id_{i}")))
        .collect();
    peers.push(SessionRosterEntry {
        is_lead: true,
        ..peer("Zed", "id_zed")
    });
    peers.sort_by(|a, b| {
        b.is_lead
            .cmp(&a.is_lead)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    let block = render_resident_team("Big", &peers, false);
    assert!(block.contains("- Zed (id_zed) — team lead\n"), "{block}");
    assert!(
        block.contains("... and 1 more members (not listed)"),
        "{block}"
    );
    assert!(!block.contains("- m23 "), "the cap still holds: {block}");
    assert_eq!(
        block.lines().filter(|l| l.contains("— team lead")).count(),
        1,
        "{block}"
    );

    let self_lead = render_resident_team("Solo", &[], true);
    assert!(
        self_lead.starts_with(
            "You are currently in team \"Solo\". You are the team lead. Other members:\n- (no other members yet)\n"
        ),
        "{self_lead}"
    );
    assert!(
        !self_lead.contains("— team lead"),
        "the reader's own line is never listed: {self_lead}"
    );
    // The collaboration sentence closes the roster; the lead's guide pointer
    // is added by Core, not here.
    let (roster, tail) = self_lead
        .split_once("Fulfill your own responsibilities according to the team's role assignments (if any), and collaborate effectively with other agents.")
        .expect("the collaboration sentence");
    assert!(roster.ends_with("- (no other members yet)\n"), "{roster}");
    assert!(
        tail.trim().is_empty(),
        "nothing follows the collaboration sentence: {tail}"
    );
    assert!(!self_lead.contains("Role guide"), "{self_lead}");
}
