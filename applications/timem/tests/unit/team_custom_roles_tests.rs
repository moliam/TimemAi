//! Teams that define roles of their own: creation, what each member's own
//! prompt gets, what the roster shows every member, and what existing team
//! edits keep. Mounted under `server::tests`: the Host's own handlers, the
//! session store and the real restore path are driven directly.
//!
//! Rules under test, all fail closed:
//! - A role the team defines is ordinary member data: it grants nothing,
//!   it is never the admin, and its key reaches the client as
//!   `custom:<role_id>`.
//! - Its work guidance is copied once, at creation, into each member's own
//!   Agent prompt: it never enters the manifest, the projection, the roster
//!   or a runtime role prompt.
//! - The team is version 3 from the moment it exists; a team of built-in
//!   roles only stays version 2 and keeps its roster text unchanged.
//! - Existing team edits (rename, team prompt, add, archive) keep the
//!   roles, every member's role and index, and the index counters.

use super::*;
use crate::server::tests::routing_test_state;
use serde_json::json;

const CUSTOM_ROLES_TEST_PORT: u16 = 12347;

static CUSTOM_ROLES_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct HomeGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    original_home: Option<std::path::PathBuf>,
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        match self.original_home.take() {
            Some(home) => std::env::set_var("HOME", home),
            None => std::env::remove_var("HOME"),
        }
    }
}

struct Scratch {
    _home: HomeGuard,
    state: AppState,
    data_dir: std::path::PathBuf,
    space: &'static str,
}

impl Scratch {
    fn memory_dir(&self) -> std::path::PathBuf {
        self.data_dir.join(self.space).join("memory")
    }
}

fn scratch_host(tag: &str) -> Scratch {
    let lock = CUSTOM_ROLES_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let original_home = std::env::var("HOME").ok().map(std::path::PathBuf::from);
    let fake_home = std::env::temp_dir().join(format!(
        "timem_team_custom_roles_{tag}_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&fake_home).unwrap();
    std::env::set_var("HOME", &fake_home);
    let mut state = routing_test_state();
    state.sessions.lock().unwrap().clear();
    let root = std::env::temp_dir().join(unique_web_id(&format!("timem_team_custom_roles_{tag}")));
    let data_dir = root.join("data");
    std::fs::create_dir_all(&root).unwrap();
    let space = "custom_roles_mem";
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template);
    *state.mem.lock().unwrap() = WebMemState::new(data_dir.clone(), space.to_string()).unwrap();
    Scratch {
        _home: HomeGuard {
            _lock: lock,
            original_home,
        },
        state,
        data_dir,
        space,
    }
}

/// The same Host after a restart: a fresh `AppState` on the same memory
/// directory, Sessions restored from disk through the real restore path.
fn restarted(scratch: &Scratch) -> AppState {
    let mut state = routing_test_state();
    state.sessions.lock().unwrap().clear();
    state.template = scratch.state.template.clone();
    *state.mem.lock().unwrap() =
        WebMemState::new(scratch.data_dir.clone(), scratch.space.to_string()).unwrap();
    restore_stored_sessions(&state).unwrap();
    state
}

fn manifest_raw(scratch: &Scratch) -> serde_json::Value {
    let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

fn summary(state: &AppState, group_id: &str) -> crate::session_groups::SessionGroupSummary {
    current_mem_state(state)
        .unwrap()
        .session_groups
        .iter()
        .find(|group| group.id == group_id)
        .map(Into::into)
        .unwrap()
}

fn row(state: &AppState, session_id: &str) -> WebSession {
    state
        .sessions
        .lock()
        .unwrap()
        .get(session_id)
        .cloned()
        .unwrap()
}

fn create_with_roles(
    state: &AppState,
    name: &str,
    members: crate::server::SessionGroupCreateMembers,
    roles: Option<serde_json::Value>,
) -> Result<(String, String), String> {
    let Some(WireEvent::SessionGroupCreated {
        group_id,
        admin_session_id,
        ..
    }) = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("custom_team_create")),
        ClientCommand::SessionGroupCreate {
            name: name.to_string(),
            members,
            roles,
            prompts: None,
            workspace_dir: None,
        },
    )?
    else {
        panic!("session_group_created");
    };
    Ok((group_id, admin_session_id))
}

fn worker_members(worker: u32) -> crate::server::SessionGroupCreateMembers {
    crate::server::SessionGroupCreateMembers {
        worker,
        ..Default::default()
    }
}

fn member_named(
    summary: &crate::session_groups::SessionGroupSummary,
    name: &str,
) -> crate::session_groups::TeamMemberSummary {
    summary
        .members
        .iter()
        .find(|member| member.display_name == name)
        .unwrap_or_else(|| panic!("{name} in {:?}", summary.members))
        .clone()
}

fn roster_for(state: &AppState, session_id: &str) -> (String, Option<TeamRole>) {
    resident_team_for(state, session_id)
        .unwrap()
        .expect("the member has a roster")
}

/// Creating a team with roles of its own: the projection carries the roles
/// and each member's role key, the manifest is version 3 with the roles
/// (never a work guidance), the counters are per role, and each member's
/// own Agent prompt carries its role's guidance — and nothing else does.
#[test]
fn creating_a_team_with_its_own_roles_projects_them_at_version_three() {
    let scratch = scratch_host("create");
    let state = &scratch.state;
    let guidance = "按品牌规范输出视觉稿，先给方案再动手";
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "guidance": guidance, "count": 2},
        {"name": "调研员", "duty": "收集并核对资料"}
    ]);
    let (group_id, admin) = create_with_roles(state, "Studio", worker_members(1), Some(roles))
        .expect("the team is created");

    let created = summary(state, &group_id);
    assert_eq!(created.version, 3, "a team with its own roles is version 3");
    assert!(!created.migration_required);
    let designer_role = created.roles[0].clone();
    assert_eq!(designer_role.name, "设计师");
    assert_eq!(designer_role.duty, "负责视觉设计与实现");
    assert!(!designer_role.id.is_empty());
    assert_eq!(created.roles[1].name, "调研员");
    let wire = serde_json::to_string(&created).unwrap();
    assert!(
        !wire.contains(guidance),
        "the work guidance is never projected: {wire}"
    );

    let admin_member = member_named(&created, "管理员-1");
    assert_eq!(
        admin_member.role.as_ref().map(|key| key.as_str()),
        Some("admin")
    );
    let designer_key = format!("custom:{}", designer_role.id);
    let d1 = member_named(&created, "设计师-1");
    let d2 = member_named(&created, "设计师-2");
    assert_eq!(
        d1.role.as_ref().map(|key| key.as_str()),
        Some(designer_key.as_str())
    );
    assert_eq!((d1.index, d2.index), (Some(1), Some(2)));
    let researcher = member_named(&created, "调研员-1");
    assert_eq!(
        researcher.role.as_ref().map(|key| key.as_str()),
        Some(format!("custom:{}", created.roles[1].id).as_str())
    );
    assert_eq!(
        created.members.len(),
        5,
        "admin, worker, 2 designers, researcher"
    );

    // The rows carry the same facts, the role as its key.
    let d1_row = row(state, &d1.session_id);
    assert_eq!(
        d1_row.team_role.as_ref().map(|key| key.as_str()),
        Some(designer_key.as_str())
    );
    assert_eq!(d1_row.team_index, Some(1));
    assert_eq!(d1_row.display_name, "设计师-1");
    assert_eq!(d1_row.input_blocked_reason, None);

    // The manifest: version 3, the roles without a guidance, per-role counters.
    let raw = manifest_raw(&scratch);
    assert_eq!(raw[0]["version"], json!(3));
    assert_eq!(
        raw[0]["roles"],
        json!([
            {"id": designer_role.id, "name": "设计师", "duty": "负责视觉设计与实现"},
            {"id": created.roles[1].id, "name": "调研员", "duty": "收集并核对资料"}
        ]),
        "never a work guidance on disk"
    );
    assert_eq!(raw[0]["next_index"][designer_key.as_str()], json!(3));

    // The work guidance reached the designer members' own Agent prompts only.
    assert_eq!(row(state, &d1.session_id).user_system_prompt, guidance);
    assert_eq!(row(state, &d2.session_id).user_system_prompt, guidance);
    assert_eq!(row(state, &researcher.session_id).user_system_prompt, "");
    assert_eq!(row(state, &admin).user_system_prompt, "");

    // A restart restores the team whole: same projection, same roster.
    let before_roster = roster_for(state, &admin).0;
    let again = restarted(&scratch);
    let after = summary(&again, &group_id);
    assert_eq!(after, created);
    assert_eq!(after.version, 3);
    assert_eq!(roster_for(&again, &admin).0, before_roster);
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

/// The roster every member reads names the team-defined roles and each
/// member's own role in brackets — quoted, so user text cannot pose as a
/// member line or a section — and never carries a member's work guidance. A
/// team of built-in roles only keeps the roster it always had.
#[test]
fn the_roster_shows_team_defined_roles_and_never_a_guidance() {
    let scratch = scratch_host("roster");
    let state = &scratch.state;
    let guidance = "只给你自己的秘密指导";
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "guidance": guidance, "count": 1}
    ]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let roster = roster_for(state, &admin).0;
    assert!(
        roster.contains("Custom roles in this team:\n- \"设计师\": \"负责视觉设计与实现\"\n"),
        "{roster}"
    );
    assert!(
        roster.contains("- \"管理员-1\" (id_") && roster.contains("(you) [\"管理员\"]\n"),
        "each member's role is explicit data: {roster}"
    );
    assert!(roster.contains("- \"设计师-1\" (id_"), "{roster}");
    assert!(roster.contains("[\"设计师\"]\n"), "{roster}");
    assert!(
        !roster.contains(guidance),
        "a member's work guidance never reaches the roster: {roster}"
    );
    // Every member reads the same roster text, the reader's own line marked.
    let designer_id = member_named(&summary(state, &group_id), "设计师-1").session_id;
    let designer_roster = roster_for(state, &designer_id).0;
    assert_eq!(
        designer_roster.replace("(you) ", ""),
        roster.replace("(you) ", "")
    );
    assert!(
        !designer_roster.contains(guidance),
        "the designer reads no more than anyone else: {designer_roster}"
    );

    // A team of built-in roles only: the roster text is what it always was.
    let (plain_id, plain_admin) =
        create_with_roles(state, "Plain", worker_members(1), None).expect("created");
    assert_eq!(summary(state, &plain_id).version, 2);
    let plain = roster_for(state, &plain_admin).0;
    assert!(
        !plain.contains("Custom roles in this team") && !plain.contains("[\""),
        "no role labels and no section for built-in roles only: {plain}"
    );
    assert!(plain.contains("(you)\n"), "{plain}");
}

/// A member of a team-defined role is an ordinary member: no built-in role
/// reaches Core for it (`session_team_role` is absent) and no runtime role
/// prompt is given to its worker, whatever was stored on the row. A member
/// of a built-in role is unaffected.
#[test]
fn a_team_defined_role_member_gets_no_runtime_role_prompt() {
    let scratch = scratch_host("role_prompt");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 1}]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let summary = summary(state, &group_id);
    let designer_id = member_named(&summary, "设计师-1").session_id;
    let worker_id = member_named(&summary, "Worker-1").session_id;
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&admin).unwrap().role_system_prompt = "ADMIN_ROLE".to_string();
        sessions.get_mut(&worker_id).unwrap().role_system_prompt = "WORKER_ROLE".to_string();
        sessions.get_mut(&designer_id).unwrap().role_system_prompt = "CUSTOM_ROLE".to_string();
    }
    assert_eq!(
        role_system_prompt_for(state, &designer_id),
        "",
        "a team-defined role carries no runtime role prompt"
    );
    assert_eq!(role_system_prompt_for(state, &worker_id), "WORKER_ROLE");
    assert_eq!(role_system_prompt_for(state, &admin), "ADMIN_ROLE");
    assert_eq!(roster_for(state, &designer_id).1, None);
    assert_eq!(
        roster_for(state, &worker_id).1,
        Some(TeamRole::Worker),
        "the role a built-in member carries to Core is unchanged"
    );
}

/// The roles' own rules are judged by the Host before anything exists: a
/// refusal leaves no team, no Session and no file behind.
#[test]
fn bad_role_input_is_refused_before_anything_exists() {
    let scratch = scratch_host("refuse");
    let state = &scratch.state;
    let sessions_before = state.sessions.lock().unwrap().len();
    let long_duty = "d".repeat(201);
    let long_guidance = "g".repeat(agent_core::MAX_USER_SYSTEM_PROMPT_BYTES + 1);
    let boundary = agent_core::response_protocol::KNOWN_PROMPT_BOUNDARIES[0].static_end;
    let cases: Vec<(
        serde_json::Value,
        crate::server::SessionGroupCreateMembers,
        &str,
    )> = vec![
        (
            json!([{"name": "", "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_required",
        ),
        (
            json!([{"name": "角".repeat(25), "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_too_long",
        ),
        (
            json!([{"name": "a\tb", "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_contains_control_character",
        ),
        (
            json!([{"name": "管理员", "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_reserved",
        ),
        (
            json!([{"name": "worker", "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_reserved",
        ),
        (
            json!([{"name": boundary, "duty": "d"}]),
            worker_members(0),
            "session_group_role_name_invalid",
        ),
        (
            json!([{"name": "设计", "duty": "d"}, {"name": "设计", "duty": "e"}]),
            worker_members(0),
            "session_group_role_name_duplicate",
        ),
        (
            json!([{"name": "设计", "duty": ""}]),
            worker_members(0),
            "session_group_role_duty_required",
        ),
        (
            json!([{"name": "设计", "duty": long_duty}]),
            worker_members(0),
            "session_group_role_duty_too_long",
        ),
        (
            json!([{"name": "设计", "duty": "a\nb"}]),
            worker_members(0),
            "session_group_role_duty_invalid",
        ),
        (
            json!([{"name": "设计", "duty": boundary}]),
            worker_members(0),
            "session_group_role_duty_invalid",
        ),
        (
            json!([{"name": "设计", "duty": "d", "count": 0}]),
            worker_members(0),
            "session_group_role_count_invalid",
        ),
        (
            json!([{"name": "设计", "duty": "d", "extra": 1}]),
            worker_members(0),
            "session_group_role_invalid",
        ),
        (
            json!("not an array"),
            worker_members(0),
            "session_group_role_invalid",
        ),
        (
            json!([{"name": "设计", "duty": "d", "guidance": long_guidance}]),
            worker_members(0),
            "session_group_create_prompt_too_large",
        ),
        (
            json!([{"name": "设计", "duty": "d", "count": 24}]),
            worker_members(0),
            "session_group_role_limit",
        ),
        (
            json!([{"name": "设计", "duty": "d", "count": 21}]),
            worker_members(3),
            "session_group_role_limit",
        ),
        (
            json!((0..crate::session_groups::MAX_TEAM_CUSTOM_ROLES + 1)
                .map(|i| json!({"name": format!("角色{i}"), "duty": "d"}))
                .collect::<Vec<_>>()),
            worker_members(0),
            "session_group_role_limit_reached",
        ),
    ];
    for (roles, members, expected) in cases {
        let error = create_with_roles(state, "Refused", members, Some(roles.clone()))
            .expect_err(&format!("refused: {roles}"));
        assert_eq!(error, expected, "for roles {roles}");
        assert_eq!(
            state.sessions.lock().unwrap().len(),
            sessions_before,
            "no Agent is left behind: {roles}"
        );
        assert_eq!(
            current_mem_state(state).unwrap().session_groups.len(),
            0,
            "no team is left behind: {roles}"
        );
        assert!(
            !crate::session_groups::session_groups_path(&scratch.memory_dir()).exists(),
            "no manifest is written: {roles}"
        );
    }
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

/// The existing team edits keep a team's own roles: renaming the team, its
/// shared prompt, adding a built-in member and archiving a role's member
/// leave the roles, every member's role key and index, and the counters as
/// they were. An archived member keeps its role, name and index.
#[test]
fn existing_team_edits_keep_the_team_defined_roles_and_their_members() {
    let scratch = scratch_host("edits");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 1}]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer = member_named(&before, "设计师-1");
    let designer_key = format!("custom:{}", before.roles[0].id);

    // Rename the team.
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("rename")),
        ClientCommand::SessionGroupUpdate {
            group_id: group_id.clone(),
            name: "Studio 2".to_string(),
        },
    )
    .expect("renamed");
    // Replace its shared prompt.
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("prompt")),
        ClientCommand::SessionGroupSystemPromptUpdate {
            session_id: admin.clone(),
            group_id: group_id.clone(),
            text: "团队共享提示".to_string(),
            previous: String::new(),
        },
    )
    .expect("prompt set");
    // Add a built-in member and archive the designer in one edit.
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("members")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: worker_members(1).into(),
            remove: vec![designer.session_id.clone()],
        },
    )
    .expect("member update");

    let after = summary(state, &group_id);
    assert_eq!(after.version, 3, "still the newer record version");
    assert_eq!(after.roles, before.roles, "the roles are kept as defined");
    assert_eq!(after.name, "Studio 2");
    assert!(after.has_system_prompt);
    let archived = member_named(&after, "设计师-1");
    assert!(archived.archived, "archived, not removed");
    assert_eq!(
        archived.role.as_ref().map(|key| key.as_str()),
        Some(designer_key.as_str()),
        "an archived member keeps its role"
    );
    assert_eq!(archived.index, Some(1));
    assert_eq!(
        member_named(&after, "Worker-2")
            .role
            .as_ref()
            .map(|key| key.as_str()),
        Some("worker")
    );
    assert_eq!(
        row(state, &designer.session_id)
            .team_role
            .as_ref()
            .map(|key| key.as_str()),
        Some(designer_key.as_str())
    );

    // The manifest keeps the roles, the counters and the archived member.
    let raw = manifest_raw(&scratch);
    assert_eq!(raw[0]["version"], json!(3));
    assert_eq!(raw[0]["roles"][0]["name"], json!("设计师"));
    assert_eq!(raw[0]["next_index"][designer_key.as_str()], json!(2));
    assert_eq!(raw[0]["next_index"]["worker"], json!(3));

    // A restart reads every one of those facts back the same.
    let again = restarted(&scratch);
    assert_eq!(summary(&again, &group_id), after);
    let roster = roster_for(&again, &admin).0;
    assert!(roster.contains("Custom roles in this team:"), "{roster}");
    assert!(
        !roster.contains("设计师-1"),
        "an archived member is not listed: {roster}"
    );
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

fn custom_map(entries: &[(&str, serde_json::Value)]) -> serde_json::Value {
    serde_json::Value::Object(
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.clone()))
            .collect(),
    )
}

fn member_add(
    worker: u32,
    custom: Option<serde_json::Value>,
) -> crate::server::SessionGroupMemberAdd {
    crate::server::SessionGroupMemberAdd {
        worker,
        custom,
        ..Default::default()
    }
}

fn update_members(
    state: &AppState,
    group_id: &str,
    add: crate::server::SessionGroupMemberAdd,
    remove: Vec<String>,
) -> Result<Option<WireEvent>, String> {
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("custom_team_members")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.to_string(),
            add,
            remove,
        },
    )
}

/// A member of a team-defined role can be added after the team exists:
/// addressed by its role's stable id, created in the team's role order,
/// taking the next index of its role (an archived member's number is never
/// reused), named `<role name>-<index>`, and starting with no work
/// guidance — guidance is copied once, at creation, and never carried by a
/// later addition. It is an ordinary member: no runtime role prompt, never
/// the admin. A restart reads it all back the same.
#[test]
fn adding_members_of_a_team_defined_role_continues_numbering_without_guidance() {
    let scratch = scratch_host("add_custom");
    let state = &scratch.state;
    let guidance = "只给建队那一名设计师的指导";
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "guidance": guidance, "count": 1},
        {"name": "调研员", "duty": "收集并核对资料", "count": 1}
    ]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_role_id = before.roles[0].id.clone();
    let researcher_role_id = before.roles[1].id.clone();
    let designer_key = format!("custom:{designer_role_id}");
    let researcher_key = format!("custom:{researcher_role_id}");
    let first_designer = member_named(&before, "设计师-1");

    // Archive the designer the team was created with: its number stays
    // taken and is never handed out again.
    update_members(
        state,
        &group_id,
        Default::default(),
        vec![first_designer.session_id.clone()],
    )
    .expect("archived");
    assert!(row(state, &first_designer.session_id).archived);

    // Two designers and one researcher in one edit, the request naming the
    // roles in the reverse of the team's own role order.
    let result = update_members(
        state,
        &group_id,
        member_add(
            0,
            Some(custom_map(&[
                (researcher_role_id.as_str(), json!(1)),
                (designer_role_id.as_str(), json!(2)),
            ])),
        ),
        Vec::new(),
    )
    .expect("added");
    assert!(
        matches!(
            result,
            Some(WireEvent::SessionGroupMemberResult { notified: None, .. })
        ),
        "the admin was told the edit is on disk: {result:?}"
    );

    let after = summary(state, &group_id);
    assert_eq!(after.version, 3);
    assert_eq!(
        after.roles, before.roles,
        "roles are not changed by additions"
    );
    let d2 = member_named(&after, "设计师-2");
    let d3 = member_named(&after, "设计师-3");
    let r2 = member_named(&after, "调研员-2");
    assert_eq!(
        (d2.index, d3.index, r2.index),
        (Some(2), Some(3), Some(2)),
        "an archived member's number is never reused"
    );
    for (member, expected_key) in [
        (&d2, &designer_key),
        (&d3, &designer_key),
        (&r2, &researcher_key),
    ] {
        assert_eq!(
            member.role.as_ref().map(|key| key.as_str()),
            Some(expected_key.as_str())
        );
        assert!(!member.archived);
        let added_row = row(state, &member.session_id);
        assert_eq!(
            added_row.team_role.as_ref().map(|key| key.as_str()),
            Some(expected_key.as_str())
        );
        assert_eq!(added_row.display_name, member.display_name.clone());
        assert_eq!(
            added_row.input_blocked_reason, None,
            "an added member may work"
        );
        assert_eq!(
            added_row.user_system_prompt, "",
            "a later addition starts with no creation guidance"
        );
        assert_eq!(
            added_row.role_system_prompt, "",
            "a team-defined role carries no runtime role prompt"
        );
    }
    assert!(
        member_named(&after, "设计师-1").archived,
        "the archived member is kept, not replaced"
    );

    // The manifest keeps the counters going forward, never back.
    let raw = manifest_raw(&scratch);
    assert_eq!(raw[0]["version"], json!(3));
    assert_eq!(raw[0]["next_index"][designer_key.as_str()], json!(4));
    assert_eq!(raw[0]["next_index"][researcher_key.as_str()], json!(3));
    assert!(
        !serde_json::to_string(&after).unwrap().contains(guidance),
        "the creation guidance stays out of the projection"
    );

    // The roster every member reads lists the new members by their role
    // and still carries no guidance.
    let roster = roster_for(state, &admin).0;
    assert!(roster.contains("- \"设计师-2\" (id_"), "{roster}");
    assert!(roster.contains("- \"设计师-3\" (id_"), "{roster}");
    assert!(roster.contains("- \"调研员-2\" (id_"), "{roster}");
    assert!(roster.contains("(you) [\"管理员\"]\n"), "{roster}");
    assert!(!roster.contains(guidance), "{roster}");
    assert!(
        !roster.contains("设计师-1"),
        "an archived member is not listed: {roster}"
    );

    // A restart restores the same team and the same roster.
    let again = restarted(&scratch);
    assert_eq!(summary(&again, &group_id), after);
    assert_eq!(roster_for(&again, &admin).0, roster);
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

/// The cap is judged on the whole edit's result: a team-defined-role
/// addition that would push the active count over the cap is refused whole,
/// while removing one member and adding one lands the same count and is
/// allowed. A refusal creates no Agent and archives no one.
#[test]
fn team_defined_role_additions_are_judged_with_the_whole_edit_against_the_cap() {
    let scratch = scratch_host("custom_cap");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 3}]);
    // admin 1 + worker 20 + designers 3 = 24 active, at the cap.
    let (group_id, _admin) =
        create_with_roles(state, "Studio", worker_members(20), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    assert_eq!(
        before
            .members
            .iter()
            .filter(|member| !member.archived)
            .count(),
        24
    );
    let designer_role_id = before.roles[0].id.clone();
    let worker_1 = member_named(&before, "Worker-1").session_id;
    let manifest_before = manifest_raw(&scratch);
    let sessions_before = state.sessions.lock().unwrap().len();

    // Adding one over the cap: refused whole.
    let error = update_members(
        state,
        &group_id,
        member_add(
            0,
            Some(custom_map(&[(designer_role_id.as_str(), json!(1))])),
        ),
        Vec::new(),
    )
    .expect_err("over the cap");
    assert_eq!(error, "session_group_role_limit");
    assert_eq!(summary(state, &group_id), before);
    assert_eq!(manifest_raw(&scratch), manifest_before, "nothing written");
    assert_eq!(state.sessions.lock().unwrap().len(), sessions_before);
    assert!(!row(state, &worker_1).archived);

    // Removing one and adding one team-defined-role member: same count,
    // allowed in one atomic edit.
    update_members(
        state,
        &group_id,
        member_add(
            0,
            Some(custom_map(&[(designer_role_id.as_str(), json!(1))])),
        ),
        vec![worker_1.clone()],
    )
    .expect("an equal swap lands the same count");
    let after = summary(state, &group_id);
    assert_eq!(
        after
            .members
            .iter()
            .filter(|member| !member.archived)
            .count(),
        24
    );
    assert!(member_named(&after, "Worker-1").archived);
    assert_eq!(member_named(&after, "设计师-4").index, Some(4));
    assert!(
        row(state, &worker_1).archived,
        "the edited member is archived"
    );
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

/// Every way of asking for team-defined-role members wrongly is refused
/// before anything exists: the refusal names one stable code, changes no
/// member (a valid removal in the same edit is not applied either),
/// creates no Agent and leaves the manifest byte for byte the same. An
/// explicit `members.custom` on creation is refused the same way, while an
/// empty one counts as absent.
#[test]
fn bad_custom_additions_are_refused_atomically() {
    let scratch = scratch_host("custom_refuse");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 1}]);
    let (group_id, _admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let role_id = before.roles[0].id.clone();
    let worker_1 = member_named(&before, "Worker-1").session_id;
    let manifest_before = manifest_raw(&scratch);
    let sessions_before = state.sessions.lock().unwrap().len();

    let cases: Vec<(Option<serde_json::Value>, &str)> = vec![
        (
            Some(custom_map(&[("team_role_missing", json!(1))])),
            "session_group_role_unknown",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!(0))])),
            "session_group_role_count_invalid",
        ),
        (
            Some(custom_map(&[("team_role_missing", json!(0))])),
            "session_group_role_count_invalid",
        ),
        (Some(json!("designer")), "session_group_role_invalid"),
        (Some(json!([1])), "session_group_role_invalid"),
        (
            Some(custom_map(&[(role_id.as_str(), json!(1.5))])),
            "session_group_role_invalid",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!(-1))])),
            "session_group_role_invalid",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!("1"))])),
            "session_group_role_invalid",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!(true))])),
            "session_group_role_invalid",
        ),
        (
            // A malformed entry refuses the whole map before any count is
            // read: the zero beside it is not the reason reported.
            Some(custom_map(&[
                (role_id.as_str(), json!(0)),
                ("team_role_missing", json!(-1)),
            ])),
            "session_group_role_invalid",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!(24))])),
            "session_group_role_limit",
        ),
        (
            Some(custom_map(&[(role_id.as_str(), json!(u64::MAX))])),
            "session_group_role_limit",
        ),
    ];
    for (custom, expected) in cases {
        let error = update_members(
            state,
            &group_id,
            member_add(0, custom.clone()),
            vec![worker_1.clone()],
        )
        .expect_err(&format!("refused: {custom:?}"));
        assert_eq!(error, expected, "for custom {custom:?}");
        assert_eq!(
            summary(state, &group_id),
            before,
            "nothing changed: {custom:?}"
        );
        assert_eq!(
            manifest_raw(&scratch),
            manifest_before,
            "nothing written: {custom:?}"
        );
        assert_eq!(
            state.sessions.lock().unwrap().len(),
            sessions_before,
            "no Agent left behind: {custom:?}"
        );
        assert!(
            !row(state, &worker_1).archived,
            "the valid removal beside it is not applied: {custom:?}"
        );
    }

    // An empty or absent `custom` with nothing else is an empty edit.
    for custom in [None, Some(json!({}))] {
        let error = update_members(state, &group_id, member_add(0, custom), Vec::new())
            .expect_err("empty edit");
        assert_eq!(error, "session_group_member_update_empty");
    }

    // Creation refuses an explicit non-empty `members.custom` and creates
    // nothing; an empty one is absent.
    let error = create_with_roles(
        state,
        "Misuse",
        crate::server::SessionGroupCreateMembers {
            custom: Some(custom_map(&[(role_id.as_str(), json!(1))])),
            ..Default::default()
        },
        None,
    )
    .expect_err("creation misuse");
    assert_eq!(error, "session_group_role_invalid");
    assert_eq!(
        state.sessions.lock().unwrap().len(),
        sessions_before,
        "no Agent from a refused creation"
    );
    assert_eq!(
        current_mem_state(state).unwrap().session_groups.len(),
        1,
        "no team from a refused creation"
    );
    let (empty_custom_team, _admin) = create_with_roles(
        state,
        "EmptyCustom",
        crate::server::SessionGroupCreateMembers {
            custom: Some(json!({})),
            ..Default::default()
        },
        None,
    )
    .expect("an empty custom is absent");
    assert_eq!(summary(state, &empty_custom_team).members.len(), 1);
    let _ = std::fs::remove_dir_all(&scratch.data_dir);
}

/// The wire shape of an addition names the team's own roles by id under
/// `add.custom`; the same `custom` on a creation is kept on the parsed
/// command so creation can refuse it instead of serde dropping it.
#[test]
fn the_wire_shape_of_add_custom_is_read_not_dropped() {
    let update: ClientCommand = serde_json::from_value(json!({
        "type": "session_group_member_update",
        "group_id": "g",
        "add": {"worker": 1, "custom": {"team_role_1": 2}}
    }))
    .expect("the update shape parses");
    let ClientCommand::SessionGroupMemberUpdate { add, .. } = update else {
        panic!("session_group_member_update");
    };
    assert_eq!(add.worker, 1);
    assert_eq!(
        add.parse_custom().unwrap(),
        [("team_role_1".to_string(), 2)].into_iter().collect()
    );

    let create: ClientCommand = serde_json::from_value(json!({
        "type": "session_group_create",
        "name": "T",
        "members": {"worker": 1, "custom": {"team_role_1": 1}}
    }))
    .expect("the creation shape parses");
    let ClientCommand::SessionGroupCreate { members, .. } = create else {
        panic!("session_group_create");
    };
    assert!(members.has_custom());
}
