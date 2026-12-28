//! The team manifest store (`session_groups.json`) around team-defined
//! roles: what is written, what is read back, and what is refused closed.
//!
//! Rules under test:
//! - A team that defines roles of its own is written as version 3; a team
//!   of built-in roles only stays version 2, byte for byte the shape older
//!   builds read.
//! - A version 3 record round-trips whole (roles, member role keys, index
//!   counters), and a record of an unknown version is kept verbatim.
//! - A record that names a member's role by a key no role defines, or a
//!   version 2 record that carries roles, is refused instead of guessed.
//! - A team-defined role is never an admin: the admin count stays exactly
//!   one, whatever roles the team adds.

use super::*;
use serde_json::json;

fn scratch_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "timem_group_store_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn custom_member(id: &str, role: &TeamRoleKey, index: u32) -> TeamMember {
    TeamMember {
        session_id: id.to_string(),
        display_name: Some(format!("设计师-{index}")),
        role: Some(role.clone()),
        index: Some(index),
        role_name: None,
        archived: false,
    }
}

fn custom_team(id: &str) -> SessionGroup {
    let mut group = new_session_group(id.to_string(), "Studio".to_string());
    group.roles = vec![TeamCustomRole {
        id: "team_role_1_0".to_string(),
        name: "设计师".to_string(),
        duty: "负责视觉设计与实现".to_string(),
    }];
    let custom = TeamRoleKey::custom("team_role_1_0");
    group.members = vec![
        TeamMember {
            session_id: "s_admin".to_string(),
            display_name: Some("管理员-1".to_string()),
            role: Some(TeamRoleKey::builtin(TeamRole::Admin)),
            index: Some(1),
            role_name: None,
            archived: false,
        },
        custom_member("s_d1", &custom, 1),
        custom_member("s_d2", &custom, 2),
    ];
    group.repair_next_index();
    group
}

/// A team that defines roles of its own is written as version 3 and reads
/// back whole: its roles, each member's role key and the index counters.
/// The counters are per role, so a role the team defines never reuses an
/// index of another role.
#[test]
fn a_team_with_its_own_roles_round_trips_as_version_three() {
    let dir = scratch_dir("round_trip");
    let mut group = custom_team("g_custom");
    group.version = Some(group.stored_version());
    assert_eq!(group.stored_version(), SESSION_GROUP_VERSION_CUSTOM_ROLES);
    save_session_groups(&dir, std::slice::from_ref(&group)).unwrap();

    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(session_groups_path(&dir)).unwrap()).unwrap();
    assert_eq!(raw[0]["version"], json!(3), "a team with its own roles");
    assert_eq!(
        raw[0]["roles"],
        json!([{"id": "team_role_1_0", "name": "设计师", "duty": "负责视觉设计与实现"}]),
        "only the structural role data is stored, never a work guidance"
    );
    assert_eq!(
        raw[0]["members"][1]["role"],
        json!("custom:team_role_1_0"),
        "a team-defined role is stored by its key"
    );
    assert_eq!(
        raw[0]["next_index"]["custom:team_role_1_0"],
        json!(3),
        "the role has its own counter"
    );

    let loaded = load_session_groups(&dir, &|_| Vec::new()).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].version, Some(3));
    assert_eq!(loaded[0].roles, group.roles);
    assert_eq!(loaded[0].members, group.members);
    assert_eq!(
        loaded[0].next_index[&TeamRoleKey::custom("team_role_1_0")],
        3
    );
    assert_eq!(
        loaded[0].role_label(&TeamRoleKey::custom("team_role_1_0")),
        Some("设计师"),
        "the label the product shows follows the manifest"
    );
    assert_eq!(
        loaded[0].role_label(&TeamRoleKey::builtin(TeamRole::Admin)),
        Some("管理员"),
        "a built-in role keeps its own label"
    );
    assert_eq!(
        loaded[0].role_rank(&TeamRoleKey::custom("team_role_1_0")),
        TeamRole::LIST.len(),
        "a team-defined role lists after the built-in ones"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A team of built-in roles only keeps the version older builds read: its
/// record carries no `roles` field at all, so nothing moves for it.
#[test]
fn a_built_in_only_team_stays_version_two_without_roles() {
    let dir = scratch_dir("builtin_only");
    let mut group = new_session_group("g_plain".to_string(), "Plain".to_string());
    group.members = vec![TeamMember {
        session_id: "s_admin".to_string(),
        display_name: Some("管理员-1".to_string()),
        role: Some(TeamRoleKey::builtin(TeamRole::Admin)),
        index: Some(1),
        role_name: None,
        archived: false,
    }];
    group.repair_next_index();
    assert_eq!(group.stored_version(), SESSION_GROUP_VERSION);
    save_session_groups(&dir, std::slice::from_ref(&group)).unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(session_groups_path(&dir)).unwrap()).unwrap();
    assert_eq!(raw[0]["version"], json!(2));
    assert_eq!(
        raw[0].get("roles"),
        None,
        "a built-in only team carries no roles field"
    );
    assert_eq!(raw[0]["members"][0]["role"], json!("admin"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A record this build cannot trust is refused closed: a version 2 record
/// cannot carry roles (no writer produces that), and a member whose role key
/// names a role the team does not define is refused rather than taken for an
/// ordinary member.
#[test]
fn a_torn_custom_role_record_is_refused() {
    let dir = scratch_dir("torn");
    let path = session_groups_path(&dir);
    let record = |version: u32, roles: serde_json::Value, role: &str| {
        json!([{
            "id": "g_torn",
            "name": "Torn",
            "version": version,
            "roles": roles,
            "members": [
                {"session_id": "s_admin", "display_name": "管理员-1", "role": "admin", "index": 1},
                {"session_id": "s_x", "display_name": "设计师-1", "role": role, "index": 1}
            ],
            "next_index": {"admin": 2, "custom:team_role_1_0": 2}
        }])
    };
    let roles = json!([{"id": "team_role_1_0", "name": "设计师", "duty": "负责视觉设计与实现"}]);
    std::fs::write(
        &path,
        serde_json::to_vec(&record(2, roles.clone(), "custom:team_role_1_0")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        load_session_groups(&dir, &|_| Vec::new()).unwrap_err(),
        "session_group_store_invalid",
        "a version 2 record never carries roles"
    );
    std::fs::write(
        &path,
        serde_json::to_vec(&record(3, roles.clone(), "custom:team_role_gone")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        load_session_groups(&dir, &|_| Vec::new()).unwrap_err(),
        "session_group_member_role_unknown",
        "a role key no role defines is refused"
    );
    std::fs::write(
        &path,
        serde_json::to_vec(&record(3, roles, "not-a-key")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        load_session_groups(&dir, &|_| Vec::new()).unwrap_err(),
        "session_group_member_role_unknown",
        "a key of neither shape is refused"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A team-defined role never counts as an admin: the admin is still exactly
/// one built-in admin, and a team without one is refused whatever custom
/// roles it defines.
#[test]
fn a_team_defined_role_is_never_the_admin() {
    let mut group = custom_team("g_no_admin");
    group
        .members
        .retain(|member| member.session_id != "s_admin");
    assert_eq!(
        validate_session_groups(std::slice::from_ref(&group)).unwrap_err(),
        "session_group_admin_missing"
    );
    // Two admins stay refused, and a custom role in the team does not make
    // a second admin legal.
    let mut two = custom_team("g_two_admins");
    two.members.push(TeamMember {
        session_id: "s_admin2".to_string(),
        display_name: Some("管理员-2".to_string()),
        role: Some(TeamRoleKey::builtin(TeamRole::Admin)),
        index: Some(2),
        role_name: None,
        archived: false,
    });
    assert_eq!(
        validate_session_groups(std::slice::from_ref(&two)).unwrap_err(),
        "session_group_admin_count_fixed"
    );
}

/// The team-defined roles' name and duty rules are the store's own: they are
/// validated on read as well as on write, so a hand-edited store cannot slip
/// a control character, a line break, a prompt boundary, a built-in role's
/// name or an over-long duty past this build.
#[test]
fn team_defined_role_text_is_validated_on_read() {
    let roles = |name: &str, duty: &str| {
        vec![TeamCustomRole {
            id: "team_role_1_0".to_string(),
            name: name.to_string(),
            duty: duty.to_string(),
        }]
    };
    assert_eq!(
        validate_team_custom_roles(&roles("", "d")).unwrap_err(),
        "session_group_role_name_required"
    );
    assert_eq!(
        validate_team_custom_roles(&roles(&"角".repeat(25), "d")).unwrap_err(),
        "session_group_role_name_too_long"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("设\n计", "d")).unwrap_err(),
        "session_group_role_name_contains_control_character"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("Worker", "d")).unwrap_err(),
        "session_group_role_name_reserved"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("管理员", "d")).unwrap_err(),
        "session_group_role_name_reserved"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("设计", "")).unwrap_err(),
        "session_group_role_duty_required"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("设计", &"d".repeat(201))).unwrap_err(),
        "session_group_role_duty_too_long"
    );
    assert_eq!(
        validate_team_custom_roles(&roles("设计", "a\nb")).unwrap_err(),
        "session_group_role_duty_invalid"
    );
    let boundary = agent_core::response_protocol::KNOWN_PROMPT_BOUNDARIES[0].static_end;
    assert_eq!(
        validate_team_custom_roles(&roles("设计", boundary)).unwrap_err(),
        "session_group_role_duty_invalid"
    );
    assert_eq!(
        validate_team_custom_role_name(boundary).unwrap_err(),
        "session_group_role_name_invalid",
        "a role's name may not carry a prompt boundary either"
    );
    // The whole team's duty text is bounded together.
    let many: Vec<TeamCustomRole> = (0..MAX_TEAM_CUSTOM_ROLES)
        .map(|i| TeamCustomRole {
            id: format!("team_role_1_{i}"),
            name: format!("角色{i}"),
            duty: "d".repeat(MAX_TEAM_CUSTOM_ROLE_DUTY_BYTES),
        })
        .collect();
    assert_eq!(
        validate_team_custom_roles(&many).unwrap_err(),
        "session_group_role_duty_too_long"
    );
    // Duplicate names are refused case-insensitively, duplicate ids exactly.
    assert_eq!(
        validate_team_custom_roles(&[
            TeamCustomRole {
                id: "team_role_1_0".to_string(),
                name: "Designer".to_string(),
                duty: "d".to_string(),
            },
            TeamCustomRole {
                id: "team_role_1_1".to_string(),
                name: "designer".to_string(),
                duty: "d".to_string(),
            },
        ])
        .unwrap_err(),
        "session_group_role_name_duplicate"
    );
    assert_eq!(
        validate_team_custom_roles(&[
            TeamCustomRole {
                id: "team_role_1_0".to_string(),
                name: "a".to_string(),
                duty: "d".to_string(),
            },
            TeamCustomRole {
                id: "team_role_1_0".to_string(),
                name: "b".to_string(),
                duty: "d".to_string(),
            },
        ])
        .unwrap_err(),
        "session_group_role_id_duplicate"
    );
    assert_eq!(
        validate_team_custom_roles(
            &(0..MAX_TEAM_CUSTOM_ROLES + 1)
                .map(|i| TeamCustomRole {
                    id: format!("team_role_1_{i}"),
                    name: format!("角色{i}"),
                    duty: "d".to_string(),
                })
                .collect::<Vec<_>>()
        )
        .unwrap_err(),
        "session_group_role_limit_reached"
    );
}

/// A store holding both shapes — a version 2 team and a version 3 team —
/// loads whole; editing and saving the version 2 team leaves the version 3
/// record byte for byte what it was, and a restart reads it back intact.
/// A record of an unknown version is kept verbatim beside them both.
#[test]
fn a_mixed_store_keeps_the_custom_role_team_verbatim_when_another_team_changes() {
    let dir = scratch_dir("mixed");
    let mut plain = new_session_group("g_plain".to_string(), "Plain".to_string());
    plain.members = vec![TeamMember {
        session_id: "s_plain_admin".to_string(),
        display_name: Some("管理员-1".to_string()),
        role: Some(TeamRoleKey::builtin(TeamRole::Admin)),
        index: Some(1),
        role_name: None,
        archived: false,
    }];
    plain.repair_next_index();
    let mut custom = custom_team("g_custom");
    custom.version = Some(custom.stored_version());
    let future = json!({
        "id": "g_future", "name": "Future", "version": 9, "extra_field": {"x": 1}
    });
    let mut raw = vec![
        serde_json::to_value(StoredSessionGroup::from(&plain)).unwrap(),
        serde_json::to_value(StoredSessionGroup::from(&custom)).unwrap(),
        future.clone(),
    ];
    std::fs::write(session_groups_path(&dir), serde_json::to_vec(&raw).unwrap()).unwrap();
    let loaded = load_session_groups(&dir, &|_| Vec::new()).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[1].roles.len(), 1);
    assert_eq!(loaded[2].unsupported_version, Some(9));

    // Edit the version 2 team (its name) and save the whole store.
    let before_custom = raw[1].clone();
    raw[0]["name"] = json!("Renamed");
    let mut groups = loaded.clone();
    groups[0].name = "Renamed".to_string();
    save_session_groups(&dir, &groups).unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(session_groups_path(&dir)).unwrap()).unwrap();
    assert_eq!(saved[0]["name"], json!("Renamed"));
    assert_eq!(saved[0]["version"], json!(2));
    assert_eq!(
        saved[1], before_custom,
        "the version 3 record is untouched by another team's save"
    );
    assert_eq!(saved[2], future, "an unknown version stays verbatim");

    // A restart reads every team back the same way.
    let reloaded = load_session_groups(&dir, &|_| Vec::new()).unwrap();
    assert_eq!(reloaded[1], custom);
    assert_eq!(reloaded[2].unsupported_version, Some(9));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The two byte budgets split by field: the base an older build reads stays
/// free of `roles`, which this build counts in the roster budget. So a team
/// of roles does not eat the older build's own bound on the base (an older
/// build has no `roles` in its split and would count them into its base —
/// the documented limit of the downgrade promise, not a new one).
#[test]
fn the_base_bytes_of_an_older_build_carry_no_roles() {
    let group = custom_team("g_custom");
    let record = serde_json::to_value(StoredSessionGroup::from(&group)).unwrap();
    let (base, roster) = split_record_bytes(&record);
    let roles_bytes = serde_json::to_vec_pretty(&record["roles"]).unwrap().len();
    assert!(roles_bytes > 0);
    let without_roles = {
        let mut stripped = record.clone();
        if let serde_json::Value::Object(map) = &mut stripped {
            map.remove("roles");
        }
        serde_json::to_vec_pretty(&stripped).unwrap().len()
    };
    assert!(
        base <= without_roles,
        "the base is the record without its roles-era fields"
    );
    assert!(
        roster >= roles_bytes,
        "the roles are counted in the roster budget: base {base}, roster {roster}, roles {roles_bytes}"
    );
}
