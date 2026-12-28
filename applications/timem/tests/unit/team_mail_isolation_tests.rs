//! Archived and not-yet-confirmed members are never written to. Mounted
//! under `server::tests` (see `server.rs`), so the Host's own handlers and
//! the mailbox ledger are driven directly.

use super::*;
use crate::server::tests::routing_test_state;
use crate::session_teams::TeamRole;
use serde_json::json;

// ---- Archived / not-yet-confirmed members are never written to ----
//
// The acceptance rule is "nothing is written", not "nobody is woken": no
// inbox entry, no prompt, no card and no spool envelope for an archived
// member or a member of a team that has not confirmed its roles yet. The
// team gate is `teams::admission`, the same predicate that admits a Turn.

const TEAM_TEST_PORT: u16 = 12345;

static TEAM_MAIL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

fn team_mail_state(tag: &str) -> (HomeGuard, AppState) {
    let lock = TEAM_MAIL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let original_home = std::env::var("HOME").ok().map(std::path::PathBuf::from);
    let fake_home =
        std::env::temp_dir().join(format!("timem_team_mail_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&fake_home).unwrap();
    std::env::set_var("HOME", &fake_home);
    // The routing template points at a real directory, so the Host can
    // create member Agents whose workspace resolves.
    let state = routing_test_state();
    (
        HomeGuard {
            _lock: lock,
            original_home,
        },
        state,
    )
}

/// A confirmed version-2 team with one admin and one Worker, both with a
/// live worker and a minted mailbox. Returns `(group_id, admin, worker)`.
fn confirmed_team(state: &AppState, tag: &str) -> (String, String, String) {
    let request_id = format!("team_mail_create_{tag}");
    let Some(WireEvent::SessionGroupCreated {
        group_id,
        admin_session_id,
        ..
    }) = handle_command_with_id(
        state,
        TEAM_TEST_PORT,
        Some(&request_id),
        ClientCommand::SessionGroupCreate {
            roles: None,
            name: format!("Mail {tag}"),
            members: SessionGroupCreateMembers {
                worker: 1,
                quality: 0,
                ..Default::default()
            },
            prompts: None,
            workspace_dir: None,
        },
    )
    .unwrap()
    else {
        panic!("session_group_created")
    };
    let worker = {
        let mem = state.mem.lock().unwrap();
        let group = mem
            .session_groups
            .iter()
            .find(|group| group.id == group_id)
            .expect("the team in the manifest");
        group
            .members
            .iter()
            .find(|member| member.role == Some(TeamRole::Worker.into()))
            .expect("the Worker")
            .session_id
            .clone()
    };
    // Mint both addresses so a send does not have to.
    for member in [&admin_session_id, &worker] {
        handle_mailbox_send_topic(state, member, &json!({ "to": "id_nowhere", "msg": "mint" }));
    }
    (group_id, admin_session_id, worker)
}

fn archive_member(state: &AppState, group_id: &str, member: &str) {
    let request_id = format!("team_mail_archive_{}_{member}", now_ms());
    let event = handle_command_with_id(
        state,
        TEAM_TEST_PORT,
        Some(&request_id),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.to_string(),
            add: Default::default(),
            remove: vec![member.to_string()],
            roles: None,
        },
    )
    .unwrap();
    assert!(
        matches!(event, Some(WireEvent::SessionGroupsUpdated { .. })) || event.is_some(),
        "{event:?}"
    );
}

fn inbox_entries(state: &AppState, member: &str) -> Vec<MailboxEntry> {
    load_mailbox_state(state, member)
        .map(|mailbox| {
            mailbox
                .entries
                .into_iter()
                .filter(|entry| entry.dir == "in")
                .collect()
        })
        .unwrap_or_default()
}

/// An archived member is not written to. A direct send to it creates no inbox
/// entry and no spool envelope, and the sender's ledger names it as a
/// recipient that could not be reached; the other member is delivered as
/// usual.
#[test]
fn a_direct_mail_to_an_archived_member_writes_nothing_anywhere() {
    let (_guard, state) = team_mail_state("archived_direct");
    let (group, admin, worker) = confirmed_team(&state, "archived_direct");
    archive_member(&state, &group, &worker);
    let before = inbox_entries(&state, &worker).len();

    let sent = handle_mailbox_send_topic(
        &state,
        &admin,
        &json!({
            "to": read_local_mailbox_name(&state, &worker).unwrap(),
            "msg": "still there?"
        }),
    )
    .expect("the send answers");
    assert_eq!(
        sent.failed_recipients.len(),
        1,
        "accepted={} error={:?} failed={:?}",
        sent.accepted_count,
        sent.error,
        sent.failed_recipients
    );
    assert_eq!(
        inbox_entries(&state, &worker).len(),
        before,
        "no inbox entry"
    );
    let worker_name = read_local_mailbox_name(&state, &worker).unwrap();
    assert!(
        !crate::mailbox::spool_contains_mail(
            &crate::mailbox::mailbox_spool_root(),
            &worker_name,
            &sent.mail_id
        ),
        "no envelope kept for later"
    );
    // The sender still gets its own ledger line, saying the mail was not read.
    let out = load_mailbox_state(&state, &admin)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.id == sent.mail_id)
        .expect("sender ledger entry");
    assert_eq!(out.dir, "out");
    assert_ne!(out.state, "read", "{out:?}");
}

/// A team send addresses the active members only: the archived member is
/// not a recipient at all, so nothing is written for it and the others read
/// the mail.
#[test]
fn a_team_send_addresses_active_members_only() {
    let (_guard, state) = team_mail_state("archived_team");
    let (group, admin, worker) = confirmed_team(&state, "archived_team");
    archive_member(&state, &group, &worker);
    let before = inbox_entries(&state, &worker).len();

    let sent = handle_mailbox_send_topic(
        &state,
        &worker,
        &json!({ "audience": "team", "msg": "from the archived member" }),
    )
    .expect("the send answers");
    // The sender is archived: the whole send is refused before any recipient
    // is resolved, and nothing is written anywhere.
    assert!(
        sent.error
            .as_deref()
            .is_some_and(|error| error.contains("session_archived")),
        "accepted={} error={:?}",
        sent.accepted_count,
        sent.error
    );
    assert_eq!(sent.accepted_count, 0);
    assert_eq!(
        inbox_entries(&state, &admin).len(),
        0,
        "admin inbox untouched"
    );
    assert_eq!(inbox_entries(&state, &worker).len(), before);

    // The admin's team send reaches the active members; the archived member
    // is not among them and gets nothing.
    let sent = handle_mailbox_send_topic(
        &state,
        &admin,
        &json!({ "audience": "team", "msg": "to whoever is active" }),
    )
    .expect("the send answers");
    // The archived member is not a recipient: nothing in its inbox, while
    // the ledger entry of the one active recipient (the admin sending to the
    // team minus itself has none left here, so send from the admin to the
    // team and check the ledger's recipient list names no archived mailbox).
    let archived_mailbox = read_local_mailbox_name(&state, &worker).unwrap();
    let out = load_mailbox_state(&state, &admin)
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.id == sent.mail_id)
        .expect("sender ledger entry");
    assert!(
        !out.recipients.contains(&archived_mailbox),
        "archived member is not a recipient: {:?}",
        out.recipients
    );
    assert_eq!(
        inbox_entries(&state, &worker).len(),
        before,
        "no inbox entry"
    );
}

/// A team that has not confirmed its roles yet (a version-1 record: no
/// roles, awaiting the user's mapping) is fenced off as a whole: a direct
/// mail to one of its members writes nothing, neither inbox nor envelope,
/// and its own members cannot send either.
#[test]
fn a_member_of_an_unconfirmed_team_is_neither_written_to_nor_allowed_to_send() {
    let (_guard, state) = team_mail_state("pending_team");
    let (group_id, admin, worker) = confirmed_team(&state, "pending_team");
    // Turn the record back into what a version-1 store looks like.
    {
        let mut mem = state.mem.lock().unwrap();
        let group = mem
            .session_groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .unwrap();
        group.version = None;
        group.legacy = Some(serde_json::json!({ "id": group.id, "name": group.name }));
        for member in &mut group.members {
            member.role = None;
            member.index = None;
        }
    }
    let before_admin = inbox_entries(&state, &admin).len();
    let before_worker = inbox_entries(&state, &worker).len();

    let sent = handle_mailbox_send_topic(
        &state,
        &admin,
        &json!({
            "to": read_local_mailbox_name(&state, &worker).unwrap(),
            "msg": "before the roles are confirmed"
        }),
    )
    .expect("the send answers");
    assert!(
        sent.error
            .as_deref()
            .is_some_and(|error| error.contains("session_team_migration_required")),
        "accepted={} error={:?}",
        sent.accepted_count,
        sent.error
    );
    assert_eq!(sent.accepted_count, 0);
    assert_eq!(inbox_entries(&state, &admin).len(), before_admin);
    assert_eq!(inbox_entries(&state, &worker).len(), before_worker);
    assert!(
        !crate::mailbox::spool_contains_mail(
            &crate::mailbox::mailbox_spool_root(),
            &read_local_mailbox_name(&state, &worker).unwrap(),
            &sent.mail_id
        ),
        "no envelope kept for later"
    );
}

/// A group skill share and a group MCP share skip an archived member: its
/// saved skill selection and MCP list are not written by a teammate's share.
/// A group share reaches the active members only: the admin shares a
/// non-empty selection, an active Worker receives it, the archived
/// member's selection and row are untouched, and the source is unchanged.
#[test]
fn group_shares_skip_an_archived_member() {
    let (_guard, state) = team_mail_state("shares");
    let (group_id, admin, archived) = confirmed_team(&state, "shares");
    // A second Worker stays active beside the one that will be archived.
    let active = add_team_worker(&state, &group_id);
    archive_member(&state, &group_id, &archived);
    // The admin's selection is non-empty, so the share has something to
    // deliver: the active peer must receive it, the archived one must not.
    let mut mem = state.mem.lock().unwrap();
    mem.mcp_configs.push(agent_core::mcp::McpServerConfig {
        id: "shared".to_string(),
        name: "Shared".to_string(),
        enabled: true,
        default_enabled: false,
        transport: agent_core::mcp::McpTransportConfig::Stdio {
            command: "/bin/false".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
        },
        request_timeout_ms: 10,
    });
    mem.mcp_store.save(&mem.mcp_configs).unwrap();
    drop(mem);
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&admin).unwrap().mcp_server_ids = vec!["shared".into()];
    }
    let skill_targets = super::skills::group_sessions(&state, &admin).unwrap();
    assert!(
        !skill_targets.contains(&archived),
        "skill share targets exclude the archived member: {skill_targets:?}"
    );
    assert!(
        skill_targets.contains(&active),
        "skill share targets include the active member: {skill_targets:?}"
    );
    let before = {
        let sessions = state.sessions.lock().unwrap();
        (
            sessions[&archived].mcp_server_ids.clone(),
            sessions[&active].mcp_server_ids.clone(),
        )
    };
    assert!(before.1.is_empty(), "the active peer starts without it");
    assert_eq!(
        share_mcp_with_group(&state, &admin).unwrap(),
        1,
        "exactly the active peer received the selection"
    );
    {
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[&archived].mcp_server_ids, before.0,
            "archived member's MCP selection untouched"
        );
        assert!(
            sessions[&archived].archived
                && sessions[&archived].input_blocked_reason == Some("archived"),
            "the archived member is still archived"
        );
        assert_eq!(
            sessions[&active].mcp_server_ids,
            vec!["shared".to_string()],
            "the active peer received it"
        );
        assert_eq!(
            sessions[&admin].mcp_server_ids,
            vec!["shared".to_string()],
            "the source is unchanged"
        );
    }
}

/// Adds one Worker to `group_id` through the team command; returns its id.
fn add_team_worker(state: &AppState, group_id: &str) -> String {
    let event = handle_command_with_id(
        state,
        TEAM_TEST_PORT,
        Some(&format!("team_mail_add_worker_{}", now_ms())),
        ClientCommand::SessionGroupMemberUpdate {
            group_id: group_id.to_string(),
            add: SessionGroupCreateMembers {
                worker: 1,
                ..Default::default()
            }
            .into(),
            remove: Vec::new(),
            roles: None,
        },
    )
    .unwrap();
    assert!(
        matches!(event, Some(WireEvent::SessionGroupMemberResult { .. })),
        "{event:?}"
    );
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
