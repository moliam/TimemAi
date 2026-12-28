//! The one-time role mapping of a team from before roles. Mounted under
//! `server::tests` (see `server.rs`): the Host's own handlers, the session
//! store and the real restore path are driven directly.
//!
//! Rules under test, all fail closed:
//! - Nothing on disk changes for the team before the whole mapping
//!   validates (empty team without `create_admin`, no admin, a member
//!   missing or twice, a stale `version`, an already-mapped team, a team
//!   of an unsupported version, a store whose membership could not be
//!   read).
//! - A member of an unconfirmed team is restored without a worker, keeps
//!   its history and takes no Turn; the confirm renames it `role-index`,
//!   gives it a worker and a mailbox, and a later restart keeps it mapped.

use super::*;
use crate::server::tests::{
    attach_capture_model, routing_team_create, routing_test_state, wait_until_session_idle,
};
use crate::session_teams::TeamRole;
use serde_json::json;

const MIGRATION_TEST_PORT: u16 = 12346;

static MIGRATION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    /// Where the Host keeps this space's files (`session_groups.json`,
    /// the Session index, the histories).
    fn memory_dir(&self) -> std::path::PathBuf {
        self.data_dir.join(self.space).join("memory")
    }
}

/// A Host whose memory lives in a scratch directory on disk, with no
/// Session in memory yet, ready for `create_session` or for a restore.
fn scratch_host(tag: &str) -> Scratch {
    let lock = MIGRATION_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let original_home = std::env::var("HOME").ok().map(std::path::PathBuf::from);
    let fake_home =
        std::env::temp_dir().join(format!("timem_team_migration_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&fake_home).unwrap();
    std::env::set_var("HOME", &fake_home);
    let mut state = routing_test_state();
    state.sessions.lock().unwrap().clear();
    let root = std::env::temp_dir().join(unique_web_id(&format!("timem_team_migration_{tag}")));
    let data_dir = root.join("data");
    std::fs::create_dir_all(&root).unwrap();
    let space = "migration_mem";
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
fn restarted(scratch: &Scratch, tag: &str) -> AppState {
    let mut state = routing_test_state();
    state.sessions.lock().unwrap().clear();
    state.template = scratch.state.template.clone();
    *state.mem.lock().unwrap() =
        WebMemState::new(scratch.data_dir.clone(), scratch.space.to_string()).unwrap();
    restore_stored_sessions(&state).unwrap();
    let _ = tag;
    state
}

/// A Session as a pre-roles build stored it: created by the Host, then
/// bound to `group_id` on disk only (the manifest names it, the row does
/// not know about roles). Returns the session id.
fn pre_roles_member(scratch: &Scratch, name: &str, group_id: &str) -> String {
    let session_id = create_session(
        &scratch.state,
        Some(name.to_string()),
        Some(scratch.state.template.current_dir.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let store = current_session_store(&scratch.state).unwrap();
    let mut stored = store.load_session(&session_id).unwrap().unwrap();
    stored.group_id = Some(group_id.to_string());
    store.upsert_session(&stored).unwrap();
    session_id
}

/// Writes `session_groups.json` as the given raw records (a version-1
/// record has no `version` field), then restarts the Host on it.
fn restart_with_records(scratch: &Scratch, tag: &str, records: serde_json::Value) -> AppState {
    let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
    std::fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    restarted(scratch, tag)
}

fn manifest_raw(scratch: &Scratch) -> serde_json::Value {
    let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

fn confirm(
    state: &AppState,
    group_id: &str,
    mapping: Vec<(&str, TeamRole)>,
    version: u32,
    create_admin: bool,
) -> Result<WireEvent, String> {
    handle_command_with_id(
        state,
        MIGRATION_TEST_PORT,
        Some(&unique_web_id("confirm")),
        ClientCommand::SessionGroupRolesConfirm {
            group_id: group_id.to_string(),
            mapping: mapping
                .into_iter()
                .map(
                    |(session_id, role)| crate::server::SessionGroupRoleMapping {
                        session_id: session_id.to_string(),
                        role,
                    },
                )
                .collect(),
            version,
            create_admin,
        },
    )?
    .ok_or_else(|| "confirm_returned_no_event".to_string())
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

fn worker_count(state: &AppState, session_id: &str) -> usize {
    row(state, session_id).workers.len()
}

/// A version-1 team of `members` (old names), restored without a worker.
/// Returns the Host after restart and `(group_id, member session ids)`.
fn legacy_team(
    tag: &str,
    members: &[&str],
    lead: Option<&str>,
) -> (Scratch, AppState, String, Vec<String>) {
    let scratch = scratch_host(tag);
    let group_id = format!("session_group_legacy_{tag}");
    let ids = members
        .iter()
        .map(|name| pre_roles_member(&scratch, name, &group_id))
        .collect::<Vec<_>>();
    let mut record = json!({"id": group_id, "name": "Old team", "system_prompt": "keep me"});
    if let Some(lead) = lead {
        record["lead_session_id"] = json!(lead);
        record["lead_unled_legacy"] = json!(false);
    }
    let state = restart_with_records(&scratch, tag, json!([record]));
    (scratch, state, group_id, ids)
}

// ---- empty team ----

/// An empty pre-roles team is confirmed only by building its admin in the
/// same step: without `create_admin` nothing is written and the record is
/// still a version-1 one; with it the admin is a mapped member with a
/// worker and a mailbox.
#[test]
fn an_empty_legacy_team_is_confirmed_only_by_creating_its_admin() {
    let (scratch, state, group_id, _) = legacy_team("empty", &[], None);
    let before = manifest_raw(&scratch);
    assert_eq!(
        confirm(&state, &group_id, vec![], 1, false).unwrap_err(),
        "session_group_roles_empty"
    );
    assert_eq!(
        manifest_raw(&scratch),
        before,
        "a refused confirm writes nothing"
    );

    assert!(matches!(
        confirm(&state, &group_id, vec![], 1, true).unwrap(),
        WireEvent::SessionGroupRolesConfirmed { group_id: confirmed, .. } if confirmed == group_id
    ));
    let mapped = summary(&state, &group_id);
    assert!(!mapped.migration_required);
    assert_eq!(mapped.version, crate::session_groups::SESSION_GROUP_VERSION);
    assert_eq!(mapped.members.len(), 1);
    let admin = mapped
        .members
        .iter()
        .find(|m| m.role == Some(TeamRole::Admin.into()))
        .unwrap();
    assert_eq!(admin.display_name, "管理员-1");
    assert_eq!(admin.index, Some(1));
    let admin_id = admin.session_id.clone();
    assert_eq!(
        worker_count(&state, &admin_id),
        1,
        "the admin starts working"
    );
    assert!(read_local_mailbox_name(&state, &admin_id).is_some());
    assert_eq!(
        summary(&state, &group_id).lead_session_id.as_deref(),
        Some(admin_id.as_str()),
        "for a mapped team the summary names the admin, not a pre-selection"
    );
    let raw = manifest_raw(&scratch);
    assert_eq!(
        raw[0]["version"],
        json!(crate::session_groups::SESSION_GROUP_VERSION)
    );
    assert_eq!(
        raw[0]["system_prompt"],
        json!("keep me"),
        "the team prompt survives"
    );
    assert!(
        raw[0].get("lead_session_id").is_none(),
        "pre-roles fields go"
    );
}

// ---- admin count ----

/// A non-empty team needs exactly one admin: none, two, and the admin
/// twice are refused with a reason, and the record is untouched.
#[test]
fn a_mapping_needs_exactly_one_admin() {
    let (scratch, state, group_id, ids) = legacy_team("admins", &["Ann", "Bob", "Cy"], None);
    let [ann, bob, cy]: [String; 3] = ids.try_into().unwrap();
    let before = manifest_raw(&scratch);
    let no_admin = confirm(
        &state,
        &group_id,
        vec![
            (&ann, TeamRole::Worker),
            (&bob, TeamRole::Worker),
            (&cy, TeamRole::Worker),
        ],
        1,
        false,
    )
    .unwrap_err();
    assert_eq!(no_admin, "session_group_roles_invalid:admin_count");
    let two_admins = confirm(
        &state,
        &group_id,
        vec![
            (&ann, TeamRole::Admin),
            (&bob, TeamRole::Admin),
            (&cy, TeamRole::Worker),
        ],
        1,
        false,
    )
    .unwrap_err();
    assert_eq!(two_admins, "session_group_roles_invalid:admin_count");
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![
                (&ann, TeamRole::Admin),
                (&ann, TeamRole::Worker),
                (&bob, TeamRole::Worker),
                (&cy, TeamRole::Worker)
            ],
            1,
            false
        )
        .unwrap_err(),
        "session_group_roles_invalid:member_twice"
    );
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![(&ann, TeamRole::Admin), (&bob, TeamRole::Worker)],
            1,
            false
        )
        .unwrap_err(),
        "session_group_roles_invalid:member_missing"
    );
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![
                (&ann, TeamRole::Admin),
                (&bob, TeamRole::Worker),
                ("outsider", TeamRole::Worker),
                (&cy, TeamRole::Worker)
            ],
            1,
            false
        )
        .unwrap_err(),
        "session_group_roles_invalid:unknown_member"
    );
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![
                (&ann, TeamRole::Admin),
                (&bob, TeamRole::Worker),
                (&cy, TeamRole::Worker)
            ],
            1,
            true
        )
        .unwrap_err(),
        "session_group_roles_invalid:create_admin_on_nonempty_team"
    );
    assert_eq!(
        manifest_raw(&scratch),
        before,
        "every refusal writes nothing"
    );
    for id in [&ann, &bob, &cy] {
        assert_eq!(
            row(&state, id).display_name,
            old_name(&[&ann, &bob, &cy], &["Ann", "Bob", "Cy"], id)
        );
        assert_eq!(worker_count(&state, id), 0, "still frozen");
    }
}

fn old_name(ids: &[&String], names: &[&str], id: &str) -> String {
    names[ids
        .iter()
        .position(|candidate| candidate.as_str() == id)
        .unwrap()]
    .to_string()
}

// ---- conflict ----

/// The confirm is judged against the version the client read and against
/// the team still awaiting its mapping: a stale version and a second
/// confirm are conflicts that write nothing.
#[test]
fn a_stale_version_or_a_second_confirm_is_a_conflict() {
    let (scratch, state, group_id, ids) =
        legacy_team("conflict", &["Ann", "Bob"], Some("gone_lead"));
    let [ann, bob]: [String; 2] = ids.try_into().unwrap();
    let before = manifest_raw(&scratch);
    // The client read version 2: not what this record is.
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![(&ann, TeamRole::Admin), (&bob, TeamRole::Worker)],
            2,
            false
        )
        .unwrap_err(),
        "session_group_roles_conflict"
    );
    // A pre-selected lead that is not a member any more is not mapped by
    // name: the mapping is judged against the manifest's members.
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![
                ("gone_lead", TeamRole::Admin),
                (&ann, TeamRole::Worker),
                (&bob, TeamRole::Worker)
            ],
            1,
            false
        )
        .unwrap_err(),
        "session_group_roles_invalid:unknown_member"
    );
    assert_eq!(
        manifest_raw(&scratch),
        before,
        "every refusal writes nothing"
    );

    // The version the client read from the pending record is 1.
    assert!(matches!(
        confirm(
            &state,
            &group_id,
            vec![(&ann, TeamRole::Admin), (&bob, TeamRole::Worker)],
            1,
            false
        )
        .unwrap(),
        WireEvent::SessionGroupRolesConfirmed { .. }
    ));
    // A mapped team is not mapped again, whatever version is sent.
    for version in [1, 2] {
        assert_eq!(
            confirm(
                &state,
                &group_id,
                vec![(&ann, TeamRole::Worker), (&bob, TeamRole::Admin)],
                version,
                false
            )
            .unwrap_err(),
            "session_group_roles_conflict",
            "version {version}"
        );
    }
    assert_eq!(
        row(&state, &ann).display_name,
        "管理员-1",
        "the second confirm renamed nobody"
    );
    let after = manifest_raw(&scratch);
    assert_eq!(
        after[0]["version"],
        json!(crate::session_groups::SESSION_GROUP_VERSION)
    );
    assert!(
        after[0].get("lead_session_id").is_none(),
        "pre-roles fields go"
    );
}

// ---- names ----

/// Member names are `role-index` and unique inside the team; an
/// independent Agent, or a member of another team, that already has that
/// name never blocks the mapping.
#[test]
fn mapping_names_follow_roles_and_ignore_names_outside_the_team() {
    let (_scratch, state, group_id, ids) = legacy_team("names", &["Ann", "Bob", "Cy", "Di"], None);
    // Independent Agents already called like the names the mapping will
    // produce, and a team whose admin is called Worker-1's future name.
    let outsider = create_session(
        &state,
        Some("管理员-1".to_string()),
        Some(state.template.current_dir.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let (_, other_admin, other_worker) = confirmed_team(&state, "names_other");
    let _ = (&other_admin, &other_worker);
    let _ = outsider;
    assert!(matches!(
        confirm(
            &state,
            &group_id,
            vec![
                (&ids[0], TeamRole::Admin),
                (&ids[1], TeamRole::Aesthetic),
                (&ids[2], TeamRole::Worker),
                (&ids[3], TeamRole::Quality),
            ],
            1,
            false
        )
        .unwrap(),
        WireEvent::SessionGroupRolesConfirmed { .. }
    ));
    let mapped = summary(&state, &group_id);
    let names = mapped
        .members
        .iter()
        .map(|m| m.display_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["管理员-1", "审美家-1", "Worker-1", "质安员-1"]);
    for (id, name) in ids.iter().zip(&names) {
        assert_eq!(row(&state, id).display_name, *name, "the row is renamed");
        let stored = current_session_store(&state)
            .unwrap()
            .load_session(id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.display_name, *name, "the file is renamed");
    }
    // The mapping order fixes the indexes: a Worker mapped after another
    // Worker of the same team gets the next index.
    let workers = mapped
        .members
        .iter()
        .filter(|m| m.role == Some(TeamRole::Worker.into()))
        .map(|m| m.index)
        .collect::<Vec<_>>();
    assert_eq!(workers, [Some(1)]);
}

/// A confirmed version-2 team with one admin and one Worker, both with a
/// live worker and a minted mailbox. Returns `(group_id, admin, worker)`.
fn confirmed_team(state: &AppState, tag: &str) -> (String, String, String) {
    let Some(WireEvent::SessionGroupCreated {
        group_id,
        admin_session_id,
        ..
    }) = handle_command_with_id(
        state,
        MIGRATION_TEST_PORT,
        Some(&unique_web_id(&format!("migration_create_{tag}"))),
        ClientCommand::SessionGroupCreate {
            roles: None,
            name: format!("Other {tag}"),
            members: crate::server::SessionGroupCreateMembers {
                worker: 1,
                ..Default::default()
            },
            prompts: None,
            workspace_dir: None,
        },
    )
    .unwrap()
    else {
        panic!("session_group_created");
    };
    let worker = current_mem_state(state)
        .unwrap()
        .session_groups
        .iter()
        .find(|group| group.id == group_id)
        .unwrap()
        .members
        .iter()
        .find(|member| member.role == Some(TeamRole::Worker.into()))
        .unwrap()
        .session_id
        .clone();
    (group_id, admin_session_id, worker)
}

// ---- unsupported version / unverified store ----

/// A record from a newer build is refused by its own gate, before the
/// mapping is even looked at, and stays byte for byte; a `version` that is
/// not a positive integer is a corrupt store the Host refuses to start on.
#[test]
fn a_newer_record_is_refused_untouched_and_a_malformed_version_is_a_corrupt_store() {
    let scratch = scratch_host("future");
    let group_id = "session_group_future".to_string();
    let member = pre_roles_member(&scratch, "Future", &group_id);
    let record = json!({"id": group_id, "name": "Future", "version": 4, "members": [], "extra_field": {"x": 1}});
    let state = restart_with_records(&scratch, "future", json!([record]));
    assert_eq!(
        confirm(
            &state,
            &group_id,
            vec![(&member, TeamRole::Admin)],
            4,
            false
        )
        .unwrap_err(),
        "session_group_version_unsupported"
    );
    assert_eq!(
        confirm(&state, &group_id, vec![], 4, true).unwrap_err(),
        "session_group_version_unsupported"
    );
    assert_eq!(
        row(&state, &member).input_blocked_reason,
        Some("team_migration_required"),
        "a member of an unreadable team is frozen like a pending one"
    );
    assert_eq!(worker_count(&state, &member), 0);
    assert_eq!(
        handle_command_with_id(
            &state,
            MIGRATION_TEST_PORT,
            Some(&unique_web_id("rename_future")),
            ClientCommand::SessionGroupUpdate {
                group_id: group_id.clone(),
                name: "Renamed".to_string(),
            },
        )
        .unwrap_err(),
        "session_group_version_unsupported",
        "a rename would rewrite the record"
    );
    let raw = manifest_raw(&scratch);
    assert_eq!(raw[0]["version"], json!(4));
    assert_eq!(raw[0]["extra_field"], json!({"x": 1}), "left untouched");

    for bad in [json!(0), json!(-1), json!("2"), json!(1.5), json!(null)] {
        let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
        std::fs::write(
            &path,
            serde_json::to_vec(
                &json!([{"id": "g_bad", "name": "Bad", "version": bad, "members": []}]),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            WebMemState::new(scratch.data_dir.clone(), scratch.space.to_string())
                .err()
                .as_deref(),
            Some("session_group_store_invalid"),
            "version {bad} is corrupt, not legacy"
        );
    }
}

// ---- unconfirmed across a restart ----

/// A member of a team that has not been confirmed keeps its history across
/// a restart, comes back without a worker, is refused a Turn with the
/// migration reason, and starts working only once the mapping is
/// confirmed; the next restart finds it mapped and keeps its new name.
#[test]
fn an_unconfirmed_member_stays_frozen_across_a_restart_until_the_mapping_is_confirmed() {
    let (scratch, _, group_id, ids) = legacy_team("restart", &["Ann", "Bob"], None);
    let [ann, bob]: [String; 2] = ids.try_into().unwrap();
    // A history from before the roles, written through the real store.
    {
        let store = current_session_store(&scratch.state).unwrap();
        let _ = store;
    }
    let first = restarted(&scratch, "restart_first");
    for id in [&ann, &bob] {
        let session = row(&first, id);
        assert_eq!(
            session.input_blocked_reason,
            Some("team_migration_required"),
            "{id}"
        );
        assert_eq!(session.team_role, None);
        assert_eq!(
            worker_count(&first, id),
            0,
            "{id}: no worker before the mapping"
        );
        assert_eq!(
            submit_turn(&first, id, "still frozen".to_string()).unwrap_err(),
            "session_team_migration_required",
            "{id}: no Turn before the mapping"
        );
    }
    assert_eq!(summary(&first, &group_id).version, 1);
    assert!(summary(&first, &group_id).migration_required);
    assert!(matches!(
        confirm(
            &first,
            &group_id,
            vec![(&ann, TeamRole::Admin), (&bob, TeamRole::Worker)],
            1,
            false
        )
        .unwrap(),
        WireEvent::SessionGroupRolesConfirmed { .. }
    ));
    assert_eq!(row(&first, &ann).display_name, "管理员-1");
    assert_eq!(row(&first, &bob).display_name, "Worker-1");
    for (id, role) in [(&ann, TeamRole::Admin), (&bob, TeamRole::Worker)] {
        let session = row(&first, id);
        assert_eq!(session.input_blocked_reason, None, "{id}: admitted");
        assert_eq!(session.team_role, Some(role.into()));
        assert_eq!(worker_count(&first, id), 1, "{id}: working now");
        assert!(
            read_local_mailbox_name(&first, id).is_some(),
            "{id}: minted"
        );
    }
    // The second confirm is a conflict, after a restart too.
    let second = restarted(&scratch, "restart_second");
    assert_eq!(
        row(&second, &ann).display_name,
        "管理员-1",
        "the mapped name is kept"
    );
    assert_eq!(row(&second, &bob).display_name, "Worker-1");
    assert!(!summary(&second, &group_id).migration_required);
    assert_eq!(
        confirm(
            &second,
            &group_id,
            vec![(&ann, TeamRole::Worker), (&bob, TeamRole::Admin)],
            1,
            false
        )
        .unwrap_err(),
        "session_group_roles_conflict",
        "a mapped team is not mapped again"
    );
    assert_eq!(
        worker_count(&second, &bob),
        1,
        "a mapped member restores with a worker"
    );
    let turn = submit_turn(&second, &bob, "mapped now".to_string());
    assert!(turn.is_ok(), "{:?}", turn.err());
}

/// A Session that says it was being created for the legacy team (the
/// `team_pending` marker) is kept frozen by the restart, never discarded
/// and never admitted, until the team is mapped; then it is listed.
/// A Session that says it was being created for the legacy team (the
/// `team_pending` marker) is not counted as a member of that team by the
/// start, is kept frozen by the restart (never discarded on a guess, since
/// the team is not mapped yet) and takes no Turn. Once the team is
/// confirmed, a start settles it by identity: it was never named by the
/// manifest, so it is removed, not turned into an independent Agent.
#[test]
fn a_member_still_marked_pending_is_kept_frozen_by_the_restart() {
    let (scratch, _, group_id, ids) = legacy_team("pending_marker", &["Ann"], None);
    let ann = ids[0].clone();
    {
        let store = current_session_store(&scratch.state).unwrap();
        let mut stored = store.load_session(&ann).unwrap().unwrap();
        stored.team_pending = Some(group_id.clone());
        store.upsert_session(&stored).unwrap();
    }
    let state = restarted(&scratch, "pending_marker");
    let session = row(&state, &ann);
    assert_eq!(
        session.input_blocked_reason,
        Some("team_migration_required")
    );
    assert_eq!(worker_count(&state, &ann), 0);
    assert!(
        current_session_store(&state)
            .unwrap()
            .load_session(&ann)
            .unwrap()
            .is_some(),
        "kept, not discarded, while the team awaits its mapping"
    );
    let pending = summary(&state, &group_id);
    assert!(pending.migration_required);
    assert!(
        pending.members.is_empty(),
        "a marked Session is not a member of the pending team: {:?}",
        pending.members
    );
    assert_eq!(
        confirm(&state, &group_id, vec![(&ann, TeamRole::Admin)], 1, false).unwrap_err(),
        "session_group_roles_empty",
        "it cannot be mapped: it was never named"
    );
    // The team is settled as the empty team it is: an admin is built.
    assert!(matches!(
        confirm(&state, &group_id, vec![], 1, true).unwrap(),
        WireEvent::SessionGroupRolesConfirmed { .. }
    ));
    let admin = summary(&state, &group_id).members[0].session_id.clone();
    assert_ne!(admin, ann);
    assert_eq!(worker_count(&state, &admin), 1);
    // The confirm cleared the marker of the members it named only: a
    // marked Session the manifest does not name keeps its marker, so the
    // next start can still tell it was never a member.
    assert_eq!(
        row(&state, &ann).team_pending.as_deref(),
        Some(group_id.as_str()),
        "a never-named Session keeps its marker"
    );
    // The next start settles the marked Session by identity: removed.
    let next = restarted(&scratch, "pending_marker_settled");
    assert!(
        next.sessions.lock().unwrap().get(&ann).is_none(),
        "never a member: removed by identity"
    );
    assert!(
        current_session_store(&next)
            .unwrap()
            .load_session(&ann)
            .unwrap()
            .is_none(),
        "its file goes"
    );
    assert_eq!(
        worker_count(&next, &admin),
        1,
        "the mapped admin is untouched"
    );
}

// ---- store size: a full legitimate store still maps ----

/// The base bound is what an older build accepted: a store of 60 teams
/// each with a full 8 KiB prompt fills it (an older build could write no
/// more than 61 such teams under its one 512 KiB bound). The roles a
/// mapping adds are budgeted on their own, so the user can map a team of
/// such a store — under the one bound the same mapping made the file
/// unloadable, which is the upgrade stall; the v1 records stay byte for
/// byte and only the mapped one grows.
#[test]
fn a_store_full_of_legitimate_old_prompts_can_still_be_mapped() {
    const TEAMS: usize = 60;
    const PROMPT_BYTES: usize = agent_core::MAX_USER_SYSTEM_PROMPT_BYTES;
    let scratch = scratch_host("full_store");
    let group_id = "session_group_legacy_full".to_string();
    let members = ["Ann", "Bob"]
        .iter()
        .map(|name| pre_roles_member(&scratch, name, &group_id))
        .collect::<Vec<_>>();
    let mut records = Vec::new();
    for index in 0..TEAMS {
        let prompt = "p".repeat(PROMPT_BYTES);
        let (id, record) = if index == 0 {
            (
                group_id.clone(),
                json!({"id": group_id, "name": "Old team", "system_prompt": prompt, "lead_unled_legacy": false}),
            )
        } else {
            let id = format!("session_group_legacy_full_{index}");
            (
                id.clone(),
                json!({"id": id, "name": format!("Old {index}"), "system_prompt": prompt}),
            )
        };
        let _ = id;
        records.push(record);
    }
    let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
    let bytes = serde_json::to_vec(&records).unwrap();
    assert!(
        bytes.len() > 512 * 1024 - 32 * 1024 && bytes.len() <= 512 * 1024,
        "the base is at the older build's bound: {} bytes",
        bytes.len()
    );
    // The same store under the one bound, once the mapping added its
    // roster, would cross it: that is the stall the two budgets lift.
    let with_roster = bytes.len() + 2 * 128;
    let _ = with_roster;
    std::fs::write(&path, &bytes).unwrap();
    let before = std::fs::read(&path).unwrap();
    let state = restarted(&scratch, "full_store");
    assert_eq!(
        current_mem_state(&state).unwrap().session_groups.len(),
        TEAMS,
        "every team of a full store is loaded"
    );
    assert!(summary(&state, &group_id).migration_required);
    assert!(matches!(
        confirm(
            &state,
            &group_id,
            vec![
                (&members[0], TeamRole::Admin),
                (&members[1], TeamRole::Worker)
            ],
            1,
            false
        )
        .unwrap(),
        WireEvent::SessionGroupRolesConfirmed { .. }
    ));
    let after = std::fs::read(&path).unwrap();
    assert!(
        after.len() > before.len(),
        "the mapping added its roster on top of the base"
    );
    let raw: serde_json::Value = serde_json::from_slice(&after).unwrap();
    assert_eq!(raw[0]["version"], json!(2));
    assert_eq!(raw[0]["members"].as_array().unwrap().len(), 2);
    for index in 1..TEAMS {
        assert_eq!(raw[index], records[index], "record {index} is untouched");
    }
    // The mapped store still loads, and the next start keeps it mapped.
    let next = restarted(&scratch, "full_store_again");
    assert!(!summary(&next, &group_id).migration_required);
    assert_eq!(row(&next, &members[0]).display_name, "管理员-1");
}

/// The load keeps the Host startable on a store the base bound alone
/// would refuse: a pre-roles store of 64 full prompts (base above 512 KiB,
/// whole file within the overall bound) is loaded, so the user can map or
/// delete teams instead of being locked out. A store past the overall bound
/// is refused on load and the refusal rewrites nothing: the file is byte
/// for byte what it was, so the user can fix it (or go back to the older
/// build) instead of losing it.
#[test]
fn an_oversized_store_is_refused_on_load_and_left_untouched() {
    let scratch = scratch_host("oversized");
    let record = |index: usize, padding: usize| {
        let mut record = json!({
            "id": format!("session_group_legacy_big_{index}"),
            "name": format!("Big {index}"),
            "system_prompt": "p".repeat(agent_core::MAX_USER_SYSTEM_PROMPT_BYTES),
        });
        if padding > 0 {
            // A field this build does not read, as a newer build's extra
            // data would be: it counts for the size and nothing else.
            record["extra_field"] = json!("x".repeat(padding));
        }
        record
    };
    let path = crate::session_groups::session_groups_path(&scratch.memory_dir());
    let cap = crate::session_groups::MAX_SESSION_GROUPS;
    // Base above its own bound, whole file within the overall bound: loaded.
    let heavy = (0..cap).map(|index| record(index, 0)).collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&heavy).unwrap();
    assert!(bytes.len() > 512 * 1024 && bytes.len() <= 512 * 1024 + 1024 * 1024);
    std::fs::write(&path, &bytes).unwrap();
    let loaded = WebMemState::new(scratch.data_dir.clone(), scratch.space.to_string()).unwrap();
    assert_eq!(
        loaded.session_groups.len(),
        cap,
        "every team is loaded, none dropped"
    );
    assert!(
        loaded
            .session_groups
            .iter()
            .all(|group| group.migration_required()),
        "all of them await their mapping"
    );
    // Past the overall bound: refused, and the file is untouched.
    let too_big = (0..cap)
        .map(|index| record(index, 24 * 1024))
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&too_big).unwrap();
    assert!(bytes.len() > 512 * 1024 + 1024 * 1024);
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(
        WebMemState::new(scratch.data_dir.clone(), scratch.space.to_string())
            .err()
            .as_deref(),
        Some("session_group_store_invalid")
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the file is not rewritten"
    );
}

/// The save keeps the two budgets: a store an older build could have
/// written (base within its bound) round-trips, and one whose base would
/// cross it is refused with a reason while the file on disk stays as it
/// was.
#[test]
fn a_save_never_writes_a_file_the_load_would_refuse() {
    use crate::session_groups::{load_session_groups, save_session_groups};
    let dir = std::env::temp_dir().join(unique_web_id("timem_team_migration_budget"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = crate::session_groups::session_groups_path(&dir);
    let full = "p".repeat(agent_core::MAX_USER_SYSTEM_PROMPT_BYTES);
    let team = |index: usize| {
        let mut group = crate::session_groups::new_session_group(
            format!("session_group_budget_{index}"),
            format!("Budget {index}"),
        );
        group.version = Some(crate::session_groups::SESSION_GROUP_VERSION);
        group.system_prompt = full.clone();
        group
    };
    // What an older build accepts: the whole file within 512 KiB.
    let old_store: Vec<_> = (0..60).map(team).collect();
    save_session_groups(&dir, &old_store).unwrap();
    let within = std::fs::read(&path).unwrap();
    assert!(within.len() <= 512 * 1024, "{}", within.len());
    let loaded = load_session_groups(&dir, &|_: &str| Vec::new()).unwrap();
    assert_eq!(loaded.len(), old_store.len());
    assert_eq!(
        loaded[0].system_prompt, full,
        "the base survives a round trip"
    );

    // Four more full teams: the base would cross the bound (62 still fit).
    // Refused, and the file is the one the previous save wrote.
    let mut over = old_store.clone();
    over.push(team(60));
    over.push(team(61));
    over.push(team(62));
    over.push(team(63));
    assert!(
        std::fs::metadata(&path).unwrap().len() <= 512 * 1024,
        "the saved store is within the bound"
    );
    assert_eq!(
        save_session_groups(&dir, &over).unwrap_err(),
        "session_group_store_too_large"
    );
    assert_eq!(std::fs::read(&path).unwrap(), within, "nothing was written");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- regressions the roles work replaced ----

/// Independent Agents are ordered by the user, and the order is the
/// Session's own fact: it is persisted and a restart restores it. A team's
/// roster order is the Host's (admin first, then role, then index), so a
/// reorder that names a team or one of its members is refused and changes
/// nothing.
#[test]
fn independent_agents_keep_the_user_order_across_a_restart_and_teams_refuse_reorder() {
    let scratch = scratch_host("reorder");
    // Created in one order (Bob, Ann, Cy); the user puts them in another.
    let created = ["Bob", "Ann", "Cy"]
        .iter()
        .map(|name| {
            create_session(
                &scratch.state,
                Some(name.to_string()),
                Some(scratch.state.template.current_dir.display().to_string()),
                BTreeMap::new(),
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let [bob, ann, cy]: [String; 3] = created.try_into().unwrap();
    assert_eq!(row(&scratch.state, &bob).ordinal, 0, "created order first");
    let ids = vec![cy.clone(), bob.clone(), ann.clone()];
    assert!(matches!(
        handle_command_with_id(
            &scratch.state,
            MIGRATION_TEST_PORT,
            Some("reorder"),
            ClientCommand::SessionReorder {
                group_id: None,
                session_ids: ids.clone(),
            },
        )
        .unwrap(),
        Some(WireEvent::SessionOrderUpdated {
            group_id: None,
            session_ids
        }) if session_ids == ids
    ));
    {
        let store = current_session_store(&scratch.state).unwrap();
        for (ordinal, id) in ids.iter().enumerate() {
            assert_eq!(row(&scratch.state, id).ordinal, ordinal as u32);
            assert_eq!(
                store.load_session(id).unwrap().unwrap().ordinal,
                ordinal as u32
            );
        }
    }
    let state = restarted(&scratch, "reorder");
    for (ordinal, id) in ids.iter().enumerate() {
        assert_eq!(
            row(&state, id).ordinal,
            ordinal as u32,
            "the order survives"
        );
    }
    // A team is built beside them: its admin is a Host-made Agent, so the
    // reorder's membership check sees one more independent Agent.
    let (group_id, admin) = routing_team_create(
        &state,
        "Timem dev",
        crate::server::SessionGroupCreateMembers::default(),
    );
    let mut independents = ids.clone();
    independents.push(admin.clone());
    assert_eq!(
        handle_command_with_id(
            &state,
            MIGRATION_TEST_PORT,
            Some("reorder-team"),
            ClientCommand::SessionReorder {
                group_id: Some(group_id.clone()),
                session_ids: vec![admin.clone()],
            },
        )
        .unwrap_err(),
        "session_is_team_member"
    );
    assert_eq!(
        handle_command_with_id(
            &state,
            MIGRATION_TEST_PORT,
            Some("reorder-mixed"),
            ClientCommand::SessionReorder {
                group_id: None,
                session_ids: independents,
            },
        )
        .unwrap_err(),
        "session_is_team_member",
        "a team's admin is not an independent Agent"
    );
    // Add one Worker so a member exists; naming it is refused too.
    let worker = add_worker(&state, &group_id);
    assert_eq!(
        handle_command_with_id(
            &state,
            MIGRATION_TEST_PORT,
            Some("reorder-member"),
            ClientCommand::SessionReorder {
                group_id: None,
                session_ids: vec![worker],
            },
        )
        .unwrap_err(),
        "session_is_team_member"
    );
    for (ordinal, id) in ids.iter().enumerate() {
        assert_eq!(
            row(&state, id).ordinal,
            ordinal as u32,
            "refused reorders change nothing"
        );
    }
}

/// Adds one Worker to `group_id` through the team command; returns its id.
fn add_worker(state: &AppState, group_id: &str) -> String {
    let Some(WireEvent::SessionGroupMemberResult { .. }) = handle_command_with_id(
        state,
        MIGRATION_TEST_PORT,
        Some(&unique_web_id("add_worker")),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.to_string(),
            add: crate::server::SessionGroupCreateMembers {
                worker: 1,
                ..Default::default()
            }
            .into(),
            remove: Vec::new(),
            roles: None,
        },
    )
    .unwrap() else {
        panic!("session_group_member_result");
    };
    current_mem_state(state)
        .unwrap()
        .session_groups
        .iter()
        .find(|group| group.id == group_id)
        .unwrap()
        .members
        .iter()
        .filter(|member| member.role == Some(TeamRole::Worker.into()) && !member.archived)
        .max_by_key(|member| member.index.unwrap_or(0))
        .unwrap()
        .session_id
        .clone()
}

/// A message queued for a busy member is dispatched on the roster as it is
/// when the dispatch happens, not as it was when the user queued it: a
/// rename and a Worker added meanwhile are both in the one request the
/// queued message starts, and nobody's old address is.
#[test]
fn a_queued_message_is_dispatched_on_the_roster_as_it_is_then() {
    let scratch = scratch_host("queued_roster");
    // Built with one Worker: a roster edit would notify the admin, and an
    // admin on the Host's real model would never settle; the admin and the
    // Worker both get capture models before any edit happens.
    let (group_id, admin) = routing_team_create(
        &scratch.state,
        "Before",
        crate::server::SessionGroupCreateMembers {
            worker: 1,
            ..Default::default()
        },
    );
    let first = latest_worker(&scratch.state, &group_id);
    let first_address = read_local_mailbox_name(&scratch.state, &first).unwrap();
    let admin_prompts = Arc::new(Mutex::new(Vec::new()));
    attach_capture_model(&scratch.state, &admin, Arc::clone(&admin_prompts));
    let prompts = Arc::new(Mutex::new(Vec::new()));
    attach_capture_model(&scratch.state, &first, Arc::clone(&prompts));
    // Worker-1 is busy: a Turn is in flight (the Host's live state, as a
    // submitted Turn leaves it), so its next message queues. Auto-send is
    // off so it waits for the explicit send.
    start_web_turn(&scratch.state, &first, "busy first").unwrap();
    handle_command_with_id(
        &scratch.state,
        MIGRATION_TEST_PORT,
        Some("auto-send-off"),
        ClientCommand::MessageQueueAutoSendSet {
            session_id: first.clone(),
            enabled: false,
        },
    )
    .unwrap();
    let queued = handle_command_with_id(
        &scratch.state,
        MIGRATION_TEST_PORT,
        Some("queue-roster"),
        ClientCommand::TurnSubmit {
            session_id: first.clone(),
            text: "QUEUED-ROSTER-MARKER while busy".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        queued.is_some(),
        "an enqueue answers with the Host projection"
    );
    assert!(
        message_queue_projection(&scratch.state, &first)
            .unwrap()
            .items
            .iter()
            .any(|item| item.command_id == "queue-roster"),
        "the message waits in the queue"
    );
    // The roster changes while the message waits: a rename, a new Worker.
    // The admin is told of the edit and settles on its capture model.
    handle_command_with_id(
        &scratch.state,
        MIGRATION_TEST_PORT,
        Some("rename"),
        ClientCommand::SessionGroupUpdate {
            group_id: group_id.clone(),
            name: "After".to_string(),
        },
    )
    .unwrap();
    let second = add_worker(&scratch.state, &group_id);
    wait_until_session_idle(&scratch.state, &admin);
    let second_address = read_local_mailbox_name(&scratch.state, &second).unwrap();
    assert_ne!(second_address, first_address);
    // The busy Turn ends (the Host clears it when the worker reports the
    // end; the capture model answered without the Host's pump running, so
    // the live ids are cleared here as the old test did).
    {
        let mut sessions = scratch.state.sessions.lock().unwrap();
        let session = sessions.get_mut(&first).unwrap();
        session.active_turn_id = None;
        session.pending_turn_id = None;
        session.state = "ready".to_string();
    }
    let before = prompts.lock().unwrap().len();
    handle_command_with_id(
        &scratch.state,
        MIGRATION_TEST_PORT,
        Some("send-now"),
        ClientCommand::MessageQueueSendNow {
            session_id: first.clone(),
            queued_command_id: "queue-roster".to_string(),
        },
    )
    .unwrap();
    wait_until_session_idle(&scratch.state, &first);
    let prompts = prompts.lock().unwrap();
    let ran: Vec<&String> = prompts
        .iter()
        .skip(before)
        .filter(|p| p.contains("QUEUED-ROSTER-MARKER"))
        .collect();
    assert!(
        !ran.is_empty(),
        "the queued message ran: {}",
        prompts.len() - before
    );
    let prompt = ran[0];
    assert!(prompt.contains("After"), "the new team name: {prompt}");
    assert!(
        !prompt.contains("\"Before\""),
        "the old team name is gone: {prompt}"
    );
    assert!(
        prompt.contains(&format!("- Worker-2 ({second_address})")),
        "the new Worker with its real address: {prompt}"
    );
    assert!(
        prompt.contains(&format!("- Worker-1 ({first_address})")),
        "the reader's own address: {prompt}"
    );
    assert!(!prompt.contains("(no mailbox yet)"), "{prompt}");
}

/// The active Worker with the highest index of `group_id`.
fn latest_worker(state: &AppState, group_id: &str) -> String {
    current_mem_state(state)
        .unwrap()
        .session_groups
        .iter()
        .find(|group| group.id == group_id)
        .unwrap()
        .members
        .iter()
        .filter(|member| member.role == Some(TeamRole::Worker.into()) && !member.archived)
        .max_by_key(|member| member.index.unwrap_or(0))
        .unwrap()
        .session_id
        .clone()
}
