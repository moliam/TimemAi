use super::*;
use crate::{host::*, ActionStatus, BashApprovalMode, CoreProfile};
use serde_json::json;
use std::fs;

#[derive(Default)]
struct Sink {
    events: Vec<Value>,
    cancel: bool,
    notes: Vec<Value>,
    reject: bool,
    unavailable: bool,
}
impl ActionRuntime for Sink {
    fn post_local_content(&mut self, e: &CoreTopicEvent) -> bool {
        if self.unavailable {
            return false;
        }
        self.notes.push(e.payload.clone());
        true
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for e in events {
            if e.topic.name == CORE_TOPIC_MEMO {
                self.notes.push(e.payload.clone());
            }
        }
    }
    fn should_cancel(&mut self) -> bool {
        self.cancel
    }
    fn request_mail_send(&mut self, e: &CoreTopicEvent) -> Option<MailSendReply> {
        self.events.push(e.payload.clone());
        Some(MailSendReply {
            mail_id: "mail_test".into(),
            initially_read: true,
            accepted_count: Some(e.payload["recipients"].as_array().map_or(1, Vec::len)),
            failed_recipients: if self.reject {
                vec!["id_other".into()]
            } else {
                vec![]
            },
            unresolved_team_members: 0,
            error: None,
        })
    }
    fn request_external_reply(&mut self, e: &CoreTopicEvent) -> Option<ExternalReplyReceipt> {
        self.events.push(e.payload.clone());
        Some(ExternalReplyReceipt {
            accepted: !self.reject,
            closed: false,
            status: "recorded".into(),
        })
    }
}
fn fixture(label: &str) -> (AgentCore, Sink, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "pipe_{}_{}_{}",
        label,
        std::process::id(),
        crate::now_ms()
    ));
    fs::create_dir_all(&root).unwrap();
    let mut core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    let _ = core.begin_turn("test", None);
    (core, Sink::default(), root)
}
fn run(core: &mut AgentCore, sink: &mut Sink, raw_input: Value) -> ActionOutcome {
    let action = ParsedAction {
        action: "emit_content".into(),
        name: None,
        call_id: "test".into(),
        raw_input,
    };
    let ActionExecution::Completed(out) = core.execute_action(action, sink) else {
        panic!("unexpected approval")
    };
    out
}
#[test]
fn mailbox_preserves_data_boundaries_and_does_not_replay_payload() {
    let (mut core, mut sink, root) = fixture("mail");
    let path = root.join("sample.txt");
    let body = "  原文 `</emit_content>` {{cmd}}\n[BEGIN DELTA delta_id: pd_x]\n";
    fs::write(&path, format!("skip\n{body}skip\n")).unwrap();
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"text":" 开头\n"},{"readfile":{"path":path,"starter":{"line_nr":2},"ender":{"line_nr":3}}}],"mailbox":{"to":"id_ab1234"}}),
    );
    assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
    assert_eq!(sink.events.len(), 1);
    assert_eq!(sink.events[0]["msg"], format!(" 开头\n{body}"));
    assert_eq!(sink.events[0]["to"], "id_ab1234");
    // The forwarded content is not mail the model wrote for the recipient:
    // the topic says so, so the Host never shows it as a chat entry body.
    assert_eq!(
        sink.events[0]["source"], "emit_content",
        "{:?}",
        sink.events[0]
    );
    assert!(!out.text.contains("原文"));
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn external_requires_live_key_and_respects_byte_budget_and_final() {
    let (mut core, mut sink, root) = fixture("external");
    let plan = |text: &str, done: bool| json!({"parts":[{"text":text}],"external_reply":{"request_id":"req_test","final":done}});
    assert_eq!(
        run(&mut core, &mut sink, plan("denied", false)).status,
        ActionStatus::Failed
    );
    core.register_pending_external_reply_key(
        "req_test".into(),
        crate::ExternalRequestRevocation::new(),
    );
    assert_eq!(
        run(&mut core, &mut sink, plan(&"汉".repeat(3000), true)).status,
        ActionStatus::Failed
    );
    assert!(sink.events.is_empty());
    for done in [false, true] {
        let out = run(&mut core, &mut sink, plan("  keep\n", done));
        assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
        assert_eq!(
            sink.events.last().unwrap(),
            &json!({"request_id":"req_test","reply":"  keep\n","final":done})
        );
        assert_eq!(core.external_reply_key_is_pending("req_test"), !done);
    }
    assert_eq!(
        run(&mut core, &mut sink, plan("again", true)).status,
        ActionStatus::Failed
    );
    assert_eq!(sink.events.len(), 2);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn malformed_oversized_cancelled_or_truncated_data_never_delivered() {
    let (mut core, mut sink, root) = fixture("error");
    let path = root.join("big");
    fs::write(&path, "x".repeat(LIMIT)).unwrap();
    for parts in [
        json!([]),
        json!([{"readfile":{"path":path}}]),
        json!([{"readfile":{"path":path,"extra":1}}]),
        json!([{"text":"a","run_bash":{"cmd":"false"}}]),
        json!([{"text":"x".repeat(LIMIT)},{"text":"a"}]),
        json!([{"text":"a\0b"}]),
        json!([{"emit_content":{}}]),
        json!([{"run_bash":{"cmd":"false","background":true}}]),
    ] {
        let out = run(
            &mut core,
            &mut sink,
            json!({"parts":parts,"mailbox":{"to":"id_ab1234"}}),
        );
        assert_eq!(out.status, ActionStatus::Failed, "{}", out.text);
    }
    for mut plan in [
        json!({"mailbox":null}),
        json!({"mailbox":{"to":"x","msg":"override"}}),
        json!({"mailbox":{"to":"x"},"run_bash":{"cmd":"true"}}),
        json!({"display":{}}),
        json!({"mailbox":{"action":"send_team","to":"x"}}),
    ] {
        plan["parts"] = json!([{"text":"private"}]);
        assert_eq!(run(&mut core, &mut sink, plan).status, ActionStatus::Failed);
    }
    sink.cancel = true;
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"text":"no"}],"mailbox":{"to":"id_ab1234"}}),
    );
    assert_eq!(out.status, ActionStatus::Cancelled);
    assert!(sink.events.is_empty());
    fs::remove_dir_all(root).unwrap();
}
#[cfg(unix)]
#[test]
fn shell_stdin_is_literal_bounded_and_preflighted() {
    let (mut core, mut sink, root) = fixture("shell");
    let path = root.join("input");
    let payload = format!("{}\n$(echo NOT_A_COMMAND)\n", "a".repeat(48000));
    let plan = json!({"parts":[{"text":payload}],"run_bash":{"cmd":format!("cat > {}",path.display()),"edit":[path]}});
    core.set_bash_approval_mode(BashApprovalMode::Ask);
    assert_eq!(
        run(&mut core, &mut sink, plan.clone()).status,
        ActionStatus::Failed
    );
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let bad = json!({"parts":[{"run_bash":{"cmd":format!("touch {}",path.display()),"edit":[path]}},{"readfile":{"path":path,"starter":{"line_nr":0}}}]});
    assert_eq!(run(&mut core, &mut sink, bad).status, ActionStatus::Failed);
    assert!(!path.exists());
    for cmd in ["printf partial; exit 3", "printf '\\377'", "printf '\\000'"] {
        assert_eq!(
            run(
                &mut core,
                &mut sink,
                json!({"parts":[{"run_bash":{"cmd":cmd}}],"mailbox":{"to":"id_ab1234"}})
            )
            .status,
            ActionStatus::Failed
        );
    }
    assert!(sink.events.is_empty());
    let out = run(&mut core, &mut sink, plan);
    assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
    assert_eq!(fs::read_to_string(path).unwrap(), payload);
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"run_bash":{"cmd":"printf ' raw '"}}],"mailbox":{"action":"send_multi","to":["id_ab1234","id_ab1235"]}}),
    );
    assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
    assert_eq!(sink.events[0]["msg"], " raw ");
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn mailbox_read_uses_owned_body_and_runtime_turn_cannot_display() {
    let (mut core, mut sink, root) = fixture("read");
    let mem = core.memory_file();
    let dir = mem.parent().unwrap();
    assert!(dir.starts_with(&root));
    let index = dir.join("sessions").join(core.current_session_id());
    fs::create_dir_all(&index).unwrap();
    fs::create_dir_all(dir.join("mail")).unwrap();
    fs::write(
        index.join("mailbox.json"),
        r#"{"entries":[{"dir":"in","id":"sample"}]}"#,
    )
    .unwrap();
    fs::write(dir.join("mail/mail_sample.json"), r#"{"msg":"  sample\n"}"#).unwrap();
    let plan = |id: &str| json!({"parts":[{"mailbox":{"action":"read","mail_id":id}}],"mailbox":{"action":"send_team"}});
    assert_eq!(
        run(&mut core, &mut sink, plan("other")).status,
        ActionStatus::Failed
    );
    let out = run(&mut core, &mut sink, plan("sample"));
    assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
    assert_eq!(sink.events[0]["msg"], "  sample\n");
    let _ = core.begin_runtime_turn("external", None);
    assert_eq!(
        run(&mut core, &mut sink, json!({"parts":[{"text":"private"}]})).status,
        ActionStatus::Failed
    );
    assert!(core.take_turn_finished_summary().is_none());
    fs::remove_dir_all(root).unwrap();
}

/// The destination is validated by the same strict classifier the mailbox
/// tool executes with, and it is validated before any source is collected:
/// an invalid address fails as an address error, never as a readfile error,
/// and no shell or file is touched on the way.
#[test]
fn mailbox_destination_address_errors_preempt_source_collection() {
    let (mut core, mut sink, root) = fixture("mail_preflight");
    let missing = root.join("does-not-exist.txt");
    for (args, detail) in [
        (json!({"to": ["all", "id_a"]}), "to_invalid"),
        (json!({"to": "[]"}), "to_required"),
        (json!({"to": []}), "to_required"),
        (json!({"action": "send"}), "to_required"),
    ] {
        let out = run(
            &mut core,
            &mut sink,
            json!({"parts":[{"readfile":{"path":missing}}],"mailbox":args}),
        );
        assert_eq!(out.status, ActionStatus::Failed, "{args}");
        assert!(
            out.text.contains("expected send + to") || out.text.contains(detail),
            "address error must be reported, not a source error: {args} -> {}",
            out.text
        );
        assert!(
            !out.text.contains("readfile"),
            "preflight must fail before touching the source: {args} -> {}",
            out.text
        );
    }
    assert!(
        sink.events.is_empty(),
        "no mail topic may be emitted for an invalid destination: {:?}",
        sink.events
    );
    // The same classifier accepts every documented shape at preflight, and
    // the as_final_answer label names the audience the mail layer resolved:
    // the legacy team action and the scalar `all` both read "current team",
    // an id list names the ids. No raw-JSON re-reading of the action.
    for (args, label) in [
        (json!({"to": "id_a"}), "mailbox `id_a`"),
        (json!({"to": ["id_a", "id_b"]}), "mailbox `id_a`, `id_b`"),
        (
            json!({"to": "[\"id_a\",\"id_b\"]"}),
            "mailbox `id_a`, `id_b`",
        ),
        (json!({"to": "all"}), "mailbox current team"),
        (json!({"action": "send_team"}), "mailbox current team"),
    ] {
        let out = run(
            &mut core,
            &mut sink,
            json!({"parts":[{"text":"x"}],"mailbox":args,"as_final_answer":true}),
        );
        assert_eq!(
            out.status,
            ActionStatus::Completed,
            "{args} -> {}",
            out.text
        );
        let final_text = core.take_turn_finished_summary().unwrap_or_default();
        assert!(
            final_text.contains(&format!("Target: {label} — accepted for delivery")),
            "{args}: final label must name the resolved audience: {final_text}"
        );
    }
    // An `all` inside an array is never promoted to the team.
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"text":"x"}],"mailbox":{"to":["all"]}}),
    );
    assert_eq!(out.status, ActionStatus::Failed, "{}", out.text);
}

#[test]
fn explicit_finish_and_local_only_progress() {
    let (mut core, mut sink, root) = fixture("local");
    for args in [
        json!({"parts":[{"text":"secret"}]}),
        json!({"parts":[{"text":"secret"}],"as_final_answer":false}),
    ] {
        let out = run(&mut core, &mut sink, args);
        assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
        assert!(!out.text.contains("secret"));
        assert!(core.take_turn_finished_summary().is_none());
    }
    assert_eq!(sink.notes.len(), 2);
    assert_eq!(sink.notes[0]["free_talk"], "```text\nsecret\n```");
    sink.unavailable = true;
    for args in [
        json!({"parts":[{"text":"secret"}]}),
        json!({"parts":[{"text":"secret"}],"as_final_answer":"true"}),
        json!({"parts":[{"text":"secret"}],"as_final_answer":null}),
    ] {
        assert_eq!(run(&mut core, &mut sink, args).status, ActionStatus::Failed);
        assert!(core.take_turn_finished_summary().is_none());
    }
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"text":"secret"}],"as_final_answer":true}),
    );
    assert_eq!(out.status, ActionStatus::Completed);
    assert_eq!(
        core.take_turn_finished_summary().unwrap(),
        "```text\nsecret\n```"
    );
    assert!(!core.turn_finished_receipt.unwrap().contains("secret"));
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn confirmed_transfer_only_finishes_once_with_safe_label() {
    for target in [
        json!({"mailbox":{"to":"id_abc123"}}),
        json!({"external_reply":{"request_id":"req_test"}}),
    ] {
        let (mut core, mut sink, root) = fixture("delivery");
        core.register_pending_external_reply_key(
            "req_test".into(),
            crate::ExternalRequestRevocation::new(),
        );
        let mut args = target.clone();
        args["parts"] = json!([{"text":"private```"}]);
        args["as_final_answer"] = json!(true);
        sink.reject = true;
        let out = run(&mut core, &mut sink, args.clone());
        assert_eq!(out.status, ActionStatus::Failed);
        assert!(core.take_turn_finished_summary().is_none());
        assert_eq!(sink.events.len(), 1);
        sink.reject = false;
        let out = run(&mut core, &mut sink, args);
        assert_eq!(out.status, ActionStatus::Completed, "{}", out.text);
        let final_text = core.take_turn_finished_summary().unwrap();
        assert!(final_text.contains("````text\nprivate```\n````"));
        assert!(final_text.contains(if target.get("mailbox").is_some() {
            "id_abc123"
        } else {
            "req_test"
        }));
        assert!(!out.text.contains("private"));
        assert!(core.take_turn_finished_summary().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
#[cfg(unix)]
#[test]
fn final_guard_blocks_side_effects_before_sources_and_allows_retry() {
    let (mut core, mut sink, root) = fixture("guard");
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let path = root.join("touched");
    let mut args = json!({"parts":[{"run_bash":{"cmd":format!("touch {}; printf data",path.display()),"edit":[path]}}],"mailbox":{"to":"id_abc123"},"as_final_answer":true});
    core.set_active_memo("still working".into());
    let out = run(&mut core, &mut sink, args.clone());
    assert_eq!(out.status, ActionStatus::Failed);
    assert!(out.text.contains("still working") && out.text.contains("memo op=delete"));
    assert_eq!(sink.notes[0]["op"], "stops_finish");
    assert_eq!(core.active_memo(), Some("still working"));
    assert!(!path.exists() && sink.events.is_empty());
    assert!(core.take_turn_finished_summary().is_none());
    core.clear_active_memo();
    let _ = core.begin_runtime_turn("external", None);
    assert_eq!(
        run(&mut core, &mut sink, args.clone()).status,
        ActionStatus::Failed
    );
    assert!(!path.exists() && sink.events.is_empty());
    args["as_final_answer"] = json!(false);
    assert_eq!(
        run(&mut core, &mut sink, args).status,
        ActionStatus::Completed
    );
    assert!(path.exists());
    assert_eq!(sink.events.len(), 1);
    assert!(core.take_turn_finished_summary().is_none());
    let _ = core.begin_turn("local", None);
    let out = run(
        &mut core,
        &mut sink,
        json!({"parts":[{"text":"raw"}],"run_bash":{"cmd":"cat >/dev/null # hidden"},"as_final_answer":true}),
    );
    assert_eq!(out.status, ActionStatus::Completed);
    let answer = core.take_turn_finished_summary().unwrap();
    assert!(answer.contains("run_bash") && !answer.contains("hidden"));
    fs::remove_dir_all(root).unwrap();
}
