use crate::model_requirements::{
    reasoning_adjust_available, reasoning_adjust_projection, reasoning_change,
};
use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionRuntime, AgentCore, ReasoningAdjustDirection};
use serde_json::{json, Value};

fn config(daily: &str, allowed: &[&str]) -> crate::ModelServiceConfig {
    let mut config = crate::ModelServiceConfig {
        interaction: Default::default(),
        model: "test-model".to_owned(),
        api_key: "dummy".to_owned(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        base_url: "http://127.0.0.1:9/v1".to_owned(),
        api_protocol: crate::ApiProtocol::OpenAiResponses,
        timeout_secs: 1,
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 10_000,
        response_protocol: crate::ResponseProtocolKind::Xml,
        openai_compatible: Default::default(),
        http_transport: Default::default(),
    };
    config.openai_compatible.requirements = crate::model_requirements::EndpointRequirements {
        version: 1,
        provider: None,
        allowed_reasoning: Some(allowed.iter().map(|s| s.to_string()).collect()),
        adaptive_reasoning: Some(true),
        ..Default::default()
    };
    config.openai_compatible.reasoning_effort = Some(daily.to_owned());
    crate::model_requirements::validate_config(&config).unwrap();
    config
}

fn setup(name: &str, daily: &str, allowed: &[&str]) -> (AgentCore, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "timem_reason_effort_{name}_{}_{}",
        std::process::id(),
        crate::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut core = AgentCore::new(
        "STATIC",
        crate::CoreProfile {
            model: "test".into(),
        },
        &dir,
    );
    let (available, levels) = reasoning_adjust_projection(&config(daily, allowed));
    core.configure_reasoning_adjust(available, levels);
    let _ = core.begin_turn("question", None);
    (core, dir)
}

fn reason_action(action: &str, reason: Option<&str>) -> ParsedAction {
    let mut raw = json!({"op": action});
    if let Some(reason) = reason {
        raw["reason"] = json!(reason);
    }
    ParsedAction {
        action: "reason_effort".to_owned(),
        name: None,
        call_id: "call_reason_effort".to_owned(),
        raw_input: raw,
    }
}

/// Stands in for a Host with a session store: an applied level is stored as
/// the endpoint's daily level, exactly as the real Host does, so the test's
/// config mirrors what the next request resolves against.
/// Stands in for a Host with a session store: an applied level is recorded as
/// the endpoint's daily level, exactly as the real Host does, so the test's
/// config mirrors what the next request resolves against.
#[derive(Default)]
struct StoringRuntime(Option<String>);
impl ActionRuntime for StoringRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }
    fn apply_reasoning_level(&mut self, level: &str) -> Result<(), String> {
        self.0 = Some(level.to_owned());
        Ok(())
    }
}

fn run(
    core: &mut AgentCore,
    cfg: &mut crate::ModelServiceConfig,
    action: &str,
    reason: Option<&str>,
) -> String {
    let mut runtime = StoringRuntime::default();
    let text = match super::execute_action(core, &reason_action(action, reason), &mut runtime) {
        ActionExecution::Completed(outcome) => outcome.text,
        ActionExecution::NeedsApproval(_) => panic!("unexpected approval"),
    };
    // Mirror the Host: the level the executor handed over becomes the
    // endpoint's daily level for the next request.
    if let Some(level) = runtime.0 {
        cfg.openai_compatible.reasoning_effort = Some(level);
    }
    text
}

fn wire_effort(config: &crate::ModelServiceConfig, core: &AgentCore) -> String {
    let request = core.model_interaction_request("prompt");
    let body = crate::prepare_model_interaction_http_request(config, &request)
        .model_request
        .body;
    body.pointer("/reasoning/effort")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn boost_and_decrease_move_the_wire_level_without_naming_it() {
    let mut cfg = config("medium", &["low", "medium", "high", "xhigh", "max"]);
    let (mut core, _dir) = setup("wire", "medium", &["low", "medium", "high", "xhigh", "max"]);
    assert!(core.capabilities.contains_tool("reason_effort"));
    assert_eq!(wire_effort(&cfg, &core), "medium");

    let boosted = run(
        &mut core,
        &mut cfg,
        "boost",
        Some("design has competing constraints"),
    );
    assert!(boosted.contains(r#""status":"applied""#), "{boosted}");
    assert!(!boosted.contains("high"), "level name leaked: {boosted}");
    assert!(!boosted.contains("xhigh"), "level name leaked: {boosted}");
    assert_eq!(wire_effort(&cfg, &core), "high");

    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "xhigh");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "max");
    let beyond = run(&mut core, &mut cfg, "boost", None);
    assert!(
        beyond.contains(r#""status":"cannot boost, already at high limit""#),
        "{beyond}"
    );
    assert!(!beyond.contains("max"), "level name leaked: {beyond}");
    assert_eq!(wire_effort(&cfg, &core), "max");
}

#[test]
fn decrease_walks_back_down_towards_the_daily_level() {
    let mut cfg = config("medium", &["low", "medium", "high", "xhigh", "max"]);
    let (mut core, _dir) = setup(
        "walk_down",
        "medium",
        &["low", "medium", "high", "xhigh", "max"],
    );
    run(&mut core, &mut cfg, "boost", None);
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "xhigh");
    run(&mut core, &mut cfg, "decrease", None);
    assert_eq!(wire_effort(&cfg, &core), "high");
    run(&mut core, &mut cfg, "decrease", None);
    assert_eq!(wire_effort(&cfg, &core), "medium");
}

#[test]
fn decrease_reaches_the_lowest_level_and_reports_at_limit() {
    let mut cfg = config("low", &["low", "medium", "high"]);
    let (mut core, _dir) = setup("floor", "low", &["low", "medium", "high"]);
    assert_eq!(wire_effort(&cfg, &core), "low");
    let floor = run(&mut core, &mut cfg, "decrease", Some("mechanical steps"));
    assert!(
        floor.contains(r#""status":"cannot decrease, already at low limit""#),
        "{floor}"
    );
    assert_eq!(wire_effort(&cfg, &core), "low");
    // A no-op at the floor does not move the counter, so the next boost is a
    // real step up rather than a silent undo of the no-op.
    assert_eq!(core.reasoning_adjust(), 0);
    let up = run(&mut core, &mut cfg, "boost", None);
    assert!(up.contains(r#""status":"applied""#), "{up}");
    assert_eq!(wire_effort(&cfg, &core), "medium");
}

#[test]
fn adjustments_are_capped_per_turn_but_the_offset_persists_across_turns() {
    let levels = ["low", "medium", "l3", "l4", "l5", "max"];
    let mut cfg = config("medium", &levels);
    let (mut core, _dir) = setup("cap", "medium", &levels);
    for expected in ["l3", "l4", "l5", "max"] {
        run(&mut core, &mut cfg, "boost", None);
        assert_eq!(wire_effort(&cfg, &core), expected);
    }
    // Every stored step re-bases the offset; only the per-turn budget counts.
    assert_eq!(core.reasoning_adjust(), 0);
    let exhausted = run(&mut core, &mut cfg, "decrease", None);
    assert!(
        exhausted.contains("reasoning_adjust_exhausted"),
        "{exhausted}"
    );
    assert_eq!(wire_effort(&cfg, &core), "max");

    // The stored level survives the turn boundary (user decision); only the
    // budget restarts, so the model can walk back down in the next turn.
    let _ = core.begin_turn("next question", None);
    assert_eq!(wire_effort(&cfg, &core), "max");
    for expected in ["l5", "l4", "l3", "medium"] {
        run(&mut core, &mut cfg, "decrease", None);
        assert_eq!(wire_effort(&cfg, &core), expected);
    }
    let _ = core.begin_turn("third", None);
    run(&mut core, &mut cfg, "decrease", None);
    assert_eq!(wire_effort(&cfg, &core), "low");
    // A no-op at the floor stores nothing and changes nothing.
    let floor = run(&mut core, &mut cfg, "decrease", None);
    assert!(
        floor.contains("cannot decrease, already at low limit"),
        "{floor}"
    );
    assert_eq!(wire_effort(&cfg, &core), "low");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "medium");
}

#[test]
fn invalid_input_fails_closed_without_changing_the_level() {
    let mut cfg = config("medium", &["low", "medium", "high"]);
    let (mut core, _dir) = setup("invalid", "medium", &["low", "medium", "high"]);
    let bad = run(&mut core, &mut cfg, "maximum", None);
    assert!(bad.contains("reason_effort_action_invalid"), "{bad}");
    let too_long = run(&mut core, &mut cfg, "boost", Some(&"r".repeat(201)));
    assert!(
        too_long.contains("reason_effort_reason_too_long"),
        "{too_long}"
    );
    assert_eq!(core.reasoning_adjust(), 0);
    assert_eq!(wire_effort(&cfg, &core), "medium");
    // Manifest-level validation also rejects undeclared keys and enums before
    // the executor runs.
    core.capabilities
        .validate_action_input("reason_effort", &json!({"op": "boost", "level": "max"}))
        .expect_err("undeclared key accepted");
    core.capabilities
        .validate_action_input("reason_effort", &json!({"op": "maximum"}))
        .expect_err("invalid enum accepted");
    core.capabilities
        .validate_action_input("reason_effort", &json!({"op": "decrease"}))
        .expect("valid decrease");
}

#[test]
fn tool_is_hidden_and_rejected_without_a_declared_ordered_subset() {
    // Legacy (version 0) endpoints and disabled reasoning have no ordering to
    // move within: the projection is false and the tool never reaches the model.
    let mut legacy = config("medium", &["low", "medium", "high"]);
    legacy.openai_compatible.requirements.version = 0;
    assert!(!reasoning_adjust_available(&legacy));
    assert_eq!(reasoning_adjust_projection(&legacy), (false, None));
    let mut disabled = config("medium", &["low", "medium", "high"]);
    disabled.openai_compatible.enable_thinking = Some(false);
    assert!(!reasoning_adjust_available(&disabled));
    // A single declared level leaves nothing to step to.
    assert_eq!(
        reasoning_adjust_projection(&config("high", &["high"])),
        (false, None)
    );
    assert_eq!(
        reasoning_adjust_projection(&config("medium", &["low", "medium", "high"])),
        (
            true,
            Some((
                vec!["low".to_owned(), "medium".to_owned(), "high".to_owned()],
                1
            ))
        )
    );
    assert_eq!(
        reasoning_adjust_projection(&config("low", &["none", "low", "high"])),
        (true, Some((vec!["low".to_owned(), "high".to_owned()], 0)))
    );

    let dir = std::env::temp_dir().join(format!(
        "timem_reason_effort_unavailable_{}_{}",
        std::process::id(),
        crate::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = config("medium", &["low", "medium", "high"]);
    let mut core = AgentCore::new(
        "STATIC",
        crate::CoreProfile {
            model: "test".into(),
        },
        &dir,
    );
    assert!(!core.capabilities.contains_tool("reason_effort"));
    let _ = core.begin_turn("question", None);
    let rejected = run(&mut core, &mut cfg, "boost", None);
    assert!(
        rejected.contains("reasoning_adjust_unavailable"),
        "{rejected}"
    );

    // The projection is anchored at the daily level, so the step index the tool
    // reports as at_limit matches what the wire will send.
    let (available, levels) =
        reasoning_adjust_projection(&config("medium", &["low", "medium", "high"]));
    assert!(available);
    // Switching the endpoint to one without levels hides the tool again and
    // drops the pending offset.
    core.configure_reasoning_adjust(true, levels.clone());
    assert!(core.capabilities.contains_tool("reason_effort"));
    // A step the Host has not stored yet is a pending offset; hiding the
    // tool drops it instead of carrying it into a different ordering.
    core.adjust_reasoning(ReasoningAdjustDirection::Boost)
        .expect("boost applies");
    assert_eq!(core.reasoning_adjust(), 1);
    core.configure_reasoning_adjust(false, None);
    assert!(!core.capabilities.contains_tool("reason_effort"));
    assert_eq!(core.reasoning_adjust(), 0);
}

#[test]
fn critical_requests_never_drop_below_h1_and_changes_are_projected_once() {
    let mut cfg = config("medium", &["low", "medium", "high", "xhigh", "max"]);
    let (mut core, _dir) = setup(
        "critical",
        "medium",
        &["low", "medium", "high", "xhigh", "max"],
    );
    // A decrease before a threshold compaction does not pull the critical
    // request below H1.
    run(&mut core, &mut cfg, "decrease", None);
    let mut request = core.model_interaction_request("prompt");
    request.critical_reasoning = true;
    let body = crate::prepare_model_interaction_http_request(&cfg, &request)
        .model_request
        .body;
    assert_eq!(
        body.pointer("/reasoning/effort").and_then(Value::as_str),
        Some("xhigh")
    );
    // Projection compares consecutive requests, so a stable level is reported
    // once and the return to the daily level is also visible.
    let daily = config("medium", &["low", "medium", "high", "xhigh", "max"]);
    assert_eq!(
        reasoning_change(&daily, None, false, 0).map(|c| (c.from, c.to)),
        None
    );
    assert_eq!(
        reasoning_change(&daily, None, false, 1).map(|c| (c.from, c.to)),
        Some(("medium".to_owned(), "high".to_owned()))
    );
    assert_eq!(
        reasoning_change(&daily, Some("high"), false, 1).map(|c| (c.from, c.to)),
        None
    );
    // After a stored step the daily level is the stored one, so a decrease
    // is one step below it.
    let stored = config("high", &["low", "medium", "high", "xhigh", "max"]);
    assert_eq!(
        reasoning_change(&stored, Some("high"), false, -1).map(|c| (c.from, c.to)),
        Some(("high".to_owned(), "medium".to_owned()))
    );
    assert_eq!(
        reasoning_change(&daily, Some("low"), false, 0).map(|c| (c.from, c.to)),
        Some(("low".to_owned(), "medium".to_owned()))
    );
    let mut v0 = cfg.clone();
    v0.openai_compatible.requirements.version = 0;
    assert_eq!(reasoning_change(&v0, None, true, 3), None);
}

#[test]
fn cancelled_runtime_leaves_the_offset_untouched() {
    let (_core, _dir) = setup("cancel", "medium", &["low", "medium", "high"]);
    let mut core = _core;
    struct Cancelling;
    impl ActionRuntime for Cancelling {
        fn should_cancel(&mut self) -> bool {
            true
        }
    }
    let before = core.reasoning_adjust();
    match super::execute_action(&mut core, &reason_action("boost", None), &mut Cancelling) {
        ActionExecution::Completed(outcome) => {
            assert!(outcome.text.contains("cancelled"), "{}", outcome.text);
            assert!(!outcome.text.contains("applied"));
        }
        ActionExecution::NeedsApproval(_) => panic!("unexpected approval"),
    }
    assert_eq!(core.reasoning_adjust(), before);
}

#[test]
fn direction_enum_is_exhaustive_for_the_tool() {
    let (mut core, _dir) = setup("enum", "medium", &["low", "medium", "high"]);
    core.adjust_reasoning(ReasoningAdjustDirection::Boost)
        .expect("boost applies");
    assert_eq!(core.reasoning_adjust(), 1);
}

#[test]
fn endpoint_change_rebases_the_offset_but_same_projection_keeps_it() {
    let mut cfg = config("medium", &["low", "medium", "high"]);
    let (mut core, _dir) = setup("rebase", "medium", &["low", "medium", "high"]);
    // A step the Host has not stored yet is a pending offset.
    core.adjust_reasoning(ReasoningAdjustDirection::Boost)
        .expect("boost applies");
    assert_eq!(core.reasoning_adjust(), 1);
    assert_eq!(wire_effort(&cfg, &core), "high");
    // Re-projecting the same endpoint at the next turn keeps the step.
    let (available, levels) = reasoning_adjust_projection(&cfg);
    core.configure_reasoning_adjust(available, levels);
    assert_eq!(core.reasoning_adjust(), 1);
    // A different daily anchor (user lowered the endpoint to low) re-bases.
    let other = config("low", &["low", "medium", "high"]);
    let (available, levels) = reasoning_adjust_projection(&other);
    core.configure_reasoning_adjust(available, levels);
    assert_eq!(core.reasoning_adjust(), 0);
    assert_eq!(wire_effort(&other, &core), "low");
}

#[test]
fn only_user_enabled_levels_are_steppable_even_without_a_level_named_low() {
    // The user enabled medium/high/max only. "low" is not a level this model
    // may reach, so decrease stops at medium and reports the low limit of the
    // enabled range; nothing in the runtime assumes a level named "low".
    let mut cfg = config("medium", &["medium", "high", "max"]);
    let (mut core, _dir) = setup("subset_no_low", "medium", &["medium", "high", "max"]);
    assert_eq!(wire_effort(&cfg, &core), "medium");
    let floor = run(&mut core, &mut cfg, "decrease", None);
    assert!(
        floor.contains("cannot decrease, already at low limit"),
        "{floor}"
    );
    assert_eq!(wire_effort(&cfg, &core), "medium");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "high");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "max");
    let top = run(&mut core, &mut cfg, "boost", None);
    assert!(top.contains("cannot boost, already at high limit"), "{top}");
    assert_eq!(wire_effort(&cfg, &core), "max");
    // The anchor is the user's daily level inside the enabled subset.
    let (ok, levels) = reasoning_adjust_projection(&config("medium", &["medium", "high", "max"]));
    assert_eq!(
        levels,
        Some((
            vec!["medium".to_owned(), "high".to_owned(), "max".to_owned()],
            0
        ))
    );
    assert!(ok);
}

#[test]
fn steps_skip_levels_the_user_did_not_enable() {
    // The endpoint declares low/medium/high/xhigh/max but the user enabled
    // low/high/max only: one step down from high lands on low, skipping the
    // disabled middle; the anchor is the user's daily level inside that list.
    let mut cfg = config("high", &["low", "high", "max"]);
    let (mut core, _dir) = setup("sparse", "high", &["low", "high", "max"]);
    run(&mut core, &mut cfg, "decrease", None);
    assert_eq!(wire_effort(&cfg, &core), "low");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "high");
    run(&mut core, &mut cfg, "boost", None);
    assert_eq!(wire_effort(&cfg, &core), "max");
    let (ok, levels) = reasoning_adjust_projection(&config("high", &["low", "high", "max"]));
    assert!(ok);
    assert_eq!(
        levels,
        Some((
            vec!["low".to_owned(), "high".to_owned(), "max".to_owned()],
            1
        ))
    );
}

#[test]
fn catalog_model_steps_only_inside_the_user_allowed_subset() {
    // A catalog model contributes its full effort list, but the user's
    // allowed_reasoning subset is what the tool may move within.
    let Some(model) = crate::model_catalog::models().into_iter().find(|m| {
        m.efforts
            .iter()
            .filter(|e| !matches!(e.as_str(), "none" | "disabled"))
            .count()
            >= 3
    }) else {
        return;
    };
    let enabled: Vec<String> = model
        .efforts
        .iter()
        .filter(|e| !matches!(e.as_str(), "none" | "disabled"))
        .step_by(2)
        .cloned()
        .collect();
    if enabled.len() < 2 {
        return;
    }
    let mut cfg = config(&enabled[0], &[enabled[0].as_str()]);
    cfg.model = model.model.clone();
    cfg.openai_compatible.catalog_id = Some(model.id.clone());
    cfg.openai_compatible.requirements.provider = Some(model.provider.clone());
    cfg.openai_compatible.requirements.allowed_reasoning = Some(enabled.clone());
    cfg.max_llm_output_tokens = 8000;
    crate::model_requirements::validate_config(&cfg).unwrap();
    let (ok, levels) = reasoning_adjust_projection(&cfg);
    assert!(ok, "catalog model must expose the tool");
    let (levels, anchor) = levels.unwrap();
    assert_eq!(levels, enabled, "projection must equal the enabled subset");
    assert_eq!(levels[anchor], enabled[0]);
    let request = crate::ModelInteractionRequest::inline("p");
    let plain = crate::prepare_model_interaction_http_request(&cfg, &request)
        .model_request
        .body;
    let path = if cfg.api_protocol == crate::ApiProtocol::OpenAiResponses {
        "/reasoning/effort"
    } else {
        "/reasoning_effort"
    };
    assert_eq!(
        plain.pointer(path).and_then(Value::as_str),
        Some(enabled[0].as_str())
    );
    let mut boosted = request;
    boosted.reasoning_adjust = 1;
    let body = crate::prepare_model_interaction_http_request(&cfg, &boosted)
        .model_request
        .body;
    assert_eq!(
        body.pointer(path).and_then(Value::as_str),
        Some(enabled[1].as_str())
    );
}

#[test]
fn switch_off_hides_the_tool_and_rejects_model_steps() {
    // The Host projects availability per turn from the user's switch; with the
    // switch off the tool is absent from the schema and a guessed call is
    // rejected before anything changes.
    let mut cfg = config("medium", &["low", "medium", "high"]);
    let (mut core, _dir) = setup("switch_off", "medium", &["low", "medium", "high"]);
    let (available, levels) = reasoning_adjust_projection(&cfg);
    assert!(available);
    core.configure_reasoning_adjust(false, levels);
    assert!(!core.capabilities.contains_tool("reason_effort"));
    let _ = core.begin_turn("question", None);
    let rejected = run(&mut core, &mut cfg, "boost", None);
    assert!(
        rejected.contains("reasoning_adjust_unavailable"),
        "{rejected}"
    );
    assert_eq!(core.reasoning_adjust(), 0);
    assert_eq!(wire_effort(&cfg, &core), "medium");
    // Turning the switch on exposes the tool again without touching the level.
    let (available, levels) = reasoning_adjust_projection(&cfg);
    core.configure_reasoning_adjust(true, levels);
    assert!(available);
    assert!(core.capabilities.contains_tool("reason_effort"));
    assert_eq!(wire_effort(&cfg, &core), "medium");
}

#[test]
fn applied_step_is_stored_through_the_host_and_rebased() {
    // A real step names the new level to the Host, which stores it as the
    // session selection; Core then re-bases so the next request sends that
    // level directly and the following step counts from it.
    let mut cfg = config("medium", &["low", "medium", "high", "max"]);
    let (mut core, _dir) = setup("store", "medium", &["low", "medium", "high", "max"]);
    struct Recording(Vec<String>);
    impl ActionRuntime for Recording {
        fn should_cancel(&mut self) -> bool {
            false
        }
        fn apply_reasoning_level(&mut self, level: &str) -> Result<(), String> {
            self.0.push(level.to_owned());
            Ok(())
        }
    }
    let mut runtime = Recording(Vec::new());
    match super::execute_action(&mut core, &reason_action("boost", None), &mut runtime) {
        ActionExecution::Completed(outcome) => {
            assert!(
                outcome.text.contains(r#""status":"applied""#),
                "{}",
                outcome.text
            );
            assert!(
                !outcome.text.contains("high"),
                "level leaked: {}",
                outcome.text
            );
        }
        ActionExecution::NeedsApproval(_) => panic!("unexpected approval"),
    }
    assert_eq!(runtime.0, vec!["high".to_owned()]);
    assert_eq!(core.reasoning_adjust(), 0, "stored level is the new base");
    // Mirror the Host: the stored level is what the next request resolves
    // against, and it is the daily anchor, so one more step reaches max.
    cfg.openai_compatible.reasoning_effort = runtime.0.first().cloned();
    core.adjust_reasoning(ReasoningAdjustDirection::Boost)
        .expect("second step");
    assert_eq!(wire_effort(&cfg, &core), "max");
}

#[test]
fn host_storage_failure_is_reported_not_swallowed() {
    let (_core, _dir) = setup("store_fail", "medium", &["low", "medium", "high"]);
    let mut core = _core;
    struct Failing;
    impl ActionRuntime for Failing {
        fn should_cancel(&mut self) -> bool {
            false
        }
    }
    let before = core.reasoning_adjust();
    let outcome =
        match super::execute_action(&mut core, &reason_action("boost", None), &mut Failing) {
            ActionExecution::Completed(outcome) => outcome.text,
            ActionExecution::NeedsApproval(_) => panic!("unexpected approval"),
        };
    assert!(
        outcome.contains("reasoning_level_host_unavailable"),
        "{outcome}"
    );
    assert!(!outcome.contains("applied"), "{outcome}");
    // The step is not kept as a pending offset the Host never learned about.
    assert_eq!(core.reasoning_adjust(), before);
}
