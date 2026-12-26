//! Host-side external access boundaries that the browser acceptance cannot
//! reach with a scripted Host: the startup recovery list cap and the managed
//! gateway capacity.
use super::*;

fn saved_feishu(profile: &str, app_id: &str) -> ExternalAccessSettings {
    ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
        profile: profile.to_string(),
        app_id: Some(app_id.to_string()),
    }])
    .unwrap()
}

fn saved_feishu_many(bindings: &[(&str, &str)]) -> ExternalAccessSettings {
    ExternalAccessSettings::from_feishu_bindings(bindings.iter().map(|(profile, app_id)| {
        FeishuBinding {
            profile: profile.to_string(),
            app_id: Some(app_id.to_string()),
        }
    }))
    .unwrap()
}

fn api_only() -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: Some(true),
        ..Default::default()
    }
}

fn item_profile(item: &serde_json::Value) -> &str {
    item["profile"]
        .as_str()
        .expect("binding item names its profile")
}

fn sessions_with(
    state: &AppState,
    settings: impl Fn(usize) -> ExternalAccessSettings,
    count: usize,
) {
    let mut sessions = state.sessions.lock().unwrap();
    let template = sessions.values().next().unwrap().clone();
    sessions.clear();
    for index in 0..count {
        let mut session = template.clone();
        session.session_id = format!("session-{index}");
        session.display_name = format!("Agent {index}");
        session.external_access = settings(index);
        sessions.insert(session.session_id.clone(), session);
    }
}

fn claimed_items(body: &serde_json::Value) -> Vec<serde_json::Value> {
    body["items"].as_array().unwrap().clone()
}

#[test]
fn recovery_list_keeps_4096_candidates_and_refuses_the_4097th_instead_of_guessing() {
    let state = crate::server::tests::routing_test_state();
    // 4096 bindings exactly fill the plan: 2048 Agents with two bindings
    // each. Counting is per binding, so multi-binding Agents never hide a
    // binding behind the Agent-level cap.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2049,
    );
    prepare_recovery(&state);
    let body = claim_recovery(&state).unwrap();
    let items = claimed_items(&body);
    assert_eq!(
        items.iter().filter(|item| item["feishu"] == true).count(),
        4096,
        "4096 bindings are all offered"
    );
    assert_eq!(body["limit"], MAX_GATEWAYS);
    assert_eq!(body["overflow"], serde_json::Value::Null);
    assert!(
        items
            .iter()
            .all(|item| item["feishu"] == true || item["general"] == true),
        "only restorable bindings or read-only General rows are listed"
    );
    let mut first_agent: Vec<&str> = items
        .iter()
        .filter(|item| item["feishu"] == true && item["session_id"] == "session-1")
        .map(item_profile)
        .collect();
    first_agent.sort_unstable();
    assert_eq!(
        first_agent,
        ["team-a", "team-b"],
        "both bindings of one Agent are offered separately"
    );

    // One more binding: the Host refuses to present a partial choice list
    // instead of silently dropping bindings the user cannot see.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2050,
    );
    state.external_access.clear();
    prepare_recovery(&state);
    let body = claim_recovery(&state).unwrap();
    assert_eq!(body["overflow"], true);
    assert_eq!(claimed_items(&body).len(), 0);
    assert!(body.get("ticket").is_none(), "overflow grants no ticket");
    // The overflow answer is terminal: a second claim does not resurrect it.
    let again = claim_recovery(&state).unwrap();
    assert_eq!(again["items"].as_array().unwrap().len(), 0);
    assert!(again.get("overflow").is_none());
}

#[test]
fn recovery_plan_ignores_agents_without_any_saved_external_binding() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 3);
    prepare_recovery(&state);
    let body = claim_recovery(&state).unwrap();
    assert!(claimed_items(&body).is_empty());
    // An empty plan still issues a ticket so the dialog can close cleanly.
    assert!(body["ticket"].is_string());
}

#[test]
fn managed_gateway_capacity_is_sixteen_and_reuses_no_foreign_slot() {
    for running in [0, 15, 16, 17] {
        assert_eq!(
            gateway_capacity_exhausted(running),
            running >= MAX_GATEWAYS,
            "running={running}"
        );
    }
    assert_eq!(MAX_GATEWAYS, 16);
}

#[test]
fn recovery_ticket_is_single_use_and_bound_to_the_claimed_plan() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |index| saved_feishu_many(&[("team-a", &format!("cli_a_{index}")), ("team-b", "cli_b")]),
        2,
    );
    prepare_recovery(&state);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state).unwrap();
    assert_eq!(
        claimed_items(&body).len(),
        4,
        "one shared App ID across two Agents is still listed; the Host refuses it at start"
    );
    let ticket = body["ticket"].as_str().unwrap().to_string();
    // A changed binding invalidates the pending entry: no listener starts for
    // a profile the user has since edited.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access = saved_feishu_many(&[("team-a", "cli_a_1"), ("team-c", "cli_other")]);
    let taken = take_recovery(&state, "session-1", "team-b", epoch, &ticket);
    assert!(matches!(taken, Err(CONFLICT)), "{taken:?}");
    // A stale epoch or unknown ticket never starts anything either.
    assert!(matches!(
        take_recovery(&state, "session-0", "team-a", epoch + 1, &ticket),
        Err(CONFLICT)
    ));
    // Taking one binding leaves the Agent's other binding pending.
    let (profile, app_id) = take_recovery(&state, "session-0", "team-a", epoch, &ticket).unwrap();
    assert_eq!((profile.as_str(), app_id.as_str()), ("team-a", "cli_a_0"));
    assert!(matches!(
        take_recovery(&state, "session-0", "team-a", epoch, &ticket),
        Err(CONFLICT)
    ));
    let (profile, _) = take_recovery(&state, "session-0", "team-b", epoch, &ticket).unwrap();
    assert_eq!(profile, "team-b");
}

#[test]
fn legacy_single_field_update_cannot_overwrite_a_multi_binding_agent() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // A legacy client sends only `feishu_profile` and a `previous` without the
    // list. The Host refuses to drop the binding the client never saw.
    let legacy = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: Some("team-a".into()),
        feishu_profiles: None,
    };
    let next = saved_feishu("team-a", "cli_a");
    assert!(matches!(
        persist(&state, "session-0", epoch, &legacy, &next),
        Err(CONFLICT)
    ));
    // A client that saw the whole list may remove one binding; the other
    // keeps its place and its App ID.
    let seen = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: None,
        feishu_profiles: Some(vec!["team-a".into(), "team-b".into()]),
    };
    let next = saved_feishu("team-a", "cli_a");
    assert!(persist(&state, "session-0", epoch, &seen, &next).is_ok());
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(
        saved.feishu_bindings(),
        vec![FeishuBinding {
            profile: "team-a".into(),
            app_id: Some("cli_a".into())
        }]
    );
    // A list the client misremembers is a conflict, never a silent rewrite.
    let stale = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: None,
        feishu_profiles: Some(vec!["team-x".into(), "team-a".into()]),
    };
    let next = ExternalAccessSettings::default();
    assert!(matches!(
        persist(&state, "session-0", epoch, &stale, &next),
        Err(CONFLICT)
    ));
}

#[test]
fn admission_refuses_duplicate_identity_in_use_apps_and_a_full_host() {
    let mut bindings: HashMap<Key, Binding> = HashMap::new();
    let stub = |profile: &str, app_id: &str| Binding {
        token: format!("timem-feishu-{app_id}"),
        app_id: app_id.to_owned(),
        epoch: 1,
        result_scope: String::new(),
        profile: profile.to_owned(),
        gateway: None,
        started_at: Instant::now(),
        restart_attempts: 0,
        retry_at: None,
        failure: None,
    };
    // A binding that only records why it could not start holds neither its
    // App ID nor capacity: the same App ID may be bound elsewhere, or re-saved
    // here, and the failure entry is replaced.
    let failed = stub("team-a", "cli_same");
    assert!(!failed.claims_app_id());
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &failed,
            &Key::new("s", "team-b"),
            "cli_same"
        ),
        None
    );
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &failed,
            &Key::new("other", "team-b"),
            "cli_same"
        ),
        None
    );
    // A binding that is being restarted after an exit still holds its App ID.
    let mut retrying = stub("team-a", "cli_same");
    retrying.retry_at = Some(Instant::now());
    assert!(retrying.claims_app_id());
    // Same App ID under another profile of the same Agent: duplicate identity.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &retrying,
            &Key::new("s", "team-b"),
            "cli_same"
        ),
        Some("feishu_duplicate_binding")
    );
    // Same App ID under another Agent: in use.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &retrying,
            &Key::new("other", "team-b"),
            "cli_same"
        ),
        Some("feishu_app_in_use")
    );
    // Re-activating the same key is always allowed: it replaces itself.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &retrying,
            &Key::new("s", "team-a"),
            "cli_same"
        ),
        None
    );
    // A different App ID is never an identity conflict.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &retrying,
            &Key::new("s", "team-b"),
            "cli_free"
        ),
        None
    );
    // admission_failure composes the rule with capacity over the whole table.
    bindings.insert(Key::new("s", "team-a"), retrying);
    assert_eq!(
        admission_failure(&bindings, &Key::new("s", "team-b"), "cli_same"),
        Some("feishu_duplicate_binding")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("other", "team-b"), "cli_same"),
        Some("feishu_app_in_use")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("s", "team-b"), "cli_free"),
        None
    );
}

#[test]
fn recovery_rows_report_the_general_api_truthfully_for_dual_agents() {
    let mut state = crate::server::tests::routing_test_state();
    state.agent_api = std::sync::Arc::new(crate::server::agent_api::AgentApi::new(true));
    // Agent 0 has a bot and the API, Agent 1 has a bot and the API off,
    // Agent 2 has the API only, Agent 3 has a bot only.
    sessions_with(
        &state,
        |index| match index {
            0 | 1 => ExternalAccessSettings {
                general_enabled: Some(index == 0),
                ..saved_feishu_many(&[("team-a", &format!("cli_a_{index}"))])
            },
            2 => api_only(),
            _ => saved_feishu("team-b", "cli_b_3"),
        },
        4,
    );
    prepare_recovery(&state);
    let body = claim_recovery(&state).unwrap();
    let items = claimed_items(&body);
    let row = |index: usize| {
        items
            .iter()
            .find(|item| item["session_id"] == format!("session-{index}"))
            .unwrap_or_else(|| panic!("Agent {index} is listed: {items:?}"))
    };
    // A bot row carries the Agent's real API flag: the dialog offers the
    // whole Agent, not just the bot, and never hides an enabled API.
    assert_eq!(
        (row(0)["feishu"].as_bool(), row(0)["general"].as_bool()),
        (Some(true), Some(true))
    );
    // Explicitly off stays off even though the Host-wide default is on;
    // an unset flag follows the Host default.
    assert_eq!(
        (row(1)["feishu"].as_bool(), row(1)["general"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        (row(3)["feishu"].as_bool(), row(3)["general"].as_bool()),
        (Some(true), Some(true))
    );
    // The API-only Agent is listed read-only so the user sees why the dialog
    // appeared; nothing is started for it.
    let api_only_row = row(2);
    assert_eq!(
        (
            api_only_row["feishu"].as_bool(),
            api_only_row["general"].as_bool(),
            api_only_row["profile"].as_str()
        ),
        (Some(false), Some(true), None)
    );
    assert_eq!(items.len(), 4);
}

#[test]
fn recorded_failures_are_bounded_host_wide_and_never_claim_identity() {
    let runtime = Runtime::default();
    let stub = |app_id: &str| Binding {
        token: format!("timem-feishu-{app_id}"),
        app_id: app_id.to_owned(),
        epoch: 7,
        result_scope: String::new(),
        profile: "team-a".to_owned(),
        gateway: None,
        started_at: Instant::now(),
        restart_attempts: 0,
        retry_at: None,
        failure: None,
    };
    for index in 0..=MAX_RECORDED_FAILURES {
        let record_at = Instant::now()
            - std::time::Duration::from_secs(MAX_RECORDED_FAILURES as u64 - index as u64);
        runtime.record_failure(
            Key::new(&format!("session-{index}"), "team-a"),
            FailureRecord {
                epoch: 7,
                reason: "feishu_gateway_exit",
                recorded_at: record_at,
            },
        );
    }
    {
        let failures = runtime.failures.lock().unwrap();
        assert_eq!(
            failures.len(),
            MAX_RECORDED_FAILURES,
            "the table never grows past the bound"
        );
        assert!(
            !failures.contains_key(&Key::new("session-0", "team-a")),
            "the oldest record made room"
        );
        assert!(failures.contains_key(&Key::new(
            &format!("session-{MAX_RECORDED_FAILURES}"),
            "team-a"
        )));
    }
    // A failure record is known (not offered again) but grants nothing: the
    // App ID of a failed binding is free for any other Agent or profile, and
    // a retrying entry elsewhere does not make it an identity conflict.
    assert!(runtime.known(&Key::new("session-1", "team-a")));
    assert_eq!(
        runtime.binding_failure("session-1", "team-a", 7),
        Some("feishu_gateway_exit")
    );
    assert_eq!(
        runtime.binding_failure("session-1", "team-a", 8),
        None,
        "a stale epoch shows no reason"
    );
    // Admission scans the binding table only: the failure table is invisible
    // to it, so the failed App ID is free everywhere.
    let mut bindings: HashMap<Key, Binding> = HashMap::new();
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_any"),
        None
    );
    // A live (retrying) binding elsewhere does hold its App ID, as before.
    let mut live = stub("cli_x");
    live.retry_at = Some(Instant::now());
    bindings.insert(Key::new("other", "team-z"), live);
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_x"),
        Some("feishu_app_in_use")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_free"),
        None
    );
    // Forgetting the record (re-save or revoke) is the only way back.
    runtime.forget_failure(&Key::new("session-1", "team-a"));
    assert!(!runtime.known(&Key::new("session-1", "team-a")));
}

#[test]
fn a_general_only_put_changes_the_flag_and_keeps_every_binding() {
    // The Web client sends the complete `previous` and epoch with only
    // `general_enabled` on top: the binding list is untouched, and the flag
    // must take effect in both directions (the second review found it was
    // swallowed, so the authorization switch never flipped).
    let update: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":false,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    assert!(matches!(update.requested(), Ok(Requested::Unchanged)));
    let saved = ExternalAccessSettings {
        general_enabled: Some(true),
        ..saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
    };
    let off = unchanged_settings(&saved, update.general_enabled);
    assert_eq!(off.general_enabled, Some(false), "off is applied");
    assert_eq!(
        off.feishu_bindings(),
        saved.feishu_bindings(),
        "both bindings stay as saved"
    );
    assert_eq!(
        off.feishu_app_id.as_deref(),
        Some("cli_a"),
        "the legacy fields stay too"
    );
    let back: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":true,"previous":{"general_enabled":false,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    let on = unchanged_settings(&off, back.general_enabled);
    assert_eq!(on.general_enabled, Some(true), "on is applied");
    assert_eq!(on.feishu_bindings(), saved.feishu_bindings());
    // Omitting the flag leaves the saved one alone (no accidental flip).
    let neither: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    let same = unchanged_settings(&saved, neither.general_enabled);
    assert_eq!(same.general_enabled, saved.general_enabled);
    assert_eq!(same.feishu_bindings(), saved.feishu_bindings());
    // An explicit `null` is the Web client's "inherit the Host default": it is
    // written as `None`, not confused with an omitted field (third review).
    let inherit: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":null,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    assert!(matches!(inherit.requested(), Ok(Requested::Unchanged)));
    let inherited = unchanged_settings(&saved, inherit.general_enabled);
    assert_eq!(
        inherited.general_enabled, None,
        "null is written as inherit"
    );
    assert_eq!(
        inherited.feishu_bindings(),
        saved.feishu_bindings(),
        "bindings stay as saved"
    );
    // From an explicit off, inherit writes None too (the Host default decides).
    let inherited_off = unchanged_settings(&off, inherit.general_enabled);
    assert_eq!(inherited_off.general_enabled, None);
    // The same three states on a list PUT.
    let list_inherit: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":null,"previous":{"general_enabled":true,"feishu_profiles":["team-a"]},"feishu_profiles":["team-a"]}"#,
    )
    .unwrap();
    assert!(matches!(list_inherit.requested(), Ok(Requested::List(_))));
    let listed_inherit = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        list_inherit.general_enabled,
    )
    .unwrap();
    assert_eq!(
        listed_inherit.general_enabled, None,
        "a list PUT with null inherits too"
    );
    // A legacy client that names the single field with the full list shape
    // and no General flag still only touches the list.
    let legacy_list: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"previous":{"general_enabled":true,"feishu_profile":"team-a"},"feishu_profile":"team-a"}"#,
    )
    .unwrap();
    assert!(matches!(legacy_list.requested(), Ok(Requested::List(_))));
    let listed = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        legacy_list.general_enabled,
    )
    .unwrap();
    assert_eq!(
        listed.general_enabled,
        Some(true),
        "a list PUT that omits the flag keeps the saved General state"
    );
    let flipped = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        Some(Some(false)),
    )
    .unwrap();
    assert_eq!(
        flipped.general_enabled,
        Some(false),
        "and one that sends it applies it"
    );
}

#[tokio::test]
async fn a_kept_binding_without_a_verified_app_id_is_refused_not_rediscovered() {
    // A saved row without an App ID (older or partial data) that the client
    // keeps: the Host must not discover the profile and adopt whatever bot
    // answers under that name. Re-adding explicitly is the only way.
    let previous = Previous {
        general_attachments_enabled: None,
        general_enabled: Some(false),
        feishu_profiles: Some(vec!["team-a".into(), "team-old".into()]),
        feishu_profile: None,
    };
    let mut saved_app_ids: HashMap<String, String> = HashMap::new();
    saved_app_ids.insert("team-a".into(), "cli_a".into());
    let kept = resolve_requested(
        &["team-a".to_string(), "team-old".to_string()],
        &previous,
        &saved_app_ids,
    )
    .await;
    assert!(
        matches!(
            kept,
            Err((StatusCode::CONFLICT, "feishu_profile_unverified"))
        ),
        "{kept:?}"
    );
    // Dropping the unverified row while keeping the verified one works with
    // the CLI down: no discovery is needed for what stays.
    let dropped = resolve_requested(&["team-a".to_string()], &previous, &saved_app_ids).await;
    assert_eq!(
        dropped.unwrap(),
        vec![("team-a".to_string(), "cli_a".to_string())]
    );
    // Once the Host has a verified App ID for that row, keeping it reuses
    // that identity without any discovery: the CLI being absent changes
    // nothing, and the saved bot is neither re-verified nor re-bound.
    saved_app_ids.insert("team-old".into(), "cli_old".into());
    let reused = resolve_requested(&["team-old".to_string()], &previous, &saved_app_ids).await;
    assert_eq!(
        reused.unwrap(),
        vec![("team-old".to_string(), "cli_old".to_string())]
    );
}

#[test]
fn general_file_generation_tracks_real_settings_commit_and_regrant() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| api_only(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let snapshot = || state.sessions.lock().unwrap()["session-0"].clone();
    let save = |change: serde_json::Value| {
        let old = snapshot().external_access;
        let mut body = change;
        body["mem_epoch"] = json!(epoch);
        body["previous"] = json!({"general_enabled":old.general_enabled,"feishu_profiles":[]});
        if body.get("general_attachments_enabled").is_some() {
            body["previous"]["general_attachments_enabled"] =
                json!(old.general_attachments_enabled);
        }
        let update: Update = serde_json::from_value(body).unwrap();
        let mut next = unchanged_settings(&old, update.general_enabled);
        apply_general_files(&update, &old, &mut next).unwrap();
        assert!(persist(&state, "session-0", epoch, &update.previous, &next).is_ok());
        snapshot()
    };
    let original = snapshot();
    let on = save(json!({"general_attachments_enabled":true}));
    assert!(!std::sync::Arc::ptr_eq(
        &original.file_generation,
        &on.file_generation
    ));
    let legacy = save(json!({"general_enabled":true}));
    assert!(legacy.external_access.general_attachments_enabled);
    assert!(std::sync::Arc::ptr_eq(
        &on.file_generation,
        &legacy.file_generation
    ));
    let off = save(json!({"general_attachments_enabled":false}));
    assert_eq!(off.external_access.general_enabled, Some(true));
    let regrant = save(json!({"general_attachments_enabled":true}));
    assert!(!std::sync::Arc::ptr_eq(
        &on.file_generation,
        &regrant.file_generation
    ));
    for disabled in [json!(null), json!(false)] {
        let on = save(json!({"general_attachments_enabled":true}));
        assert!(on.external_access.general_attachments_enabled);
        let off = save(json!({"general_enabled":disabled}));
        assert!(!off.external_access.general_attachments_enabled);
        let reopened = save(json!({"general_enabled":true}));
        assert!(!reopened.external_access.general_attachments_enabled);
    }
}
