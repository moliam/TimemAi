//! General HTTP file staging and admission compensation.
use super::*;
use crate::server::ModelEndpointConfig;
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
    assert!(stage(&state, "session_a", false, &[exact]).is_ok());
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
            stage(&state, "session_a", false, &[first(), invalid])
                .err()
                .as_deref(),
            Some("attachment_invalid")
        );
        let uploads = state.template.data_dir.join("web_uploads/session_a");
        assert!(std::fs::read_dir(uploads).unwrap().next().is_none());
    }
    let staged = stage(&state, "session_a", false, &[first()]).unwrap();
    let path = std::path::PathBuf::from(&staged.0[0].path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "合成内容");
    drop(staged);
    assert!(!path.exists());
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
        scope: Default::default(),
        group_name: None,
        group_names: std::collections::BTreeMap::new(),
    };
    session.external_access =
        ExternalAccessSettings::from_feishu_bindings([saved.clone()]).unwrap();
    let generation = session.file_generation.clone();
    // A managed permit is one that names a binding key; the key itself is
    // checked against the live table only by `allows`, not by the file rule.
    let permit = |managed: bool, binding: Option<FeishuBinding>| Access {
        epoch: 1,
        key: managed.then(|| Key::new("s", "team-a")),
        link_id: managed.then_some(1),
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
        scope: Default::default(),
        group_name: None,
        group_names: std::collections::BTreeMap::new(),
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
                ..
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

#[tokio::test]
async fn revoked_staged_png_before_core_enqueue_has_a_durable_unanswered_receipt() {
    use crate::server::{self, AuthQuery, WorkInstructionLoadMode};
    use base64::Engine as _;
    use std::sync::{mpsc, Mutex};

    const REQUEST: &str = "staged_png_revoked";
    const PORT: u16 = 12345;
    let mut state = server::tests::routing_test_state();
    state.agent_api = Arc::new(AgentApi::new(true));
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let id = server::tests::register_direct_resume_capture_worker(&state, Arc::clone(&prompts));
    let file_generation = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Off;
        session.external_access.general_enabled = Some(true);
        session.external_access.general_attachments_enabled = true;
        session.file_generation.clone()
    };
    let epoch = *state.mem_epoch.read().unwrap();
    let permit = Access {
        epoch,
        binding: None,
        key: None,
        link_id: None,
        file_generation,
        result_scope: None,
        requires_files: true,
        incoming: Some(Arc::new(vec![Incoming {
            name: "staged.png".into(),
            media_type: "image/png".into(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(PNG),
        }])),
    };
    let (reserved, reservation) = tokio::sync::oneshot::channel();
    let (release, blocked) = mpsc::sync_channel(0);
    *state.scoped_pre_enqueue.lock().unwrap() = Some(Box::new(move |key, turn| {
        let path = turn.user_entries[0].attachments[0].path.clone();
        reserved
            .send((key.to_owned(), turn.turn_id.clone(), path))
            .unwrap();
        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
    }));
    let command = permit.command_id(REQUEST);
    let submit = tokio::task::spawn_blocking({
        let (state, id, command) = (state.clone(), id.clone(), command.clone());
        move || {
            submit_scoped(
                &state,
                &id,
                &command,
                "must not reach model".into(),
                &permit,
            )
            .map(|_| ())
        }
    });
    let (key, turn_id, path) = tokio::time::timeout(Duration::from_secs(5), reservation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), PNG);
    let (_, token) = revocation_token(&state, &id, &key).unwrap();
    let peer = ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41000)));
    let headers = || {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "localhost".parse().unwrap());
        headers
    };
    // The public General submission wrapper serializes admission with this PUT.
    // Drive the lower scoped boundary here to exercise the same failure and
    // compensation path without bypassing authority checks inside it.
    let response = external_access::put(
        State((state.clone(), PORT)),
        peer,
        Path(id.clone()),
        Query(AuthQuery { token: None }),
        headers(),
        Ok(axum::Json(
            serde_json::from_value(json!({
                "mem_epoch": epoch, "general_attachments_enabled": false,
                "previous": { "general_enabled": true, "general_attachments_enabled": true },
            }))
            .unwrap(),
        )),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(token.is_revoked());
    release.send(()).unwrap();
    assert_eq!(
        submit.await.unwrap().unwrap_err(),
        "external_access_disabled"
    );
    assert!(!std::path::Path::new(&path).exists());
    let completion = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&id];
        let (turn, scoped) = find_turn(session, &command).unwrap();
        assert!(scoped && turn_is_terminal(turn));
        assert!(!session_busy(session));
        assert_eq!(turn.completion.as_ref().unwrap()["stats"]["llm_calls"], 0);
        turn.completion.clone()
    };
    assert!(prompts.lock().unwrap().is_empty());
    let receipt = |state: AppState, id: String| async move {
        let response = result(
            State((state, PORT)),
            peer,
            Path((id, REQUEST.to_owned())),
            Query(AuthedQuery::default()),
            headers(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice::<serde_json::Value>(
            &axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap(),
        )
        .unwrap()
    };
    let before = receipt(state.clone(), id.clone()).await;
    assert_eq!(before["turn_id"], turn_id);
    assert_eq!(before["state"], "unanswered");
    assert_eq!(before["replies"], json!([]));

    let mut restarted = server::tests::routing_test_state();
    restarted.mem = Arc::new(Mutex::new(state.mem.lock().unwrap().clone()));
    restarted.sessions.lock().unwrap().clear();
    restarted.agent_api = Arc::new(AgentApi::new(true));
    assert_eq!(
        server::restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        1
    );
    assert_eq!(receipt(restarted.clone(), id.clone()).await, before);
    let restarted_sessions = restarted.sessions.lock().unwrap();
    let (restored, _) = find_turn(&restarted_sessions[&id], &command).unwrap();
    assert_eq!(restored.completion, completion);
    drop(restarted_sessions);

    let next = server::submit_turn(&state, &id, "independent next input".into()).unwrap();
    assert_ne!(next.turn_id, turn_id);
    // Progress is bounded by the worker's actual events (no fixed sleep and
    // no injected error). Its only model request must belong to the new input.
    let started = Instant::now();
    loop {
        for (session, context, worker, event) in server::drain_worker_events(&state) {
            server::handle_scoped_worker_event(&state, &session, &context, &worker, event);
        }
        if !session_busy(&state.sessions.lock().unwrap()[&id]) {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("independent next input"));
    assert!(!prompts[0].contains("must not reach model"));
}

// ---------------------------------------------------------------------------
// What the model may see: the catalog's word on the Agent's endpoint.
// ---------------------------------------------------------------------------

/// A valid 1×1 PNG.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc`\xf8\xcf\x00\x00\x02\x02\x01\x00{\t\x81x\x00\x00\x00\x00IEND\xaeB`\x82";

/// An endpoint as the Host stores it, with the identity the catalog would
/// have to match: model, provider and base URL as the entry documents them.
fn endpoint(
    id: &str,
    catalog_id: Option<&str>,
    model: &str,
    base_url: &str,
) -> ModelEndpointConfig {
    ModelEndpointConfig {
        native_compaction: false,
        native_compaction_observation: None,
        requirements: Default::default(),
        catalog_id: catalog_id.map(str::to_owned),
        id: id.to_owned(),
        name: id.to_owned(),
        model: model.to_owned(),
        api_protocol: "openai-compatible".to_owned(),
        response_protocol: "xml".to_owned(),
        base_url: base_url.to_owned(),
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 10_000,
        stream: false,
        allow_cross_origin_redirects: false,
        private_ca_pem: String::new(),
        api_key: String::new(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        capability_probe: None,
        function_calling: true,
    }
}

/// The Agent's endpoint decides whether an image reaches the model as an
/// image part: a model the catalog documents as text-only gets none (the
/// image stays a named file in the attachments), a model documented for
/// images gets it, and a model the catalog does not vouch for (no entry,
/// or one whose model/provider/URL does not match) is never assumed
/// text-only.
#[test]
fn a_text_only_model_gets_no_image_parts_and_keeps_the_image_as_a_file() {
    use base64::Engine as _;
    let state = crate::server::tests::routing_test_state();
    let id = crate::server::tests::register_real_worker(&state, "session_images");
    let png = Incoming {
        name: "shot.png".into(),
        media_type: "image/png".into(),
        data_base64: base64::engine::general_purpose::STANDARD.encode(PNG),
    };
    let files = stage(&state, id.as_str(), true, &[png]).unwrap();
    let attachments = files.0.clone();
    assert_eq!(attachments.len(), 1);
    let text_only = endpoint(
        "ds",
        Some("ds-v4-pro"),
        "deepseek-v4-pro",
        "https://api.deepseek.com",
    );
    let sees = endpoint(
        "glm",
        agent_core::model_catalog::models()
            .iter()
            .find(|m| m.input_modalities.iter().any(|x| x == "image"))
            .map(|m| m.id.as_str()),
        // The entry's own model and URL, so the catalog vouches for it.
        agent_core::model_catalog::models()
            .iter()
            .find(|m| m.input_modalities.iter().any(|x| x == "image"))
            .map(|m| m.model.as_str())
            .unwrap(),
        agent_core::model_catalog::models()
            .iter()
            .find(|m| m.input_modalities.iter().any(|x| x == "image"))
            .and_then(|m| m.protocols.first())
            .map(|p| p.base_url.as_str())
            .unwrap(),
    );
    let mut mem = state.mem.lock().unwrap();
    mem.model_endpoints = vec![
        text_only,
        sees.clone(),
        // The catalog id of a text-only entry on an endpoint whose model is
        // not that entry's: the catalog says nothing about this endpoint.
        endpoint(
            "mismatch",
            Some("ds-v4-pro"),
            "some-other-model",
            "https://api.deepseek.com",
        ),
    ];
    drop(mem);
    let bind = |endpoint_id: &str| {
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id.as_str())
            .unwrap()
            .runtime
            .model_endpoint_id = Some(endpoint_id.to_owned());
    };
    // A documented text-only model: no image part, and the file is still
    // there for the Agent to open.
    bind("ds");
    assert!(
        super::super::turn_image_parts_for(&state, id.as_str(), &attachments)
            .unwrap()
            .is_empty()
    );
    assert!(std::path::Path::new(&attachments[0].path).exists());
    // A documented vision model: the image part, with the real bytes.
    bind("glm");
    let parts = super::super::turn_image_parts_for(&state, id.as_str(), &attachments).unwrap();
    assert_eq!(parts.len(), 1, "{:?}", parts.len());
    // An endpoint the catalog does not vouch for is not guessed at.
    bind("mismatch");
    assert_eq!(
        super::super::turn_image_parts_for(&state, id.as_str(), &attachments)
            .unwrap()
            .len(),
        1
    );
    // No endpoint bound at all: the standing rule, images go.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(id.as_str())
        .unwrap()
        .runtime
        .model_endpoint_id = None;
    assert_eq!(
        super::super::turn_image_parts_for(&state, id.as_str(), &attachments)
            .unwrap()
            .len(),
        1
    );
}

/// Fix the interleaving at the staging boundary: the Host saw a busy
/// turn, but its worker mailbox is already closed when admission tries it.
/// Close that turn before enqueueing and require the real fallback to take
/// the original file. Ask keeps the new turn from starting asynchronously.
#[tokio::test]
async fn a_staged_row_keeps_its_bytes_when_a_closed_busy_turn_falls_back() {
    use crate::server::tests;
    use base64::Engine as _;
    let state = tests::routing_test_state();
    let id = tests::register_real_worker(&state, "stage_gap");
    let old_turn = "old_busy_turn";
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&id).unwrap();
        session.external_access.general_enabled = Some(true);
        session.external_access.general_attachments_enabled = true;
        std::fs::write(
            std::path::Path::new(&session.current_dir).join("AGENTS.md"),
            "guide",
        )
        .unwrap();
        session.active_turn_id = Some(old_turn.into());
        session.turns.push(WebTurn {
            preview: None,
            turn_id: old_turn.into(),
            state: "running".into(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,
            capability_changes: Default::default(),
            file_changes: None,
            work_diagrams: Default::default(),
            file_change_state: Default::default(),
            core_turn_id: None,
        });
    }
    let permit = Access {
        epoch: *state.mem_epoch.read().unwrap(),
        key: None,
        link_id: None,
        binding: None,
        file_generation: state.sessions.lock().unwrap()[&id].file_generation.clone(),
        result_scope: None,
        requires_files: true,
        incoming: Some(Arc::new(vec![Incoming {
            name: "shot.png".into(),
            media_type: "image/png".into(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(PNG),
        }])),
    };
    let mut staged = None;
    let new_turn = super::submit_scoped_after_stage(
        &state,
        &id,
        &permit.command_id("stage_gap"),
        "with attachment".into(),
        &permit,
        |key| {
            let path = state.agent_api.scoped.lock().unwrap()[key].files.0[0]
                .path
                .clone();
            assert_eq!(std::fs::read(&path).unwrap(), PNG);
            super::close_turn(&state, &id, Some(old_turn));
            {
                let mut sessions = state.sessions.lock().unwrap();
                let session = sessions.get_mut(&id).unwrap();
                session.active_turn_id = None;
                session.turns[0].state = "interrupted".into();
            }
            assert_eq!(
                std::fs::read(&path).expect("old turn released a newly staged file"),
                PNG
            );
            staged = Some((key.to_owned(), path));
        },
    )
    .unwrap()
    .unwrap();
    assert_ne!(new_turn.turn_id, old_turn);
    let (key, path) = staged.unwrap();
    assert_eq!(new_turn.user_entries[0].attachments[0].path, path);
    assert_eq!(
        state.agent_api.scoped.lock().unwrap()[&key].turn,
        new_turn.turn_id
    );
    assert_eq!(std::fs::read(&path).unwrap(), PNG);
    super::close_turn(&state, &id, Some(&new_turn.turn_id));
    assert!(!std::path::Path::new(&path).exists());
}

#[test]
fn session_wide_close_refuses_staging_install_and_never_revives_the_row() {
    use base64::Engine as _;
    let state = crate::server::tests::routing_test_state();
    let id = "session_a";
    let (context, worker) = crate::server::primary_worker_scope(&state, id).unwrap();
    let token = agent_core::ExternalRequestRevocation::new();
    let permit = Access {
        epoch: *state.mem_epoch.read().unwrap(),
        key: None,
        link_id: None,
        binding: None,
        file_generation: Default::default(),
        result_scope: None,
        requires_files: false,
        incoming: None,
    };
    super::pre_bind_row(
        &mut state.agent_api.scoped.lock().unwrap(),
        "request".into(),
        "command".into(),
        id,
        context,
        worker,
        &token,
        &permit,
    );
    let files = stage(
        &state,
        id,
        true,
        &[Incoming {
            name: "shot.png".into(),
            media_type: "image/png".into(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(PNG),
        }],
    )
    .unwrap();
    let path = std::path::PathBuf::from(&files.0[0].path);
    super::close_turn(&state, id, None);
    assert_eq!(
        super::install_staged_files(&state, id, "request", files).unwrap_err(),
        "external_request_closed"
    );
    assert_eq!(
        super::bind_turn(&state, id, "new", "request").unwrap_err(),
        "external_request_closed"
    );
    assert!(token.is_revoked());
    assert!(!path.exists());
}
