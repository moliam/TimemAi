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

fn roster_for(state: &AppState, session_id: &str) -> (String, Option<TeamMembership>) {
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

/// Confirmed self membership controls common guidance; stored role text
/// remains limited to built-in roles, even if a custom member has row text.
#[test]
fn the_host_projects_only_confirmed_self_membership_for_role_guidance() {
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
        "a team-defined role carries no stored built-in role text"
    );
    assert_eq!(role_system_prompt_for(state, &worker_id), "WORKER_ROLE");
    assert_eq!(role_system_prompt_for(state, &admin), "ADMIN_ROLE");
    assert_eq!(
        roster_for(state, &designer_id).1,
        Some(TeamMembership::Custom)
    );
    assert_eq!(
        roster_for(state, &worker_id).1,
        Some(TeamMembership::BuiltIn(TeamRole::Worker))
    );
    assert_eq!(
        roster_for(state, &admin).1,
        Some(TeamMembership::BuiltIn(TeamRole::Admin))
    );

    let edit_group = |edit: &dyn Fn(&mut crate::session_groups::SessionGroup)| {
        let mut mem = state.mem.lock().unwrap();
        edit(
            mem.session_groups
                .iter_mut()
                .find(|g| g.id == group_id)
                .unwrap(),
        );
    };
    edit_group(&|group| group.draft = true);
    assert_eq!(roster_for(state, &designer_id).1, None);
    assert_eq!(roster_for(state, &admin).1, None);
    edit_group(&|group| {
        group.draft = false;
        group.members_unverified = true;
    });
    assert_eq!(roster_for(state, &designer_id).1, None);
    edit_group(&|group| {
        group.members_unverified = false;
        let worker = group
            .members
            .iter_mut()
            .find(|m| m.session_id == worker_id)
            .unwrap();
        worker.index = None;
        // A role-like display label is not proof of membership.
        group
            .members
            .iter_mut()
            .find(|m| m.session_id == designer_id)
            .unwrap()
            .display_name = Some("管理员-1".into());
        group.roles.clear();
    });
    assert_eq!(roster_for(state, &designer_id).1, None);
    assert_eq!(roster_for(state, &worker_id).1, None);
    edit_group(&|group| {
        group
            .members
            .iter_mut()
            .find(|m| m.session_id == designer_id)
            .unwrap()
            .archived = true
    });
    assert_eq!(resident_team_for(state, &designer_id).unwrap(), None);
    edit_group(&|group| group.members.retain(|m| m.session_id != designer_id));
    assert_eq!(resident_team_for(state, &designer_id).unwrap(), None);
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
            roles: None,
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
            roles: None,
        },
    )
}

/// A roles-only edit (no member add/remove) through the real command.
fn edit_roles(
    state: &AppState,
    group_id: &str,
    roles: crate::server::SessionGroupRolesEdit,
) -> Result<Option<WireEvent>, String> {
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("custom_team_roles")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.to_string(),
            add: crate::server::SessionGroupMemberAdd::default(),
            remove: Vec::new(),
            roles: Some(roles),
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
            "a team-defined role carries no stored built-in role text"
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

// ---------------------------------------------------------------------------
// Role edits: `session_group_member_update.roles` (create, update, remove)
// ---------------------------------------------------------------------------

fn roles_edit(
    create: serde_json::Value,
    update: serde_json::Value,
    remove: Vec<String>,
) -> crate::server::SessionGroupRolesEdit {
    serde_json::from_value(json!({ "create": create, "update": update, "remove": remove }))
        .expect("the roles edit shape parses")
}

fn custom_role_id(summary: &crate::session_groups::SessionGroupSummary, name: &str) -> String {
    summary
        .roles
        .iter()
        .find(|role| role.name == name)
        .unwrap_or_else(|| panic!("{name} in {:?}", summary.roles))
        .id
        .clone()
}

/// A role is added to an existing team in one submission: defined, given
/// its members with the role's work guidance copied once into each one's
/// own Agent prompt, the team written as version 3 from now on (also when
/// the process is not restarted), and the roster every member reads shows
/// the new role and members. A restart reads it all back the same.
#[test]
fn a_role_is_created_with_its_members_and_upgrades_a_v2_team_in_place() {
    let scratch = scratch_host("roles_create");
    let state = &scratch.state;
    let (group_id, admin) =
        create_with_roles(state, "Plain", worker_members(1), None).expect("created");
    let before = summary(state, &group_id);
    assert_eq!(
        before.version, 2,
        "a team of built-in roles only starts at v2"
    );

    let guidance = "只给本次新增的评审员的指导";
    let edit = roles_edit(
        json!([{ "name": "评审员", "duty": "独立评审交付物", "guidance": guidance, "count": 2 }]),
        json!([]),
        Vec::new(),
    );
    let Some(WireEvent::SessionGroupMemberResult { notified, .. }) =
        edit_roles(state, &group_id, edit).expect("the role edit applies")
    else {
        panic!("session_group_member_result");
    };
    assert_eq!(notified, None, "members joined: the admin is told");

    let after = summary(state, &group_id);
    assert_eq!(after.version, 3, "the team is version 3 from the edit on");
    assert_eq!(after.roles.len(), 1);
    let reviewer_id = custom_role_id(&after, "评审员");
    let r1 = member_named(&after, "评审员-1");
    let r2 = member_named(&after, "评审员-2");
    assert_eq!(
        r1.role.as_ref().map(|k| k.as_str()),
        Some(format!("custom:{reviewer_id}").as_str())
    );
    assert_eq!((r1.index, r2.index), (Some(1), Some(2)));
    assert_eq!(after.members.len(), 4, "admin, worker, two reviewers");
    assert_eq!(row(state, &r1.session_id).user_system_prompt, guidance);
    assert_eq!(row(state, &r2.session_id).user_system_prompt, guidance);
    assert!(!serde_json::to_string(&after).unwrap().contains(guidance));

    let raw = manifest_raw(&scratch);
    assert_eq!(
        raw[0]["version"],
        json!(3),
        "the manifest is written as v3 now"
    );
    let roster = roster_for(state, &admin).0;
    assert!(roster.contains("- \"评审员-1\" (id_"), "{roster}");
    assert!(
        roster.contains("Custom roles in this team:\n- \"评审员\": \"独立评审交付物\"\n"),
        "{roster}"
    );

    let restarted = restarted(&scratch);
    let restored = summary(&restarted, &group_id);
    assert_eq!(restored.version, 3);
    assert_eq!(restored.roles, after.roles);
}

/// Renaming a role and re-wording its duty changes the team's definition
/// and what the roster prints at once; the members keep their role key,
/// index, product name and their own prompt. The archived member's label
/// follows the role too while the role exists.
#[test]
fn renaming_a_role_relabels_the_roster_and_keeps_members_as_they_are() {
    let scratch = scratch_host("roles_rename");
    let state = &scratch.state;
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "guidance": "建队时的指导", "count": 1},
        {"name": "调研员", "duty": "收集并核对资料", "count": 1}
    ]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let researcher = member_named(&before, "调研员-1");
    let designer = member_named(&before, "设计师-1");

    let edit = roles_edit(
        json!([]),
        json!([{ "id": designer_id, "name": " 视觉设计师 ", "duty": "负责视觉稿与走查" }]),
        Vec::new(),
    );
    let Some(WireEvent::SessionGroupMemberResult { notified, .. }) =
        edit_roles(state, &group_id, edit).expect("the rename applies")
    else {
        panic!("session_group_member_result");
    };
    assert_eq!(notified, None, "a role edit alone is no membership change");

    let after = summary(state, &group_id);
    assert_eq!(after.roles[0].name, "视觉设计师", "trimmed");
    assert_eq!(after.roles[0].duty, "负责视觉稿与走查");
    let same = member_named(&after, "设计师-1");
    assert_eq!(
        same.session_id, designer.session_id,
        "the member is not recreated"
    );
    assert_eq!(same.index, Some(1));
    assert_eq!(
        same.role_name.as_deref(),
        Some("视觉设计师"),
        "the label follows the rename"
    );
    assert_eq!(
        row(state, &designer.session_id).user_system_prompt,
        "建队时的指导",
        "an edit never touches a member's prompt"
    );
    assert_eq!(
        row(state, &designer.session_id).display_name,
        "设计师-1",
        "the product name is not regenerated"
    );

    let roster = roster_for(state, &admin).0;
    assert!(
        roster.contains("- \"设计师-1\" (id_") && roster.contains("[\"视觉设计师\"]"),
        "{roster}"
    );
    assert!(
        roster.contains("- \"视觉设计师\": \"负责视觉稿与走查\"\n"),
        "{roster}"
    );
    assert!(!roster.contains("负责视觉设计与实现"), "{roster}");

    // An archived member still shows the role's current name.
    update_members(
        state,
        &group_id,
        Default::default(),
        vec![researcher.session_id.clone()],
    )
    .expect("archive the researcher");
    let archived = summary(state, &group_id)
        .members
        .into_iter()
        .find(|member| member.session_id == researcher.session_id)
        .unwrap();
    assert!(archived.archived);
    assert_eq!(archived.role_name.as_deref(), Some("调研员"));
}

/// A role with an active member is refused for removal, whole and before
/// anything changes. Once every member of the role has left (archived in
/// an earlier edit, or archived in this very submission), the role goes:
/// the archived rows keep their role key and a readable label, and the
/// manifest keeps the role's index counter so a number is never reused.
#[test]
fn a_role_is_removed_only_once_no_active_member_keeps_it() {
    let scratch = scratch_host("roles_remove");
    let state = &scratch.state;
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "count": 1},
        {"name": "调研员", "duty": "收集并核对资料", "count": 1}
    ]);
    let (group_id, admin) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let researcher_id = custom_role_id(&before, "调研员");
    let designer = member_named(&before, "设计师-1");
    let researcher = member_named(&before, "调研员-1");

    // Active member: refused, nothing changes.
    let edit = roles_edit(json!([]), json!([]), vec![designer_id.clone()]);
    assert_eq!(
        edit_roles(state, &group_id, edit).err().as_deref(),
        Some("session_group_role_in_use")
    );
    assert_eq!(summary(state, &group_id).roles, before.roles);
    assert!(row(state, &designer.session_id)
        .input_blocked_reason
        .is_none());

    // Archived in an earlier edit: the role goes, the archived row keeps a label.
    update_members(
        state,
        &group_id,
        Default::default(),
        vec![designer.session_id.clone()],
    )
    .expect("archive the designer");
    let edit = roles_edit(json!([]), json!([]), vec![designer_id.clone()]);
    edit_roles(state, &group_id, edit).expect("the role goes once its member left");
    let after = summary(state, &group_id);
    assert_eq!(after.roles.len(), 1);
    assert_eq!(after.roles[0].id, researcher_id);
    let archived = after
        .members
        .iter()
        .find(|member| member.session_id == designer.session_id)
        .unwrap();
    assert_eq!(
        archived.role.as_ref().map(|k| k.as_str()),
        Some(format!("custom:{designer_id}").as_str())
    );
    assert_eq!(
        archived.role_name.as_deref(),
        Some("设计师"),
        "the archived row keeps the role's label"
    );
    let raw = manifest_raw(&scratch);
    assert_eq!(
        raw[0]["next_index"][format!("custom:{designer_id}").as_str()],
        json!(2),
        "the counter stays"
    );
    let roster = roster_for(state, &admin).0;
    assert!(
        !roster.contains("设计师"),
        "a removed role is gone from the roster: {roster}"
    );

    // Archived in the same submission: allowed, judged on the result.
    let edit = roles_edit(json!([]), json!([]), vec![researcher_id.clone()]);
    let result = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_and_archive")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: Default::default(),
            remove: vec![researcher.session_id.clone()],
            roles: Some(edit),
        },
    )
    .expect("archive and remove in one submission");
    assert!(matches!(
        result,
        Some(WireEvent::SessionGroupMemberResult { .. })
    ));
    let final_state = summary(state, &group_id);
    assert!(final_state.roles.is_empty(), "no role left");
    assert_eq!(
        final_state.version, 3,
        "a team that reached v3 is never written back as v2"
    );

    // The restart reads the same record.
    let restarted = restarted(&scratch);
    let restored = summary(&restarted, &group_id);
    assert!(restored.roles.is_empty());
    assert_eq!(restored.version, 3);
    let restored_archived = restored
        .members
        .iter()
        .find(|member| member.session_id == researcher.session_id)
        .unwrap();
    assert_eq!(restored_archived.role_name.as_deref(), Some("调研员"));
}

/// A version 3 record written by an older build carries no kept label; the
/// archived member of a role since removed still shows a label from its own
/// product name, never an empty role. Known degradation, not a promise.
#[test]
fn a_member_without_a_kept_label_falls_back_to_its_product_name() {
    let group = SessionGroup {
        roles: Vec::new(),
        members: vec![TeamMember {
            session_id: "s1".to_string(),
            display_name: Some("旧名-1".to_string()),
            role: Some(TeamRoleKey::custom("team_role_gone")),
            index: Some(1),
            role_name: None,
            archived: true,
        }],
        ..new_session_group("g".to_string(), "T".to_string())
    };
    assert_eq!(group.member_role_name(&group.members[0]), Some("旧名"));
}

/// A version 2 team that had its roles edited in this process (never
/// restarted) and then lost its last role is still written as version 3:
/// the version only ever goes up.
#[test]
fn the_version_only_goes_up_within_one_process() {
    let scratch = scratch_host("roles_version");
    let state = &scratch.state;
    let (group_id, _) =
        create_with_roles(state, "Plain", worker_members(1), None).expect("created");
    let edit = roles_edit(
        json!([{ "name": "评审员", "duty": "独立评审交付物", "count": 1 }]),
        json!([]),
        Vec::new(),
    );
    edit_roles(state, &group_id, edit).expect("create");
    assert_eq!(summary(state, &group_id).version, 3);
    let reviewer = custom_role_id(&summary(state, &group_id), "评审员");
    let reviewer_member = member_named(&summary(state, &group_id), "评审员-1");
    let edit = roles_edit(json!([]), json!([]), vec![reviewer]);
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_last")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: Default::default(),
            remove: vec![reviewer_member.session_id.clone()],
            roles: Some(edit),
        },
    )
    .expect("archive and remove");
    assert_eq!(summary(state, &group_id).version, 3, "never back to 2");
    assert_eq!(
        manifest_raw(&scratch)[0]["version"],
        json!(3),
        "the disk says 3"
    );
}

/// Every refusal is atomic and names one stable reason: structure, unknown
/// ids, duplicate or reserved names, blank fields, a zero count, the role
/// and member caps, and the duties total judged on the result. Nothing
/// changes on any of them: not the roles, not the members, not the rows.
#[test]
fn role_edit_refusals_are_atomic_and_stable() {
    let scratch = scratch_host("roles_refuse");
    let state = &scratch.state;
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "count": 1},
        {"name": "调研员", "duty": "收集并核对资料", "count": 1}
    ]);
    let (group_id, _) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let researcher_id = custom_role_id(&before, "调研员");
    let sessions_before: Vec<String> = before
        .members
        .iter()
        .map(|m| m.session_id.clone())
        .collect();
    let rows_before: Vec<String> = sessions_before
        .iter()
        .map(|id| row(state, id).display_name.clone())
        .collect();

    let cases: Vec<(crate::server::SessionGroupRolesEdit, &str)> = vec![
        // unknown id on update / remove
        (roles_edit(json!([]), json!([{ "id": "team_role_nope", "name": "x" }]), vec![]), "session_group_role_unknown"),
        (roles_edit(json!([]), json!([]), vec!["team_role_nope".to_string()]), "session_group_role_unknown"),
        // bare update entry
        (roles_edit(json!([]), json!([{ "id": designer_id }]), vec![]), "session_group_role_invalid"),
        // same id twice in update, or in update and remove
        (roles_edit(json!([]), json!([{ "id": designer_id, "name": "a" }, { "id": designer_id, "duty": "b" }]), vec![]), "session_group_role_invalid"),
        (roles_edit(json!([]), json!([{ "id": designer_id, "name": "a" }]), vec![designer_id.clone()]), "session_group_role_invalid"),
        // duplicate / reserved / blank / too long names
        (roles_edit(json!([{ "name": "设计师", "duty": "x", "count": 1 }]), json!([]), vec![]), "session_group_role_name_duplicate"),
        (roles_edit(json!([{ "name": "Worker", "duty": "x", "count": 1 }]), json!([]), vec![]), "session_group_role_name_reserved"),
        (roles_edit(json!([{ "name": "   ", "duty": "x", "count": 1 }]), json!([]), vec![]), "session_group_role_name_required"),
        (roles_edit(json!([{ "name": "评", "duty": "   ", "count": 1 }]), json!([]), vec![]), "session_group_role_duty_required"),
        (roles_edit(json!([]), json!([{ "id": researcher_id, "name": "设计师" }]), vec![]), "session_group_role_name_duplicate"),
        (roles_edit(json!([]), json!([{ "id": researcher_id, "duty": "" }]), vec![]), "session_group_role_duty_required"),
        // zero count
        (roles_edit(json!([{ "name": "评审员", "duty": "x", "count": 0 }]), json!([]), vec![]), "session_group_role_count_invalid"),
        // duties total judged on the result: 6 roles of 170 bytes join the 2
        // roles (51 bytes) the team has: 1071 > 1024
        (
            roles_edit(
                json!((0..6).map(|i| json!({ "name": format!("角色{i}"), "duty": "x".repeat(170), "count": 1 })).collect::<Vec<_>>()),
                json!([]),
                vec![],
            ),
            "session_group_role_duty_too_long",
        ),
    ];
    for (edit, reason) in cases {
        let error = edit_roles(state, &group_id, edit)
            .err()
            .unwrap_or_else(|| panic!("{reason} is refused"));
        assert_eq!(error, reason);
        let now = summary(state, &group_id);
        assert_eq!(now.roles, before.roles, "{reason}: roles untouched");
        assert_eq!(now.members, before.members, "{reason}: members untouched");
    }
    for (id, name) in sessions_before.iter().zip(&rows_before) {
        assert_eq!(&row(state, id).display_name, name);
    }

    // Caps: more than 8 roles in one edit; the member cap judged with the
    // created roles' members (23 active + a role of 2 members > 24).
    let eight: Vec<_> = (0..9)
        .map(|i| json!({ "name": format!("角色{i}"), "duty": "x", "count": 1 }))
        .collect();
    let error = edit_roles(
        state,
        &group_id,
        roles_edit(json!(eight), json!([]), vec![]),
    )
    .err()
    .unwrap();
    assert_eq!(error, "session_group_role_limit_reached");
    assert_eq!(summary(state, &group_id).roles, before.roles);
    let error = edit_roles(
        state,
        &group_id,
        roles_edit(
            json!([{ "name": "评审员", "duty": "x", "count": 25 }]),
            json!([]),
            vec![],
        ),
    )
    .err()
    .unwrap();
    assert_eq!(error, "session_group_role_limit");
    assert_eq!(summary(state, &group_id).roles, before.roles);
}

/// The wire shape is strict: an `id` on a creation, a `guidance` on an
/// update, an unknown key, or a missing `count` is refused, never dropped.
/// `add.custom` may not name a role created in the same submission.
#[test]
fn the_wire_shape_of_the_roles_edit_is_strict() {
    let refused = |value: serde_json::Value| {
        serde_json::from_value::<ClientCommand>(value)
            .map_err(|error| error.to_string())
            .expect_err("refused")
    };
    assert!(refused(json!({ "type": "session_group_member_update", "group_id": "g", "roles": { "create": [{ "name": "a", "duty": "b", "count": 1, "id": "x" }] } })).contains("unknown field"));
    assert!(refused(json!({ "type": "session_group_member_update", "group_id": "g", "roles": { "update": [{ "id": "r", "guidance": "x" }] } })).contains("unknown field"));
    assert!(refused(json!({ "type": "session_group_member_update", "group_id": "g", "roles": { "delete": ["r"] } })).contains("unknown field"));
    assert!(refused(json!({ "type": "session_group_member_update", "group_id": "g", "roles": { "create": [{ "name": "a", "duty": "b" }] } })).contains("missing field"));
    let parsed: ClientCommand = serde_json::from_value(json!({
        "type": "session_group_member_update", "group_id": "g",
        "roles": { "create": [{ "name": "a", "duty": "b", "count": 2 }], "update": [{ "id": "r", "name": "c" }], "remove": ["q"] }
    }))
    .expect("the shape parses");
    let ClientCommand::SessionGroupMemberUpdate {
        roles: Some(roles), ..
    } = parsed
    else {
        panic!("session_group_member_update with roles");
    };
    assert_eq!(roles.create.len(), 1);
    assert_eq!(roles.create[0].count, 2);
    assert_eq!(roles.update[0].id, "r");
    assert_eq!(roles.remove, vec!["q".to_string()]);
    // No roles at all: the field is optional.
    let parsed: ClientCommand = serde_json::from_value(
        json!({ "type": "session_group_member_update", "group_id": "g", "remove": ["s"] }),
    )
    .expect("parses without roles");
    assert!(matches!(
        parsed,
        ClientCommand::SessionGroupMemberUpdate { roles: None, .. }
    ));

    let scratch = scratch_host("roles_wire");
    let state = &scratch.state;
    let (group_id, _) =
        create_with_roles(state, "Studio", worker_members(1), None).expect("created");
    // An empty roles edit with nothing else is an empty submission.
    let error = edit_roles(state, &group_id, roles_edit(json!([]), json!([]), vec![]))
        .err()
        .unwrap();
    assert_eq!(error, "session_group_member_update_empty");
    // `add.custom` cannot name the role this submission creates.
    let result = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("custom_cross")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: member_add(0, Some(custom_map(&[("team_role_future", json!(1))]))),
            remove: Vec::new(),
            roles: Some(roles_edit(
                json!([{ "name": "评审员", "duty": "x", "count": 1 }]),
                json!([]),
                vec![],
            )),
        },
    );
    assert_eq!(result.err().as_deref(), Some("session_group_role_unknown"));
    assert!(
        summary(state, &group_id).roles.is_empty(),
        "nothing was created"
    );
}

/// A role cannot be removed in the same submission that adds its members:
/// `add.custom` naming a removed role is refused as `session_group_role_in_use`
/// before anything exists — no Agent, no role change, no row. When the role
/// survives the submission, `add.custom` works as always.
#[test]
fn custom_additions_into_a_role_removed_in_the_same_submission_are_refused() {
    let scratch = scratch_host("roles_add_remove_same");
    let state = &scratch.state;
    let roles = json!([
        {"name": "设计师", "duty": "负责视觉设计与实现", "count": 1},
        {"name": "调研员", "duty": "收集并核对资料", "count": 1}
    ]);
    let (group_id, _) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let researcher_id = custom_role_id(&before, "调研员");
    let designer = member_named(&before, "设计师-1");
    let sessions_before: Vec<String> = before
        .members
        .iter()
        .map(|m| m.session_id.clone())
        .collect();

    // The designer is archived in this submission, so removal would be
    // allowed — but adding its members in the same breath is not.
    let result = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_add_removed")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: member_add(0, Some(custom_map(&[(&designer_id, json!(1))]))),
            remove: vec![designer.session_id.clone()],
            roles: Some(roles_edit(json!([]), json!([]), vec![designer_id.clone()])),
        },
    );
    assert_eq!(result.err().as_deref(), Some("session_group_role_in_use"));
    let now = summary(state, &group_id);
    assert_eq!(now.roles, before.roles, "no role was removed");
    assert_eq!(
        now.members, before.members,
        "no member was archived or created"
    );
    assert!(row(state, &designer.session_id)
        .input_blocked_reason
        .is_none());
    let sessions_after: Vec<String> = now.members.iter().map(|m| m.session_id.clone()).collect();
    assert_eq!(
        sessions_after, sessions_before,
        "no Agent was created for the removed role"
    );
    {
        let transcripts = state.sessions.lock().unwrap();
        for session_id in sessions_before.iter() {
            assert!(transcripts.contains_key(session_id));
        }
        assert_eq!(
            transcripts.len(),
            sessions_before.len(),
            "no extra session row was left behind"
        );
    }

    // A role that stays: `add.custom` still works.
    let result = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_add_kept")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: member_add(0, Some(custom_map(&[(&researcher_id, json!(1))]))),
            remove: Vec::new(),
            roles: Some(roles_edit(json!([]), json!([]), vec![])),
        },
    );
    assert!(result.is_ok(), "add.custom into a kept role still works");
    let after = summary(state, &group_id);
    let added = member_named(&after, "调研员-2");
    assert_eq!(added.role_name.as_deref(), Some("调研员"));
}

/// A role renamed and given members in one submission: the new members are
/// named and labelled under the new name, while members that existed before
/// keep their product names and only their role label follows the rename.
#[test]
fn a_rename_in_the_same_submission_names_the_new_members() {
    let scratch = scratch_host("roles_rename_add");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 1}]);
    let (group_id, _) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let designer = member_named(&before, "设计师-1");

    let result = handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_rename_add")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: member_add(0, Some(custom_map(&[(&designer_id, json!(1))]))),
            remove: Vec::new(),
            roles: Some(roles_edit(
                json!([]),
                json!([{ "id": designer_id, "name": "视觉设计师" }]),
                vec![],
            )),
        },
    )
    .expect("rename and add");
    assert!(matches!(
        result,
        Some(WireEvent::SessionGroupMemberResult { .. })
    ));
    let after = summary(state, &group_id);
    assert_eq!(after.roles[0].name, "视觉设计师");
    let old_member = after
        .members
        .iter()
        .find(|member| member.session_id == designer.session_id)
        .unwrap();
    assert_eq!(
        old_member.display_name, "设计师-1",
        "an existing member is not renamed"
    );
    assert_eq!(old_member.role_name.as_deref(), Some("视觉设计师"));
    let new_member = after
        .members
        .iter()
        .find(|member| member.display_name == "视觉设计师-2")
        .unwrap_or_else(|| panic!("a new member named after the new role: {:?}", after.members));
    assert_eq!(new_member.role_name.as_deref(), Some("视觉设计师"));
    assert_eq!(new_member.index, Some(2));
    assert_eq!(
        row(state, &new_member.session_id).display_name,
        "视觉设计师-2"
    );
}

/// The label of an archived member of a role follows the role while the
/// role exists, and is the name the role had when it was removed once it is
/// gone: archive one member, rename the role, archive the other member and
/// remove the role — both archived rows keep the renamed name, never the
/// name from before the rename.
#[test]
fn a_removed_role_keeps_the_name_it_had_at_removal_for_its_archived_members() {
    let scratch = scratch_host("roles_remove_name");
    let state = &scratch.state;
    let roles = json!([{"name": "设计师", "duty": "负责视觉设计与实现", "count": 2}]);
    let (group_id, _) =
        create_with_roles(state, "Studio", worker_members(1), Some(roles)).expect("created");
    let before = summary(state, &group_id);
    let designer_id = custom_role_id(&before, "设计师");
    let d1 = member_named(&before, "设计师-1");
    let d2 = member_named(&before, "设计师-2");

    // Archive the first member, then rename with the second still active.
    update_members(
        state,
        &group_id,
        Default::default(),
        vec![d1.session_id.clone()],
    )
    .expect("archive the first designer");
    edit_roles(
        state,
        &group_id,
        roles_edit(
            json!([]),
            json!([{ "id": designer_id, "name": "视觉设计师" }]),
            vec![],
        ),
    )
    .expect("rename");
    let renamed = summary(state, &group_id);
    let archived_first = renamed
        .members
        .iter()
        .find(|member| member.session_id == d1.session_id)
        .unwrap();
    assert_eq!(
        archived_first.role_name.as_deref(),
        Some("视觉设计师"),
        "the current name while the role exists"
    );

    // Archive the second member and remove the role in one submission.
    handle_command_with_id(
        state,
        CUSTOM_ROLES_TEST_PORT,
        Some(&unique_web_id("roles_rename_then_remove")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.clone(),
            add: Default::default(),
            remove: vec![d2.session_id.clone()],
            roles: Some(roles_edit(json!([]), json!([]), vec![designer_id.clone()])),
        },
    )
    .expect("archive and remove");
    let after = summary(state, &group_id);
    assert!(after.roles.is_empty());
    for session_id in [&d1.session_id, &d2.session_id] {
        let row = after
            .members
            .iter()
            .find(|member| &member.session_id == session_id)
            .unwrap();
        assert!(row.archived);
        assert_eq!(
            row.role_name.as_deref(),
            Some("视觉设计师"),
            "the name at removal, not the name before the rename"
        );
    }
    // The same after a restart, from the manifest on disk.
    let restarted = restarted(&scratch);
    let restored = summary(&restarted, &group_id);
    assert!(restored.roles.is_empty());
    for session_id in [&d1.session_id, &d2.session_id] {
        let row = restored
            .members
            .iter()
            .find(|member| &member.session_id == session_id)
            .unwrap();
        assert_eq!(
            row.role_name.as_deref(),
            Some("视觉设计师"),
            "after a restart"
        );
    }
}
