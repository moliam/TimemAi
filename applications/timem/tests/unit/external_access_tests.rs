//! Host-side external access boundaries that the browser acceptance cannot
//! reach with a scripted Host: the startup recovery list cap and the managed
//! gateway capacity.
use super::*;

fn saved_feishu(profile: &str, app_id: &str) -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: None,
        feishu_profile: Some(profile.to_string()),
        feishu_app_id: Some(app_id.to_string()),
    }
}

fn api_only() -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: Some(true),
        ..Default::default()
    }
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
    // 4096 candidates exactly fill the plan. The first needs no listener.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu("team-a", "cli_app")
            }
        },
        4096,
    );
    prepare_recovery(&state);
    let body = claim_recovery(&state).unwrap();
    let items = claimed_items(&body);
    assert_eq!(items.len(), 4096, "4096 candidates are all offered");
    assert_eq!(body["limit"], MAX_GATEWAYS);
    assert_eq!(body["overflow"], serde_json::Value::Null);
    assert!(
        items
            .iter()
            .all(|item| item["feishu"] == true || item["general"] == true),
        "only restorable bindings are listed"
    );

    // One more candidate: the Host refuses to present a partial choice list
    // instead of silently dropping Agents the user cannot see.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu("team-a", "cli_app")
            }
        },
        4097,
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
        |index| saved_feishu("team-a", &format!("cli_app_{index}")),
        2,
    );
    prepare_recovery(&state);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state).unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_string();
    // A changed binding invalidates the pending entry: no listener starts for
    // a profile the user has since edited.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access = saved_feishu("team-b", "cli_other");
    let taken = take_recovery(&state, "session-1", epoch, &ticket);
    assert!(matches!(taken, Err(CONFLICT)), "{taken:?}");
    // A stale epoch or unknown ticket never starts anything either.
    assert!(matches!(
        take_recovery(&state, "session-0", epoch + 1, &ticket),
        Err(CONFLICT)
    ));
    let (profile, app_id) = take_recovery(&state, "session-0", epoch, &ticket).unwrap();
    assert_eq!((profile.as_str(), app_id.as_str()), ("team-a", "cli_app_0"));
    // The ticket is consumed: the same Agent cannot be started twice.
    assert!(matches!(
        take_recovery(&state, "session-0", epoch, &ticket),
        Err(CONFLICT)
    ));
}
