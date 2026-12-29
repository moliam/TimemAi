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
    seen: Mutex<Vec<Duration>>,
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
        self.seen.lock().unwrap().push(request.timeout);
        self.result
    }
}

fn runtime(result: WaitEventResult) -> ScriptedRuntime {
    ScriptedRuntime {
        result,
        seen: Mutex::new(Vec::new()),
    }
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
        let input = json!({"timeout_secs": 12});
        let outcome = run_with(&mut core, input.clone(), &mut rt);
        assert_eq!(*rt.seen.lock().unwrap(), [Duration::from_secs(12)]);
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
    let outcome = run_with(&mut core, json!({"timeout_secs": 1}), &mut rt);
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
            json!({"timeout_secs": 0}),
            "timeout_secs must be between 1 and 1800",
        ),
        (
            json!({"timeout_secs": 1801}),
            "timeout_secs must be between 1 and 1800",
        ),
        // Schema-owned: a required argument the model omitted or an
        // undefined parameter is refused by the Core entry with
        // `invalid_input`, before any tool code runs. `reason` was withdrawn
        // from the schema, so it is now just an undefined parameter: there
        // is no fallback for it.
        (json!({}), "input.timeout_secs_required"),
        (json!({"timeout_secs": 10, "reason": "x"}), "invalid_input"),
        (json!({"timeout_secs": 10, "poll": true}), "invalid_input"),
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
            rt.seen.lock().unwrap().is_empty(),
            "runtime must not be called for {needle}"
        );
    }
    // Exactly 1800 secs is accepted.
    let mut rt = runtime(WaitEventResult::Timeout);
    let outcome = run_with(&mut core, json!({"timeout_secs": 1800}), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Timeout);
    assert_eq!(*rt.seen.lock().unwrap(), [Duration::from_secs(1800)]);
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
    assert!(
        rt.seen.lock().unwrap().is_empty(),
        "runtime never waits for a refused call"
    );
    // And the same callback accepts the boundary value.
    let outcome = direct(&mut core, json!({"timeout_secs": 1800}), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Timeout);
    assert_eq!(*rt.seen.lock().unwrap(), [Duration::from_secs(1800)]);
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
    // The schema is closed around `timeout_secs` alone: `reason` was
    // withdrawn, so it is neither a property nor required, and a call that
    // still sends it is rejected as an undefined parameter (case B).
    assert_eq!(schema["properties"].as_object().map(|p| p.len()), Some(1));
    assert!(schema["properties"].get("reason").is_none());
    assert_eq!(schema["required"], json!(["timeout_secs"]));
    let example = yaml
        .split("example_json: |")
        .nth(1)
        .expect("example_json present");
    assert!(example.contains("\"timeout_secs\":600"), "{example}");
    assert!(!example.contains("reason"), "{example}");
    assert!(!yaml.contains("reason"), "manifest must not mention reason");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn wait_event_guessed_call_and_missing_runtime_both_fail_closed() {
    let (mut core, dir) = setup("unavailable");
    let mut rt = runtime(WaitEventResult::Unavailable);
    let input = json!({"timeout_secs": 1});
    core.set_wait_event_available(false);
    let outcome = run_with(&mut core, input.clone(), &mut rt);
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert!(rt.seen.lock().unwrap().is_empty());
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
