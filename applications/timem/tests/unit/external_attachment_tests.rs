//! General HTTP file staging and admission compensation.
use super::*;
use agent_core::session_store::{ExternalAccessSettings, FeishuBinding};
use external_access::Key;
use std::sync::Arc;

#[test]
fn native_staging_rolls_back_partial_batches_and_enforces_decoded_limits() {
    use base64::Engine as _;
    let state = crate::server::tests::routing_test_state();
    let item = |name: &str, bytes: &[u8]| Incoming {
        name: name.into(),
        media_type: "text/plain".into(),
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    };
    let exact = item("exact.txt", &vec![b'x'; 2 * 1024 * 1024]);
    assert!(stage(&state, "session_a", &[exact]).is_ok());
    let first = || item("report.txt", "合成内容".as_bytes());
    for invalid in [
        item("../wrong.txt", b"x"),
        item("bad.txt", &[0xff]),
        item("empty.txt", b""),
        item("nul.txt", b"x\0"),
        item("large.txt", &vec![b'x'; 2 * 1024 * 1024]),
        Incoming {
            media_type: "image/png".into(),
            ..item("bad.png", b"\x89PNG\r\n\x1a\n")
        },
    ] {
        assert_eq!(
            stage(&state, "session_a", &[first(), invalid])
                .err()
                .as_deref(),
            Some("attachment_invalid")
        );
        let uploads = state.template.data_dir.join("web_uploads/session_a");
        assert!(std::fs::read_dir(uploads).unwrap().next().is_none());
    }
    let staged = stage(&state, "session_a", &[first()]).unwrap();
    let path = std::path::PathBuf::from(&staged.0[0].path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "合成内容");
    drop(staged);
    assert!(!path.exists());
}

#[tokio::test]
async fn ask_external_unreadable_finishes_only_this_request() {
    ask_failure("unreadable");
}
#[tokio::test]
async fn ask_external_stopped_worker_finishes_only_this_request() {
    ask_failure("shutdown");
}
#[tokio::test]
async fn ask_external_revoked_finishes_and_refuses_same_id() {
    ask_failure("revoked");
}
fn ask_failure(fault: &str) {
    use crate::server::{
        resolve_work_instruction_decision, tests, HostDecision, WorkInstructionLoadMode,
    };
    let state = tests::routing_test_state();
    let id = tests::register_real_worker(&state, "ASK_EXTERNAL");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        session.external_access.general_enabled = Some(true);
        session.external_access.general_attachments_enabled = true;
        std::fs::write(
            std::path::Path::new(&session.current_dir).join("AGENTS.md"),
            "guide",
        )
        .unwrap();
    }
    let png = Incoming {
        name:"ask.png".into(), media_type:"image/png".into(),
        data_base64:"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNg+M8AAAICAQB7CYF4AAAAAElFTkSuQmCC".into(),
    };
    let permit = Access {
        epoch: *state.mem_epoch.read().unwrap(),
        binding: None,
        key: None,
        file_generation: state.sessions.lock().unwrap()[&id].file_generation.clone(),
        result_scope: None,
        requires_files: true,
        incoming: Some(Arc::new(vec![png])),
    };
    let submit = || {
        submit_scoped(
            &state,
            &id,
            &permit.command_id("same_id"),
            "probe".into(),
            &permit,
        )
        .unwrap()
        .unwrap()
    };
    let old = submit();
    let (rid, key, path) = {
        let sessions = state.sessions.lock().unwrap();
        let pending = sessions[&id]
            .pending_work_instruction_turn
            .as_ref()
            .unwrap();
        (
            pending.request_id.clone(),
            pending.external_key.clone().unwrap(),
            pending.attachments[0].path.clone(),
        )
    };
    let (_, token) = revocation_token(&state, &id, &key).unwrap();
    let sibling = stage(&state, &id, permit.incoming.as_ref().unwrap()).unwrap();
    let expected = match fault {
        "shutdown" => {
            crate::server::primary_worker_handle(&state, &id)
                .unwrap()
                .request_shutdown()
                .unwrap();
            "core_session_worker_stopped"
        }
        "revoked" => {
            let mut sessions = state.sessions.lock().unwrap();
            let settings = &mut sessions.get_mut(&id).unwrap().external_access;
            settings.general_attachments_enabled = false;
            state.agent_api.revoke_removed(&id, settings);
            "external_access_disabled"
        }
        _ => {
            std::fs::remove_file(&path).unwrap();
            "image_attachment_unreadable"
        }
    };
    let err = resolve_work_instruction_decision(&state, &id, Some(&rid), HostDecision::Decline)
        .unwrap_err();
    assert_eq!(err, expected);
    assert!(!std::path::Path::new(&path).exists());
    assert!(std::path::Path::new(&sibling.0[0].path).exists());
    {
        let sessions = state.sessions.lock().unwrap();
        let s = &sessions[&id];
        assert!(!session_busy(s), "failed Ask left a busy turn");
        let turn = s.turns.iter().find(|t| t.turn_id == old.turn_id).unwrap();
        assert!(turn_is_terminal(turn));
        assert!(s.pending_work_instruction_turn.is_none());
        assert_eq!(
            turn.completion.as_ref().unwrap()["stop_reason"],
            "ModelError"
        );
        assert_eq!(turn.completion.as_ref().unwrap()["stats"]["llm_calls"], 0);
        assert_eq!(s.messages.iter().filter(|m| m.text == "probe").count(), 1);
        assert_eq!(
            request_summary(&state, s, &permit.command_id("same_id")),
            Some((old.turn_id.clone(), true, true))
        );
        assert!(s.attachments.is_empty());
    }
    assert!(token.is_revoked());
    let records = crate::server::current_session_store(&state)
        .unwrap()
        .read_history_page(&id, None, 100)
        .unwrap()
        .records;
    let restored = crate::server::restored_turns_from_history_records(records);
    let matches: Vec<_> = restored
        .iter()
        .filter(|t| t.turn_id == old.turn_id)
        .collect();
    assert_eq!(matches.len(), 1);
    let t = matches[0];
    assert_eq!(t.state, "completed");
    assert_eq!(t.completion.as_ref().unwrap()["stop_reason"], "ModelError");
    assert_eq!(t.user_entries.len(), 1);
    assert_eq!(t.user_entries[0].kind, EXTERNAL_SUPPLEMENT_KIND);
    assert_eq!(
        scoped_result(&id, "same_id", t, false)["outcome"],
        "unanswered"
    );
    assert!(state
        .agent_api
        .scoped
        .lock()
        .unwrap()
        .get(&key)
        .is_none_or(|r| r.closed_at.is_some() && r.files.0.is_empty()));
    if fault == "revoked" {
        assert_eq!(
            submit_scoped(
                &state,
                &id,
                &permit.command_id("same_id"),
                "probe".into(),
                &permit
            )
            .err()
            .as_deref(),
            Some("external_access_disabled")
        );
    }
}

#[test]
fn files_follow_the_authority_that_admits_the_text() {
    // Two authorities admit external text: a saved managed binding (the
    // user approved the connection) and the General HTTP API (its explicit
    // flag). Files follow the same authority, with no switch of their own
    // on the managed side; the General side keeps its explicit flag and its
    // generation.
    let state = crate::server::tests::routing_test_state();
    let mut sessions = state.sessions.lock().unwrap();
    let session = sessions.values_mut().next().unwrap();
    let saved = agent_core::session_store::FeishuBinding {
        profile: "team-a".into(),
        app_id: Some("cli_a".into()),
    };
    session.external_access =
        ExternalAccessSettings::from_feishu_bindings([saved.clone()]).unwrap();
    let generation = session.file_generation.clone();
    // A managed permit is one that names a binding key; the key itself is
    // checked against the live table only by `allows`, not by the file rule.
    let permit = |managed: bool, binding: Option<FeishuBinding>| Access {
        epoch: 1,
        key: managed.then(|| Key::new("s", "team-a")),
        binding,
        file_generation: generation.clone(),
        result_scope: None,
        requires_files: true,
        incoming: None,
    };
    // Managed: the saved binding under the same App admits files as it
    // admits text, with no attachment flag anywhere.
    assert!(
        permit(true, Some(saved.clone())).files_allowed(session),
        "a saved binding carries files with its text"
    );
    assert!(
        !permit(true, None).files_allowed(session),
        "no attachment flag: the General switch does not stand in for a binding"
    );
    let removed = ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
        profile: "team-a".into(),
        app_id: Some("cli_other".into()),
    }])
    .unwrap();
    assert!(
        !permit(true, Some(saved.clone())).files_allowed_by(&removed),
        "a binding the user removed or re-bound to another App admits nothing"
    );
    // General: the explicit flag, and a stale generation retracts it.
    session.external_access = ExternalAccessSettings {
        general_enabled: Some(true),
        general_attachments_enabled: false,
        ..Default::default()
    };
    assert!(!permit(false, None).files_allowed(session));
    session.external_access.general_attachments_enabled = true;
    assert!(permit(false, None).files_allowed(session));
    session.file_generation = Default::default();
    assert!(!permit(false, None).files_allowed(session));
    assert!(!permit(false, None).allows(&state, &session.session_id, session));
    let mut text_only = permit(false, None);
    text_only.requires_files = false;
    assert!(text_only.allows(&state, &session.session_id, session));
}

#[tokio::test]
async fn immediate_scoped_bind_failure_closes_the_recorded_turn() {
    use crate::server::{submit_turn_with_external_key, tests, WorkInstructionLoadMode};
    let state = tests::routing_test_state();
    let id = tests::register_real_worker(&state, "START_EXTERNAL");
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .runtime
        .settings
        .work_instruction_mode = WorkInstructionLoadMode::Off;
    // Directly supply an expired key. Settings commits normally serialize with admission.
    let mut events = state.events.subscribe();
    let command = command_id_for("missing_binding");
    let err =
        submit_turn_with_external_key(&state, &id, "recorded".into(), &command, "expired", vec![])
            .err()
            .unwrap();
    assert_eq!(err, "external_request_closed");
    let records = crate::server::current_session_store(&state)
        .unwrap()
        .read_history_page(&id, None, 100)
        .unwrap()
        .records;
    let restored = crate::server::restored_turns_from_history_records(records);
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&id];
    assert!(!session_busy(session));
    let (turn, scoped) = find_turn(session, &command).unwrap();
    assert!(scoped && turn_is_terminal(turn));
    assert_eq!(
        turn.completion.as_ref().unwrap()["stop_reason"],
        "ModelError"
    );
    assert_eq!(restored.last().unwrap().turn_id, turn.turn_id);
    let mut sequence = Vec::new();
    while let Ok(crate::server::WireEvent::SemanticEvent { event, .. }) = events.try_recv() {
        use crate::server::WireEvent;
        match *event {
            WireEvent::TurnUpdated {
                session_id,
                turn: update,
            } if session_id == id => {
                assert_eq!(update.turn_id, turn.turn_id);
                assert_eq!(update.state, "pending");
                sequence.push("update");
            }
            WireEvent::TurnFinished {
                session_id,
                turn_id,
                outcome,
            } if session_id == id => {
                assert_eq!(turn_id.as_deref(), Some(turn.turn_id.as_str()));
                assert_eq!(outcome["completion"]["stop_reason"], "ModelError");
                sequence.push("finish");
            }
            _ => {}
        }
    }
    assert_eq!(sequence, ["update", "finish"]);
    assert_eq!(restored.last().unwrap().completion, turn.completion);
}
