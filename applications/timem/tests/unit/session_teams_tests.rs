use super::*;
use serde_json::json;

fn peer(name: &str, mailbox: &str) -> SessionRosterEntry {
    SessionRosterEntry {
        display_name: name.to_string(),
        mailbox: mailbox.to_string(),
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
    assert_eq!(
        tail,
        "Fulfill your own responsibilities according to the team's role assignments (if any), and collaborate effectively with other agents.",
        "the roster ends with exactly one collaboration sentence and nothing of the tool contract"
    );
    assert!(!block.contains("no other members"), "{block}");
}

#[test]
fn resident_team_block_summarises_large_teams_and_admits_empty_ones() {
    let peers: Vec<SessionRosterEntry> = (0..MAX_TEAM_ROSTER_MEMBERS + 2)
        .map(|i| peer(&format!("m{i}"), &format!("id_{i}")))
        .collect();
    let block = render_resident_team("Big", &peers);
    assert!(
        block.contains("... and 2 more members (not listed)"),
        "{block}"
    );
    assert!(
        !block.contains("- m24 "),
        "members past the cap are not listed: {block}"
    );
    let empty = render_resident_team("Lonely", &[]);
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
    // Re-saving keeps the same shape (no new keys), so an older binary that
    // reads the file later still understands it.
    crate::session_groups::save_session_groups(&dir, &groups).unwrap();
    let round_trip: serde_json::Value = serde_json::from_slice(
        &std::fs::read(crate::session_groups::session_groups_path(&dir)).unwrap(),
    )
    .unwrap();
    assert_eq!(round_trip, legacy, "team persistence must not add keys");
    let _ = std::fs::remove_dir_all(&dir);
}
