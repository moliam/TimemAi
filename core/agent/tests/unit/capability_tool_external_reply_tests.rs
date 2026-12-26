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

#[test]
fn a_full_key_list_keeps_every_admitted_request_answerable() {
    let (mut core, dir) = setup("full_keys");
    // Thirty-three unanswered requests in one turn: every one of them is
    // answerable, in any order, and the oldest is never evicted for a newer
    // one. The Host admits up to this same bound Host-wide, so what reaches
    // the model is always answerable.
    let keys: Vec<String> = (0..33).map(|i| format!("ext_{i:02}")).collect();
    for key in &keys {
        seen(&mut core, key);
    }
    assert_eq!(core.pending_external_reply_keys(), keys);
    assert!(core.external_reply_key_is_pending(&keys[0]));
    let mut runtime = HostRuntime::new(vec![
        ("ext_00", true, "recorded"),
        ("ext_16", true, "recorded"),
        ("ext_32", true, "recorded"),
        ("ext_16", false, "recorded"),
    ]);
    // Oldest first, then the newest, then a middle one twice (progress keeps
    // the key, final releases it).
    text_of(execute_action(
        &mut core,
        &action("ext_00", "first"),
        &mut runtime,
    ));
    text_of(execute_action(
        &mut core,
        &progress_action("ext_16", "note"),
        &mut runtime,
    ));
    assert!(
        core.external_reply_key_is_pending("ext_16"),
        "a progress note keeps the key"
    );
    text_of(execute_action(
        &mut core,
        &action("ext_16", "middle"),
        &mut runtime,
    ));
    text_of(execute_action(
        &mut core,
        &action("ext_32", "last"),
        &mut runtime,
    ));
    assert!(!core.external_reply_key_is_pending("ext_00"));
    assert!(!core.external_reply_key_is_pending("ext_16"));
    assert!(!core.external_reply_key_is_pending("ext_32"));
    assert_eq!(core.pending_external_reply_keys().len(), 30);
    assert!(
        core.external_reply_key_is_pending("ext_01")
            && core.external_reply_key_is_pending("ext_31")
    );
    // Fill up to the Host-wide bound: every key admitted so far stays
    // answerable at once. The Host admits no more than this per Turn, so a
    // request the model saw is never refused for capacity.
    let cap = crate::MAX_PENDING_EXTERNAL_REPLY_KEYS;
    let mut extra = 33;
    while core.pending_external_reply_keys().len() < cap {
        seen(&mut core, &format!("ext_{extra:03}"));
        extra += 1;
    }
    assert_eq!(core.pending_external_reply_keys().len(), cap);
    assert!(
        core.external_reply_key_is_pending("ext_01")
            && core.external_reply_key_is_pending(&format!("ext_{:03}", extra - 1))
    );
    // Beyond the bound the list refuses rather than evicts: the Host never
    // admits this many, so it is a defensive invariant with a diagnostic.
    seen(&mut core, &format!("ext_{extra:03}"));
    assert_eq!(core.pending_external_reply_keys().len(), cap);
    assert!(
        !core.external_reply_key_is_pending(&format!("ext_{extra:03}")),
        "the key over the bound is not answerable"
    );
    assert!(
        core.external_reply_key_is_pending(&keys[1]),
        "and no admitted key was evicted for it"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_host_closed_key_is_forgotten_without_waiting_for_the_turn() {
    let (mut core, dir) = setup("closed_key");
    seen(&mut core, "ext_a");
    seen(&mut core, "ext_b");
    // The Host closed ext_a (revoked binding): it leaves the list at once,
    // even though the turn continues, and a guessed reply to it is refused.
    core.record_external_reply("ext_a");
    assert_eq!(core.pending_external_reply_keys(), ["ext_b"]);
    let mut runtime = HostRuntime::new(vec![("ext_b", true, "recorded")]);
    assert!(text_of(execute_action(
        &mut core,
        &action("ext_a", "late"),
        &mut runtime
    ))
    .contains("unknown_request_id"));
    assert!(core.external_reply_key_is_pending("ext_b"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn thirty_three_requests_each_answered_out_of_order_one_by_one() {
    // Every one of 33 requests is answered individually, in an order that
    // has nothing to do with admission order, each with a progress note and
    // then a final. Only the key being answered moves; no other key is
    // touched, and in the end every key is released exactly once.
    let (mut core, dir) = setup("thirty_three");
    let keys: Vec<String> = (0..33).map(|i| format!("ext_{i:02}")).collect();
    for key in &keys {
        seen(&mut core, key);
    }
    assert_eq!(core.pending_external_reply_keys(), keys);
    let mut runtime = HostRuntime::new(
        keys.iter()
            .map(|k| (k.as_str(), true, "recorded"))
            .collect(),
    );
    // A fixed pseudo-random permutation (LCG): deterministic, not sorted.
    let mut order: Vec<usize> = (0..33).collect();
    let mut state = 7u64;
    for i in (1..order.len()).rev() {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let j = (state >> 33) as usize % (i + 1);
        order.swap(i, j);
    }
    assert_ne!(
        order,
        (0..33).collect::<Vec<_>>(),
        "the answering order is not admission order"
    );
    for (step, index) in order.iter().enumerate() {
        let key = &keys[*index];
        let others: Vec<String> = keys
            .iter()
            .filter(|k| k.as_str() != key.as_str() && core.external_reply_key_is_pending(k))
            .cloned()
            .collect();
        text_of(execute_action(
            &mut core,
            &progress_action(key, &format!("progress {step}")),
            &mut runtime,
        ));
        assert!(
            core.external_reply_key_is_pending(key),
            "progress keeps the key"
        );
        assert_eq!(
            core.pending_external_reply_keys().len(),
            33 - step,
            "exactly the keys not yet answered remain, in any order"
        );
        text_of(execute_action(
            &mut core,
            &action(key, &format!("final {step}")),
            &mut runtime,
        ));
        assert!(
            !core.external_reply_key_is_pending(key),
            "final releases the key"
        );
        for other in &others {
            assert!(
                core.external_reply_key_is_pending(other),
                "another key is untouched"
            );
        }
        assert!(text_of(execute_action(
            &mut core,
            &action(key, "late"),
            &mut runtime
        ))
        .contains("unknown_request_id"));
    }
    assert!(core.pending_external_reply_keys().is_empty());
    let topics = runtime.topics.borrow();
    assert_eq!(topics.len(), 33 * 2, "one progress and one final per request reached the Host; the refused late attempts never did");
    let final_keys: std::collections::HashSet<&str> = topics
        .iter()
        .filter(|(_, _, _, is_final)| *is_final)
        .map(|(_, key, _, _)| key.as_str())
        .collect();
    let progress_keys: std::collections::HashSet<&str> = topics
        .iter()
        .filter(|(_, _, _, is_final)| !*is_final)
        .map(|(_, key, _, _)| key.as_str())
        .collect();
    assert_eq!(
        final_keys.len(),
        33,
        "each of the 33 keys received exactly one final"
    );
    assert_eq!(
        progress_keys.len(),
        33,
        "each of the 33 keys received one progress note before it"
    );
    assert!(
        !core.capabilities.contains_tool("external_reply"),
        "the tool hides again when no key remains"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_key_closed_before_its_supplement_drains_never_takes_a_slot() {
    // The Host revokes a binding while the request's supplement is still
    // queued for this turn. The release arrives first: the key is not in the
    // list yet, and when the supplement drains it must not register either.
    // The slot stays free for a live request; after the turn a fresh request
    // with the same key is admitted normally.
    let (mut core, dir) = setup("closed_before_drain");
    seen(&mut core, "ext_live");
    core.close_external_reply_keys(["ext_revoked"]);
    assert!(!core.external_reply_key_is_pending("ext_revoked"));
    seen(&mut core, "ext_revoked");
    assert!(
        !core.external_reply_key_is_pending("ext_revoked"),
        "a closed key does not register when its supplement drains"
    );
    assert_eq!(core.pending_external_reply_keys(), ["ext_live"]);
    assert!(core.external_reply_key_is_pending("ext_live"));
    let mut runtime = HostRuntime::new(vec![("ext_revoked", true, "request_closed")]);
    assert!(text_of(execute_action(
        &mut core,
        &action("ext_revoked", "late"),
        &mut runtime
    ))
    .contains("unknown_request_id"));
    // Closing again is idempotent and closing an unknown key is harmless.
    core.close_external_reply_keys(["ext_revoked", "ext_never_seen"]);
    assert_eq!(core.pending_external_reply_keys(), ["ext_live"]);
    // The turn ends: the closed set is forgotten with the pending list.
    core.clear_pending_external_reply_keys();
    seen(&mut core, "ext_revoked");
    assert!(
        core.external_reply_key_is_pending("ext_revoked"),
        "a new turn may admit the same key again"
    );
    // The closed list is not a history. Each mark is consumed when its
    // supplement drains; a key that was already registered is simply
    // forgotten and never takes a mark (no drain will consume it). So the
    // list only ever holds keys still waiting to drain, and revocations
    // interleaved with drains and registrations, well past the key bound,
    // never crowd out a mark that is still needed.
    let cap = crate::MAX_PENDING_EXTERNAL_REPLY_KEYS;
    seen(&mut core, "ext_live_before");
    for batch in 0..6 {
        // Registered keys: closed after the model saw them. They leave the
        // pending list at once and take no closed mark.
        for i in 0..cap / 3 {
            let key = format!("reg_{batch}_{i}");
            seen(&mut core, &key);
            assert!(core.external_reply_key_is_pending(&key), "{key} registered");
        }
        core.close_external_reply_keys((0..cap / 3).map(|i| format!("reg_{batch}_{i}")));
        assert!(
            core.pending_external_reply_keys()
                .iter()
                .all(|k| !k.starts_with("reg_")),
            "registered keys are forgotten when closed"
        );
        assert!(
            core.external_reply_key_is_pending("ext_live_before"),
            "the live key survives every batch"
        );
        // Unregistered keys: closed before their supplements drain. Their
        // marks wait, and a drain consumes exactly one mark each.
        core.close_external_reply_keys((0..cap / 3).map(|i| format!("undrained_{batch}_{i}")));
        // Only some of them drain in this batch; the rest stay marked.
        for i in 0..cap / 6 {
            let key = format!("undrained_{batch}_{i}");
            seen(&mut core, &key);
            assert!(
                !core.external_reply_key_is_pending(&key),
                "{key} refused after close"
            );
        }
        // A newly admitted request is answerable after every batch, and
        // the marks of the keys that did not drain still hold.
        let live = format!("live_{batch}");
        seen(&mut core, &live);
        assert!(
            core.external_reply_key_is_pending(&live),
            "{live} admitted while marks are pending"
        );
        let mut runtime = HostRuntime::new(vec![(live.as_str(), true, "recorded")]);
        assert!(text_of(execute_action(
            &mut core,
            &action(&live, "answer"),
            &mut runtime
        ))
        .contains("recorded"));
        assert!(!core.external_reply_key_is_pending(&live));
        let held = format!("undrained_{batch}_{}", cap / 3 - 1);
        seen(&mut core, &held);
        assert!(
            !core.external_reply_key_is_pending(&held),
            "{held} still refused: its mark was not crowded out"
        );
    }
    assert!(
        core.external_reply_key_is_pending("ext_live_before"),
        "admitted before all revocations, still answerable"
    );
    let pending = core.pending_external_reply_keys();
    assert!(
        pending.iter().all(|k| !k.starts_with("reg_")
            && !k.starts_with("undrained_")
            && !k.starts_with("live_")),
        "only live keys remain: {pending:?}"
    );
    // The turn ends: every mark is forgotten, and the next turn admits keys
    // that were closed here as if nothing had happened.
    core.clear_pending_external_reply_keys();
    seen(&mut core, "undrained_0_0");
    assert!(core.external_reply_key_is_pending("undrained_0_0"));
    std::fs::remove_dir_all(dir).ok();
}
