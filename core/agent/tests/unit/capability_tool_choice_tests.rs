//! `choice`: only an Interface that declared `choice_support` gets the tool;
//! a guessed call anywhere else fails closed. Core validates the shape,
//! mints the id and hands the question over without waiting for the pick.
use crate::choice::{execute_action, parse, MAX_OPTIONS};
use crate::host::{choice_topic_event, CORE_TOPIC_CHOICE};
use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, ActionRuntime, AgentCore, InterfacePreferences};
use serde_json::{json, Value};
use std::cell::RefCell;

fn setup(name: &str, choice_support: bool) -> (AgentCore, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "timem_choice_{name}_{}_{}",
        std::process::id(),
        crate::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let preferences = if choice_support {
        InterfacePreferences::markdown().with_choice_support(true)
    } else {
        InterfacePreferences::markdown()
    };
    let mut core = AgentCore::new_with_interface_preferences(
        "STATIC\n{{TOOL_CATALOG}}",
        crate::CoreProfile {
            model: "test".into(),
        },
        &dir,
        preferences,
    );
    let _ = core.begin_turn("base question", None);
    (core, dir)
}

fn action(input: Value) -> ParsedAction {
    ParsedAction {
        action: "choice".to_owned(),
        name: None,
        call_id: "call_choice".to_owned(),
        raw_input: input,
    }
}

fn text_of(execution: ActionExecution) -> String {
    match execution {
        ActionExecution::Completed(ActionOutcome { text, .. }) => text,
        other => panic!("unexpected execution: {other:?}"),
    }
}

/// Host stand-in: records every posted question and answers with the
/// scripted acceptance so the tool can tell `posted` from `host_unavailable`.
struct HostRuntime {
    accepted: bool,
    cancel: bool,
    topics: RefCell<Vec<(String, Value, String, Value)>>,
}

impl HostRuntime {
    fn new(accepted: bool) -> Self {
        Self {
            accepted,
            cancel: false,
            topics: RefCell::new(Vec::new()),
        }
    }
}

impl ActionRuntime for HostRuntime {
    fn should_cancel(&mut self) -> bool {
        self.cancel
    }
    fn post_choice(&mut self, event: &crate::host::CoreTopicEvent) -> bool {
        self.topics.borrow_mut().push((
            event.topic.name.clone(),
            event.payload.clone(),
            format!("{:?}", event.state),
            Value::String(event.session_id.clone()),
        ));
        self.accepted
    }
}

fn posted_event(runtime: &HostRuntime) -> Value {
    let topics = runtime.topics.borrow();
    assert_eq!(topics.len(), 1, "exactly one topic reaches the Host");
    let (topic, payload, state, session) = &topics[0];
    assert_eq!(topic, CORE_TOPIC_CHOICE);
    assert_eq!(state, "Running");
    assert_eq!(session, "default");
    payload.clone()
}

#[test]
fn tool_is_hidden_unless_the_interface_declared_choice_support() {
    let (core, dir) = setup("hidden", false);
    assert!(
        !core.capabilities.contains_tool("choice"),
        "default Interfaces never see the tool"
    );
    std::fs::remove_dir_all(dir).ok();
    let (core, dir) = setup("visible", true);
    assert!(core.capabilities.contains_tool("choice"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn choice_schema_follows_interface_across_registry_replacements() {
    for supported in [true, false] {
        let (mut core, dir) = setup(
            if supported {
                "registry-web"
            } else {
                "registry-other"
            },
            supported,
        );
        assert_eq!(
            core.rendered_static_prompt
                .contains("Ask the user to pick one of the options"),
            supported,
            "first inline prompt"
        );
        core.set_interaction_profile(&crate::InteractionProfile {
            api_protocol: "openai_compatible".into(),
            model: "test".into(),
            gateway: "test".into(),
            requested_mode: crate::ToolCallMode::Native,
            resolved_mode: crate::ToolCallMode::Native,
            active_prompt_protocol: "json".into(),
            parallel_supported: true,
            parallel_enabled: true,
            source: crate::CapabilityProbeSource::Explicit,
            reason: "test".into(),
            probe_latency_ms: None,
            observed_tool_calls: 2,
        });
        let check = |core: &AgentCore, phase| {
            let request = core.model_interaction_request("test");
            assert_eq!(
                request
                    .tools
                    .iter()
                    .filter(|tool| tool.name == "choice")
                    .count(),
                usize::from(supported),
                "{phase}"
            );
        };
        check(&core, "construction");
        core.set_capability_registry(crate::CapabilityRegistry::builtin());
        check(&core, "registry replacement");
        core.configure_mcp(
            crate::CapabilityRegistry::builtin(),
            crate::mcp::McpRuntime::default(),
            vec![],
            vec![],
        )
        .unwrap();
        check(&core, "empty MCP initialization");
        core.apply_mcp_update(
            crate::CapabilityRegistry::builtin(),
            crate::mcp::McpRuntime::default(),
            vec![],
            vec![],
        )
        .unwrap();
        check(&core, "MCP hot update");
        std::fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn guessed_call_on_a_surface_without_choice_support_fails_closed() {
    let (mut core, dir) = setup("closed", false);
    let mut runtime = HostRuntime::new(true);
    let text = text_of(execute_action(
        &mut core,
        &action(json!({ "question": "A or B?", "options": ["A", "B"] })),
        &mut runtime,
    ));
    assert!(text.contains("error: choice_unavailable"), "{text}");
    assert!(
        runtime.topics.borrow().is_empty(),
        "nothing reaches the Host when the tool is hidden"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn posted_question_carries_the_contract_payload_and_a_core_minted_id() {
    let (mut core, dir) = setup("posted", true);
    let mut runtime = HostRuntime::new(true);
    let text = text_of(execute_action(
        &mut core,
        &action(json!({
            "question": "Which database?",
            "options": ["PostgreSQL", "SQLite"],
            "timeout_secs": 120
        })),
        &mut runtime,
    ));
    assert!(text.contains("\"status\":\"posted\""), "{text}");
    assert!(text.contains("the pick arrives later as a user message"));
    let payload = posted_event(&runtime);
    let id = payload["choice_id"]
        .as_str()
        .expect("choice_id is a string");
    assert!(!id.is_empty(), "Core mints a non-empty id");
    assert!(text.contains(&format!("\"choice_id\":\"{id}\"")));
    assert_eq!(payload["question"], "Which database?");
    assert_eq!(payload["options"], json!(["PostgreSQL", "SQLite"]));
    assert_eq!(payload["timeout_secs"], 120);
    // The Interface decides where the card shows; Core forwards no placement.
    assert!(payload.get("placement").is_none(), "{payload}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn first_choice_id_does_not_repeat_across_host_restarts() {
    const CHILD: &str = "TIMEM_CHOICE_ID_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let (mut core, dir) = setup("restart", true);
        let mut runtime = HostRuntime::new(true);
        text_of(execute_action(
            &mut core,
            &action(json!({ "question": "A?", "options": ["a", "b"] })),
            &mut runtime,
        ));
        let payload = posted_event(&runtime);
        println!("choice-id:{}", payload["choice_id"].as_str().unwrap());
        std::fs::remove_dir_all(dir).unwrap();
        return;
    }
    let first_pick = || {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .find_map(|line| line.split_once("choice-id:").map(|(_, id)| id.to_owned()))
            .expect("child posted a choice")
    };
    assert_ne!(first_pick(), first_pick());
}

#[test]
fn two_posts_in_one_turn_receive_distinct_ids() {
    let (mut core, dir) = setup("ids", true);
    let mut runtime = HostRuntime::new(true);
    text_of(execute_action(
        &mut core,
        &action(json!({ "question": "One?", "options": ["a", "b"] })),
        &mut runtime,
    ));
    text_of(execute_action(
        &mut core,
        &action(json!({ "question": "Two?", "options": ["c", "d"] })),
        &mut runtime,
    ));
    let topics = runtime.topics.borrow();
    assert_eq!(topics.len(), 2);
    let first = topics[0].1["choice_id"].as_str().unwrap().to_owned();
    let second = topics[1].1["choice_id"].as_str().unwrap().to_owned();
    assert_ne!(first, second);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn no_host_is_reported_instead_of_pretending_the_question_was_posted() {
    let (mut core, dir) = setup("nohost", true);
    let mut runtime = HostRuntime::new(false);
    let text = text_of(execute_action(
        &mut core,
        &action(json!({ "question": "A or B?", "options": ["A", "B"] })),
        &mut runtime,
    ));
    assert!(text.contains("\"status\":\"host_unavailable\""), "{text}");
    assert!(!text.contains("\"status\":\"posted\""));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn defaults_are_open_ended() {
    let (mut core, dir) = setup("defaults", true);
    let mut runtime = HostRuntime::new(true);
    text_of(execute_action(
        &mut core,
        &action(json!({ "question": "A or B?", "options": ["A", "B"] })),
        &mut runtime,
    ));
    let payload = posted_event(&runtime);
    assert_eq!(payload["timeout_secs"], -1);
    assert!(payload.get("placement").is_none(), "{payload}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn duplicates_collapse_and_still_need_two_distinct_options() {
    let parsed = parse(&action(json!({
        "question": "Pick",
        "options": ["A", " A ", "B", "A"]
    })))
    .unwrap();
    assert_eq!(parsed.options, ["A", "B"]);
    let err = parse(&action(
        json!({ "question": "Pick", "options": ["A", "A"] }),
    ))
    .unwrap_err();
    assert_eq!(err, "choice_options_not_distinct");
    let err = parse(&action(
        json!({ "question": "Pick", "options": ["A", " ", ""] }),
    ))
    .unwrap_err();
    assert_eq!(err, "choice_option_empty");
}

#[test]
fn option_bounds_are_enforced_before_anything_reaches_the_host() {
    let one = parse(&action(json!({ "question": "Pick", "options": ["A"] }))).unwrap_err();
    assert_eq!(one, "choice_options_count_invalid");
    let mut many = Vec::new();
    for index in 0..=MAX_OPTIONS {
        many.push(format!("o{index}"));
    }
    let err = parse(&action(json!({ "question": "Pick", "options": many }))).unwrap_err();
    assert_eq!(err, "choice_options_count_invalid");
    let long = "x".repeat(257);
    let err = parse(&action(
        json!({ "question": "Pick", "options": ["A", long] }),
    ))
    .unwrap_err();
    assert_eq!(err, "choice_option_too_large");
    let fits = "x".repeat(256);
    assert!(parse(&action(
        json!({ "question": "Pick", "options": ["A", fits] })
    ))
    .is_ok());
    let err = parse(&action(json!({ "question": "Pick", "options": "A,B" }))).unwrap_err();
    assert_eq!(err, "choice_options_must_be_array");
    let err = parse(&action(json!({ "question": "Pick", "options": ["A", 7] }))).unwrap_err();
    assert_eq!(err, "choice_option_must_be_string");
    let err = parse(&action(json!({ "question": "Pick" }))).unwrap_err();
    assert_eq!(err, "choice_options_required");
}

#[test]
fn question_bounds_are_enforced() {
    let err = parse(&action(json!({ "question": "   ", "options": ["A", "B"] }))).unwrap_err();
    assert_eq!(err, "choice_question_required");
    let err = parse(&action(json!({ "question": 7, "options": ["A", "B"] }))).unwrap_err();
    assert_eq!(err, "choice_question_required");
    let long = "q".repeat(1025);
    let err = parse(&action(json!({ "question": long, "options": ["A", "B"] }))).unwrap_err();
    assert_eq!(err, "choice_question_too_large");
    let fits = "q".repeat(1024);
    assert!(parse(&action(json!({ "question": fits, "options": ["A", "B"] }))).is_ok());
}

#[test]
fn timeout_accepts_minus_one_or_one_day_and_rejects_everything_else() {
    for (value, expected) in [
        (json!(-1), -1),
        (json!(1), 1),
        (json!(86_400), 86_400),
        (json!(null), -1),
    ] {
        let parsed = parse(&action(
            json!({ "question": "Pick", "options": ["A", "B"], "timeout_secs": value }),
        ))
        .unwrap();
        assert_eq!(parsed.timeout_secs, expected, "{value}");
    }
    for value in [
        json!(0),
        json!(-2),
        json!(86_401),
        json!("60"),
        json!(1.5),
        json!(true),
    ] {
        let err = parse(&action(
            json!({ "question": "Pick", "options": ["A", "B"], "timeout_secs": value }),
        ))
        .unwrap_err();
        assert_eq!(err, "choice_timeout_invalid", "{value}");
    }
}

#[test]
fn a_cached_prompt_may_still_send_placement_and_it_is_dropped_not_refused() {
    // `placement` was a model-facing argument until the Interface took over the
    // routing. A prompt cached from before then still sends it; the call stays
    // valid and the value never reaches the Host.
    for stale in [json!("final"), json!("working"), json!("later"), json!(7)] {
        let parsed = parse(&action(
            json!({ "question": "Pick", "options": ["A", "B"], "placement": stale }),
        ))
        .unwrap();
        assert_eq!(parsed.question, "Pick");
    }
    let (mut core, dir) = setup("stale", true);
    let mut runtime = HostRuntime::new(true);
    text_of(execute_action(
        &mut core,
        &action(json!({ "question": "Pick", "options": ["A", "B"], "placement": "final" })),
        &mut runtime,
    ));
    assert!(posted_event(&runtime).get("placement").is_none());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn cancellation_never_posts() {
    let (mut core, dir) = setup("cancel", true);
    let mut runtime = HostRuntime::new(true);
    runtime.cancel = true;
    let execution = execute_action(
        &mut core,
        &action(json!({ "question": "A or B?", "options": ["A", "B"] })),
        &mut runtime,
    );
    match execution {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, crate::ActionStatus::Cancelled);
            assert!(outcome.text.contains("status: cancelled"));
        }
        other => panic!("unexpected execution: {other:?}"),
    }
    assert!(runtime.topics.borrow().is_empty());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn topic_builder_emits_a_non_blocking_running_event() {
    let event = choice_topic_event("s1", "c1", "Q?", &["a".into(), "b".into()], 5);
    assert_eq!(event.topic.name, CORE_TOPIC_CHOICE);
    assert_eq!(event.session_id, "s1");
    assert!(!event.expects_reply(), "the pick never answers this topic");
    assert!(!event.is_blocking_request());
    assert_eq!(event.payload["options"], json!(["a", "b"]));
    assert!(
        event.payload.get("placement").is_none(),
        "routing is not the model's"
    );
}
