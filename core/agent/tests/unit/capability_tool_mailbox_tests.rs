use super::*;
use crate::CoreProfile;
use serde_json::json;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

struct NoopRuntime;
impl ActionRuntime for NoopRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }

    fn request_mail_send(
        &mut self,
        _event: &crate::host::CoreTopicEvent,
    ) -> Option<crate::host::MailSendReply> {
        Some(crate::host::MailSendReply {
            mail_id: "mail_noop01".to_string(),
            initially_read: false,
            accepted_count: None,
            failed_recipients: Vec::new(),
            unresolved_team_members: 0,
            error: None,
        })
    }
}

struct RecordingRuntime {
    topics: Vec<crate::host::CoreTopicEvent>,
    initially_read: bool,
    error: Option<String>,
    partial: bool,
}

impl ActionRuntime for RecordingRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }

    fn on_core_topic_events(&mut self, events: &[crate::host::CoreTopicEvent]) {
        self.topics.extend_from_slice(events);
    }

    fn request_mail_send(
        &mut self,
        event: &crate::host::CoreTopicEvent,
    ) -> Option<crate::host::MailSendReply> {
        self.topics.push(event.clone());
        Some(crate::host::MailSendReply {
            mail_id: "mail_abc123".to_string(),
            initially_read: self.initially_read,
            accepted_count: self.partial.then_some(1),
            failed_recipients: if self.partial {
                vec!["id_unreachable".to_string()]
            } else {
                Vec::new()
            },
            unresolved_team_members: 0,
            error: self.error.clone(),
        })
    }
}

fn mailbox_test_core(tag: &str) -> AgentCore {
    let root = std::env::temp_dir().join(format!(
        "timem_mailbox_tool_{tag}_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    AgentCore::new(
        "prompt",
        CoreProfile {
            model: "test".to_string(),
        },
        &root,
    )
}

fn write_mem_mail_participants(core: &AgentCore, id: &str, from: &str, recipients: [&str; 3]) {
    let dir = core.memory_file().parent().unwrap().join("mail");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("mail_{id}.json")),
        serde_json::to_string(&json!({
            "id": id, "from": from, "to": recipients[0], "recipients": recipients,
            "msg": "group body", "created_at_ms": 0
        }))
        .unwrap(),
    )
    .unwrap();
}

fn write_mailbox_json(core: &AgentCore, state: serde_json::Value) {
    let dir = core
        .memory_file()
        .parent()
        .unwrap()
        .join("sessions")
        .join(core.current_session_id());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("mailbox.json"),
        serde_json::to_string(&state).unwrap(),
    )
    .unwrap();
}

fn write_mem_mail(core: &AgentCore, id: &str, msg: &str) {
    let dir = core.memory_file().parent().unwrap().join("mail");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("mail_{id}.json")),
        serde_json::to_string(&json!({
            "id": id, "from": "mb-self", "to": "mb-peer", "msg": msg, "created_at_ms": 0
        }))
        .unwrap(),
    )
    .unwrap();
}

fn seeded_state(core: &AgentCore) -> serde_json::Value {
    for (id, msg) in [
        ("m_old", "deploy the staging cluster tonight"),
        ("m_new", "please run the regression suite for staging"),
        ("s_mid", "handoff: verify the spool recovery path"),
    ] {
        write_mem_mail(core, id, msg);
    }
    json!({
        "mailbox_name": "mb-self",
        "entries": [
            {"id":"m_old","dir":"in","peer":"mb-aaa","created_at_ms":1000,"state":"queued","receipt_sent":false},
            {"id":"m_new","dir":"in","peer":"mb-bbb","created_at_ms":2000,"state":"read","receipt_sent":true},
            {"id":"s_mid","dir":"out","peer":"mb-ccc","created_at_ms":3000,"state":"sent","resp_timeout_secs":600,"notified":false}
        ]
    })
}

fn run(core: &mut AgentCore, input: serde_json::Value) -> String {
    let mut runtime = NoopRuntime;
    let action = ParsedAction {
        action: "mailbox".to_string(),
        name: None,
        call_id: "test_call".to_string(),
        raw_input: input,
    };
    match execute_action(core, &action, &mut runtime) {
        ActionExecution::Completed(outcome) => outcome.text,
        ActionExecution::NeedsApproval(_) => panic!("mailbox never needs approval"),
    }
}

#[test]
fn mailbox_list_merges_in_and_out_newest_first() {
    let mut core = mailbox_test_core("list");
    write_mailbox_json(&core, seeded_state(&core));
    let text = run(&mut core, json!({"action": "list"}));

    assert!(
        text.contains("Most recent 3 of 3 mails (in + out), newest first:"),
        "{text}"
    );
    let s_mid = text
        .find("[s_mid] out mb-ccc 1970-01-01 00:00:03 sent")
        .unwrap();
    let m_new = text
        .find("[m_new] in mb-bbb 1970-01-01 00:00:02 read")
        .unwrap();
    let m_old = text
        .find("[m_old] in mb-aaa 1970-01-01 00:00:01 unread")
        .unwrap();
    assert!(s_mid < m_new && m_new < m_old, "{text}");
    assert!(
        text.contains("\n  handoff: verify the spool recovery path"),
        "{text}"
    );

    let capped = run(&mut core, json!({"action": "list", "count": 2}));
    assert!(capped.contains("Most recent 2 of 3 mails"), "{capped}");
    assert!(!capped.contains("[m_old]"), "{capped}");
}

#[test]
fn mailbox_search_matches_case_insensitively_with_word_window() {
    let mut core = mailbox_test_core("search");
    write_mailbox_json(&core, seeded_state(&core));

    let hit = run(
        &mut core,
        json!({"action": "search", "query": "REGRESSION"}),
    );
    assert!(
        hit.contains("Found 1 mails matching \"REGRESSION\""),
        "{hit}"
    );
    assert!(
        hit.contains("[m_new] in mb-bbb 1970-01-01 00:00:02 read"),
        "{hit}"
    );
    assert!(hit.contains("regression suite"), "{hit}");

    let miss = run(&mut core, json!({"action": "search", "query": "quantum"}));
    assert!(miss.contains("no mail matching \"quantum\""), "{miss}");

    let missing_query = run(&mut core, json!({"action": "search"}));
    assert!(
        missing_query.contains("Cannot search mail") && missing_query.contains("query_required"),
        "{missing_query}"
    );
}

#[test]
fn mailbox_search_window_caps_at_128_words_each_side() {
    let mut core = mailbox_test_core("window");
    let mut words: Vec<String> = (0..400).map(|i| format!("w{i}")).collect();
    words[200] = "needle".to_string();
    write_mem_mail(&core, "m_long", &words.join(" "));
    write_mailbox_json(
        &core,
        json!({
            "mailbox_name": "mb-self",
            "entries": [
                {"id":"m_long","dir":"in","peer":"mb-aaa","created_at_ms":1000,"state":"queued","receipt_sent":false}
            ]
        }),
    );

    let hit = run(&mut core, json!({"action": "search", "query": "needle"}));
    let preview_line = hit
        .lines()
        .find(|line| line.starts_with("  "))
        .unwrap()
        .trim();
    assert!(preview_line.starts_with("... w72 "), "{preview_line}");
    assert!(preview_line.ends_with(" w328 ..."), "{preview_line}");
    // 128 words before + needle + 128 after, plus the two ellipsis tokens.
    assert_eq!(preview_line.split_whitespace().count(), 128 + 1 + 128 + 2);
}

#[test]
fn mailbox_read_prints_full_body_and_reports_unknown_ids() {
    let mut core = mailbox_test_core("read");
    write_mailbox_json(&core, seeded_state(&core));

    let hit = run(&mut core, json!({"action": "read", "mail_id": "s_mid"}));
    assert!(
        hit.starts_with("Action result: mailbox\n[s_mid] out mb-ccc 1970-01-01 00:00:03 sent\n"),
        "{hit}"
    );
    assert!(
        hit.ends_with("handoff: verify the spool recovery path"),
        "{hit}"
    );

    let miss = run(&mut core, json!({"action": "read", "mail_id": "nope"}));
    assert!(miss.contains("no mail with id nope"), "{miss}");

    let missing = run(&mut core, json!({"action": "read"}));
    assert!(
        missing.contains("Cannot read a mail") && missing.contains("mail_id_required"),
        "{missing}"
    );
}

#[test]
fn mailbox_list_on_empty_or_missing_mailbox_is_empty() {
    let mut core = mailbox_test_core("empty");
    let text = run(&mut core, json!({"action": "list"}));
    assert!(text.contains("mailbox is empty: no mail yet"), "{text}");
}

#[test]
fn mailbox_unknown_action_fails_closed() {
    let mut core = mailbox_test_core("unknown");
    let text = run(&mut core, json!({"action": "frobnicate"}));
    assert!(text.contains("error: unknown_action:frobnicate"), "{text}");
}

#[test]
fn mailbox_send_reports_the_runtime_assigned_id() {
    let mut core = mailbox_test_core("send_id");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let action = ParsedAction {
        action: "mailbox".to_string(),
        name: None,
        call_id: "test_call".to_string(),
        raw_input: json!({"to": "mb-999", "msg": "hello there"}),
    };
    let text = match execute_action(&mut core, &action, &mut runtime) {
        ActionExecution::Completed(outcome) => outcome.text,
        ActionExecution::NeedsApproval(_) => panic!("mailbox never needs approval"),
    };
    assert!(text.contains("Mail sent to mailbox mb-999"), "{text}");
    assert!(
        text.contains("mail_abc123"),
        "action result must name the runtime-assigned id: {text}"
    );
    let sent = runtime.topics.first().expect("send topic");
    assert_eq!(sent.payload["op"], "send");
    // The send topic names its calling tool so the Host can show a body only
    // for mail the model wrote here (never an emit_content forward).
    assert_eq!(sent.payload["source"], "mailbox", "{sent:?}");
    assert!(
        sent.payload.get("mail_id").is_none(),
        "the tool must not invent a mail id: {sent:?}"
    );
    let request_id = sent.payload["request_id"]
        .as_str()
        .expect("topic payload carries the request id");
    assert!(
        request_id.starts_with("mailbox_send_"),
        "request id correlates the runtime reply: {request_id}"
    );
}

#[test]
fn mailbox_send_folds_a_fast_read_receipt_into_the_result() {
    let mut core = mailbox_test_core("send_consumed");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: true,
        error: None,
    };
    let action = ParsedAction {
        action: "mailbox".to_string(),
        name: None,
        call_id: "test_call".to_string(),
        raw_input: json!({"to": "mb-999", "msg": "hello there"}),
    };
    let text = match execute_action(&mut core, &action, &mut runtime) {
        ActionExecution::Completed(outcome) => outcome.text,
        ActionExecution::NeedsApproval(_) => panic!("mailbox never needs approval"),
    };
    assert!(
        text.contains(
            "Mail sent to mailbox mb-999 (mail id mail_abc123) and already consumed by receiver."
        ),
        "a receipt observed during the send wait must fold into the result: {text}"
    );
    assert!(
        !text.contains("will be notified"),
        "no follow-up notice promise is needed once consumed: {text}"
    );
}

#[test]
fn mailbox_send_keeps_legacy_behavior_with_and_without_action() {
    let mut core = mailbox_test_core("send");
    let implicit = run(&mut core, json!({"to": "mb-999", "msg": "hello there"}));
    assert!(
        implicit.contains("Mail sent to mailbox mb-999"),
        "{implicit}"
    );
    let explicit = run(
        &mut core,
        json!({"action": "send", "to": "mb-999", "msg": "hello again"}),
    );
    assert!(
        explicit.contains("Mail sent to mailbox mb-999"),
        "{explicit}"
    );
    let missing_to = run(&mut core, json!({"action": "send", "msg": "hi"}));
    assert!(
        missing_to.contains("Cannot send mail") && missing_to.contains("to_required"),
        "{missing_to}"
    );
}

fn sent_payload(runtime: &RecordingRuntime) -> &serde_json::Value {
    &runtime.topics.first().expect("send topic").payload
}

fn run_recording(
    core: &mut AgentCore,
    input: serde_json::Value,
    runtime: &mut RecordingRuntime,
) -> String {
    let action = ParsedAction {
        action: "mailbox".to_string(),
        name: None,
        call_id: "test_call".to_string(),
        raw_input: input,
    };
    match execute_action(core, &action, runtime) {
        ActionExecution::Completed(outcome) => outcome.text,
        ActionExecution::NeedsApproval(_) => panic!("mailbox never needs approval"),
    }
}

/// The Host owns team membership, so the tool must send an empty recipient
/// list plus the team marker and never invent members.
#[test]
fn mailbox_send_team_defers_recipient_expansion_to_the_host() {
    let mut core = mailbox_test_core("send_team");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let text = run_recording(
        &mut core,
        json!({"action": "send_team", "msg": "ship it @all"}),
        &mut runtime,
    );
    let payload = sent_payload(&runtime);
    assert_eq!(payload["audience"], "team");
    // `wakeup` is a legacy field the tool still forwards for older Hosts;
    // it carries no policy any more, so the default is `all`.
    assert_eq!(payload["wakeup"], "all");
    assert_eq!(payload["to"], "");
    assert!(payload.get("recipients").is_none(), "{payload}");
    assert!(
        text.contains("Mail sent to the team") && text.contains("action `reply`"),
        "{text}"
    );
}

#[test]
fn mailbox_send_multi_dedupes_and_mirrors_the_first_recipient_into_to() {
    let mut core = mailbox_test_core("send_multi");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let text = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["id_a", " id_b ", "id_a", ""], "msg": "fyi", "wakeup": "all"}),
        &mut runtime,
    );
    let payload = sent_payload(&runtime);
    assert_eq!(payload["recipients"], json!(["id_a", "id_b"]));
    assert_eq!(
        payload["to"], "id_a",
        "older hosts still deliver to one address"
    );
    assert_eq!(payload["wakeup"], "all");
    assert!(
        text.contains("2 recipients") && text.contains("Every recipient is woken on delivery"),
        "{text}"
    );

    let missing = run(&mut core, json!({"action": "send_multi", "msg": "fyi"}));
    assert!(missing.contains("to_required"), "{missing}");
}

/// Reply addresses exactly the participants of the answered mail minus self,
/// so one thread stays shared instead of forking into private copies.
#[test]
fn mailbox_reply_targets_every_other_participant_of_the_mail() {
    let mut core = mailbox_test_core("reply");
    write_mailbox_json(&core, seeded_state(&core));
    // `m_new` came from mb-bbb and was also delivered to mb-ddd and me.
    write_mem_mail_participants(&core, "m_new", "mb-bbb", ["mb-bbb", "mb-ddd", "mb-self"]);
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let text = run_recording(
        &mut core,
        json!({"action": "reply", "mail_id": "m_new", "msg": "done"}),
        &mut runtime,
    );
    let payload = sent_payload(&runtime);
    assert_eq!(payload["recipients"], json!(["mb-bbb", "mb-ddd"]));
    assert_eq!(payload["audience"], "reply");
    assert!(text.contains("2 recipients"), "{text}");

    let unknown = run(
        &mut core,
        json!({"action": "reply", "mail_id": "nope", "msg": "x"}),
    );
    assert!(unknown.contains("mail_not_found"), "{unknown}");
    let no_id = run(&mut core, json!({"action": "reply", "msg": "x"}));
    assert!(no_id.contains("mail_id_required"), "{no_id}");
}

#[test]
fn mailbox_resident_team_delta_is_rendered_on_every_request_and_follows_the_host() {
    let mut core = mailbox_test_core("team_delta");
    let render = |core: &mut AgentCore| core.build_next_prompt();
    assert!(
        !render(&mut core).contains("\nRESIDENT DELTA: team members"),
        "no team, no slot"
    );
    assert!(core.update_session_team(
        Some("  You are in team Core. Others: id_a (A)  ".into()),
        Some(crate::TeamRole::Admin)
    ));
    assert!(!core.update_session_team(
        Some("You are in team Core. Others: id_a (A)".into()),
        Some(crate::TeamRole::Admin)
    ),);
    let prompt = render(&mut core);
    let at = prompt
        .find("\nRESIDENT DELTA: team members")
        .expect("resident_team slot id");
    let slot = &prompt[at..];
    assert!(
        slot.contains("You are in team Core. Others: id_a (A)"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("  You are in team Core"),
        "roster is trimmed: {prompt}"
    );
    assert!(core.update_session_team(None, None));
    assert!(
        !render(&mut core).contains("\nRESIDENT DELTA: team members"),
        "leaving the team removes the slot"
    );
}

#[test]
fn mailbox_send_reports_a_host_refusal_instead_of_a_delivery() {
    let mut core = mailbox_test_core("refusal");
    write_mailbox_json(&core, seeded_state(&core));
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: Some("this Session is not in a team, so there is no one to send to".to_string()),
    };
    let text = run_recording(
        &mut core,
        json!({"action": "send_team", "msg": "anyone?"}),
        &mut runtime,
    );
    assert!(text.contains("error:"), "{text}");
    assert!(
        text.contains("Mail not sent (mail id mail_abc123)"),
        "{text}"
    );
    assert!(text.contains("not in a team"), "{text}");
    assert!(!text.contains("Mail sent to"), "{text}");
}

/// One `send` action covers the three `to` shapes: a single id is a direct
/// send with its historical result text, an array is one shared multi mail,
/// and `all` defers the roster to the Host exactly like the legacy name.
#[test]
fn mailbox_send_addresses_one_id_an_array_or_the_whole_team() {
    let mut core = mailbox_test_core("send_shapes");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };

    let text = run_recording(&mut core, json!({"to": "id_a", "msg": "one"}), &mut runtime);
    let payload = sent_payload(&runtime);
    assert_eq!(payload["audience"], "direct", "{payload}");
    assert_eq!(payload["to"], "id_a");
    assert!(payload.get("recipients").is_none(), "{payload}");
    assert!(
        text.contains("Mail sent to mailbox id_a (mail id mail_abc123)"),
        "{text}"
    );

    let text = run_recording(
        &mut core,
        json!({"action": "send", "to": ["id_a", " id_b ", "id_a", ""], "msg": "two"}),
        &mut runtime,
    );
    let payload = &runtime.topics[1].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["recipients"], json!(["id_a", "id_b"]), "{payload}");
    assert_eq!(
        payload["to"], "id_a",
        "older hosts still deliver to one address"
    );
    assert!(
        text.contains("Mail sent to 2 recipients") && text.contains("Every recipient is woken"),
        "{text}"
    );

    let text = run_recording(&mut core, json!({"to": "all", "msg": "team"}), &mut runtime);
    let payload = &runtime.topics[2].payload;
    assert_eq!(payload["audience"], "team", "{payload}");
    assert_eq!(payload["to"], "");
    assert!(
        payload.get("recipients").is_none(),
        "the Host expands the roster: {payload}"
    );
    assert!(
        text.contains("Mail sent to the team") && text.contains("action `reply`"),
        "{text}"
    );
}

/// A JSON-stringified array is unpacked (the leniency `send_multi` always
/// had), but nothing else is: a comma-joined scalar stays one address so the
/// recipient scope is never widened beyond what the caller spelled out.
#[test]
fn mailbox_send_unpacks_a_stringified_array_but_never_splits_on_commas() {
    let mut core = mailbox_test_core("send_stringified");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let text = run_recording(
        &mut core,
        json!({"to": "[\"id_a\",\"id_b\"]", "msg": "both"}),
        &mut runtime,
    );
    assert_eq!(
        sent_payload(&runtime)["recipients"],
        json!(["id_a", "id_b"]),
        "{text}"
    );

    // Comma scalar: exactly one address (the Host will refuse it as
    // unreachable); it must never fan out to id_a and id_b.
    let text = run_recording(
        &mut core,
        json!({"to": "id_a,id_b", "msg": "scoped"}),
        &mut runtime,
    );
    let payload = &runtime.topics[1].payload;
    assert_eq!(payload["audience"], "direct", "{payload}");
    assert_eq!(payload["to"], "id_a,id_b", "{payload}");
    assert!(payload.get("recipients").is_none(), "{payload}");
    assert!(!text.contains("2 recipients"), "{text}");

    for missing in [
        json!({"msg": "no address"}),
        json!({"action": "send", "msg": "no address"}),
        json!({"to": "", "msg": "blank"}),
        json!({"to": "[]", "msg": "empty list"}),
        json!({"to": [], "msg": "empty array"}),
    ] {
        let text = run(&mut core, missing.clone());
        assert!(text.contains("to_required"), "{missing} -> {text}");
    }

    // `all` is a team address only as a bare scalar. Inside an array — alone,
    // stringified, or beside an id — it is refused, and deduplication of
    // `id_all`/`all` can never promote the array to a team send.
    for mixed in [
        json!({"to": ["all"], "msg": "who?"}),
        json!({"to": "[\"all\"]", "msg": "who?"}),
        json!({"to": ["all", "id_a"], "msg": "who?"}),
        json!({"to": "[\"all\",\"id_a\"]", "msg": "who?"}),
        json!({"to": ["all", "id_all"], "msg": "who?"}),
        json!({"to": ["id_all", "all"], "msg": "who?"}),
    ] {
        let text = run(&mut core, mixed.clone());
        assert!(
            text.contains("to_invalid") && !text.contains("Mail sent"),
            "{mixed} -> {text}"
        );
    }
}

/// `all` on a Session without a team is refused by the Host with a reason;
/// the tool reports it as not sent instead of a delivery.
#[test]
fn mailbox_send_all_without_a_team_reports_the_host_refusal() {
    let mut core = mailbox_test_core("send_all_no_team");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: Some("this Agent is not in a team, so there is no one to send to".to_string()),
    };
    let text = run_recording(
        &mut core,
        json!({"to": "all", "msg": "anyone?"}),
        &mut runtime,
    );
    assert_eq!(sent_payload(&runtime)["audience"], "team");
    assert!(
        text.contains("Mail not sent") && text.contains("not in a team"),
        "{text}"
    );
    assert!(!text.contains("Mail sent"), "{text}");
}

/// The legacy action names keep their contract so older callers and the
/// emit_content schema keep working after the description stopped naming them.
#[test]
fn mailbox_send_keeps_the_legacy_action_names() {
    let mut core = mailbox_test_core("send_legacy");
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let team = run_recording(
        &mut core,
        json!({"action": "send_team", "msg": "ship it"}),
        &mut runtime,
    );
    assert_eq!(sent_payload(&runtime)["audience"], "team");
    assert!(team.contains("Mail sent to the team"), "{team}");

    let multi = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["id_a", "id_b"], "msg": "both"}),
        &mut runtime,
    );
    assert_eq!(runtime.topics[1].payload["audience"], "multi");
    assert!(multi.contains("Mail sent to 2 recipients"), "{multi}");

    // The legacy name promised an array of ids only: `["all"]` stays an
    // ordinary address there (the Host refuses it), never a team blast.
    let stray = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["all"], "msg": "legacy"}),
        &mut runtime,
    );
    let payload = &runtime.topics[2].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["to"], "all", "{payload}");
    assert!(!stray.contains("Mail sent to the team"), "{stray}");
    let stray = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["all", "id_a"], "msg": "legacy"}),
        &mut runtime,
    );
    let payload = &runtime.topics[3].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["recipients"], json!(["all", "id_a"]), "{payload}");
    assert!(!stray.contains("Mail sent to the team"), "{stray}");

    // Frozen v7 compatibility: the legacy name keeps the lenient list parser
    // with its comma split, so a comma scalar addresses both ids (audience
    // multi) exactly as the frozen binary did — only the new `send` is strict.
    let comma = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": "id_a,id_b", "msg": "legacy"}),
        &mut runtime,
    );
    let payload = &runtime.topics[4].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["recipients"], json!(["id_a", "id_b"]), "{payload}");
    assert!(comma.contains("Mail sent to 2 recipients"), "{comma}");

    // `["all", id]` under the legacy name: the id is delivered, `all` is an
    // ordinary address the Host refuses per recipient — a partial result, not
    // a whole-mail refusal and never a team blast (v7 behaviour).
    runtime.partial = true;
    let partial = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["all", "id_a"], "msg": "legacy"}),
        &mut runtime,
    );
    let payload = &runtime.topics[5].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["recipients"], json!(["all", "id_a"]), "{payload}");
    assert!(
        partial.contains("Mail partially sent") && partial.contains("all"),
        "{partial}"
    );
    assert!(!partial.contains("Mail sent to the team"), "{partial}");
    runtime.partial = false;

    // Frozen v7 compatibility: a bare single id string under the legacy name
    // is one id with audience multi (one mail id, one recipient).
    let bare = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": "id_a", "msg": "legacy"}),
        &mut runtime,
    );
    let payload = &runtime.topics[6].payload;
    assert_eq!(payload["audience"], "multi", "{payload}");
    assert_eq!(payload["to"], "id_a", "{payload}");
    assert!(payload.get("recipients").is_none(), "{payload}");
    assert!(
        bare.contains("1 recipients") || bare.contains("Mail sent"),
        "{bare}"
    );
    assert!(!bare.contains("Mail sent to the team"), "{bare}");

    // emit_content addresses mail through the same validator.
    let valid = |args: serde_json::Value| check_output_target(&core, &args);
    assert!(valid(json!({"to": "all"})).is_ok());
    assert!(valid(json!({"to": ["id_a", "id_b"]})).is_ok());
    assert!(valid(json!({"action": "send_team"})).is_ok());
    assert!(valid(json!({"action": "send", "msg": "x"})).is_err());
    assert!(valid(json!({"action": "send", "to": "x", "mail_id": "m1"})).is_err());
    // emit_content shares the classifier: send accepts all/ids, send_multi ids only.
    assert!(valid(json!({"action": "send", "to": ["all", "id_a"]})).is_err());
    assert!(
        valid(json!({"action": "send", "to": ["all"]})).is_err(),
        "array all is never a team address"
    );
    assert!(valid(json!({"action": "send", "to": "[\"all\"]"})).is_err());
    assert!(
        valid(json!({"action": "send_multi", "to": ["all"]})).is_ok(),
        "ids-only contract: all is an ordinary address"
    );
    // v7 preflight is restored verbatim for the legacy name: `to` must be a
    // nonempty array of nonblank ids. A bare string is rejected at preflight
    // exactly as v7 did (the direct mailbox tool never preflighted it, which
    // is why the frozen binary delivered a bare single id with audience multi).
    assert!(valid(json!({"action": "send_multi", "to": "id_a"})).is_err());
    assert!(valid(json!({"action": "send_multi", "to": "all"})).is_err());
    assert!(valid(json!({"action": "send_multi", "to": ["id_a", ""]})).is_err());
    assert!(valid(json!({"action": "send", "to": ["", " "]})).is_err());
}

#[test]
fn mailbox_reply_excludes_the_sender_under_either_address_spelling() {
    let mut core = mailbox_test_core("reply_self_spelling");
    // Own mailbox file says `id_self01`; the thread body spells it bare.
    let mut state = seeded_state(&core);
    state["mailbox_name"] = json!("id_self01");
    // The ledger peer and the body agree on the one other participant.
    state["entries"][1]["peer"] = json!("id_bbb0001");
    write_mailbox_json(&core, state);
    write_mem_mail_participants(
        &core,
        "m_new",
        "id_bbb0001",
        ["id_bbb0001", "self01", "id_self01"],
    );
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    let text = run_recording(
        &mut core,
        json!({"action": "reply", "mail_id": "m_new", "msg": "done"}),
        &mut runtime,
    );
    let payload = sent_payload(&runtime);
    assert_eq!(payload["to"], json!("id_bbb0001"), "{text}");
    assert!(
        !text.contains("2 recipients") && text.contains("1 recipients"),
        "the sender is excluded under either spelling: {text}"
    );
}

#[test]
fn mailbox_reply_to_own_group_mail_uses_addresses_not_the_display_summary() {
    let mut core = mailbox_test_core("reply_sent_group");
    let mut state = seeded_state(&core);
    state["entries"][2]["peer"] = json!("mb-ccc+2");
    write_mailbox_json(&core, state);
    write_mem_mail_participants(&core, "s_mid", "mb-self", ["mb-ccc", "mb-ddd", "mb-eee"]);
    let mut runtime = RecordingRuntime {
        partial: false,
        topics: Vec::new(),
        initially_read: false,
        error: None,
    };
    run_recording(
        &mut core,
        json!({"action": "reply", "mail_id": "s_mid", "msg": "update"}),
        &mut runtime,
    );
    assert_eq!(
        sent_payload(&runtime)["recipients"],
        json!(["mb-ccc", "mb-ddd", "mb-eee"])
    );
}

#[test]
fn mailbox_partial_result_is_not_hidden_by_a_fast_receipt() {
    let mut core = mailbox_test_core("partial_receipt");
    let mut runtime = RecordingRuntime {
        topics: Vec::new(),
        initially_read: true,
        error: None,
        partial: true,
    };
    let text = run_recording(
        &mut core,
        json!({"action": "send_multi", "to": ["id_reached", "id_unreachable"], "msg": "hello"}),
        &mut runtime,
    );
    assert!(
        text.contains("Mail partially sent")
            && text.contains("1 recipient(s) accepted")
            && text.contains("id_unreachable"),
        "{text}"
    );
    assert!(!text.contains("already consumed"), "{text}");
}
