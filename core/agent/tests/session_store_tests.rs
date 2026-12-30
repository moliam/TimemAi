use agent_core::session_store::{
    chat_history_prompt_format_hint, conversation_record_tier, new_stored_session,
    read_all_history_records, read_history_page_from_path, ChatHistoryEventKind, ChatHistoryRecord,
    ChatHistoryRole, ChatHistoryTier, SessionResumeNotice, SessionStore, StoredMailCard,
    StoredMailDirection, StoredMailParty, StoredMailStatus, StoredSessionProfile,
    StoredSessionState,
};

#[test]
fn legacy_context_compact_history_kind_reads_but_writes_context_compress() {
    let legacy = r#"{"type":"event","role":"system","turn_id":"turn_legacy","created_at_ms":1,"kind":"context_compact","content":"legacy"}"#;
    let decoded: ChatHistoryRecord = serde_json::from_str(legacy).unwrap();
    assert!(matches!(
        decoded,
        ChatHistoryRecord::Event {
            kind: ChatHistoryEventKind::ContextCompress,
            ..
        }
    ));
    let encoded = serde_json::to_string(&decoded).unwrap();
    assert!(encoded.contains(r#""kind":"context_compress""#));
    assert!(!encoded.contains("context_compact"));
}

#[test]
fn chat_history_message_command_id_round_trips_for_exactly_once_recovery() {
    let record = ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_1".to_string(),
        created_at_ms: 1,
        kind: Some("task".to_string()),
        command_id: Some("command_1".to_string()),
        delivery_state: None,
        mail_card: None,
        content: "run once".to_string(),
    };
    let encoded = serde_json::to_string(&record).unwrap();
    let decoded: ChatHistoryRecord = serde_json::from_str(&encoded).unwrap();
    assert!(matches!(
        decoded,
        ChatHistoryRecord::Message { command_id: Some(command_id), .. }
            if command_id == "command_1"
    ));
}
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl Deref for TestDir {
    type Target = PathBuf;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            if error.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!(
                    "failed to clean test directory {}: {error}",
                    self.0.display()
                );
            }
        }
    }
}

fn tmp_dir(name: &str) -> TestDir {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "timem_session_store_test_{}_{}_{}_{}",
        name,
        std::process::id(),
        now_ms(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TestDir(path)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

fn profile() -> StoredSessionProfile {
    StoredSessionProfile {
        model: "qwen-plus".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
    }
}

fn message(turn: usize) -> ChatHistoryRecord {
    ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: format!("turn_{turn}"),
        created_at_ms: turn as i64,
        kind: None,
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: format!("message {turn}"),
    }
}

#[test]
fn chat_history_records_round_trip_as_jsonl() {
    let root = tmp_dir("round_trip");
    let store = SessionStore::new(&root);
    let mut extra = BTreeMap::new();
    extra.insert("tool".to_string(), Value::String("run_bash".to_string()));
    extra.insert("cmd".to_string(), Value::String("printf ok".to_string()));
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 10,
            kind: None,
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "hello".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_1".to_string(),
            created_at_ms: 11,
            kind: ChatHistoryEventKind::ActionResult,
            content: "Action result: run_bash\nok".to_string(),
            extra,
        },
    ];

    for record in &records {
        store.append_history_record("session_a", record).unwrap();
    }

    let path = store.history_path_for_session("session_a");
    let loaded = read_all_history_records(&path).unwrap();
    assert_eq!(loaded, records);
    for line in fs::read_to_string(path).unwrap().lines() {
        serde_json::from_str::<ChatHistoryRecord>(line).unwrap();
    }
}

#[test]
fn temporary_retention_prunes_only_selected_old_events() {
    let root = tmp_dir("temporary_retention");
    let store = SessionStore::new(&root);
    let records = [
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "old_message".to_string(),
            created_at_ms: 1,
            kind: None,
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "old user message must remain".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old_action".to_string(),
            created_at_ms: 1,
            kind: ChatHistoryEventKind::Action,
            content: "expired action".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old_action_result".to_string(),
            created_at_ms: 2,
            kind: ChatHistoryEventKind::ActionResult,
            content: "expired action result".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old_compact".to_string(),
            created_at_ms: 3,
            kind: ChatHistoryEventKind::ContextCompress,
            content: "expired compact".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old_repair".to_string(),
            created_at_ms: 4,
            kind: ChatHistoryEventKind::Repair,
            content: "expired repair".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old_progress".to_string(),
            created_at_ms: 1,
            kind: ChatHistoryEventKind::Progress,
            content: "old durable progress remains".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "boundary_action".to_string(),
            created_at_ms: 100,
            kind: ChatHistoryEventKind::Action,
            content: "boundary remains".to_string(),
            extra: BTreeMap::new(),
        },
    ];
    for record in &records {
        store.append_history_record("session_a", record).unwrap();
    }
    let path = store.history_path_for_session("session_a");
    use std::io::Write as _;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap(),
        "not-json"
    )
    .unwrap();

    assert_eq!(
        store
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap(),
        4
    );
    assert_eq!(
        store
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap(),
        0,
        "repeating the same rolling cleanup must be idempotent"
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("old user message must remain"));
    assert!(text.contains("old durable progress remains"));
    assert!(text.contains("boundary remains"));
    assert!(
        text.contains("not-json"),
        "malformed evidence must be preserved"
    );
    assert!(!text.contains("expired action"));
    assert!(!text.contains("expired compact"));
    assert!(!text.contains("expired repair"));
}

#[test]
fn command_delivery_rows_parse_and_expire_as_temporary_events() {
    let root = tmp_dir("temporary_retention_command_delivery");
    let store = SessionStore::new(&root);
    let path = store.history_path_for_session("session_a");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Historic writer bug: the trailing duplicated `kind` key won during
    // deserialization, so those rows must decode into CommandDelivery.
    let legacy_row = r#"{"type":"event","role":"system","turn_id":"t1","created_at_ms":1,"kind":"runtime_notice","content":"Core accepted command.","command_id":"c1","delivery_state":"core_accepted","kind":"command_delivery"}"#;
    let structured = ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "t2".to_string(),
        created_at_ms: 2,
        kind: ChatHistoryEventKind::CommandDelivery,
        content: "Core accepted command.".to_string(),
        extra: BTreeMap::new(),
    };
    let encoded = serde_json::to_string(&structured).unwrap();
    assert!(
        encoded.contains(r#""kind":"command_delivery""#),
        "{encoded}"
    );
    assert_eq!(encoded.matches("\"kind\"").count(), 1, "no duplicated kind");

    store
        .append_history_record("session_a", &structured)
        .unwrap();
    store
        .append_history_record(
            "session_a",
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "m1".to_string(),
                created_at_ms: 1,
                kind: None,
                command_id: None,
                delivery_state: None,
                mail_card: None,
                content: "durable user message".to_string(),
            },
        )
        .unwrap();
    {
        use std::io::Write as _;
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap(),
            "{legacy_row}"
        )
        .unwrap();
    }

    let loaded = read_all_history_records(&path).unwrap();
    assert!(
        loaded.iter().any(|record| matches!(
            record,
            ChatHistoryRecord::Event {
                kind: ChatHistoryEventKind::CommandDelivery,
                ..
            }
        )),
        "the legacy duplicated-kind row decodes into CommandDelivery"
    );

    let removed = store
        .prune_temporary_history_events_before("session_a", 100)
        .unwrap();
    assert_eq!(
        removed, 2,
        "legacy duplicated-kind row and structured row both expire"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("durable user message"));
    assert!(!text.contains("command_delivery"));
}

#[test]
fn temporary_retention_serializes_with_concurrent_appends_without_losing_messages() {
    let root = tmp_dir("temporary_retention_concurrent_append");
    let store = SessionStore::new(&root);
    store
        .append_history_record(
            "session_a",
            &ChatHistoryRecord::Event {
                role: ChatHistoryRole::System,
                turn_id: "expired".to_string(),
                created_at_ms: 1,
                kind: ChatHistoryEventKind::Action,
                content: "expired action".to_string(),
                extra: BTreeMap::new(),
            },
        )
        .unwrap();

    let writer_store = store.clone();
    let writer = std::thread::spawn(move || {
        for index in 0..500 {
            writer_store
                .append_history_record(
                    "session_a",
                    &ChatHistoryRecord::Message {
                        role: ChatHistoryRole::User,
                        turn_id: format!("message-{index}"),
                        created_at_ms: 1,
                        kind: None,
                        command_id: None,
                        delivery_state: None,
                        mail_card: None,
                        content: format!("durable message {index}"),
                    },
                )
                .unwrap();
        }
    });
    for _ in 0..50 {
        store
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap();
    }
    writer.join().unwrap();
    store
        .prune_temporary_history_events_before("session_a", 100)
        .unwrap();

    let records = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert_eq!(records.len(), 500);
    assert!(records.iter().all(|record| matches!(
        record,
        ChatHistoryRecord::Message { content, .. } if content.starts_with("durable message ")
    )));
    let turn_ids = records
        .iter()
        .map(|record| record.turn_id().to_string())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        turn_ids.len(),
        500,
        "no concurrent append may be lost or duplicated"
    );
}

#[test]
fn prompt_format_hint_examples_are_generated_from_real_schema() {
    let path = PathBuf::from("/tmp/raw_chat_history.jsonl");
    let hint = chat_history_prompt_format_hint(&path);
    assert!(hint.contains("path: /tmp/raw_chat_history.jsonl"));
    assert!(hint.contains("format: JSONL, one record per line."));

    let example_lines = hint
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .collect::<Vec<_>>();
    assert_eq!(example_lines.len(), 2);
    for example in example_lines {
        let value = serde_json::from_str::<Value>(example).unwrap();
        assert!(value.get("type").is_some());
        assert!(value.get("role").is_some());
        assert!(value.get("turn_id").is_some());
        assert!(value.get("created_at_ms").is_some());
        assert!(value.get("content").is_some());
        serde_json::from_value::<ChatHistoryRecord>(value).unwrap();
    }
}

#[test]
fn chat_history_user_entry_kind_is_optional_and_round_trips() {
    let without_kind = ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_1".to_string(),
        created_at_ms: 10,
        kind: None,
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "plain task".to_string(),
    };
    let text = serde_json::to_string(&without_kind).unwrap();
    assert!(!text.contains("\"kind\""));

    let with_kind = ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_1".to_string(),
        created_at_ms: 11,
        kind: Some("supplement".to_string()),
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "extra instruction".to_string(),
    };
    let value = serde_json::to_value(&with_kind).unwrap();
    assert_eq!(value["kind"], "supplement");
    assert_eq!(
        serde_json::from_value::<ChatHistoryRecord>(value).unwrap(),
        with_kind
    );
}

fn mailbox_record(turn_id: &str, mail_id: &str, created_at_ms: i64) -> ChatHistoryRecord {
    ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: turn_id.to_string(),
        created_at_ms,
        kind: Some("mailbox".to_string()),
        command_id: None,
        delivery_state: None,
        mail_card: Some(StoredMailCard {
            version: 1,
            direction: StoredMailDirection::In,
            mail_id: mail_id.to_string(),
            sender: StoredMailParty {
                id: "sender_box".to_string(),
                name: Some("Sender Agent".to_string()),
                status: StoredMailStatus::Unknown,
            },
            recipients: vec![StoredMailParty {
                id: "reader_box".to_string(),
                name: None,
                status: StoredMailStatus::Accepted,
            }],
            opened_turn: false,
        }),
        content: "[mailbox] sender_box 发来 mail:\nsame body".to_string(),
    }
}

#[test]
fn mail_card_on_history_message_round_trips_and_old_lines_stay_cardless() {
    // A record written before the field existed has no `mail_card` key at all
    // and must read back as `None`: nothing is inferred from the body.
    let legacy_line = r#"{"type":"message","role":"user","turn_id":"turn_old","created_at_ms":1,"kind":"mailbox","content":"[mailbox] sender_box 发来 mail:\nold body"}"#;
    let legacy: ChatHistoryRecord = serde_json::from_str(legacy_line).unwrap();
    match &legacy {
        ChatHistoryRecord::Message { mail_card, .. } => assert!(mail_card.is_none()),
        other => panic!("unexpected record: {other:?}"),
    }

    let with_card = mailbox_record("turn_1", "mail_a", 10);
    let text = serde_json::to_string(&with_card).unwrap();
    assert!(text.contains("\"mail_card\""));
    assert!(text.contains("\"mail_id\":\"mail_a\""));
    // No copy of the body inside the card: the body lives in `content` only.
    assert_eq!(text.matches("same body").count(), 1);
    let value = serde_json::to_value(&with_card).unwrap();
    assert_eq!(
        serde_json::from_value::<ChatHistoryRecord>(value).unwrap(),
        with_card
    );

    // A mailbox entry the Host could not prove carries no card, and the key
    // is omitted so new lines stay byte-compatible with an older Host.
    let unproven = match with_card.clone() {
        ChatHistoryRecord::Message {
            role,
            turn_id,
            created_at_ms,
            kind,
            command_id,
            delivery_state,
            content,
            ..
        } => ChatHistoryRecord::Message {
            role,
            turn_id,
            created_at_ms,
            kind,
            command_id,
            delivery_state,
            mail_card: None,
            content,
        },
        other => panic!("unexpected record: {other:?}"),
    };
    assert!(!serde_json::to_string(&unproven)
        .unwrap()
        .contains("\"mail_card\""));

    // Party status and direction are snake_case on the wire; a missing status
    // is unknown, never accepted.
    let party: StoredMailParty = serde_json::from_value(serde_json::json!({ "id": "x" })).unwrap();
    assert_eq!(party.status, StoredMailStatus::Unknown);
    assert!(party.name.is_none());
    assert_eq!(
        serde_json::to_value(StoredMailDirection::Out).unwrap(),
        serde_json::json!("out")
    );
}

#[test]
fn opened_turn_is_absent_when_false_and_round_trips_when_true() {
    // Old record: the card has no `opened_turn` key. It reads as false, and
    // writing it back emits no key, so an older binary sees the shape it
    // already knows (byte-compatible round trip).
    let old_line = r#"{"type":"message","role":"user","turn_id":"turn_1","created_at_ms":10,"kind":"mailbox","mail_card":{"version":1,"direction":"in","mail_id":"mail_old","sender":{"id":"sender_box","name":"Sender Agent","status":"unknown"},"recipients":[{"id":"reader_box","status":"accepted"}]},"content":"[mailbox] sender_box 发来 mail:\nold body"}"#;
    let old: ChatHistoryRecord = serde_json::from_str(old_line).unwrap();
    let ChatHistoryRecord::Message {
        mail_card: Some(card),
        ..
    } = &old
    else {
        panic!("the old record still carries its card");
    };
    assert!(
        !card.opened_turn,
        "absent means false; nothing is inferred from the body or the kind"
    );
    assert_eq!(
        serde_json::to_string(&old).unwrap(),
        old_line,
        "false is never written back"
    );

    // A record the Host marked when the mail opened the Turn keeps the mark
    // through JSON and back.
    let mut opened = mailbox_record("turn_1", "mail_a", 10);
    if let ChatHistoryRecord::Message {
        mail_card: Some(card),
        ..
    } = &mut opened
    {
        card.opened_turn = true;
    }
    let text = serde_json::to_string(&opened).unwrap();
    assert!(text.contains("\"opened_turn\":true"), "{text}");
    let back: ChatHistoryRecord = serde_json::from_str(&text).unwrap();
    assert_eq!(back, opened);
}

#[test]
fn two_identical_mail_bodies_in_one_turn_are_told_apart_by_mail_id() {
    let root = tmp_dir("mail_card_same_turn");
    let store = SessionStore::new(&root);
    let records = vec![
        mailbox_record("turn_1", "mail_a", 10),
        mailbox_record("turn_1", "mail_b", 11),
    ];
    for record in &records {
        store.append_history_record("session_a", record).unwrap();
    }
    let path = store.history_path_for_session("session_a");
    let loaded = read_all_history_records(&path).unwrap();
    assert_eq!(loaded, records);
    let ids: Vec<String> = loaded
        .iter()
        .filter_map(|record| match record {
            ChatHistoryRecord::Message {
                mail_card: Some(card),
                ..
            } => Some(card.mail_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["mail_a".to_string(), "mail_b".to_string()]);
}

fn edit_history_record(topic: &str, key: &str, diff: &str) -> ChatHistoryRecord {
    let mut edits: Vec<_> = (0..4)
        .map(|i| {
            serde_json::json!({
                "path": format!("asset-{i}.js"), "op": "created", "diff": diff,
                "added_lines": 4, "removed_lines": 0, "truncated": false,
                "skip_reason": null, "size_bytes": diff.len()
            })
        })
        .collect();
    edits.push(serde_json::json!({
        "path": "small.rs", "op": "modified", "diff": "+small\n", "added_lines": 1,
        "removed_lines": 0, "truncated": false, "skip_reason": null, "size_bytes": 6
    }));
    ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "turn_1".into(),
        created_at_ms: 2,
        kind: if topic == "core.action" {
            ChatHistoryEventKind::Action
        } else {
            ChatHistoryEventKind::Progress
        },
        content: "detail".into(),
        extra: BTreeMap::from([
            ("source".into(), Value::from("core_topic")),
            (
                "payload".into(),
                serde_json::json!({
                    "topic": {"name": topic},
                    "payload": {"status": "completed", "action_id": "keep", (key): edits}
                }),
            ),
        ]),
    }
}

#[test]
fn turn_detail_pages_bound_edit_diffs_without_losing_records_or_raw_evidence() {
    let root = tmp_dir("large_edit_detail");
    let store = SessionStore::new(&root);
    // Only two complete diffs fit once JSON escapes are counted.
    let large = "文\n\"".repeat(110_000);
    let ordinary = edit_history_record("core.action", "edits", &"a".repeat(32_768));
    let action = edit_history_record("core.action", "edits", &large);
    let response = edit_history_record("core.model.response", "turn_edits", &large);
    let records = [ordinary, action, response, message(1)];
    for record in &records {
        store.append_history_record("session_a", record).unwrap();
    }
    let path = store.history_path_for_session("session_a");
    let raw = fs::read(&path).unwrap();
    for reader in [store, SessionStore::new(&root)] {
        for (offset, expected) in records.iter().enumerate() {
            let (page, next) = reader
                .read_turn_history_page("session_a", "turn_1", offset)
                .unwrap();
            assert_eq!(next, (offset + 1 < records.len()).then_some(offset + 1));
            assert_eq!(page.len(), 1);
            assert!(serde_json::to_vec(&page).unwrap().len() <= 2 * 1024 * 1024);
            if offset == 0 || offset == 3 {
                assert_eq!(&page[0], expected);
                continue;
            }
            let ChatHistoryRecord::Event { extra, .. } = &page[0] else {
                panic!("missing event")
            };
            let payload = &extra["payload"]["payload"];
            assert_eq!(payload["action_id"], "keep");
            let edits = payload[if offset == 1 { "edits" } else { "turn_edits" }]
                .as_array()
                .unwrap();
            assert_eq!(edits.len(), 5);
            for (i, row) in edits[..4].iter().enumerate() {
                assert_eq!(row["path"], format!("asset-{i}.js"));
                assert_eq!(row["added_lines"], 4);
                assert_eq!(row["op"], "created");
                assert_eq!(row["truncated"], i >= 2);
                if i < 2 {
                    assert!(row["diff"] == large);
                    assert!(row["skip_reason"].is_null());
                } else {
                    assert!(row["diff"].is_null());
                    assert_eq!(row["skip_reason"], "budget_exhausted");
                }
            }
            assert_eq!(edits[4]["diff"], "+small\n");
            assert_eq!(edits[4]["truncated"], false);
        }
    }
    assert_eq!(fs::read(&path).unwrap(), raw);
    assert_eq!(read_all_history_records(&path).unwrap(), records);
}

#[test]
fn turn_detail_counts_array_framing_and_keeps_the_next_record_whole() {
    const LIMIT: usize = 2 * 1024 * 1024;
    let root = tmp_dir("detail_framing");
    let store = SessionStore::new(&root);
    let mut first = message(1);
    let second = message(1);
    // Two JSONL lines fit exactly, but the JSON array needs one more byte.
    let padding = LIMIT - 2 - 2 * serde_json::to_vec(&first).unwrap().len();
    if let ChatHistoryRecord::Message { content, .. } = &mut first {
        content.push_str(&"x".repeat(padding));
    }
    for row in [&first, &second] {
        store.append_history_record("session_a", row).unwrap();
    }
    let (page, next) = store
        .read_turn_history_page("session_a", "turn_1", 0)
        .unwrap();
    assert_eq!(next, Some(1));
    assert!(page == [first]);
    let (tail, end) = store
        .read_turn_history_page("session_a", "turn_1", 1)
        .unwrap();
    assert_eq!(tail, [second]);
    assert_eq!(end, None);
}

#[test]
fn turn_detail_handles_legacy_combined_evidence_and_exact_wire_limit() {
    const LIMIT: usize = 2 * 1024 * 1024;
    let root = tmp_dir("detail_legacy");
    let store = SessionStore::new(&root);
    let mut action = edit_history_record("core.action", "edits", &"x".repeat(300_000));
    if let ChatHistoryRecord::Event { extra, .. } = &mut action {
        let payload = &mut extra.get_mut("payload").unwrap()["payload"];
        payload["turn_edits"] = payload["edits"].clone();
        payload["turn_edits"][0]["diff"] = Value::from("y".repeat(400_000));
        payload["turn_edits"][4]["diff"] = Value::Null;
        payload["turn_edits"][4]["skip_reason"] = Value::from("binary");
    }
    store.append_history_record("session_a", &action).unwrap();
    let (page, end) = store
        .read_turn_history_page("session_a", "turn_1", 0)
        .unwrap();
    assert_eq!(end, None);
    assert!(serde_json::to_vec(&page).unwrap().len() <= LIMIT);
    let ChatHistoryRecord::Event { extra, .. } = &page[0] else {
        panic!()
    };
    let payload = &extra["payload"]["payload"];
    assert_eq!(payload["turn_edits"][0]["skip_reason"], "budget_exhausted");
    assert_eq!(payload["turn_edits"][4]["skip_reason"], "binary");
    assert_eq!(payload["edits"][4]["diff"], "+small\n");
    assert!(payload["edits"][0]["diff"].is_string());

    let mut exact = edit_history_record("core.action", "edits", &"x".repeat(500_000));
    let pad = LIMIT - 2 - serde_json::to_vec(&exact).unwrap().len();
    for overflow in 0..=1 {
        if let ChatHistoryRecord::Event { content, .. } = &mut exact {
            content.push_str(&"x".repeat(if overflow == 0 { pad } else { 1 }));
        }
        let id = format!("edge_{overflow}");
        store.append_history_record(&id, &exact).unwrap();
        let (page, _) = store.read_turn_history_page(&id, "turn_1", 0).unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() <= LIMIT);
        assert_eq!(page[0] == exact, overflow == 0);
    }
}

#[test]
fn turn_detail_does_not_reinterpret_unrelated_payloads_as_file_edits() {
    let root = tmp_dir("detail_unrelated");
    let store = SessionStore::new(&root);
    for topic in ["core.action", "core.model.response"] {
        let mut event = edit_history_record(topic, "edits", &"x".repeat(550_000));
        if topic == "core.action" {
            let ChatHistoryRecord::Event { extra, .. } = &mut event else {
                panic!()
            };
            extra.insert("source".into(), Value::from("other"));
        }
        let id = topic.replace('.', "_");
        store.append_history_record(&id, &event).unwrap();
        assert_eq!(
            store.read_turn_history_page(&id, "turn_1", 0).unwrap_err(),
            "turn_history_record_too_large"
        );
    }
}

#[test]
fn turn_detail_rejects_oversize_when_edit_previews_cannot_bound_the_record() {
    let root = tmp_dir("oversize_non_diff");
    let store = SessionStore::new(&root);
    let mut action = edit_history_record("core.action", "edits", "small");
    if let ChatHistoryRecord::Event { content, .. } = &mut action {
        *content = "x".repeat(2 * 1024 * 1024);
    }
    store.append_history_record("session_a", &action).unwrap();
    assert_eq!(
        store
            .read_turn_history_page("session_a", "turn_1", 0)
            .unwrap_err(),
        "turn_history_record_too_large"
    );
}

#[test]
fn history_page_loads_latest_then_older_without_overlap() {
    let root = tmp_dir("paging");
    let store = SessionStore::new(&root);
    for index in 0..450 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }

    let latest = store.read_history_page("session_a", None, 200).unwrap();
    assert_eq!(latest.records.len(), 200);
    assert_eq!(latest.records.first().unwrap().turn_id(), "turn_250");
    assert_eq!(latest.records.last().unwrap().turn_id(), "turn_449");
    assert_eq!(latest.before_cursor.as_deref(), Some("250"));
    assert!(latest.has_more);

    let previous = store
        .read_history_page("session_a", latest.before_cursor.as_deref(), 200)
        .unwrap();
    assert_eq!(previous.records.len(), 200);
    assert_eq!(previous.records.first().unwrap().turn_id(), "turn_50");
    assert_eq!(previous.records.last().unwrap().turn_id(), "turn_249");
    assert_eq!(previous.before_cursor.as_deref(), Some("50"));
    assert!(previous.has_more);

    let oldest = store
        .read_history_page("session_a", previous.before_cursor.as_deref(), 200)
        .unwrap();
    assert_eq!(oldest.records.len(), 50);
    assert_eq!(oldest.records.first().unwrap().turn_id(), "turn_0");
    assert_eq!(oldest.records.last().unwrap().turn_id(), "turn_49");
    assert!(oldest.before_cursor.is_none());
    assert!(!oldest.has_more);
}

#[test]
fn history_page_ending_at_turn_loads_a_window_around_an_old_turn_without_paging_from_the_tail() {
    // Restored sessions only carry the newest turns; a chat-library jump to a
    // Turn far back in history must load one page that ends at that Turn,
    // shaped exactly like a cursor page so the client merges it the same way.
    let root = tmp_dir("turn_window");
    let store = SessionStore::new(&root);
    for index in 0..450 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }

    let window = store
        .read_history_page_ending_at_turn("session_a", "turn_100", 3)
        .unwrap()
        .expect("turn_100 exists");
    assert_eq!(
        window
            .records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        vec!["turn_98", "turn_99", "turn_100"]
    );
    assert_eq!(window.before_cursor.as_deref(), Some("98"));
    assert!(window.has_more);

    // The newest Turn yields the same page as the tail read.
    let newest = store
        .read_history_page_ending_at_turn("session_a", "turn_449", 2)
        .unwrap()
        .unwrap();
    let tail = store.read_history_page("session_a", None, 2).unwrap();
    assert_eq!(newest.records, tail.records);
    assert_eq!(newest.before_cursor, tail.before_cursor);
    assert_eq!(newest.has_more, tail.has_more);

    // The oldest Turn: nothing before it.
    let oldest = store
        .read_history_page_ending_at_turn("session_a", "turn_0", 3)
        .unwrap()
        .unwrap();
    assert_eq!(oldest.records.len(), 1);
    assert!(oldest.before_cursor.is_none());
    assert!(!oldest.has_more);

    // Unknown Turn (deleted/rotated content) is a miss, not an empty page.
    assert!(store
        .read_history_page_ending_at_turn("session_a", "turn_missing", 3)
        .unwrap()
        .is_none());
    assert!(store
        .read_history_page_ending_at_turn("session_without_history", "turn_1", 3)
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .read_history_page_ending_at_turn("../escape", "turn_1", 3)
            .unwrap_err(),
        "session_id_invalid"
    );
}

#[test]
fn indexed_history_pages_match_the_uncached_reader_and_refresh_after_append() {
    let root = tmp_dir("indexed_history");
    let store = SessionStore::new(&root);
    for index in 0..215 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }
    let path = store.history_path_for_session("session_a");

    let indexed_latest = store.read_history_page("session_a", None, 20).unwrap();
    let uncached_latest = read_history_page_from_path(&path, None, 20).unwrap();
    assert_eq!(indexed_latest, uncached_latest);

    let indexed_previous = store
        .read_history_page("session_a", indexed_latest.before_cursor.as_deref(), 20)
        .unwrap();
    let uncached_previous =
        read_history_page_from_path(&path, uncached_latest.before_cursor.as_deref(), 20).unwrap();
    assert_eq!(indexed_previous, uncached_previous);

    for index in 215..225 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }
    let refreshed = store.read_history_page("session_a", None, 20).unwrap();
    assert_eq!(refreshed.records.first().unwrap().turn_id(), "turn_205");
    assert_eq!(refreshed.records.last().unwrap().turn_id(), "turn_224");
}

#[test]
fn indexed_history_reader_treats_a_missing_history_file_as_empty() {
    let root = tmp_dir("missing_indexed_history");
    let store = SessionStore::new(&root);

    let page = store
        .read_history_page("session_without_history", None, 200)
        .unwrap();

    assert!(page.records.is_empty());
    assert!(page.before_cursor.is_none());
    assert!(!page.has_more);
}

#[test]
fn indexed_history_reader_pages_a_large_session_without_losing_turn_order() {
    let root = tmp_dir("large_indexed_history");
    let store = SessionStore::new(&root);
    let path = store.history_path_for_session("session_a");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut history = String::new();
    for index in 0..5_000 {
        history.push_str(&serde_json::to_string(&message(index)).unwrap());
        history.push('\n');
    }
    fs::write(path, history).unwrap();

    let latest = store.read_history_page("session_a", None, 200).unwrap();
    assert_eq!(latest.records.len(), 200);
    assert_eq!(latest.records.first().unwrap().turn_id(), "turn_4800");
    assert_eq!(latest.records.last().unwrap().turn_id(), "turn_4999");
    assert_eq!(latest.before_cursor.as_deref(), Some("4800"));

    let previous = store
        .read_history_page("session_a", latest.before_cursor.as_deref(), 200)
        .unwrap();
    assert_eq!(previous.records.len(), 200);
    assert_eq!(previous.records.first().unwrap().turn_id(), "turn_4600");
    assert_eq!(previous.records.last().unwrap().turn_id(), "turn_4799");
    assert_eq!(previous.before_cursor.as_deref(), Some("4600"));
}

#[test]
fn history_readers_skip_malformed_jsonl_lines() {
    let root = tmp_dir("malformed_history");
    let store = SessionStore::new(&root);
    let path = store.history_path_for_session("session_a");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let valid_1 = serde_json::to_string(&message(1)).unwrap();
    let valid_2 = serde_json::to_string(&message(2)).unwrap();
    fs::write(&path, format!("{valid_1}\n{{not valid json\n\n{valid_2}\n")).unwrap();

    let records = read_all_history_records(&path).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].turn_id(), "turn_1");
    assert_eq!(records[1].turn_id(), "turn_2");
}

#[test]
fn history_page_cursor_counts_valid_records_when_bad_lines_exist() {
    let root = tmp_dir("malformed_history_paging");
    let store = SessionStore::new(&root);
    let path = store.history_path_for_session("session_a");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut lines = Vec::new();
    for index in 0..5 {
        lines.push(serde_json::to_string(&message(index)).unwrap());
        if index == 1 || index == 3 {
            lines.push("not-json".to_string());
        }
    }
    fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();

    let latest = store.read_history_page("session_a", None, 2).unwrap();
    assert_eq!(
        latest
            .records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        vec!["turn_3", "turn_4"]
    );
    assert_eq!(latest.before_cursor.as_deref(), Some("3"));
    assert!(latest.has_more);

    let previous = store
        .read_history_page("session_a", latest.before_cursor.as_deref(), 2)
        .unwrap();
    assert_eq!(
        previous
            .records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        vec!["turn_1", "turn_2"]
    );
    assert_eq!(previous.before_cursor.as_deref(), Some("1"));
    assert!(previous.has_more);
}

#[test]
fn history_pages_never_restore_a_supplement_without_its_turn_task() {
    let root = tmp_dir("turn_aligned_paging");
    let store = SessionStore::new(&root);
    let session_id = "session_a";
    let records = [
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_long".to_string(),
            created_at_ms: 1,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "original milestone request".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_long".to_string(),
            created_at_ms: 2,
            kind: ChatHistoryEventKind::Action,
            content: "first action".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_long".to_string(),
            created_at_ms: 3,
            kind: Some("supplement".to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "还有一个 tar_log，下面是 clp 压缩的日志".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_long".to_string(),
            created_at_ms: 4,
            kind: ChatHistoryEventKind::ActionResult,
            content: "action result".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_latest".to_string(),
            created_at_ms: 5,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "latest task".to_string(),
        },
    ];
    for record in &records {
        store.append_history_record(session_id, record).unwrap();
    }

    let latest = store.read_history_page(session_id, None, 1).unwrap();
    assert_eq!(latest.records.len(), 1);
    assert_eq!(latest.records[0].turn_id(), "turn_latest");
    assert_eq!(latest.before_cursor.as_deref(), Some("4"));

    let previous = store
        .read_history_page(session_id, latest.before_cursor.as_deref(), 1)
        .unwrap();
    assert_eq!(previous.records.len(), 4);
    assert!(previous
        .records
        .iter()
        .any(|record| matches!(record, ChatHistoryRecord::Message { kind: Some(kind), content, .. } if kind == "task" && content == "original milestone request")));
    assert!(previous
        .records
        .iter()
        .any(|record| matches!(record, ChatHistoryRecord::Message { kind: Some(kind), content, .. } if kind == "supplement" && content.contains("tar_log"))));
    assert!(previous.before_cursor.is_none());
}

#[test]
fn history_page_limit_counts_complete_turns_instead_of_records() {
    let root = tmp_dir("turn_count_paging");
    let store = SessionStore::new(&root);
    for turn in 0..5 {
        for record in 0..40 {
            store
                .append_history_record(
                    "session_a",
                    &ChatHistoryRecord::Event {
                        role: ChatHistoryRole::System,
                        turn_id: format!("turn_{turn}"),
                        created_at_ms: (turn * 40 + record) as i64,
                        kind: ChatHistoryEventKind::Action,
                        content: format!("action {record}"),
                        extra: BTreeMap::new(),
                    },
                )
                .unwrap();
        }
    }

    let latest = store.read_history_page("session_a", None, 3).unwrap();
    let turn_ids = latest
        .records
        .iter()
        .map(ChatHistoryRecord::turn_id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        turn_ids,
        ["turn_2", "turn_3", "turn_4"].into_iter().collect()
    );
    assert_eq!(latest.records.len(), 120);
    assert_eq!(latest.before_cursor.as_deref(), Some("80"));
    assert!(latest.has_more);
}

#[test]
fn legacy_approval_claim_is_scoped_to_a_mem_and_requires_an_exact_marker() {
    use agent_core::session_store::is_explicit_legacy_ask;
    let root = tmp_dir("legacy_approval_notice");
    let shared = SessionStore::new(root.join("shared"));
    for value in ["", "approve", "never", "ask me"] {
        assert!(!shared
            .claim_legacy_bash_approval_notice(is_explicit_legacy_ask(value))
            .unwrap());
    }
    assert!(!shared.root().join(".legacy-bash-approval-retired").exists());
    assert!(shared
        .claim_legacy_bash_approval_notice(is_explicit_legacy_ask("  aSk\n"))
        .unwrap());
    assert!(!SessionStore::new(shared.root())
        .claim_legacy_bash_approval_notice(true)
        .unwrap());
    let other = SessionStore::new(root.join("other"));
    assert!(other.claim_legacy_bash_approval_notice(true).unwrap());
    let marker = other.root().join(".legacy-bash-approval-retired");
    fs::write(&marker, b"0\n").unwrap();
    assert!(other.claim_legacy_bash_approval_notice(true).is_err());
    assert_eq!(fs::read(marker).unwrap(), b"0\n");
}

#[test]
fn legacy_approval_migration_preserves_unrelated_metadata_and_work_off() {
    use agent_core::session_store::LEGACY_BASH_APPROVAL_ENV as BASH;
    let root = tmp_dir("legacy_approval_migration");
    let store = SessionStore::new(&root);
    let mut row = new_stored_session(
        "retiredfixture",
        "Agent",
        "/tmp/project",
        profile(),
        store.history_path_for_session("retiredfixture"),
    );
    row.env = BTreeMap::from([
        (BASH.into(), "ASK".into()),
        ("TIMEM_WORK_INSTRUCTIONS".into(), "ask".into()),
        ("UNRELATED".into(), "kept".into()),
    ]);
    row.env_overrides = Some(BTreeMap::from([
        (BASH.into(), "approve".into()),
        ("TIMEM_WORK_INSTRUCTIONS".into(), "off".into()),
    ]));
    let modified_at = row.updated_at_ms;
    store.upsert_session(&row).unwrap();
    let path = store.metadata_path_for_session(&row.session_id);
    let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["future_field"] = serde_json::json!({ "values": [1, 2] });
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(row.has_legacy_bash_ask());
    store
        .migrate_retired_startup_settings(&mut row, false)
        .unwrap();
    assert_eq!(row.env[BASH], "ASK");
    assert_eq!(row.env["TIMEM_WORK_INSTRUCTIONS"], "silent");
    assert_eq!(
        row.env_overrides.as_ref().unwrap()["TIMEM_WORK_INSTRUCTIONS"],
        "off"
    );
    assert!(!row.env_overrides.as_ref().unwrap().contains_key(BASH));
    store
        .migrate_retired_startup_settings(&mut row, true)
        .unwrap();
    assert!(!row.has_legacy_bash_ask());
    assert!(!row.env.contains_key(BASH));
    assert_eq!(row.env["UNRELATED"], "kept");
    assert_eq!(row.updated_at_ms, modified_at);
    let after: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(after["future_field"], raw["future_field"]);
    assert_eq!(store.load_session(&row.session_id).unwrap(), Some(row));
}

#[test]
fn stored_sessions_are_host_agnostic_and_sorted_by_recent_update() {
    let root = tmp_dir("stored_sessions");
    let store = SessionStore::new(&root);
    let mut first = new_stored_session(
        "session_web",
        "Project work",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_web"),
    );
    first.updated_at_ms = 10;
    first.mcp_server_ids = vec!["github".to_string(), "filesystem".to_string()];
    let mut second = new_stored_session(
        "session_shell",
        "Shell follow-up",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_shell"),
    );
    second.updated_at_ms = 20;
    second.state = StoredSessionState::Interrupted;

    store.upsert_session(&first).unwrap();
    store.upsert_session(&second).unwrap();
    first.display_name = "Renamed project work".to_string();
    first.updated_at_ms = 30;
    store.upsert_session(&first).unwrap();

    let sessions = store.list_sessions().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].session_id, "session_web");
    assert_eq!(sessions[0].display_name, "Renamed project work");
    assert_eq!(sessions[0].mcp_server_ids, vec!["github", "filesystem"]);
    assert_eq!(sessions[1].session_id, "session_shell");
    assert_eq!(sessions[1].state, StoredSessionState::Interrupted);
}

#[test]
fn legacy_session_without_mcp_selection_field_keeps_its_own_selection() {
    let root = tmp_dir("legacy_mcp_selection");
    let store = SessionStore::new(&root);
    let mut session = new_stored_session(
        "session_new",
        "Follows default",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_new"),
    );
    session.mcp_server_ids = vec!["preset".to_string()];
    store.upsert_session(&session).unwrap();
    let metadata = store.metadata_path_for_session("session_new");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    assert_eq!(json["mcp_selection_customized"], false);
    // A file written before the default layer existed has no such field.
    json.as_object_mut()
        .unwrap()
        .remove("mcp_selection_customized");
    fs::write(&metadata, serde_json::to_vec(&json).unwrap()).unwrap();

    let restored = store.load_session("session_new").unwrap().unwrap();
    assert_eq!(restored.mcp_server_ids, vec!["preset"]);
    assert!(
        restored.mcp_selection_customized,
        "a Session that never followed a default is not adopted by it later"
    );

    assert!(
        !new_stored_session(
            "session_fresh",
            "Fresh",
            "/tmp/project",
            profile(),
            store.history_path_for_session("session_fresh"),
        )
        .mcp_selection_customized
    );
}

#[test]
fn resilient_session_index_load_preserves_valid_records_and_backs_up_corruption() {
    let root = tmp_dir("resilient_corrupt_index");
    let store = SessionStore::new(&root);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();
    let valid = new_stored_session(
        "session_valid",
        "Recovered",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_valid"),
    );
    let valid_line = serde_json::to_string(&valid).unwrap();
    let original = format!("{valid_line}\ntruncated-json\n");
    std::fs::write(store.index_path(), &original).unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert!(recovery.repaired());
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(recovery.sessions, vec![valid]);
    let backup = recovery.backup_path.unwrap();
    assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
    assert_eq!(store.list_sessions().unwrap().len(), 1);
}

#[test]
fn resilient_session_index_load_quarantines_non_utf8_records() {
    let root = tmp_dir("resilient_non_utf8_index");
    let store = SessionStore::new(&root);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();
    let original = [b'{', 0xff, b'}', b'\n'];
    std::fs::write(store.index_path(), original).unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert!(recovery.sessions.is_empty());
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(
        std::fs::read(recovery.backup_path.unwrap()).unwrap(),
        original
    );
}

#[test]
fn resilient_session_index_load_bounds_oversized_records_and_keeps_following_sessions() {
    let root = tmp_dir("resilient_oversized_index");
    let store = SessionStore::new(&root);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();
    let valid = new_stored_session(
        "session_after_large_record",
        "Recovered after oversized record",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_after_large_record"),
    );
    let valid_line = serde_json::to_string(&valid).unwrap();
    let mut original = vec![b'x'; 1024 * 1024 + 100];
    original.push(b'\n');
    original.extend_from_slice(valid_line.as_bytes());
    original.push(b'\n');
    std::fs::write(store.index_path(), &original).unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(recovery.sessions, vec![valid]);
    assert_eq!(
        std::fs::read(recovery.backup_path.unwrap()).unwrap(),
        original
    );
}

#[test]
fn resilient_session_index_deduplicates_ids_by_latest_update_and_is_idempotent() {
    let root = tmp_dir("resilient_duplicate_ids");
    let store = SessionStore::new(&root);
    fs::create_dir_all(store.sessions_dir()).unwrap();
    let mut older = new_stored_session(
        "session_duplicate",
        "Older",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_duplicate"),
    );
    older.updated_at_ms = 10;
    let mut newer = older.clone();
    newer.display_name = "Newer".to_string();
    newer.updated_at_ms = 20;
    let original = format!(
        "{}\n{}\n",
        serde_json::to_string(&older).unwrap(),
        serde_json::to_string(&newer).unwrap()
    );
    fs::write(store.index_path(), &original).unwrap();

    let first = store.list_sessions_resilient().unwrap();
    assert_eq!(first.invalid_records, 1);
    assert_eq!(first.sessions, vec![newer.clone()]);
    let backup = first.backup_path.unwrap();
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    assert!(!store.index_path().with_extension("jsonl.tmp").exists());

    let second = store.list_sessions_resilient().unwrap();
    assert_eq!(second.invalid_records, 0);
    assert!(second.backup_path.is_none());
    assert_eq!(second.sessions, vec![newer]);
}

#[test]
fn resilient_session_index_load_quarantines_fully_corrupt_index_before_reset() {
    let root = tmp_dir("resilient_fully_corrupt_index");
    let store = SessionStore::new(&root);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();
    std::fs::write(store.index_path(), b"not-json\n").unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert!(recovery.sessions.is_empty());
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(
        std::fs::read(recovery.backup_path.unwrap()).unwrap(),
        b"not-json\n"
    );
    assert!(store.list_sessions().unwrap().is_empty());
}

#[test]
fn concurrent_session_store_instances_never_expose_partial_or_lose_index_records() {
    const WRITERS: usize = 4;
    const UPDATES: usize = 12;
    let root = tmp_dir("concurrent_index");
    let barrier = Arc::new(Barrier::new(WRITERS + 1));
    let mut workers = Vec::new();

    for ordinal in 0..WRITERS {
        let root = root.to_path_buf();
        let barrier = barrier.clone();
        workers.push(std::thread::spawn(move || {
            let store = SessionStore::new(&root);
            barrier.wait();
            for update in 0..UPDATES {
                let mut session = new_stored_session(
                    format!("session_{ordinal}"),
                    format!("Session {ordinal} update {update}"),
                    "/tmp/project",
                    profile(),
                    store.history_path_for_session(&format!("session_{ordinal}")),
                );
                session.updated_at_ms = (update * WRITERS + ordinal) as i64;
                store.upsert_session(&session).unwrap();
                assert!(store.list_sessions().is_ok());
            }
        }));
    }

    barrier.wait();
    for worker in workers {
        worker.join().unwrap();
    }

    let sessions = SessionStore::new(&root).list_sessions().unwrap();
    assert_eq!(sessions.len(), WRITERS);
    for ordinal in 0..WRITERS {
        let session = sessions
            .iter()
            .find(|session| session.session_id == format!("session_{ordinal}"))
            .unwrap();
        assert_eq!(
            session.display_name,
            format!("Session {ordinal} update {}", UPDATES - 1)
        );
    }
}

#[test]
fn legacy_index_migrates_to_session_scoped_metadata_files() {
    let root = tmp_dir("session_metadata_v2_migration");
    let store = SessionStore::new(&root);
    fs::create_dir_all(store.sessions_dir()).unwrap();
    let first = new_stored_session(
        "session_first",
        "First",
        "/tmp/project-a",
        profile(),
        store.history_path_for_session("session_first"),
    );
    let second = new_stored_session(
        "session_second",
        "Second",
        "/tmp/project-b",
        profile(),
        store.history_path_for_session("session_second"),
    );
    fs::write(
        store.index_path(),
        format!(
            "{}\n{}\n",
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        ),
    )
    .unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert_eq!(recovery.sessions.len(), 2);
    assert!(store.layout_marker_path().is_file());
    assert!(!store.index_path().exists());
    assert!(store.sessions_dir().join("index.v1.jsonl").is_file());
    assert!(store.metadata_path_for_session("session_first").is_file());
    assert!(store.metadata_path_for_session("session_second").is_file());
    assert_eq!(store.load_session("session_first").unwrap(), Some(first));
    assert_eq!(store.load_session("session_second").unwrap(), Some(second));
}

#[test]
fn deleting_a_session_removes_its_index_entry_and_persisted_data() {
    let root = tmp_dir("delete_session");
    let store = SessionStore::new(&root);
    let session = new_stored_session(
        "session_delete",
        "Delete me",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_delete"),
    );
    store.upsert_session(&session).unwrap();
    store
        .append_history_record("session_delete", &message(1))
        .unwrap();
    let session_dir = store
        .history_path_for_session("session_delete")
        .parent()
        .unwrap()
        .to_path_buf();

    store.delete_session("session_delete").unwrap();

    assert!(store.load_session("session_delete").unwrap().is_none());
    assert!(!session_dir.exists());
    assert_eq!(
        store.delete_session("session_delete").unwrap_err(),
        "session_not_found"
    );
}

#[test]
fn deleting_one_history_message_rewrites_raw_chat_and_preserves_other_records() {
    let root = tmp_dir("delete_history_message");
    let store = SessionStore::new(&root);
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 1,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "keep first user entry".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 2,
            kind: Some("supplement".to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "delete second user entry".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_1".to_string(),
            created_at_ms: 3,
            kind: ChatHistoryEventKind::Progress,
            content: "keep event".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::Assistant,
            turn_id: "turn_1".to_string(),
            created_at_ms: 4,
            kind: None,
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: "keep assistant".to_string(),
        },
    ];
    for record in &records {
        store.append_history_record("session_a", record).unwrap();
    }

    let deleted = store
        .delete_history_message("session_a", "turn_1", ChatHistoryRole::User, 1)
        .unwrap();
    assert!(matches!(
        deleted,
        ChatHistoryRecord::Message { content, .. } if content == "delete second user entry"
    ));
    let remaining = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert_eq!(
        remaining,
        vec![records[0].clone(), records[2].clone(), records[3].clone()]
    );
    assert_eq!(
        store
            .delete_history_message("session_a", "turn_1", ChatHistoryRole::User, 1)
            .unwrap_err(),
        "chat_message_not_found"
    );
}

#[cfg(unix)]
#[test]
fn session_index_permissions_protect_cached_environment() {
    use std::os::unix::fs::PermissionsExt;

    let root = tmp_dir("session_env_permissions");
    let store = SessionStore::new(&root);
    let mut session = new_stored_session(
        "session_secure",
        "Secure session",
        "/tmp/project",
        profile(),
        store.history_path_for_session("session_secure"),
    );
    session
        .env
        .insert("TIMEM_API_KEY".to_string(), "local-secret".to_string());

    store.upsert_session(&session).unwrap();

    let directory_mode = std::fs::metadata(store.sessions_dir())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let index_mode = std::fs::metadata(store.metadata_path_for_session("session_secure"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(directory_mode, 0o700);
    assert_eq!(index_mode, 0o600);
    assert_eq!(
        store
            .load_session("session_secure")
            .unwrap()
            .unwrap()
            .env
            .get("TIMEM_API_KEY")
            .map(String::as_str),
        Some("local-secret")
    );
}

#[test]
fn resume_notice_references_history_format_without_web_specific_language() {
    let notice = SessionResumeNotice {
        history_path: PathBuf::from("/tmp/session/raw_chat_history.jsonl"),
        current_dir: PathBuf::from("/work/project"),
        restarted_at: "2026-09-27 09:00:00".to_string(),
        previous_active_memo: None,
    };
    let rendered = notice.render();
    assert!(rendered.starts_with("Runtime restarted at 2026-09-27 09:00:00 (local time)."));
    assert!(!rendered.contains("## RUNTIME"));
    assert!(!rendered.contains("<RUNTIME>"));
    assert!(rendered.contains("Previous runtime/job state may be stale."));
    assert!(rendered.contains("If the user asks to continue or recover prior work"));
    assert!(rendered.contains("first inspect this Session's recent history below"));
    assert!(rendered.contains("use raw_chat search when more transcript context is needed"));
    assert!(rendered.contains("scratch search/read when a prior checkpoint may exist"));
    assert!(rendered.contains("verify the current cwd, files, and processes"));
    assert!(!rendered.contains("Previous audit chat history's runtime info are valid."));
    assert!(!rendered
        .contains("This session was restored and may not include the full previous context."));
    assert!(rendered.contains("path: /tmp/session/raw_chat_history.jsonl"));
    assert!(rendered.contains("format: JSONL, one record per line."));
    assert!(!rendered.contains("Do not assume the whole previous context is loaded."));
    assert!(!rendered.contains("Read this file only when needed for the current task."));
    assert!(!rendered.contains("Try to use efficient tools such as tail, rg, jq"));
    assert!(!rendered.contains("instead of a huge cat"));
    assert!(rendered.contains("Current cwd: /work/project"));
    assert!(!rendered.to_lowercase().contains("web"));
}

#[test]
fn resilient_metadata_load_quarantines_only_corrupt_session_and_keeps_healthy_sessions() {
    let root = tmp_dir("resilient_corrupt_metadata");
    let store = SessionStore::new(&root);
    let healthy = new_stored_session(
        "session_healthy",
        "Healthy",
        "/tmp/project-healthy",
        profile(),
        store.history_path_for_session("session_healthy"),
    );
    let corrupt = new_stored_session(
        "session_corrupt",
        "Corrupt",
        "/tmp/project-corrupt",
        profile(),
        store.history_path_for_session("session_corrupt"),
    );
    store.upsert_session(&healthy).unwrap();
    store.upsert_session(&corrupt).unwrap();
    fs::write(
        store.metadata_path_for_session("session_corrupt"),
        b"{truncated-json",
    )
    .unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert_eq!(recovery.sessions, vec![healthy.clone()]);
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(recovery.backup_paths.len(), 1);
    assert_eq!(recovery.backup_path, recovery.backup_paths.first().cloned());
    assert_eq!(
        fs::read(&recovery.backup_paths[0]).unwrap(),
        b"{truncated-json"
    );
    assert!(!store.metadata_path_for_session("session_corrupt").exists());
    assert_eq!(
        store.load_session("session_healthy").unwrap(),
        Some(healthy)
    );

    let second = store.list_sessions_resilient().unwrap();
    assert_eq!(second.invalid_records, 0);
    assert!(second.backup_paths.is_empty());
}

#[test]
fn resilient_metadata_load_quarantines_id_mismatch_without_hiding_other_sessions() {
    let root = tmp_dir("resilient_metadata_id_mismatch");
    let store = SessionStore::new(&root);
    let healthy = new_stored_session(
        "session_healthy",
        "Healthy",
        "/tmp/project-healthy",
        profile(),
        store.history_path_for_session("session_healthy"),
    );
    let mut mismatched = new_stored_session(
        "session_expected",
        "Mismatched",
        "/tmp/project-mismatch",
        profile(),
        store.history_path_for_session("session_expected"),
    );
    store.upsert_session(&healthy).unwrap();
    store.upsert_session(&mismatched).unwrap();
    mismatched.session_id = "session_other".to_string();
    fs::write(
        store.metadata_path_for_session("session_expected"),
        serde_json::to_vec_pretty(&mismatched).unwrap(),
    )
    .unwrap();

    let recovery = store.list_sessions_resilient().unwrap();
    assert_eq!(recovery.sessions, vec![healthy]);
    assert_eq!(recovery.invalid_records, 1);
    assert_eq!(recovery.backup_paths.len(), 1);
    assert!(recovery.backup_paths[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .contains("session-metadata-corrupt-backup"));
}

#[test]
fn conversation_capacity_prunes_complete_oldest_turns() {
    let root = tmp_dir("conversation_capacity_complete_turns");
    let store = SessionStore::new(&root);
    for (turn_id, role, content) in [
        ("turn_old", ChatHistoryRole::User, "old user"),
        ("turn_old", ChatHistoryRole::Assistant, "old assistant"),
        ("turn_new", ChatHistoryRole::User, "new user"),
        ("turn_new", ChatHistoryRole::Assistant, "new assistant"),
    ] {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role,
                    turn_id: turn_id.to_string(),
                    created_at_ms: 1,
                    kind: None,
                    command_id: None,
                    delivery_state: None,
                    mail_card: None,
                    content: content.to_string(),
                },
            )
            .unwrap();
    }

    assert!(store.prune_oldest_history_turns("session_a", 1).unwrap() > 1);
    let retained = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert_eq!(retained.len(), 2);
    assert!(retained.iter().all(|record| record.turn_id() == "turn_new"));
}

#[test]
fn block_ordered_pruning_reports_oldest_block_and_prunes_before_cutoff() {
    let root = tmp_dir("conversation_block_ordered_prune");
    let store = SessionStore::new(&root);
    for (turn_id, created_at_ms, content) in [
        ("turn_old", 1_000_i64, "old"),
        ("turn_mid", 2_000_i64, "mid"),
        ("turn_new", 3_000_i64, "new"),
    ] {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::User,
                    turn_id: turn_id.to_string(),
                    created_at_ms,
                    kind: None,
                    command_id: None,
                    delivery_state: None,
                    mail_card: None,
                    content: content.to_string(),
                },
            )
            .unwrap();
    }

    assert_eq!(
        store.oldest_history_turn_ms("session_a").unwrap(),
        Some(1_000)
    );
    assert!(
        store
            .prune_history_turns_before("session_a", 3_000)
            .unwrap()
            > 0
    );
    let retained = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].turn_id(), "turn_new");
    assert_eq!(
        store.oldest_history_turn_ms("session_a").unwrap(),
        Some(3_000)
    );
    assert_eq!(
        store
            .prune_history_turns_before("session_a", 3_000)
            .unwrap(),
        0,
        "blocks at the cutoff are retained"
    );
}

#[test]
fn temporary_retention_summary_survives_store_restart_and_tracks_appends() {
    let root = tmp_dir("temporary_retention_persisted_summary");
    let store = SessionStore::new(&root);
    store
        .append_history_record("session_a", &message(1))
        .unwrap();
    let history = store.history_path_for_session("session_a");
    let summary = history.with_file_name("raw_chat_history.retention.json");
    assert!(summary.exists());

    assert_eq!(
        store
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap(),
        0
    );
    let before = fs::read(&history).unwrap();
    let restarted = SessionStore::new(&root);
    assert_eq!(
        restarted
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap(),
        0
    );
    assert_eq!(fs::read(&history).unwrap(), before);

    restarted
        .append_history_record(
            "session_a",
            &ChatHistoryRecord::Event {
                role: ChatHistoryRole::System,
                turn_id: "expired".to_string(),
                created_at_ms: 1,
                kind: ChatHistoryEventKind::Action,
                content: "expired".to_string(),
                extra: BTreeMap::new(),
            },
        )
        .unwrap();
    assert_eq!(
        restarted
            .prune_temporary_history_events_before("session_a", 100)
            .unwrap(),
        1
    );
    assert!(!fs::read_to_string(history).unwrap().contains("expired"));
}

#[test]
fn restart_notices_do_not_displace_legacy_chat_turns_from_history_page() {
    let root = tmp_dir("restart_notice_paging");
    let store = SessionStore::new(&root);
    for turn in 0..4 {
        store
            .append_history_record("session_a", &message(turn))
            .unwrap();
    }
    // Build the cache before appending notices: both cached and cold paths matter.
    store.read_history_page("session_a", None, 2).unwrap();
    for n in 0..40 {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    turn_id: format!("notice_{n}"),
                    created_at_ms: 100 + n,
                    kind: Some("runtime_restart".to_string()),
                    command_id: None,
                    delivery_state: None,
                    mail_card: None,
                    content: "restart".to_string(),
                },
            )
            .unwrap();
    }
    let path = store.history_path_for_session("session_a");
    let before = std::fs::read(&path).unwrap();
    for page in [
        store.read_history_page("session_a", None, 2).unwrap(),
        SessionStore::new(&root)
            .read_history_page("session_a", None, 2)
            .unwrap(),
        read_history_page_from_path(&path, None, 2).unwrap(),
    ] {
        let users: Vec<_> = page
            .records
            .iter()
            .filter_map(|r| match r {
                ChatHistoryRecord::Message {
                    role: ChatHistoryRole::User,
                    turn_id,
                    ..
                } => Some(turn_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(users, ["turn_2", "turn_3"]);
        assert_eq!(page.records.len(), 3);
        assert_eq!(page.records.last().unwrap().turn_id(), "notice_39");
        assert_eq!(page.before_cursor.as_deref(), Some("2"));
        let older = store
            .read_history_page("session_a", page.before_cursor.as_deref(), 2)
            .unwrap();
        assert_eq!(older.records.len(), 2);
        assert!(!older.has_more);
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
#[ignore = "opt-in read-only local history diagnostic"]
fn local_history_page_read_only_diagnostic() {
    let path = std::env::var_os("TIMEM_DIAGNOSTIC_HISTORY_PATH").expect("history path required");
    let path = std::path::PathBuf::from(path);
    let before = std::fs::read(&path).unwrap();
    let page = read_history_page_from_path(&path, None, 30).unwrap();
    let users = page
        .records
        .iter()
        .filter(|record| {
            matches!(
                record,
                ChatHistoryRecord::Message {
                    role: ChatHistoryRole::User,
                    ..
                }
            )
        })
        .count();
    let assistants = page
        .records
        .iter()
        .filter(|record| {
            matches!(
                record,
                ChatHistoryRecord::Message {
                    role: ChatHistoryRole::Assistant,
                    ..
                }
            )
        })
        .count();
    assert!(
        users > 0,
        "latest page must contain chat, not only restart notices"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "diagnostic must not rewrite history"
    );
    println!(
        "history page: users={users}, assistants={assistants}, records={}, has_more={}",
        page.records.len(),
        page.has_more
    );
}

#[test]
fn restart_notice_coalescing_preserves_separate_runs_and_old_cursors() {
    let root = tmp_dir("restart_notice_runs");
    let store = SessionStore::new(&root);
    for n in 0..6 {
        if n == 3 {
            store
                .append_history_record("session_a", &message(1))
                .unwrap();
        }
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    turn_id: format!("notice_{n}"),
                    created_at_ms: n,
                    kind: Some("runtime_restart".to_string()),
                    command_id: None,
                    delivery_state: None,
                    mail_card: None,
                    content: "restart".to_string(),
                },
            )
            .unwrap();
    }
    let page = store.read_history_page("session_a", None, 30).unwrap();
    assert_eq!(
        page.records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        ["notice_2", "turn_1", "notice_5"]
    );
    // A legacy cursor inside a restart run still denotes its original record offset.
    let old = store.read_history_page("session_a", Some("2"), 30).unwrap();
    assert_eq!(old.records.len(), 1);
    assert_eq!(old.records[0].turn_id(), "notice_1");
    assert!(!old.has_more);
}

#[test]
fn action_events_split_consecutive_restart_notice_runs() {
    let root = tmp_dir("restart_action_boundary");
    let store = SessionStore::new(&root);
    for n in 0..4 {
        if n == 2 {
            store
                .append_history_record(
                    "session_a",
                    &ChatHistoryRecord::Event {
                        role: ChatHistoryRole::System,
                        turn_id: "action_turn".to_string(),
                        created_at_ms: 2,
                        kind: ChatHistoryEventKind::Action,
                        content: "action evidence".to_string(),
                        extra: BTreeMap::new(),
                    },
                )
                .unwrap();
        }
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    turn_id: format!("notice_{n}"),
                    created_at_ms: n,
                    kind: Some("runtime_restart".to_string()),
                    command_id: None,
                    delivery_state: None,
                    mail_card: None,
                    content: "restart".to_string(),
                },
            )
            .unwrap();
    }
    let page = store.read_history_page("session_a", None, 30).unwrap();
    assert_eq!(
        page.records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        ["notice_1", "action_turn", "notice_3"]
    );
}

#[test]
fn persisted_history_index_survives_store_restart_and_extends_incrementally() {
    let root = tmp_dir("persisted_index");
    let store = SessionStore::new(&root);
    for index in 0..3 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }
    store.read_history_page("session_a", None, 10).unwrap();
    let index_path = store
        .history_path_for_session("session_a")
        .with_file_name("raw_chat_history.index.json");
    assert!(index_path.exists(), "reading a page must persist the index");

    // Append behind the store's back, then reopen with a fresh store instance
    // (simulates bytes written before a process restart): the rebuilt index
    // must come from the persisted checkpoint plus only the appended tail.
    let tail = ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_tail".to_string(),
        created_at_ms: 99,
        kind: None,
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "appended after restart".to_string(),
    };
    let mut line = serde_json::to_vec(&tail).unwrap();
    line.push(b'\n');
    {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(store.history_path_for_session("session_a"))
            .unwrap();
        file.write_all(&line).unwrap();
    }

    let reopened = SessionStore::new(&root);
    let page = reopened.read_history_page("session_a", None, 10).unwrap();
    let turn_ids: Vec<_> = page
        .records
        .iter()
        .map(|record| record.turn_id().to_string())
        .collect();
    assert_eq!(turn_ids, vec!["turn_0", "turn_1", "turn_2", "turn_tail"]);
    assert!(
        index_path.exists(),
        "the reopened store must re-persist the index"
    );
}

#[test]
fn corrupt_persisted_history_index_falls_back_to_full_rebuild() {
    let root = tmp_dir("persisted_index_corrupt");
    let store = SessionStore::new(&root);
    for index in 0..2 {
        store
            .append_history_record("session_a", &message(index))
            .unwrap();
    }
    store.read_history_page("session_a", None, 10).unwrap();
    let index_path = store
        .history_path_for_session("session_a")
        .with_file_name("raw_chat_history.index.json");
    assert!(index_path.exists());
    fs::write(&index_path, b"{not json").unwrap();

    let reopened = SessionStore::new(&root);
    let page = reopened.read_history_page("session_a", None, 10).unwrap();
    let turn_ids: Vec<_> = page
        .records
        .iter()
        .map(|record| record.turn_id().to_string())
        .collect();
    assert_eq!(turn_ids, vec!["turn_0", "turn_1"]);
}

#[test]
fn conversation_record_tier_classifies_dialogue_recovery_and_process() {
    let dialogue = |role: ChatHistoryRole, kind: Option<&str>| ChatHistoryRecord::Message {
        role,
        turn_id: "turn_tier".to_string(),
        created_at_ms: 1,
        kind: kind.map(str::to_string),
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "content".to_string(),
    };
    let event = |kind: ChatHistoryEventKind| ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "turn_tier".to_string(),
        created_at_ms: 1,
        kind,
        content: "content".to_string(),
        extra: BTreeMap::new(),
    };
    assert_eq!(
        conversation_record_tier(&dialogue(ChatHistoryRole::User, Some("task"))),
        ChatHistoryTier::Dialogue
    );
    assert_eq!(
        conversation_record_tier(&dialogue(ChatHistoryRole::Assistant, None)),
        ChatHistoryTier::Dialogue
    );
    assert_eq!(
        conversation_record_tier(&dialogue(ChatHistoryRole::System, Some("runtime_restart"))),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::Progress)),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::Action)),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::ActionResult)),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::ContextCompress)),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::CommandDelivery)),
        ChatHistoryTier::Process
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::FreeTalk)),
        ChatHistoryTier::Recovery
    );
    assert_eq!(
        conversation_record_tier(&event(ChatHistoryEventKind::Attachment)),
        ChatHistoryTier::Recovery
    );
}

#[test]
fn prune_process_records_oldest_reclaims_oldest_process_lines_and_keeps_dialogue() {
    let root = tmp_dir("prune_process_oldest");
    let store = SessionStore::new(&root);
    let session_id = "tier_prune";
    let append = |record: &ChatHistoryRecord| {
        store.append_history_record(session_id, record).unwrap();
    };
    append(&ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "turn_1".to_string(),
        created_at_ms: 900,
        kind: ChatHistoryEventKind::Progress,
        content: "p".repeat(4000),
        extra: BTreeMap::new(),
    });
    append(&ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_1".to_string(),
        created_at_ms: 1_000,
        kind: Some("task".to_string()),
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "user input".to_string(),
    });
    append(&ChatHistoryRecord::Message {
        role: ChatHistoryRole::Assistant,
        turn_id: "turn_1".to_string(),
        created_at_ms: 2_000,
        kind: None,
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "final answer".to_string(),
    });
    append(&ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "turn_1".to_string(),
        created_at_ms: 3_000,
        kind: ChatHistoryEventKind::Action,
        content: "a".repeat(3000),
        extra: BTreeMap::new(),
    });

    // Reclaim just past the oldest process line: only the progress record goes.
    let reclaimed = store
        .prune_process_records_oldest(session_id, 4000)
        .unwrap();
    assert!(reclaimed >= 4000, "must reclaim the oldest process line");
    let history_path = store.history_path_for_session(session_id);
    let records = read_all_history_records(&history_path).unwrap();
    assert_eq!(
        records.len(),
        3,
        "user input, final answer and the newer action record stay"
    );
    assert!(!records.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event {
            kind: ChatHistoryEventKind::Progress,
            ..
        }
    )));

    // Over-reclaiming stops at the last process record: dialogue never goes.
    let reclaimed_all = store
        .prune_process_records_oldest(session_id, u64::MAX / 2)
        .unwrap();
    assert!(reclaimed_all > 0);
    let records = read_all_history_records(&history_path).unwrap();
    assert_eq!(records.len(), 2, "only the dialogue pair survives");
    assert!(records.iter().all(|record| matches!(
        record,
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User | ChatHistoryRole::Assistant,
            ..
        }
    )));
    // Nothing process-tier is left: further calls reclaim nothing.
    assert_eq!(
        store
            .prune_process_records_oldest(session_id, u64::MAX / 2)
            .unwrap(),
        0
    );
}
