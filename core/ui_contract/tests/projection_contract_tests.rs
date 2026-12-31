use serde_json::json;
use timem_ui_contract::projections::{
    session_worker_default_display_name, ActiveTurnProjection, CoreGlobalWorkerStatus,
    CoreSessionWorkerIdentity, CoreSessionWorkerLifecycleState, CoreSessionWorkerStatus,
    CoreSessionWorkerWorkspace, FinishedTurnProjection, TurnActivity, TurnInputAdmission,
    TurnProjection, TurnProjectionOutcome, TurnReasoning, TurnToken,
};

fn token() -> TurnToken {
    TurnToken {
        session_id: "session-a".to_string(),
        turn_id: "turn-7".to_string(),
        epoch: 7,
    }
}

#[test]
fn active_turn_projection_keeps_the_existing_wire_shape() {
    let projection = TurnProjection::Active(ActiveTurnProjection {
        reasoning: None,
        token: token(),
        stop_requested: false,
        input_admission: TurnInputAdmission::Open,
        activity: TurnActivity::WaitingModel {
            round: 2,
            rate_limited: false,
        },
    });

    assert_eq!(
        serde_json::to_value(projection).unwrap(),
        json!({
            "state": "active",
            "token": {"session_id": "session-a", "turn_id": "turn-7", "epoch": 7},
            "stop_requested": false,
            "input_admission": "open",
            "activity": {"kind": "waiting_model", "round": 2}
        })
    );
}

#[test]
fn turn_reasoning_model_adjustment_is_additive_and_omits_false() {
    let legacy = json!({"endpoint_id": "ep", "effort": "high", "selection_revision": 7});
    let mut reasoning: TurnReasoning = serde_json::from_value(legacy.clone()).unwrap();
    assert!(!reasoning.model_adjusted);
    assert_eq!(serde_json::to_value(&reasoning).unwrap(), legacy);

    reasoning.model_adjusted = true;
    let mut adjusted = legacy;
    adjusted["model_adjusted"] = json!(true);
    assert_eq!(serde_json::to_value(&reasoning).unwrap(), adjusted);
    assert_eq!(
        serde_json::from_value::<TurnReasoning>(adjusted).unwrap(),
        reasoning
    );
}

#[test]
fn waiting_model_rate_limit_is_additive_and_round_trips() {
    let normal = json!({"kind": "waiting_model", "round": 2});
    let limited = json!({"kind": "waiting_model", "round": 2, "rate_limited": true});
    for (encoded, expected) in [(normal, false), (limited, true)] {
        let activity: TurnActivity = serde_json::from_value(encoded.clone()).unwrap();
        assert_eq!(
            activity,
            TurnActivity::WaitingModel {
                round: 2,
                rate_limited: expected
            }
        );
        assert_eq!(serde_json::to_value(activity).unwrap(), encoded);
    }
}

#[test]
fn terminal_outcomes_round_trip_without_collapsing_their_semantics() {
    let outcomes = [
        TurnProjectionOutcome::Completed,
        TurnProjectionOutcome::Cancelled,
        TurnProjectionOutcome::Failed {
            code: "model_error".to_string(),
        },
        TurnProjectionOutcome::Interrupted {
            code: "round_limit".to_string(),
        },
    ];

    for outcome in outcomes {
        let projection = TurnProjection::Finished(FinishedTurnProjection {
            token: token(),
            outcome,
        });
        let encoded = serde_json::to_string(&projection).unwrap();
        let decoded: TurnProjection = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, projection);
    }
}

#[test]
fn worker_identity_defaults_and_rename_rules_remain_ui_neutral() {
    let mut identity = CoreSessionWorkerIdentity::new_scoped(
        "session-a",
        "context-2",
        "worker-3",
        3,
        Some("  ".to_string()),
        Some("worker-1".to_string()),
    );

    assert_eq!(identity.display_name, "ID3");
    assert_eq!(session_worker_default_display_name(4, None), "ID4");
    identity.rename("  Researcher  ");
    assert_eq!(identity.display_name, "Researcher");
    identity.rename("   ");
    assert_eq!(identity.display_name, "Researcher");
}

#[test]
fn worker_workspace_and_aggregate_status_keep_existing_defaults() {
    let workspace =
        CoreSessionWorkerWorkspace::new("/tmp/data", "/tmp/audit.json", "test-runtime", "local");
    assert_eq!(workspace.current_dir, None);
    assert!(workspace.env.is_empty());
    assert!(workspace.workspace_dirs.is_empty());

    assert_eq!(
        CoreGlobalWorkerStatus::new(2),
        CoreGlobalWorkerStatus::with_session_working_worker_count(2, 2)
    );
    assert_eq!(
        CoreGlobalWorkerStatus::with_session_working_worker_count(5, 2)
            .session_working_worker_count,
        2
    );
}

#[test]
fn worker_lifecycle_status_keeps_identity_and_explicit_state() {
    let identity = CoreSessionWorkerIdentity::new("session-a", 0, None, None);
    let status = CoreSessionWorkerStatus {
        identity: identity.clone(),
        state: CoreSessionWorkerLifecycleState::Stopping,
    };
    assert_eq!(status.identity, identity);
    assert_eq!(status.state, CoreSessionWorkerLifecycleState::Stopping);
}
