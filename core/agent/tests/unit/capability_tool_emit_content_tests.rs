use super::*;
use crate::{host::*, ActionStatus, BashApprovalMode, CoreProfile};
use serde_json::json;
use std::fs;

#[derive(Default)]
struct Sink {
    events: Vec<Value>,
    cancel: bool,
}
impl ActionRuntime for Sink {
    fn should_cancel(&mut self) -> bool {
        self.cancel
    }
    fn request_mail_send(&mut self, e: &CoreTopicEvent) -> Option<MailSendReply> {
        self.events.push(e.payload.clone());
        Some(MailSendReply {
            mail_id: "mail_test".into(),
            initially_read: true,
            accepted_count: None,
            failed_recipients: vec![],
            unresolved_team_members: 0,
            error: None,
        })
    }
    fn request_external_reply(&mut self, e: &CoreTopicEvent) -> Option<ExternalReplyReceipt> {
        self.events.push(e.payload.clone());
        Some(ExternalReplyReceipt {
            accepted: true,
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
    core.register_pending_external_reply_key("req_test".into());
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
