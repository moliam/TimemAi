//! `external_reply`: the model may only answer keys it has actually seen in
//! this turn; the Host's receipt binds a draft to a request and never implies
//! delivery; the tool is hidden while nothing is answerable.
use crate::external_reply::{execute_action, parse};
use crate::host::{external_reply_topic_event, CORE_TOPIC_EXTERNAL_REPLY};
use crate::response_protocol::ParsedAction;
use crate::{
    ActionExecution, ActionOutcome, ActionRuntime, AgentCore, ExternalReplyReceipt, UserSupplement,
};
use serde_json::json;
use std::cell::RefCell;

fn setup(name: &str) -> (AgentCore, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "timem_external_reply_{name}_{}_{}",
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
    let _ = core.begin_turn("base question", None);
    (core, dir)
}

fn action(key: &str, reply: &str) -> ParsedAction {
    ParsedAction {
        action: "external_reply".to_owned(),
        name: None,
        call_id: "call_external_reply".to_owned(),
        raw_input: json!({ "request_id": key, "reply": reply }),
    }
}

fn progress_action(key: &str, reply: &str) -> ParsedAction {
    ParsedAction {
        action: "external_reply".to_owned(),
        name: None,
        call_id: "call_external_reply_progress".to_owned(),
        raw_input: json!({ "request_id": key, "reply": reply, "final": false }),
    }
}

fn text_of(execution: ActionExecution) -> String {
    match execution {
        ActionExecution::Completed(ActionOutcome { text, .. }) => text,
        other => panic!("unexpected execution: {other:?}"),
    }
}

/// Host stand-in: records every submitted topic, answers each with a
/// scripted receipt keyed by the request id.
struct HostRuntime {
    topics: RefCell<Vec<(String, String, String, bool)>>,
    receipts: Vec<(String, ExternalReplyReceipt)>,
}

impl HostRuntime {
    fn new(receipts: Vec<(&str, bool, &str)>) -> Self {
        Self::with_closed(
            receipts
                .into_iter()
                .map(|(k, a, s)| (k, a, false, s))
                .collect(),
        )
    }
    fn with_closed(receipts: Vec<(&str, bool, bool, &str)>) -> Self {
        Self {
            topics: RefCell::new(Vec::new()),
            receipts: receipts
                .into_iter()
                .map(|(k, a, c, s)| {
                    (
                        k.to_owned(),
                        ExternalReplyReceipt {
                            accepted: a,
                            closed: c,
                            status: s.to_owned(),
                        },
                    )
                })
                .collect(),
        }
    }
}

impl ActionRuntime for HostRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }
    fn request_external_reply(
        &mut self,
        event: &crate::host::CoreTopicEvent,
    ) -> Option<ExternalReplyReceipt> {
        let key = event.payload["request_id"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let reply = event.payload["reply"].as_str().unwrap_or("").to_owned();
        let is_final = event.payload["final"].as_bool().unwrap_or(true);
        self.topics
            .borrow_mut()
            .push((event.topic.name.clone(), key.clone(), reply, is_final));
        self.receipts
            .iter()
            .find(|(k, _)| k == &key)
            .map(|(_, receipt)| receipt.clone())
    }
}

/// The model only sees a key once its request has been drained into the
/// prompt; that is also when the tool appears.
fn seen(core: &mut AgentCore, key: &str) {
    let audit =
        std::env::temp_dir().join(format!("ext_reply_audit_{}_{}.jsonl", key, crate::now_ms()));
    let _ = core.append_user_supplements_with_context_and_audit(
        vec![UserSupplement::external(key, format!("body for {key}"))],
        &audit,
        "session",
        "turn",
    );
}

#[test]
fn tool_is_hidden_until_a_request_has_been_seen() {
    let (mut core, dir) = setup("hidden");
    assert!(!core.capabilities.contains_tool("external_reply"));
    seen(&mut core, "ext_a");
    assert!(core.capabilities.contains_tool("external_reply"));
    assert_eq!(core.pending_external_reply_keys(), ["ext_a"]);
    // A key the model never saw is refused even if guessed, and the refusal
    // names the reason rather than pretending success.
    let mut runtime = HostRuntime::new(vec![]);
    let text = text_of(execute_action(
        &mut core,
        &action("ext_guessed", "x"),
        &mut runtime,
    ));
    assert!(text.contains("unknown_request_id"));
    assert!(
        runtime.topics.borrow().is_empty(),
        "a guessed key never reaches the Host"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn recorded_receipt_forgets_the_key_and_a_second_reply_is_rejected() {
    let (mut core, dir) = setup("recorded");
    seen(&mut core, "ext_1");
    let mut runtime = HostRuntime::new(vec![("ext_1", true, "recorded")]);
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", "first"),
        &mut runtime,
    ));
    assert!(text.contains("recorded"));
    assert!(text.contains("whether it is sent is the Host's decision"));
    assert!(!core.external_reply_key_is_pending("ext_1"));
    assert!(
        !core.capabilities.contains_tool("external_reply"),
        "no key left hides the tool"
    );
    // Second reply for the same key: not pending any more, never reaches Host.
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", "again"),
        &mut runtime,
    ));
    assert!(text.contains("unknown_request_id"));
    assert_eq!(runtime.topics.borrow().len(), 1);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn two_requests_answer_independently_and_rejections_keep_the_key() {
    let (mut core, dir) = setup("two");
    seen(&mut core, "ext_a");
    seen(&mut core, "ext_b");
    assert_eq!(core.pending_external_reply_keys(), ["ext_a", "ext_b"]);
    let mut runtime = HostRuntime::new(vec![
        ("ext_b", true, "recorded"),
        ("ext_a", false, "request_closed"),
    ]);
    text_of(execute_action(
        &mut core,
        &action("ext_b", "answer b"),
        &mut runtime,
    ));
    text_of(execute_action(
        &mut core,
        &action("ext_a", "answer a"),
        &mut runtime,
    ));
    {
        let topics = runtime.topics.borrow();
        assert_eq!(
            topics
                .iter()
                .map(|(t, k, r, f)| (t.as_str(), k.as_str(), r.as_str(), *f))
                .collect::<Vec<_>>(),
            [
                (CORE_TOPIC_EXTERNAL_REPLY, "ext_b", "answer b", true),
                (CORE_TOPIC_EXTERNAL_REPLY, "ext_a", "answer a", true),
            ]
        );
    }
    // A rejected receipt keeps the key answerable so the model may retry.
    assert_eq!(core.pending_external_reply_keys(), ["ext_a"]);
    assert!(core.capabilities.contains_tool("external_reply"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn host_unavailable_or_missing_receipt_never_claims_delivery() {
    let (mut core, dir) = setup("nohost");
    seen(&mut core, "ext_1");
    struct NoHost;
    impl ActionRuntime for NoHost {
        fn should_cancel(&mut self) -> bool {
            false
        }
    }
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", "x"),
        &mut NoHost,
    ));
    assert!(text.contains("host_unavailable"));
    assert!(
        core.external_reply_key_is_pending("ext_1"),
        "an unrecorded draft stays answerable"
    );
    // Host attached but silent for this key (no scripted receipt): fail closed.
    let mut runtime = HostRuntime::new(vec![]);
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", "x"),
        &mut runtime,
    ));
    assert!(text.contains("host_unavailable"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn malformed_input_is_rejected_before_the_host_is_involved() {
    let (mut core, dir) = setup("malformed");
    seen(&mut core, "ext_1");
    let mut runtime = HostRuntime::new(vec![("ext_1", true, "recorded")]);
    let too_big = "é".repeat(crate::host::EXTERNAL_REPLY_MAX_BYTES / 2 + 1);
    assert!(parse(&action("ext_1", &too_big)).is_err());
    assert!(parse(&action("", "x")).is_err());
    assert!(parse(&action("ext_1", "   ")).is_err());
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", &too_big),
        &mut runtime,
    ));
    assert!(text.contains("external_reply_reply_too_large"));
    assert!(runtime.topics.borrow().is_empty());
    assert!(core.external_reply_key_is_pending("ext_1"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn keys_do_not_survive_the_turn() {
    let (mut core, dir) = setup("turn_boundary");
    seen(&mut core, "ext_1");
    let _ = core.begin_turn("next user turn", None);
    assert!(core.pending_external_reply_keys().is_empty());
    assert!(!core.capabilities.contains_tool("external_reply"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn topic_event_carries_only_key_and_reply_under_the_worker_scope() {
    let event = external_reply_topic_event("session_1", "ext_9", "the reply", true);
    assert_eq!(event.topic.name, CORE_TOPIC_EXTERNAL_REPLY);
    assert_eq!(event.session_id, "session_1");
    assert_eq!(event.payload["request_id"], json!("ext_9"));
    assert_eq!(event.payload["reply"], json!("the reply"));
    let scoped = event.with_worker_scope("ctx", "worker_0");
    assert_eq!(scoped.context_id.as_deref(), Some("ctx"));
    assert_eq!(scoped.worker_id.as_deref(), Some("worker_0"));
    // Nothing but the two fields: no destination the model could choose.
    let keys: Vec<&String> = scoped
        .payload
        .as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default();
    let mut keys = keys.into_iter().map(String::as_str).collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["final", "reply", "request_id"]);
}

#[test]
fn non_final_progress_note_keeps_the_key_and_final_closes_it() {
    let (mut core, dir) = setup("final_flag");
    seen(&mut core, "ext_1");
    let mut runtime = HostRuntime::new(vec![("ext_1", true, "recorded")]);
    // `final: false` is recorded but the request stays answerable.
    let text = text_of(execute_action(
        &mut core,
        &progress_action("ext_1", "working on it"),
        &mut runtime,
    ));
    assert!(
        text.contains(r#""closed":false"#) && text.contains(r#""status":"recorded""#),
        "{text}"
    );
    assert!(core.external_reply_key_is_pending("ext_1"));
    assert!(core.capabilities.contains_tool("external_reply"));
    // Default `final` (absent) closes the request.
    let text = text_of(execute_action(
        &mut core,
        &action("ext_1", "the answer"),
        &mut runtime,
    ));
    assert!(text.contains(r#""closed":true"#), "{text}");
    assert!(!core.external_reply_key_is_pending("ext_1"));
    // Invalid `final` is rejected before the Host is involved.
    seen(&mut core, "ext_2");
    let mut bad = action("ext_2", "x");
    bad.raw_input["final"] = json!("maybe");
    let text = text_of(execute_action(&mut core, &bad, &mut runtime));
    assert!(text.contains("external_reply_final_invalid"));
    assert!(core.external_reply_key_is_pending("ext_2"));
    assert_eq!(runtime.topics.borrow().len(), 2);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn host_closed_receipt_forgets_the_key_even_for_a_progress_note() {
    let (mut core, dir) = setup("host_closed");
    seen(&mut core, "ext_1");
    let mut runtime = HostRuntime::with_closed(vec![("ext_1", false, true, "request_closed")]);
    let text = text_of(execute_action(
        &mut core,
        &progress_action("ext_1", "note"),
        &mut runtime,
    ));
    assert!(text.contains(r#""closed":true"#), "{text}");
    assert!(!core.external_reply_key_is_pending("ext_1"));
    std::fs::remove_dir_all(dir).ok();
}
