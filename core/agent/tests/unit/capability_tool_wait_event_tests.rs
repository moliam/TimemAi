use crate::response_protocol::ParsedAction;
use crate::{
    ActionExecution, ActionOutcome, ActionRuntime, ActionStatus, AgentCore, WaitEventContext,
    WaitEventRequest, WaitEventResult,
};
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;

fn setup(name: &str) -> (AgentCore, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "timem_wait_event_{name}_{}_{}",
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
    core.set_wait_event_available(true);
    let _ = core.begin_turn("question", None);
    (core, dir)
}

fn wait_action(input: serde_json::Value) -> ParsedAction {
    ParsedAction {
        action: "wait_event".into(),
        name: None,
        call_id: "call_wait_event".into(),
        raw_input: input,
    }
}

/// Runtime whose `wait_for_wake` returns a scripted result and records the
/// request it received; nothing in the tool may wait for real here.
struct ScriptedRuntime {
    result: WaitEventResult,
    seen: Mutex<Vec<(Duration, String)>>,
}

impl ActionRuntime for ScriptedRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }
    fn wait_for_wake(
        &mut self,
        request: WaitEventRequest,
        _pending_job: &dyn Fn() -> bool,
        _effective_context: &dyn Fn(WaitEventContext<'_>) -> bool,
    ) -> WaitEventResult {
        self.seen
            .lock()
            .unwrap()
            .push((request.timeout, request.expect_event));
        self.result
    }
}

fn runtime(result: WaitEventResult) -> ScriptedRuntime {
    ScriptedRuntime {
        result,
        seen: Mutex::new(Vec::new()),
    }
}

fn seen(rt: &ScriptedRuntime) -> Vec<(Duration, String)> {
    rt.seen.lock().unwrap().clone()
}

/// Every valid input the tests use, with the awaited event stated.
fn wait_input(timeout_secs: u64) -> serde_json::Value {
    json!({"timeout_secs": timeout_secs, "expect_event": "Waiting for the build to finish"})
}

fn run_with(
    core: &mut AgentCore,
    input: serde_json::Value,
    rt: &mut dyn ActionRuntime,
) -> ActionOutcome {
    match core.execute_action(wait_action(input), rt) {
        ActionExecution::Completed(outcome) => outcome,
        ActionExecution::NeedsApproval(_) => panic!("wait_event never needs approval"),
    }
}

#[test]
fn wait_event_forwards_timeout_and_formats_only_the_generic_receipt() {
    let (mut core, dir) = setup("receipt");
    for (result, expected_status, status, text) in [
        (
            WaitEventResult::EventReceived,
            ActionStatus::Completed,
            "completed",
            "event received",
        ),
        (
            WaitEventResult::Timeout,
            ActionStatus::Timeout,
            "timeout",
            "timeout",
        ),
        (
            WaitEventResult::Cancelled,
            ActionStatus::Cancelled,
            "cancelled",
            "cancelled",
        ),
    ] {
        let mut rt = runtime(result);
        let input = wait_input(12);
        let outcome = run_with(&mut core, input.clone(), &mut rt);
        assert_eq!(
            seen(&rt),
            [(
                Duration::from_secs(12),
                "Waiting for the build to finish".into()
            )]
        );
        assert_eq!(outcome.status, expected_status);
        assert!(outcome.elapsed_ms.is_some(), "internal timing is preserved");
        let rendered: serde_json::Value =
            serde_json::from_str(&core.format_action_outcome(&wait_action(input), &outcome))
                .unwrap();
        assert_eq!(
            rendered["action_result"]["tool_output"],
            json!({"content": text})
        );
        assert_eq!(
            rendered["action_result"]["runtime_metadata"],
            json!({"status":status})
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wait_event_reports_a_concurrent_wait_as_invalid_state() {
    let (mut core, dir) = setup("concurrent");
    let mut rt = runtime(WaitEventResult::Concurrent);
    let outcome = run_with(&mut core, wait_input(1), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert!(outcome.text.contains("invalid_state"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// B: validation is split the way the architecture says it is. The Core
/// schema at the public entry owns `required` and `additionalProperties`
/// (`invalid_input`); the tool owns value ranges. In every failure the
/// runtime is never asked to wait.
#[test]
fn wait_event_validates_timeout_before_waiting() {
    let (mut core, dir) = setup("validates");
    let cases: Vec<(serde_json::Value, &str)> = vec![
        // Tool-owned: value range (the schema carries min/max as docs; the
        // entry does not enforce them, so the tool must).
        (
            json!({"timeout_secs": 0, "expect_event": "Waiting for the build"}),
            "timeout_secs must be between 1 and 1800",
        ),
        (
            json!({"timeout_secs": 1801, "expect_event": "Waiting for the build"}),
            "timeout_secs must be between 1 and 1800",
        ),
        // Schema-owned: a required argument the model omitted or an
        // undefined parameter is refused by the Core entry with
        // `invalid_input`, before any tool code runs. `reason` was withdrawn
        // from the schema, so it is now just an undefined parameter: there
        // is no fallback for it.
        (json!({}), "input.timeout_secs_required"),
        (json!({"timeout_secs": 10}), "input.expect_event_required"),
        (
            json!({"timeout_secs": 10, "expect_event": "ok", "reason": "x"}),
            "invalid_input",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": "ok", "poll": true}),
            "invalid_input",
        ),
        // Presence only: a non-string still counts as present for the entry,
        // so the tool refuses it (fail closed) before any wait.
        (
            json!({"timeout_secs": 10, "expect_event": 7}),
            "expect_event is required",
        ),
    ];
    for (input, needle) in cases {
        let mut rt = runtime(WaitEventResult::Timeout);
        let outcome = run_with(&mut core, input, &mut rt);
        assert!(
            matches!(outcome.status, crate::ActionStatus::Failed),
            "{needle}: {}",
            outcome.text
        );
        assert!(
            outcome.text.contains(needle),
            "{} not in {}",
            needle,
            outcome.text
        );
        assert!(
            seen(&rt).is_empty(),
            "runtime must not be called for {needle}"
        );
    }
    // Exactly 1800 secs is accepted.
    let mut rt = runtime(WaitEventResult::Timeout);
    let outcome = run_with(&mut core, wait_input(1800), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Timeout);
    assert_eq!(seen(&rt)[0].0, Duration::from_secs(1800));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The awaited-event sentence is validated by the tool itself, so the rule
/// holds with or without the Core schema in front of it: trimmed, a single
/// line of 1..=120 Unicode characters, no control characters. The runtime
/// is never asked to wait for a refused one, and the sentence reaches the
/// runtime exactly as the model wrote it once trimmed.
#[test]
fn wait_event_requires_a_short_single_line_awaited_event() {
    let (mut core, dir) = setup("expect_event");
    let long = "等".repeat(121);
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({"timeout_secs": 10}), "input.expect_event_required"),
        (
            json!({"timeout_secs": 10, "expect_event": 7}),
            "expect_event is required",
        ),
        // Empty and whitespace-only strings count as missing for the Core
        // entry (`input.expect_event_required`), so they are refused before
        // the tool runs; the tool's own blank check is defence in depth for
        // a caller without the entry and is covered by the registry-callback
        // test (`..._without_a_schema`).
        (
            json!({"timeout_secs": 10, "expect_event": ""}),
            "input.expect_event_required",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": "   \t "}),
            "input.expect_event_required",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": serde_json::Value::Null}),
            "input.expect_event_required",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": long}),
            "at most 120 characters",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": "Waiting for the mail\nand the build"}),
            "single line",
        ),
        (
            json!({"timeout_secs": 10, "expect_event": "Waiting\u{0007} for the mail"}),
            "single line",
        ),
    ];
    for (input, needle) in cases {
        let mut rt = runtime(WaitEventResult::Timeout);
        let outcome = run_with(&mut core, input, &mut rt);
        assert!(
            matches!(outcome.status, crate::ActionStatus::Failed),
            "{needle}: {}",
            outcome.text
        );
        assert!(
            outcome.text.contains(needle),
            "{needle} not in {}",
            outcome.text
        );
        assert!(
            seen(&rt).is_empty(),
            "runtime must not be called for {needle}"
        );
    }
    // Boundaries and trimming: one and exactly 120 characters are accepted
    // (counted in characters, not bytes), and surrounding whitespace is cut.
    let boundary = "等".repeat(120);
    for (raw, forwarded) in [
        ("等".to_owned(), "等".to_owned()),
        (boundary.clone(), boundary),
        (
            "  Waiting for the reviewer's reply by mail\t".to_owned(),
            "Waiting for the reviewer's reply by mail".to_owned(),
        ),
    ] {
        let mut rt = runtime(WaitEventResult::Timeout);
        let outcome = run_with(
            &mut core,
            json!({"timeout_secs": 5, "expect_event": raw}),
            &mut rt,
        );
        assert_eq!(outcome.status, ActionStatus::Timeout);
        assert_eq!(seen(&rt)[0].1, forwarded);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// B2: the registry callback is the same tool code without the Core schema
/// in front of it; a missing or out-of-range `timeout_secs` is still
/// refused there, so the tool's own contract does not depend on the schema.
#[test]
fn wait_event_registry_callback_refuses_bad_fields_without_a_schema() {
    let (mut core, dir) = setup("registry_validation");
    let direct = |core: &mut AgentCore, input: serde_json::Value, rt: &mut dyn ActionRuntime| {
        let executed =
            crate::tool_registry::execute_builtin_tool(core, "wait_event", &wait_action(input), rt)
                .expect("wait_event callback does not panic")
                .expect("wait_event is a builtin");
        match executed {
            ActionExecution::Completed(outcome) => outcome,
            ActionExecution::NeedsApproval(_) => panic!("wait_event never needs approval"),
        }
    };
    let mut rt = runtime(WaitEventResult::Timeout);
    let outcome = direct(&mut core, json!({}), &mut rt);
    assert!(
        outcome.text.contains("Provide timeout_secs"),
        "{}",
        outcome.text
    );
    let outcome = direct(&mut core, json!({"timeout_secs": 0}), &mut rt);
    assert!(
        outcome.text.contains("between 1 and 1800"),
        "{}",
        outcome.text
    );
    let outcome = direct(&mut core, json!({"timeout_secs": 10}), &mut rt);
    assert!(
        outcome.text.contains("expect_event is required"),
        "{}",
        outcome.text
    );
    let outcome = direct(
        &mut core,
        json!({"timeout_secs": 10, "expect_event": " "}),
        &mut rt,
    );
    assert!(
        outcome.text.contains("must not be blank"),
        "{}",
        outcome.text
    );
    assert!(
        seen(&rt).is_empty(),
        "runtime never waits for a refused call"
    );
    // And the same callback accepts the boundary value.
    let outcome = direct(&mut core, wait_input(1800), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Timeout);
    assert_eq!(seen(&rt)[0].0, Duration::from_secs(1800));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wait_event_is_a_registered_builtin_with_a_closed_schema() {
    let (core, dir) = setup("registered");
    assert!(core.capability_contains_tool("wait_event"));
    // The manifest is YAML; `input_schema` is a JSON string inside it. Parse
    // that string rather than the whole document.
    let yaml = include_str!("../../../../resources/capabilities/tools/wait_event.yaml");
    let schema_start =
        yaml.find("input_schema: |").expect("input_schema present") + "input_schema: |".len();
    let schema_end = yaml[schema_start..]
        .find(
            "
example_json:",
        )
        .map(|o| schema_start + o)
        .unwrap_or(yaml.len());
    let schema_text = yaml[schema_start..schema_end]
        .lines()
        .map(|l| l.strip_prefix("  ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    let schema: serde_json::Value =
        serde_json::from_str(&schema_text).expect("input_schema is valid JSON");
    assert!(yaml.starts_with("kind: tool\nid: wait_event\n"));
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["timeout_secs"]["minimum"], 1);
    assert_eq!(schema["properties"]["timeout_secs"]["maximum"], 1800);
    // The schema is closed around `timeout_secs` and `expect_event`: both
    // required, `reason` is neither a property nor required, and a call
    // that still sends it is rejected as an undefined parameter (case B).
    // The sentence bound the tool enforces (1..=120 characters once
    // trimmed, single line) is documented in the schema with the same
    // numbers; the schema documents, the tool owns the value rule.
    assert_eq!(schema["properties"].as_object().map(|p| p.len()), Some(2));
    assert!(schema["properties"].get("reason").is_none());
    assert_eq!(schema["properties"]["expect_event"]["type"], "string");
    assert_eq!(schema["properties"]["expect_event"]["minLength"], 1);
    assert_eq!(
        schema["properties"]["expect_event"]["maxLength"],
        crate::WAIT_EVENT_EXPECT_MAX_CHARS as u64
    );
    assert_eq!(schema["required"], json!(["timeout_secs", "expect_event"]));
    let example = yaml
        .split("example_json: |")
        .nth(1)
        .expect("example_json present");
    let example_input: serde_json::Value =
        serde_json::from_str(example.trim()).expect("example_json is valid JSON");
    let args = example_input["wait_event"].as_object().unwrap();
    assert_eq!(args["timeout_secs"], 600);
    assert!(args
        .keys()
        .all(|key| schema["properties"].get(key).is_some()));
    crate::validated_expect_event(args["expect_event"].as_str())
        .expect("the documented example must be an accepted user-facing wait");
    // The closed schema above excludes a `reason` argument, not English prose.
    for description in [
        yaml.split("input_schema:").next().unwrap(),
        schema["properties"]["expect_event"]["description"]
            .as_str()
            .unwrap(),
    ] {
        assert!(description.contains("user's language") && description.contains("nontechnical"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wait_event_guessed_call_and_missing_runtime_both_fail_closed() {
    let (mut core, dir) = setup("unavailable");
    let mut rt = runtime(WaitEventResult::Unavailable);
    let input = wait_input(1);
    core.set_wait_event_available(false);
    let outcome = run_with(&mut core, input.clone(), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert!(seen(&rt).is_empty());
    core.set_wait_event_available(true);
    let mut never_cancel = || false;
    let mut rt = crate::CancelOnlyActionRuntime::new(&mut never_cancel);
    let outcome = run_with(&mut core, input, &mut rt);
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert!(outcome.text.contains("capability_unavailable"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_event_reserved_name_rejects_alias_and_overlay_replacement() {
    use crate::capability::CapabilityRegistry;
    const WAIT: &str = include_str!("../../../../resources/capabilities/tools/wait_event.yaml");
    let alias = WAIT.replacen("id: wait_event", "id: wait_alias", 1);
    let (mut core, dir) = setup("reserved_name");
    let tools = dir.join("overlay/tools");
    std::fs::create_dir_all(&tools).unwrap();
    let manifest = tools.join("fixture.yaml");
    assert_eq!(
        CapabilityRegistry::from_manifests(&[&alias], &[]).unwrap_err(),
        "wait_event_reserved_builtin"
    );
    for disallowed in [
        alias,
        WAIT.to_owned(),
        WAIT.replacen("binding_name: wait_event", "binding_name: memo", 1),
    ] {
        std::fs::write(&manifest, disallowed).unwrap();
        let mut registry = CapabilityRegistry::builtin();
        assert!(registry
            .load_overlay_dir(tools.parent().unwrap())
            .unwrap_err()
            .contains("wait_event_reserved_builtin"));
        core.set_capability_registry(registry);
        assert_eq!(
            core.capabilities.binding_name("wait_event"),
            Some("wait_event")
        );
        assert!(!core.capabilities.contains_tool("wait_alias"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
