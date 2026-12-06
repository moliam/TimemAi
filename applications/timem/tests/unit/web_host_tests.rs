use super::*;
use agent_core::session_runtime::ModelClient;
use agent_core::session_store::read_all_history_records;
use agent_core::{
    core_initialized_topic_event, CoreProfile, CoreSessionState, CoreSessionWorkerWorkspace,
    CoreTopic, CoreTopicEvent, LlmResponse, TurnOutcome, UsageStats, CORE_TOPIC_ACTION,
    CORE_TOPIC_MODEL_REPAIR, CORE_TOPIC_MODEL_RESPONSE,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Condvar;
use std::thread;
use std::time::{Duration, Instant};

const TEST_PORT: u16 = 12345;

fn remote_client() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([192, 168, 0, 10], 41000)))
}

fn loopback_client() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41000)))
}

fn loopback_host_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:12345"));
    headers
}

fn rebound_host_headers() -> HeaderMap {
    // DNS rebinding: a public domain resolving to 127.0.0.1 keeps a non-loopback Host.
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("evil.example:12345"));
    headers
}

fn confirmed_xml_response(body: &str) -> String {
    format!(
        "<ASSISTANT><finish_confirm>{} verified</finish_confirm>{body}</ASSISTANT>",
        agent_core::response_protocol::xml_suite::FINISH_CONFIRM_PREFIX
    )
}

#[test]
fn reliable_command_wire_is_legacy_compatible_and_ack_is_correlated() {
    let reliable: BrowserCommand = serde_json::from_value(json!({
        "type": "turn_cancel", "session_id": "session_a", "command_id": "cancel_1"
    }))
    .unwrap();
    assert_eq!(reliable.command_id.as_deref(), Some("cancel_1"));
    let legacy: BrowserCommand = serde_json::from_value(json!({
        "type": "turn_cancel", "session_id": "session_a"
    }))
    .unwrap();
    assert!(legacy.command_id.is_none());
    let targeted: BrowserCommand = serde_json::from_value(json!({
        "type": "turn_cancel",
        "session_id": "session_a",
        "target_command_id": "submit_1",
        "command_id": "cancel_2"
    }))
    .unwrap();
    assert!(matches!(
        targeted.command,
        ClientCommand::TurnCancel {
            ref session_id,
            target_command_id: Some(ref target_command_id),
        } if session_id == "session_a" && target_command_id == "submit_1"
    ));
    let ack = serde_json::to_value(command_ack(
        "cancel_1",
        CommandAckStatus::Rejected,
        Some("browser_command_queue_full".to_string()),
    ))
    .unwrap();
    assert_eq!(ack["command_id"], "cancel_1");
    assert_eq!(ack["status"], "rejected");
}

#[test]
fn chat_library_commands_have_stable_wire_and_delivery_contracts() {
    let search: BrowserCommand = serde_json::from_value(json!({
        "type": "chat_search",
        "query": "release notes",
        "session_id": "session_a",
        "limit": 25
    }))
    .unwrap();
    assert!(search.command.mutation_lane().is_none());
    assert!(search.command.result_is_direct());

    let list: BrowserCommand = serde_json::from_value(json!({ "type": "favorites_list" })).unwrap();
    assert!(list.command.mutation_lane().is_none());
    assert!(list.command.result_is_direct());

    let create: BrowserCommand = serde_json::from_value(json!({
        "type": "favorite_create",
        "session_id": "session_a",
        "turn_id": "turn_1"
    }))
    .unwrap();
    assert_eq!(
        create.command.mutation_lane().as_deref(),
        Some("chat-library")
    );
    assert!(create.command.result_is_direct());

    let delete: BrowserCommand = serde_json::from_value(json!({
        "type": "favorite_delete",
        "favorite_id": "favorite_1"
    }))
    .unwrap();
    assert_eq!(
        delete.command.mutation_lane().as_deref(),
        Some("chat-library")
    );
    assert!(delete.command.result_is_direct());

    let capacity_update: BrowserCommand = serde_json::from_value(json!({
        "type": "favorite_capacity_update",
        "max_bytes": 1073741824_u64
    }))
    .unwrap();
    assert_eq!(
        capacity_update.command.mutation_lane().as_deref(),
        Some("chat-library")
    );
    assert!(capacity_update.command.result_is_direct());

    let unlimited: BrowserCommand = serde_json::from_value(json!({
        "type": "favorite_capacity_update",
        "max_bytes": null
    }))
    .unwrap();
    assert!(matches!(
        unlimited.command,
        ClientCommand::FavoriteCapacityUpdate { max_bytes: None }
    ));

    let search_event = serde_json::to_value(WireEvent::ChatSearchResult {
        query: "release notes".to_string(),
        hits: Vec::new(),
    })
    .unwrap();
    assert_eq!(search_event["type"], "chat_search_result");
    assert_eq!(search_event["query"], "release notes");
    assert_eq!(search_event["hits"], json!([]));

    let capacity = ChatLibraryCapacity {
        used_bytes: 243_000_000,
        limit_bytes: Some(268_435_456),
        used_percent: Some(91),
    };
    let capacity_event =
        serde_json::to_value(WireEvent::FavoriteCapacityUpdated { capacity }).unwrap();
    assert_eq!(capacity_event["type"], "favorite_capacity_updated");
    assert_eq!(capacity_event["capacity"]["used_percent"], 91);
    assert_eq!(capacity_event["capacity"]["limit_bytes"], 268_435_456_u64);

    let reached_event =
        serde_json::to_value(WireEvent::FavoriteCapacityReached { capacity }).unwrap();
    assert_eq!(reached_event["type"], "favorite_capacity_reached");
    assert_eq!(reached_event["capacity"]["used_percent"], 91);

    let deleted_event = serde_json::to_value(WireEvent::FavoriteDeleted {
        favorite_id: "favorite_1".to_string(),
    })
    .unwrap();
    assert_eq!(deleted_event["type"], "favorite_deleted");
    assert_eq!(deleted_event["favorite_id"], "favorite_1");
}

#[test]
fn worker_role_create_preserves_client_id_and_correlates_authoritative_event() {
    let state = routing_test_state();
    let event = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("role-command-1"),
        ClientCommand::WorkerRoleCreate {
            session_id: "session_a".to_string(),
            role_id: Some("role-client-1".to_string()),
            name: "Builder".to_string(),
            description: "Build carefully.".to_string(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::WorkerRoleLibraryUpdated {
        library,
        command_id,
    } = event
    else {
        panic!("role creation should return the correlated authoritative library");
    };
    assert_eq!(command_id.as_deref(), Some("role-command-1"));
    assert_eq!(library.roles[0].id, "role-client-1");
}

#[test]
fn worker_roles_are_global_grouped_persisted_and_render_exact_system_context() {
    let state = routing_test_state();
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::WorkerRoleCreate {
            session_id: "session_a".to_string(),
            role_id: None,
            name: "Reviewer".to_string(),
            description: "Inspect evidence before changing code.".to_string(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::WorkerRoleLibraryUpdated { library, .. } = event else {
        panic!("role creation should publish the authoritative global library")
    };
    assert_eq!(library.roles.len(), 1);
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"].roles,
        library.roles
    );
    assert_eq!(
        state.sessions.lock().unwrap()["session_b"].roles,
        library.roles
    );
    assert_eq!(
        load_role_library(&role_library_path(
            &current_mem_state(&state).unwrap().layout.memory_dir()
        ))
        .unwrap(),
        library
    );
    assert_eq!(
        worker_roles_context(&library.roles).as_deref(),
        Some(
            r#"TIMEM_WORKER_ROLE_CONTEXT: {"description":"Inspect evidence before changing code.","name":"Reviewer"}"#
        )
    );

    let role_id = library.roles[0].id.clone();
    let group_event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::WorkerRoleGroupCreate {
            session_id: "session_b".to_string(),
            name: "Quality".to_string(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::WorkerRoleLibraryUpdated { library, .. } = group_event else {
        panic!("group creation should publish the global library")
    };
    let group = library.groups[0].clone();
    let reordered = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::WorkerRoleLibraryReorder {
            session_id: "session_a".to_string(),
            groups: vec![WorkerRoleGroup {
                id: group.id.clone(),
                name: group.name.clone(),
                role_ids: vec![role_id.clone()],
            }],
            ungrouped_role_ids: Vec::new(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::WorkerRoleLibraryUpdated { library, .. } = reordered else {
        panic!("role reorder should publish the global library")
    };
    assert_eq!(library.groups[0].role_ids, vec![role_id.clone()]);

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::WorkerRoleUpdate {
            session_id: "session_b".to_string(),
            role_id: role_id.clone(),
            name: "Evidence reviewer".to_string(),
            description: "Review logs before changing code.".to_string(),
        },
    )
    .unwrap();
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"].roles[0].name,
        "Evidence reviewer"
    );
    assert_eq!(
        state.sessions.lock().unwrap()["session_b"].roles[0].name,
        "Evidence reviewer"
    );

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::WorkerRoleDelete {
            session_id: "session_a".to_string(),
            role_id,
        },
    )
    .unwrap();
    assert!(state.sessions.lock().unwrap()["session_a"].roles.is_empty());
    assert!(state.sessions.lock().unwrap()["session_b"].roles.is_empty());
    let persisted = load_role_library(&role_library_path(
        &current_mem_state(&state).unwrap().layout.memory_dir(),
    ))
    .unwrap();
    assert!(persisted.roles.is_empty());
    assert!(persisted.groups[0].role_ids.is_empty());
}

#[test]
fn worker_role_snapshots_survive_raw_history_reconstruction() {
    let state = routing_test_state();
    let role = WorkerRole {
        id: "role_reviewer".to_string(),
        name: "Reviewer".to_string(),
        description: "Review carefully.".to_string(),
    };
    let second_role = WorkerRole {
        id: "role_tester".to_string(),
        name: "Tester".to_string(),
        description: "Test thoroughly.".to_string(),
    };
    let selected_roles = vec![role.clone(), second_role];
    let turn = start_web_turn_with_selected_attachments_and_roles(
        &state,
        "session_a",
        "inspect this",
        None,
        Some("role_history_command"),
        selected_roles.clone(),
        "task",
    )
    .unwrap();
    let records = read_all_history_records(
        &current_session_store(&state)
            .unwrap()
            .history_path_for_session("session_a"),
    )
    .unwrap();
    let restored = restored_turns_from_history_records(&records);
    let restored_entry = restored
        .iter()
        .find(|candidate| candidate.turn_id == turn.turn_id)
        .and_then(|candidate| candidate.user_entries.first())
        .unwrap();
    assert_eq!(restored_entry.worker_roles, selected_roles);
}

#[test]
fn turn_file_change_summary_folds_net_begin_to_end_change() {
    // 净变化规则从浏览器搬到了 Host：这一轮改了哪些文件、最终是新建/修改/删除，
    // 只由这一处决定。
    let edit = |path: &str, op: &str, diff: Option<&str>, removed: u32| {
        json!([{
            "path": path,
            "op": op,
            "diff": diff,
            "added_lines": if diff.is_some() { 1 } else { 0 },
            "removed_lines": removed,
            "truncated": false,
            "skip_reason": if op == "skipped" { json!("binary") } else { Value::Null },
            "size_bytes": if op == "skipped" { json!(4096) } else { Value::Null },
        }])
    };
    let fold = |groups: &[Value]| {
        let mut state = TurnFileChangeAccumulator::default();
        for group in groups {
            state.observe(group.as_array().unwrap());
        }
        state.summary()
    };

    // 同一个文件多次修改：保留末态 diff。
    let first = fold(&[
        edit("src/a.rs", "modified", Some("--- a\n+x\n"), 0),
        edit("src/a.rs", "modified", Some("--- a\n+y\n"), 2),
    ]);
    assert_eq!(first.edits.len(), 1);
    assert_eq!(first.edits[0].removed_lines, 2);
    assert!(first.edits[0].diff.as_deref().unwrap().contains("+y"));

    // 轮内新建后继续修改：最终仍算新建。
    let created = fold(&[
        edit("new.txt", "created", Some("--- /dev/null\n+x\n"), 0),
        edit("new.txt", "modified", Some("--- a\n+y\n"), 0),
    ]);
    assert_eq!(created.edits[0].op, "created");
    // 轮内新建后再被格式化：新建行数取整文件证据，而不是末次差异（否则一个
    // 428 行的新文件会显示成 +9 −2）。
    let created_then_formatted = fold(&[
        json!([{
            "path": "gen.rs",
            "op": "created",
            "diff": "--- /dev/null\n+++ b/gen.rs\n@@ -0,0 +1,2 @@\n+fn a() {}\n+fn b() {}\n",
            "added_lines": 428,
            "removed_lines": 0,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": 9123,
        }]),
        json!([{
            "path": "gen.rs",
            "op": "modified",
            "diff": "--- a/gen.rs\n+++ b/gen.rs\n+a\n-b\n",
            "added_lines": 9,
            "removed_lines": 2,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": 9140,
        }]),
    ]);
    assert_eq!(created_then_formatted.edits[0].op, "created");
    assert_eq!(created_then_formatted.edits[0].added_lines, 428);
    assert_eq!(created_then_formatted.edits[0].removed_lines, 0);
    assert_eq!(created_then_formatted.edits[0].size_bytes, Some(9123));
    assert!(created_then_formatted.edits[0]
        .diff
        .as_deref()
        .unwrap()
        .starts_with("--- /dev/null"));

    // 轮内新建又删除：整轮边界上都不存在，不出现在总结里。
    let vanished = fold(&[
        edit("gone.txt", "created", Some("--- /dev/null\n+x\n"), 0),
        edit("gone.txt", "deleted", None, 4),
    ]);
    assert!(vanished.edits.is_empty());

    // 删除后重建：对使用者而言是一次修改。
    let rebuilt = fold(&[
        edit("b.txt", "modified", Some("--- a\n+x\n"), 0),
        edit("b.txt", "deleted", None, 2),
        edit("b.txt", "created", Some("--- /dev/null\n+y\n"), 0),
    ]);
    assert_eq!(rebuilt.edits[0].op, "modified");

    // 非文本：op 仍是修改，类型作为标签，只保留路径/大小，没有 diff。
    let binary = fold(&[json!([{
        "path": "assets/logo.png",
        "op": "modified",
        "diff": null,
        "added_lines": 0,
        "removed_lines": 0,
        "truncated": false,
        "skip_reason": "binary",
        "size_bytes": 4096,
    }])]);
    assert_eq!(binary.edits[0].op, "modified");
    assert_eq!(binary.edits[0].skip_reason.as_deref(), Some("binary"));
    assert_eq!(binary.edits[0].size_bytes, Some(4096));
    assert!(binary.edits[0].diff.is_none());

    // 旧记录里的 skipped 捕获（没有基线）不会再形成总结行。
    let legacy_skipped = fold(&[edit("old.bin", "skipped", None, 0)]);
    assert!(legacy_skipped.edits.is_empty());

    // 先有文本 diff、后来只有一次无法对比的捕获：保留上一次的 diff。
    let kept = fold(&[
        edit("keep.txt", "modified", Some("--- a\n+x\n"), 0),
        edit("keep.txt", "skipped", None, 0),
    ]);
    assert_eq!(kept.edits[0].op, "modified");
    assert!(kept.edits[0].diff.is_some());

    // 只捕获到「无变化」：不进总结，总结只列真正的改动。
    let untouched = fold(&[edit("same.txt", "unchanged", None, 0)]);
    assert!(untouched.edits.is_empty());

    // 修改后再「无变化」：保留那次修改，不被 no-op 覆盖。
    let modified_then_untouched = fold(&[
        edit("edited.txt", "modified", Some("--- a\n+x\n"), 1),
        edit("edited.txt", "unchanged", None, 0),
    ]);
    assert_eq!(modified_then_untouched.edits[0].op, "modified");
    assert!(modified_then_untouched.edits[0].diff.is_some());

    // 上限 128 个文件，其余计入 overflow。
    let many: Vec<Value> = (0..130)
        .map(|index| edit(&format!("f{index}.txt"), "modified", Some("--- a\n+x\n"), 0))
        .collect();
    let capped = fold(&many);
    assert_eq!(capped.edits.len(), 128);
    assert_eq!(capped.overflow_count, 2);
}

#[test]
fn ledger_turn_edits_rows_replace_the_heuristic_fold() {
    // `turn_edits` 出现（含空数组）即代表维护表的权威净结果：宿主整体替换，
    // 不与启发式折叠叠加；后续只有 per-call edits 的事件也不能把折叠「复活」，
    // 否则新建后又删除的文件会重新以「新建」出现在总结里。
    let edit = |path: &str, op: &str| {
        json!([{
            "path": path,
            "op": op,
            "diff": Some("--- a\n+x\n"),
            "added_lines": 1,
            "removed_lines": 0,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": Value::Null,
        }])
    };
    let mut state = TurnFileChangeAccumulator::default();
    state.observe(edit("tmp/tree/src/main.rs", "created").as_array().unwrap());
    assert_eq!(state.summary_if_any().unwrap().edits.len(), 1);

    // 维护表事件：整树轮末已删除，净结果为空。
    let payload = json!({
        "topic": {"name": CORE_TOPIC_ACTION},
        "payload": {"edits": [], "turn_edits": []},
    });
    let rows = action_event_turn_edits(&payload).unwrap();
    assert!(rows.is_empty());
    state.observe_net(&rows);
    let summary = state.summary_if_any().unwrap();
    assert!(summary.edits.is_empty());

    // 之后只带 per-call edits 的收尾事件不再改变总结。
    state.observe(edit("tmp/tree/src/main.rs", "modified").as_array().unwrap());
    assert!(state.summary_if_any().unwrap().edits.is_empty());
}

#[test]
fn ledger_turn_edits_rows_carry_net_ops_with_kind_tags() {
    let payload = json!({
        "topic": {"name": CORE_TOPIC_ACTION},
        "payload": {
            "turn_edits": [
                {
                    "path": "src/lib.rs",
                    "op": "modified",
                    "diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@\n+a\n",
                    "added_lines": 1,
                    "removed_lines": 0,
                    "truncated": false,
                    "skip_reason": Value::Null,
                    "size_bytes": Value::Null,
                },
                {
                    "path": "assets/logo.png",
                    "op": "deleted",
                    "diff": Value::Null,
                    "added_lines": 0,
                    "removed_lines": 0,
                    "truncated": false,
                    "skip_reason": "binary",
                    "size_bytes": 4096,
                },
            ],
        },
    });
    let rows = action_event_turn_edits(&payload).unwrap();
    let summary = web_turn_file_changes_from_rows(&rows);
    assert_eq!(summary.edits.len(), 2);
    assert_eq!(summary.edits[0].op, "modified");
    assert_eq!(summary.edits[1].op, "deleted");
    assert_eq!(summary.edits[1].skip_reason.as_deref(), Some("binary"));
    assert_eq!(summary.edits[1].size_bytes, Some(4096));

    // 行数上限与折叠路径一致：128 行进总结，其余计 overflow。
    let many: Vec<Value> = (0..130)
        .map(|index| {
            json!({
                "path": format!("f{index}.txt"),
                "op": "created",
                "diff": Value::Null,
                "added_lines": 0,
                "removed_lines": 0,
                "truncated": false,
                "skip_reason": Value::Null,
                "size_bytes": Value::Null,
            })
        })
        .collect();
    let capped = web_turn_file_changes_from_rows(&many);
    assert_eq!(capped.edits.len(), 128);
    assert_eq!(capped.overflow_count, 2);
}

#[test]
fn action_event_turn_edits_accepts_action_and_final_model_response_topics() {
    let missing = json!({"topic": {"name": CORE_TOPIC_ACTION}, "payload": {"edits": []}});
    assert!(action_event_turn_edits(&missing).is_none());
    let wrong_topic = json!({
        "topic": {"name": CORE_TOPIC_MODEL_REPAIR},
        "payload": {"turn_edits": []},
    });
    assert!(action_event_turn_edits(&wrong_topic).is_none());
    let action = json!({
        "topic": {"name": CORE_TOPIC_ACTION},
        "payload": {"turn_edits": []},
    });
    assert!(action_event_turn_edits(&action).unwrap().is_empty());
    let final_response = json!({
        "topic": {"name": CORE_TOPIC_MODEL_RESPONSE},
        "payload": {"turn_edits": []},
    });
    assert!(action_event_turn_edits(&final_response).unwrap().is_empty());
}

#[test]
fn net_metadata_rows_borrow_the_per_call_diff_evidence() {
    let mut state = TurnFileChangeAccumulator::default();
    state.observe(
        json!([{
            "path": "src/main.rs",
            "op": "modified",
            "diff": "--- a/src/main.rs\n+++ b/src/main.rs\n-old\n+new\n",
            "added_lines": 1,
            "removed_lines": 1,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": 12,
        }])
        .as_array()
        .unwrap(),
    );
    state.observe_net(&[json!({
        "path": "src/main.rs",
        "op": "modified",
        "diff": Value::Null,
        "added_lines": 1,
        "removed_lines": 1,
        "truncated": false,
        "skip_reason": Value::Null,
        "size_bytes": 12,
    })]);
    let summary = state.summary_if_any().unwrap();
    assert_eq!(summary.edits.len(), 1);
    assert!(summary.edits[0]
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("+new")));
}

#[test]
fn final_model_response_turn_edits_ship_the_net_diff_once() {
    let mut state = TurnFileChangeAccumulator::default();
    state.observe(
        json!([{
            "path": "src/lib.rs",
            "op": "modified",
            "diff": "last-hop-only",
            "added_lines": 1,
            "removed_lines": 0,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": 10,
        }])
        .as_array()
        .unwrap(),
    );
    let payload = json!({
        "topic": {"name": CORE_TOPIC_MODEL_RESPONSE},
        "payload": {"turn_edits": [{
            "path": "src/lib.rs",
            "op": "modified",
            "diff": "full-baseline-to-final",
            "added_lines": 3,
            "removed_lines": 2,
            "truncated": false,
            "skip_reason": Value::Null,
            "size_bytes": 10,
        }]},
    });
    let rows = action_event_turn_edits(&payload).unwrap();
    state.observe_net(&rows);
    let summary = state.summary_if_any().unwrap();
    assert_eq!(
        summary.edits[0].diff.as_deref(),
        Some("full-baseline-to-final")
    );
    assert_eq!(
        (summary.edits[0].added_lines, summary.edits[0].removed_lines),
        (3, 2)
    );
}

#[test]
fn snapshot_trimming_keeps_the_turn_file_change_summary() {
    // 终态 turn 的快照只保留最新 40 个事件；「本轮文件修改」是 turn 自己的投影，
    // 不在事件窗口里推导，所以截断不能改变它列出的文件。
    let action_event = |index: usize, path: Option<&str>| WebTurnEvent {
        event_id: format!("event_{index}"),
        source: "core_topic".to_string(),
        payload: json!({
            "payload": match path {
                Some(path) => json!({
                    "action": "run_bash",
                    "edits": [{
                        "path": path,
                        "op": "modified",
                        "diff": "--- a/file\n+++ b/file\n",
                        "added_lines": 1,
                        "removed_lines": 0,
                        "truncated": false,
                        "skip_reason": null,
                        "size_bytes": 12,
                    }],
                }),
                None => json!({ "action": "run_bash" }),
            },
            "topic": { "name": "core.action", "attributes": {} },
        }),
        created_at_ms: index as u128,
        timeline_seq: None,
    };
    let mut events: Vec<WebTurnEvent> = (0..5)
        .map(|index| action_event(index, Some(&format!("src/{index}.rs"))))
        .collect();
    events.extend((5..60).map(|index| action_event(index, None)));
    let mut state = TurnFileChangeAccumulator::default();
    for event in &events {
        state.observe(&action_event_edits(&event.payload));
    }
    let turn = WebTurn {
        preview: None,
        turn_id: "turn_long".to_string(),
        state: "completed".to_string(),
        created_at_ms: 1,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events,
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,
        file_changes: state.summary_if_any(),
        file_change_state: state,
    };

    let slim = slim_restored_turn_for_snapshot(&turn);

    assert_eq!(slim.events.len(), 40);
    let summary = slim
        .file_changes
        .expect("the turn file-change summary must survive the snapshot trim");
    assert_eq!(summary.edits.len(), 5);
    assert_eq!(summary.edits[4].path, "src/4.rs");
}

#[test]
fn snapshot_transport_trim_keeps_duplicated_ledger_and_huge_diffs_out_of_hello() {
    // 首屏 hello 帧只用于渲染：`turn_edits` 已经被折叠进 turn 的
    // `file_changes`，打包产物/JSON 转储的整份 diff 也只会显示成静态摘要行。
    // 两者都必须在快照投影里裁掉，而内存里的实时 turn 必须原样保留。
    let ledger_row = json!({
        "path": "src/lib.rs",
        "op": "modified",
        "diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n",
    });
    let action_payload = json!({
        "context_id": "context_1",
        "payload": {
            "action": "run_bash",
            "turn_edits": [ledger_row.clone()],
        },
        "topic": { "name": "core.action", "attributes": { "name": "run_bash" } },
    });
    let oversized = "x".repeat(SNAPSHOT_FILE_CHANGE_DIFF_BYTES + 1);
    let small_diff = "--- a/small.rs\n+++ b/small.rs\n@@ -1 +1 @@\n-1\n+2\n".to_string();
    let file_changes = WebTurnFileChanges {
        edits: vec![
            WebTurnFileChange {
                path: "dist/bundle.js".to_string(),
                op: "modified".to_string(),
                diff: Some(oversized.clone()),
                added_lines: 1,
                removed_lines: 0,
                truncated: false,
                skip_reason: None,
                size_bytes: None,
            },
            WebTurnFileChange {
                path: "src/small.rs".to_string(),
                op: "modified".to_string(),
                diff: Some(small_diff.clone()),
                added_lines: 1,
                removed_lines: 1,
                truncated: false,
                skip_reason: None,
                size_bytes: None,
            },
        ],
        overflow_count: 0,
    };
    let live_turn = WebTurn {
        preview: None,
        turn_id: "turn_live".to_string(),
        state: "working".to_string(),
        created_at_ms: 1,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: vec![WebTurnEvent {
            event_id: "event_1".to_string(),
            source: "core_topic".to_string(),
            payload: action_payload.clone(),
            created_at_ms: 1,
            timeline_seq: Some(1),
        }],
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,
        file_changes: Some(file_changes),
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.state = "working".to_string();
        session.active_turn_id = Some("turn_live".to_string());
        session.turns = vec![live_turn];
    }

    let snapshot = snapshot_for(&state, TEST_PORT);
    let shipped = snapshot
        .sessions
        .iter()
        .find(|session| session.session_id == "session_a")
        .and_then(|session| session.turns.first())
        .expect("the live turn must be part of the snapshot");
    assert!(
        shipped.events[0].payload["payload"]
            .get("turn_edits")
            .is_none(),
        "the folded ledger rows must not be duplicated into the hello frame"
    );
    let edits = &shipped
        .file_changes
        .as_ref()
        .expect("the file-change summary stays a projection of its own")
        .edits;
    assert_eq!(edits.len(), 2);
    assert!(
        edits[0].diff.is_none(),
        "an oversized diff ships as metadata"
    );
    assert!(
        edits[0].truncated,
        "the client renders its static summary row"
    );
    assert_eq!(edits[1].diff.as_deref(), Some(small_diff.as_str()));
    assert!(!edits[1].truncated);

    // Live delivery and every later snapshot build again start from the full
    // in-memory turn: the trim belongs to the projection, not the session.
    let memory = state.sessions.lock().unwrap();
    let turn = &memory.get("session_a").unwrap().turns[0];
    assert_eq!(
        turn.events[0].payload["payload"]["turn_edits"],
        json!([ledger_row])
    );
    let memory_edits = &turn.file_changes.as_ref().unwrap().edits;
    assert_eq!(memory_edits[0].diff.as_deref(), Some(oversized.as_str()));
    assert!(!memory_edits[0].truncated);
}

#[test]
fn restored_long_turns_keep_every_file_in_the_turn_summary() {
    // 用户反馈：重启后「本轮文件修改」只剩最后一个文件。恢复时先在完整历史上折叠出
    // turn 级总结，再裁剪事件窗口，所以窗口变短不会让早改过的文件消失；非文本修改
    // 只保留路径/op/大小这组元信息，不带 diff。
    let event_record = |index: i64, edits: Option<Value>| {
        let mut extra = BTreeMap::new();
        extra.insert(
            "payload".to_string(),
            json!({
                "context_id": "context_1",
                "payload": match edits {
                    Some(edits) => json!({ "action": "run_bash", "edits": edits }),
                    None => json!({ "action": "run_bash" }),
                },
                "topic": { "name": "core.action", "attributes": {} },
            }),
        );
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_long".to_string(),
            created_at_ms: index,
            kind: ChatHistoryEventKind::Action,
            content: "core.action".to_string(),
            extra,
        }
    };
    let text_edit = |path: &str| {
        json!([{
            "path": path,
            "op": "modified",
            "diff": "--- a/file\n+++ b/file\n",
            "added_lines": 1,
            "removed_lines": 0,
            "truncated": false,
            "skip_reason": null,
            "size_bytes": 10,
        }])
    };
    let mut records = vec![ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_long".to_string(),
        created_at_ms: 0,
        kind: Some("task".to_string()),
        command_id: None,
        delivery_state: None,
        content: "edit many files".to_string(),
    }];
    let edited_paths = [
        "src/first.rs",
        "src/second.rs",
        "src/third.rs",
        "src/fourth.rs",
        "src/fifth.rs",
    ];
    for (offset, path) in edited_paths.iter().enumerate() {
        records.push(event_record(1 + offset as i64, Some(text_edit(path))));
    }
    // 二进制修改：op 仍是「修改」，只有类型标签与元信息，没有 diff。
    records.push(event_record(
        6,
        Some(json!([{
            "path": "assets/logo.png",
            "op": "modified",
            "diff": null,
            "added_lines": 0,
            "removed_lines": 0,
            "truncated": false,
            "skip_reason": "binary",
            "size_bytes": 4096,
        }])),
    ));
    // 长轮次：再堆 90 条不带修改的事件，事件窗口只剩最新的 40 条。
    records.extend((7..97).map(|index| event_record(index, None)));

    let turns = restored_turns_from_history_records(&records);

    assert_eq!(turns[0].events.len(), 40, "event window stays bounded");
    let summary = turns[0]
        .file_changes
        .as_ref()
        .expect("restored turn must carry its file-change summary");
    let paths: Vec<&str> = summary
        .edits
        .iter()
        .map(|edit| edit.path.as_str())
        .collect();
    assert_eq!(
        paths,
        vec![
            "src/first.rs",
            "src/second.rs",
            "src/third.rs",
            "src/fourth.rs",
            "src/fifth.rs",
            "assets/logo.png",
        ]
    );
    assert_eq!(summary.overflow_count, 0);
    let text = &summary.edits[0];
    assert_eq!(text.op, "modified");
    assert!(text
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("+++ b/file")));
    let binary = &summary.edits[5];
    assert_eq!(binary.op, "modified");
    assert_eq!(binary.skip_reason.as_deref(), Some("binary"));
    assert_eq!(binary.size_bytes, Some(4096));
    assert!(binary.diff.is_none(), "non-text edits keep no diff");
}

#[test]
fn restored_action_events_keep_the_file_edit_evidence() {
    // 用户反馈：重启（或刷新）后「本轮文件修改」总结卡整块消失，只剩折叠的
    // Thought/Action。恢复路径把 core.action 精简成白名单字段，edits（文件修改证据
    // 的唯一来源）被丢掉了。文件名、op、行数、diff 都必须跟着恢复，超长 diff 按
    // 恢复预算裁剪并标记 truncated。
    let long_diff = format!(
        "--- a/src/main.rs\n+++ b/src/main.rs\n{}",
        "+added line\n".repeat(2000)
    );
    let payload = json!({
        "context_id": "context_1",
        "payload": {
            "action": "run_bash",
            "action_id": "call_1",
            "event": "finish",
            "status": "completed",
            "edits": [
                {
                    "path": "src/main.rs",
                    "op": "modified",
                    "diff": long_diff,
                    "added_lines": 2000,
                    "removed_lines": 0,
                    "truncated": false,
                    "skip_reason": null,
                    "size_bytes": 40960,
                },
                {
                    "path": "src/other.rs",
                    "op": "created",
                    "diff": "--- /dev/null\n+++ b/src/other.rs\n",
                    "added_lines": 2,
                    "removed_lines": 0,
                    "truncated": false,
                    "skip_reason": null,
                    "size_bytes": 20,
                }
            ],
        },
        "topic": { "name": "core.action", "attributes": {} },
    });
    let mut extra = BTreeMap::new();
    extra.insert("payload".to_string(), payload);
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_edits".to_string(),
            created_at_ms: 10,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            content: "edit files".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_edits".to_string(),
            created_at_ms: 11,
            kind: ChatHistoryEventKind::Action,
            content: "core.action".to_string(),
            extra,
        },
    ];

    let turns = restored_turns_from_history_records(&records);
    let entries = turns[0]
        .events
        .iter()
        .find_map(|event| {
            event
                .payload
                .get("payload")
                .and_then(|inner| inner.get("edits"))
        })
        .and_then(Value::as_array)
        .expect("restored action event must keep the file edit evidence");

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["path"], "src/other.rs");
    assert_eq!(entries[1]["op"], "created");
    assert_eq!(entries[1]["added_lines"], 2);
    assert_eq!(entries[1]["size_bytes"], 20);
    let diff = entries[0]["diff"].as_str().unwrap();
    assert!(
        diff.len() <= 8 * 1024 + 64,
        "restored diff must stay bounded, got {} bytes",
        diff.len()
    );
    assert!(diff.ends_with("[truncated]"));
    assert_eq!(entries[0]["truncated"], true);
}

#[test]
fn multiple_worker_roles_resolve_in_message_order_and_render_all_contexts() {
    let state = routing_test_state();
    let roles = vec![
        WorkerRole {
            id: "role_reviewer".to_string(),
            name: "Reviewer".to_string(),
            description: "Review evidence.".to_string(),
        },
        WorkerRole {
            id: "role_tester".to_string(),
            name: "Tester".to_string(),
            description: "Run regression tests.".to_string(),
        },
    ];
    {
        let mut mem = state.mem.lock().unwrap();
        mem.role_library.roles = roles.clone();
    }
    for session in state.sessions.lock().unwrap().values_mut() {
        session.roles = roles.clone();
    }
    let selected = resolve_worker_roles(
        &state,
        "session_a",
        &[
            "role_tester".to_string(),
            "role_reviewer".to_string(),
            "role_tester".to_string(),
        ],
        None,
    )
    .unwrap();
    assert_eq!(selected, vec![roles[1].clone(), roles[0].clone()]);
    let context = worker_roles_context(&selected).unwrap();
    assert!(context.contains(r#""name":"Tester""#));
    assert!(context.contains(r#""name":"Reviewer""#));
    assert!(context.find("Tester").unwrap() < context.find("Reviewer").unwrap());
    assert_eq!(
        context
            .matches(agent_core::WORKER_ROLE_CONTEXT_PREFIX)
            .count(),
        2
    );
    assert_eq!(
        resolve_worker_roles(&state, "session_a", &["missing".to_string()], None).unwrap_err(),
        "worker_role_not_found"
    );
}

#[test]
fn turn_submit_wire_accepts_multiple_worker_role_ids_and_legacy_single_id() {
    let multi: ClientCommand = serde_json::from_value(json!({
        "type": "turn_submit",
        "session_id": "session_a",
        "text": "review and test",
        "role_ids": ["role_reviewer", "role_tester"]
    }))
    .unwrap();
    let ClientCommand::TurnSubmit {
        role_ids, role_id, ..
    } = multi
    else {
        panic!("expected turn_submit")
    };
    assert_eq!(role_ids, vec!["role_reviewer", "role_tester"]);
    assert_eq!(role_id, None);

    let legacy: ClientCommand = serde_json::from_value(json!({
        "type": "turn_submit",
        "session_id": "session_a",
        "text": "review",
        "role_id": "role_reviewer"
    }))
    .unwrap();
    let ClientCommand::TurnSubmit {
        role_ids, role_id, ..
    } = legacy
    else {
        panic!("expected legacy turn_submit")
    };
    assert!(role_ids.is_empty());
    assert_eq!(role_id.as_deref(), Some("role_reviewer"));
}

#[test]
fn turn_submit_wire_accepts_explicit_direct_resume_without_text() {
    let command: ClientCommand = serde_json::from_value(json!({
        "type": "turn_submit",
        "session_id": "session_a",
        "text": "",
        "input_kind": "resume_directly"
    }))
    .unwrap();
    let ClientCommand::TurnSubmit {
        text, input_kind, ..
    } = command
    else {
        panic!("expected turn_submit")
    };
    assert!(text.is_empty());
    assert_eq!(input_kind.as_deref(), Some("resume_directly"));
}

#[test]
fn chat_message_delete_removes_user_and_assistant_content_from_ui_state_and_raw_log() {
    let state = routing_test_state();
    let turn = start_web_turn(&state, "session_a", "original task").unwrap();
    append_turn_user_entry(
        &state,
        "session_a",
        "supplement",
        "delete this supplement".to_string(),
    )
    .unwrap();
    append_message(
        &state,
        "session_a",
        "assistant",
        "delete this answer".to_string(),
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.active_turn_id = None;
        session.pending_turn_id = None;
        session.state = "ready".to_string();
        let stored_turn = session
            .turns
            .iter_mut()
            .find(|candidate| candidate.turn_id == turn.turn_id)
            .unwrap();
        stored_turn.state = "finished".to_string();
        stored_turn.final_answer = Some("delete this answer".to_string());
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ChatMessageDelete {
            session_id: "session_a".to_string(),
            turn_id: turn.turn_id.clone(),
            role: "user".to_string(),
            role_index: 1,
        },
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        event,
        WireEvent::ChatMessageDeleted { role, role_index: 1, .. } if role == "user"
    ));

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ChatMessageDelete {
            session_id: "session_a".to_string(),
            turn_id: turn.turn_id.clone(),
            role: "assistant".to_string(),
            role_index: 0,
        },
    )
    .unwrap();

    let session = state
        .sessions
        .lock()
        .unwrap()
        .get("session_a")
        .unwrap()
        .clone();
    let stored_turn = session
        .turns
        .iter()
        .find(|candidate| candidate.turn_id == turn.turn_id)
        .unwrap();
    assert_eq!(
        stored_turn
            .user_entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        vec!["original task"]
    );
    assert!(stored_turn.final_answer.is_none());
    assert!(!session
        .messages
        .iter()
        .any(|message| message.text == "delete this supplement"
            || message.text == "delete this answer"));

    let history = read_all_history_records(
        &current_session_store(&state)
            .unwrap()
            .history_path_for_session("session_a"),
    )
    .unwrap();
    let serialized = serde_json::to_string(&history).unwrap();
    assert!(serialized.contains("original task"));
    assert!(!serialized.contains("delete this supplement"));
    assert!(!serialized.contains("delete this answer"));
}

#[test]
fn chat_message_delete_rejects_an_active_turn_without_touching_raw_log() {
    let state = routing_test_state();
    let turn = start_web_turn(&state, "session_a", "still executing").unwrap();

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ChatMessageDelete {
            session_id: "session_a".to_string(),
            turn_id: turn.turn_id,
            role: "user".to_string(),
            role_index: 0,
        },
    )
    .unwrap_err();
    assert_eq!(error, "active_turn_message_delete_not_allowed");
    let raw = std::fs::read_to_string(
        current_session_store(&state)
            .unwrap()
            .history_path_for_session("session_a"),
    )
    .unwrap();
    assert!(raw.contains("still executing"));
}

#[test]
fn production_semantic_envelope_has_one_sequence_and_one_nested_event() {
    let envelope = semantic_event_envelope(
        42,
        WireEvent::SessionRenamed {
            session_id: "session_a".to_string(),
            display_name: "Renamed".to_string(),
        },
    );
    let wire = serde_json::to_value(envelope).unwrap();
    assert_eq!(wire["type"], "semantic_event");
    assert_eq!(wire["event_seq"], 42);
    assert_eq!(wire["event"]["type"], "session_renamed");
    assert_eq!(wire["event"]["session_id"], "session_a");
    assert!(wire.get("session_id").is_none());
}

#[test]
fn reliable_mutation_returns_only_ack_while_authoritative_result_is_enveloped() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "ENVELOPE_ONLY_MUTATION");
    let command_id = "rename_envelope_only";
    assert!(reserve_command_dedup(&state, command_id).unwrap().is_none());
    let mut live = state.events.subscribe();
    let completion = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: Some(command_id.to_string()),
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::SessionRename {
                session_id: session_id.clone(),
                display_name: "Envelope only".to_string(),
            },
        },
    );
    assert!(completion.event.is_none());
    assert!(matches!(
        completion.ack,
        Some(WireEvent::CommandAck {
            status: CommandAckStatus::Committed,
            ..
        })
    ));
    let envelope = serde_json::to_value(live.try_recv().unwrap()).unwrap();
    assert_eq!(envelope["type"], "semantic_event");
    assert_eq!(envelope["event_seq"], 1);
    assert_eq!(envelope["event"]["type"], "session_renamed");
    assert_eq!(envelope["event"]["session_id"], session_id);
}

#[test]
fn lagged_live_receiver_requires_a_fresh_snapshot_baseline() {
    let state = routing_test_state();
    let mut receiver = state.events.subscribe();
    let count = EVENT_CHANNEL_CAPACITY + 17;
    for ordinal in 0..count {
        publish_semantic(
            &state,
            WireEvent::SessionRenamed {
                session_id: "session_a".to_string(),
                display_name: format!("rename-{ordinal}"),
            },
        );
    }
    assert!(matches!(
        receiver.try_recv(),
        Err(broadcast::error::TryRecvError::Lagged(_))
    ));
    assert_eq!(state.semantic_delivery.baseline(), count as u64);
    assert!(!current_mem_state(&state)
        .unwrap()
        .layout
        .memory_dir()
        .join("web_events.ndjson")
        .exists());
}

#[test]
fn command_dedup_is_process_local_and_does_not_write_workspace_state() {
    let state = routing_test_state();
    let command_id = "rename_1";
    assert!(reserve_command_dedup(&state, command_id).unwrap().is_none());
    finish_command_dedup(
        &state,
        command_id,
        CommandDedupState::Committed {
            event: None,
            serialized_event: None,
        },
    )
    .unwrap();
    assert!(matches!(
        reserve_command_dedup(&state, command_id).unwrap(),
        Some(CommandDedupState::Committed { .. })
    ));
    assert!(!current_mem_state(&state)
        .unwrap()
        .layout
        .memory_dir()
        .join("web_command_dedup.json")
        .exists());

    let mut restarted = CommandDedupCache::default();
    assert!(restarted.reserve(command_id).unwrap().is_none());
}

#[test]
fn corrupt_mcp_config_is_backed_up_without_blocking_web_startup() {
    let data_dir = std::env::temp_dir().join(unique_web_id("corrupt_mcp_config"));
    let space = ".mcp_recovery";
    let memory_dir = RuntimeDataLayout::new(&data_dir, space).memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();
    let path = memory_dir.join("mcp_servers.json");
    std::fs::write(&path, b"not-json").unwrap();

    let mem = WebMemState::new(data_dir.clone(), space.to_string()).unwrap();
    assert!(mem.mcp_configs.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]\n");
    let backups = std::fs::read_dir(&memory_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("mcp_servers.json.mcp-config-corrupt-backup-")
        })
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read(backups[0].path()).unwrap(), b"not-json");
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn corrupt_worker_role_library_is_backed_up_without_blocking_web_startup() {
    let data_dir = std::env::temp_dir().join(unique_web_id("corrupt_worker_roles"));
    let space = ".worker_role_recovery";
    let memory_dir = RuntimeDataLayout::new(&data_dir, space).memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();
    let path = role_library_path(&memory_dir);
    std::fs::write(&path, b"not-json").unwrap();

    let mem = WebMemState::new(data_dir.clone(), space.to_string()).unwrap();
    assert_eq!(mem.role_library, WorkerRoleLibrary::default());
    assert_eq!(
        load_role_library(&path).unwrap(),
        WorkerRoleLibrary::default()
    );
    let backups = std::fs::read_dir(&memory_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("worker_roles.json.worker-roles-corrupt-backup-")
        })
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read(backups[0].path()).unwrap(), b"not-json");
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn oversized_worker_role_library_is_moved_aside_without_loading_it_into_memory() {
    let data_dir = std::env::temp_dir().join(unique_web_id("oversized_worker_roles"));
    let space = ".worker_role_oversized_recovery";
    let memory_dir = RuntimeDataLayout::new(&data_dir, space).memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();
    let path = role_library_path(&memory_dir);
    let original = vec![b'x'; MAX_ROLE_FILE_BYTES as usize + 1];
    std::fs::write(&path, &original).unwrap();

    let mem = WebMemState::new(data_dir.clone(), space.to_string()).unwrap();
    assert_eq!(mem.role_library, WorkerRoleLibrary::default());
    let backup = std::fs::read_dir(&memory_dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("worker_roles.json.worker-roles-corrupt-backup-")
        })
        .unwrap();
    assert_eq!(
        std::fs::metadata(backup.path()).unwrap().len(),
        original.len() as u64
    );
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn structurally_invalid_worker_role_library_is_quarantined_on_startup() {
    let data_dir = std::env::temp_dir().join(unique_web_id("invalid_worker_roles"));
    let space = ".worker_role_validation_recovery";
    let memory_dir = RuntimeDataLayout::new(&data_dir, space).memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();
    let path = role_library_path(&memory_dir);
    let original = br#"{"roles":[{"id":"bad id","name":"Broken","description":"Invalid id"},{"id":"role_valid","name":"Reviewer","description":"Review"}],"groups":[]}"#;
    std::fs::write(&path, original).unwrap();

    let mem = WebMemState::new(data_dir.clone(), space.to_string()).unwrap();
    assert_eq!(mem.role_library.roles.len(), 1);
    assert_eq!(mem.role_library.roles[0].id, "role_valid");
    let backup = std::fs::read_dir(&memory_dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("worker_roles.json.worker-roles-corrupt-backup-")
        })
        .unwrap();
    assert_eq!(std::fs::read(backup.path()).unwrap(), original);
    let _ = std::fs::remove_dir_all(data_dir);
}

#[test]
fn corrupt_session_index_record_is_backed_up_while_valid_sessions_remain_usable() {
    let memory_dir = std::env::temp_dir().join(unique_web_id("corrupt_session_index"));
    let store = SessionStore::new(&memory_dir);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();
    let valid = StoredSession {
        model_endpoint_id: None,
        model_endpoint_ids: Vec::new(),
        reasoning_effort_override: None,
        endpoint_reasoning_efforts: BTreeMap::new(),
        endpoint_max_input_tokens: BTreeMap::new(),
        telemetry_reset_at_ms: None,
        session_id: "session-valid".to_string(),
        display_name: "Recovered".to_string(),
        created_at_ms: 1,
        updated_at_ms: 2,
        current_dir: memory_dir.display().to_string(),
        profile: StoredSessionProfile::default(),
        env: BTreeMap::new(),
        env_overrides: None,
        mcp_server_ids: Vec::new(),
        state: StoredSessionState::Ready,
        last_turn_id: None,
        raw_chat_history_path: memory_dir
            .join("sessions/session-valid/raw_chat_history.jsonl")
            .display()
            .to_string(),
        group_id: None,
        ordinal: 0,
        work_instruction_selected_files: None,
    };
    let valid_line = serde_json::to_string(&valid).unwrap();
    let original = format!("{valid_line}\nnot-json\n");
    std::fs::write(store.index_path(), &original).unwrap();

    let recovered = list_stored_sessions_resilient(&store).unwrap();
    assert_eq!(recovered, vec![valid]);
    assert_eq!(store.list_sessions().unwrap().len(), 1);
    let backups = std::fs::read_dir(store.sessions_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("index.jsonl.session-index-corrupt-backup-")
        })
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        std::fs::read_to_string(backups[0].path()).unwrap(),
        original
    );
    let _ = std::fs::remove_dir_all(memory_dir);
}

#[test]
fn concurrent_same_command_id_has_one_executor_but_distinct_ids_both_execute() {
    let cache = Arc::new(Mutex::new(CommandDedupCache::default()));
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let executions = Arc::new(AtomicUsize::new(0));
    let threads = (0..8)
        .map(|_| {
            let cache = Arc::clone(&cache);
            let barrier = Arc::clone(&barrier);
            let executions = Arc::clone(&executions);
            thread::spawn(move || {
                barrier.wait();
                if cache.lock().unwrap().reserve("same_id").unwrap().is_none() {
                    executions.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        })
        .collect::<Vec<_>>();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(executions.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(cache
        .lock()
        .unwrap()
        .reserve("different_id_a")
        .unwrap()
        .is_none());
    assert!(cache
        .lock()
        .unwrap()
        .reserve("different_id_b")
        .unwrap()
        .is_none());
}

#[test]
fn command_lanes_serialize_one_session_without_globally_serializing_other_sessions() {
    let state = routing_test_state();
    let command = |session_id: &str| ClientCommand::TurnCancel {
        session_id: session_id.to_string(),
        target_command_id: None,
    };
    let (_, session_a_first) = command_lane(&state, &command("session_a")).unwrap();
    let (_, session_a_second) = command_lane(&state, &command("session_a")).unwrap();
    let (_, session_b) = command_lane(&state, &command("session_b")).unwrap();
    assert!(Arc::ptr_eq(&session_a_first, &session_a_second));
    assert!(!Arc::ptr_eq(&session_a_first, &session_b));

    let held_a = session_a_first
        .enter(session_a_first.issue().unwrap())
        .unwrap();
    assert_eq!(session_a_second.serving_ticket(), 0);
    let held_b = session_b.enter(session_b.issue().unwrap()).unwrap();
    drop(held_b);
    drop(held_a);
    assert!(session_a_second
        .enter(session_a_second.issue().unwrap())
        .is_ok());
}

#[test]
fn completed_command_lanes_are_reclaimed_without_removing_a_lane_with_pending_tickets() {
    let state = routing_test_state();
    for ordinal in 0..256 {
        let command = ClientCommand::TurnCancel {
            session_id: format!("ephemeral-session-{ordinal}"),
            target_command_id: None,
        };
        let (key, lane) = command_lane(&state, &command).unwrap();
        let accepted = AcceptedCommandLane {
            key,
            ticket: lane.issue().unwrap(),
            lane: Arc::clone(&lane),
            lanes: Arc::clone(&state.command_lanes),
        };
        let guard = lane.enter(accepted.ticket).unwrap();
        drop(guard);
        drop(lane);
        drop(accepted);
    }
    assert!(
        state.command_lanes.lock().unwrap().is_empty(),
        "completed one-shot session IDs must not grow the lane map forever"
    );

    let command = ClientCommand::TurnCancel {
        session_id: "shared-pending-session".to_string(),
        target_command_id: None,
    };
    let (first_key, lane) = command_lane(&state, &command).unwrap();
    let first = AcceptedCommandLane {
        key: first_key,
        ticket: lane.issue().unwrap(),
        lane: Arc::clone(&lane),
        lanes: Arc::clone(&state.command_lanes),
    };
    let (second_key, same_lane) = command_lane(&state, &command).unwrap();
    let second = AcceptedCommandLane {
        key: second_key,
        ticket: same_lane.issue().unwrap(),
        lane: Arc::clone(&same_lane),
        lanes: Arc::clone(&state.command_lanes),
    };
    assert!(Arc::ptr_eq(&lane, &same_lane));
    let first_guard = lane.enter(first.ticket).unwrap();
    drop(first_guard);
    drop(first);
    assert_eq!(
        state.command_lanes.lock().unwrap().len(),
        1,
        "the map must retain the FIFO lane while a later accepted ticket exists"
    );
    let second_guard = same_lane.enter(second.ticket).unwrap();
    drop(second_guard);
    drop(lane);
    drop(same_lane);
    drop(second);
    assert!(state.command_lanes.lock().unwrap().is_empty());
}

#[test]
fn ticket_lane_is_fifo_even_when_a_later_waiter_is_scheduled_aggressively() {
    let lane = Arc::new(TicketCommandLane::default());
    let held = lane.enter(lane.issue().unwrap()).unwrap();
    let (order_tx, order_rx) = std::sync::mpsc::channel();

    let first = {
        let lane = Arc::clone(&lane);
        let order_tx = order_tx.clone();
        thread::spawn(move || {
            let ticket = lane.issue().unwrap();
            let _guard = lane.enter(ticket).unwrap();
            order_tx.send("first").unwrap();
        })
    };
    while lane.next_ticket() < 2 {
        thread::yield_now();
    }
    let second = {
        let lane = Arc::clone(&lane);
        thread::spawn(move || {
            let ticket = lane.issue().unwrap();
            let _guard = lane.enter(ticket).unwrap();
            order_tx.send("second").unwrap();
        })
    };
    while lane.next_ticket() < 3 {
        thread::yield_now();
    }
    drop(held);

    assert_eq!(order_rx.recv().unwrap(), "first");
    assert_eq!(order_rx.recv().unwrap(), "second");
    first.join().unwrap();
    second.join().unwrap();
}

#[test]
fn skipped_queue_full_ticket_does_not_block_the_next_accepted_command() {
    let lane = Arc::new(TicketCommandLane::default());
    let first_ticket = lane.issue().unwrap();
    let rejected_ticket = lane.issue().unwrap();
    let next_ticket = lane.issue().unwrap();
    let first = lane.enter(first_ticket).unwrap();
    lane.skip(rejected_ticket).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let waiter_lane = Arc::clone(&lane);
    let waiter = thread::spawn(move || {
        let _guard = waiter_lane.enter(next_ticket).unwrap();
        entered_tx.send(()).unwrap();
    });
    assert!(entered_rx.try_recv().is_err());
    drop(first);
    entered_rx.recv().unwrap();
    waiter.join().unwrap();
}

#[test]
fn global_writer_waits_for_all_session_readers_and_blocks_new_readers() {
    let barrier = Arc::new(RwLock::new(()));
    let reader_a = barrier.read().unwrap();
    let reader_b = barrier.read().unwrap();
    let (writer_entered_tx, writer_entered_rx) = std::sync::mpsc::channel();
    let (writer_release_tx, writer_release_rx) = std::sync::mpsc::channel();
    let writer_barrier = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        let _writer = writer_barrier.write().unwrap();
        writer_entered_tx.send(()).unwrap();
        writer_release_rx.recv().unwrap();
    });

    assert!(writer_entered_rx.try_recv().is_err());
    drop(reader_a);
    assert!(writer_entered_rx.try_recv().is_err());
    drop(reader_b);
    writer_entered_rx.recv().unwrap();
    assert!(barrier.try_read().is_err());
    writer_release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert!(barrier.read().is_ok());
}

#[test]
fn queued_command_from_old_mem_epoch_is_rejected_before_domain_execution() {
    let state = routing_test_state();
    *state.mem_epoch.write().unwrap() = 2;
    let completion = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: None,
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::SessionRename {
                session_id: "session_a".to_string(),
                display_name: "must not run".to_string(),
            },
        },
    );
    assert_eq!(
        completion.legacy_error.as_deref(),
        Some("command_mem_epoch_stale")
    );
    assert_ne!(
        state.sessions.lock().unwrap()["session_a"].display_name,
        "must not run"
    );
}

#[test]
fn all_accepted_command_cache_is_bounded_instead_of_evicting_ownership() {
    let state = routing_test_state();
    {
        let mut cache = state.command_dedup.lock().unwrap();
        for ordinal in 0..COMMAND_DEDUP_CAPACITY {
            assert!(cache
                .reserve(&format!("accepted_{ordinal}"))
                .unwrap()
                .is_none());
        }
    }

    assert!(matches!(
        reserve_command_dedup(&state, "one_too_many"),
        Err(error) if error == "command_dedup_capacity_exhausted"
    ));
    let cache = state.command_dedup.lock().unwrap();
    assert_eq!(cache.len(), COMMAND_DEDUP_CAPACITY);
    assert!(cache.contains("accepted_0"));
    assert!(!cache.contains("one_too_many"));
}

#[test]
fn core_acceptance_ack_is_correlated_live_control_not_semantic_delivery_data() {
    let state = routing_test_state();
    let command_id = "core_acceptance_control_ack";
    start_web_turn_with_command_id(
        &state,
        "session_a",
        "durable command awaiting Core",
        Some(command_id),
    )
    .unwrap();
    assert!(reserve_command_dedup(&state, command_id).unwrap().is_none());
    let baseline = state.semantic_delivery.baseline();
    let mut live = state.events.subscribe();
    mark_core_command_accepted(&state, "session_a", command_id);
    let event = live.try_recv().unwrap();
    assert!(
        matches!(event, WireEvent::CommandAck { command_id: ref actual, status: CommandAckStatus::Committed, .. } if actual == command_id)
    );
    assert_eq!(state.semantic_delivery.baseline(), baseline);
}

#[test]
fn persisted_turn_command_id_prevents_reexecution_after_terminal_ack_loss() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "DELIVERY_REPLAY");
    let command_id = "turn_submit_crash_window";
    let first = start_web_turn_with_command_id(
        &state,
        &session_id,
        "perform exactly once",
        Some(command_id),
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.turns.last_mut().unwrap().user_entries[0].delivery_state =
            Some(ChatCommandDeliveryState::CoreAccepted);
        session.active_turn_id = None;
        session.state = "ready".to_string();
    }
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .turns
            .last()
            .unwrap()
            .user_entries[0]
            .delivery_state,
        Some(ChatCommandDeliveryState::CoreAccepted)
    );

    let replay = handle_command_with_id(
        &state,
        TEST_PORT,
        Some(command_id),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "perform exactly once".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::TurnUpdated { turn, .. } = replay else {
        panic!("replay should return the original domain result")
    };
    assert_eq!(turn.turn_id, first.turn_id);
    assert_eq!(state.sessions.lock().unwrap()[&session_id].turns.len(), 1);
}

#[test]
fn pending_turn_identity_is_serialized_for_refresh_recovery() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "PENDING_SNAPSHOT");
    let pending = start_web_turn_with_command_id(
        &state,
        &session_id,
        "recover this pending intent",
        Some("submit-refresh"),
    )
    .unwrap();

    let snapshot = serde_json::to_value(snapshot_for(&state, TEST_PORT)).unwrap();
    let serialized = snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["session_id"] == session_id)
        .unwrap();
    assert_eq!(serialized["pending_turn_id"], pending.turn_id);
    assert!(serialized["active_turn_id"].is_null());
    assert_eq!(
        serialized["turns"][0]["user_entries"][0]["command_id"],
        "submit-refresh"
    );
}

#[test]
fn accepted_targeted_cancel_is_serialized_until_the_target_turn_finishes() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CANCELLING_SNAPSHOT");
    let pending = start_web_turn_with_command_id(
        &state,
        &session_id,
        "cancel and refresh",
        Some("submit-cancelling"),
    )
    .unwrap();

    let (context_id, worker_id) = primary_worker_scope(&state, &session_id).unwrap();
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnStarted {
            command_id: Some("submit-cancelling".to_string()),
        },
    );

    let mut events = state.events.subscribe();
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: Some("submit-cancelling".to_string()),
        },
    )
    .unwrap()
    .is_none());
    assert!(drain_wire_events(&mut events).iter().any(|event| matches!(
        event,
        WireEvent::TurnCancelling {
            session,
            target_command_id: Some(target_command_id),
        } if session.session_id == session_id
            && session.cancelling_turn_id.as_deref() == Some(pending.turn_id.as_str())
            && session.turns.iter().any(|turn| turn.turn_id == pending.turn_id
                && turn.state == "finished"
                && turn.completion.as_ref().and_then(|value| value["stop_reason"].as_str())
                    == Some("CancelledByUser"))
            && target_command_id == "submit-cancelling"
    )));

    let snapshot = serde_json::to_value(snapshot_for(&state, TEST_PORT)).unwrap();
    let serialized = snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["session_id"] == session_id)
        .unwrap();
    assert!(serialized["pending_turn_id"].is_null());
    assert_eq!(serialized["cancelling_turn_id"], pending.turn_id);
    assert_eq!(serialized["active_turn_id"], pending.turn_id);
    assert_eq!(serialized["turns"][0]["state"], "finished");
    assert_eq!(
        serialized["turns"][0]["completion"]["stop_reason"],
        "CancelledByUser"
    );
    assert_eq!(serialized["state"], "ready");
    assert!(serialized["workers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|worker| worker["state"] != "working"));
}

#[test]
fn late_core_working_events_cannot_revive_an_accepted_cancellation() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CANCELLING_LATE_EVENTS");
    let command_id = "submit-cancelling-late";
    let pending = start_web_turn_with_command_id(
        &state,
        &session_id,
        "cancel before late Core events",
        Some(command_id),
    )
    .unwrap();
    let (context_id, worker_id) = primary_worker_scope(&state, &session_id).unwrap();

    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: Some(command_id.to_string()),
        },
    )
    .unwrap()
    .is_none());

    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnStarted {
            command_id: Some(command_id.to_string()),
        },
    );
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(
        session.cancelling_turn_id.as_deref(),
        Some(pending.turn_id.as_str())
    );
    assert_eq!(
        session.active_turn_id.as_deref(),
        Some(pending.turn_id.as_str())
    );
    assert_eq!(session.pending_turn_id, None);
    assert_eq!(session.turns.last().unwrap().state, "finished");
    assert_eq!(
        session.turns.last().unwrap().completion.as_ref().unwrap()["stop_reason"],
        "CancelledByUser"
    );
    assert_eq!(session.state, "ready");
    assert!(session
        .workers
        .iter()
        .all(|worker| worker.state != "working"));
    drop(sessions);

    let snapshot = serde_json::to_value(snapshot_for(&state, TEST_PORT)).unwrap();
    let serialized = snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["session_id"] == session_id)
        .unwrap();
    assert_eq!(serialized["cancelling_turn_id"], pending.turn_id);
    assert_eq!(serialized["active_turn_id"], pending.turn_id);
    assert_eq!(serialized["state"], "ready");
    assert!(serialized["workers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|worker| worker["state"] != "working"));
}

#[test]
fn targeted_cancel_rejects_a_different_current_turn_without_mutation() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CANCEL_TARGET_MISMATCH");
    let pending = start_web_turn_with_command_id(
        &state,
        &session_id,
        "do not cancel the wrong turn",
        Some("submit-current"),
    )
    .unwrap();

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: Some("submit-other".to_string()),
        },
    )
    .unwrap_err();
    assert_eq!(error, "turn_cancel_target_mismatch");

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(
        session.pending_turn_id.as_deref(),
        Some(pending.turn_id.as_str())
    );
    assert_eq!(session.state, "ready");
    assert_eq!(session.turns.last().unwrap().state, "pending");
    assert!(session.turns.last().unwrap().completion.is_none());
}

#[test]
fn core_turn_started_immediately_publishes_authoritative_live_state() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CORE_STARTED_WIRE");
    let command_id = "core_started_wire_command";
    let pending_turn = start_web_turn_with_command_id(
        &state,
        &session_id,
        "wait for the Core boundary",
        Some(command_id),
    )
    .unwrap();
    let (context_id, worker_id) = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.state, "ready");
        assert_eq!(session.active_turn_id, None);
        assert_eq!(
            session.pending_turn_id.as_deref(),
            Some(pending_turn.turn_id.as_str())
        );
        assert_eq!(session.turns.last().unwrap().state, "pending");
        assert!(session.workers.iter().all(|worker| worker.state == "ready"));
        let worker = session
            .workers
            .iter()
            .find(|worker| worker.worker_id == session.primary_worker_id)
            .unwrap();
        (worker.context_id.clone(), worker.worker_id.clone())
    };
    let mut events = state.events.subscribe();

    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnStarted {
            command_id: Some(command_id.to_string()),
        },
    );

    let published = drain_wire_events(&mut events);
    let started_turn = published
        .iter()
        .find_map(|event| match event {
            WireEvent::TurnStarted {
                session_id: event_session_id,
                context_id: event_context_id,
                worker_id: event_worker_id,
                turn,
            } => {
                assert_eq!(event_session_id, &session_id);
                assert_eq!(event_context_id, &context_id);
                assert_eq!(event_worker_id, &worker_id);
                Some(turn)
            }
            _ => None,
        })
        .expect("Core TurnStarted must immediately publish browser live state");
    assert_eq!(started_turn.turn_id, pending_turn.turn_id);
    assert_eq!(started_turn.state, "working");
    assert!(published
        .iter()
        .all(|event| !matches!(event, WireEvent::WorkerActivity { .. })));

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.state, "working");
    assert_eq!(
        session.active_turn_id.as_deref(),
        Some(pending_turn.turn_id.as_str())
    );
    assert_eq!(session.pending_turn_id, None);
    assert_eq!(session.turns.last().unwrap().state, "working");
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == worker_id)
            .unwrap()
            .state,
        "working"
    );
}

#[test]
fn unmatched_core_turn_started_does_not_activate_an_unrelated_pending_intent() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "UNMATCHED_CORE_STARTED");
    let pending_turn = start_web_turn_with_command_id(
        &state,
        &session_id,
        "this intent belongs to another command",
        Some("expected_command"),
    )
    .unwrap();
    let (context_id, worker_id) = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session.pending_turn_id.as_deref(),
            Some(pending_turn.turn_id.as_str())
        );
        let worker = session
            .workers
            .iter()
            .find(|worker| worker.worker_id == session.primary_worker_id)
            .unwrap();
        (worker.context_id.clone(), worker.worker_id.clone())
    };
    let mut events = state.events.subscribe();

    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnStarted {
            command_id: Some("different_command".to_string()),
        },
    );

    assert!(drain_wire_events(&mut events)
        .iter()
        .all(|event| !matches!(event, WireEvent::TurnStarted { .. })));
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.state, "ready");
    assert_eq!(session.active_turn_id, None);
    assert_eq!(
        session.pending_turn_id.as_deref(),
        Some(pending_turn.turn_id.as_str())
    );
    assert_eq!(session.turns.last().unwrap().state, "pending");
    assert!(session.workers.iter().all(|worker| worker.state == "ready"));
}

#[test]
fn restored_interrupted_session_marks_every_unfinished_turn() {
    let mut turns = vec![
        WebTurn {
            preview: None,
            turn_id: "older_unfinished".to_string(),
            state: "restored".to_string(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        },
        WebTurn {
            preview: None,
            turn_id: "persisted_last".to_string(),
            state: "restored".to_string(),
            created_at_ms: 2,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        },
    ];

    mark_restored_interrupted_turn(
        &mut turns,
        StoredSessionState::Interrupted,
        Some("persisted_last"),
        99,
    );

    assert!(turns.iter().all(|turn| turn.state == "interrupted"));
    assert!(turns.iter().all(|turn| turn.interrupted_at_ms == Some(99)));
}

#[test]
fn restored_interrupted_session_preserves_terminal_turns_and_needs_no_last_turn() {
    let terminal = WebTurn {
        preview: None,
        turn_id: "terminal_last".to_string(),
        state: "completed".to_string(),
        created_at_ms: 2,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: Some(json!({"stop_reason": "model_error"})),
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    let unfinished = WebTurn {
        preview: None,
        turn_id: "older_unfinished".to_string(),
        state: "restored".to_string(),
        created_at_ms: 1,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    let mut turns = vec![unfinished, terminal];

    mark_restored_interrupted_turn(&mut turns, StoredSessionState::Interrupted, None, 99);
    assert_eq!(turns[0].state, "interrupted");
    assert_eq!(turns[0].interrupted_at_ms, Some(99));
    assert_eq!(turns[1].state, "completed");

    let mut ready_turns = vec![WebTurn {
        preview: None,
        turn_id: "ready_unfinished".to_string(),
        state: "restored".to_string(),
        created_at_ms: 3,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    }];
    mark_restored_interrupted_turn(
        &mut ready_turns,
        StoredSessionState::Ready,
        Some("ready_unfinished"),
        99,
    );
    assert_eq!(ready_turns[0].state, "restored");
}

#[test]
fn aggregate_session_state_preserves_interrupted_until_real_activity_changes_it() {
    let ready_worker = WebWorker {
        worker_id: "worker".to_string(),
        context_id: "context".to_string(),
        display_name: "Worker".to_string(),
        ordinal: 0,
        state: "ready".to_string(),
        parent_worker_id: None,
    };
    assert_eq!(
        aggregate_web_session_state(std::slice::from_ref(&ready_worker), "interrupted"),
        "interrupted"
    );
    assert_eq!(
        aggregate_web_session_state(std::slice::from_ref(&ready_worker), "ready"),
        "ready"
    );

    let mut working = ready_worker.clone();
    working.state = "working".to_string();
    assert_eq!(
        aggregate_web_session_state(&[working], "interrupted"),
        "working"
    );

    let mut error = ready_worker.clone();
    error.state = "error".to_string();
    assert_eq!(
        aggregate_web_session_state(&[error], "interrupted"),
        "error"
    );

    let mut stopped = ready_worker;
    stopped.state = "stopped".to_string();
    assert_eq!(
        aggregate_web_session_state(&[stopped], "interrupted"),
        "stopped"
    );
    assert_eq!(
        aggregate_web_session_state(&[], "interrupted"),
        "interrupted"
    );
}

#[test]
fn interrupted_session_persists_without_an_active_or_pending_turn() {
    let state = routing_test_state();
    let sessions = state.sessions.lock().unwrap();
    let mut session = sessions["session_a"].clone();
    drop(sessions);
    session.state = "interrupted".to_string();
    session.active_turn_id = None;
    session.pending_turn_id = None;
    session.turns.push(WebTurn {
        preview: None,
        turn_id: "interrupted_turn".to_string(),
        state: "interrupted".to_string(),
        created_at_ms: 1,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    });

    let stored = stored_session_from_web_session(&state, &session);
    assert_eq!(stored.state, StoredSessionState::Interrupted);
    assert_eq!(stored.last_turn_id.as_deref(), Some("interrupted_turn"));
}

#[test]
fn web_turn_submit_revives_a_stopped_primary_worker_in_place() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "revive-stopped");
    let (old_worker_id, old_context_id) = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        (
            session.primary_worker_id.clone(),
            session.active_context_id.clone(),
        )
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        // The revived worker gets a fresh default HTTP model client. Keep it
        // local and fail-fast so this test exercises admission, not networking.
        session.runtime.settings.config.base_url = "http://127.0.0.1:9".to_string();
    }

    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("stop-before-revive"),
        ClientCommand::SessionStop {
            session_id: session_id.clone(),
        },
    )
    .unwrap();
    let started = Instant::now();
    while state
        .manager
        .lock()
        .unwrap()
        .statuses()
        .iter()
        .any(|status| status.state == CoreSessionWorkerLifecycleState::Running)
    {
        assert!(started.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(5));
    }

    let event = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("submit-after-revive"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "continue after stop".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("turn submit must return the authoritative turn");
    let WireEvent::TurnUpdated {
        session_id: event_session_id,
        turn,
    } = event
    else {
        panic!("turn submit must publish TurnUpdated");
    };
    assert_eq!(event_session_id, session_id);
    assert_eq!(turn.state, "pending");
    assert_eq!(turn.user_entries[0].text, "continue after stop");

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.workers.len(), 1);
    assert_ne!(session.primary_worker_id, old_worker_id);
    assert_eq!(session.contexts.len(), 1);
    assert_eq!(session.contexts[0].context_id, old_context_id);
    assert_eq!(
        session.contexts[0].worker_ids,
        vec![session.primary_worker_id.clone()]
    );
    assert_eq!(session.active_context_id, old_context_id);
    assert!(matches!(session.state.as_str(), "ready" | "working"));
    drop(sessions);

    let manager = std::mem::take(&mut *state.manager.lock().unwrap());
    manager.shutdown_all().unwrap();
}

#[test]
fn stopped_session_revival_restores_the_saved_dynamic_context() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "revive-with-context");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.config.base_url = "http://127.0.0.1:9".to_string();
    }
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("stop-with-context"),
        ClientCommand::SessionStop {
            session_id: session_id.clone(),
        },
    )
    .unwrap();
    let started = Instant::now();
    while state
        .manager
        .lock()
        .unwrap()
        .statuses()
        .iter()
        .any(|status| status.state == CoreSessionWorkerLifecycleState::Running)
    {
        assert!(started.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(5));
    }

    let snapshot = agent_core::DynamicContextSnapshot {
        deltas: Vec::new(),
        native_exchanges: Vec::new(),
        last_observed_prompt_tokens: 4321,
        active_memo: Some("snapshot memo".to_string()),
        pending_forcible_memo_note: None,
        pending_interrupted_memo_note: None,
        active_timers: Vec::new(),
    };
    write_prompt_context_snapshot(&state, &session_id, &snapshot).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&session_id);
    assert!(path.exists());

    let event = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("submit-with-context"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "resume with context".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("turn submit must revive the worker");
    assert!(matches!(event, WireEvent::TurnUpdated { .. }));

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.restored_context_prompt_tokens, Some(4321));
    assert_eq!(session.active_memo.as_deref(), Some("snapshot memo"));
    assert!(!path.exists());
    drop(sessions);

    let manager = std::mem::take(&mut *state.manager.lock().unwrap());
    manager.shutdown_all().unwrap();
}

#[test]
fn runtime_shutdown_preserves_a_stopped_sessions_context_snapshot() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "snapshot-preserved");
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("stop-for-snapshot"),
        ClientCommand::SessionStop {
            session_id: session_id.clone(),
        },
    )
    .unwrap();
    let started = Instant::now();
    while state
        .manager
        .lock()
        .unwrap()
        .statuses()
        .iter()
        .any(|status| status.state == CoreSessionWorkerLifecycleState::Running)
    {
        assert!(started.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(5));
    }

    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&session_id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"last stop snapshot").unwrap();
    {
        let manager = state.manager.lock().unwrap();
        persist_prompt_context_snapshots(&state, &manager).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"last stop snapshot");
    std::fs::remove_file(&path).unwrap();

    let manager = std::mem::take(&mut *state.manager.lock().unwrap());
    manager.shutdown_all().unwrap();
}

#[test]
fn stale_turn_started_without_command_id_cannot_revive_an_interrupted_session() {
    let state = routing_test_state();
    let session_id = "session_a";
    let worker_id = state.sessions.lock().unwrap()[session_id]
        .primary_worker_id
        .clone();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.state = "interrupted".to_string();
        session.active_turn_id = None;
        session.pending_turn_id = None;
        session.turns.push(WebTurn {
            preview: None,
            turn_id: "old_interrupted_turn".to_string(),
            state: "interrupted".to_string(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        });
    }

    assert!(activate_core_started_turn(&state, session_id, &worker_id, None).is_none());
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[session_id].state, "interrupted");
    assert_eq!(
        sessions[session_id].turns.last().unwrap().state,
        "interrupted"
    );
}

#[test]
fn stale_started_event_is_isolated_to_its_session() {
    let state = routing_test_state();
    let worker_a = state.sessions.lock().unwrap()["session_a"]
        .primary_worker_id
        .clone();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut("session_a").unwrap().state = "interrupted".to_string();
        sessions.get_mut("session_b").unwrap().state = "ready".to_string();
    }

    assert!(activate_core_started_turn(
        &state,
        "session_a",
        &worker_a,
        Some("stale_before_restart"),
    )
    .is_none());
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_a"].state, "interrupted");
    assert_eq!(sessions["session_b"].state, "ready");
    assert_eq!(sessions["session_b"].active_turn_id, None);
    assert_eq!(sessions["session_b"].pending_turn_id, None);
}

#[test]
fn stale_turn_started_cannot_revive_an_interrupted_turn_but_new_pending_turn_can_start() {
    let _home_sandbox = home_sandbox_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let worker_id = state.sessions.lock().unwrap()[session_id]
        .primary_worker_id
        .clone();
    let stale_command_id = "stale_before_restart";
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.state = "interrupted".to_string();
        session.turns.push(WebTurn {
            preview: None,
            turn_id: "interrupted_turn".to_string(),
            state: "interrupted".to_string(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: vec![WebTurnUserEntry {
                kind: "task".to_string(),
                text: "old work".to_string(),
                attachments: Vec::new(),
                created_at_ms: 1,
                timeline_seq: None,
                command_id: Some(stale_command_id.to_string()),
                delivery_state: Some(ChatCommandDeliveryState::CoreAccepted),
                worker_roles: Vec::new(),
            }],
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        });
    }

    assert!(
        activate_core_started_turn(&state, session_id, &worker_id, Some(stale_command_id),)
            .is_none()
    );
    {
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions[session_id].state, "interrupted");
        assert_eq!(
            sessions[session_id].turns.last().unwrap().state,
            "interrupted"
        );
    }

    let new_turn = start_web_turn_with_command_id(
        &state,
        session_id,
        "new work after restart",
        Some("new_after_restart"),
    )
    .unwrap();
    let started =
        activate_core_started_turn(&state, session_id, &worker_id, Some("new_after_restart"))
            .expect("a registered new pending command may start");
    assert_eq!(started.0.turn_id, new_turn.turn_id);
    assert_eq!(started.0.state, "working");
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[session_id].state, "working");
    assert_eq!(sessions[session_id].turns[0].state, "interrupted");
}

#[test]
fn core_runtime_process_restart_marks_running_session_and_latest_unfinished_turn_interrupted_without_redrive(
) {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("restart_interrupted_session"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restart_interrupted_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let session_id = create_session(
        &state,
        Some("Interrupted on restart".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let turn = start_web_turn_with_command_id(
        &state,
        &session_id,
        "do not resume this command after restart",
        Some("accepted_before_restart"),
    )
    .unwrap();
    {
        let store = current_session_store(&state).unwrap();
        let stored = store.load_session(&session_id).unwrap().unwrap();
        assert_eq!(stored.state, StoredSessionState::Interrupted);
    }

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        1
    );

    {
        let sessions = restarted.sessions.lock().unwrap();
        let restored = &sessions[&session_id];
        assert_eq!(restored.state, "interrupted");
        assert_eq!(restored.active_turn_id, None);
        assert_eq!(restored.pending_turn_id, None);
        assert!(
            restored.restart_cwd_decision.is_none(),
            "a real restart on the same canonical cwd must not ask for a choice"
        );
        assert!(restored
            .workers
            .iter()
            .all(|worker| worker.state == "ready"));
        let restored_turn = restored
            .turns
            .iter()
            .find(|candidate| candidate.turn_id == turn.turn_id)
            .unwrap();
        assert_eq!(restored_turn.state, "interrupted");
        assert_eq!(restored_turn.final_answer, None);
        assert_eq!(restored_turn.completion, None);
    }

    thread::sleep(Duration::from_millis(30));
    assert!(drain_worker_events(&restarted)
        .iter()
        .all(|(_, _, _, event)| { !matches!(event, CoreSessionWorkerEvent::TurnStarted { .. }) }));
    let persisted = current_session_store(&restarted)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(persisted.state, StoredSessionState::Interrupted);

    let manager = {
        let mut guard = restarted.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

fn force_session_history_persistence_failure(state: &AppState, label: &str) -> PathBuf {
    let blocker = std::env::temp_dir().join(unique_web_id(label));
    std::fs::write(&blocker, b"not a directory").unwrap();
    state.mem.lock().unwrap().session_store = SessionStore::new(&blocker);
    blocker
}

#[test]
fn turn_image_parts_encodes_images_skips_files_and_fails_closed() {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(unique_web_id("image_parts"));
    std::fs::create_dir_all(&dir).unwrap();
    let png_bytes: [u8; 4] = [0x89, b'P', b'N', b'G'];
    let png = dir.join("shot.png");
    std::fs::write(&png, png_bytes).unwrap();
    let txt = dir.join("notes.txt");
    std::fs::write(&txt, b"hello").unwrap();
    let attachment = |id: &str, name: &str, path: String, bytes: usize| WebAttachment {
        id: id.to_string(),
        name: name.to_string(),
        path,
        bytes,
    };
    let attachments = vec![
        attachment(
            "img",
            "shot.png",
            png.display().to_string(),
            png_bytes.len(),
        ),
        attachment("txt", "notes.txt", txt.display().to_string(), 5),
    ];
    let parts = turn_image_parts(&attachments).unwrap();
    assert_eq!(parts.len(), 1, "only image files become image parts");
    assert_eq!(parts[0].media_type, "image/png");
    assert_eq!(
        parts[0].data,
        base64::engine::general_purpose::STANDARD.encode(png_bytes)
    );

    let oversized = attachment(
        "big",
        "big.png",
        String::new(),
        MAX_IMAGE_ATTACHMENT_BYTES + 1,
    );
    assert_eq!(
        turn_image_parts(std::slice::from_ref(&oversized)),
        Err("image_attachment_too_large".to_string())
    );

    let ghost = attachment(
        "ghost",
        "ghost.png",
        dir.join("missing.png").display().to_string(),
        4,
    );
    assert_eq!(
        turn_image_parts(std::slice::from_ref(&ghost)),
        Err("image_attachment_unreadable".to_string())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn failed_new_turn_persistence_rolls_back_all_in_memory_state() {
    let state = routing_test_state();
    let attachment = WebAttachment {
        id: "rollback_attachment".to_string(),
        name: "evidence.txt".to_string(),
        path: "/tmp/evidence.txt".to_string(),
        bytes: 8,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(attachment.clone());
    let before = state.sessions.lock().unwrap()["session_a"].clone();
    let blocker = force_session_history_persistence_failure(&state, "turn_persist_blocker");

    assert!(start_web_turn_with_command_id(
        &state,
        "session_a",
        "must not become a ghost turn",
        Some("failed_turn_command"),
    )
    .is_err());

    let after = &state.sessions.lock().unwrap()["session_a"];
    assert_eq!(after.active_turn_id, before.active_turn_id);
    assert_eq!(after.state, before.state);
    assert_eq!(after.turns.len(), before.turns.len());
    assert_eq!(after.messages.len(), before.messages.len());
    assert_eq!(after.attachments, vec![attachment]);
    let _ = std::fs::remove_file(blocker);
}

#[test]
fn failed_supplement_persistence_restores_entry_and_pending_attachments() {
    let state = routing_test_state();
    let turn = start_web_turn(&state, "session_a", "existing task").unwrap();
    let attachment = WebAttachment {
        id: "supplement_rollback_attachment".to_string(),
        name: "late.txt".to_string(),
        path: "/tmp/late.txt".to_string(),
        bytes: 4,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(attachment.clone());
    let blocker = force_session_history_persistence_failure(&state, "supplement_persist_blocker");

    assert!(append_turn_supplement_with_pending_attachments(
        &state,
        "session_a",
        "must not become a ghost supplement".to_string(),
        Some("failed_supplement_command"),
    )
    .is_err());

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions["session_a"];
    assert_eq!(
        session.active_turn_id.as_deref(),
        Some(turn.turn_id.as_str())
    );
    assert_eq!(session.turns.last().unwrap().user_entries.len(), 1);
    assert_eq!(session.attachments, vec![attachment]);
    drop(sessions);
    let _ = std::fs::remove_file(blocker);
}

#[test]
fn same_id_racing_across_sockets_has_one_owner_and_distinct_ids_all_execute() {
    const CONNECTIONS: usize = 12;
    let cache = Arc::new(Mutex::new(CommandDedupCache::default()));
    let barrier = Arc::new(std::sync::Barrier::new(CONNECTIONS));
    let same_id_owners = Arc::new(AtomicUsize::new(0));
    let distinct_id_owners = Arc::new(AtomicUsize::new(0));
    let threads = (0..CONNECTIONS)
        .map(|connection| {
            let cache = Arc::clone(&cache);
            let barrier = Arc::clone(&barrier);
            let same_id_owners = Arc::clone(&same_id_owners);
            let distinct_id_owners = Arc::clone(&distinct_id_owners);
            thread::spawn(move || {
                barrier.wait();
                let mut cache = cache.lock().unwrap();
                if cache
                    .reserve("same_command_from_every_socket")
                    .unwrap()
                    .is_none()
                {
                    same_id_owners.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                // Payload equality is irrelevant. A distinct command ID means
                // a distinct user intent and must not be content-deduplicated.
                if cache
                    .reserve(&format!("distinct_{connection}"))
                    .unwrap()
                    .is_none()
                {
                    distinct_id_owners.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        })
        .collect::<Vec<_>>();
    for thread in threads {
        thread.join().unwrap();
    }

    assert_eq!(same_id_owners.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        distinct_id_owners.load(std::sync::atomic::Ordering::SeqCst),
        CONNECTIONS
    );
}

#[test]
fn same_process_duplicate_id_reuses_terminal_result_without_a_second_handler_effect() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "ACK_LOSS_RETRY");
    let command_id = "rename_with_lost_ack";
    assert!(reserve_command_dedup(&state, command_id).unwrap().is_none());
    let completion = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: Some(command_id.to_string()),
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::SessionRename {
                session_id: session_id.clone(),
                display_name: "Committed once".to_string(),
            },
        },
    );
    assert!(matches!(
        completion.ack,
        Some(WireEvent::CommandAck {
            status: CommandAckStatus::Committed,
            ..
        })
    ));
    // A duplicate ID received while this fixed-capacity process-local record is
    // still resident reuses the result and never executes the handler again.
    // The browser does not automatically issue this duplicate after ACK loss.
    let resident = reserve_command_dedup(&state, command_id).unwrap().unwrap();
    assert!(matches!(resident, CommandDedupState::Committed { .. }));
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id].display_name,
        "Committed once"
    );
}

#[tokio::test]
async fn upgrade_endpoints_report_idle_status_and_gate_restart_on_pending() {
    let state = routing_test_state();
    let headers = HeaderMap::new();

    // Status is readable without auth in local mode (public_access = false).
    let response = upgrade_status(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers.clone(),
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("bounded status body");
    let status: serde_json::Value = serde_json::from_slice(&body).expect("json status");
    assert_eq!(status["phase"]["phase"], "idle");
    assert_eq!(
        status["current_version"],
        self_upgrade::current_workspace_version()
    );

    // Restart is rejected unless an upgrade is pending.
    let response = upgrade_restart(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers.clone(),
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);

    // Once pending, restart fires the notify instead of returning CONFLICT.
    self_upgrade::set_phase(
        &state.upgrade,
        self_upgrade::UpgradePhase::PendingRestart {
            current_version: "2.6.0".to_string(),
            pending_version: "v999.0.0".to_string(),
        },
    );
    let response = upgrade_restart(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers,
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
}

#[tokio::test]
async fn public_mode_upgrade_endpoints_require_the_access_token() {
    let mut state = routing_test_state();
    state.public_access = true;
    state.token = "secret-token".to_string();
    let headers = HeaderMap::new();

    let response = upgrade_status(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers.clone(),
        remote_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = upgrade_check(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers.clone(),
        remote_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = upgrade_apply(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers.clone(),
        remote_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = upgrade_restart(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers,
        remote_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn disconnect_after_acceptance_does_not_abort_queued_commands() {
    let (command_tx, command_rx) = tokio_mpsc::channel(2);
    let (result_tx, result_rx) = tokio_mpsc::unbounded_channel();
    let handled = Arc::new(AtomicUsize::new(0));
    let handled_worker = Arc::clone(&handled);
    let worker = tokio::spawn(run_ordered_blocking_queue(
        command_rx,
        result_tx,
        move |_: usize| {
            handled_worker.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
    ));
    command_tx.send(1).await.unwrap();
    command_tx.send(2).await.unwrap();
    drop(result_rx);
    drop(command_tx);
    worker.await.unwrap();
    assert_eq!(handled.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn ordered_browser_command_worker_continues_after_one_handler_panics() {
    let (command_tx, command_rx) = tokio_mpsc::channel(2);
    let (result_tx, mut result_rx) = tokio_mpsc::unbounded_channel();
    let worker = tokio::spawn(run_ordered_blocking_queue(
        command_rx,
        result_tx,
        |value: usize| {
            if value == 1 {
                panic!("simulated browser command panic");
            }
            Ok(value)
        },
    ));

    command_tx.send(1).await.unwrap();
    command_tx.send(2).await.unwrap();

    let first = result_rx.recv().await.unwrap().unwrap_err();
    assert!(
        first.starts_with("browser_command_worker_failed:"),
        "{first}"
    );
    assert_eq!(result_rx.recv().await.unwrap().unwrap(), 2);

    drop(command_tx);
    worker.await.unwrap();
}

#[tokio::test]
async fn command_results_from_different_sockets_may_reorder_but_keep_their_ids() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (slow_tx, slow_rx) = tokio_mpsc::channel(1);
    let (slow_result_tx, mut slow_result_rx) = tokio_mpsc::unbounded_channel();
    let slow_gate = Arc::clone(&gate);
    let slow_worker = tokio::spawn(run_ordered_blocking_queue(
        slow_rx,
        slow_result_tx,
        move |command_id: String| {
            let (released, wake) = &*slow_gate;
            let mut released = released.lock().unwrap();
            while !*released {
                released = wake.wait(released).unwrap();
            }
            Ok(command_id)
        },
    ));

    let (fast_tx, fast_rx) = tokio_mpsc::channel(1);
    let (fast_result_tx, mut fast_result_rx) = tokio_mpsc::unbounded_channel();
    let fast_worker = tokio::spawn(run_ordered_blocking_queue(
        fast_rx,
        fast_result_tx,
        |command_id: String| Ok(command_id),
    ));

    slow_tx.send("socket_a_command".to_string()).await.unwrap();
    fast_tx.send("socket_b_command".to_string()).await.unwrap();
    assert_eq!(
        fast_result_rx.recv().await.unwrap().unwrap(),
        "socket_b_command"
    );
    assert!(slow_result_rx.try_recv().is_err());

    {
        let (released, wake) = &*gate;
        *released.lock().unwrap() = true;
        wake.notify_all();
    }
    assert_eq!(
        slow_result_rx.recv().await.unwrap().unwrap(),
        "socket_a_command"
    );
    drop(slow_tx);
    drop(fast_tx);
    slow_worker.await.unwrap();
    fast_worker.await.unwrap();
}

#[tokio::test]
async fn ordered_browser_command_worker_keeps_async_runtime_responsive_and_results_ordered() {
    let (commands_tx, commands_rx) = tokio_mpsc::channel(4);
    let (results_tx, mut results_rx) = tokio_mpsc::unbounded_channel();
    let worker = tokio::spawn(run_ordered_blocking_queue(
        commands_rx,
        results_tx,
        |value: usize| {
            thread::sleep(Duration::from_millis(40));
            Ok(value)
        },
    ));
    commands_tx.send(1).await.unwrap();
    commands_tx.send(2).await.unwrap();

    let heartbeat = tokio::time::timeout(Duration::from_millis(20), async {
        tokio::time::sleep(Duration::from_millis(5)).await;
        "responsive"
    })
    .await
    .unwrap();
    assert_eq!(heartbeat, "responsive");
    assert_eq!(results_rx.recv().await.unwrap().unwrap(), 1);
    assert_eq!(results_rx.recv().await.unwrap().unwrap(), 2);
    drop(commands_tx);
    worker.await.unwrap();
}

#[tokio::test]
async fn browser_command_queue_is_bounded_under_click_flood() {
    let (commands_tx, mut commands_rx) = tokio_mpsc::channel::<usize>(2);
    commands_tx.try_send(1).unwrap();
    commands_tx.try_send(2).unwrap();
    assert!(matches!(
        commands_tx.try_send(3),
        Err(tokio_mpsc::error::TrySendError::Full(3))
    ));
    assert_eq!(commands_rx.recv().await, Some(1));
    assert_eq!(commands_rx.recv().await, Some(2));
}

#[test]
fn web_absolute_mem_layout_uses_the_selected_directory_directly() {
    let root = std::env::temp_dir().join(unique_web_id("absolute_mem_layout"));
    let data_dir = root.join("timem-config");
    let memory_dir = root.join("timem selected mem");
    let layout = web_layout_for_space(&data_dir, memory_dir.to_str().unwrap());

    assert_eq!(layout.memory_dir(), memory_dir);
    assert_eq!(
        layout.api_audit_file(),
        memory_dir.join("audit").join("api_audit.json")
    );
}

#[test]
fn parses_basic_web_launch_options() {
    let options = WebLaunchOptions::parse(&[
        "--port".to_string(),
        "12345".to_string(),
        "--space".to_string(),
        "web_test".to_string(),
        "--model".to_string(),
        "test-model".to_string(),
    ])
    .unwrap();

    assert_eq!(options.port, Some(12345));
    assert_eq!(options.space.as_deref(), Some("web_test"));
    assert_eq!(options.model.as_deref(), Some("test-model"));
    assert!(!options.public_access);
    assert!(!options.debug);
    assert!(options.open_browser);

    let headless =
        WebLaunchOptions::parse(&["--no-open".to_string(), "--public".to_string()]).unwrap();
    assert!(!headless.open_browser);
    assert!(headless.public_access);

    let advertised = WebLaunchOptions::parse(&[
        "--public".to_string(),
        "--public-host".to_string(),
        "10.125.112.83".to_string(),
    ])
    .unwrap();
    assert_eq!(advertised.public_host.as_deref(), Some("10.125.112.83"));

    let debug = WebLaunchOptions::parse(&["--debug".to_string(), "--no-open".to_string()]).unwrap();
    assert!(debug.debug);
    assert!(!debug.open_browser);
}

#[test]
fn parses_space_option_with_equals_form() {
    let options = WebLaunchOptions::parse(&["--space=/tmp/timem-equals".to_string()]).unwrap();
    assert_eq!(options.space.as_deref(), Some("/tmp/timem-equals"));
}

#[test]
fn preflight_classifies_help_version_and_run_without_eager_value_validation() {
    assert_eq!(
        preflight_web_args(&["--help".to_string()]).unwrap(),
        WebPreflight::Help
    );
    assert_eq!(
        preflight_web_args(&["-V".to_string()]).unwrap(),
        WebPreflight::Version
    );
    assert_eq!(
        preflight_web_args(&["--public".to_string()]).unwrap(),
        WebPreflight::Run
    );
    // Port range is checked after diagnostics are installed so a startup
    // configuration failure can still be recorded.
    assert_eq!(
        preflight_web_args(&["--port".to_string(), "1".to_string()]).unwrap(),
        WebPreflight::Run
    );
    assert!(WebLaunchOptions::parse(&["--port".to_string(), "1".to_string()]).is_err());
}

#[test]
fn preflight_rejects_usage_errors_before_memory_side_effects() {
    assert_eq!(
        preflight_web_args(&["--space".to_string()]).unwrap_err(),
        "missing_value:--space"
    );
    assert_eq!(
        preflight_web_args(&["--bogus".to_string()]).unwrap_err(),
        "unknown_option:--bogus"
    );
    for args in [
        vec!["--data-dir".to_string(), "/tmp/x".to_string()],
        vec!["--data-dir=/tmp/x".to_string()],
    ] {
        assert!(preflight_web_args(&args)
            .unwrap_err()
            .contains("unsupported_option:--data-dir"));
    }
}

#[test]
fn public_url_uses_explicit_host_without_placeholder() {
    assert_eq!(
        public_access_url(Some("10.125.112.83"), 14983, "token"),
        Some("http://10.125.112.83:14983/?token=token".to_string())
    );
    assert_eq!(
        public_access_url(Some("2001:db8::10"), 14983, "token"),
        Some("http://[2001:db8::10]:14983/?token=token".to_string())
    );
    let too_long = "a".repeat(254);
    for host in [
        "",
        "example.com/path",
        "example.com?x=1",
        "example.com#frag",
        "user@example.com",
        "example.com\nSet-Cookie: x=y",
        "example com",
        too_long.as_str(),
    ] {
        assert_eq!(
            public_access_url(Some(host), 14983, "token"),
            None,
            "{host}"
        );
    }
}

#[cfg(unix)]
#[test]
fn mcp_definition_is_mem_scoped_and_session_enablement_is_isolated() {
    let state = routing_test_state();
    let config = McpServerConfig {
        id: "demo".to_string(),
        name: "Demo MCP".to_string(),
        enabled: true,
        transport: agent_core::mcp::McpTransportConfig::Stdio {
            command: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                r#"while IFS= read -r line; do case "$line" in *\"method\":\"initialize\"*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{},"serverInfo":{"name":"fake","version":"1"},"instructions":"Use Demo MCP only after validating its input."}}';; *\"method\":\"tools/list\"*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"echo","description":"Echo","inputSchema":{"type":"object","properties":{}}}]}}';; esac; done"#.to_string(),
            ],
            env: BTreeMap::new(),
        },
        request_timeout_ms: 2_000,
    };

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::McpServerUpsert {
            session_id: "session_a".to_string(),
            config,
        },
    )
    .unwrap()
    .unwrap();
    assert!(matches!(event, WireEvent::McpUpdated { .. }));
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_a"].mcp_server_ids, vec!["demo"]);
    assert!(sessions["session_b"].mcp_server_ids.is_empty());
    assert_ne!(
        sessions["session_a"].mcp_config_revision,
        sessions["session_a"].applied_mcp_config_revision
    );
    drop(sessions);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mem = state.mem.lock().unwrap();
        assert!(mem.mcp_store.file().is_file());
        let connected = mcp_reports(&mem)
            .first()
            .is_some_and(|report| report.state == "connected" && !report.tools.is_empty());
        drop(mem);
        if connected {
            break;
        }
        assert!(Instant::now() < deadline, "MCP discovery did not finish");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        mcp_reports(&state.mem.lock().unwrap())[0].tools[0].action_name,
        "mcp_demo_mcp__echo"
    );
    assert_eq!(
        mcp_reports(&state.mem.lock().unwrap())[0]
            .instructions
            .as_deref(),
        Some("Use Demo MCP only after validating its input.")
    );

    assert!(apply_pending_session_mcp(&state, "session_a").unwrap());
    assert!(!apply_pending_session_mcp(&state, "session_a").unwrap());
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(
        sessions["session_a"].mcp_config_revision,
        sessions["session_a"].applied_mcp_config_revision
    );
    drop(sessions);
}

#[test]
fn mcp_toggle_is_deferred_until_the_next_new_turn_boundary() {
    let state = routing_test_state();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.mcp_configs.push(McpServerConfig {
            id: "deferred".to_string(),
            name: "Deferred".to_string(),
            enabled: true,
            transport: agent_core::mcp::McpTransportConfig::Stdio {
                command: "/bin/false".to_string(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            request_timeout_ms: 10,
        });
    }

    enable_mcp_for_session(&state, "session_a", true, Some("deferred")).unwrap();
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_a"].mcp_server_ids, vec!["deferred"]);
    let enabled_revision = sessions["session_a"].mcp_config_revision;
    assert_ne!(
        sessions["session_a"].mcp_config_revision,
        sessions["session_a"].applied_mcp_config_revision
    );
    drop(sessions);

    enable_mcp_for_session(&state, "session_a", true, Some("deferred")).unwrap();
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"].mcp_config_revision,
        enabled_revision,
        "repeating the same desired state must not create another pending revision"
    );

    enable_mcp_for_session(&state, "session_a", false, Some("deferred")).unwrap();
    let sessions = state.sessions.lock().unwrap();
    assert!(sessions["session_a"].mcp_server_ids.is_empty());
    assert_ne!(
        sessions["session_a"].mcp_config_revision,
        sessions["session_a"].applied_mcp_config_revision
    );
}

#[test]
fn deleting_mcp_definition_removes_it_from_every_session() {
    let state = routing_test_state();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.mcp_configs.push(McpServerConfig {
            id: "gone".to_string(),
            name: "Gone".to_string(),
            enabled: false,
            transport: agent_core::mcp::McpTransportConfig::Stdio {
                command: "/bin/false".to_string(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            request_timeout_ms: 10,
        });
        mem.mcp_store.save(&mem.mcp_configs).unwrap();
    }
    for session in state.sessions.lock().unwrap().values_mut() {
        session.mcp_server_ids.push("gone".to_string());
    }
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::McpServerDelete {
            server_id: "gone".to_string(),
        },
    )
    .unwrap();
    assert!(state
        .sessions
        .lock()
        .unwrap()
        .values()
        .all(|session| session.mcp_server_ids.is_empty()));
    assert!(state.mem.lock().unwrap().mcp_configs.is_empty());
}

#[test]
fn mcp_snapshot_redacts_secrets_and_edit_preserves_unmodified_values() {
    let state = routing_test_state();
    let config = McpServerConfig {
        id: "remote".to_string(),
        name: "Remote".to_string(),
        enabled: false,
        transport: agent_core::mcp::McpTransportConfig::StreamableHttp {
            url: "https://example.invalid/mcp".to_string(),
            headers: BTreeMap::from([
                ("Authorization".to_string(), "Bearer private".to_string()),
                ("X-Mode".to_string(), "read-only".to_string()),
            ]),
        },
        request_timeout_ms: 100,
    };
    upsert_mcp_server(&state, config).unwrap();
    let report = mcp_reports(&state.mem.lock().unwrap()).remove(0);
    let agent_core::mcp::McpTransportConfig::StreamableHttp { headers, .. } =
        &report.config.transport
    else {
        panic!("expected HTTP")
    };
    assert_eq!(headers["Authorization"], "****");
    assert_eq!(headers["X-Mode"], "read-only");

    let revealed = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::McpServerSecretsReveal {
            server_id: "remote".to_string(),
        },
    )
    .unwrap()
    .expect("secret reveal should reply only to the requesting socket");
    assert!(matches!(
        revealed,
        WireEvent::McpServerSecretsRevealed { ref server_id, ref values }
            if server_id == "remote"
                && values.get("Authorization").map(String::as_str) == Some("Bearer private")
                && !values.contains_key("X-Mode")
    ));

    let mut edited = report.config;
    edited.name = "Renamed".to_string();
    upsert_mcp_server(&state, edited).unwrap();
    let mem = state.mem.lock().unwrap();
    let agent_core::mcp::McpTransportConfig::StreamableHttp { headers, .. } =
        &mem.mcp_configs[0].transport
    else {
        panic!("expected HTTP")
    };
    assert_eq!(headers["Authorization"], "Bearer private");
}

#[test]
fn legacy_sse_snapshot_redacts_sensitive_headers() {
    let state = routing_test_state();
    upsert_mcp_server(
        &state,
        McpServerConfig {
            id: "legacy".to_string(),
            name: "Legacy SSE".to_string(),
            enabled: true,
            transport: agent_core::mcp::McpTransportConfig::Sse {
                url: "https://example.invalid/sse".to_string(),
                headers: BTreeMap::from([
                    ("Authorization".to_string(), "Bearer private".to_string()),
                    ("X-Mode".to_string(), "read-only".to_string()),
                ]),
            },
            request_timeout_ms: 100,
        },
    )
    .unwrap();
    let report = mcp_reports(&state.mem.lock().unwrap()).remove(0);
    let agent_core::mcp::McpTransportConfig::Sse { headers, .. } = report.config.transport else {
        panic!("expected SSE")
    };
    assert_eq!(headers["Authorization"], "****");
    assert_eq!(headers["X-Mode"], "read-only");
}

#[test]
fn web_shutdown_signal_names_cover_terminal_and_service_stops() {
    assert!(web_shutdown_signal_names().contains(&"Ctrl+C"));
    #[cfg(unix)]
    {
        assert!(web_shutdown_signal_names().contains(&"SIGTERM"));
        assert!(web_shutdown_signal_names().contains(&"SIGHUP"));
        assert!(web_shutdown_signal_names().contains(&"parent shell exit"));
    }
}

#[cfg(unix)]
#[test]
fn launch_parent_monitor_detects_shell_exit_and_ignores_a_live_parent() {
    assert!(!launch_parent_has_exited(42, 42));
    assert!(launch_parent_has_exited(42, 1));
    assert!(launch_parent_has_exited(42, 99));
    assert!(!launch_parent_has_exited(1, 1));
    assert!(!launch_parent_has_exited(0, 1));
}

#[test]
fn public_mode_trusts_loopback_callers_like_local_mode() {
    let mut state = routing_test_state();
    state.public_access = true;

    // Remote callers keep the strict token/cookie semantics.
    assert!(!authorized(
        &state,
        &AuthQuery { token: None },
        &HeaderMap::new()
    ));

    // Loopback callers are trusted exactly like the default loopback bind.
    assert!(authorized_token_or_cookie(
        &state,
        None,
        &loopback_host_headers(),
        SocketAddr::from(([127, 0, 0, 1], 41000))
    ));
    // IPv6 loopback is equally local.
    assert!(authorized_token_or_cookie(
        &state,
        None,
        &loopback_host_headers(),
        SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 41000))
    ));
    // The exemption fails closed without an inspectable Host header.
    assert!(!authorized_token_or_cookie(
        &state,
        None,
        &HeaderMap::new(),
        SocketAddr::from(([127, 0, 0, 1], 41000))
    ));
    // Same-machine non-loopback addresses stay remote for auth purposes.
    assert!(!authorized_token_or_cookie(
        &state,
        None,
        &HeaderMap::new(),
        SocketAddr::from(([192, 168, 0, 104], 41000))
    ));
    // A stale token left in local browser storage after a runtime restart
    // must not lock the loopback UI out: loopback trust ignores tokens.
    assert!(authorized_token_or_cookie(
        &state,
        Some("rotated-away-old-token"),
        &loopback_host_headers(),
        SocketAddr::from(([127, 0, 0, 1], 41000))
    ));
    // Remote callers presenting the same stale token stay rejected.
    assert!(!authorized_token_or_cookie(
        &state,
        Some("rotated-away-old-token"),
        &HeaderMap::new(),
        SocketAddr::from(([192, 168, 0, 104], 41000))
    ));
}

#[tokio::test]
async fn public_mode_loopback_requests_skip_the_token_but_keep_origin_guard() {
    let mut state = routing_test_state();
    state.public_access = true;

    // Loopback static entry serves without any token, like local mode.
    let response = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        loopback_host_headers(),
        loopback_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = health(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        loopback_host_headers(),
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    // DNS rebinding: a loopback-sourced request whose Host names a public
    // domain must not ride the tokenless loopback exemption.
    let response = health(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        rebound_host_headers(),
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // The loopback exemption must not bypass the cross-origin guard.
    let mut cross_origin = HeaderMap::new();
    cross_origin.insert(header::HOST, HeaderValue::from_static("127.0.0.1:12345"));
    cross_origin.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://evil.example"),
    );
    let response = health(
        State((state, TEST_PORT)),
        Query(AuthQuery { token: None }),
        cross_origin,
        loopback_client(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn public_web_launch_keeps_token_auth_and_reports_bind_mode() {
    let mut state = routing_test_state();
    assert!(!state.public_access);
    let local = snapshot_for(&state, TEST_PORT);
    assert_eq!(local.server.bind_host, "127.0.0.1");
    assert!(!local.server.public_access);

    state.public_access = true;
    let public = snapshot_for(&state, TEST_PORT);
    assert_eq!(public.server.bind_host, "0.0.0.0");
    assert!(public.server.public_access);
    assert!(!authorized(
        &state,
        &AuthQuery { token: None },
        &HeaderMap::new()
    ));
    assert!(!authorized(
        &state,
        &AuthQuery {
            token: Some("wrong".to_string()),
        },
        &HeaderMap::new()
    ));
    assert!(!authorized(
        &state,
        &AuthQuery {
            token: Some("te".to_string()),
        },
        &HeaderMap::new()
    ));
    assert!(!authorized(
        &state,
        &AuthQuery {
            token: Some("test-extra".to_string()),
        },
        &HeaderMap::new()
    ));
    assert!(authorized(
        &state,
        &AuthQuery {
            token: Some("test".to_string()),
        },
        &HeaderMap::new()
    ));

    let mut cookie_headers = HeaderMap::new();
    cookie_headers.insert(
        header::COOKIE,
        HeaderValue::from_static("timem_web_token=test"),
    );
    assert!(authorized(
        &state,
        &AuthQuery { token: None },
        &cookie_headers
    ));
    assert!(!authorized(
        &state,
        &AuthQuery {
            token: Some("te".to_string()),
        },
        &cookie_headers
    ));

    let mut partial_cookie_headers = HeaderMap::new();
    partial_cookie_headers.insert(
        header::COOKIE,
        HeaderValue::from_static("timem_web_token=te"),
    );
    assert!(!authorized(
        &state,
        &AuthQuery { token: None },
        &partial_cookie_headers
    ));

    let mut similar_cookie_headers = HeaderMap::new();
    similar_cookie_headers.insert(
        header::COOKIE,
        HeaderValue::from_static("x_timem_web_token=test"),
    );
    assert!(!authorized(
        &state,
        &AuthQuery { token: None },
        &similar_cookie_headers
    ));
}

#[tokio::test]
async fn local_static_web_entry_needs_no_token_and_public_entry_sets_auth_cookie() {
    let local_state = routing_test_state();
    let local = static_asset(
        State((local_state, TEST_PORT)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        remote_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(local.status(), StatusCode::OK);
    assert!(local.headers().get(header::SET_COOKIE).is_none());

    let mut state = routing_test_state();
    state.public_access = true;
    let denied = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        remote_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

    let allowed = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        HeaderMap::new(),
        remote_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(allowed.status(), StatusCode::OK);
    assert_eq!(
        allowed
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
        "timem_web_token_12345=test; Path=/; SameSite=Strict; HttpOnly; Max-Age=604800"
    );

    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("timem_web_token=test"),
    );
    let cookie_allowed = static_asset(
        State((state, TEST_PORT)),
        Query(AuthQuery { token: None }),
        headers,
        remote_client(),
        Uri::from_static("/assets/index-Dt1y9Jrn.js"),
    )
    .await;
    assert_ne!(cookie_allowed.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn reuses_the_same_authenticated_url_after_closing_and_reopening_a_page() {
    let state = routing_test_state();
    for _ in 0..3 {
        let response = static_asset(
            State((state.clone(), TEST_PORT)),
            Query(AuthQuery {
                token: Some("test".to_string()),
            }),
            HeaderMap::new(),
            loopback_client(),
            Uri::from_static("/"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }
}

// Process-level coverage for the corresponding shutdown/restart behavior is
// provided by scripts/web_runtime_lifecycle_smoke.sh in the production CI gate.
#[test]
fn restarts_timem_web_after_runtime_shutdown_with_the_same_data_and_port() {
    let smoke = include_str!("../../../../scripts/web_runtime_lifecycle_smoke.sh");
    assert!(smoke.contains("--port \"$first_port\""));
    assert!(smoke.contains("--space \"$test_root/lifecycle-mem\""));
    assert!(smoke.contains("kill -TERM"));
}

#[tokio::test]
async fn explicit_partial_public_static_token_does_not_fallback_to_cookie() {
    let mut state = routing_test_state();
    state.public_access = true;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("timem_web_token=test"),
    );
    let denied = static_asset(
        State((state, TEST_PORT)),
        Query(AuthQuery {
            token: Some("te".to_string()),
        }),
        headers,
        remote_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn api_origin_check_requires_same_host_when_origin_is_present() {
    assert!(request_origin_allowed(&HeaderMap::new()));

    let mut same_origin = HeaderMap::new();
    same_origin.insert(header::HOST, HeaderValue::from_static("127.0.0.1:12345"));
    same_origin.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://127.0.0.1:12345"),
    );
    assert!(request_origin_allowed(&same_origin));

    let mut cross_origin = HeaderMap::new();
    cross_origin.insert(header::HOST, HeaderValue::from_static("127.0.0.1:12345"));
    cross_origin.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://evil.example"),
    );
    assert!(!request_origin_allowed(&cross_origin));

    let mut missing_host = HeaderMap::new();
    missing_host.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://127.0.0.1:12345"),
    );
    assert!(!request_origin_allowed(&missing_host));
}

#[tokio::test]
async fn api_routes_reject_cross_origin_even_with_valid_token() {
    let state = routing_test_state();
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:12345"));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://evil.example"),
    );

    let denied = health(
        State((state, TEST_PORT)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        headers,
        remote_client(),
    )
    .await;

    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn upload_session_id_cannot_escape_upload_root_even_if_registered() {
    let state = routing_test_state();
    let malicious_session_id = "../escape";
    state.sessions.lock().unwrap().insert(
        malicious_session_id.to_string(),
        test_web_session(malicious_session_id, 9, "Bad Session".to_string()),
    );

    let result = store_upload(
        &state,
        malicious_session_id,
        "notes.md".to_string(),
        b"private notes",
    )
    .await;

    assert_eq!(result.unwrap_err(), "invalid_upload_session_id");
    assert!(!state.template.data_dir.join("escape").exists());
    assert!(!state
        .template
        .data_dir
        .join("web_uploads")
        .join("..")
        .join("escape")
        .exists());
}

#[test]
fn rejects_ports_outside_the_local_web_range() {
    let error = WebLaunchOptions::parse(&["--port".to_string(), "12344".to_string()]).unwrap_err();
    assert!(error.contains("12345..=23456"));

    let error = WebLaunchOptions::parse(&["--port".to_string(), "23457".to_string()]).unwrap_err();
    assert!(error.contains("12345..=23456"));
}

#[test]
fn rejects_invalid_numeric_launch_values_instead_of_silently_using_defaults() {
    assert_eq!(
        WebLaunchOptions::parse(&["--timeout".to_string(), "later".to_string()]).unwrap_err(),
        "invalid_timeout"
    );
    assert_eq!(
        WebLaunchOptions::parse(&["--max-llm-input".to_string(), "huge".to_string()]).unwrap_err(),
        "invalid_max_llm_input"
    );
    assert_eq!(
        WebLaunchOptions::parse(&["--max-llm-output".to_string()]).unwrap_err(),
        "missing_value:--max-llm-output"
    );
}

#[test]
fn generated_message_and_upload_ids_remain_unique_within_one_millisecond() {
    let ids = (0..2_000)
        .map(|_| unique_web_id("item"))
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 2_000);
}

#[test]
fn pending_upload_moves_into_the_submitted_user_entry_and_is_not_reinjected() {
    let state = routing_test_state();
    let session_id = "session_a";
    let attachment = WebAttachment {
        id: "upload_1".to_string(),
        name: "notes.md".to_string(),
        path: "/tmp/data/web_uploads/session_a/upload_1_notes.md".to_string(),
        bytes: 42,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(session_id)
        .unwrap()
        .attachments
        .push(attachment.clone());

    let turn = start_web_turn(&state, session_id, "inspect this file").unwrap();

    assert_eq!(turn.user_entries[0].attachments, vec![attachment.clone()]);
    assert!(state.sessions.lock().unwrap()[session_id]
        .attachments
        .is_empty());
    assert!(
        session_context(&state, session_id, &turn.user_entries[0].attachments)
            .unwrap()
            .unwrap()
            .contains("upload_1_notes.md")
    );
    let empty_context = session_context(&state, session_id, &[]).unwrap();
    assert!(!empty_context
        .as_deref()
        .unwrap_or("")
        .contains("upload_1_notes.md"));

    rollback_web_turn(&state, session_id, &turn.turn_id, vec![attachment.clone()]);
    assert_eq!(
        state.sessions.lock().unwrap()[session_id].attachments,
        vec![attachment]
    );
}

#[test]
fn rolling_back_a_failed_new_turn_preserves_interrupted_session_state() {
    let state = routing_test_state();
    let session_id = "session_a";
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(session_id).unwrap().state = "interrupted".to_string();
    }
    let turn = start_web_turn_with_command_id(
        &state,
        session_id,
        "new work that fails before Core accepts it",
        Some("failed_after_restart"),
    )
    .unwrap();

    rollback_web_turn(&state, session_id, &turn.turn_id, Vec::new());

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[session_id];
    assert_eq!(session.state, "interrupted");
    assert_eq!(session.pending_turn_id, None);
    assert!(session
        .turns
        .iter()
        .all(|item| item.turn_id != turn.turn_id));
}

#[test]
fn pending_attachment_removal_is_session_scoped_and_deletes_the_stored_file() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_remove_attachment_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("upload_1_long-report-name.md");
    std::fs::write(&path, "test attachment").unwrap();
    let attachment = WebAttachment {
        id: "upload_1".to_string(),
        name: "long-report-name.md".to_string(),
        path: path.display().to_string(),
        bytes: 15,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(attachment);

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::AttachmentRemove {
            session_id: "session_a".to_string(),
            attachment_id: "upload_1".to_string(),
        },
    )
    .unwrap();

    assert!(matches!(
        event,
        Some(WireEvent::AttachmentRemoved {
            session_id,
            attachment_id,
        }) if session_id == "session_a" && attachment_id == "upload_1"
    ));
    assert!(state.sessions.lock().unwrap()["session_a"]
        .attachments
        .is_empty());
    assert!(!path.exists());
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::AttachmentRemove {
                session_id: "session_b".to_string(),
                attachment_id: "upload_1".to_string(),
            },
        )
        .unwrap_err(),
        "pending_attachment_not_found"
    );
    let _ = std::fs::remove_dir(&root);
}

#[test]
fn duplicate_pending_attachment_removal_is_idempotent_for_the_same_session() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(format!(
        "timem_web_duplicate_remove_attachment_{}",
        now_ms()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("upload_1_notes.md");
    std::fs::write(&path, "test attachment").unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(WebAttachment {
            id: "upload_1".to_string(),
            name: "notes.md".to_string(),
            path: path.display().to_string(),
            bytes: 15,
        });

    for _ in 0..5 {
        let event = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::AttachmentRemove {
                session_id: "session_a".to_string(),
                attachment_id: "upload_1".to_string(),
            },
        )
        .unwrap();
        assert!(matches!(
            event,
            Some(WireEvent::AttachmentRemoved {
                session_id,
                attachment_id,
            }) if session_id == "session_a" && attachment_id == "upload_1"
        ));
    }
    assert!(state.sessions.lock().unwrap()["session_a"]
        .attachments
        .is_empty());
    assert!(!path.exists());
    let _ = std::fs::remove_dir(&root);
}

#[test]
fn failed_pending_attachment_file_removal_restores_the_session_entry() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_restore_attachment_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let attachment = WebAttachment {
        id: "upload_restore".to_string(),
        name: "restore.md".to_string(),
        path: root.display().to_string(),
        bytes: 1,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(attachment.clone());

    assert_eq!(
        remove_pending_attachment(&state, "session_a", "upload_restore").unwrap_err(),
        "attachment_remove_failed"
    );
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"].attachments,
        vec![attachment]
    );
    std::fs::remove_dir(&root).unwrap();
}

#[test]
fn browser_commands_are_strictly_tagged_and_do_not_accept_unknown_variants() {
    let command = serde_json::from_str::<ClientCommand>(
        r#"{"type":"topic_reply","session_id":"session_1","topic_name":"core.request","request_id":"req_1","decision":"accept","payload":{}}"#,
    )
    .unwrap();
    assert!(matches!(command, ClientCommand::TopicReply { .. }));

    let rename = serde_json::from_str::<ClientCommand>(
        r#"{"type":"session_rename","session_id":"session_1","display_name":"Build agent"}"#,
    )
    .unwrap();
    assert!(matches!(rename, ClientCommand::SessionRename { .. }));

    let credential = serde_json::from_str::<ClientCommand>(
        r#"{"type":"session_api_key_update","session_id":"session_1","api_key":"secret"}"#,
    )
    .unwrap();
    assert!(matches!(
        credential,
        ClientCommand::SessionApiKeyUpdate { .. }
    ));
    let reveal = serde_json::from_str::<ClientCommand>(
        r#"{"type":"session_api_key_reveal","session_id":"session_1"}"#,
    )
    .unwrap();
    assert!(matches!(reveal, ClientCommand::SessionApiKeyReveal { .. }));

    let attachment_remove = serde_json::from_str::<ClientCommand>(
        r#"{"type":"attachment_remove","session_id":"session_1","attachment_id":"upload_1"}"#,
    )
    .unwrap();
    assert!(matches!(
        attachment_remove,
        ClientCommand::AttachmentRemove { .. }
    ));

    let request_context_compress = serde_json::from_str::<ClientCommand>(
        r#"{"type":"session_request_context_compress","session_id":"session_1"}"#,
    )
    .unwrap();
    assert!(matches!(
        request_context_compress,
        ClientCommand::SessionRequestContextCompress { ref session_id }
            if session_id == "session_1"
    ));
    assert!(serde_json::from_str::<ClientCommand>(
        r#"{"type":"session_request_context_compact","session_id":"session_1"}"#,
    )
    .is_err());

    let endpoint_upsert = serde_json::from_value::<ClientCommand>(json!({
        "type": "model_endpoint_upsert",
        "endpoint": {
            "id": "endpoint-json",
            "name": "JSON endpoint",
            "model": "test-model",
            "api_protocol": "openai-compatible",
            "response_protocol": "json",
            "base_url": "https://example.test/v1",
            "max_llm_input_tokens": 100000,
            "max_llm_output_tokens": 4096,
            "stream": true,
            "function_calling": true
        }
    }))
    .unwrap();
    assert!(matches!(
        endpoint_upsert,
        ClientCommand::ModelEndpointUpsert { endpoint }
            if endpoint.id.as_deref() == Some("endpoint-json")
                && endpoint.model == "test-model"
                && endpoint.function_calling
    ));

    let mem_switch =
        serde_json::from_str::<ClientCommand>(r#"{"type":"mem_switch","path":"/tmp/.test_mem"}"#)
            .unwrap();
    assert!(matches!(
        mem_switch,
        ClientCommand::MemSwitch { ref path, stop_running: false } if path == "/tmp/.test_mem"
    ));
    let confirmed_mem_switch = serde_json::from_str::<ClientCommand>(
        r#"{"type":"mem_switch","path":"/tmp/.test_mem","stop_running":true}"#,
    )
    .unwrap();
    assert!(matches!(
        confirmed_mem_switch,
        ClientCommand::MemSwitch { ref path, stop_running: true } if path == "/tmp/.test_mem"
    ));
    let legacy_mem_switch =
        serde_json::from_str::<ClientCommand>(r#"{"type":"mem_switch","space":".test_mem"}"#)
            .unwrap();
    assert!(matches!(
        legacy_mem_switch,
        ClientCommand::MemSwitch { ref path, stop_running: false } if path == ".test_mem"
    ));

    assert!(serde_json::from_str::<ClientCommand>(r#"{"type":"shell_exec"}"#).is_err());
}

#[test]
fn always_allow_topic_reply_promotes_session_bash_approval() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "ALWAYS_ALLOW_DONE");
    let worker_id = state.sessions.lock().unwrap()[&session_id]
        .primary_worker_id
        .clone();
    start_web_turn(&state, &session_id, "needs bash approval").unwrap();

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TopicReply {
            session_id: session_id.clone(),
            worker_id: Some(worker_id),
            topic_name: CORE_TOPIC_USER_APPROVAL_REQUEST.to_string(),
            request_id: Some("approval_1".to_string()),
            decision: "always_allow".to_string(),
            payload: json!({ "summary": "always allow bash for this session" }),
        },
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(
        session.runtime.settings.bash_approval_mode,
        BashApprovalMode::Approve
    );
    assert_eq!(session.runtime_profile.bash_approval, "approve");
}

#[test]
fn browser_open_uses_a_direct_argument_without_shell_interpolation() {
    let url = "http://127.0.0.1:12345/?token=test&name=a b";
    let (_program, args) = browser_command(url).expect("supported browser command");
    assert_eq!(args.last().and_then(|arg| arg.to_str()), Some(url));
}

#[test]
fn browser_auto_open_requires_a_local_graphical_session() {
    assert!(!browser_auto_open_allowed_for(true, true));
    assert!(!browser_auto_open_allowed_for(false, false));
    assert!(browser_auto_open_allowed_for(false, true));
}

#[test]
fn web_runtime_updates_only_accept_the_shared_runtime_config_keys() {
    assert!(matches!(
        runtime_config_field_from_key("TIMEM_MAX_LLM_OUTPUT"),
        Ok(agent_core::RuntimeConfigField::MaxOutput)
    ));
    assert_eq!(
        runtime_config_field_from_key("TIMEM_API_KEY").unwrap_err(),
        "unsupported_runtime_config_key"
    );
}

#[test]
fn session_model_service_config_allows_send_without_an_api_key() {
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions
            .get_mut("session_a")
            .unwrap()
            .runtime
            .settings
            .config
            .api_key
            .clear();
    }

    assert!(validate_session_model_service_config(&state, "session_a").is_ok());
}

#[test]
fn web_draft_model_service_config_allows_startup_without_an_api_key() {
    let config =
        model_service_config_for_web_launch(&WebLaunchOptions::default(), &HashMap::new()).unwrap();
    assert!(config.api_key.is_empty());
    assert_eq!(config.model, "qwen-plus");
    assert_eq!(
        config.interaction.tool_call_mode,
        agent_core::ToolCallMode::Auto
    );
}

#[test]
fn runtime_update_propagates_to_existing_sessions_and_new_session_defaults() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_runtime_update_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");
    let existing_session_id = state
        .sessions
        .lock()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let mut events = state.events.subscribe();

    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::RuntimeUpdate {
            key: "TIMEM_MODEL".to_string(),
            value: "future-session-model".to_string(),
        },
    )
    .unwrap()
    .is_none());

    let WireEvent::HostConfigUpdated {
        key,
        value,
        session_env_defaults,
    } = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| matches!(event, WireEvent::HostConfigUpdated { .. }))
        .expect("runtime update must publish refreshed session defaults")
    else {
        unreachable!()
    };
    assert_eq!(key, "TIMEM_MODEL");
    assert_eq!(value, "future-session-model");
    assert_eq!(
        session_env_defaults.get("TIMEM_MODEL").map(String::as_str),
        Some("future-session-model")
    );
    assert!(!session_env_defaults.contains_key("TIMEM_API_KEY"));
    // After propagation, existing sessions should be updated too
    assert_eq!(
        state.sessions.lock().unwrap()[&existing_session_id]
            .runtime_profile
            .model,
        "future-session-model"
    );
    let cached = current_session_store(&state)
        .unwrap()
        .load_session(&existing_session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        cached.env.get("TIMEM_MODEL").map(String::as_str),
        Some("future-session-model")
    );

    let created = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Future defaults".to_string()),
            workspace_dir: None,
            group_id: None,
            env: BTreeMap::new(),
        },
    )
    .unwrap();
    let Some(WireEvent::SessionCreated { session }) = created else {
        panic!("runtime-updated defaults must be visible on the next created session")
    };
    assert_eq!(session.runtime_profile.model, "future-session-model");
}

#[test]
fn session_runtime_update_is_scoped_and_persisted_without_changing_host_defaults() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_scoped_runtime_update_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");
    let untouched_session_id = state
        .sessions
        .lock()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let target_session_id = create_session(
        &state,
        Some("Scoped runtime".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let host_model = state.template.settings.lock().unwrap().config.model.clone();
    let untouched_model = state.sessions.lock().unwrap()[&untouched_session_id]
        .runtime_profile
        .model
        .clone();
    let mut events = state.events.subscribe();

    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionRuntimeUpdate {
            session_id: target_session_id.clone(),
            key: "TIMEM_MODEL".to_string(),
            value: "session-only-model".to_string(),
        },
    )
    .unwrap()
    .is_none());

    let event = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| matches!(event, WireEvent::SessionRuntimeConfigUpdated { .. }))
        .expect("scoped update should publish an event");
    assert!(matches!(
        event,
        WireEvent::SessionRuntimeConfigUpdated {
            ref session_id,
            ref key,
            ref value,
            ref runtime_profile,
        } if session_id == &target_session_id
            && key == "TIMEM_MODEL"
            && value == "session-only-model"
            && runtime_profile.model == "session-only-model"
    ));
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionRuntimeUpdate {
            session_id: target_session_id.clone(),
            key: "TIMEM_MAX_ROUNDS".to_string(),
            value: "200".to_string(),
        },
    )
    .unwrap()
    .is_none());
    let max_rounds_event = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| {
            matches!(
                event,
                WireEvent::SessionRuntimeConfigUpdated { key, .. }
                    if key == "TIMEM_MAX_ROUNDS"
            )
        })
        .expect("max steps update should publish an event");
    assert!(matches!(
        max_rounds_event,
        WireEvent::SessionRuntimeConfigUpdated {
            ref session_id,
            ref value,
            ref runtime_profile,
            ..
        } if session_id == &target_session_id
            && value == "200"
            && runtime_profile.max_rounds == "200"
    ));
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(
        sessions[&target_session_id].runtime_profile.model,
        "session-only-model"
    );
    assert_eq!(
        sessions[&target_session_id].runtime_profile.max_rounds,
        "200"
    );
    assert_eq!(
        sessions[&untouched_session_id].runtime_profile.model,
        untouched_model
    );
    drop(sessions);
    assert_eq!(
        state.template.settings.lock().unwrap().config.model,
        host_model
    );
    let stored = current_session_store(&state)
        .unwrap()
        .load_session(&target_session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.env.get("TIMEM_MODEL").map(String::as_str),
        Some("session-only-model")
    );
    assert_eq!(
        stored.env.get("TIMEM_MAX_ROUNDS").map(String::as_str),
        Some("200")
    );

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::take(&mut *guard)
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn web_startup_can_bootstrap_model_service_config_from_latest_session_cache() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_cached_bootstrap"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "cached_bootstrap_mem";
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = data_dir.join(space).display().to_string();
    state.template = Arc::new(template);
    set_test_mem(
        &state,
        data_dir.clone(),
        &data_dir.join(space).display().to_string(),
    );
    state.sessions.lock().unwrap().clear();

    create_session(
        &state,
        Some("Cached runtime".to_string()),
        Some(root.display().to_string()),
        BTreeMap::from([
            (
                "TIMEM_MODEL".to_string(),
                "cached-session-model".to_string(),
            ),
            (
                "TIMEM_API_KEY".to_string(),
                "cached-session-secret".to_string(),
            ),
        ]),
    )
    .unwrap();
    let store = current_session_store(&state).unwrap();
    let mut older = store.list_sessions().unwrap().remove(0);
    older.session_id = "older_cached_session".to_string();
    older.updated_at_ms = 1;
    older
        .env
        .insert("TIMEM_MODEL".to_string(), "older-model".to_string());
    older
        .env
        .insert("TIMEM_API_KEY".to_string(), "older-secret".to_string());
    store.upsert_session(&older).unwrap();

    let launch = WebLaunchOptions {
        space: Some(data_dir.join(space).display().to_string()),
        ..WebLaunchOptions::default()
    };
    let restored_template = WorkerTemplate::from_environment(&launch).unwrap();
    let settings = restored_template.settings.lock().unwrap();
    assert_eq!(settings.config.model, "cached-session-model");
    assert_eq!(settings.config.api_key, "cached-session-secret");
    assert_eq!(
        settings.config.interaction.tool_call_mode,
        agent_core::ToolCallMode::Auto
    );
}

#[test]
fn restored_interaction_cache_keeps_only_explicit_session_overrides() {
    let effective_env = BTreeMap::from([
        ("TIMEM_TOOL_CALL_MODE".to_string(), "inline".to_string()),
        ("TIMEM_PARALLEL_TOOL_CALLS".to_string(), "false".to_string()),
        ("TIMEM_MODEL".to_string(), "cached-model".to_string()),
    ]);
    let implicit = sanitize_restored_session_env(effective_env.clone(), &BTreeMap::new());
    assert!(!implicit.contains_key("TIMEM_TOOL_CALL_MODE"));
    assert!(!implicit.contains_key("TIMEM_PARALLEL_TOOL_CALLS"));
    assert_eq!(
        implicit.get("TIMEM_MODEL").map(String::as_str),
        Some("cached-model")
    );

    let explicit_overrides =
        BTreeMap::from([("TIMEM_TOOL_CALL_MODE".to_string(), "inline".to_string())]);
    let explicit = sanitize_restored_session_env(effective_env, &explicit_overrides);
    assert_eq!(
        explicit.get("TIMEM_TOOL_CALL_MODE").map(String::as_str),
        Some("inline")
    );
    assert!(!explicit.contains_key("TIMEM_PARALLEL_TOOL_CALLS"));
}

#[test]
fn generated_public_access_token_is_sixteen_hex_characters_and_rotates() {
    let tokens = (0..32)
        .map(|_| generate_token().unwrap())
        .collect::<std::collections::HashSet<_>>();

    assert_eq!(tokens.len(), 32);
    assert!(tokens.iter().all(|token| token.len() == 16));
    assert!(tokens
        .iter()
        .all(|token| token.chars().all(|character| character.is_ascii_hexdigit())));
}

#[test]
fn rejects_empty_turns_and_supplements_before_they_reach_core() {
    assert!(nonempty_text(" \n\t ".to_string(), "turn text").is_err());
    assert_eq!(
        nonempty_text("  retain text  ".to_string(), "supplement").unwrap(),
        "retain text"
    );
}

#[test]
fn embedded_frontend_assets_receive_browser_safe_content_types() {
    assert_eq!(mime_for_path("/index.html"), "text/html; charset=utf-8");
    assert_eq!(
        mime_for_path("/assets/index.js"),
        "application/javascript; charset=utf-8"
    );
    assert_eq!(mime_for_path("/timem_logo.png"), "image/png");
    assert_eq!(
        mime_for_path("/fonts/SpaceGrotesk-Latin-600.woff2"),
        "font/woff2"
    );
    assert_eq!(mime_for_path("/fonts/legacy.woff"), "font/woff");
    assert_eq!(mime_for_path("/fonts/legacy.ttf"), "font/ttf");
    assert_eq!(mime_for_path("/fonts/legacy.otf"), "font/otf");
    assert!(embedded_web_asset("/timem_logo.png").is_some());
}

#[test]
fn embedded_frontend_toolrepo_browser_does_not_render_readme_body() {
    let index = std::str::from_utf8(embedded_web_asset("/index.html").unwrap()).unwrap();
    let js_path = index
        .split('"')
        .find(|part| part.starts_with("/assets/index-") && part.ends_with(".js"))
        .expect("embedded frontend index js asset");
    let css_path = index
        .split('"')
        .find(|part| part.starts_with("/assets/index-") && part.ends_with(".css"))
        .expect("embedded frontend index css asset");
    let js = std::str::from_utf8(embedded_web_asset(js_path).unwrap()).unwrap();
    let css = std::str::from_utf8(embedded_web_asset(css_path).unwrap()).unwrap();

    assert!(js.contains("Tool directory tree"));
    assert!(js.contains("Collapse tool detail"));
    assert!(!js.contains("toolrepo-readme"));
    assert!(!js.contains(".readme})"));
    assert!(css.contains(".toolrepo-item.selected .toolrepo-item-main>svg"));
    assert!(!css.contains(".toolrepo-readme"));
}

#[test]
fn browser_responses_disable_referrer_leaks_and_remote_active_content() {
    let mut response = Response::new(axum::body::Body::empty());
    apply_browser_security_headers(&mut response);
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let policy = response.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(policy.contains("img-src 'self' data:"));
    assert!(policy.contains("font-src 'self' data:"));
    assert!(policy.contains("script-src 'self'"));
    assert!(!policy.contains("script-src 'self' 'unsafe-inline'"));
    assert!(policy.contains("form-action 'none'"));
    assert!(policy.contains("object-src 'none'"));
    assert!(policy.contains("frame-ancestors 'none'"));
}

#[test]
fn workspace_snapshot_deduplicates_registered_current_directory() {
    let template = WorkerTemplate {
        settings: Arc::new(Mutex::new(RuntimeSettings {
            config: ModelServiceConfig {
                interaction: Default::default(),
                model: "test-model".to_string(),
                base_url: "http://127.0.0.1".to_string(),
                api_key: "test".to_string(),
                http_headers: Default::default(),
                request_fields: Default::default(),
                timeout_secs: 1,
                max_llm_output_tokens: 1_024,
                max_llm_input_tokens: 10_000,
                api_protocol: agent_core::ApiProtocol::OpenAiCompatible,
                response_protocol: ResponseProtocolKind::default(),
                openai_compatible: agent_core::OpenAiCompatibleOptions::default(),
                http_transport: Default::default(),
            },
            bash_approval_mode: BashApprovalMode::Ask,
            work_instruction_mode: WorkInstructionLoadMode::Off,
            include_reasoning_in_context: true,
            max_rounds: agent_core::UNLIMITED_ROUND_BUDGET,
        })),
        data_dir: PathBuf::from("/tmp/data"),
        initial_space: ".test_mem".to_string(),
        env: BTreeMap::new(),
        current_dir: PathBuf::from("/work/a"),
        workspace_dirs: vec![PathBuf::from("/work/a"), PathBuf::from("/work/b")],
        reminder_tips_config: agent_core::ReminderTipsConfig::default(),
    };
    assert_eq!(web_workspace_dirs(&template), vec!["/work/a", "/work/b"]);
}

#[test]
fn upload_names_cannot_escape_the_session_upload_directory() {
    assert_eq!(
        sanitize_upload_name("../../report.txt").unwrap(),
        "report.txt"
    );
    assert_eq!(
        sanitize_upload_name("review notes?.md").unwrap(),
        "review_notes_.md"
    );
    assert!(sanitize_upload_name("..").is_err());
    assert_eq!(sanitize_upload_name(&"a".repeat(300)).unwrap().len(), 160);
}

#[test]
fn session_create_returns_the_complete_session_to_the_requesting_browser() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_create_session_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Review".to_string()),
            group_id: None,
            workspace_dir: Some(root.display().to_string()),
            env: BTreeMap::new(),
        },
    )
    .unwrap()
    .expect("session creation must return a direct browser event");

    let WireEvent::SessionCreated { session } = event else {
        panic!("unexpected session creation response")
    };
    assert_eq!(session.display_name, "Review");
    assert_eq!(
        PathBuf::from(&session.current_dir).canonicalize().unwrap(),
        root.canonicalize().unwrap()
    );
    assert!(state
        .sessions
        .lock()
        .unwrap()
        .contains_key(&session.session_id));
}

#[test]
fn unnamed_sessions_use_the_next_available_untitled_number() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_untitled_sessions"));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), "untitled_sessions_mem");
    state.sessions.lock().unwrap().clear();

    let reserved = create_session(
        &state,
        Some("Untitled 2".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let first = create_session(
        &state,
        None,
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let third = create_session(
        &state,
        Some("   ".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[&reserved].display_name, "Untitled 2");
    assert_eq!(sessions[&first].display_name, "Untitled 1");
    assert_eq!(sessions[&third].display_name, "Untitled 3");
    drop(sessions);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn new_session_does_not_inherit_mem_enabled_mcp_servers() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_new_session_mcp"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    state.template = Arc::new(template);
    set_test_mem(&state, data_dir, "new_session_mcp_mem");
    state.sessions.lock().unwrap().clear();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.mcp_configs.push(McpServerConfig {
            id: "available".to_string(),
            name: "Available MCP".to_string(),
            enabled: true,
            transport: agent_core::mcp::McpTransportConfig::Stdio {
                command: "/bin/false".to_string(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            request_timeout_ms: 10,
        });
        mem.mcp_store.save(&mem.mcp_configs).unwrap();
    }

    let session_id = create_session(
        &state,
        Some("No inherited MCP".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert!(session.mcp_server_ids.is_empty());
    assert_eq!(session.mcp_config_revision, 0);
    assert_eq!(session.applied_mcp_config_revision, 0);
    drop(sessions);

    let stored = current_session_store(&state)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert!(stored.mcp_server_ids.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_create_accepts_an_unregistered_absolute_workspace_directory() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_select_workspace_{}", now_ms()));
    let registered = root.join("registered");
    let selected = root.join("selected elsewhere");
    std::fs::create_dir_all(&registered).unwrap();
    std::fs::create_dir_all(&selected).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = registered.clone();
    template.workspace_dirs = vec![registered];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Selected workspace".to_string()),
            group_id: None,
            workspace_dir: Some(selected.display().to_string()),
            env: BTreeMap::new(),
        },
    )
    .unwrap()
    .expect("session creation must succeed for an explicitly selected directory");

    let WireEvent::SessionCreated { session } = event else {
        panic!("expected SessionCreated")
    };
    assert_eq!(
        PathBuf::from(session.current_dir).canonicalize().unwrap(),
        selected.canonicalize().unwrap()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_workspace_selection_rejects_relative_missing_and_file_paths() {
    let root = std::env::temp_dir().join(format!("timem_web_invalid_workspace_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("not-a-directory.txt");
    std::fs::write(&file, "test").unwrap();
    let state = routing_test_state();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs.clear();

    assert_eq!(
        template
            .resolve_workspace(Some("relative/path"))
            .unwrap_err(),
        "workspace_must_be_absolute"
    );
    assert_eq!(
        template
            .resolve_workspace(Some(root.join("missing").to_str().unwrap()))
            .unwrap_err(),
        "workspace_not_found"
    );
    assert_eq!(
        template
            .resolve_workspace(Some(file.to_str().unwrap()))
            .unwrap_err(),
        "workspace_not_directory"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_delete_stops_workers_and_removes_persisted_session() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_session_delete_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let created = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Disposable".to_string()),
            group_id: None,
            workspace_dir: Some(root.display().to_string()),
            env: BTreeMap::new(),
        },
    )
    .unwrap();
    let Some(WireEvent::SessionCreated { session }) = created else {
        panic!("expected SessionCreated")
    };
    let store = current_session_store(&state).unwrap();
    let session_dir = store
        .history_path_for_session(&session.session_id)
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(store.load_session(&session.session_id).unwrap().is_some());
    store
        .append_history_record(
            &session.session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "turn_delete".to_string(),
                created_at_ms: 1,
                kind: None,
                command_id: None,
                delivery_state: None,
                content: "delete this history".to_string(),
            },
        )
        .unwrap();
    assert!(session_dir.exists());

    let deleted = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionDelete {
            session_id: session.session_id.clone(),
        },
    )
    .unwrap();

    assert!(matches!(
        deleted,
        Some(WireEvent::SessionDeleted { session_id }) if session_id == session.session_id
    ));
    assert!(!state
        .sessions
        .lock()
        .unwrap()
        .contains_key(&session.session_id));
    assert!(store.load_session(&session.session_id).unwrap().is_none());
    assert!(!session_dir.exists());
    assert_eq!(state.manager.lock().unwrap().worker_count(), 0);
}

#[test]
fn assistant_speaker_name_is_fixed() {
    assert_eq!(assistant_speaker_name(), "ASSISTANT");
}

#[test]
fn unnamed_web_session_uses_untitled_name_while_worker_keeps_core_identity() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_default_session_name_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let session_id = create_session(
        &state,
        None,
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.display_name, "Untitled 1");
    assert_eq!(session.workers.len(), 1);
    assert_eq!(session.workers[0].display_name, "ID0");
    drop(sessions);

    let renamed = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionRename {
            session_id: session_id.clone(),
            display_name: "Build session".to_string(),
        },
    )
    .unwrap();
    assert!(matches!(
        renamed,
        Some(WireEvent::SessionRenamed {
            session_id: ref renamed_id,
            display_name: ref name,
        }) if renamed_id == &session_id && name == "Build session"
    ));
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[&session_id].display_name, "Build session");
    assert_eq!(
        sessions[&session_id].workers[0].display_name, "ID0",
        "Session rename must not rewrite the Web worker display name"
    );
    drop(sessions);
}

#[test]
fn existing_session_api_key_can_be_updated_without_exposing_the_secret() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_session_api_key_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");
    let session_id = create_session(
        &state,
        Some("Credential test".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();

    let mut events = state.events.subscribe();
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionApiKeyUpdate {
            session_id: session_id.clone(),
            api_key: "new-session-secret".to_string(),
        },
    )
    .unwrap()
    .is_none());
    let event = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| matches!(event, WireEvent::SessionRuntimeUpdated { .. }))
        .expect("credential update should publish a scoped event");
    assert!(matches!(
        event,
        WireEvent::SessionRuntimeUpdated {
            session_id: ref event_session_id,
            ref runtime_profile,
        } if event_session_id == &session_id && runtime_profile.api_key_configured
    ));
    let serialized = serde_json::to_string(&event).unwrap();
    assert!(!serialized.contains("new-session-secret"));
    assert!(!serialized.contains("TIMEM_API_KEY"));
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .runtime
            .settings
            .config
            .api_key,
        "new-session-secret"
    );
    let reveal = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionApiKeyReveal {
            session_id: session_id.clone(),
        },
    )
    .unwrap()
    .expect("credential reveal should reply to its requesting socket");
    assert!(matches!(
        reveal,
        WireEvent::SessionApiKeyRevealed {
            session_id: ref event_session_id,
            ref api_key,
        } if event_session_id == &session_id && api_key == "new-session-secret"
    ));
    assert!(
        events.try_recv().is_err(),
        "credential reveal must not be broadcast"
    );
    let stored = current_session_store(&state)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.env.get("TIMEM_API_KEY").map(String::as_str),
        Some("new-session-secret")
    );

    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionApiKeyUpdate {
            session_id: session_id.clone(),
            api_key: String::new(),
        },
    )
    .unwrap()
    .is_none());
    let cleared = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| matches!(event, WireEvent::SessionRuntimeUpdated { .. }))
        .expect("credential clearing should publish a scoped event");
    assert!(matches!(
        cleared,
        WireEvent::SessionRuntimeUpdated {
            runtime_profile: WebSessionRuntimeProfile {
                api_key_configured: false,
                ..
            },
            ..
        }
    ));

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::take(&mut *guard)
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_runtime_update_is_allowed_during_an_active_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "ACTIVE_RUNTIME_UPDATE");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = Some("turn_active".to_string());
        session.state = "working".to_string();
        session.turns.push(WebTurn {
            preview: None,
            turn_id: "turn_active".to_string(),
            state: "working".to_string(),
            created_at_ms: now_ms(),
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        });
    }

    let mut events = state.events.subscribe();
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionRuntimeUpdate {
            session_id: session_id.clone(),
            key: "TIMEM_MODEL".to_string(),
            value: "active-turn-model".to_string(),
        },
    )
    .unwrap()
    .is_none());

    let event = drain_wire_events(&mut events)
        .into_iter()
        .find(|event| matches!(event, WireEvent::SessionRuntimeConfigUpdated { .. }))
        .expect("active-turn runtime update should publish a scoped event");
    assert!(matches!(
        event,
        WireEvent::SessionRuntimeConfigUpdated {
            session_id: ref event_session_id,
            ref key,
            ref value,
            ref runtime_profile,
        } if event_session_id == &session_id
            && key == "TIMEM_MODEL"
            && value == "active-turn-model"
            && runtime_profile.model == "active-turn-model"
    ));

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.state, "working");
        assert_eq!(session.active_turn_id.as_deref(), Some("turn_active"));
        assert_eq!(session.runtime_profile.model, "active-turn-model");
    }

    let manager = {
        let mut manager = state.manager.lock().unwrap();
        std::mem::take(&mut *manager)
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn session_api_key_update_is_rejected_during_an_active_turn() {
    let state = routing_test_state();
    let mut sessions = state.sessions.lock().unwrap();
    let session = sessions.get_mut("session_a").unwrap();
    session.active_turn_id = Some("turn_active".to_string());
    session.turns.push(WebTurn {
        preview: None,
        turn_id: "turn_active".to_string(),
        state: "working".to_string(),
        created_at_ms: now_ms(),
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    });
    drop(sessions);
    let error = update_session_api_key(&state, "session_a", "new-secret".to_string()).unwrap_err();
    assert_eq!(error, "session_api_key_update_while_working");
}

#[test]
fn session_api_key_update_rejects_invalid_or_oversized_values_before_dispatch() {
    let state = routing_test_state();
    assert!(
        update_session_api_key(&state, "session_a", "bad key".to_string())
            .unwrap_err()
            .starts_with("invalid_session_api_key:")
    );
    assert_eq!(
        update_session_api_key(&state, "session_a", "x".repeat(8 * 1024 + 1)).unwrap_err(),
        "session_api_key_too_large"
    );
}

#[test]
fn session_creation_applies_independent_runtime_env_without_mutating_defaults() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_session_env_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let first_env = BTreeMap::from([
        ("TIMEM_MODEL".to_string(), "claude-session-a".to_string()),
        ("TIMEM_API_PROTOCOL".to_string(), "anthropic".to_string()),
        ("TIMEM_RESPONSE_PROTOCOL".to_string(), "json".to_string()),
        ("TIMEM_API_KEY".to_string(), "session-a-secret".to_string()),
        ("TIMEM_MAX_LLM_INPUT".to_string(), "128K".to_string()),
    ]);
    let second_env = BTreeMap::from([
        ("TIMEM_MODEL".to_string(), "qwen-session-b".to_string()),
        ("TIMEM_RESPONSE_PROTOCOL".to_string(), "xml".to_string()),
        ("TIMEM_MAX_LLM_INPUT".to_string(), "64K".to_string()),
        ("TIMEM_ENABLE_THINKING".to_string(), "true".to_string()),
        ("TIMEM_REASONING_EFFORT".to_string(), "max".to_string()),
        ("TIMEM_STREAM".to_string(), "true".to_string()),
    ]);
    let first = create_session(
        &state,
        Some("Session A".to_string()),
        Some(root.display().to_string()),
        first_env,
    )
    .unwrap();
    let second = create_session(
        &state,
        Some("Session B".to_string()),
        Some(root.display().to_string()),
        second_env,
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[&first].runtime_profile.model, "claude-session-a");
    assert_eq!(sessions[&first].runtime_profile.api_protocol, "anthropic");
    assert_eq!(sessions[&first].runtime_profile.response_protocol, "json");
    assert_eq!(sessions[&first].max_llm_input_tokens, 128_000);
    assert_eq!(sessions[&second].runtime_profile.model, "qwen-session-b");
    assert_eq!(sessions[&second].runtime_profile.response_protocol, "xml");
    assert_eq!(sessions[&second].max_llm_input_tokens, 64_000);
    assert_eq!(
        sessions[&second]
            .runtime
            .settings
            .config
            .openai_compatible
            .enable_thinking,
        Some(true)
    );
    assert_eq!(
        sessions[&second]
            .runtime
            .settings
            .config
            .openai_compatible
            .reasoning_effort
            .as_deref(),
        Some("max")
    );
    assert!(
        sessions[&second]
            .runtime
            .settings
            .config
            .openai_compatible
            .stream
    );
    drop(sessions);

    let defaults = state.template.settings.lock().unwrap();
    assert_eq!(defaults.config.model, "test-model");
    assert_eq!(defaults.config.max_llm_input_tokens, 10_000);
    drop(defaults);

    let serialized = serde_json::to_string(&snapshot_for(&state, 12345)).unwrap();
    assert!(!serialized.contains("session-a-secret"));
    assert!(!serialized.contains("TIMEM_API_KEY"));
    let mut lifecycle_profiles = BTreeMap::new();
    let mut lifecycle_leaked_secret = false;
    for _ in 0..100 {
        for (session_id, _context_id, _worker_id, event) in drain_worker_events(&state) {
            if let CoreSessionWorkerEvent::Topics(topics) = event {
                lifecycle_leaked_secret |= topics
                    .iter()
                    .map(CoreTopicEvent::wire_payload)
                    .any(|topic| topic.to_string().contains("session-a-secret"));
                if let Some(lifecycle) = topics.first().and_then(CoreTopicEvent::as_lifecycle) {
                    lifecycle_profiles.insert(
                        session_id,
                        (
                            lifecycle.profile.model,
                            lifecycle.response_protocol,
                            lifecycle.max_llm_input_tokens,
                        ),
                    );
                }
            }
        }
        if lifecycle_profiles.contains_key(&first) && lifecycle_profiles.contains_key(&second) {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        lifecycle_profiles.get(&first),
        Some(&("claude-session-a".to_string(), "json".to_string(), 128_000,))
    );
    assert_eq!(
        lifecycle_profiles.get(&second),
        Some(&("qwen-session-b".to_string(), "xml".to_string(), 64_000,))
    );
    assert!(!lifecycle_leaked_secret);
}

#[test]
fn session_create_command_returns_session_with_runtime_overrides_applied() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_session_cmd_env_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = root.join("data");
    state.template = Arc::new(template);
    set_test_mem(&state, root.join("data"), ".test_mem");

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Override session".to_string()),
            group_id: None,
            workspace_dir: Some(root.display().to_string()),
            env: BTreeMap::from([
                ("TIMEM_MODEL".to_string(), "model-from-dialog".to_string()),
                ("TIMEM_RESPONSE_PROTOCOL".to_string(), "xml".to_string()),
                ("TIMEM_MAX_LLM_INPUT".to_string(), "42K".to_string()),
                ("TIMEM_BASH_APPROVAL".to_string(), "approve".to_string()),
            ]),
        },
    )
    .unwrap();

    let session = match event {
        Some(WireEvent::SessionCreated { session }) => session,
        other => panic!("expected SessionCreated, got {other:?}"),
    };
    assert_eq!(session.display_name, "Override session");
    assert_eq!(session.runtime_profile.model, "model-from-dialog");
    assert_eq!(session.runtime_profile.response_protocol, "xml");
    assert_eq!(session.runtime_profile.max_llm_input_tokens, 42_000);
    assert_eq!(session.runtime_profile.bash_approval, "approve");

    let sessions = state.sessions.lock().unwrap();
    let stored = sessions.get(&session.session_id).unwrap();
    assert_eq!(stored.runtime.settings.config.model, "model-from-dialog");
    assert_eq!(
        stored.runtime.settings.config.response_protocol.name(),
        "xml"
    );
    assert_eq!(stored.runtime.settings.config.max_llm_input_tokens, 42_000);
    assert_eq!(
        stored.runtime.env.get("TIMEM_MODEL").map(String::as_str),
        Some("model-from-dialog")
    );
}

#[test]
fn missing_workspace_session_restores_with_silent_fallback_without_losing_metadata_or_history() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("missing_workspace_restore"));
    let data_dir = root.join("data");
    let space = "missing_workspace_mem";
    let missing_workspace = root.join("removed-workspace");
    let runtime_workspace = root.join("fallback-workspace");
    let runtime_log_path = root.join("runtime.log");
    std::fs::create_dir_all(&runtime_workspace).unwrap();

    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = runtime_workspace.clone();
    template.workspace_dirs = vec![runtime_workspace.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template);
    state.runtime_log = RuntimeLog::with_path_and_limit(runtime_log_path.clone(), 64 * 1024);
    state.sessions.lock().unwrap().clear();

    let store = current_session_store(&state).unwrap();
    let session_id = "session_missing_workspace";
    let original_display_name = "Original user session name";
    let history_path = store.history_path_for_session(session_id);
    store
        .append_history_record(
            session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "turn_before_workspace_removal".to_string(),
                created_at_ms: 1,
                kind: Some("task".to_string()),
                command_id: None,
                delivery_state: None,
                content: "preserve this history".to_string(),
            },
        )
        .unwrap();
    store
        .upsert_session(&StoredSession {
            model_endpoint_id: None,
            model_endpoint_ids: Vec::new(),
            reasoning_effort_override: None,
            endpoint_reasoning_efforts: BTreeMap::new(),
            endpoint_max_input_tokens: BTreeMap::new(),
            telemetry_reset_at_ms: None,
            session_id: session_id.to_string(),
            display_name: original_display_name.to_string(),
            created_at_ms: 1,
            updated_at_ms: 2,
            current_dir: missing_workspace.display().to_string(),
            profile: StoredSessionProfile::default(),
            env: BTreeMap::new(),
            env_overrides: None,
            mcp_server_ids: Vec::new(),
            state: StoredSessionState::Ready,
            last_turn_id: Some("turn_before_workspace_removal".to_string()),
            raw_chat_history_path: history_path.display().to_string(),
            group_id: None,
            ordinal: 0,
            work_instruction_selected_files: None,
        })
        .unwrap();

    assert_eq!(restore_stored_sessions(&state).unwrap(), 1);
    let diagnostic = std::fs::read_to_string(&runtime_log_path).unwrap();
    assert!(diagnostic.contains("session_restore_workspace_fallback"));
    assert!(diagnostic.contains("stored_session_workspace_not_found"));
    assert!(diagnostic.contains(session_id));
    let stored_before_confirmation = store.load_session(session_id).unwrap().unwrap();
    assert_eq!(
        stored_before_confirmation.current_dir,
        missing_workspace.display().to_string()
    );
    assert_eq!(
        stored_before_confirmation.display_name,
        original_display_name
    );
    assert!(history_path.exists());
    assert!(std::fs::read_to_string(&history_path)
        .unwrap()
        .contains("preserve this history"));
    {
        let sessions = state.sessions.lock().unwrap();
        let restored = &sessions[session_id];
        assert_eq!(restored.display_name, original_display_name);
        assert_eq!(
            std::fs::canonicalize(&restored.current_dir).unwrap(),
            std::fs::canonicalize(&runtime_workspace).unwrap()
        );
        // A missing stored workspace restores silently into the runtime
        // directory: no pending cwd decision and no user-facing gate.
        assert!(restored.restart_cwd_decision.is_none());
    }

    // The silent fallback re-applies on every restart, so a later restart
    // restores normally without any confirmation step.
    state.sessions.lock().unwrap().clear();
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&state).unwrap(),
        1
    );
    let sessions = state.sessions.lock().unwrap();
    assert!(sessions[session_id].restart_cwd_decision.is_none());
    assert_eq!(sessions[session_id].display_name, original_display_name);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn legacy_session_roles_migrate_into_the_mem_scoped_global_library() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_role_migration"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "role_migration_mem";

    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    set_test_mem(&state, data_dir.clone(), space);
    state.sessions.lock().unwrap().clear();

    let first_session = create_session(
        &state,
        Some("First legacy session".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let second_session = create_session(
        &state,
        Some("Second legacy session".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();

    let store = current_session_store(&state).unwrap();
    crate::worker_roles::save_roles(
        &roles_path_for_history(&store.history_path_for_session(&first_session)).unwrap(),
        &[
            WorkerRole {
                id: "legacy_shared_id".to_string(),
                name: "Reviewer".to_string(),
                description: "Review evidence before editing.".to_string(),
            },
            WorkerRole {
                id: "legacy_duplicate_name".to_string(),
                name: "Builder".to_string(),
                description: "Old duplicate that should not replace the first Builder.".to_string(),
            },
        ],
    )
    .unwrap();
    crate::worker_roles::save_roles(
        &roles_path_for_history(&store.history_path_for_session(&second_session)).unwrap(),
        &[
            WorkerRole {
                id: "legacy_shared_id".to_string(),
                name: "Builder".to_string(),
                description: "Implement and verify the requested change.".to_string(),
            },
            WorkerRole {
                id: "legacy_tester".to_string(),
                name: "Tester".to_string(),
                description: "Run focused and regression tests.".to_string(),
            },
        ],
    )
    .unwrap();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);

    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 2);

    let mem = current_mem_state(&restarted).unwrap();
    assert_eq!(mem.role_library.roles.len(), 3);
    assert_eq!(
        mem.role_library
            .roles
            .iter()
            .map(|role| role.name.as_str())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["Builder", "Reviewer", "Tester"])
    );
    assert_eq!(
        mem.role_library
            .roles
            .iter()
            .map(|role| role.id.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "legacy ID collisions must be reassigned instead of dropping a distinct role"
    );

    let persisted = load_role_library(&role_library_path(&mem.layout.memory_dir())).unwrap();
    assert_eq!(persisted, mem.role_library);

    let sessions = restarted.sessions.lock().unwrap();
    assert_eq!(sessions[&first_session].roles, persisted.roles);
    assert_eq!(sessions[&second_session].roles, persisted.roles);
    drop(sessions);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn restart_cwd_paths_hide_windows_verbatim_prefixes_from_users() {
    assert_eq!(
        windows_verbatim_path_for_user_display(r"\\?\D:\TimemAi\target\release"),
        r"D:\TimemAi\target\release"
    );
    assert_eq!(
        windows_verbatim_path_for_user_display(r"\\?\UNC\server\share\TimemAi"),
        r"\\server\share\TimemAi"
    );
}

#[cfg(windows)]
#[test]
fn windows_canonical_restart_cwd_path_keeps_identity_but_hides_verbatim_prefix() {
    let root = std::env::temp_dir().join(unique_web_id("restart_cwd_windows_display"));
    std::fs::create_dir_all(&root).unwrap();

    let canonical = std::fs::canonicalize(&root).unwrap();
    let canonical_text = canonical.to_string_lossy();
    assert!(
        canonical_text.starts_with(r"\\?\"),
        "Windows canonicalize should exercise a verbatim path, got {canonical_text}"
    );

    let displayed = path_for_user_display(&canonical);
    assert!(!displayed.starts_with(r"\\?\"), "{displayed}");
    assert_eq!(std::fs::canonicalize(&displayed).unwrap(), canonical);

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn browser_cwd_projections_hide_verbatim_paths_without_mutating_host_state() {
    let internal = r"\\?\D:\TimemAi\target\release".to_string();
    let context = WebContext {
        context_id: "context_1".to_string(),
        current_dir: internal.clone(),
        worker_ids: vec!["worker_1".to_string()],
    };
    let attach = AttachSessionSummary {
        session_id: "session_1".to_string(),
        display_name: "Session".to_string(),
        ordinal: 1,
        state: "ready".to_string(),
        working: false,
        active_turn_id: None,
        current_dir: internal.clone(),
        restart_cwd_decision: None,
        worker_count: 1,
    };

    assert_eq!(
        serde_json::to_value(&context).unwrap()["current_dir"],
        r"D:\TimemAi\target\release"
    );
    assert_eq!(
        serde_json::to_value(&attach).unwrap()["current_dir"],
        r"D:\TimemAi\target\release"
    );
    assert_eq!(context.current_dir, internal);
    assert_eq!(attach.current_dir, internal);
}

#[test]
fn restart_cwd_decision_serializes_only_browser_facing_paths() {
    let decision = RestartCwdDecision {
        runtime_cwd: r"D:\TimemAi\target\release".to_string(),
        session_cwd: r"D:\TimemAi".to_string(),
        session_cwd_available: true,
        runtime_cwd_path: PathBuf::from(r"\\?\D:\TimemAi\target\release"),
    };

    assert_eq!(
        serde_json::to_value(decision).unwrap(),
        json!({
            "runtime_cwd": r"D:\TimemAi\target\release",
            "session_cwd": r"D:\TimemAi",
            "session_cwd_available": true,
        })
    );
}

#[test]
fn restart_cwd_path_display_preserves_non_verbatim_and_special_namespace_paths() {
    for path in [
        r"D:\TimemAi",
        r"\\server\share\TimemAi",
        "/home/user/TimemAi",
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\TimemAi",
        r"\\?\UNC\",
        r"\\?\relative",
    ] {
        assert_eq!(windows_verbatim_path_for_user_display(path), path);
    }
}

#[test]
fn runtime_restart_keeps_restored_sessions_on_their_stored_cwd_without_a_gate() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restart_cwd"));
    let previous_cwd = root.join("previous");
    let runtime_cwd = root.join("runtime");
    std::fs::create_dir_all(&previous_cwd).unwrap();
    std::fs::create_dir_all(&runtime_cwd).unwrap();
    let data_dir = root.join("data");
    let space = "restart_cwd_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = previous_cwd.clone();
    template.workspace_dirs = vec![previous_cwd.clone(), runtime_cwd.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let keep_id = create_session(
        &state,
        Some("Keep old cwd".to_string()),
        Some(previous_cwd.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let switch_id = create_session(
        &state,
        Some("Use runtime cwd".to_string()),
        Some(previous_cwd.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();

    template.current_dir = runtime_cwd.clone();
    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        2
    );

    {
        // Every restored session silently keeps its stored working directory:
        // no pending decision, no gate, and no switch to the runtime cwd.
        let sessions = restarted.sessions.lock().unwrap();
        for session_id in [&keep_id, &switch_id] {
            let restored = sessions.get(session_id).unwrap();
            assert!(
                restored.restart_cwd_decision.is_none(),
                "a real restart must keep the session on its stored cwd without a gate"
            );
            assert_eq!(
                std::fs::canonicalize(&restored.current_dir).unwrap(),
                std::fs::canonicalize(&previous_cwd).unwrap()
            );
        }
    }

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn stored_session_restores_after_web_host_restart_with_fresh_worker() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restore_session"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restore_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let session_id = create_session(
        &state,
        Some("Recovered work".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let turn = start_web_turn(&state, &session_id, "remember this after restart").unwrap();
    assert_eq!(turn.user_entries[0].text, "remember this after restart");

    // Simulate a session persisted by the previous Web host. The effective
    // Session environment remains authoritative even without separate override
    // provenance.
    let store = current_session_store(&state).unwrap();
    let mut legacy = store.load_session(&session_id).unwrap().unwrap();
    legacy.env_overrides = None;
    legacy
        .env
        .insert("TIMEM_MODEL".to_string(), "stale-model".to_string());
    legacy.env.insert(
        "TIMEM_GATEWAY_PROVIDER".to_string(),
        "retired-provider".to_string(),
    );
    store.upsert_session(&legacy).unwrap();

    // Changing a later host default must not silently replace a restored
    // Session's cached runtime environment.
    template.settings.lock().unwrap().config.model = "model-from-new-env".to_string();
    let expected_migrated_key = template.settings.lock().unwrap().config.api_key.clone();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    let restored = restore_stored_sessions(&restarted).unwrap();
    assert_eq!(restored, 1);

    let sessions = restarted.sessions.lock().unwrap();
    let restored_session = sessions.get(&session_id).unwrap();
    assert_eq!(restored_session.display_name, "Recovered work");
    assert_eq!(
        std::fs::canonicalize(&restored_session.current_dir).unwrap(),
        std::fs::canonicalize(&root).unwrap()
    );
    assert_eq!(restored_session.workers.len(), 1);
    assert_eq!(restored_session.contexts.len(), 1);
    assert_eq!(restored_session.messages.len(), 1);
    assert_eq!(
        restored_session.messages[0].text,
        "remember this after restart"
    );
    assert!(restored_session.active_turn_id.is_none());
    assert!(
        restored_session.restart_cwd_decision.is_none(),
        "same-process restore paths such as a MEM switch are not runtime restarts"
    );
    assert!(restored_session.resume_notice_pending);
    assert_eq!(restored_session.runtime_profile.model, "stale-model");
    drop(sessions);

    let migrated = current_session_store(&restarted)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(migrated.updated_at_ms, legacy.updated_at_ms);
    assert_eq!(
        migrated.env.get("TIMEM_MODEL").map(String::as_str),
        Some("stale-model")
    );
    assert_eq!(
        migrated.env.get("TIMEM_API_KEY").map(String::as_str),
        Some(expected_migrated_key.as_str())
    );
    assert!(!migrated.env.contains_key("TIMEM_GATEWAY_PROVIDER"));

    let context = session_context(&restarted, &session_id, &[])
        .unwrap()
        .expect("restored session should inject resume context");
    assert!(context.contains("Previous runtime/job state may be stale."));
    assert!(context.contains("(local time). Previous runtime/job state"));
    assert!(context.contains("first inspect this Session's recent history below"));
    assert!(context.contains("use raw_chat search when more transcript context is needed"));
    assert!(context.contains("scratch search/read when a prior checkpoint may exist"));
    assert!(context.contains("verify the current cwd, files, and processes"));
    assert!(!context.contains("Previous audit chat history's runtime info are valid."));
    assert!(!context.contains("This session was restored"));
    assert!(context.contains("raw_chat_history.jsonl"));
    assert!(context.contains("format: JSONL, one record per line."));
    let context_after_first_use = session_context(&restarted, &session_id, &[])
        .unwrap()
        .unwrap_or_default();
    assert!(!context_after_first_use.contains("runtime/job state may be stale"));
    assert!(!context_after_first_use.contains("This session was restored"));
}

#[test]
fn web_host_startup_restore_appends_a_visible_raw_chat_restart_marker() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restart_marker"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restart_marker_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let session_id = create_session(
        &state,
        Some("Restart marker".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    start_web_turn(&state, &session_id, "before restart").unwrap();
    let history_path = current_session_store(&state)
        .unwrap()
        .history_path_for_session(&session_id);

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);

    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        1
    );

    let records = read_all_history_records(&history_path).unwrap();
    let markers = records
        .iter()
        .filter(|record| {
            matches!(
                record,
                ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    kind: Some(kind),
                    content,
                    ..
                } if kind == RUNTIME_RESTART_HISTORY_KIND
                    && content == RUNTIME_RESTART_HISTORY_CONTENT
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(markers.len(), 1, "startup must append one raw-chat marker");

    let sessions = restarted.sessions.lock().unwrap();
    let restored = &sessions[&session_id];
    assert_eq!(
        restored.turns.len(),
        1,
        "marker must not create an empty turn"
    );
    assert_eq!(
        restored
            .messages
            .iter()
            .filter(|message| {
                message.role == "system"
                    && message.kind.as_deref() == Some(RUNTIME_RESTART_HISTORY_KIND)
            })
            .count(),
        1,
        "marker must be present in the restored Session chat timeline"
    );
    assert_eq!(
        restored
            .messages
            .last()
            .map(|message| message.text.as_str()),
        Some(RUNTIME_RESTART_HISTORY_CONTENT)
    );
}

#[test]
fn restore_keeps_multiple_legacy_sessions_when_retired_provider_cache_is_present() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restore_legacy_sessions"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "legacy_sessions_mem";
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    set_test_mem(&state, data_dir.clone(), space);
    state.sessions.lock().unwrap().clear();

    for name in ["ADstart", "self-dev"] {
        let session_id = create_session(
            &state,
            Some(name.to_string()),
            Some(root.display().to_string()),
            BTreeMap::new(),
        )
        .unwrap();
        let store = current_session_store(&state).unwrap();
        let mut stored = store.load_session(&session_id).unwrap().unwrap();
        stored.env.insert(
            "TIMEM_GATEWAY_PROVIDER".to_string(),
            "retired-provider".to_string(),
        );
        store.upsert_session(&stored).unwrap();
    }

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);

    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 2);
    let sessions = restarted.sessions.lock().unwrap();
    let names = sessions
        .values()
        .map(|session| session.display_name.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(names, BTreeSet::from(["ADstart", "self-dev"]));
    drop(sessions);

    for stored in current_session_store(&restarted)
        .unwrap()
        .list_sessions()
        .unwrap()
    {
        assert!(!stored.env.contains_key("TIMEM_GATEWAY_PROVIDER"));
    }
}

#[cfg(unix)]
#[test]
fn session_create_and_restore_defer_unavailable_mcp_discovery_until_send() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_deferred_mcp_restore"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let marker = root.join("mcp_process_started");
    let space = "deferred_mcp_restore_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.mcp_configs.push(McpServerConfig {
            id: "blocking-on-connect".to_string(),
            name: "Blocking on connect".to_string(),
            enabled: true,
            transport: agent_core::mcp::McpTransportConfig::Stdio {
                command: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    format!("touch '{}'; sleep 30", marker.display()),
                ],
                env: BTreeMap::new(),
            },
            // Keep discovery in `connecting` long enough to prove that turn
            // preparation returns while the external MCP process is still blocked.
            request_timeout_ms: 2_000,
        });
        mem.mcp_store.save(&mem.mcp_configs).unwrap();
    }

    let started = Instant::now();
    let session_id = create_session(
        &state,
        Some("Deferred MCP".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(!marker.exists(), "worker creation must not connect to MCP");
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert!(session.mcp_server_ids.is_empty());
        assert_eq!(
            session.mcp_config_revision,
            session.applied_mcp_config_revision
        );
    }

    enable_mcp_for_session(&state, &session_id, true, Some("blocking-on-connect")).unwrap();
    persist_web_session(&state, &session_id).unwrap();
    assert!(
        !marker.exists(),
        "explicit Session enablement must not connect to MCP immediately"
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.mcp_server_ids, vec!["blocking-on-connect"]);
        assert_ne!(
            session.mcp_config_revision,
            session.applied_mcp_config_revision
        );
    }

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    let started = Instant::now();
    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 1);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        !marker.exists(),
        "session restore must not connect to an external MCP server"
    );
    let sessions = restarted.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_ne!(
        session.mcp_config_revision,
        session.applied_mcp_config_revision
    );
    drop(sessions);

    assert_eq!(
        schedule_selected_session_mcp_refreshes(&restarted).unwrap(),
        1
    );
    let connect_deadline = Instant::now() + Duration::from_secs(2);
    while !marker.exists() {
        assert!(
            Instant::now() < connect_deadline,
            "background MCP discovery did not start"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        mcp_reports(&restarted.mem.lock().unwrap())[0].state,
        "connecting",
        "prewarm must return while external MCP discovery is still blocked"
    );
    assert_eq!(
        schedule_selected_session_mcp_refreshes(&restarted).unwrap(),
        0,
        "an in-flight MCP discovery must be deduplicated"
    );

    assert!(apply_pending_session_mcp(&restarted, &session_id).unwrap());
    assert_eq!(
        mcp_reports(&restarted.mem.lock().unwrap())[0].state,
        "connecting",
        "turn preparation must return before external MCP discovery completes"
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let report = mcp_reports(&restarted.mem.lock().unwrap())
            .into_iter()
            .next()
            .unwrap();
        if report.state == "error" {
            assert!(marker.exists(), "background discovery was not attempted");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background MCP failure was not reported"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn restored_web_session_keeps_original_task_with_supplement_in_an_oversized_turn() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restore_long_turn"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restore_long_turn_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let session_id = create_session(
        &state,
        Some("Milestone work".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let store = current_session_store(&state).unwrap();
    let turn_id = "turn_vla_milestone";
    let history_base_ms = now_ms_i64().saturating_sub(1_000);
    store
        .append_history_record(
            &session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: turn_id.to_string(),
                created_at_ms: history_base_ms,
                kind: Some("task".to_string()),
                command_id: None,
                delivery_state: None,
                content: "generate the VLA parking milestones".to_string(),
            },
        )
        .unwrap();
    for index in 0..203 {
        store
            .append_history_record(
                &session_id,
                &ChatHistoryRecord::Event {
                    role: ChatHistoryRole::System,
                    turn_id: turn_id.to_string(),
                    created_at_ms: history_base_ms + i64::from(index) + 1,
                    kind: ChatHistoryEventKind::Action,
                    content: format!("action {index}"),
                    extra: BTreeMap::new(),
                },
            )
            .unwrap();
    }
    store
        .append_history_record(
            &session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: turn_id.to_string(),
                created_at_ms: history_base_ms + 204,
                kind: Some("supplement".to_string()),
                command_id: None,
                delivery_state: None,
                content: "还有一个 tar_log，下面是 clp 压缩的日志".to_string(),
            },
        )
        .unwrap();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 1);

    let sessions = restarted.sessions.lock().unwrap();
    let restored = &sessions[&session_id];
    assert_eq!(restored.turns.len(), 1);
    assert_eq!(
        restored.turns[0]
            .user_entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("task", "generate the VLA parking milestones"),
            ("supplement", "还有一个 tar_log，下面是 clp 压缩的日志"),
        ]
    );
}

#[test]
fn restored_session_keeps_cached_runtime_environment_without_exposing_it_to_web() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restore_overrides"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restore_overrides_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    let private_ca_pem = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
        .unwrap()
        .serialize_pem()
        .unwrap();
    {
        let mut settings = template.settings.lock().unwrap();
        settings.config.http_transport.allow_cross_origin_redirects = true;
        settings.config.http_transport.private_ca_pem = Some(private_ca_pem.clone());
    }
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let overrides = BTreeMap::from([
        ("TIMEM_MODEL".to_string(), "session-model".to_string()),
        ("TIMEM_STREAM".to_string(), "true".to_string()),
        ("TIMEM_OPENAI_CACHE_MODE".to_string(), "off".to_string()),
        (
            "TIMEM_API_KEY".to_string(),
            "session-only-secret".to_string(),
        ),
    ]);
    let session_id = create_session(
        &state,
        Some("Custom profile".to_string()),
        Some(root.display().to_string()),
        overrides,
    )
    .unwrap();
    let mut stored = current_session_store(&state)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    stored.env.insert(
        "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
        "true".to_string(),
    );
    stored.env.insert(
        "TIMEM_PRIVATE_CA_PEM".to_string(),
        "future-host-private-ca".to_string(),
    );
    current_session_store(&state)
        .unwrap()
        .upsert_session(&stored)
        .unwrap();
    let persisted_overrides = stored.env_overrides.as_ref().unwrap();
    assert_eq!(
        persisted_overrides.get("TIMEM_MODEL").map(String::as_str),
        Some("session-model")
    );
    assert!(!persisted_overrides.contains_key("TIMEM_API_KEY"));
    assert_eq!(
        persisted_overrides.get("TIMEM_STREAM").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        stored.env.get("TIMEM_MODEL").map(String::as_str),
        Some("session-model")
    );
    assert_eq!(
        stored.env.get("TIMEM_API_KEY").map(String::as_str),
        Some("session-only-secret")
    );
    assert_eq!(
        stored
            .env
            .get("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        stored.env.get("TIMEM_PRIVATE_CA_PEM").map(String::as_str),
        Some("future-host-private-ca")
    );
    assert!(!persisted_overrides.contains_key("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"));
    assert!(!persisted_overrides.contains_key("TIMEM_PRIVATE_CA_PEM"));

    {
        let mut settings = template.settings.lock().unwrap();
        settings.config.model = "model-from-new-env".to_string();
        settings.config.api_key = "new-process-secret".to_string();
        settings.config.http_transport.allow_cross_origin_redirects = false;
        settings.config.http_transport.private_ca_pem = None;
    }
    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 1);
    let repersisted = current_session_store(&restarted)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        repersisted
            .env
            .get("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        repersisted
            .env
            .get("TIMEM_PRIVATE_CA_PEM")
            .map(String::as_str),
        Some("future-host-private-ca")
    );
    assert!(!repersisted
        .env_overrides
        .as_ref()
        .unwrap()
        .contains_key("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"));

    let sessions = restarted.sessions.lock().unwrap();
    let restored = sessions.get(&session_id).unwrap();
    assert_eq!(restored.runtime_profile.model, "session-model");
    assert_eq!(
        restored.runtime.settings.config.api_key,
        "session-only-secret"
    );
    assert!(restored.runtime.settings.config.openai_compatible.stream);
    assert_eq!(
        restored
            .runtime
            .settings
            .config
            .openai_compatible
            .cache_mode,
        agent_core::OpenAiCompatibleCacheMode::Off
    );
    assert!(
        !restored
            .runtime
            .settings
            .config
            .http_transport
            .allow_cross_origin_redirects
    );
    assert_eq!(
        restored
            .runtime
            .settings
            .config
            .http_transport
            .private_ca_pem
            .as_deref(),
        None
    );
    let serialized = serde_json::to_string(restored).unwrap();
    assert!(!serialized.contains("session-only-secret"));
    assert!(!serialized.contains("BEGIN CERTIFICATE"));
}

#[test]
fn restored_session_rejects_invalid_cached_headers_and_request_fields() {
    let state = routing_test_state();

    for (key, value, expected) in [
        (
            "TIMEM_HTTP_HEADERS",
            "not-json",
            "invalid_session_http_headers",
        ),
        (
            "TIMEM_HTTP_HEADERS",
            r#"{"Bad\nHeader":"value"}"#,
            "invalid_session_http_headers",
        ),
        (
            "TIMEM_REQUEST_FIELDS",
            "[]",
            "invalid_session_request_fields",
        ),
        (
            "TIMEM_REQUEST_FIELDS",
            r#"{"model":"must-not-override"}"#,
            "invalid_session_request_fields",
        ),
    ] {
        let env = BTreeMap::from([(key.to_string(), value.to_string())]);
        assert_eq!(
            state.template.restored_session_settings(&env).unwrap_err(),
            expected
        );
    }
}

#[test]
fn restored_web_turns_follow_history_time_not_turn_id_lexical_order() {
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_10".to_string(),
            created_at_ms: 10,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "first by time".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::Assistant,
            turn_id: "turn_10".to_string(),
            created_at_ms: 11,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "first answer".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_2".to_string(),
            created_at_ms: 20,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "second by time".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::Assistant,
            turn_id: "turn_2".to_string(),
            created_at_ms: 21,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "second answer".to_string(),
        },
    ];

    let turns = restored_turns_from_history_records(&records);
    assert_eq!(
        turns
            .iter()
            .map(|turn| turn.turn_id.as_str())
            .collect::<Vec<_>>(),
        vec!["turn_10", "turn_2"]
    );
    assert_eq!(turns[0].user_entries[0].text, "first by time");
    assert_eq!(turns[1].user_entries[0].text, "second by time");
}

#[test]
fn restored_web_turns_recover_terminal_completion_without_an_assistant_message() {
    let mut extra = BTreeMap::new();
    extra.insert(
        "completion".to_string(),
        json!({"stop_reason": "model_error", "rounds": 3}),
    );
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_completion_only".to_string(),
            created_at_ms: 10,
            kind: Some("task".to_string()),
            command_id: Some("accepted_command".to_string()),
            delivery_state: Some(ChatCommandDeliveryState::CoreAccepted),
            content: "task that ended without a final answer".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "turn_completion_only".to_string(),
            created_at_ms: 11,
            kind: ChatHistoryEventKind::Stats,
            content: "Turn completed.".to_string(),
            extra,
        },
    ];

    let turns = restored_turns_from_history_records(&records);

    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].state, "completed");
    assert_eq!(turns[0].final_answer, None);
    assert_eq!(
        turns[0].completion,
        Some(json!({"stop_reason": "model_error", "rounds": 3}))
    );
}

#[test]
fn restored_web_turns_preserve_user_entry_kinds() {
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 10,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            content: "original task".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 11,
            kind: Some("supplement".to_string()),
            command_id: None,
            delivery_state: None,
            content: "mid-turn supplement".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 12,
            kind: Some("approval".to_string()),
            command_id: None,
            delivery_state: None,
            content: "approved request".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 13,
            kind: Some("unknown_legacy_kind".to_string()),
            command_id: None,
            delivery_state: None,
            content: "legacy text".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 14,
            kind: Some("queued_interrupted".to_string()),
            command_id: Some("queued_cmd".to_string()),
            delivery_state: Some(ChatCommandDeliveryState::Recorded),
            content: "queued input never dispatched".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_1".to_string(),
            created_at_ms: 15,
            kind: Some("mailbox".to_string()),
            command_id: None,
            delivery_state: None,
            content: "[mailbox] notice".to_string(),
        },
    ];

    let turns = restored_turns_from_history_records(&records);
    assert_eq!(
        turns[0]
            .user_entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("task", "original task"),
            ("supplement", "mid-turn supplement"),
            ("approval", "approved request"),
            ("task", "legacy text"),
            ("queued_interrupted", "queued input never dispatched"),
            ("mailbox", "[mailbox] notice"),
        ]
    );
}

#[test]
fn runtime_restart_preserves_never_dispatched_queue_items_in_message_queue() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("restart_queued_interrupted"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restart_queued_interrupted_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    let session_id = create_session(
        &state,
        Some("Queued input is not a resumable task".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    start_web_turn_with_command_id(
        &state,
        &session_id,
        "first task keeps the session working",
        Some("started_before_restart"),
    )
    .unwrap();
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("queued_never_dispatched"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "never sent before the restart".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        1
    );

    {
        let sessions = restarted.sessions.lock().unwrap();
        let restored = &sessions[&session_id];
        assert_eq!(
            restored.message_queue.len(),
            1,
            "never-dispatched queued input must survive the restart in the message queue"
        );
        assert_eq!(
            restored.message_queue.projection().items[0].payload.text,
            "never sent before the restart"
        );
        assert!(restored
            .message_queue
            .projection()
            .dispatching_command_id
            .is_none());
        assert_eq!(
            restored.message_queue.projection().continuation,
            timem_session::message_queue::MessageQueueContinuation::AwaitingNormalCompletion,
            "restart must not carry an automatic-dispatch grant"
        );
        // The queued input is preserved as pending input, not flushed into
        // chat history as a phantom turn.
        assert!(restored
            .turns
            .iter()
            .filter(|turn| turn.final_answer.is_none() && turn.completion.is_none())
            .all(|turn| turn
                .user_entries
                .iter()
                .all(|entry| entry.kind.as_str() != "queued_interrupted")));
        assert!(!restored
            .messages
            .iter()
            .any(|message| message.kind.as_deref() == Some("queued_interrupted")));
    }

    let records = read_all_history_records(
        &current_session_store(&restarted)
            .unwrap()
            .history_path_for_session(&session_id),
    )
    .unwrap();
    assert!(!records
        .iter()
        .any(|record| matches!(record, ChatHistoryRecord::Message { role: ChatHistoryRole::User, kind: Some(kind), .. } if kind == "queued_interrupted")));
}

#[test]
fn history_page_command_loads_older_records_by_cursor() {
    let state = routing_test_state();
    let session_id = "session_a";
    let store = current_session_store(&state).unwrap();
    for index in 0..450 {
        store
            .append_history_record(
                session_id,
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::User,
                    turn_id: format!("turn_{index}"),
                    created_at_ms: index,
                    kind: None,
                    command_id: None,
                    delivery_state: None,
                    content: format!("line {index}"),
                },
            )
            .unwrap();
    }

    let first = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::HistoryPage {
            session_id: session_id.to_string(),
            before_cursor: None,
            limit: Some(200),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::HistoryPage {
        records,
        before_cursor,
        has_more,
        ..
    } = first
    else {
        panic!("expected history page")
    };
    assert_eq!(records.len(), 200);
    assert_eq!(records.first().unwrap().turn_id(), "turn_250");
    assert_eq!(before_cursor.as_deref(), Some("250"));
    assert!(has_more);

    let second = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::HistoryPage {
            session_id: session_id.to_string(),
            before_cursor,
            limit: Some(200),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::HistoryPage {
        records,
        before_cursor,
        has_more,
        ..
    } = second
    else {
        panic!("expected history page")
    };
    assert_eq!(records.len(), 200);
    assert_eq!(records.first().unwrap().turn_id(), "turn_50");
    assert_eq!(records.last().unwrap().turn_id(), "turn_249");
    assert_eq!(before_cursor.as_deref(), Some("50"));
    assert!(has_more);
}

#[test]
fn history_page_command_skips_malformed_records_without_breaking_cursor() {
    let state = routing_test_state();
    let session_id = "session_a";
    let history_path = current_session_store(&state)
        .unwrap()
        .history_path_for_session(session_id);
    std::fs::create_dir_all(history_path.parent().unwrap()).unwrap();
    let lines = [
        serde_json::to_string(&ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_0".to_string(),
            created_at_ms: 0,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "first valid".to_string(),
        })
        .unwrap(),
        "partial json from interrupted append".to_string(),
        serde_json::to_string(&ChatHistoryRecord::Message {
            role: ChatHistoryRole::Assistant,
            turn_id: "turn_1".to_string(),
            created_at_ms: 1,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "second valid".to_string(),
        })
        .unwrap(),
        serde_json::to_string(&ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_2".to_string(),
            created_at_ms: 2,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "third valid".to_string(),
        })
        .unwrap(),
    ];
    std::fs::write(&history_path, format!("{}\n", lines.join("\n"))).unwrap();

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::HistoryPage {
            session_id: session_id.to_string(),
            before_cursor: None,
            limit: Some(2),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::HistoryPage {
        records,
        before_cursor,
        has_more,
        ..
    } = event
    else {
        panic!("expected history page")
    };

    assert_eq!(
        records
            .iter()
            .map(ChatHistoryRecord::turn_id)
            .collect::<Vec<_>>(),
        vec!["turn_1", "turn_2"]
    );
    assert_eq!(before_cursor.as_deref(), Some("1"));
    assert!(has_more);
}

#[test]
fn session_group_validation_rejects_case_insensitive_duplicate_names() {
    let groups = vec![
        SessionGroup {
            id: "group-a".to_string(),
            name: "Work".to_string(),
        },
        SessionGroup {
            id: "group-b".to_string(),
            name: "work".to_string(),
        },
    ];
    assert_eq!(
        crate::session_groups::validate_session_groups(&groups).unwrap_err(),
        "session_group_name_duplicate"
    );
}

#[test]
fn session_groups_create_session_in_group_persist_and_reject_delete_while_nonempty() {
    let state = routing_test_state();
    let workspace = std::env::temp_dir().join(unique_web_id("session_group_workspace"));
    std::fs::create_dir_all(&workspace).unwrap();

    let Some(WireEvent::SessionGroupsUpdated { groups }) = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupCreate {
            name: "Projects".to_string(),
        },
    )
    .unwrap() else {
        panic!("expected session groups update");
    };
    assert_eq!(groups.len(), 1);
    let group_id = groups[0].id.clone();

    let Some(WireEvent::SessionCreated { session }) = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Grouped work".to_string()),
            workspace_dir: Some(workspace.display().to_string()),
            group_id: Some(group_id.clone()),
            env: BTreeMap::new(),
        },
    )
    .unwrap() else {
        panic!("expected grouped session creation");
    };
    let session_id = session.session_id.clone();
    assert_eq!(session.group_id.as_deref(), Some(group_id.as_str()));
    assert_eq!(
        current_session_store(&state)
            .unwrap()
            .load_session(&session_id)
            .unwrap()
            .unwrap()
            .group_id
            .as_deref(),
        Some(group_id.as_str())
    );
    let snapshot = snapshot_for(&state, TEST_PORT);
    assert_eq!(snapshot.session_groups, groups);
    assert_eq!(
        snapshot
            .sessions
            .iter()
            .find(|session| session.session_id == session_id)
            .unwrap()
            .group_id
            .as_deref(),
        Some(group_id.as_str())
    );

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupDelete {
            group_id: group_id.clone(),
        },
    )
    .unwrap_err();
    assert_eq!(error, "session_group_not_empty");
    assert_eq!(current_mem_state(&state).unwrap().session_groups, groups);
    assert!(state.sessions.lock().unwrap().contains_key(&session_id));
    assert_eq!(
        current_session_store(&state)
            .unwrap()
            .load_session(&session_id)
            .unwrap()
            .unwrap()
            .group_id
            .as_deref(),
        Some(group_id.as_str())
    );
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn session_create_rejects_unknown_group_without_leaving_a_session() {
    let state = routing_test_state();
    let session_ids_before = state
        .sessions
        .lock()
        .unwrap()
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>();

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionCreate {
            display_name: Some("Invalid group".to_string()),
            workspace_dir: None,
            group_id: Some("missing-group".to_string()),
            env: BTreeMap::new(),
        },
    )
    .unwrap_err();

    assert_eq!(error, "session_group_not_found");
    assert_eq!(
        state
            .sessions
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>(),
        session_ids_before
    );
}

#[test]
fn session_group_reorder_updates_and_persists_exact_existing_groups() {
    let state = routing_test_state();
    for name in ["First", "Second"] {
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SessionGroupCreate {
                name: name.to_string(),
            },
        )
        .unwrap();
    }
    let mut reordered = current_mem_state(&state).unwrap().session_groups;
    reordered.reverse();

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupsReorder {
            groups: reordered.clone(),
        },
    )
    .unwrap();

    assert!(matches!(
        event,
        Some(WireEvent::SessionGroupsUpdated { groups }) if groups == reordered
    ));
    assert_eq!(current_mem_state(&state).unwrap().session_groups, reordered);
    let persisted = load_session_groups(&state.mem.lock().unwrap().layout.memory_dir()).unwrap();
    assert_eq!(persisted, reordered);
}

#[test]
fn session_group_reorder_rejects_changed_membership() {
    let state = routing_test_state();
    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupsReorder {
            groups: vec![SessionGroup {
                id: "unknown".to_string(),
                name: "Unknown".to_string(),
            }],
        },
    )
    .unwrap_err();

    assert_eq!(error, "session_group_reorder_membership_changed");
}

#[test]
fn session_reorder_updates_same_group_ordinals_and_persists_them() {
    let state = routing_test_state();
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionReorder {
            group_id: None,
            session_ids: vec!["session_b".to_string(), "session_a".to_string()],
        },
    )
    .unwrap();

    assert!(matches!(
        event,
        Some(WireEvent::SessionOrderUpdated { group_id: None, session_ids })
            if session_ids == ["session_b", "session_a"]
    ));
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_b"].ordinal, 0);
    assert_eq!(sessions["session_a"].ordinal, 1);
    drop(sessions);
    let store = current_session_store(&state).unwrap();
    assert_eq!(store.load_session("session_b").unwrap().unwrap().ordinal, 0);
    assert_eq!(store.load_session("session_a").unwrap().unwrap().ordinal, 1);
}

#[test]
fn session_reorder_rejects_cross_group_membership() {
    let state = routing_test_state();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .group_id = Some("other-group".to_string());

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionReorder {
            group_id: None,
            session_ids: vec!["session_b".to_string(), "session_a".to_string()],
        },
    )
    .unwrap_err();

    assert_eq!(error, "session_reorder_membership_changed");
    assert_eq!(state.sessions.lock().unwrap()["session_a"].ordinal, 0);
    assert_eq!(state.sessions.lock().unwrap()["session_b"].ordinal, 1);
}

#[test]
fn session_group_move_is_rejected_for_all_sessions() {
    let state = routing_test_state();
    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupMove {
            session_id: "session_a".to_string(),
            group_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(error, "session_group_assignment_fixed");
    assert_eq!(state.sessions.lock().unwrap()["session_a"].group_id, None);
}

#[test]
fn deleting_unknown_session_group_is_rejected() {
    let state = routing_test_state();

    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupDelete {
            group_id: "missing-group".to_string(),
        },
    )
    .unwrap_err();

    assert_eq!(error, "session_group_not_found");
    assert!(current_mem_state(&state).unwrap().session_groups.is_empty());
}

#[test]
fn empty_session_group_can_be_deleted() {
    let state = routing_test_state();
    let Some(WireEvent::SessionGroupsUpdated { groups }) = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupCreate {
            name: "Empty group".to_string(),
        },
    )
    .unwrap() else {
        panic!("expected session groups update");
    };
    let group_id = groups[0].id.clone();

    let deleted = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionGroupDelete { group_id },
    )
    .unwrap();
    assert!(matches!(
        deleted,
        Some(WireEvent::SessionGroupsUpdated { ref groups }) if groups.is_empty()
    ));
    assert!(current_mem_state(&state).unwrap().session_groups.is_empty());
}

#[test]
fn unsorted_name_is_reserved_for_the_builtin_group() {
    let state = routing_test_state();
    for name in ["Unsorted", " unsorted ", "UNSORTED"] {
        assert_eq!(
            handle_command(
                &state,
                TEST_PORT,
                ClientCommand::SessionGroupCreate {
                    name: name.to_string(),
                },
            )
            .unwrap_err(),
            "session_group_name_reserved"
        );
    }
    assert!(current_mem_state(&state).unwrap().session_groups.is_empty());
}

#[test]
fn snapshot_reports_worker_debug_ui_only_when_debug_store_is_enabled() {
    let mut state = routing_test_state();
    assert!(!snapshot_for(&state, TEST_PORT).server.debug_mode);

    state.debug = Some(Arc::new(DebugStore::create().unwrap()));
    assert!(snapshot_for(&state, TEST_PORT).server.debug_mode);
}

#[test]
fn snapshot_reports_the_active_mem_space_and_paths() {
    let state = routing_test_state();
    let snapshot = snapshot_for(&state, TEST_PORT);

    assert_eq!(snapshot.server.mem.space, ".test_mem");
    assert!(snapshot.server.mem.data_dir.contains("timem_web_data_test"));
    assert!(snapshot.server.mem.space_dir.ends_with(".test_mem"));
    assert!(
        Path::new(&snapshot.server.mem.memory_dir).ends_with(Path::new(".test_mem").join("memory"))
    );
    assert_eq!(snapshot.server.mem.temporary_retention_days, Some(5));
    assert_eq!(
        snapshot.server.mem.temporary_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    assert_eq!(
        snapshot.server.mem.conversation_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    assert!(snapshot.server.mem.claude_codex_tool_discovery);
    assert_eq!(snapshot.server.mem.model_tool_result_bytes, 16 * 1024);
    assert_eq!(snapshot.server.mem.context_compress_threshold_percent, 90);
}

#[test]
fn web_mem_capacity_defaults_follow_launch_mode_without_overriding_saved_values() {
    let root = std::env::temp_dir().join(unique_web_id("mem_capacity_defaults"));
    std::fs::create_dir_all(&root).unwrap();

    let normal = load_web_mem_settings(&root, false).unwrap();
    assert_eq!(normal.temporary_retention_days, Some(5));
    assert_eq!(normal.temporary_capacity_bytes, Some(MEM_CAPACITY_128_MB));
    assert_eq!(
        normal.conversation_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    assert!(normal.claude_codex_tool_discovery);
    assert_eq!(normal.model_tool_result_bytes, 16 * 1024);
    assert_eq!(normal.context_compress_threshold_percent, 90);

    let debug = load_web_mem_settings(&root, true).unwrap();
    assert_eq!(debug.temporary_retention_days, Some(5));
    assert_eq!(debug.temporary_capacity_bytes, Some(MEM_CAPACITY_512_MB));
    assert_eq!(debug.conversation_capacity_bytes, Some(MEM_CAPACITY_128_MB));

    std::fs::write(
        web_mem_settings_path(&root),
        br#"{"temporary_retention_days":null,"temporary_capacity_bytes":null,"conversation_capacity_bytes":536870912}"#,
    )
    .unwrap();
    let saved = load_web_mem_settings(&root, true).unwrap();
    assert_eq!(saved.temporary_retention_days, None);
    assert_eq!(saved.temporary_capacity_bytes, None);
    assert_eq!(saved.conversation_capacity_bytes, Some(MEM_CAPACITY_512_MB));
    assert!(saved.claude_codex_tool_discovery);
    assert_eq!(saved.model_tool_result_bytes, 16 * 1024);
    assert_eq!(saved.context_compress_threshold_percent, 90);

    std::fs::write(
        web_mem_settings_path(&root),
        br#"{"temporary_retention_days":10}"#,
    )
    .unwrap();
    let migrated_normal = load_web_mem_settings(&root, false).unwrap();
    assert_eq!(migrated_normal.temporary_retention_days, Some(10));
    assert_eq!(
        migrated_normal.temporary_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    assert_eq!(
        migrated_normal.conversation_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    assert_eq!(migrated_normal.model_tool_result_bytes, 16 * 1024);
    assert_eq!(migrated_normal.context_compress_threshold_percent, 90);
    let migrated_debug = load_web_mem_settings(&root, true).unwrap();
    assert_eq!(
        migrated_debug.temporary_capacity_bytes,
        Some(MEM_CAPACITY_512_MB)
    );
    assert_eq!(
        migrated_debug.conversation_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_tool_result_budget_is_authoritative_mem_persistent_and_validated() {
    let state = routing_test_state();
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .model_tool_result_bytes,
        16 * 1024
    );

    for max_bytes in [30, 20, 16, 10, 8].map(|kib| kib * 1024) {
        let event = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SystemModelToolResultBytesUpdate { max_bytes },
        )
        .unwrap()
        .unwrap();
        let WireEvent::MemSettingsUpdated {
            model_tool_result_bytes,
            ..
        } = event
        else {
            panic!("expected authoritative MEM settings event")
        };
        assert_eq!(model_tool_result_bytes, max_bytes);
        assert_eq!(
            load_web_mem_settings(&memory_dir, false)
                .unwrap()
                .model_tool_result_bytes,
            max_bytes
        );
    }

    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SystemModelToolResultBytesUpdate {
                max_bytes: 32 * 1024,
            },
        )
        .unwrap_err(),
        "model_tool_result_bytes_invalid"
    );
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .model_tool_result_bytes,
        8 * 1024
    );
}

#[test]
fn context_compress_threshold_is_authoritative_mem_persistent_and_validated() {
    let state = routing_test_state();
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .context_compress_threshold_percent,
        90
    );

    for percent in [80, 85, 90, 95, 100] {
        let command = ClientCommand::SystemContextCompressThresholdUpdate { percent };
        assert_eq!(command.mutation_lane().as_deref(), Some("global"));
        assert!(command.uses_global_mutation_barrier());
        let event = handle_command(&state, TEST_PORT, command).unwrap().unwrap();
        let WireEvent::MemSettingsUpdated {
            context_compress_threshold_percent,
            ..
        } = event
        else {
            panic!("expected authoritative MEM settings event")
        };
        assert_eq!(context_compress_threshold_percent, percent);
        assert_eq!(
            load_web_mem_settings(&memory_dir, false)
                .unwrap()
                .context_compress_threshold_percent,
            percent
        );
    }

    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SystemContextCompressThresholdUpdate { percent: 89 },
        )
        .unwrap_err(),
        "context_compress_threshold_percent_invalid"
    );
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .context_compress_threshold_percent,
        100
    );
    assert_eq!(
        load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .context_compress_threshold_percent,
        100
    );
}

#[test]
fn restore_prompt_context_on_startup_defaults_on_and_persists_via_command() {
    let state = routing_test_state();
    // The default keeps continuity: restarts restore the kept snapshot.
    assert!(
        state
            .mem
            .lock()
            .unwrap()
            .settings
            .restore_prompt_context_on_startup
    );
    assert!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .restore_prompt_context_on_startup
    );

    let command = ClientCommand::SystemRestorePromptContextOnStartupUpdate { enabled: true };
    assert_eq!(command.mutation_lane().as_deref(), Some("global"));
    assert!(command.uses_global_mutation_barrier());
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    let event = handle_command(&state, TEST_PORT, command).unwrap().unwrap();
    let WireEvent::MemSettingsUpdated {
        restore_prompt_context_on_startup,
        ..
    } = event
    else {
        panic!("expected authoritative MEM settings event")
    };
    assert!(restore_prompt_context_on_startup);
    assert!(
        state
            .mem
            .lock()
            .unwrap()
            .settings
            .restore_prompt_context_on_startup
    );
    assert!(
        load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .restore_prompt_context_on_startup
    );
    assert!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .restore_prompt_context_on_startup
    );

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SystemRestorePromptContextOnStartupUpdate { enabled: false },
    )
    .unwrap()
    .unwrap();
    let WireEvent::MemSettingsUpdated {
        restore_prompt_context_on_startup,
        ..
    } = event
    else {
        panic!("expected authoritative MEM settings event")
    };
    assert!(!restore_prompt_context_on_startup);
    assert!(
        !load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .restore_prompt_context_on_startup
    );
}

#[test]
fn restore_prompt_context_on_startup_off_keeps_snapshot_without_importing() {
    let state = routing_test_state();
    // The default is on now; opt out explicitly to cover the off path.
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = false;
    let id = register_real_worker(&state, "handoff-gate-off");
    write_prompt_context_snapshot(&state, &id, &context_handoff_fixture("pd_gate_off")).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&id);
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(
        path.exists(),
        "disabled restore must keep the snapshot for a later opt-in restart"
    );
    let handle = session_worker_handle(&state, &id, None).unwrap();
    assert!(handle
        .export_dynamic_context()
        .unwrap()
        .unwrap()
        .deltas
        .is_empty());
    // Opting in must consume and import the kept snapshot.
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(!path.exists(), "enabled restore consumes the snapshot");
    assert_eq!(
        handle.export_dynamic_context().unwrap().unwrap().deltas,
        context_handoff_fixture("pd_gate_off").deltas
    );
    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn restore_prompt_context_on_startup_covers_off_on_off_toggle_cycle() {
    let state = routing_test_state();
    // Phase 0: opt out explicitly; the cycle below starts from off.
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = false;
    let id = register_real_worker(&state, "handoff-toggle");
    let handle = session_worker_handle(&state, &id, None).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&id);

    // Phase 1 (off): a shutdown snapshot exists; a restart must not import
    // it and must keep it on disk.
    write_prompt_context_snapshot(&state, &id, &context_handoff_fixture("pd_toggle_1")).unwrap();
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(path.exists(), "off keeps the first snapshot");
    assert!(handle
        .export_dynamic_context()
        .unwrap()
        .unwrap()
        .deltas
        .is_empty());

    // Phase 2 (on): the next restart imports and consumes the snapshot.
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(!path.exists(), "on consumes the first snapshot");
    assert_eq!(
        handle.export_dynamic_context().unwrap().unwrap().deltas,
        context_handoff_fixture("pd_toggle_1").deltas
    );

    // Phase 3: keep working under on, then the next shutdown writes a fresh
    // snapshot; toggling back to off must make the next restart skip the new
    // snapshot (kept on disk) without touching the imported context.
    handle
        .import_dynamic_context(context_handoff_fixture("pd_toggle_2"))
        .unwrap();
    persist_prompt_context_snapshots(&state, &state.manager.lock().unwrap()).unwrap();
    assert!(path.exists(), "shutdown snapshot writing is never gated");
    handle.clear_dynamic_context().unwrap();
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = false;
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(path.exists(), "off keeps the second snapshot");
    assert!(
        handle
            .export_dynamic_context()
            .unwrap()
            .unwrap()
            .deltas
            .is_empty(),
        "off restart must not resurrect any imported context"
    );

    // Phase 4: re-enabling later still restores the kept second snapshot.
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(!path.exists());
    assert_eq!(
        handle.export_dynamic_context().unwrap().unwrap().deltas,
        context_handoff_fixture("pd_toggle_2").deltas
    );

    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn corrupt_snapshot_degrades_to_history_only_restore_without_blocking_session() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("corrupt_snapshot_restore"));
    let data_dir = root.join("data");
    let space = "corrupt_snapshot_mem";
    let workspace = root.join("workspace");
    let runtime_log_path = root.join("runtime.log");
    std::fs::create_dir_all(&workspace).unwrap();

    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = workspace.clone();
    template.workspace_dirs = vec![workspace.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template);
    state.runtime_log = RuntimeLog::with_path_and_limit(runtime_log_path.clone(), 64 * 1024);
    state.sessions.lock().unwrap().clear();
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;

    let store = current_session_store(&state).unwrap();
    let session_id = "session_corrupt_snapshot";
    let history_path = store.history_path_for_session(session_id);
    store
        .append_history_record(
            session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "turn_before_corruption".to_string(),
                created_at_ms: 1,
                kind: Some("task".to_string()),
                command_id: None,
                delivery_state: None,
                content: "history survives unreadable snapshot".to_string(),
            },
        )
        .unwrap();
    store
        .upsert_session(&StoredSession {
            model_endpoint_id: None,
            model_endpoint_ids: Vec::new(),
            reasoning_effort_override: None,
            endpoint_reasoning_efforts: BTreeMap::new(),
            endpoint_max_input_tokens: BTreeMap::new(),
            telemetry_reset_at_ms: None,
            session_id: session_id.to_string(),
            display_name: "Corrupt snapshot session".to_string(),
            created_at_ms: 1,
            updated_at_ms: 2,
            current_dir: workspace.display().to_string(),
            profile: StoredSessionProfile::default(),
            env: BTreeMap::new(),
            env_overrides: None,
            mcp_server_ids: Vec::new(),
            state: StoredSessionState::Ready,
            last_turn_id: Some("turn_before_corruption".to_string()),
            raw_chat_history_path: history_path.display().to_string(),
            group_id: None,
            ordinal: 0,
            work_instruction_selected_files: None,
        })
        .unwrap();

    // Simulate an unreadable snapshot payload at the exact handoff path.
    let snapshot_path = store.prompt_context_path_for_session(session_id);
    std::fs::create_dir_all(snapshot_path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&snapshot_path).unwrap();

    // The restore must succeed (history-only) instead of failing the session.
    assert_eq!(restore_stored_sessions(&state).unwrap(), 1);
    let diagnostic = std::fs::read_to_string(&runtime_log_path).unwrap();
    assert!(diagnostic.contains("session_restore_context_snapshot_failed"));
    assert!(diagnostic.contains("prompt_context_read_failed"));
    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(
        session.messages[0].text,
        "history survives unreadable snapshot"
    );
    drop(sessions);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn claude_codex_tool_discovery_setting_is_authoritative_and_mem_persistent() {
    let state = routing_test_state();
    assert!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .claude_codex_tool_discovery
    );

    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::BetaClaudeCodexToolDiscoveryUpdate { enabled: false },
    )
    .unwrap();
    assert!(
        !load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .claude_codex_tool_discovery
    );

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::BetaClaudeCodexToolDiscoveryUpdate { enabled: true },
    )
    .unwrap()
    .unwrap();
    let WireEvent::MemSettingsUpdated {
        claude_codex_tool_discovery,
        ..
    } = event
    else {
        panic!("expected authoritative MEM settings event")
    };
    assert!(claude_codex_tool_discovery);
    assert!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .claude_codex_tool_discovery
    );

    assert!(
        load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .claude_codex_tool_discovery
    );
}

#[test]
fn opening_mem_does_not_run_temporary_retention_on_the_startup_path() {
    let state = routing_test_state();
    let (data_dir, space, store) = {
        let mem = state.mem.lock().unwrap();
        (
            state.template.data_dir.clone(),
            mem.space.clone(),
            mem.session_store.clone(),
        )
    };
    let session = state.sessions.lock().unwrap()["session_a"].clone();
    store
        .upsert_session(&stored_session_from_web_session_with_store(
            &store, &session,
        ))
        .unwrap();
    let expired = ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "startup-retention-regression".to_string(),
        created_at_ms: now_ms_i64() - 6 * MILLIS_PER_DAY,
        kind: ChatHistoryEventKind::Action,
        content: "must remain until the background pass".to_string(),
        extra: BTreeMap::new(),
    };
    store.append_history_record("session_a", &expired).unwrap();

    WebMemState::new(data_dir, space).unwrap();

    assert!(
        read_all_history_records(&store.history_path_for_session("session_a"))
            .unwrap()
            .iter()
            .any(|record| matches!(
                record,
                ChatHistoryRecord::Event { content, .. }
                    if content == "must remain until the background pass"
            ))
    );
}

#[test]
fn mem_temporary_retention_is_mem_scoped_persisted_and_applies_to_all_temporary_data() {
    let state = routing_test_state();
    let (layout, store) = {
        let mem = state.mem.lock().unwrap();
        (mem.layout.clone(), mem.session_store.clone())
    };
    let session = state.sessions.lock().unwrap()["session_a"].clone();
    store
        .upsert_session(&stored_session_from_web_session_with_store(
            &store, &session,
        ))
        .unwrap();
    let now_ms = now_ms_i64();
    let old_ms = now_ms - 6 * MILLIS_PER_DAY;
    let recent_ms = now_ms - MILLIS_PER_DAY;
    for record in [
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "old-message".to_string(),
            created_at_ms: old_ms,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            content: "old user message stays forever".to_string(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "old-action".to_string(),
            created_at_ms: old_ms,
            kind: ChatHistoryEventKind::Action,
            content: "expired temporary action".to_string(),
            extra: BTreeMap::new(),
        },
        ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: "recent-action".to_string(),
            created_at_ms: recent_ms,
            kind: ChatHistoryEventKind::ActionResult,
            content: "recent temporary action result".to_string(),
            extra: BTreeMap::new(),
        },
    ] {
        store.append_history_record("session_a", &record).unwrap();
    }

    std::fs::create_dir_all(layout.api_audit_file().parent().unwrap()).unwrap();
    std::fs::write(
        layout.api_audit_file(),
        serde_json::to_vec(&json!({
            "version": 1,
            "events": [
                {"type":"expired", "time_ms":old_ms},
                {"type":"recent", "time_ms":recent_ms}
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .state = "working".to_string();
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemTemporaryRetentionUpdate {
            days: Some(5),
            max_bytes: None,
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::MemSettingsUpdated {
        temporary_retention_days,
        temporary_capacity_bytes,
        conversation_capacity_bytes,
        claude_codex_tool_discovery,
        ..
    } = event
    else {
        panic!("expected authoritative MEM settings event")
    };
    assert_eq!(temporary_retention_days, Some(5));
    assert_eq!(temporary_capacity_bytes, None);
    assert_eq!(conversation_capacity_bytes, Some(MEM_CAPACITY_128_MB));
    assert!(claude_codex_tool_discovery);

    let retained = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert!(retained.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Message { content, .. } if content == "old user message stays forever"
    )));
    assert!(!retained.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event { content, .. } if content == "expired temporary action"
    )));
    assert!(retained.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event { content, .. } if content == "recent temporary action result"
    )));
    let audit = agent_core::read_api_audit_doc(&agent_core::api_audit_stream_path(
        &layout.api_audit_file(),
    ))
    .unwrap();
    assert_eq!(audit["events"].as_array().unwrap().len(), 1);
    assert_eq!(audit["events"][0]["type"], "recent");
    assert_eq!(
        load_web_mem_settings(store.root(), false)
            .unwrap()
            .temporary_retention_days,
        Some(5)
    );

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemTemporaryRetentionUpdate {
            days: None,
            max_bytes: None,
        },
    )
    .unwrap();
    assert_eq!(
        WebMemState::new(
            state.template.data_dir.clone(),
            state.mem.lock().unwrap().space.clone()
        )
        .unwrap()
        .settings
        .temporary_retention_days,
        None,
        "unlimited retention must survive reopening the same MEM"
    );
}

#[test]
fn ordinary_history_append_does_not_require_or_run_temporary_maintenance() {
    let state = routing_test_state();
    let session = state.sessions.lock().unwrap()["session_a"].clone();
    let store = current_session_store(&state).unwrap();
    store
        .upsert_session(&stored_session_from_web_session_with_store(
            &store, &session,
        ))
        .unwrap();

    append_history_record(
        &state,
        "session_a",
        &ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "ordinary_append".to_string(),
            created_at_ms: 1,
            kind: None,
            command_id: None,
            delivery_state: None,
            content: "hi".to_string(),
        },
    )
    .unwrap();

    let records = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert!(records.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Message { content, .. } if content == "hi"
    )));
}

#[test]
fn idle_temporary_maintenance_is_skipped_while_any_session_has_live_work() {
    let state = routing_test_state();
    assert!(!has_live_mem_work(&state).unwrap());

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.state = "working".to_string();
        session.active_turn_id = Some("turn_live".to_string());
    }

    assert!(has_live_mem_work(&state).unwrap());
}

#[test]
fn idle_temporary_maintenance_is_allowed_only_after_work_is_clear() {
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.pending_turn_id = Some("turn_pending".to_string());
    }
    assert!(has_live_mem_work(&state).unwrap());

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.pending_turn_id = None;
        session.active_turn_id = None;
        session.state = "ready".to_string();
    }
    assert!(!has_live_mem_work(&state).unwrap());
}

#[test]
fn temporary_maintenance_runtime_accumulates_across_restarts_without_counting_stopped_time() {
    let state = routing_test_state();
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    let first_now = tokio::time::Instant::now();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.temporary_maintenance.checkpoint_started_at =
            first_now - Duration::from_secs(3 * 60 * 60);
        assert_eq!(
            checkpoint_temporary_maintenance_runtime(&mut mem, first_now).unwrap(),
            Duration::from_secs(3 * 60 * 60)
        );
    }

    // Reopening reads only the persisted accumulated duration. Wall-clock time
    // while no Timem process is running is not represented in this state.
    let mut reopened = load_temporary_maintenance_runtime_state(&memory_dir).unwrap();
    assert_eq!(
        reopened.accumulated_runtime,
        Duration::from_secs(3 * 60 * 60)
    );
    let second_now = tokio::time::Instant::now();
    reopened.checkpoint_started_at = second_now - Duration::from_secs(3 * 60 * 60);
    reopened.checkpoint(second_now);
    assert_eq!(reopened.accumulated_runtime, TEMPORARY_MAINTENANCE_INTERVAL);
}

#[test]
fn temporary_maintenance_trigger_persists_due_runtime_and_accepts_segment_hint() {
    let state = routing_test_state();
    let now = tokio::time::Instant::now();
    {
        let mut mem = state.mem.lock().unwrap();
        mem.temporary_maintenance.accumulated_runtime =
            TEMPORARY_MAINTENANCE_INTERVAL - Duration::from_secs(1);
        mem.temporary_maintenance.checkpoint_started_at = now - Duration::from_secs(1);
    }
    assert!(checkpoint_and_get_temporary_maintenance_trigger(&state, now).unwrap());

    let other = routing_test_state();
    let hint = {
        let mem = other.mem.lock().unwrap();
        agent_core::api_audit_maintenance_hint_path(&mem.layout.api_audit_file())
    };
    std::fs::create_dir_all(hint.parent().unwrap()).unwrap();
    std::fs::write(&hint, b"audit_segment_rolled\n").unwrap();
    assert!(
        checkpoint_and_get_temporary_maintenance_trigger(&other, tokio::time::Instant::now())
            .unwrap()
    );
}

#[tokio::test]
async fn busy_temporary_maintenance_does_not_reset_due_runtime_or_hint() {
    let state = routing_test_state();
    let (memory_dir, hint) = {
        let mut mem = state.mem.lock().unwrap();
        mem.temporary_maintenance.accumulated_runtime = TEMPORARY_MAINTENANCE_INTERVAL;
        let memory_dir = mem.layout.memory_dir();
        save_temporary_maintenance_runtime_state(&memory_dir, &mem.temporary_maintenance).unwrap();
        (
            memory_dir,
            agent_core::api_audit_maintenance_hint_path(&mem.layout.api_audit_file()),
        )
    };
    std::fs::create_dir_all(hint.parent().unwrap()).unwrap();
    std::fs::write(&hint, b"audit_segment_rolled\n").unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .state = "working".to_string();

    assert_eq!(
        run_idle_temporary_maintenance(state).await.unwrap(),
        TemporaryMaintenanceAttempt::Busy
    );
    assert!(hint.exists());
    assert_eq!(
        load_temporary_maintenance_runtime_state(&memory_dir)
            .unwrap()
            .accumulated_runtime,
        TEMPORARY_MAINTENANCE_INTERVAL
    );
}

#[test]
fn successful_temporary_maintenance_completion_resets_runtime_and_clears_hint() {
    let state = routing_test_state();
    let (memory_dir, hint) = {
        let mut mem = state.mem.lock().unwrap();
        mem.temporary_maintenance.accumulated_runtime = TEMPORARY_MAINTENANCE_INTERVAL;
        let memory_dir = mem.layout.memory_dir();
        save_temporary_maintenance_runtime_state(&memory_dir, &mem.temporary_maintenance).unwrap();
        (
            memory_dir,
            agent_core::api_audit_maintenance_hint_path(&mem.layout.api_audit_file()),
        )
    };
    std::fs::create_dir_all(hint.parent().unwrap()).unwrap();
    std::fs::write(&hint, b"audit_segment_rolled\n").unwrap();

    complete_temporary_maintenance(&state, tokio::time::Instant::now()).unwrap();
    assert!(!hint.exists());
    assert_eq!(
        load_temporary_maintenance_runtime_state(&memory_dir)
            .unwrap()
            .accumulated_runtime,
        Duration::ZERO
    );
}

#[tokio::test]
async fn failed_idle_maintenance_preserves_due_state_records_diagnostics_and_recovers() {
    let mut state = routing_test_state();
    let test_root = std::env::temp_dir().join(unique_web_id("idle_maintenance_failure"));
    let runtime_log_path = test_root.join("runtime.log");
    state.runtime_log = RuntimeLog::with_path_and_limit(runtime_log_path.clone(), 64 * 1024);
    state.lifecycle_diagnostics = LifecycleDiagnostics::install_for_test(&test_root).unwrap();

    let (memory_dir, audit_file, hint) = {
        let mut mem = state.mem.lock().unwrap();
        mem.temporary_maintenance.accumulated_runtime = TEMPORARY_MAINTENANCE_INTERVAL;
        let memory_dir = mem.layout.memory_dir();
        save_temporary_maintenance_runtime_state(&memory_dir, &mem.temporary_maintenance).unwrap();
        let audit_file = mem.layout.api_audit_file();
        let hint = agent_core::api_audit_maintenance_hint_path(&audit_file);
        (memory_dir, audit_file, hint)
    };
    std::fs::create_dir_all(audit_file.parent().unwrap()).unwrap();
    std::fs::create_dir(&audit_file).unwrap();
    std::fs::write(
        &hint,
        b"audit_segment_rolled
",
    )
    .unwrap();

    let error = run_idle_temporary_maintenance(state.clone())
        .await
        .unwrap_err();
    assert!(error.starts_with("api_audit_retention_failed:"));
    assert!(hint.exists(), "a failed pass must remain due for retry");
    assert_eq!(
        load_temporary_maintenance_runtime_state(&memory_dir)
            .unwrap()
            .accumulated_runtime,
        TEMPORARY_MAINTENANCE_INTERVAL,
        "failure must not be committed as successful maintenance"
    );

    record_idle_temporary_maintenance_failure(&state, &error);
    let runtime_record: Value =
        serde_json::from_str(std::fs::read_to_string(&runtime_log_path).unwrap().trim()).unwrap();
    assert_eq!(runtime_record["stage"], "idle_temporary_maintenance_failed");
    assert_eq!(runtime_record["fields"]["error"], error);
    let current_diagnostic = state
        .lifecycle_diagnostics
        .root()
        .unwrap()
        .join("current-runs")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let diagnostic: Value =
        serde_json::from_slice(&std::fs::read(current_diagnostic).unwrap()).unwrap();
    let last = diagnostic["recent_lifecycle_events"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(last["name"], "idle_temporary_maintenance_failed");
    assert_eq!(last["details"]["error"], error);

    std::fs::remove_dir(&audit_file).unwrap();
    std::fs::write(&audit_file, br#"{"version":1,"events":[]}"#).unwrap();
    assert_eq!(
        run_idle_temporary_maintenance(state.clone()).await.unwrap(),
        TemporaryMaintenanceAttempt::Completed
    );
    assert!(!hint.exists());
    assert_eq!(
        load_temporary_maintenance_runtime_state(&memory_dir)
            .unwrap()
            .accumulated_runtime,
        Duration::ZERO
    );

    state
        .lifecycle_diagnostics
        .finish("test_complete", true, None);
    let _ = std::fs::remove_dir_all(test_root);
}

#[tokio::test]
async fn idle_temporary_maintenance_waits_for_the_global_command_barrier() {
    let state = routing_test_state();
    let barrier = state.command_global_barrier.clone();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let _read_guard = barrier.read().unwrap();
        locked_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });
    locked_rx.recv().unwrap();

    let maintenance = tokio::spawn(run_idle_temporary_maintenance(state));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        !maintenance.is_finished(),
        "maintenance must not overlap an accepted browser mutation"
    );

    release_tx.send(()).unwrap();
    holder.join().unwrap();
    maintenance.await.unwrap().unwrap();
}

#[test]
fn conversation_capacity_skips_running_session_and_prunes_another_session() {
    let state = routing_test_state();
    let store = state.mem.lock().unwrap().session_store.clone();
    let web_sessions = state.sessions.lock().unwrap().clone();
    for session in web_sessions.values() {
        store
            .upsert_session(&stored_session_from_web_session_with_store(&store, session))
            .unwrap();
        for turn in 0..2 {
            for role in [ChatHistoryRole::User, ChatHistoryRole::Assistant] {
                store
                    .append_history_record(
                        &session.session_id,
                        &ChatHistoryRecord::Message {
                            role,
                            turn_id: format!("{}_turn_{turn}", session.session_id),
                            created_at_ms: turn,
                            kind: None,
                            command_id: None,
                            delivery_state: None,
                            content: "capacity payload ".repeat(64),
                        },
                    )
                    .unwrap();
            }
        }
    }
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .active_turn_id = Some("session_a_turn_1".to_string());
    let active_path = store.history_path_for_session("session_a");
    let inactive_path = store.history_path_for_session("session_b");
    let active_before = std::fs::read(&active_path).unwrap();
    let inactive_before = std::fs::metadata(&inactive_path).unwrap().len();
    let total = active_before.len() as u64 + inactive_before;

    let removed = apply_conversation_stable_capacity(&state, &store, total - 1).unwrap();

    assert!(
        removed > 0,
        "another Session must still be pruned when the oldest candidate is active"
    );
    assert_eq!(std::fs::read(active_path).unwrap(), active_before);
    assert!(std::fs::metadata(inactive_path).unwrap().len() < inactive_before);
}

#[test]
fn temporary_capacity_evicts_only_complete_oldest_items() {
    let item = |id: &str, bytes: u64, modified_at_ms: i64| MemTemporaryItem {
        id: id.to_string(),
        path: format!("{id}.tmp"),
        kind: "temporary_file".to_string(),
        bytes,
        modified_at_ms,
        deletable: true,
        delete_reason: None,
    };
    let evicted = oldest_temporary_items_to_evict(
        vec![
            item("new", 6, 30),
            item("old", 7, 10),
            item("middle", 5, 20),
        ],
        11,
    );
    assert_eq!(evicted, vec!["old"]);
    assert_eq!(
        oldest_temporary_items_to_evict(vec![item("old", 5, 1), item("new", 6, 2)], 11,),
        Vec::<String>::new(),
        "content exactly at the stable capacity must be retained",
    );
    assert_eq!(
        oldest_temporary_items_to_evict(vec![item("old", 5, 1), item("new", 7, 2)], 11,),
        vec!["old"],
        "crossing capacity by one byte must evict the oldest complete item",
    );
    assert!(
        oldest_temporary_items_to_evict(vec![item("only", 12, 1)], 11)
            .iter()
            .eq(["only"])
    );
}

#[test]
fn temporary_retention_rolls_forward_is_idempotent_and_unlimited_skips_cleanup() {
    let state = routing_test_state();
    let (layout, store) = {
        let mem = state.mem.lock().unwrap();
        (mem.layout.clone(), mem.session_store.clone())
    };
    let session = state.sessions.lock().unwrap()["session_a"].clone();
    store
        .upsert_session(&stored_session_from_web_session_with_store(
            &store, &session,
        ))
        .unwrap();
    let day = MILLIS_PER_DAY;
    let base_now = 20 * day;
    for (created_at_ms, content) in [
        (base_now - 4 * day, "first expires on later tick"),
        (base_now - 5 * day, "exact cutoff remains"),
        (
            base_now - 5 * day - 1,
            "one millisecond before cutoff expires",
        ),
        (base_now - day, "second remains"),
    ] {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Event {
                    role: ChatHistoryRole::System,
                    turn_id: content.to_string(),
                    created_at_ms,
                    kind: ChatHistoryEventKind::Repair,
                    content: content.to_string(),
                    extra: BTreeMap::new(),
                },
            )
            .unwrap();
    }

    assert_eq!(
        apply_temporary_retention(&layout, &store, Some(5), None, base_now)
            .unwrap()
            .history_events,
        1,
        "age retention is strict: the exact cutoff remains and one millisecond older expires",
    );
    let after_boundary_pass =
        read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert!(after_boundary_pass.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event { content, .. } if content == "exact cutoff remains"
    )));
    assert!(!after_boundary_pass.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event { content, .. } if content == "one millisecond before cutoff expires"
    )));
    assert_eq!(
        apply_temporary_retention(&layout, &store, Some(5), None, base_now + 2 * day)
            .unwrap()
            .history_events,
        2,
        "the moving cutoff must expire both records that became old on a later periodic pass"
    );
    assert_eq!(
        apply_temporary_retention(&layout, &store, Some(5), None, base_now + 2 * day).unwrap(),
        TemporaryRetentionResult::default(),
        "repeating a periodic pass at the same cutoff must be idempotent"
    );
    assert_eq!(
        apply_temporary_retention(&layout, &store, None, None, i64::MAX).unwrap(),
        TemporaryRetentionResult::default()
    );
    let retained = read_all_history_records(&store.history_path_for_session("session_a")).unwrap();
    assert!(retained.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event { content, .. } if content == "second remains"
    )));
}

#[test]
fn mem_temporary_items_are_bounded_sorted_safe_and_deletable() {
    let memory_dir = std::env::temp_dir().join(unique_web_id("mem_temporary_items"));
    std::fs::create_dir_all(memory_dir.join("nested")).unwrap();
    for index in 0..105_u64 {
        let path = memory_dir.join("nested").join(format!("item-{index}.tmp"));
        std::fs::write(path, vec![b'x'; usize::try_from(index + 1).unwrap()]).unwrap();
    }
    let persistent = memory_dir.join("persistent.json");
    std::fs::write(&persistent, vec![b'p'; 1000]).unwrap();
    let misleading = memory_dir.join("nested/not-temporary.txt");
    std::fs::write(&misleading, vec![b'n'; 2000]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&persistent, memory_dir.join("nested/link.tmp")).unwrap();

    let items = list_mem_temporary_items_at(&memory_dir).unwrap();
    assert_eq!(items.len(), 100);
    assert!(items.windows(2).all(|pair| pair[0].bytes >= pair[1].bytes));
    assert_eq!(items[0].bytes, 105);
    assert_eq!(items.last().unwrap().bytes, 6);
    assert!(items.iter().all(|item| item.kind == "temporary_file"));
    assert!(!items
        .iter()
        .any(|item| item.path.contains("persistent.json")));
    assert!(!items
        .iter()
        .any(|item| item.path.contains("not-temporary.txt")));
    assert!(!items.iter().any(|item| item.path.contains("link.tmp")));

    let selected = items[0].clone();
    assert_eq!(
        delete_mem_temporary_items_at(&memory_dir, std::slice::from_ref(&selected.id)).unwrap(),
        1
    );
    assert!(!memory_dir.join(&selected.path).exists());
    assert!(persistent.exists());
    assert!(
        delete_mem_temporary_items_at(&memory_dir, &["file:../escape.tmp".to_string()]).is_err()
    );
    assert!(
        delete_mem_temporary_items_at(&memory_dir, &["file:persistent.json".to_string()]).is_err()
    );
    let _ = std::fs::remove_dir_all(memory_dir);
}
#[test]
fn mem_temporary_items_ignore_legacy_shell_job_directories() {
    let memory_dir = std::env::temp_dir().join(unique_web_id("ignore_legacy_shell_jobs"));
    let shell_dir = memory_dir.join("shell_jobs");
    let nested_shell_dir = memory_dir.join("memory/shell_jobs");
    std::fs::create_dir_all(&shell_dir).unwrap();
    std::fs::create_dir_all(&nested_shell_dir).unwrap();
    std::fs::write(shell_dir.join("old.out"), "legacy").unwrap();
    std::fs::write(shell_dir.join("jobs.jsonl"), "legacy index").unwrap();
    std::fs::write(nested_shell_dir.join("old.err"), "legacy").unwrap();
    std::fs::write(memory_dir.join("visible.tmp"), "temporary").unwrap();

    let items = list_mem_temporary_items_at(&memory_dir).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "file:visible.tmp");
    assert!(!items.iter().any(|item| item.path.contains("shell_jobs")));
    let _ = std::fs::remove_dir_all(memory_dir);
}

#[test]
fn mem_temporary_retention_rejects_invalid_values() {
    let state = routing_test_state();
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MemTemporaryRetentionUpdate {
                days: Some(2),
                max_bytes: None
            },
        )
        .unwrap_err(),
        "mem_temporary_retention_days_invalid"
    );
}

#[test]
fn mem_switch_swaps_out_sessions_and_loads_the_selected_space() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let data_dir_raw = std::env::temp_dir().join(unique_web_id("timem_web_mem_switch"));
    std::fs::create_dir_all(&data_dir_raw).unwrap();
    let data_dir = std::fs::canonicalize(data_dir_raw).unwrap();
    let mut template = (*state.template).clone();
    template.current_dir = data_dir.clone();
    template.workspace_dirs = vec![data_dir.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = data_dir.join("alpha").display().to_string();
    state.template = Arc::new(template);
    set_test_mem(
        &state,
        data_dir.clone(),
        &data_dir.join("alpha").display().to_string(),
    );
    state.sessions.lock().unwrap().clear();

    let alpha_session = create_session(
        &state,
        Some("Alpha work".to_string()),
        None,
        BTreeMap::new(),
    )
    .unwrap();
    start_web_turn(&state, &alpha_session, "alpha task").unwrap();

    set_test_mem(
        &state,
        data_dir.clone(),
        &data_dir.join("beta").display().to_string(),
    );
    state.sessions.lock().unwrap().clear();
    let beta_session =
        create_session(&state, Some("Beta work".to_string()), None, BTreeMap::new()).unwrap();
    start_web_turn(&state, &beta_session, "beta task").unwrap();

    set_test_mem(
        &state,
        data_dir.clone(),
        &data_dir.join("alpha").display().to_string(),
    );
    state.sessions.lock().unwrap().clear();
    restore_stored_sessions(&state).unwrap();
    assert!(state.sessions.lock().unwrap().contains_key(&alpha_session));
    assert!(!state.sessions.lock().unwrap().contains_key(&beta_session));

    let mut events = state.events.subscribe();
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemSwitch {
            path: data_dir.join("beta").display().to_string(),
            stop_running: false,
        },
    )
    .unwrap()
    .is_none());

    // The mem switch restores beta sessions, which publish progressive
    // session_created events before the Hello baseline; skip those.
    let snapshot = loop {
        match events.try_recv().unwrap() {
            WireEvent::Hello { snapshot, .. } => break snapshot,
            WireEvent::SemanticEvent { event, .. } => {
                assert!(
                    matches!(*event, WireEvent::SessionCreated { .. }),
                    "unexpected semantic event before hello"
                );
            }
            other => panic!("unexpected event before hello: {other:?}"),
        }
    };
    assert_eq!(
        snapshot.server.mem.space,
        std::fs::canonicalize(data_dir.join("beta"))
            .unwrap()
            .display()
            .to_string()
    );
    assert!(snapshot
        .sessions
        .iter()
        .any(|session| session.session_id == beta_session));
    assert!(!snapshot
        .sessions
        .iter()
        .any(|session| session.session_id == alpha_session));
    let beta_history_path = current_session_store(&state)
        .unwrap()
        .history_path_for_session(&beta_session);
    assert!(
        read_all_history_records(&beta_history_path)
            .unwrap()
            .iter()
            .all(|record| !matches!(
                record,
                ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    kind: Some(kind),
                    ..
                } if kind == RUNTIME_RESTART_HISTORY_KIND
            )),
        "switching memory spaces inside one process is not a runtime restart"
    );
    let instance_path = state.web_instance.lock().unwrap().path().to_path_buf();
    assert_eq!(
        instance_path,
        data_dir.join("beta").join("web_instance.json"),
        "switching mem must also switch the per-MEM Web instance lease"
    );
}

#[test]
fn same_mem_switch_is_a_noop_even_when_work_is_live() {
    let state = routing_test_state();
    let current_path = current_mem_state(&state)
        .unwrap()
        .layout
        .space_dir()
        .display()
        .to_string();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .active_turn_id = Some("active_turn".to_string());

    let snapshot = switch_mem_space(&state, TEST_PORT, &current_path, false).unwrap();
    assert_eq!(snapshot.server.mem.space_dir, current_path);
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"]
            .active_turn_id
            .as_deref(),
        Some("active_turn")
    );
}

#[test]
fn confirmed_mem_switch_stops_real_worker_persists_interruption_and_never_redrives() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("confirmed_mem_switch"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let alpha = data_dir.join("alpha");
    let beta = data_dir.join("beta");
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = alpha.display().to_string();
    state.template = Arc::new(template);
    set_test_mem(&state, data_dir.clone(), &alpha.display().to_string());
    state.sessions.lock().unwrap().clear();

    let entered = Arc::new(AtomicUsize::new(0));
    let session_id = register_cancellable_mem_switch_worker(&state, Arc::clone(&entered), &root);
    let turn = submit_turn(&state, &session_id, "keep running".to_string()).unwrap();
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("queued-before-mem-switch"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "must stop with the old MEM".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    let started = Instant::now();
    while entered.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }
    let old_store = current_session_store(&state).unwrap();
    assert_eq!(
        switch_mem_space(&state, TEST_PORT, &beta.display().to_string(), false).unwrap_err(),
        "mem_switch_active_sessions_confirmation_required"
    );
    assert_eq!(state.manager.lock().unwrap().worker_count(), 1);
    assert_eq!(current_mem_state(&state).unwrap().layout.space_dir(), alpha);

    switch_mem_space(&state, TEST_PORT, &beta.display().to_string(), true).unwrap();
    assert!(state
        .manager
        .lock()
        .unwrap()
        .statuses()
        .iter()
        .all(|status| status.identity.session_id != session_id));
    let stored = old_store.load_session(&session_id).unwrap().unwrap();
    assert_eq!(stored.state, StoredSessionState::Interrupted);

    let mut events = state.events.subscribe();
    switch_mem_space(&state, TEST_PORT, &alpha.display().to_string(), false).unwrap();
    let restored = state.sessions.lock().unwrap()[&session_id].clone();
    assert_eq!(restored.state, "interrupted");
    assert!(restored
        .workers
        .iter()
        .all(|worker| worker.state == "ready"));
    assert_eq!(
        restored
            .turns
            .iter()
            .find(|candidate| candidate.turn_id == turn.turn_id)
            .unwrap()
            .state,
        "interrupted"
    );
    let queued = restored
        .turns
        .iter()
        .find(|candidate| {
            candidate
                .user_entries
                .iter()
                .any(|entry| entry.command_id.as_deref() == Some("queued-before-mem-switch"))
        })
        .expect("queued input remains visible after switching back");
    assert_eq!(queued.state, "interrupted");
    assert_eq!(queued.user_entries[0].text, "must stop with the old MEM");
    assert!(restored.message_queue.is_empty());
    assert!(load_message_queue(&state, &session_id).unwrap().is_empty());
    thread::sleep(Duration::from_millis(30));
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, WireEvent::TurnStarted { .. }));
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mem_switch_requires_a_safe_absolute_directory_path() {
    let state = routing_test_state();
    let too_long = format!("/tmp/{}", "a".repeat(4097));
    for path in [
        "",
        ".",
        "..",
        "../other",
        "alpha/beta",
        "/tmp/../other",
        too_long.as_str(),
    ] {
        assert!(handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MemSwitch {
                path: path.to_string(),
                stop_running: false,
            },
        )
        .is_err());
    }
}

#[test]
fn mem_switch_rejects_active_sessions_before_touching_mem_scoped_instance_leases() {
    let state = routing_test_state();
    let original_mem = current_mem_state(&state).unwrap().space;
    let original_instance_lease = state.web_instance.lock().unwrap().path().to_path_buf();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .active_turn_id = Some("active_turn".to_string());

    assert_eq!(
        switch_mem_space(&state, TEST_PORT, ".next_mem", false).unwrap_err(),
        "mem_switch_active_sessions_confirmation_required"
    );
    assert_eq!(current_mem_state(&state).unwrap().space, original_mem);
    assert_eq!(
        state.web_instance.lock().unwrap().path(),
        original_instance_lease
    );
}

#[test]
fn session_runtime_env_rejects_unknown_empty_and_invalid_values() {
    let state = routing_test_state();
    assert_eq!(
        state
            .template
            .session_settings(&BTreeMap::from([(
                "PATH".to_string(),
                "/tmp/bin".to_string(),
            )]))
            .err()
            .unwrap(),
        "unsupported_session_env_key:PATH"
    );
    for key in ["TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS", "TIMEM_PRIVATE_CA_PEM"] {
        assert_eq!(
            state
                .template
                .session_settings(&BTreeMap::from([(key.to_string(), "true".to_string())]))
                .unwrap_err(),
            format!("unsupported_session_env_key:{key}")
        );
    }
    assert_eq!(
        state
            .template
            .restored_session_settings(&BTreeMap::from([(
                "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
                "TRUE".to_string(),
            )]))
            .unwrap_err(),
        "invalid_cached_session_env:TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"
    );
    assert!(state
        .template
        .restored_session_settings(&BTreeMap::from([(
            "TIMEM_PRIVATE_CA_PEM".to_string(),
            "not a certificate".to_string(),
        )]))
        .unwrap_err()
        .starts_with("invalid_cached_model_private_ca:model_tls_error:"));
    assert_eq!(
        state
            .template
            .session_settings(&BTreeMap::from([(
                "TIMEM_MODEL".to_string(),
                "  ".to_string(),
            )]))
            .err()
            .unwrap(),
        "empty_session_env_value:TIMEM_MODEL"
    );
    assert_eq!(
        state
            .template
            .session_settings(&BTreeMap::from([(
                "TIMEM_TIMEOUT".to_string(),
                "0".to_string(),
            )]))
            .err()
            .unwrap(),
        "invalid_session_timeout"
    );
    assert_eq!(
        state
            .template
            .session_settings(&BTreeMap::from([(
                "TIMEM_RESPONSE_PROTOCOL".to_string(),
                "yaml".to_string(),
            )]))
            .err()
            .unwrap(),
        "invalid_session_response_protocol"
    );
    assert!(state
        .template
        .session_settings(&BTreeMap::from([(
            "TIMEM_STREAM".to_string(),
            "sometimes".to_string(),
        )]))
        .unwrap_err()
        .contains("invalid_TIMEM_STREAM"));
}

#[test]
fn restored_session_env_ignores_newer_host_transport_cache_but_not_explicit_overrides() {
    let cached = BTreeMap::from([
        (
            "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
            "true".to_string(),
        ),
        (
            "TIMEM_PRIVATE_CA_PEM".to_string(),
            "-----BEGIN CERTIFICATE-----\ncache-only\n-----END CERTIFICATE-----".to_string(),
        ),
        ("TIMEM_MODEL".to_string(), "cached-model".to_string()),
    ]);
    let compatible_cache = forward_compatible_session_cache(&cached, &BTreeMap::new());
    assert_eq!(compatible_cache.len(), 2);
    let sanitized = sanitize_restored_session_env(cached.clone(), &BTreeMap::new());
    assert_eq!(
        sanitized.get("TIMEM_MODEL").map(String::as_str),
        Some("cached-model")
    );
    assert!(!sanitized.contains_key("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"));
    assert!(!sanitized.contains_key("TIMEM_PRIVATE_CA_PEM"));

    let explicit = BTreeMap::from([(
        "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
        "true".to_string(),
    )]);
    let sanitized = sanitize_restored_session_env(cached, &explicit);
    assert_eq!(
        sanitized
            .get("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        routing_test_state()
            .template
            .session_settings(&sanitized)
            .unwrap_err(),
        "unsupported_session_env_key:TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"
    );
}

#[test]
fn session_runtime_env_accepts_an_explicitly_unconfigured_api_key_draft() {
    let state = routing_test_state();
    let settings = state
        .template
        .session_settings(&BTreeMap::from([(
            "TIMEM_API_KEY".to_string(),
            String::new(),
        )]))
        .unwrap();
    assert!(settings.config.api_key.is_empty());
}

#[test]
fn session_runtime_env_restores_protocol_base_url_and_model_as_one_configuration() {
    let state = routing_test_state();
    let settings = state
        .template
        .session_settings(&BTreeMap::from([
            (
                "TIMEM_BASE_URL".to_string(),
                "https://gateway.example.test/v1".to_string(),
            ),
            ("TIMEM_API_PROTOCOL".to_string(), "anthropic".to_string()),
            ("TIMEM_MODEL".to_string(), "custom-model".to_string()),
            ("TIMEM_API_KEY".to_string(), String::new()),
        ]))
        .unwrap();
    assert_eq!(settings.config.base_url, "https://gateway.example.test/v1");
    assert_eq!(
        settings.config.api_protocol,
        agent_core::ApiProtocol::Anthropic
    );
    assert_eq!(settings.config.model, "custom-model");
    assert!(settings.config.api_key.is_empty());
}

#[test]
fn ask_mode_does_not_announce_work_instructions_before_user_acceptance() {
    let state = routing_test_state();
    let session_id = "session_a";
    let current_dir = std::env::temp_dir().join(format!(
        "timem_web_work_instruction_notice_{}",
        unique_web_id("test")
    ));
    std::fs::create_dir_all(&current_dir).unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        session.current_dir = current_dir.display().to_string();
    }
    std::fs::write(current_dir.join("AGENTS.md"), "Wait for approval.").unwrap();

    assert!(work_instruction_notice_event(&state, session_id).is_none());
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(session_id)
        .unwrap()
        .work_instruction_allowed = Some(true);
    assert!(work_instruction_notice_event(&state, session_id).is_some());
}

fn routing_test_state() -> AppState {
    let config = ModelServiceConfig {
        interaction: Default::default(),
        model: "test-model".to_string(),
        base_url: "http://127.0.0.1".to_string(),
        api_key: "test".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        timeout_secs: 1,
        max_llm_output_tokens: 1_024,
        max_llm_input_tokens: 10_000,
        api_protocol: agent_core::ApiProtocol::OpenAiCompatible,
        response_protocol: ResponseProtocolKind::Xml,
        openai_compatible: agent_core::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    };
    let template = WorkerTemplate {
        settings: Arc::new(Mutex::new(RuntimeSettings {
            config,
            bash_approval_mode: BashApprovalMode::Ask,
            work_instruction_mode: WorkInstructionLoadMode::Off,
            include_reasoning_in_context: true,
            max_rounds: agent_core::UNLIMITED_ROUND_BUDGET,
        })),
        data_dir: std::env::temp_dir().join(unique_web_id("timem_web_data_test")),
        initial_space: ".test_mem".to_string(),
        env: BTreeMap::new(),
        current_dir: PathBuf::from("/work"),
        workspace_dirs: vec![PathBuf::from("/work")],
        reminder_tips_config: agent_core::ReminderTipsConfig::default(),
    };
    let sessions = ["session_a", "session_b"]
        .into_iter()
        .enumerate()
        .map(|(ordinal, session_id)| {
            (
                session_id.to_string(),
                test_web_session(session_id, ordinal as u32, format!("Agent {ordinal}")),
            )
        })
        .collect();
    let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
    AppState {
        token: "test".to_string(),
        listen_port: std::sync::Arc::new(std::sync::atomic::AtomicU16::new(TEST_PORT)),
        session_restore_in_progress: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        public_access: false,
        manager: Arc::new(Mutex::new(CoreSessionWorkerManager::new())),
        mem: Arc::new(Mutex::new(
            WebMemState::new(template.data_dir.clone(), template.initial_space.clone()).unwrap(),
        )),
        session_view_focus: Arc::new(Mutex::new(BTreeMap::new())),
        template: Arc::new(template),
        model_endpoint_imports: Arc::new(Mutex::new(Vec::new())),
        model_endpoint_health: Arc::new(Mutex::new(BTreeMap::new())),
        events: events.clone(),
        sessions: Arc::new(Mutex::new(sessions)),
        command_dedup: Arc::new(Mutex::new(CommandDedupCache::default())),
        semantic_delivery: Arc::new(SemanticEventDelivery::new(events.clone())),
        web_instance: Arc::new(Mutex::new(
            WebInstanceLease::acquire(
                &std::env::temp_dir().join(unique_web_id("routing_test_web_instance.json")),
            )
            .unwrap(),
        )),
        web_instance_registration: Arc::new(Mutex::new(None)),
        command_lanes: Arc::new(Mutex::new(HashMap::new())),
        command_global_barrier: Arc::new(RwLock::new(())),
        mem_epoch: Arc::new(RwLock::new(1)),
        debug: None,
        runtime_log: RuntimeLog::default(),
        lifecycle_diagnostics: LifecycleDiagnostics::disabled(),
        runtime_started_at: agent_core::local_datetime_label(),
        upgrade: self_upgrade::new_upgrade_runtime(None),
        restart_notify: Arc::new(tokio::sync::Notify::new()),
        restart_args: Arc::new(Vec::new()),
        restart_public_token: None,
        mem_mail_runtime: Arc::new(MemMailRuntime::default()),
        mailbox_state_cache: Arc::new(Mutex::new(HashMap::new())),
        mailbox_send_receipt_watch: Arc::new(Mutex::new(std::collections::BTreeSet::new())),
        mailbox_send_lane_locks: Arc::new(Mutex::new(HashMap::new())),
        resource_samples: Arc::new(session_resource_monitor::ResourceSampleCache::new()),
        file_previews: Arc::new(file_preview::FilePreviewLinks::default()),
    }
}

#[tokio::test]
async fn file_preview_link_endpoint_is_session_scoped_and_serves_text() {
    let mut state = routing_test_state();
    let dir = std::env::temp_dir().join(unique_web_id("file_preview_endpoint_test"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("note.txt"),
        "hello from preview <script>alert(1)</script>\n",
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.current_dir = dir.display().to_string();
    }

    let issued = file_preview::create_file_preview_link(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41000))),
        Json(file_preview::FilePreviewLinkRequest {
            session_id: "session_a".to_string(),
            path: "note.txt".to_string(),
        }),
    )
    .await;
    assert_eq!(issued.status(), StatusCode::OK);
    let issued_body = axum::body::to_bytes(issued.into_body(), 64 * 1024)
        .await
        .unwrap();
    let issued_json: Value = serde_json::from_slice(&issued_body).unwrap();
    let url = issued_json["url"].as_str().unwrap();
    let token = url.strip_prefix("/api/file-preview/").unwrap().to_string();

    let preview = file_preview::serve_file_preview(
        State((state.clone(), TEST_PORT)),
        axum::extract::Path(token),
        Query(file_preview::FilePreviewQuery::default()),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview_body = axum::body::to_bytes(preview.into_body(), 64 * 1024)
        .await
        .unwrap();
    let preview_html = String::from_utf8(preview_body.to_vec()).unwrap();
    assert!(preview_html.contains("hello from preview"));
    assert!(!preview_html.contains("<script>alert(1)</script>"));
    assert!(preview_html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(preview_html.contains("note.txt"));

    let escaped = file_preview::create_file_preview_link(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41000))),
        Json(file_preview::FilePreviewLinkRequest {
            session_id: "session_a".to_string(),
            path: "../outside.txt".to_string(),
        }),
    )
    .await;
    assert_eq!(escaped.status(), StatusCode::BAD_REQUEST);

    state.public_access = true;
    let unauthorized = file_preview::create_file_preview_link(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        ConnectInfo(SocketAddr::from(([192, 168, 0, 10], 41000))),
        Json(file_preview::FilePreviewLinkRequest {
            session_id: "session_a".to_string(),
            path: "note.txt".to_string(),
        }),
    )
    .await;
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mem_temporary_commands_return_correlated_results_without_background_broadcast() {
    assert!(ClientCommand::MemTemporaryItemsList.result_is_direct());
    assert!(!ClientCommand::MemTemporaryItemsList.result_is_sensitive());
    assert!(ClientCommand::MemTemporaryItemsDelete { ids: Vec::new() }.result_is_direct());
    assert!(!ClientCommand::MemTemporaryItemsDelete { ids: Vec::new() }.result_is_sensitive());

    let state = routing_test_state();
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();
    std::fs::write(memory_dir.join("listed.tmp"), b"temporary payload").unwrap();

    let list_command_id = "mem_temporary_list_direct";
    assert!(reserve_command_dedup(&state, list_command_id)
        .unwrap()
        .is_none());
    let list = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: Some(list_command_id.to_string()),
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::MemTemporaryItemsList,
        },
    );
    assert!(matches!(
        list.ack,
        Some(WireEvent::CommandAck {
            status: CommandAckStatus::Committed,
            ..
        })
    ));
    let Some(WireEvent::MemTemporaryItems { items, error }) = list.event else {
        panic!("list command must return its result directly")
    };
    assert!(error.is_none());
    assert!(items.iter().any(|item| item.id == "file:listed.tmp"));
    assert!(matches!(
        reserve_command_dedup(&state, list_command_id).unwrap(),
        Some(CommandDedupState::Committed {
            serialized_event: Some(_),
            ..
        })
    ));

    let delete_command_id = "mem_temporary_delete_direct";
    assert!(reserve_command_dedup(&state, delete_command_id)
        .unwrap()
        .is_none());
    let delete = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: Some(delete_command_id.to_string()),
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::MemTemporaryItemsDelete {
                ids: vec!["file:listed.tmp".to_string()],
            },
        },
    );
    assert!(matches!(
        delete.ack,
        Some(WireEvent::CommandAck {
            status: CommandAckStatus::Committed,
            ..
        })
    ));
    let Some(WireEvent::MemTemporaryItems { items, error }) = delete.event else {
        panic!("delete command must return the refreshed list directly")
    };
    assert!(error.is_none());
    assert!(!items.iter().any(|item| item.id == "file:listed.tmp"));
    assert!(!memory_dir.join("listed.tmp").exists());
}

// 回归（用户反馈：巨型会话选中后一直"会话内容未加载，点击重试"，只剩"加载更早"
// 能翻到几天前的内容）：`session_turns_load` 的结果此前没被列入 direct 投递，
// handler 返回的 `SessionTurns` 在 `execute_browser_command` 完成路径被静默丢弃，
// 而它又不 publish 语义事件，前端永远等不到 turns。WebUI 对该命令不带
// command_id（见 command_outbox.ts UNCORRELATED_REQUESTS），所以必须同时覆盖
// 有关联 id 和无关联 id 两条路径。
#[test]
fn session_turns_load_delivers_turns_directly_with_or_without_command_id() {
    assert!(ClientCommand::SessionTurnsLoad {
        session_id: "session_a".to_string()
    }
    .result_is_direct());
    assert!(!ClientCommand::SessionTurnsLoad {
        session_id: "session_a".to_string()
    }
    .result_is_sensitive());

    let state = routing_test_state();
    let records = vec![
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_recent".to_string(),
            created_at_ms: 20,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            content: "most recent task".to_string(),
        },
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            turn_id: "turn_older".to_string(),
            created_at_ms: 10,
            kind: Some("task".to_string()),
            command_id: None,
            delivery_state: None,
            content: "older task".to_string(),
        },
    ];
    let turns = restored_turns_from_history_records(&records);
    assert_eq!(turns.len(), 2);
    // Simulate a snapshot-omitted session: turns live in the Host, the client
    // only holds the `turns_omitted` marker and must fetch them on selection.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .turns = turns;
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .turns_omitted = true;

    // Correlated request: result rides on the completion event plus a Committed ack.
    let command_id = "session_turns_load_correlated";
    assert!(reserve_command_dedup(&state, command_id).unwrap().is_none());
    let correlated = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: Some(command_id.to_string()),
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::SessionTurnsLoad {
                session_id: "session_a".to_string(),
            },
        },
    );
    assert!(matches!(
        correlated.ack,
        Some(WireEvent::CommandAck {
            status: CommandAckStatus::Committed,
            ..
        })
    ));
    let Some(WireEvent::SessionTurns { session_id, turns }) = correlated.event else {
        panic!("session_turns_load must deliver its result directly");
    };
    assert_eq!(session_id, "session_a");
    let turn_ids = turns
        .iter()
        .map(|turn| turn.turn_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(turn_ids, ["turn_older", "turn_recent"]);
    assert!(matches!(
        reserve_command_dedup(&state, command_id).unwrap(),
        Some(CommandDedupState::Committed {
            serialized_event: Some(_),
            ..
        })
    ));

    // Uncorrelated request (exactly what the WebUI sends): no ack, but the
    // payload must still be returned to the delivery layer.
    let uncorrelated = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: None,
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::SessionTurnsLoad {
                session_id: "session_a".to_string(),
            },
        },
    );
    assert!(uncorrelated.ack.is_none());
    let Some(WireEvent::SessionTurns { session_id, turns }) = uncorrelated.event else {
        panic!("uncorrelated session_turns_load must still deliver its result");
    };
    assert_eq!(session_id, "session_a");
    assert_eq!(turns.len(), 2);
}

fn set_test_mem(state: &AppState, data_dir: PathBuf, space: &str) {
    *state.mem.lock().unwrap() = WebMemState::new(data_dir, space.to_string()).unwrap();
}

fn test_web_session(session_id: &str, ordinal: u32, display_name: String) -> WebSession {
    let context_id = test_context_id(session_id);
    let worker_id = test_worker_id(session_id);
    let settings = test_runtime_settings();
    let work_instruction = WebWorkInstructionView {
        mode: agent_core::work_instruction_mode_label(settings.work_instruction_mode).to_string(),
        files: Vec::new(),
        session_work_file: String::new(),
        session_work_file_size_bytes: 0,
    };
    WebSession {
        session_id: session_id.to_string(),
        turns_omitted: false,
        group_id: None,
        display_name,
        ordinal,
        state: "ready".to_string(),
        current_dir: "/work".to_string(),
        restart_cwd_decision: None,
        debug_dir: None,
        preview_throttle: Default::default(),
        max_llm_input_tokens: 10_000,
        tools: Vec::new(),
        mcp_server_ids: Vec::new(),
        mcp_config_revision: 0,
        applied_mcp_config_revision: 0,
        runtime_profile: test_runtime_profile(),
        contexts: vec![WebContext {
            context_id: context_id.clone(),
            current_dir: "/work".to_string(),
            worker_ids: vec![worker_id.clone()],
        }],
        workers: vec![WebWorker {
            worker_id: worker_id.clone(),
            context_id: context_id.clone(),
            display_name: format!("ID{ordinal}"),
            ordinal,
            state: "ready".to_string(),
            parent_worker_id: None,
        }],
        active_context_id: context_id,
        primary_worker_id: worker_id,
        attachments: Vec::new(),
        roles: Vec::new(),
        consumed_attachment_ids: BTreeSet::new(),
        messages: Vec::new(),
        turns: Vec::new(),
        history_before_cursor: None,
        history_has_more: false,
        resume_notice_pending: false,
        active_turn_id: None,
        cancelling_turn_id: None,
        pending_turn_id: None,
        turn_projection: TurnProjectionCache::default(),
        active_memo: None,
        timers: Vec::new(),
        context_cleared_at_ms: None,
        telemetry_reset_at_ms: None,
        previous_memo_for_notice: None,
        message_queue: SessionMessageQueue::new(MAX_NEXT_TURN_INTENTS),
        pending_completion_message_id: None,
        pending_unconsumed_supplements: Vec::new(),
        reported_session_working_worker_count: None,
        restored_context_prompt_tokens: None,
        work_instruction_allowed: None,
        pending_work_instruction_turn: None,
        work_instruction_selection: None,
        work_instruction,
        runtime: WebSessionRuntime {
            model_endpoint_id: None,
            active_model_endpoint_id: None,
            model_endpoint_ids: Vec::new(),
            reasoning_effort_override: None,
            endpoint_reasoning_efforts: BTreeMap::new(),
            endpoint_max_input_tokens: BTreeMap::new(),
            settings,
            env: BTreeMap::new(),
            env_overrides: BTreeMap::new(),
            forward_compatible_cache: BTreeMap::new(),
        },
    }
}

fn test_context_id(session_id: &str) -> String {
    format!("context_{session_id}")
}

fn test_worker_id(session_id: &str) -> String {
    format!("worker_{session_id}")
}

fn test_runtime_settings() -> RuntimeSettings {
    RuntimeSettings {
        config: ModelServiceConfig {
            interaction: Default::default(),
            model: "model".to_string(),
            base_url: "http://127.0.0.1:9".to_string(),
            api_key: "test".to_string(),
            http_headers: Default::default(),
            request_fields: Default::default(),
            timeout_secs: 1,
            max_llm_output_tokens: 1_024,
            max_llm_input_tokens: 10_000,
            api_protocol: agent_core::ApiProtocol::OpenAiCompatible,
            response_protocol: ResponseProtocolKind::Xml,
            openai_compatible: agent_core::OpenAiCompatibleOptions::default(),
            http_transport: Default::default(),
        },
        bash_approval_mode: BashApprovalMode::Ask,
        work_instruction_mode: WorkInstructionLoadMode::Off,
        include_reasoning_in_context: true,
        max_rounds: agent_core::UNLIMITED_ROUND_BUDGET,
    }
}

fn test_runtime_profile() -> WebSessionRuntimeProfile {
    WebSessionRuntimeProfile {
        model_endpoint_id: None,
        active_model_endpoint_id: None,
        model_endpoint_ids: Vec::new(),
        endpoint_reasoning_efforts: BTreeMap::new(),
        endpoint_max_input_tokens: BTreeMap::new(),
        reasoning_effort: None,
        model: "model".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "http://127.0.0.1:9".to_string(),
        timeout_secs: 1,
        max_llm_input_tokens: 10_000,
        max_llm_output_tokens: 1_024,
        stream: false,
        max_rounds: "unlimited".to_string(),
        bash_approval: "ask".to_string(),
        work_instructions: "off".to_string(),
        include_reasoning_in_context: true,
        api_key_configured: true,
    }
}

#[test]
fn round_budget_configuration_accepts_ui_choices_and_rejects_invalid_values() {
    assert_eq!(parse_round_budget("50").unwrap(), 50);
    assert_eq!(parse_round_budget("200").unwrap(), 200);
    assert_eq!(parse_round_budget("500").unwrap(), 500);
    assert_eq!(
        parse_round_budget("unlimited").unwrap(),
        agent_core::UNLIMITED_ROUND_BUDGET
    );
    assert_eq!(
        round_budget_value(agent_core::UNLIMITED_ROUND_BUDGET),
        "unlimited"
    );
    assert_eq!(
        parse_round_budget("0").unwrap_err(),
        "invalid_session_max_rounds"
    );
    assert_eq!(
        parse_round_budget("not-a-number").unwrap_err(),
        "invalid_session_max_rounds"
    );
}

#[test]
fn snapshot_exposes_unlimited_max_steps_as_the_session_default() {
    let state = routing_test_state();
    let snapshot = snapshot_for(&state, TEST_PORT);
    let option = snapshot
        .server
        .runtime_options
        .iter()
        .find(|option| option.key == "TIMEM_MAX_ROUNDS")
        .expect("max steps runtime option");
    assert_eq!(option.value, "unlimited");
    assert_eq!(
        snapshot
            .server
            .session_env_defaults
            .get("TIMEM_MAX_ROUNDS")
            .map(String::as_str),
        Some("unlimited")
    );
}

fn final_response_topic(session_id: &str, answer: String) -> CoreTopicEvent {
    CoreTopicEvent::new(
        session_id,
        CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
        CoreSessionState::Finished,
        json!({
            "status": "ALL_FINISHED",
            "final_answer": answer,
            "continue_work": false,
            "global": { "working_worker_count": 0 },
        }),
    )
    .with_worker_scope(test_context_id(session_id), test_worker_id(session_id))
}

fn handle_worker_event(state: &AppState, session_id: &str, event: CoreSessionWorkerEvent) {
    let event = match event {
        CoreSessionWorkerEvent::Topics(events) => CoreSessionWorkerEvent::Topics(
            events
                .into_iter()
                .map(|event| {
                    if event.context_id.is_none() || event.worker_id.is_none() {
                        event.with_worker_scope(
                            test_context_id(session_id),
                            test_worker_id(session_id),
                        )
                    } else {
                        event
                    }
                })
                .collect(),
        ),
        event => event,
    };
    handle_scoped_worker_event(
        state,
        session_id,
        &test_context_id(session_id),
        &test_worker_id(session_id),
        event,
    );
}

fn drain_wire_events(receiver: &mut broadcast::Receiver<WireEvent>) -> Vec<WireEvent> {
    let mut events = Vec::new();
    loop {
        match receiver.try_recv() {
            Ok(WireEvent::SemanticEvent { event, .. }) => events.push(*event),
            Ok(event) => events.push(event),
            Err(broadcast::error::TryRecvError::Empty)
            | Err(broadcast::error::TryRecvError::Closed) => return events,
            Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                panic!("topic routing test exceeded broadcast capacity: skipped {skipped} events")
            }
        }
    }
}

#[test]
fn response_preview_and_final_event_keep_authoritative_turn_timeline_order() {
    let state = routing_test_state();
    let session_id = "session_a";
    let web_turn = start_web_turn(&state, session_id, "inspect the stream order").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_timeline_order";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );

    let preview = |attempt: u64, revision: u64, text: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": attempt,
                "revision": revision,
                "interruption": null,
                "response": {
                    "attempt": attempt,
                    "revision": revision,
                    "text": text,
                    "status": "intermediate"
                }
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    response_preview::publish(&state, session_id, &worker_id, &preview(1, 1, "first"));
    let first_seq = state.sessions.lock().unwrap()[session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == web_turn.turn_id)
        .unwrap()
        .preview
        .as_ref()
        .unwrap()["timeline_seq"]
        .as_u64()
        .unwrap();
    assert_eq!(first_seq, 1);

    response_preview::publish(&state, session_id, &worker_id, &preview(1, 2, "revised"));
    let revised_seq = state.sessions.lock().unwrap()[session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == web_turn.turn_id)
        .unwrap()
        .preview
        .as_ref()
        .unwrap()["timeline_seq"]
        .as_u64()
        .unwrap();
    assert_eq!(revised_seq, first_seq);

    append_turn_user_entry(
        &state,
        session_id,
        "supplement",
        "later supplement".to_string(),
    )
    .unwrap();
    let supplement_seq = state.sessions.lock().unwrap()[session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == web_turn.turn_id)
        .unwrap()
        .user_entries
        .last()
        .unwrap()
        .timeline_seq
        .unwrap();
    assert!(supplement_seq > first_seq);

    append_turn_event(
        &state,
        session_id,
        Some(&web_turn.turn_id),
        "core_topic",
        json!({
            "topic": {"name": CORE_TOPIC_MODEL_RESPONSE},
            "payload": {"free_talk": "settled first attempt"}
        }),
    )
    .unwrap();
    let final_seq = state.sessions.lock().unwrap()[session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == web_turn.turn_id)
        .unwrap()
        .events
        .last()
        .unwrap()
        .timeline_seq
        .unwrap();
    assert_eq!(final_seq, first_seq);
    assert!(final_seq < supplement_seq);

    response_preview::publish(
        &state,
        session_id,
        &worker_id,
        &preview(2, 3, "second attempt"),
    );
    let second_attempt_seq = state.sessions.lock().unwrap()[session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == web_turn.turn_id)
        .unwrap()
        .preview
        .as_ref()
        .unwrap()["timeline_seq"]
        .as_u64()
        .unwrap();
    assert!(second_attempt_seq > supplement_seq);
}

#[test]
fn primary_core_projection_is_cached_revisioned_and_not_rewritten_by_stale_or_subworker_events() {
    let state = routing_test_state();
    let session_id = "session_a";
    let token = agent_core::TurnToken {
        session_id: session_id.to_string(),
        turn_id: "turn_projection_test".to_string(),
        epoch: 7,
    };
    let active = agent_core::TurnProjection::Active(agent_core::ActiveTurnProjection {
        token: token.clone(),
        stop_requested: false,
        input_admission: agent_core::TurnInputAdmission::Open,
        activity: agent_core::TurnActivity::Running,
    });
    let finished = agent_core::TurnProjection::Finished(agent_core::FinishedTurnProjection {
        token: token.clone(),
        outcome: agent_core::TurnProjectionOutcome::Completed,
    });
    let mut events = state.events.subscribe();

    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(active.clone()),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(active.clone()),
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &test_context_id(session_id),
        "subworker",
        CoreSessionWorkerEvent::TurnProjection(finished.clone()),
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = sessions.get(session_id).unwrap();
        let current = session.turn_projection.current().unwrap();
        assert_eq!(current.revision, 1);
        assert_eq!(current.projection, active);
        assert_eq!(session.state, "working");
    }

    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(finished.clone()),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token,
                stop_requested: true,
                input_admission: agent_core::TurnInputAdmission::Closed,
                activity: agent_core::TurnActivity::WaitingUser,
            },
        )),
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = sessions.get(session_id).unwrap();
        let current = session.turn_projection.current().unwrap();
        assert_eq!(current.revision, 2);
        assert_eq!(current.projection, finished);
        assert_eq!(session.state, "ready");
    }

    let projected = drain_wire_events(&mut events)
        .into_iter()
        .filter_map(|event| match event {
            WireEvent::TurnProjection { projection, .. } => Some(projection),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        projected
            .iter()
            .map(|item| item.revision)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
}

fn wait_for_web_worker_event(
    state: &AppState,
    worker_id: &str,
    label: &str,
) -> CoreSessionWorkerEvent {
    let started = Instant::now();
    loop {
        if let Some(event) = state.manager.lock().unwrap().try_recv_event(worker_id) {
            return event;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{label} timed out waiting for worker event"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn concurrent_agent_topics_stay_in_their_own_session_and_wire_payload() {
    const EVENTS_PER_AGENT: usize = 60;
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    let workers = ["session_a", "session_b"].map(|session_id| {
        let state = state.clone();
        thread::spawn(move || {
            for index in 0..EVENTS_PER_AGENT {
                let answer = format!("{session_id}:reply:{index}");
                handle_worker_event(
                    &state,
                    session_id,
                    CoreSessionWorkerEvent::Topics(vec![final_response_topic(session_id, answer)]),
                );
            }
        })
    });
    for worker in workers {
        worker.join().expect("topic routing worker must not panic");
    }

    let sessions = state.sessions.lock().unwrap();
    for session_id in ["session_a", "session_b"] {
        let session = sessions.get(session_id).unwrap();
        assert_eq!(session.messages.len(), EVENTS_PER_AGENT);
        assert!(session
            .messages
            .iter()
            .all(|message| message.text.starts_with(&format!("{session_id}:reply:"))));
        assert_eq!(session.state, "ready");
    }
    drop(sessions);

    let mut forwarded = BTreeMap::<String, usize>::new();
    for event in drain_wire_events(&mut events) {
        if let WireEvent::CoreTopic { event, .. } = event {
            let session_id = event["session_id"].as_str().unwrap().to_string();
            *forwarded.entry(session_id).or_default() += 1;
        }
    }
    assert_eq!(forwarded.get("session_a"), Some(&EVENTS_PER_AGENT));
    assert_eq!(forwarded.get("session_b"), Some(&EVENTS_PER_AGENT));
}

#[test]
fn barrier_synchronized_sessions_keep_request_action_final_and_completion_scoped() {
    const SESSIONS: usize = 8;
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.clear();
        for ordinal in 0..SESSIONS {
            let session_id = format!("barrier_session_{ordinal}");
            sessions.insert(
                session_id.clone(),
                test_web_session(&session_id, ordinal as u32, format!("Agent {ordinal}")),
            );
        }
    }
    for ordinal in 0..SESSIONS {
        start_web_turn(
            &state,
            &format!("barrier_session_{ordinal}"),
            &format!("task-{ordinal}"),
        )
        .unwrap();
    }
    let start = Arc::new(std::sync::Barrier::new(SESSIONS));
    let after_request = Arc::new(std::sync::Barrier::new(SESSIONS));
    let after_action = Arc::new(std::sync::Barrier::new(SESSIONS));
    let threads = (0..SESSIONS)
        .map(|ordinal| {
            let state = state.clone();
            let start = Arc::clone(&start);
            let after_request = Arc::clone(&after_request);
            let after_action = Arc::clone(&after_action);
            thread::spawn(move || {
                let session_id = format!("barrier_session_{ordinal}");
                start.wait();
                handle_worker_event(
                    &state,
                    &session_id,
                    CoreSessionWorkerEvent::ModelRequest {
                        emitted_at_ms: 0,
                        round: 1,
                        prompt: String::new(),
                        interaction_profile: None,
                        interaction_request: None,
                        api_payload: None,
                    },
                );
                after_request.wait();
                let action = CoreTopicEvent::new(
                    &session_id,
                    CoreTopic::new(CORE_TOPIC_ACTION, json!({ "event": "finish" })),
                    CoreSessionState::Running,
                    json!({ "action": "run_bash", "status": "completed", "marker": session_id }),
                );
                handle_worker_event(
                    &state,
                    &session_id,
                    CoreSessionWorkerEvent::Topics(vec![action]),
                );
                after_action.wait();
                handle_worker_event(
                    &state,
                    &session_id,
                    CoreSessionWorkerEvent::Topics(vec![final_response_topic(
                        &session_id,
                        format!("final-{ordinal}"),
                    )]),
                );
                handle_worker_event(
                    &state,
                    &session_id,
                    CoreSessionWorkerEvent::TurnFinished {
                        outcome: TurnOutcome::final_response(
                            format!("final-{ordinal}"),
                            UsageStats::zero(),
                            None,
                            None,
                            Duration::ZERO,
                        ),
                    },
                );
            })
        })
        .collect::<Vec<_>>();
    for thread in threads {
        thread.join().unwrap();
    }

    let sessions = state.sessions.lock().unwrap();
    for ordinal in 0..SESSIONS {
        let session_id = format!("barrier_session_{ordinal}");
        let session = &sessions[&session_id];
        assert_eq!(session.state, "ready");
        assert!(session
            .messages
            .iter()
            .any(|message| message.text == format!("final-{ordinal}")));
        assert!(session.messages.iter().all(|message| {
            (0..SESSIONS).all(|other| other == ordinal || message.text != format!("final-{other}"))
        }));
        let turn = session.turns.last().unwrap();
        assert!(turn.events.iter().all(|event| {
            event.payload["session_id"]
                .as_str()
                .map(|id| id == session_id)
                .unwrap_or(true)
        }));
    }
    drop(sessions);

    assert!(
        state.semantic_delivery.baseline() > 0,
        "all sessions share one in-memory semantic delivery order"
    );
}

#[test]
fn one_session_aggregates_primary_and_subworker_state_without_cross_finishing() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();
    let sub_context_id = "context_session_a_sub".to_string();
    let sub_worker_id = "worker_session_a_sub".to_string();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.contexts.push(WebContext {
            context_id: sub_context_id.clone(),
            current_dir: "/work/subtask".to_string(),
            worker_ids: vec![sub_worker_id.clone()],
        });
        session.workers.push(WebWorker {
            worker_id: sub_worker_id.clone(),
            context_id: sub_context_id.clone(),
            display_name: "Subtask".to_string(),
            ordinal: 99,
            state: "ready".to_string(),
            parent_worker_id: Some(primary_worker_id.clone()),
        });
    }

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &sub_context_id,
        &sub_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &sub_context_id,
        &sub_worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: agent_core::TurnOutcome::final_response(
                "subtask done",
                agent_core::UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.state, "working");
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == sub_worker_id)
            .unwrap()
            .state,
        "ready"
    );
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == primary_worker_id)
            .unwrap()
            .state,
        "working"
    );
    let turn = session.turns.last().unwrap();
    assert_eq!(turn.state, "working");
    assert!(turn.events.iter().any(|event| {
        event.source == "worker_activity"
            && event.payload["context_id"] == sub_context_id
            && event.payload["worker_id"] == sub_worker_id
    }));
}

#[test]
fn primary_turn_finish_clears_stale_working_workers_and_session_spinner() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();
    let sub_context_id = "context_session_a_stale_sub".to_string();
    let sub_worker_id = "worker_session_a_stale_sub".to_string();

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.contexts.push(WebContext {
            context_id: sub_context_id.clone(),
            current_dir: "/work/stale-subtask".to_string(),
            worker_ids: vec![sub_worker_id.clone()],
        });
        session.workers.push(WebWorker {
            worker_id: sub_worker_id.clone(),
            context_id: sub_context_id,
            display_name: "Stale subtask".to_string(),
            ordinal: 99,
            state: "working".to_string(),
            parent_worker_id: Some(primary_worker_id.clone()),
        });
    }

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: agent_core::TurnOutcome::final_response(
                "primary done",
                agent_core::UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "ready");
    assert!(session
        .workers
        .iter()
        .all(|worker| worker.state != "working"));
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == sub_worker_id)
            .unwrap()
            .state,
        "ready"
    );
    assert_eq!(session.turns.last().unwrap().state, "finished");
}

#[test]
fn failed_unconsumed_handoff_preserves_final_answer_and_pending_supplement() {
    let state = routing_test_state();
    let session_id = "session_a";
    let first = start_web_turn(&state, session_id, "Q1").unwrap();
    let (context_id, worker_id) = primary_worker_scope(&state, session_id).unwrap();

    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Finished,
            json!({
                "status": "ALL_FINISHED",
                "final_answer": "final_answer1",
                "continue_work": false,
                "global": {
                    "working_worker_count": 0,
                    "session_working_worker_count": 0
                }
            }),
        )
        .with_worker_scope(context_id.clone(), worker_id.clone())]),
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::UnconsumedSupplements {
            supplements: vec![timem_session::UnconsumedSupplement {
                manual_context_compress: false,
                system_input: false,
                text: "Q2".to_string(),
                additional_context: None,
                command_id: None,
            }],
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: TurnOutcome::final_response(
                "final_answer1",
                UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.turns.len(), 1);
    assert_eq!(session.turns[0].turn_id, first.turn_id);
    assert_eq!(
        session.turns[0].final_answer.as_deref(),
        Some("final_answer1")
    );
    assert_eq!(session.turns[0].state, "finished");
    assert_eq!(
        session
            .pending_unconsumed_supplements
            .iter()
            .map(|supplement| supplement.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Q2"],
        "failed in-process handoff must remain retryable in memory"
    );
    assert!(session.active_turn_id.is_none());
    assert!(session.pending_turn_id.is_none());
    assert_eq!(
        session
            .messages
            .iter()
            .filter(|message| message.role == "assistant")
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        vec!["final_answer1"],
        "starting Q2 must not replace Q1's assistant message"
    );
}

#[test]
fn task_finished_handoff_failure_keeps_unconsumed_supplement_in_memory() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "Q1").unwrap();
    let (context_id, worker_id) = primary_worker_scope(&state, session_id).unwrap();

    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Finished,
            json!({
                "status": "ALL_FINISHED",
                "final_answer": "final_answer1",
                "continue_work": false,
                "global": {
                    "working_worker_count": 0,
                    "session_working_worker_count": 0
                }
            }),
        )
        .with_worker_scope(context_id.clone(), worker_id.clone())]),
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::UnconsumedSupplements {
            supplements: vec![timem_session::UnconsumedSupplement {
                manual_context_compress: false,
                system_input: false,
                text: "late follow-up".to_string(),
                additional_context: None,
                command_id: None,
            }],
        },
    );

    let mut outcome = TurnOutcome::final_response(
        "final_answer1",
        UsageStats::zero(),
        None,
        None,
        Duration::from_millis(1),
    );
    outcome.stop_reason = Some(agent_core::TurnStopReason::TurnFinished);
    handle_scoped_worker_event(
        &state,
        session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.turns.len(), 1);
    assert_eq!(
        session
            .pending_unconsumed_supplements
            .iter()
            .map(|supplement| supplement.text.as_str())
            .collect::<Vec<_>>(),
        vec!["late follow-up"]
    );
}

#[test]
fn normal_completion_hands_unconsumed_supplement_off_before_ordinary_queue() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "unconsumed-priority");
    let first = start_web_turn(&state, &session_id, "Q1").unwrap();
    let (context_id, worker_id) = primary_worker_scope(&state, &session_id).unwrap();
    let role = WorkerRole {
        id: "priority-role".to_string(),
        name: "Priority reviewer".to_string(),
        description: "Preserve this role across terminal handoff.".to_string(),
    };
    let attachment = WebAttachment {
        id: "priority-attachment".to_string(),
        name: "evidence.txt".to_string(),
        path: "/tmp/priority-evidence.txt".to_string(),
        bytes: 8,
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session
            .turns
            .iter_mut()
            .find(|turn| turn.turn_id == first.turn_id)
            .unwrap()
            .user_entries
            .push(WebTurnUserEntry {
                kind: "supplement".to_string(),
                text: "S priority".to_string(),
                attachments: vec![attachment.clone()],
                created_at_ms: now_ms(),
                timeline_seq: Some(1),
                command_id: Some("supplement-command".to_string()),
                delivery_state: Some(ChatCommandDeliveryState::CoreAccepted),
                worker_roles: vec![role.clone()],
            });
        session
            .message_queue
            .enqueue(
                "ordinary-q",
                WebNextTurnPayload {
                    send_after_cancel: false,
                    turn_id: "ordinary-q-turn".to_string(),
                    created_at_ms: now_ms(),
                    text: "Q ordinary".to_string(),
                    attachments: Vec::new(),
                    worker_roles: Vec::new(),
                    dispatch_deadline_ms: None,
                },
            )
            .unwrap();
    }

    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::UnconsumedSupplements {
            supplements: vec![timem_session::UnconsumedSupplement {
                manual_context_compress: false,
                system_input: false,
                text: "S priority".to_string(),
                additional_context: Some("RETURNED_CONTEXT_MARKER".to_string()),
                command_id: Some("supplement-command".to_string()),
            }],
        },
    );
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.clone(),
                    turn_id: first.turn_id.clone(),
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Completed,
            },
        )),
    );
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: TurnOutcome::final_response(
                "done",
                UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = sessions.get(&session_id).unwrap();
        assert_eq!(session.turns.len(), 2);
        let priority = session.turns.last().unwrap();
        assert_eq!(priority.user_entries.len(), 1);
        assert_eq!(priority.user_entries[0].text, "S priority");
        assert_eq!(
            priority.user_entries[0].command_id.as_deref(),
            Some("supplement-command")
        );
        assert_eq!(priority.user_entries[0].attachments, vec![attachment]);
        assert_eq!(priority.user_entries[0].worker_roles, vec![role]);
        assert_eq!(
            session.pending_turn_id.as_deref(),
            Some(priority.turn_id.as_str())
        );
        assert_eq!(session.message_queue.len(), 1);
        assert_eq!(
            session.message_queue.projection().items[0].command_id,
            "ordinary-q"
        );
        assert!(session
            .message_queue
            .projection()
            .dispatching_command_id
            .is_none());
        assert!(session.pending_unconsumed_supplements.is_empty());
    }

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn stopped_primary_turn_preserves_unconsumed_supplements_without_resubmitting() {
    let state = routing_test_state();
    let session_id = "session_a";
    let supplements = vec![
        timem_session::UnconsumedSupplement {
            manual_context_compress: false,
            system_input: false,
            text: "follow-up one".to_string(),
            additional_context: None,
            command_id: None,
        },
        timem_session::UnconsumedSupplement {
            manual_context_compress: false,
            system_input: false,
            text: "follow-up two".to_string(),
            additional_context: None,
            command_id: None,
        },
    ];

    let turns_before = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.pending_unconsumed_supplements = supplements.clone();
        session
            .message_queue
            .enqueue(
                "ordinary-after-cancel",
                WebNextTurnPayload {
                    send_after_cancel: false,
                    turn_id: "ordinary-after-cancel-turn".to_string(),
                    created_at_ms: now_ms(),
                    text: "ordinary queued question".to_string(),
                    attachments: Vec::new(),
                    worker_roles: Vec::new(),
                    dispatch_deadline_ms: None,
                },
            )
            .unwrap();
        session.turns.len()
    };

    let mut outcome =
        TurnOutcome::final_response("cancelled", UsageStats::zero(), None, None, Duration::ZERO);
    outcome.stop_reason = Some(agent_core::TurnStopReason::CancelledByUser);

    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: "cancelled-turn".to_string(),
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Cancelled,
            },
        )),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.pending_unconsumed_supplements, supplements);
    assert_eq!(session.turns.len(), turns_before);
    assert_eq!(session.message_queue.len(), 1);
    assert_eq!(
        session.message_queue.projection().items[0].command_id,
        "ordinary-after-cancel"
    );
    assert!(session
        .message_queue
        .projection()
        .dispatching_command_id
        .is_none());
}

#[test]
fn stopped_primary_turn_removes_its_stale_reported_working_count() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Running,
            json!({
                "status": "working",
                "continue_work": true,
                "global": {
                    "working_worker_count": 1,
                    "session_working_worker_count": 1
                }
            }),
        )
        .with_worker_scope(primary_context_id.clone(), primary_worker_id.clone())]),
    );

    let mut outcome = agent_core::TurnOutcome::final_response(
        "",
        agent_core::UsageStats::zero(),
        None,
        None,
        Duration::from_millis(1),
    );
    outcome.stop_reason = Some(agent_core::TurnStopReason::CancelledByUser);
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "ready");
    assert_eq!(session.reported_session_working_worker_count, None);
    assert!(session
        .workers
        .iter()
        .all(|worker| worker.state != "working"));
    assert_eq!(session.turns.last().unwrap().state, "finished");
}

#[test]
fn stopped_primary_turn_preserves_a_reported_active_subworker() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();
    let sub_worker_id = "worker_session_a_active_after_cancel".to_string();

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.workers.push(WebWorker {
            worker_id: sub_worker_id.clone(),
            context_id: "context_session_a_active_after_cancel".to_string(),
            display_name: "Active subtask".to_string(),
            ordinal: 99,
            state: "working".to_string(),
            parent_worker_id: Some(primary_worker_id.clone()),
        });
    }

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Running,
            json!({
                "status": "working",
                "continue_work": true,
                "global": {
                    "working_worker_count": 2,
                    "session_working_worker_count": 2
                }
            }),
        )
        .with_worker_scope(primary_context_id.clone(), primary_worker_id.clone())]),
    );

    let mut outcome = agent_core::TurnOutcome::final_response(
        "",
        agent_core::UsageStats::zero(),
        None,
        None,
        Duration::from_millis(1),
    );
    outcome.stop_reason = Some(agent_core::TurnStopReason::CancelledByUser);
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "working");
    assert_eq!(session.reported_session_working_worker_count, None);
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == primary_worker_id)
            .unwrap()
            .state,
        "ready"
    );
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == sub_worker_id)
            .unwrap()
            .state,
        "working"
    );
}

#[test]
fn primary_turn_finish_preserves_explicitly_reported_active_subworker() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();
    let sub_context_id = "context_session_a_active_sub".to_string();
    let sub_worker_id = "worker_session_a_active_sub".to_string();

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.contexts.push(WebContext {
            context_id: sub_context_id.clone(),
            current_dir: "/work/active-subtask".to_string(),
            worker_ids: vec![sub_worker_id.clone()],
        });
        session.workers.push(WebWorker {
            worker_id: sub_worker_id.clone(),
            context_id: sub_context_id,
            display_name: "Active subtask".to_string(),
            ordinal: 99,
            state: "working".to_string(),
            parent_worker_id: Some(primary_worker_id.clone()),
        });
    }

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Finished,
            json!({
                "status": "ALL_FINISHED",
                "final_answer": "primary done",
                "continue_work": false,
                "global": {
                    "working_worker_count": 1,
                    "session_working_worker_count": 1
                }
            }),
        )
        .with_worker_scope(primary_context_id.clone(), primary_worker_id.clone())]),
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: agent_core::TurnOutcome::final_response(
                "primary done",
                agent_core::UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "working");
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == primary_worker_id)
            .unwrap()
            .state,
        "ready"
    );
    assert_eq!(
        session
            .workers
            .iter()
            .find(|worker| worker.worker_id == sub_worker_id)
            .unwrap()
            .state,
        "working"
    );
}

#[test]
fn primary_turn_finish_ignores_other_sessions_global_worker_count() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "primary task").unwrap();
    let (primary_context_id, primary_worker_id) = primary_worker_scope(&state, session_id).unwrap();

    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: String::new(),
            interaction_profile: None,
            interaction_request: None,
            api_payload: None,
        },
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_MODEL_RESPONSE, json!({})),
            CoreSessionState::Finished,
            json!({
                "status": "ALL_FINISHED",
                "final_answer": "primary done",
                "continue_work": false,
                "global": {
                    "working_worker_count": 1,
                    "session_working_worker_count": 0
                }
            }),
        )
        .with_worker_scope(primary_context_id.clone(), primary_worker_id.clone())]),
    );
    handle_scoped_worker_event(
        &state,
        session_id,
        &primary_context_id,
        &primary_worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: agent_core::TurnOutcome::final_response(
                "primary done",
                agent_core::UsageStats::zero(),
                None,
                None,
                Duration::from_millis(1),
            ),
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "ready");
    assert!(session
        .workers
        .iter()
        .all(|worker| worker.state != "working"));
}

#[test]
fn child_context_worker_uses_its_owning_sessions_runtime_profile_and_env() {
    let state = routing_test_state();
    let session_id = "session_a";
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.runtime.settings.config.model = "session-owned-model".to_string();
        session
            .runtime
            .env
            .insert("SESSION_MARKER".to_string(), "owned".to_string());
        session.contexts.clear();
        session.workers.clear();
        session.active_context_id.clear();
        session.primary_worker_id.clear();
    }

    let primary_dir = std::env::temp_dir().join(unique_web_id("web_primary_context"));
    std::fs::create_dir_all(&primary_dir).unwrap();
    let (primary_context_id, parent_worker_id) = create_context_with_worker(
        &state,
        session_id,
        primary_dir,
        Some("Primary worker".to_string()),
        None,
        true,
    )
    .unwrap();

    let subtask_dir = std::env::temp_dir().join(unique_web_id("web_subtask_context"));
    std::fs::create_dir_all(&subtask_dir).unwrap();
    let (context_id, worker_id) = create_context_with_worker(
        &state,
        session_id,
        subtask_dir,
        Some("Subtask worker".to_string()),
        Some(parent_worker_id.clone()),
        false,
    )
    .unwrap();
    relay_topic_reply_to_requesting_worker(
        &state,
        session_id,
        Some(&worker_id),
        TopicReply::new(
            session_id,
            "core.test.child.request",
            HostDecision::Accept,
            json!({ "source": "primary_chat" }),
        ),
    )
    .unwrap();
    assert_eq!(
        relay_topic_reply_to_requesting_worker(
            &state,
            "session_b",
            Some(&worker_id),
            TopicReply::new(
                "session_b",
                "core.test.child.request",
                HostDecision::Accept,
                json!({}),
            ),
        )
        .err()
        .as_deref(),
        Some("session_worker_scope_mismatch")
    );
    let event = wait_for_web_worker_event(&state, &worker_id, "child lifecycle");
    let CoreSessionWorkerEvent::Topics(topics) = event else {
        panic!("expected child lifecycle topic");
    };
    let lifecycle = topics[0].as_lifecycle().unwrap();
    assert_eq!(lifecycle.profile.model, "session-owned-model");
    assert_eq!(
        lifecycle
            .workspace
            .unwrap()
            .env
            .get("SESSION_MARKER")
            .map(String::as_str),
        Some("owned")
    );
    let sessions = state.sessions.lock().unwrap();
    let session = sessions.get(session_id).unwrap();
    assert_eq!(session.contexts.len(), 2);
    assert_eq!(session.workers.len(), 2);
    assert_eq!(session.active_context_id, primary_context_id);
    let worker = session
        .workers
        .iter()
        .find(|worker| worker.worker_id == worker_id)
        .unwrap();
    assert_eq!(worker.context_id, context_id);
    assert_eq!(
        worker.parent_worker_id.as_deref(),
        Some(parent_worker_id.as_str())
    );
    drop(sessions);
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[cfg(unix)]
#[test]
fn web_runtime_shutdown_stops_all_session_workers() {
    let state = routing_test_state();
    let session_id = "session_a";
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.contexts.clear();
        session.workers.clear();
        session.active_context_id.clear();
        session.primary_worker_id.clear();
    }

    let primary_dir = std::env::temp_dir().join(unique_web_id("web_shutdown_primary"));
    let child_dir = std::env::temp_dir().join(unique_web_id("web_shutdown_child"));
    std::fs::create_dir_all(&primary_dir).unwrap();
    std::fs::create_dir_all(&child_dir).unwrap();
    let (_primary_context_id, primary_worker_id) = create_context_with_worker(
        &state,
        session_id,
        primary_dir,
        Some("Primary worker".to_string()),
        None,
        true,
    )
    .unwrap();
    let (_child_context_id, _child_worker_id) = create_context_with_worker(
        &state,
        session_id,
        child_dir,
        Some("Child worker".to_string()),
        Some(primary_worker_id),
        false,
    )
    .unwrap();

    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    let tool_dir = memory_dir.join("shutdown-tool");
    std::fs::create_dir_all(&tool_dir).unwrap();
    let script = tool_dir.join("sleep.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\npython3 -c 'import time; time.sleep(30)'\n",
    )
    .unwrap();
    let tool_jobs = FileToolJobStore::new(&memory_dir);
    let started = tool_jobs.spawn("shutdown_sleep", &script, &serde_json::json!({"args": {}}));
    let job_id = started
        .lines()
        .find_map(|line| line.strip_prefix("job_id: "))
        .unwrap();
    assert_eq!(state.manager.lock().unwrap().worker_count(), 2);
    shutdown_web_runtime(&state).unwrap();
    assert_eq!(state.manager.lock().unwrap().worker_count(), 0);
    assert!(tool_jobs.status(job_id, 0).contains("state: cancelled"));
}

#[test]
fn web_runtime_cleanup_guard_runs_cleanup_once_on_scope_exit() {
    let state = routing_test_state();
    {
        let _guard = WebRuntimeCleanupGuard::new(&state);
    }

    assert_eq!(state.manager.lock().unwrap().worker_count(), 0);
}

struct CancellableMemSwitchModel {
    entered: Arc<AtomicUsize>,
}

impl ModelClient for CancellableMemSwitchModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let started = Instant::now();
        while !should_cancel() {
            if started.elapsed() > Duration::from_secs(5) {
                return Err("mem_switch_test_timeout".to_string());
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err("cancelled_for_mem_switch".to_string())
    }
}

fn register_cancellable_mem_switch_worker(
    state: &AppState,
    entered: Arc<AtomicUsize>,
    worker_dir: &Path,
) -> String {
    let session_id = unique_web_id("mem_switch_session");
    let context_id = test_context_id(&session_id);
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        worker_dir,
    );
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            state.template.settings.lock().unwrap().config.clone(),
            CoreSessionWorkerWorkspace::new(
                worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("MEM switch worker".to_string()),
            None,
            CancellableMemSwitchModel { entered },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, 0, "MEM switch worker".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id.clone();
    session.active_context_id = context_id;
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    persist_web_session(state, &session_id).unwrap();
    session_id
}

struct BlockingShutdownModel {
    entered: Arc<AtomicUsize>,
}

impl ModelClient for BlockingShutdownModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        thread::sleep(Duration::from_secs(2));
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response("<final_answer>late</final_answer>"),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[test]
fn web_runtime_shutdown_detaches_active_workers_so_ctrl_c_can_exit() {
    let state = routing_test_state();
    let dir = std::env::temp_dir().join(unique_web_id("web_shutdown_active_worker"));
    std::fs::create_dir_all(&dir).unwrap();
    let entered = Arc::new(AtomicUsize::new(0));
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            state.template.settings.lock().unwrap().config.clone(),
            CoreSessionWorkerWorkspace::new(&dir, dir.join("audit.json"), "test-web", "local"),
            "session_a",
            "context_active_shutdown",
            Some("Active".to_string()),
            None,
            BlockingShutdownModel {
                entered: Arc::clone(&entered),
            },
        )
        .unwrap();
    state
        .manager
        .lock()
        .unwrap()
        .handle(&worker_id)
        .unwrap()
        .run_turn("block", None)
        .unwrap();
    let started = Instant::now();
    while entered.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }

    let shutdown_started = Instant::now();
    shutdown_web_runtime(&state).unwrap();
    assert!(
        // Relaxed for CI scheduler jitter: the contract is "does not block on
        // the active model call" (the mock sleeps 10s), not a hard 250ms bound.
        shutdown_started.elapsed() < Duration::from_secs(2),
        "web Ctrl+C shutdown should not wait for an active model call to finish"
    );
    assert_eq!(state.manager.lock().unwrap().worker_count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

struct CancelThenFinishModel {
    calls: Arc<AtomicUsize>,
    entered: Arc<AtomicUsize>,
    final_text: &'static str,
}

impl ModelClient for CancelThenFinishModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            while !should_cancel() {
                thread::sleep(Duration::from_millis(5));
            }
            return Err("cancelled_by_user".to_string());
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response(&format!(
                "<final_answer>{}</final_answer>",
                self.final_text
            )),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn stop_then_submit_remains_queued_after_cancelled_turn() {
    let state = routing_test_state();
    let session_id = "session_a";
    let active = start_web_turn(&state, session_id, "first").unwrap();
    let event = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("next-command"),
        ClientCommand::TurnSubmit {
            session_id: session_id.to_string(),
            text: "second".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("queue projection");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: active.turn_id,
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Cancelled,
            },
        )),
    );
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[session_id].message_queue.len(), 1);
    assert!(sessions[session_id]
        .message_queue
        .projection()
        .dispatching_command_id
        .is_none());
}

#[test]
fn cancelled_turn_does_not_continue_multiple_session_owned_tasks() {
    let state = routing_test_state();
    let session_id = "session_a";
    let active = start_web_turn(&state, session_id, "Q1").unwrap();
    for (command_id, text) in [("fifo-q2", "Q2"), ("fifo-q3", "Q3"), ("fifo-q4", "Q4")] {
        handle_command_with_id(
            &state,
            TEST_PORT,
            Some(command_id),
            ClientCommand::TurnSubmit {
                session_id: session_id.to_string(),
                text: text.to_string(),
                attachment_ids: None,
                input_kind: None,
                source_turn_id: None,
                role_id: None,
                role_ids: Vec::new(),
            },
        )
        .unwrap();
    }
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: active.turn_id,
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Cancelled,
            },
        )),
    );
    let sessions = state.sessions.lock().unwrap();
    let queue = sessions[session_id].message_queue.projection();
    assert_eq!(queue.items.len(), 3);
    assert!(queue.dispatching_command_id.is_none());
    assert!(matches!(
        queue.continuation,
        timem_session::message_queue::MessageQueueContinuation::Blocked {
            reason: MessageQueueBlockReason::UserCancelled
        }
    ));
}

#[test]
fn cancel_stops_all_session_workers_and_next_turn_runs_only_primary() {
    let state = routing_test_state();
    let session_id = "session_a";
    let primary_calls = Arc::new(AtomicUsize::new(0));
    let primary_entered = Arc::new(AtomicUsize::new(0));
    let child_calls = Arc::new(AtomicUsize::new(0));
    let child_entered = Arc::new(AtomicUsize::new(0));
    let mut worker_specs = Vec::new();

    for (index, (calls, entered, final_text)) in [
        (
            Arc::clone(&primary_calls),
            Arc::clone(&primary_entered),
            "PRIMARY_CONTINUED",
        ),
        (
            Arc::clone(&child_calls),
            Arc::clone(&child_entered),
            "CHILD_SHOULD_NOT_CONTINUE",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let context_id = format!("cancel_context_{index}");
        let worker_dir = std::env::temp_dir().join(unique_web_id("cancel_worker"));
        std::fs::create_dir_all(&worker_dir).unwrap();
        let core = AgentCore::new(
            STATIC_PROMPT,
            CoreProfile {
                model: "test-model".to_string(),
            },
            &worker_dir,
        );
        let parent_worker_id = worker_specs
            .first()
            .map(|(_, worker_id, _): &(String, String, String)| worker_id.clone());
        let worker_id = state
            .manager
            .lock()
            .unwrap()
            .spawn_worker_in_session_with_model_client(
                core,
                state.template.settings.lock().unwrap().config.clone(),
                CoreSessionWorkerWorkspace::new(
                    &worker_dir,
                    worker_dir.join("audit.json"),
                    "test-web",
                    "local",
                ),
                session_id,
                context_id.clone(),
                Some(if index == 0 { "Primary" } else { "Child" }.to_string()),
                parent_worker_id,
                CancelThenFinishModel {
                    calls,
                    entered,
                    final_text,
                },
            )
            .unwrap();
        worker_specs.push((context_id, worker_id, worker_dir.display().to_string()));
    }
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.contexts = worker_specs
            .iter()
            .map(|(context_id, worker_id, current_dir)| WebContext {
                context_id: context_id.clone(),
                current_dir: current_dir.clone(),
                worker_ids: vec![worker_id.clone()],
            })
            .collect();
        session.workers = worker_specs
            .iter()
            .enumerate()
            .map(|(index, (context_id, worker_id, _))| WebWorker {
                worker_id: worker_id.clone(),
                context_id: context_id.clone(),
                display_name: if index == 0 { "Primary" } else { "Child" }.to_string(),
                ordinal: index as u32,
                state: "ready".to_string(),
                parent_worker_id: (index == 1).then(|| worker_specs[0].1.clone()),
            })
            .collect();
        session.active_context_id = worker_specs[0].0.clone();
        session.primary_worker_id = worker_specs[0].1.clone();
        session.current_dir = worker_specs[0].2.clone();
    }
    for (_, worker_id, _) in &worker_specs {
        state
            .manager
            .lock()
            .unwrap()
            .handle(worker_id)
            .unwrap()
            .run_turn("start", None)
            .unwrap();
    }
    let started = Instant::now();
    while primary_entered.load(Ordering::SeqCst) == 0 || child_entered.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.to_string(),
            target_command_id: None,
        },
    )
    .unwrap();
    let cancelled = Instant::now();
    while state.manager.lock().unwrap().working_worker_count() != 0 {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(&state) {
            handle_scoped_worker_event(&state, &event_session_id, &context_id, &worker_id, event);
        }
        assert!(cancelled.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(primary_calls.load(Ordering::SeqCst), 1);
    assert_eq!(child_calls.load(Ordering::SeqCst), 1);

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.to_string(),
            text: "continue".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    let continued = Instant::now();
    while primary_calls.load(Ordering::SeqCst) < 2 {
        assert!(continued.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(30));
    assert_eq!(primary_calls.load(Ordering::SeqCst), 2);
    assert_eq!(child_calls.load(Ordering::SeqCst), 1);

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn five_agent_topic_burst_stays_isolated_and_bounded() {
    const AGENTS: usize = 5;
    const RESPONSES_PER_AGENT: usize = 240;
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.clear();
        for ordinal in 0..AGENTS {
            let session_id = format!("stress_{ordinal}");
            sessions.insert(
                session_id.clone(),
                test_web_session(&session_id, ordinal as u32, format!("Stress {ordinal}")),
            );
        }
    }
    let workers = (0..AGENTS)
        .map(|ordinal| {
            let state = state.clone();
            thread::spawn(move || {
                let session_id = format!("stress_{ordinal}");
                for index in 0..RESPONSES_PER_AGENT {
                    handle_worker_event(
                        &state,
                        &session_id,
                        CoreSessionWorkerEvent::Topics(vec![final_response_topic(
                            &session_id,
                            format!("{session_id}:response:{index}"),
                        )]),
                    );
                }
            })
        })
        .collect::<Vec<_>>();
    for worker in workers {
        worker.join().unwrap();
    }

    let sessions = state.sessions.lock().unwrap();
    for ordinal in 0..AGENTS {
        let session_id = format!("stress_{ordinal}");
        let messages = &sessions[&session_id].messages;
        assert_eq!(messages.len(), RESPONSES_PER_AGENT);
        assert!(messages
            .iter()
            .all(|message| message.text.starts_with(&format!("{session_id}:"))));
    }
}

#[test]
fn concurrent_cancel_supplement_and_final_are_isolated_by_session() {
    let state = routing_test_state();
    let cancel_session = register_real_worker(&state, "CONCURRENT_CANCEL");
    let supplement_session = register_real_worker(&state, "CONCURRENT_SUPPLEMENT");
    let final_session = register_real_worker(&state, "CONCURRENT_FINAL");
    let cancel_turn = start_web_turn(&state, &cancel_session, "cancel only this session").unwrap();
    let supplement_turn =
        start_web_turn(&state, &supplement_session, "supplement only this session").unwrap();
    let final_turn = start_web_turn(&state, &final_session, "finish only this session").unwrap();
    let (final_context_id, final_worker_id) = primary_worker_scope(&state, &final_session).unwrap();

    let barrier = Arc::new(std::sync::Barrier::new(3));
    let cancel_thread = {
        let state = state.clone();
        let barrier = Arc::clone(&barrier);
        let session_id = cancel_session.clone();
        thread::spawn(move || {
            barrier.wait();
            handle_command(
                &state,
                TEST_PORT,
                ClientCommand::TurnCancel {
                    session_id,
                    target_command_id: None,
                },
            )
            .unwrap();
        })
    };
    let supplement_thread = {
        let state = state.clone();
        let barrier = Arc::clone(&barrier);
        let session_id = supplement_session.clone();
        thread::spawn(move || {
            barrier.wait();
            append_turn_supplement_with_pending_attachments(
                &state,
                &session_id,
                "only session B sees this".to_string(),
                None,
            )
            .unwrap();
        })
    };
    let final_thread = {
        let state = state.clone();
        let barrier = Arc::clone(&barrier);
        let session_id = final_session.clone();
        let context_id = final_context_id.clone();
        let worker_id = final_worker_id.clone();
        thread::spawn(move || {
            barrier.wait();
            handle_scoped_worker_event(
                &state,
                &session_id,
                &context_id,
                &worker_id,
                CoreSessionWorkerEvent::Topics(vec![final_response_topic(
                    &session_id,
                    "only session C sees this".to_string(),
                )
                .with_worker_scope(context_id.clone(), worker_id.clone())]),
            );
            handle_scoped_worker_event(
                &state,
                &session_id,
                &context_id,
                &worker_id,
                CoreSessionWorkerEvent::TurnFinished {
                    outcome: TurnOutcome::final_response(
                        "only session C sees this",
                        UsageStats::zero(),
                        None,
                        None,
                        Duration::ZERO,
                    ),
                },
            );
        })
    };
    cancel_thread.join().unwrap();
    supplement_thread.join().unwrap();
    final_thread.join().unwrap();

    let sessions = state.sessions.lock().unwrap();
    let cancelled = &sessions[&cancel_session];
    assert_eq!(
        cancelled.active_turn_id.as_deref(),
        Some(cancel_turn.turn_id.as_str())
    );
    assert!(cancelled
        .messages
        .iter()
        .all(|message| message.text != "only session C sees this"));
    let supplemented = &sessions[&supplement_session];
    assert_eq!(
        supplemented.active_turn_id.as_deref(),
        Some(supplement_turn.turn_id.as_str())
    );
    assert_eq!(
        supplemented
            .turns
            .last()
            .unwrap()
            .user_entries
            .last()
            .unwrap()
            .text,
        "only session B sees this"
    );
    assert!(supplemented
        .messages
        .iter()
        .all(|message| message.text != "only session C sees this"));
    let finished = &sessions[&final_session];
    assert!(finished.active_turn_id.is_none());
    assert_eq!(finished.turns.last().unwrap().turn_id, final_turn.turn_id);
    assert_eq!(
        finished.turns.last().unwrap().final_answer.as_deref(),
        Some("only session C sees this")
    );
    assert!(finished
        .turns
        .last()
        .unwrap()
        .user_entries
        .iter()
        .all(|entry| entry.text != "only session B sees this"));
    drop(sessions);

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn eight_working_sessions_keep_mixed_cancel_supplement_final_and_request_scoped() {
    const SESSION_COUNT: usize = 8;
    let state = routing_test_state();
    let sessions = (0..SESSION_COUNT)
        .map(|ordinal| {
            let session_id = register_real_worker(
                &state,
                Box::leak(format!("MIXED_{ordinal}").into_boxed_str()),
            );
            let turn = start_web_turn(&state, &session_id, &format!("task-{ordinal}")).unwrap();
            let (context_id, worker_id) = primary_worker_scope(&state, &session_id).unwrap();
            (session_id, turn.turn_id, context_id, worker_id)
        })
        .collect::<Vec<_>>();
    let barrier = Arc::new(std::sync::Barrier::new(SESSION_COUNT));
    let workers = sessions
        .iter()
        .cloned()
        .enumerate()
        .map(|(ordinal, (session_id, _, context_id, worker_id))| {
            let state = state.clone();
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                match ordinal % 4 {
                    0 => {
                        handle_command(
                            &state,
                            TEST_PORT,
                            ClientCommand::TurnCancel {
                                session_id,
                                target_command_id: None,
                            },
                        )
                        .unwrap();
                    }
                    1 => {
                        append_turn_supplement_with_pending_attachments(
                            &state,
                            &session_id,
                            format!("supplement-{ordinal}"),
                            None,
                        )
                        .unwrap();
                    }
                    2 => {
                        let answer = format!("final-{ordinal}");
                        handle_scoped_worker_event(
                            &state,
                            &session_id,
                            &context_id,
                            &worker_id,
                            CoreSessionWorkerEvent::Topics(vec![final_response_topic(
                                &session_id,
                                answer.clone(),
                            )
                            .with_worker_scope(context_id.clone(), worker_id.clone())]),
                        );
                        handle_scoped_worker_event(
                            &state,
                            &session_id,
                            &context_id,
                            &worker_id,
                            CoreSessionWorkerEvent::TurnFinished {
                                outcome: TurnOutcome::final_response(
                                    answer,
                                    UsageStats::zero(),
                                    None,
                                    None,
                                    Duration::ZERO,
                                ),
                            },
                        );
                    }
                    _ => {
                        let request = CoreTopicEvent::new(
                            session_id.clone(),
                            CoreTopic::new(CORE_TOPIC_USER_APPROVAL_REQUEST, json!({})),
                            CoreSessionState::Running,
                            json!({
                                "request_id": format!("request-{ordinal}"),
                                "summary": format!("approval-{ordinal}"),
                            }),
                        )
                        .with_worker_scope(context_id.clone(), worker_id.clone());
                        handle_scoped_worker_event(
                            &state,
                            &session_id,
                            &context_id,
                            &worker_id,
                            CoreSessionWorkerEvent::Topics(vec![request]),
                        );
                    }
                }
            })
        })
        .collect::<Vec<_>>();
    for worker in workers {
        worker.join().unwrap();
    }

    let stored = state.sessions.lock().unwrap();
    for (ordinal, (session_id, turn_id, _, _)) in sessions.iter().enumerate() {
        let session = &stored[session_id];
        let turn = session
            .turns
            .iter()
            .find(|turn| turn.turn_id == *turn_id)
            .unwrap();
        match ordinal % 4 {
            0 => assert!(turn.final_answer.is_none()),
            1 => assert_eq!(
                turn.user_entries.last().unwrap().text,
                format!("supplement-{ordinal}")
            ),
            2 => {
                assert_eq!(
                    turn.final_answer.as_deref(),
                    Some(format!("final-{ordinal}").as_str())
                );
                assert!(session.active_turn_id.is_none());
            }
            _ => assert!(turn.events.iter().any(|event| {
                let wire = event.payload.to_string();
                wire.contains(CORE_TOPIC_USER_APPROVAL_REQUEST)
                    && wire.contains(&format!("request-{ordinal}"))
            })),
        }
        for other in 0..SESSION_COUNT {
            if other != ordinal {
                assert!(turn
                    .user_entries
                    .iter()
                    .all(|entry| entry.text != format!("supplement-{other}")));
                assert_ne!(
                    turn.final_answer.as_deref(),
                    Some(format!("final-{other}").as_str())
                );
            }
        }
    }
    drop(stored);
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn deleting_idle_or_host_working_session_does_not_remove_another_sessions_worker() {
    let state = routing_test_state();
    let idle_session = register_real_worker(&state, "DELETE_IDLE");
    let working_session = register_real_worker(&state, "DELETE_WORKING");
    let survivor_session = register_real_worker(&state, "DELETE_SURVIVOR");
    let survivor_worker = state.sessions.lock().unwrap()[&survivor_session]
        .primary_worker_id
        .clone();
    start_web_turn(&state, &working_session, "host has an active turn").unwrap();
    for session_id in [&idle_session, &working_session, &survivor_session] {
        persist_web_session(&state, session_id).unwrap();
    }

    for session_id in [idle_session, working_session] {
        let event = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SessionDelete {
                session_id: session_id.clone(),
            },
        )
        .unwrap();
        assert!(matches!(
            event,
            Some(WireEvent::SessionDeleted { session_id: deleted }) if deleted == session_id
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(&session_id));
        assert!(state
            .manager
            .lock()
            .unwrap()
            .handle(&survivor_worker)
            .is_some());
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionRename {
            session_id: survivor_session.clone(),
            display_name: "survivor still routable".to_string(),
        },
    )
    .unwrap();
    assert_eq!(
        state.sessions.lock().unwrap()[&survivor_session].display_name,
        "survivor still routable"
    );

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn host_chat_history_drops_only_the_oldest_entries_at_its_memory_bound() {
    let state = routing_test_state();
    for index in 0..(MAX_SESSION_MESSAGES + 25) {
        append_message(&state, "session_a", "assistant", format!("message-{index}")).unwrap();
    }
    let sessions = state.sessions.lock().unwrap();
    let messages = &sessions["session_a"].messages;
    assert_eq!(messages.len(), MAX_SESSION_MESSAGES);
    assert_eq!(messages.first().unwrap().text, "message-25");
    assert_eq!(messages.last().unwrap().text, "message-2024");
}

#[test]
fn mismatched_core_topic_is_not_forwarded_or_written_to_another_agent() {
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::Topics(vec![final_response_topic(
            "session_b",
            "must not leak".to_string(),
        )]),
    );
    let sessions = state.sessions.lock().unwrap();
    assert!(sessions["session_a"].messages.is_empty());
    assert!(sessions["session_b"].messages.is_empty());
    drop(sessions);

    let events = drain_wire_events(&mut events);
    assert!(events
        .iter()
        .all(|event| !matches!(event, WireEvent::CoreTopic { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        WireEvent::WorkerActivity { session_id, event, .. }
            if session_id == "session_a" && event["kind"] == "topic_scope_mismatch"
    )));
}

#[test]
fn debug_worker_event_pipeline_persists_native_dumps_metrics_and_repair_history() {
    let mut state = routing_test_state();
    let debug = Arc::new(DebugStore::create().unwrap());
    let debug_root = debug.root().to_path_buf();
    state.debug = Some(debug);

    let session_id = "session_a";
    let turn = start_web_turn(&state, session_id, "repair malformed XML").unwrap();
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 1,
            prompt: "debug prompt".to_string(),
            interaction_profile: Some(agent_core::InteractionProfile {
                api_protocol: "openai_compatible".to_string(),
                model: "qwen-plus".to_string(),
                gateway: "https://gateway.example.test/v1".to_string(),
                requested_mode: agent_core::ToolCallMode::Auto,
                resolved_mode: agent_core::ToolCallMode::Native,
                active_prompt_protocol: "json".to_string(),
                parallel_supported: true,
                parallel_enabled: true,
                source: agent_core::CapabilityProbeSource::Probe,
                reason: "native_and_parallel_probe_succeeded".to_string(),
                probe_latency_ms: Some(10),
                observed_tool_calls: 2,
            }),
            interaction_request: Some(Box::new(agent_core::ModelInteractionRequest {
                images: Vec::new(),
                images_delta_id: None,
                supplement_image_groups: Vec::new(),
                rendered_prompt: "debug prompt".to_string(),
                static_tool_count: 1,
                tools: vec![agent_core::ToolDefinition {
                    name: "self_tool".to_string(),
                    description: "Inspect runtime state".to_string(),
                    input_schema: json!({"type": "object"}),
                }],
                native_exchanges: vec![agent_core::NativeExchange {
                    delta_id: "pd_1".to_string(),
                    assistant_text: "previous".to_string(),
                    calls: vec![agent_core::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_previous".to_string(),
                        name: "self_tool".to_string(),
                        arguments: json!({"type": "cwd"}),
                        raw_arguments: r#"{"type":"cwd"}"#.to_string(),
                    }],
                    results: vec![agent_core::NativeToolResult {
                        call_id: "call_previous".to_string(),
                        name: "self_tool".to_string(),
                        content: "CWD: /work".to_string(),
                        is_error: false,
                    }],
                }],
                resolved_mode: agent_core::ToolCallMode::Native,
                parallel_tool_calls: true,
                send_parallel_tool_calls: true,
                tool_choice: agent_core::NativeToolChoice::Auto,
                critical_reasoning: false,
            })),
            api_payload: Some(Box::new(json!({
                "messages": [
                    {"role": "user", "content": "debug prompt"},
                    {"role": "assistant", "content": "previous", "tool_calls": [{"id": "call_previous", "type": "function", "function": {"name": "self_tool", "arguments": "{\"type\":\"cwd\"}"}}]},
                    {"role": "tool", "tool_call_id": "call_previous", "content": "CWD: /work"}
                ]
            }))),
        },
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelRequestCompleted {
            round: 1,
            latency: Duration::from_millis(425),
            ttft: Some(Duration::from_millis(180)),
        },
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[session_id];
        let event = session
            .turns
            .last()
            .and_then(|turn| turn.events.last())
            .expect("model completion telemetry should be appended to the turn");
        assert_eq!(event.payload["kind"], "model_request_completed");
        assert_eq!(event.payload["round"], 1);
        assert_eq!(event.payload["latency_ms"], 425);
        assert_eq!(event.payload["ttft_ms"], 180);
    }
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelResponseParsed { tool_count: 1 },
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelResponse {
            round: 1,
            usage: UsageStats {
                completion_tokens: 100,
                ..UsageStats::zero()
            },
            content: "I will inspect the workspace.".to_string(),
            reasoning: String::new(),
            reasoning_truncated: false,
            tool_calls: vec![agent_core::NativeToolCall {
                assistant_continuation: None,
                id: "call_current".to_string(),
                name: "self_tool".to_string(),
                arguments: json!({"type": "cwd"}),
                raw_arguments: r#"{"type":"cwd"}"#.to_string(),
            }],
            truncated: true,
            runtime_phase: None,
        },
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(CORE_TOPIC_ACTION, json!({})),
            CoreSessionState::Running,
            json!({
                "event": "finish",
                "cpu_time_available": true,
                "cpu_time_ns": 25_000_000_u64,
            }),
        )]),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::Topics(vec![CoreTopicEvent::new(
            session_id,
            CoreTopic::new(
                CORE_TOPIC_MODEL_REPAIR,
                json!({ "name": CORE_TOPIC_MODEL_REPAIR }),
            ),
            CoreSessionState::WaitingModel,
            json!({
                "issue": "xml_response_root_missing",
                "reason": "required response root missing",
                "attempt": 1,
                "max_attempts": 3,
            }),
        )]),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::Topics(vec![agent_core::runtime_root_repair_help_topic_event(
            session_id,
        )]),
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelRequest {
            emitted_at_ms: 0,
            round: 2,
            prompt: "inline retry prompt".to_string(),
            interaction_profile: Some(agent_core::InteractionProfile {
                api_protocol: "anthropic".to_string(),
                model: "claude-inline".to_string(),
                gateway: "https://inline.example/v1".to_string(),
                requested_mode: agent_core::ToolCallMode::Inline,
                resolved_mode: agent_core::ToolCallMode::Inline,
                active_prompt_protocol: "xml".to_string(),
                parallel_supported: false,
                parallel_enabled: false,
                source: agent_core::CapabilityProbeSource::Explicit,
                reason: "explicit_inline".to_string(),
                probe_latency_ms: None,
                observed_tool_calls: 0,
            }),
            interaction_request: Some(Box::new(agent_core::ModelInteractionRequest::inline(
                "inline retry prompt",
            ))),
            api_payload: Some(Box::new(json!({
                "system": "inline system",
                "messages": [{"role": "user", "content": "inline retry prompt"}]
            }))),
        },
    );
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::ModelError {
            error: "synthetic terminal failure".to_string(),
        },
    );

    let statistics =
        std::fs::read_to_string(debug_root.join(session_id).join("statistics.html")).unwrap();
    assert!(
        statistics.contains("Repair error categories"),
        "{statistics}"
    );
    assert!(
        statistics.contains("missing_or_invalid_response_root"),
        "{statistics}"
    );
    assert!(
        statistics.contains("Runtime root repair help: 1"),
        "{statistics}"
    );
    assert!(statistics.contains("badge-native"), "{statistics}");
    assert!(statistics.contains("Action on-CPU time"), "{statistics}");
    assert!(statistics.contains("LLM API latency"), "{statistics}");
    assert!(
        statistics.contains("<span>TTFT Mean</span><strong>180 ms</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>TTFT Samples</span><strong>1</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>Speed Mean</span><strong>235 t/s</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>Speed Samples</span><strong>1</strong>"),
        "{statistics}"
    );
    assert!(statistics.contains("Finish reason: length"), "{statistics}");
    assert!(
        statistics.contains("<span>Count</span><strong>1</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>Min bytes</span><strong>29</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>Avg bytes</span><strong>29.0</strong>"),
        "{statistics}"
    );
    assert!(
        statistics.contains("<span>Max bytes</span><strong>29</strong>"),
        "{statistics}"
    );
    assert!(statistics.contains("100.0%"), "{statistics}");
    assert!(statistics.contains("claude-inline"), "{statistics}");
    assert!(statistics.contains("badge-inline"), "{statistics}");

    let prompt_dump =
        std::fs::read_to_string(debug_root.join(session_id).join("llm_prompt.html")).unwrap();
    assert!(prompt_dump.contains("inline system"), "{prompt_dump}");
    assert!(prompt_dump.contains("inline retry prompt"), "{prompt_dump}");
    assert!(
        prompt_dump.find("inline system").unwrap()
            < prompt_dump.find("inline retry prompt").unwrap(),
        "{prompt_dump}"
    );
    assert!(!prompt_dump.contains("call_previous"), "{prompt_dump}");
    assert!(!prompt_dump.contains("CWD: /work"), "{prompt_dump}");
    assert!(!prompt_dump.contains("worker_id"), "{prompt_dump}");

    let tool_schema_dump =
        std::fs::read_to_string(debug_root.join(session_id).join("tool_schema.dump")).unwrap();
    assert!(
        tool_schema_dump.contains("scope: latest_request_only"),
        "{tool_schema_dump}"
    );
    assert!(
        tool_schema_dump.contains("tool_call_mode: inline"),
        "{tool_schema_dump}"
    );
    assert!(
        tool_schema_dump.contains("no native API tools field"),
        "{tool_schema_dump}"
    );
    assert!(
        !tool_schema_dump.contains("self_tool"),
        "{tool_schema_dump}"
    );

    let response_dump =
        std::fs::read_to_string(debug_root.join(session_id).join("llm_response.dump")).unwrap();
    assert!(
        response_dump.contains("request_sequence: 1"),
        "{response_dump}"
    );
    assert!(
        response_dump.contains("tool_call_count: 1"),
        "{response_dump}"
    );
    assert!(response_dump.contains("call_current"), "{response_dump}");
    assert!(
        response_dump.contains("I will inspect the workspace."),
        "{response_dump}"
    );

    let records = read_all_history_records(
        &current_session_store(&state)
            .unwrap()
            .history_path_for_session(session_id),
    )
    .unwrap();
    assert!(records.iter().any(|record| matches!(
        record,
        ChatHistoryRecord::Event {
            turn_id,
            kind: ChatHistoryEventKind::Repair,
            extra,
            ..
        } if turn_id == &turn.turn_id
            && extra
                .get("payload")
                .and_then(|payload| payload.get("topic"))
                .and_then(|topic| topic.get("name"))
                .and_then(Value::as_str)
                == Some(CORE_TOPIC_MODEL_REPAIR)
    )));
}

#[test]
fn browser_reconnect_snapshot_preserves_live_core_working_state() {
    let state = routing_test_state();
    let turn = start_web_turn(
        &state,
        "session_a",
        "keep running while the browser reconnects",
    )
    .unwrap();

    let first_snapshot = snapshot_for(&state, TEST_PORT);
    let first = first_snapshot
        .sessions
        .iter()
        .find(|session| session.session_id == "session_a")
        .unwrap();
    assert_eq!(first.state, "working");
    assert_eq!(first.active_turn_id.as_deref(), Some(turn.turn_id.as_str()));
    assert_eq!(
        first
            .turns
            .iter()
            .find(|candidate| candidate.turn_id == turn.turn_id)
            .unwrap()
            .state,
        "working"
    );
    assert!(first.workers.iter().any(|worker| worker.state == "working"));

    // A new WebSocket connection receives another snapshot from the same live
    // Core-owned in-memory state. Snapshot construction must not run persisted
    // restart recovery or manufacture an interrupted state.
    let reconnect_snapshot = snapshot_for(&state, TEST_PORT);
    let reconnected = reconnect_snapshot
        .sessions
        .iter()
        .find(|session| session.session_id == "session_a")
        .unwrap();
    assert_eq!(reconnected.state, "working");
    assert_eq!(
        reconnected.active_turn_id.as_deref(),
        Some(turn.turn_id.as_str())
    );
    assert_eq!(
        reconnected
            .turns
            .iter()
            .find(|candidate| candidate.turn_id == turn.turn_id)
            .unwrap()
            .state,
        "working"
    );
    assert!(reconnected
        .workers
        .iter()
        .any(|worker| worker.state == "working"));
    assert!(reconnect_snapshot
        .sessions
        .iter()
        .all(|session| session.state != "interrupted"));
}

#[test]
fn successful_cwd_action_updates_only_its_session_and_reconnect_snapshot() {
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    let cwd = "/work/session-a/new-location";
    let event = CoreTopicEvent::new(
        "session_a",
        CoreTopic::new(CORE_TOPIC_ACTION, json!({ "event": "finish" })),
        CoreSessionState::Running,
        json!({
            "action": "self_tool",
            "event": "finish",
            "status": "completed",
            "context_state": { "cwd": cwd },
        }),
    );

    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::Topics(vec![event]),
    );

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_a"].current_dir, cwd);
    assert_eq!(sessions["session_b"].current_dir, "/work");
    drop(sessions);
    let snapshot = snapshot_for(&state, 12345);
    assert_eq!(
        snapshot
            .sessions
            .iter()
            .find(|session| session.session_id == "session_a")
            .unwrap()
            .current_dir,
        cwd
    );
    assert!(drain_wire_events(&mut events).iter().any(|wire| matches!(
        wire,
        WireEvent::CoreTopic { event, .. }
            if event["session_id"] == "session_a"
                && event["payload"]["context_state"]["cwd"] == cwd
    )));
}

#[test]
fn turn_completion_stats_are_attached_to_the_matching_final_answer() {
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    let turn = start_web_turn(&state, "session_a", "complete this task").unwrap();
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::Topics(vec![final_response_topic(
            "session_a",
            "final answer".to_string(),
        )]),
    );
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::TurnFinished {
            outcome: TurnOutcome::final_response(
                "final answer",
                UsageStats {
                    llm_calls: 3,
                    prompt_tokens: 12_000,
                    completion_tokens: 450,
                    cached_tokens: 8_000,
                    tool_calls: 2,
                    ..UsageStats::zero()
                },
                None,
                None,
                Duration::from_millis(2_400),
            ),
        },
    );
    let sessions = state.sessions.lock().unwrap();
    let message = sessions["session_a"].messages.last().unwrap();
    assert_eq!(message.text, "final answer");
    assert_eq!(
        message.completion.as_ref().unwrap()["stats"]["prompt_tokens"],
        12_000
    );
    assert_eq!(message.completion.as_ref().unwrap()["elapsed_ms"], 2_400);
    let completed_turn = sessions["session_a"]
        .turns
        .iter()
        .find(|candidate| candidate.turn_id == turn.turn_id)
        .unwrap();
    assert_eq!(completed_turn.state, "finished");
    assert_eq!(completed_turn.final_answer.as_deref(), Some("final answer"));
    assert_eq!(
        completed_turn.completion.as_ref().unwrap()["stats"]["completion_tokens"],
        450
    );
    assert!(sessions["session_b"].messages.is_empty());
    drop(sessions);

    let events = drain_wire_events(&mut events);
    let response_id = events.iter().find_map(|event| match event {
        WireEvent::CoreTopic {
            turn_id,
            turn_event_id,
            event,
            ..
        } => {
            assert_eq!(turn_id.as_deref(), Some(turn.turn_id.as_str()));
            assert!(turn_event_id.as_deref().is_some_and(|id| !id.is_empty()));
            event["payload"]["ui_message_id"].as_str()
        }
        _ => None,
    });
    let completion = events
        .iter()
        .find_map(|event| match event {
            WireEvent::TurnFinished {
                turn_id, outcome, ..
            } if turn_id.as_deref() == Some(turn.turn_id.as_str()) => Some(outcome),
            _ => None,
        })
        .unwrap();
    assert_eq!(completion["message_id"].as_str(), response_id);
    assert_eq!(completion["completion"]["stats"]["cached_tokens"], 8_000);
}

#[test]
fn live_model_usage_is_retained_in_the_active_turn_and_correct_session() {
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    let turn = start_web_turn(&state, "session_a", "measure this task").unwrap();
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::ModelResponse {
            round: 2,
            content: String::new(),
            reasoning: String::new(),
            reasoning_truncated: false,
            tool_calls: Vec::new(),
            truncated: false,
            runtime_phase: None,
            usage: UsageStats {
                prompt_tokens: 8_200,
                completion_tokens: 123,
                cached_tokens: 6_400,
                ..UsageStats::zero()
            },
        },
    );
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::ModelResponse {
            round: 3,
            content: String::new(),
            reasoning: String::new(),
            reasoning_truncated: false,
            tool_calls: Vec::new(),
            truncated: false,
            runtime_phase: Some("toolgen".to_string()),
            usage: UsageStats {
                prompt_tokens: 3_100,
                completion_tokens: 80,
                ..UsageStats::zero()
            },
        },
    );

    let sessions = state.sessions.lock().unwrap();
    let active = sessions["session_a"]
        .turns
        .iter()
        .find(|candidate| candidate.turn_id == turn.turn_id)
        .unwrap();
    assert_eq!(active.events.len(), 2);
    assert_eq!(active.events[0].payload["kind"], "model_response");
    assert_eq!(active.events[0].payload["usage"]["prompt_tokens"], 8_200);
    assert_eq!(active.events[1].payload["runtime_phase"], "toolgen");
    assert!(sessions["session_b"].turns.is_empty());
    drop(sessions);

    assert!(drain_wire_events(&mut events).iter().any(|event| matches!(
        event,
        WireEvent::WorkerActivity { session_id, turn_id, event, .. }
            if session_id == "session_a"
                && turn_id.as_deref() == Some(turn.turn_id.as_str())
                && event["usage"]["completion_tokens"] == 123
    )));
}

#[test]
fn lifecycle_updates_the_session_specific_context_limit() {
    let state = routing_test_state();
    let lifecycle = core_initialized_topic_event(
        "session_a",
        &CoreProfile {
            model: "model".to_string(),
        },
        "xml",
        131_072,
        50,
        6,
        0,
    );
    handle_worker_event(
        &state,
        "session_a",
        CoreSessionWorkerEvent::Topics(vec![lifecycle]),
    );

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions["session_a"].max_llm_input_tokens, 131_072);
    assert_eq!(sessions["session_b"].max_llm_input_tokens, 10_000);
}

#[test]
fn user_supplement_is_retained_in_the_authoritative_web_session_snapshot() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "SUPPLEMENT_DONE");
    let turn = start_web_turn(&state, &session_id, "Inspect the project").unwrap();
    append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "Use the second verification path".to_string(),
        None,
    )
    .unwrap();
    let sessions = state.sessions.lock().unwrap();
    let retained = sessions[&session_id]
        .turns
        .iter()
        .find(|candidate| candidate.turn_id == turn.turn_id)
        .unwrap();
    assert_eq!(retained.user_entries.len(), 2);
    assert_eq!(retained.user_entries[0].kind, "task");
    assert_eq!(retained.user_entries[1].kind, "supplement");
    assert_eq!(
        retained.user_entries[1].text,
        "Use the second verification path"
    );
}

#[test]
fn active_turn_supplement_consumes_pending_attachments_into_the_same_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "SUPPLEMENT_ATTACHMENT");
    let turn = start_web_turn(&state, &session_id, "inspect initial state").unwrap();
    let attachment = WebAttachment {
        id: "upload_supplement".to_string(),
        name: "extra-context.md".to_string(),
        path: "/tmp/timem-web/extra-context.md".to_string(),
        bytes: 128,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&session_id)
        .unwrap()
        .attachments
        .push(attachment.clone());

    let updated = append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "also use this attached context".to_string(),
        None,
    )
    .unwrap();
    assert_eq!(updated.turn_id, turn.turn_id);
    assert_eq!(updated.user_entries.len(), 2);
    assert_eq!(updated.user_entries[1].kind, "supplement");
    assert_eq!(
        updated.user_entries[1].attachments,
        vec![attachment.clone()]
    );
    assert!(state.sessions.lock().unwrap()[&session_id]
        .attachments
        .is_empty());
    assert!(uploaded_files_context(
        &updated.user_entries[1].attachments,
        &agent_core::response_protocol::XML_PROMPT_BOUNDARIES
    )
    .unwrap()
    .contains("extra-context.md (/tmp/timem-web/extra-context.md)"));
}

#[test]
fn failed_active_turn_supplement_does_not_drop_pending_attachments() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "SUPPLEMENT_ATTACHMENT_ROLLBACK");
    let turn = start_web_turn(&state, &session_id, "inspect initial state").unwrap();
    let attachment = WebAttachment {
        id: "upload_race".to_string(),
        name: "race-context.md".to_string(),
        path: "/tmp/timem-web/race-context.md".to_string(),
        bytes: 128,
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.attachments.push(attachment.clone());
        session
            .turns
            .retain(|candidate| candidate.turn_id != turn.turn_id);
    }

    assert_eq!(
        append_turn_supplement_with_pending_attachments(
            &state,
            &session_id,
            "supplement during stale active turn".to_string(),
            None,
        )
        .unwrap_err(),
        "active_turn_not_found"
    );

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[&session_id].attachments, vec![attachment]);
}

#[test]
fn stale_supplement_after_cancel_consumes_pending_attachments_as_a_new_task() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STALE_SUPPLEMENT_ATTACHMENT");
    let cancelled = start_web_turn(&state, &session_id, "cancel this").unwrap();
    let attachment = WebAttachment {
        id: "upload_after_cancel".to_string(),
        name: "new-task.md".to_string(),
        path: "/tmp/timem-web/new-task.md".to_string(),
        bytes: 64,
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.state = "ready".to_string();
        session.attachments.push(attachment.clone());
        session
            .turns
            .iter_mut()
            .find(|turn| turn.turn_id == cancelled.turn_id)
            .unwrap()
            .state = "finished".to_string();
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSupplement {
            session_id: session_id.clone(),
            text: "new task with file".to_string(),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("stale supplement should become a new turn with attachments");

    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("expected turn update")
    };
    assert_ne!(turn.turn_id, cancelled.turn_id);
    assert_eq!(turn.user_entries[0].kind, "task");
    assert_eq!(turn.user_entries[0].attachments, vec![attachment]);
    assert!(state.sessions.lock().unwrap()[&session_id]
        .attachments
        .is_empty());
}

#[test]
fn selected_attachment_ids_stay_bound_to_their_messages() {
    let state = routing_test_state();
    let first = WebAttachment {
        id: "upload_first".to_string(),
        name: "first.png".to_string(),
        path: "/tmp/timem-web/first.png".to_string(),
        bytes: 10,
    };
    let second = WebAttachment {
        id: "upload_second".to_string(),
        name: "second.png".to_string(),
        path: "/tmp/timem-web/second.png".to_string(),
        bytes: 20,
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.attachments = vec![first.clone(), second.clone()];
    }

    let first_ids = vec![first.id.clone()];
    let first_turn = start_web_turn_with_selected_attachments(
        &state,
        "session_a",
        "first queued message",
        Some(&first_ids),
        Some("queued_first"),
    )
    .unwrap();

    assert_eq!(first_turn.user_entries[0].attachments, vec![first.clone()]);
    {
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions["session_a"].attachments, vec![second.clone()]);
        assert!(sessions["session_a"]
            .consumed_attachment_ids
            .contains(&first.id));
        assert!(!sessions["session_a"]
            .consumed_attachment_ids
            .contains(&second.id));
    }

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.active_turn_id = None;
        session.pending_turn_id = None;
        session.state = "ready".to_string();
    }
    let second_ids = vec![second.id.clone()];
    let second_turn = start_web_turn_with_selected_attachments(
        &state,
        "session_a",
        "second queued message",
        Some(&second_ids),
        Some("queued_second"),
    )
    .unwrap();

    assert_eq!(
        second_turn.user_entries[0].attachments,
        vec![second.clone()]
    );
    assert!(state.sessions.lock().unwrap()["session_a"]
        .attachments
        .is_empty());
}

#[test]
fn explicit_empty_attachment_ids_leave_other_queued_files_pending() {
    let state = routing_test_state();
    let attachment = WebAttachment {
        id: "upload_reserved_for_later".to_string(),
        name: "later.png".to_string(),
        path: "/tmp/timem-web/later.png".to_string(),
        bytes: 30,
    };
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session_a")
        .unwrap()
        .attachments
        .push(attachment.clone());

    let turn = start_web_turn_with_selected_attachments(
        &state,
        "session_a",
        "message without files",
        Some(&[]),
        Some("queued_without_files"),
    )
    .unwrap();

    assert!(turn.user_entries[0].attachments.is_empty());
    assert_eq!(
        state.sessions.lock().unwrap()["session_a"].attachments,
        vec![attachment]
    );
}

#[test]
fn immediate_message_after_core_finalization_starts_a_new_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "FINAL_RACE");
    let first = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "finish immediately".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("first task should start");
    let WireEvent::TurnUpdated { turn: first, .. } = first else {
        panic!("expected first turn update")
    };
    let handle = primary_worker_handle(&state, &session_id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while handle.is_accepting_user_supplements() {
        assert!(
            Instant::now() < deadline,
            "worker should close its supplement window"
        );
        thread::sleep(Duration::from_millis(2));
    }
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        if session.active_turn_id.is_none() && session.pending_turn_id.is_none() {
            assert_eq!(
                session.state, "ready",
                "when Core completion is already consumed, UI must be ready"
            );
        } else {
            assert!(
                session.active_turn_id.as_deref() == Some(first.turn_id.as_str())
                    || session.pending_turn_id.as_deref() == Some(first.turn_id.as_str()),
                "an unconsumed Core turn must remain correlated to the first task"
            );
        }
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSupplement {
            session_id: session_id.clone(),
            text: "run this after the final answer".to_string(),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("late immediate message should be resubmitted as a new task");

    let WireEvent::TurnUpdated { turn: second, .. } = event else {
        panic!("expected second turn update")
    };
    assert_ne!(second.turn_id, first.turn_id);
    assert_eq!(second.user_entries[0].kind, "task");
    assert_eq!(
        second.user_entries[0].text,
        "run this after the final answer"
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert!(
            session.active_turn_id.as_deref() == Some(second.turn_id.as_str())
                || session.pending_turn_id.as_deref() == Some(second.turn_id.as_str()),
            "the new task must be correlated before or after Core TurnStarted"
        );
        if session.active_turn_id.is_none() {
            assert_eq!(
                session.state, "ready",
                "a queued task must not manufacture Core working state"
            );
        }
    }
}

#[test]
fn turn_user_entries_are_persisted_with_raw_text_and_semantic_kind() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "HISTORY_KIND_WRITE");
    let turn = start_web_turn(&state, &session_id, "initial task").unwrap();

    append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "mid-turn correction".to_string(),
        None,
    )
    .unwrap();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TopicReply {
            session_id: session_id.clone(),
            worker_id: None,
            topic_name: "core.request.test".to_string(),
            request_id: Some("request_1".to_string()),
            decision: "accept".to_string(),
            payload: json!({ "summary": "approved local command" }),
        },
    )
    .unwrap();

    let records = read_all_history_records(
        &current_session_store(&state)
            .unwrap()
            .history_path_for_session(&session_id),
    )
    .unwrap();
    let user_messages = records
        .into_iter()
        .filter_map(|record| match record {
            ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id,
                kind,
                content,
                ..
            } => Some((turn_id, kind, content)),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        user_messages,
        vec![
            (
                turn.turn_id.clone(),
                Some("task".to_string()),
                "initial task".to_string()
            ),
            (
                turn.turn_id.clone(),
                Some("supplement".to_string()),
                "mid-turn correction".to_string()
            ),
            (
                turn.turn_id,
                Some("approval".to_string()),
                "Accepted: approved local command".to_string()
            ),
        ]
    );
}

#[test]
fn duplicate_cancel_commands_are_idempotent_for_one_active_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CANCEL_SPAM");
    start_web_turn(&state, &session_id, "transfer a large file").unwrap();

    for _ in 0..5 {
        assert!(handle_command(
            &state,
            TEST_PORT,
            ClientCommand::TurnCancel {
                session_id: session_id.clone(),
                target_command_id: None,
            },
        )
        .unwrap()
        .is_none());
    }

    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.state = "ready".to_string();
    }
    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: None,
        },
    )
    .unwrap()
    .is_none());
}

#[test]
fn repeated_turn_submit_during_an_active_turn_is_session_owned_fifo() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "QUEUED_NEXT_TURN");
    let first = start_web_turn(&state, &session_id, "Q1").unwrap();

    for (command_id, text) in [
        ("queued-q2", "Q2"),
        ("queued-q3", "Q3"),
        ("queued-q4", "Q4"),
    ] {
        let event = handle_command_with_id(
            &state,
            TEST_PORT,
            Some(command_id),
            ClientCommand::TurnSubmit {
                session_id: session_id.clone(),
                text: text.to_string(),
                input_kind: None,
                source_turn_id: None,
                attachment_ids: None,
                role_id: None,
                role_ids: Vec::new(),
            },
        )
        .unwrap()
        .expect("queue projection must be returned");
        assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));
    }

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(
        session.turns.len(),
        1,
        "queued messages are not pending Turns"
    );
    assert_eq!(session.turns[0].turn_id, first.turn_id);
    assert_eq!(
        session
            .message_queue
            .projection()
            .items
            .iter()
            .map(|item| (item.command_id.as_str(), item.payload.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("queued-q2", "Q2"),
            ("queued-q3", "Q3"),
            ("queued-q4", "Q4")
        ],
    );
}

#[test]
fn stop_preserves_multiple_host_owned_next_tasks_in_fifo_order() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STOP_PRESERVES_FIFO");
    let active = start_web_turn(&state, &session_id, "Q1").unwrap();

    for (command_id, text) in [("queued-q2", "Q2"), ("queued-q3", "Q3")] {
        handle_command_with_id(
            &state,
            TEST_PORT,
            Some(command_id),
            ClientCommand::TurnSubmit {
                session_id: session_id.clone(),
                text: text.to_string(),
                input_kind: None,
                source_turn_id: None,
                attachment_ids: None,
                role_id: None,
                role_ids: Vec::new(),
            },
        )
        .unwrap();
    }

    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("stop-q1"),
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: None,
        },
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(
        session.cancelling_turn_id.as_deref(),
        Some(active.turn_id.as_str())
    );
    assert_eq!(
        session
            .message_queue
            .projection()
            .items
            .iter()
            .map(|intent| (intent.command_id.as_str(), intent.payload.text.as_str()))
            .collect::<Vec<_>>(),
        vec![("queued-q2", "Q2"), ("queued-q3", "Q3")],
    );
}

#[test]
fn send_after_stop_with_an_empty_queue_becomes_one_distinct_queued_message() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STOP_THEN_SEND_EMPTY_QUEUE");
    let active = start_web_turn(&state, &session_id, "Q1").unwrap();

    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("stop-q1"),
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: None,
        },
    )
    .unwrap();
    let event = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("after-stop-q2"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "Q2 after stop".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("queue projection returned");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.turns.len(), 1);
    assert_eq!(session.turns[0].turn_id, active.turn_id);
    assert_eq!(session.message_queue.len(), 1);
    assert_eq!(
        session.message_queue.projection().items[0].command_id,
        "after-stop-q2"
    );
    assert!(
        session.message_queue.projection().items[0]
            .payload
            .send_after_cancel
    );
    let persisted = serde_json::to_value(&session.message_queue).unwrap();
    let restored: timem_session::message_queue::MessageQueueProjection<WebNextTurnPayload> =
        serde_json::from_value(persisted).unwrap();
    assert!(
        !restored.items[0].payload.send_after_cancel,
        "restart must not redrive explicit Send"
    );
}

#[test]
fn explicit_supplement_during_an_active_turn_stays_in_the_current_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "SUBMIT_RACE");
    let first = start_web_turn(&state, &session_id, "initial upload task").unwrap();

    let turn = append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "stop if this is still running".to_string(),
        None,
    )
    .unwrap();
    assert_eq!(turn.turn_id, first.turn_id);
    assert_eq!(turn.user_entries.len(), 2);
    assert_eq!(turn.user_entries[1].kind, "supplement");
    assert_eq!(turn.user_entries[1].text, "stop if this is still running");
}

#[test]
fn repeated_user_sends_during_an_active_turn_are_ordered_supplements() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "MULTI_SUPPLEMENT_RACE");
    let first = start_web_turn(&state, &session_id, "initial long task").unwrap();

    for text in [
        "first correction while still working",
        "second correction after seeing output",
        "third correction from a rapid send click",
    ] {
        append_turn_supplement_with_pending_attachments(
            &state,
            &session_id,
            text.to_string(),
            None,
        )
        .unwrap();
    }
    append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "explicit supplement command stays in the same turn".to_string(),
        None,
    )
    .unwrap();

    let sessions = state.sessions.lock().unwrap();
    let retained = sessions[&session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == first.turn_id)
        .unwrap();
    assert_eq!(
        retained
            .user_entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("task", "initial long task"),
            ("supplement", "first correction while still working"),
            ("supplement", "second correction after seeing output"),
            ("supplement", "third correction from a rapid send click"),
            (
                "supplement",
                "explicit supplement command stays in the same turn"
            ),
        ]
    );
}

#[test]
fn runtime_restart_preserves_persisted_message_queue_without_dispatch_grant() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("restart_restores_queue"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restart_restores_queue_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();
    let session_id = create_session(
        &state,
        Some("Restore queue".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    start_web_turn_with_command_id(&state, &session_id, "old turn", Some("old-command")).unwrap();
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("queued-command"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "queued survives".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.message_queue.grant_after_normal_completion();
        assert!(session.message_queue.begin_automatic_dispatch().is_some());
    }
    persist_message_queue(&state, &session_id).unwrap();
    let persisted_queue = load_message_queue(&state, &session_id).unwrap();
    assert_eq!(persisted_queue.len(), 1);
    assert!(persisted_queue
        .projection()
        .dispatching_command_id
        .is_none());
    assert_eq!(
        persisted_queue.projection().continuation,
        timem_session::message_queue::MessageQueueContinuation::AwaitingNormalCompletion
    );
    let original_manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    original_manager.shutdown_all().unwrap();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&restarted).unwrap(),
        1
    );
    let sessions = restarted.sessions.lock().unwrap();
    assert_eq!(
        sessions[&session_id].message_queue.len(),
        1,
        "queued input must survive a runtime restart in the message queue"
    );
    let queued = &sessions[&session_id].message_queue.projection().items[0];
    assert_eq!(queued.command_id, "queued-command");
    assert_eq!(queued.payload.text, "queued survives");
    assert!(sessions[&session_id]
        .message_queue
        .projection()
        .dispatching_command_id
        .is_none());
    assert_eq!(
        sessions[&session_id]
            .message_queue
            .projection()
            .continuation,
        timem_session::message_queue::MessageQueueContinuation::AwaitingNormalCompletion
    );
    drop(sessions);
    let persisted_after_restart = load_message_queue(&restarted, &session_id).unwrap();
    assert_eq!(
        persisted_after_restart.len(),
        1,
        "persisted queue file must retain the queued item after the restart"
    );
    let manager = {
        let mut guard = restarted.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn message_queue_commands_return_authoritative_projection_and_started_confirms_removal() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "MESSAGE_QUEUE_COMMANDS");
    start_web_turn(&state, &session_id, "active turn").unwrap();

    for (command_id, text) in [("queue-a", "A"), ("queue-b", "B"), ("queue-c", "C")] {
        let event = handle_command_with_id(
            &state,
            TEST_PORT,
            Some(command_id),
            ClientCommand::TurnSubmit {
                session_id: session_id.clone(),
                text: text.to_string(),
                attachment_ids: None,
                input_kind: None,
                source_turn_id: None,
                role_id: None,
                role_ids: Vec::new(),
            },
        )
        .unwrap()
        .expect("enqueue returns the Host projection");
        assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MessageQueueUpdate {
            session_id: session_id.clone(),
            queued_command_id: "queue-a".to_string(),
            text: "A edited".to_string(),
        },
    )
    .unwrap()
    .expect("edit returns the Host projection");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MessageQueueReorder {
            session_id: session_id.clone(),
            command_ids: vec![
                "queue-b".to_string(),
                "queue-a".to_string(),
                "queue-c".to_string(),
            ],
        },
    )
    .unwrap()
    .expect("reorder returns the Host projection");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MessageQueueRemove {
            session_id: session_id.clone(),
            queued_command_id: "queue-c".to_string(),
        },
    )
    .unwrap()
    .expect("remove returns the Host projection");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));

    for enabled in [false, true] {
        let event = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MessageQueueAutoSendSet {
                session_id: session_id.clone(),
                enabled,
            },
        )
        .unwrap()
        .expect("auto-send update returns the Host projection");
        assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));
        let sessions = state.sessions.lock().unwrap();
        let queue = sessions[&session_id].message_queue.projection();
        assert_eq!(queue.auto_send_enabled, enabled);
        assert!(
            queue.dispatching_command_id.is_none(),
            "changing the switch must not dispatch"
        );
    }

    {
        let sessions = state.sessions.lock().unwrap();
        let queue = sessions[&session_id].message_queue.projection();
        assert_eq!(
            queue
                .items
                .iter()
                .map(|item| (item.command_id.as_str(), item.payload.text.as_str()))
                .collect::<Vec<_>>(),
            vec![("queue-b", "B"), ("queue-a", "A edited")]
        );
    }

    // The worker is real, but this test deliberately does not drain its event
    // channel. That keeps Core TurnStarted as an explicit input below instead
    // of relying on scheduler timing.
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.pending_turn_id = None;
        session.state = "ready".to_string();
    }
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MessageQueueSendNow {
            session_id: session_id.clone(),
            queued_command_id: "queue-a".to_string(),
        },
    )
    .unwrap()
    .expect("send-now returns the Host projection");
    assert!(matches!(event, WireEvent::MessageQueueUpdated { .. }));

    let worker_id = state.sessions.lock().unwrap()[&session_id]
        .primary_worker_id
        .clone();
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.message_queue.len(), 2);
        assert_eq!(
            session
                .message_queue
                .projection()
                .dispatching_command_id
                .as_deref(),
            Some("queue-a")
        );
        assert!(session.turns.iter().all(|turn| !turn
            .user_entries
            .iter()
            .any(|entry| { entry.command_id.as_deref() == Some("queue-a") })));
    }

    assert!(
        activate_core_started_turn(&state, &session_id, &worker_id, Some("queue-b"),).is_none()
    );
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .message_queue
            .len(),
        2
    );

    let (started, payload) =
        activate_core_started_turn(&state, &session_id, &worker_id, Some("queue-a"))
            .expect("matching Core TurnStarted materializes the queued turn");
    assert_eq!(payload.unwrap().text, "A edited");
    assert_eq!(
        started.user_entries[0].command_id.as_deref(),
        Some("queue-a")
    );
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.message_queue.len(), 1);
    assert_eq!(
        session.message_queue.projection().items[0].command_id,
        "queue-b"
    );
    assert!(session
        .message_queue
        .projection()
        .dispatching_command_id
        .is_none());
}

#[test]
fn queue_continuation_is_driven_by_authoritative_projection_outcome() {
    let state = routing_test_state();
    let session_id = "session_a";
    let current = start_web_turn(&state, session_id, "old turn").unwrap();
    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("queued-next"),
        ClientCommand::TurnSubmit {
            session_id: session_id.to_string(),
            text: "next".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();

    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: current.turn_id.clone(),
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Cancelled,
            },
        )),
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let queue = sessions[session_id].message_queue.projection();
        assert_eq!(queue.items.len(), 1);
        assert!(matches!(
            queue.continuation,
            timem_session::message_queue::MessageQueueContinuation::Blocked {
                reason: MessageQueueBlockReason::UserCancelled
            }
        ));
        assert!(queue.dispatching_command_id.is_none());
    }

    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: current.turn_id,
                    epoch: 2,
                },
                outcome: agent_core::TurnProjectionOutcome::Completed,
            },
        )),
    );
    let sessions = state.sessions.lock().unwrap();
    assert_eq!(
        sessions[session_id].message_queue.projection().items.len(),
        1
    );
}

#[test]
fn legacy_queue_file_with_smaller_capacity_still_loads_after_capacity_raise() {
    // A persisted legacy Bridge FIFO recorded the historical capacity (8).
    // Raising MAX_NEXT_TURN_INTENTS must not orphan or corrupt those files:
    // the queue loads with the new capacity and keeps its items.
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("legacy_queue_capacity"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "legacy_queue_capacity_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template);
    let session_id = create_session(
        &state,
        Some("Legacy queue".to_string()),
        Some(root.display().to_string()),
        BTreeMap::new(),
    )
    .unwrap();
    let mut legacy = NextTurnIntentQueue::new(8);
    legacy.enqueue(
        "legacy-command".to_string(),
        WebNextTurnPayload {
            send_after_cancel: false,
            turn_id: unique_web_id("web_turn"),
            created_at_ms: 1,
            text: "legacy intent survives".to_string(),
            attachments: Vec::new(),
            worker_roles: Vec::new(),
            dispatch_deadline_ms: None,
        },
    );
    let path = next_turn_intents_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    let queue = load_message_queue(&state, &session_id).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.capacity(), MAX_NEXT_TURN_INTENTS);
    assert_eq!(
        queue.projection().items[0].payload.text,
        "legacy intent survives"
    );
}

#[test]
fn full_message_queue_rejects_without_consuming_attachment_or_creating_turn() {
    let state = routing_test_state();
    let session_id = "session_a";
    let current = start_web_turn(&state, session_id, "old turn").unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(session_id)
        .unwrap()
        .cancelling_turn_id = Some(current.turn_id);
    for index in 0..MAX_NEXT_TURN_INTENTS {
        handle_command_with_id(
            &state,
            TEST_PORT,
            Some(&format!("queued-{index}")),
            ClientCommand::TurnSubmit {
                session_id: session_id.to_string(),
                text: format!("queued text {index}"),
                attachment_ids: None,
                input_kind: None,
                source_turn_id: None,
                role_id: None,
                role_ids: Vec::new(),
            },
        )
        .unwrap();
    }
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(session_id)
        .unwrap()
        .attachments
        .push(WebAttachment {
            id: "keep-me".to_string(),
            name: "evidence.txt".to_string(),
            path: "/tmp/evidence.txt".to_string(),
            bytes: 8,
        });
    let turns_before = state.sessions.lock().unwrap()[session_id].turns.len();
    let error = handle_command_with_id(
        &state,
        TEST_PORT,
        Some("queue-overflow"),
        ClientCommand::TurnSubmit {
            session_id: session_id.to_string(),
            text: "must be rejected".to_string(),
            attachment_ids: Some(vec!["keep-me".to_string()]),
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(error, "message_queue_full");
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[session_id];
    assert_eq!(session.message_queue.len(), MAX_NEXT_TURN_INTENTS);
    assert_eq!(session.turns.len(), turns_before);
    assert!(session.attachments.iter().any(|file| file.id == "keep-me"));
}

#[test]
fn rapid_stop_and_send_clicks_during_active_turn_do_not_break_the_session() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STOP_AND_SEND_RACE");
    let first = start_web_turn(&state, &session_id, "copy a large artifact").unwrap();

    let turn = append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "first correction before stopping".to_string(),
        None,
    )
    .unwrap();
    assert_eq!(turn.turn_id, first.turn_id);

    for _ in 0..3 {
        assert!(handle_command(
            &state,
            TEST_PORT,
            ClientCommand::TurnCancel {
                session_id: session_id.clone(),
                target_command_id: None,
            },
        )
        .unwrap()
        .is_none());
    }

    let turn = append_turn_supplement_with_pending_attachments(
        &state,
        &session_id,
        "late correction from another rapid send click".to_string(),
        None,
    )
    .unwrap();
    assert_eq!(turn.turn_id, first.turn_id);

    let sessions = state.sessions.lock().unwrap();
    let retained = sessions[&session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == first.turn_id)
        .unwrap();
    assert_eq!(
        retained
            .user_entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("task", "copy a large artifact"),
            ("supplement", "first correction before stopping"),
            (
                "supplement",
                "late correction from another rapid send click"
            ),
        ]
    );
}

#[test]
fn stale_supplement_after_cancel_completion_starts_a_new_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STALE_SUPPLEMENT");
    let cancelled = start_web_turn(&state, &session_id, "cancel this").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.state = "ready".to_string();
        session
            .turns
            .iter_mut()
            .find(|turn| turn.turn_id == cancelled.turn_id)
            .unwrap()
            .state = "finished".to_string();
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSupplement {
            session_id: session_id.clone(),
            text: "new instruction after stop".to_string(),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .expect("stale supplement should become a new turn");

    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("expected turn update")
    };
    assert_ne!(turn.turn_id, cancelled.turn_id);
    assert_eq!(turn.user_entries[0].kind, "task");
    assert_eq!(turn.user_entries[0].text, "new instruction after stop");
}

#[test]
fn stale_topic_reply_after_turn_completion_is_ignored_without_host_error() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STALE_REPLY");
    start_web_turn(&state, &session_id, "needs approval").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.state = "ready".to_string();
    }

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TopicReply {
            session_id,
            worker_id: None,
            topic_name: "core.request.test".to_string(),
            request_id: Some("request_1".to_string()),
            decision: "accept".to_string(),
            payload: json!({ "summary": "duplicate click" }),
        },
    )
    .unwrap();

    assert!(event.is_none());
}

#[test]
fn stale_work_instruction_reply_during_new_active_turn_is_ignored() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "STALE_WORK_INSTRUCTION_REPLY");
    let active = start_web_turn(&state, &session_id, "new active task").unwrap();

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TopicReply {
            session_id: session_id.clone(),
            worker_id: None,
            topic_name: CORE_TOPIC_WORK_INSTRUCTION_LOAD.to_string(),
            request_id: Some("old_work_instruction_request".to_string()),
            decision: "accept".to_string(),
            payload: json!({ "summary": "stale AGENTS.md approval" }),
        },
    )
    .unwrap();

    assert!(event.is_none());
    let sessions = state.sessions.lock().unwrap();
    let turn = sessions[&session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == active.turn_id)
        .unwrap();
    assert_eq!(turn.user_entries.len(), 1);
    assert_eq!(turn.user_entries[0].kind, "task");
    assert!(sessions[&session_id]
        .pending_work_instruction_turn
        .is_none());
    assert_eq!(sessions[&session_id].work_instruction_allowed, None);
}

#[test]
fn background_exit_event_is_appended_to_its_original_turn() {
    let state = routing_test_state();
    let first = start_web_turn(&state, "session_a", "start background work").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.active_turn_id = None;
        session.turns.push(WebTurn {
            preview: None,
            turn_id: "turn_newer".to_string(),
            state: "working".to_string(),
            created_at_ms: now_ms(),
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        });
        session.active_turn_id = Some("turn_newer".to_string());
    }

    append_turn_event(
        &state,
        "session_a",
        Some(&first.turn_id),
        "core_topic",
        json!({
            "topic": {"name": "core.action"},
            "payload": {
                "action_id": "call_bg",
                "event": "finish",
                "status": "background_running"
            }
        }),
    )
    .expect("background launch event");
    let terminal = json!({
        "topic": {"name": "core.action"},
        "payload": {
            "action_id": "call_bg",
            "event": "finish",
            "status": "completed",
            "turn_id": "action_turn_internal_id"
        }
    });
    let target = core_topic_target_turn_id(&state, "session_a", &terminal)
        .expect("action id should recover the original web turn");
    assert_eq!(target, first.turn_id);
    let reference = append_turn_event(&state, "session_a", Some(&target), "core_topic", terminal)
        .expect("original turn terminal event");
    assert_eq!(reference.turn_id, first.turn_id);

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions["session_a"];
    assert_eq!(session.active_turn_id.as_deref(), Some("turn_newer"));
    assert_eq!(
        session
            .turns
            .iter()
            .find(|turn| turn.turn_id == first.turn_id)
            .unwrap()
            .events
            .len(),
        2
    );
    assert!(session
        .turns
        .iter()
        .find(|turn| turn.turn_id == "turn_newer")
        .unwrap()
        .events
        .is_empty());
}

#[cfg(unix)]
#[test]
fn blocking_action_progress_reaches_web_event_stream_before_command_finishes() {
    let state = routing_test_state();
    let session_id = register_blocking_progress_worker(&state);
    let mut wire_events = state.events.subscribe();
    submit_turn(&state, &session_id, "run blocking command".to_string()).unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw_thought_while_blocked = false;
    let mut saw_action_start_while_blocked = false;
    while Instant::now() < deadline
        && !(saw_thought_while_blocked && saw_action_start_while_blocked)
    {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(&state) {
            handle_scoped_worker_event(&state, &event_session_id, &context_id, &worker_id, event);
        }
        for event in drain_wire_events(&mut wire_events) {
            if let WireEvent::CoreTopic { event, .. } = event {
                if event["topic"]["name"] == CORE_TOPIC_MODEL_RESPONSE
                    && event["payload"]["free_talk"] == "Waiting for the blocking command."
                {
                    saw_thought_while_blocked = true;
                }
                if event["topic"]["name"] == CORE_TOPIC_ACTION
                    && event["payload"]["event"] == "start"
                    && event["payload"]["kind"]["mode"] == "normal"
                {
                    saw_action_start_while_blocked = true;
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        saw_thought_while_blocked,
        "free-talk should reach Web while the command is still blocked"
    );
    assert!(
        saw_action_start_while_blocked,
        "action start should reach Web while the command is still blocked"
    );
}

#[test]
fn active_turn_event_windows_are_bounded_and_session_isolated() {
    const SESSION_COUNT: usize = 5;
    const EVENTS_PER_SESSION: usize = 575;
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.clear();
        for ordinal in 0..SESSION_COUNT {
            let session_id = format!("bounded_{ordinal}");
            sessions.insert(
                session_id.clone(),
                test_web_session(&session_id, ordinal as u32, format!("Agent {ordinal}")),
            );
        }
    }

    let workers = (0..SESSION_COUNT)
        .map(|ordinal| {
            let state = state.clone();
            thread::spawn(move || {
                let session_id = format!("bounded_{ordinal}");
                start_web_turn(&state, &session_id, "stress this turn").unwrap();
                for sequence in 0..EVENTS_PER_SESSION {
                    let reference = append_active_turn_event(
                        &state,
                        &session_id,
                        "worker_activity",
                        json!({ "session": session_id, "sequence": sequence }),
                    )
                    .unwrap();
                    assert!(reference.event_id.starts_with("turn_event_"));
                }
            })
        })
        .collect::<Vec<_>>();
    for worker in workers {
        worker.join().unwrap();
    }

    let sessions = state.sessions.lock().unwrap();
    for ordinal in 0..SESSION_COUNT {
        let session_id = format!("bounded_{ordinal}");
        let turn = sessions[&session_id].turns.last().unwrap();
        assert_eq!(turn.events.len(), EVENTS_PER_SESSION);
        assert_eq!(turn.events.first().unwrap().payload["sequence"], 0);
        assert_eq!(
            turn.events.last().unwrap().payload["sequence"],
            EVENTS_PER_SESSION - 1
        );
        assert!(turn
            .events
            .iter()
            .all(|event| event.payload["session"] == session_id));
    }
}

#[test]
fn active_turn_user_entries_drop_only_the_oldest_entries_at_the_bound() {
    let state = routing_test_state();
    start_web_turn(&state, "session_a", "initial task").unwrap();
    for sequence in 0..(MAX_TURN_USER_ENTRIES + 5) {
        append_turn_user_entry(
            &state,
            "session_a",
            "supplement",
            format!("supplement-{sequence}"),
        )
        .unwrap();
    }
    let sessions = state.sessions.lock().unwrap();
    let entries = &sessions["session_a"].turns.last().unwrap().user_entries;
    assert_eq!(entries.len(), MAX_TURN_USER_ENTRIES);
    assert_eq!(entries.first().unwrap().text, "supplement-5");
    assert_eq!(
        entries.last().unwrap().text,
        format!("supplement-{}", MAX_TURN_USER_ENTRIES + 4)
    );
}

#[cfg(unix)]
struct BlockingProgressModel {
    calls: u8,
}

#[cfg(unix)]
impl ModelClient for BlockingProgressModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = if self.calls == 1 {
            "<ASSISTANT><free_talk>Waiting for the blocking command.</free_talk><actions><run_bash name=\"blocking sleep\" timeout_ms=\"10000\"><cmd>sleep 4</cmd></run_bash></actions></ASSISTANT>".to_string()
        } else {
            confirmed_xml_response("<final_answer>Blocking command complete.</final_answer>")
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct TaggedFinalModel(&'static str);

impl ModelClient for TaggedFinalModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response(&format!("<final_answer>{}</final_answer>", self.0)),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct DirectResumePromptCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for DirectResumePromptCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response("<final_answer>direct resume complete</final_answer>"),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct ToolGenPromptCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for ToolGenPromptCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        Ok(LlmResponse {
        tool_calls: Vec::new(),
            content: confirmed_xml_response("<toolgen_retrospect>No reusable tool was published.</toolgen_retrospect><final_answer>ToolGen review complete.</final_answer>"),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[cfg(unix)]
struct ToolGenPublishModel {
    calls: u8,
}

#[cfg(unix)]
impl ModelClient for ToolGenPublishModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = if self.calls == 1 {
            "<ASSISTANT><free_talk>Checking the reusable workflow.</free_talk><actions><run_bash name=\"check reusable workflow\" timeout_ms=\"5000\"><cmd>printf toolgen-host-check</cmd></run_bash></actions></ASSISTANT>".to_string()
        } else if prompt.contains(r#""status":"completed""#) && prompt.contains(r#"status: ready"#)
        {
            confirmed_xml_response("<toolgen_retrospect>Published host-tool after runtime validation.</toolgen_retrospect><final_answer>ToolGen host workflow completed.</final_answer>")
        } else {
            let marker = "Write the new tool files only in this temporary staging directory:\n";
            let draft = prompt
                .split_once(marker)
                .and_then(|(_, rest)| rest.lines().next())
                .expect("ToolGen prompt must provide a draft path");
            std::fs::write(
                std::path::Path::new(draft).join("README.md"),
                "# host-tool\n\nPurpose: verify the Web host ToolGen event chain.\nSynopsis: `host-tool --self-test`\nInput: optional self-test flag. Output: ready.\nExample: `./tool.sh --self-test`\n",
            )
            .unwrap();
            std::fs::write(
                std::path::Path::new(draft).join("tool.sh"),
                "#!/bin/bash\nset -euo pipefail\n[[ ${1:-} == --self-test ]] && { echo ready; exit 0; }\necho ready\n",
            )
            .unwrap();
            std::fs::write(
                std::path::Path::new(draft).join(".timem-tool.json"),
                serde_json::json!({
                    "name": "host-tool",
                    "type": "test-automation",
                    "language": "bash",
                    "entrypoint": "tool.sh",
                    "synopsis": "host-tool [--self-test]",
                    "self_test": {"args": ["--self-test"], "timeout_ms": 2000}
                })
                .to_string(),
            )
            .unwrap();
            format!(
                "<ASSISTANT><free_talk>Publishing the verified draft.</free_talk><actions><toolgen name=\"publish verified draft\" op=\"publish\"><draft_path>{}</draft_path></toolgen></actions></ASSISTANT>",
                draft
            )
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 100 + u32::from(self.calls),
                completion_tokens: 20,
                total_tokens: 120 + u32::from(self.calls),
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct InspectPathModel {
    round: u8,
}

impl ModelClient for InspectPathModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.round += 1;
        let content = if self.round == 1 {
            "<ASSISTANT><actions><self_tool name=\"inspect runtime paths\" type=\"path\"/></actions></ASSISTANT>".to_string()
        } else {
            confirmed_xml_response("<final_answer>paths inspected</final_answer>")
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[cfg(unix)]
fn register_blocking_progress_worker(state: &AppState) -> String {
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("blocking_progress_session");
    let context_id = test_context_id(&session_id);
    let worker_dir = std::env::temp_dir().join(format!("timem_web_polling_progress_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let mut core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("Polling progress test".to_string()),
            None,
            BlockingProgressModel { calls: 0 },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "Polling progress test".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id.clone();
    session.active_context_id = context_id;
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

fn register_real_worker(state: &AppState, name: &'static str) -> String {
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("test_session");
    let context_id = test_context_id(&session_id);
    let worker_dir =
        std::env::temp_dir().join(format!("timem_web_topic_route_{name}_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some(name.to_string()),
            None,
            TaggedFinalModel(name),
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, name.to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

fn register_direct_resume_capture_worker(
    state: &AppState,
    prompts: Arc<Mutex<Vec<String>>>,
) -> String {
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("direct_resume_session");
    let context_id = test_context_id(&session_id);
    let worker_dir = std::env::temp_dir().join(format!("timem_web_direct_resume_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("Direct resume test".to_string()),
            None,
            DirectResumePromptCaptureModel { prompts },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "Direct resume test".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

fn register_toolgen_capture_worker(state: &AppState, prompts: Arc<Mutex<Vec<String>>>) -> String {
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("toolgen_session");
    let context_id = test_context_id(&session_id);
    let worker_dir = std::env::temp_dir().join(format!("timem_web_toolgen_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("ToolGen test".to_string()),
            None,
            ToolGenPromptCaptureModel { prompts },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "ToolGen test".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

#[cfg(unix)]
fn register_toolgen_publish_worker(state: &AppState) -> String {
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("toolgen_publish_session");
    let context_id = test_context_id(&session_id);
    let worker_dir = std::env::temp_dir().join(format!("timem_web_toolgen_publish_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let memory_dir = current_mem_state(state).unwrap().layout.memory_dir();
    let mut core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &memory_dir,
    );
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("ToolGen publish test".to_string()),
            None,
            ToolGenPublishModel { calls: 0 },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "ToolGen publish test".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

fn add_completed_toolgen_source_turn(state: &AppState, session_id: &str) -> String {
    let source = start_web_turn(state, session_id, "extract reusable timing data").unwrap();
    let mut sessions = state.sessions.lock().unwrap();
    let session = sessions.get_mut(session_id).unwrap();
    let turn = session
        .turns
        .iter_mut()
        .find(|turn| turn.turn_id == source.turn_id)
        .unwrap();
    turn.state = "completed".to_string();
    turn.final_answer = Some("source final answer must remain visible".to_string());
    turn.completion = Some(json!({"stop_reason": "finished"}));
    session.state = "ready".to_string();
    session.active_turn_id = None;
    source.turn_id
}

fn drive_worker_until_session_ready(
    state: &AppState,
    session_id: &str,
    prompts: &Arc<Mutex<Vec<String>>>,
) {
    let started = Instant::now();
    let mut trace = std::collections::VecDeque::new();
    loop {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(state) {
            if event_session_id == session_id {
                let detail = match &event {
                    CoreSessionWorkerEvent::Topics(topics) => topics
                        .iter()
                        .map(|topic| {
                            format!(
                                "{}:{}",
                                topic.topic.name,
                                topic.payload.get("event").unwrap_or(&Value::Null)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(","),
                    CoreSessionWorkerEvent::ModelError { error } => error.clone(),
                    CoreSessionWorkerEvent::TurnFinished { outcome } => {
                        format!("stop={:?}", outcome.stop_reason)
                    }
                    _ => String::new(),
                };
                if trace.len() == 32 {
                    trace.pop_front();
                }
                trace.push_back(format!(
                    "{}ms {:?} {}",
                    started.elapsed().as_millis(),
                    match &event {
                        CoreSessionWorkerEvent::TurnStarted { .. } => "TurnStarted",
                        CoreSessionWorkerEvent::TurnProjection(_) => "TurnProjection",
                        CoreSessionWorkerEvent::Topics(_) => "Topics",
                        CoreSessionWorkerEvent::ModelRequest { .. } => "ModelRequest",
                        CoreSessionWorkerEvent::ModelResponse { .. } => "ModelResponse",
                        CoreSessionWorkerEvent::ModelError { .. } => "ModelError",
                        CoreSessionWorkerEvent::TurnFinished { .. } => "TurnFinished",
                        CoreSessionWorkerEvent::WorkerStopped => "WorkerStopped",
                        _ => "Other",
                    },
                    detail
                ));
            }
            handle_scoped_worker_event(state, &event_session_id, &context_id, &worker_id, event);
        }
        if !prompts.lock().unwrap().is_empty()
            && state.sessions.lock().unwrap()[session_id].state == "ready"
        {
            return;
        }
        if started.elapsed() >= Duration::from_secs(3) {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[session_id];
            panic!("ToolGen worker did not finish: prompts={} state={} active={:?} pending={:?} workers={:?} turns={:?} trace={trace:?}",
                prompts.lock().unwrap().len(), session.state, session.active_turn_id, session.pending_turn_id,
                session.workers.iter().map(|worker| (&worker.worker_id, &worker.state)).collect::<Vec<_>>(),
                session.turns.iter().map(|turn| (&turn.turn_id, &turn.state, turn.completion.is_some())).collect::<Vec<_>>());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn direct_resume_command(session_id: &str) -> ClientCommand {
    ClientCommand::TurnSubmit {
        session_id: session_id.to_string(),
        text: String::new(),
        input_kind: Some("resume_directly".to_string()),
        source_turn_id: None,
        attachment_ids: Some(Vec::new()),
        role_id: None,
        role_ids: Vec::new(),
    }
}

#[test]
fn ordinary_empty_turn_remains_invalid_without_direct_resume_intent() {
    let state = routing_test_state();
    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: "session_a".to_string(),
            text: String::new(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(error, "empty_turn text");
    assert!(state.sessions.lock().unwrap()["session_a"].turns.is_empty());
}

#[test]
fn direct_resume_host_constructs_hidden_turn_and_shared_model_input() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_direct_resume_capture_worker(&state, Arc::clone(&prompts));

    let event = handle_command(&state, TEST_PORT, direct_resume_command(&session_id))
        .unwrap()
        .expect("direct resume must create a turn");
    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("direct resume must return TurnUpdated")
    };
    assert_eq!(turn.user_entries.len(), 1);
    assert_eq!(turn.user_entries[0].kind, "resume_directly");
    assert!(turn.user_entries[0].text.is_empty());
    assert!(turn.user_entries[0].attachments.is_empty());

    drive_worker_until_session_ready(&state, &session_id, &prompts);
    let prompt = prompts.lock().unwrap().last().unwrap().clone();
    assert!(prompt.contains(agent_core::DIRECT_RESUME_USER_INPUT));
    assert!(!prompt.contains("<USER>\n\n</USER>"));
}

#[test]
fn direct_resume_host_rejects_invalid_payload_and_non_idle_state() {
    let cases = [
        (
            "nonempty text",
            ClientCommand::TurnSubmit {
                session_id: "session_a".to_string(),
                text: "new task".to_string(),
                attachment_ids: None,
                input_kind: Some("resume_directly".to_string()),
                source_turn_id: None,
                role_id: None,
                role_ids: Vec::new(),
            },
            "resume_directly_text_must_be_empty",
        ),
        (
            "attachment",
            ClientCommand::TurnSubmit {
                session_id: "session_a".to_string(),
                text: String::new(),
                attachment_ids: Some(vec!["upload_1".to_string()]),
                input_kind: Some("resume_directly".to_string()),
                source_turn_id: None,
                role_id: None,
                role_ids: Vec::new(),
            },
            "resume_directly_attachments_not_supported",
        ),
        (
            "worker role",
            ClientCommand::TurnSubmit {
                session_id: "session_a".to_string(),
                text: String::new(),
                attachment_ids: None,
                input_kind: Some("resume_directly".to_string()),
                source_turn_id: None,
                role_id: Some("role_reviewer".to_string()),
                role_ids: Vec::new(),
            },
            "resume_directly_worker_role_not_supported",
        ),
        (
            "worker role list",
            ClientCommand::TurnSubmit {
                session_id: "session_a".to_string(),
                text: String::new(),
                attachment_ids: None,
                input_kind: Some("resume_directly".to_string()),
                source_turn_id: None,
                role_id: None,
                role_ids: vec!["role_reviewer".to_string()],
            },
            "resume_directly_worker_role_not_supported",
        ),
        (
            "source turn",
            ClientCommand::TurnSubmit {
                session_id: "session_a".to_string(),
                text: String::new(),
                attachment_ids: None,
                input_kind: Some("resume_directly".to_string()),
                source_turn_id: Some("turn_1".to_string()),
                role_id: None,
                role_ids: Vec::new(),
            },
            "resume_directly_source_turn_not_supported",
        ),
    ];
    for (name, command, expected) in cases {
        let state = routing_test_state();
        assert_eq!(
            handle_command(&state, TEST_PORT, command).unwrap_err(),
            expected,
            "{name}"
        );
        assert!(state.sessions.lock().unwrap()["session_a"].turns.is_empty());
    }

    let working = routing_test_state();
    start_web_turn(&working, "session_a", "active task").unwrap();
    assert_eq!(
        handle_command(&working, TEST_PORT, direct_resume_command("session_a")).unwrap_err(),
        "resume_directly_requires_idle_session"
    );
}

#[test]
fn direct_resume_bypasses_a_failed_continuation_without_dropping_the_queue() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_direct_resume_capture_worker(&state, Arc::clone(&prompts));
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session
            .message_queue
            .enqueue(
                "queued-after-failure",
                WebNextTurnPayload {
                    turn_id: unique_web_id("web_turn"),
                    created_at_ms: now_ms(),
                    text: "queued task survives".to_string(),
                    attachments: Vec::new(),
                    worker_roles: Vec::new(),
                    send_after_cancel: false,
                    dispatch_deadline_ms: None,
                },
            )
            .unwrap();
        session
            .message_queue
            .block_continuation(MessageQueueBlockReason::TurnFailed);
        session.state = "ready".to_string();
    }

    let event = handle_command(&state, TEST_PORT, direct_resume_command(&session_id))
        .unwrap()
        .expect("a queued message alone must not block direct resume");
    assert!(matches!(event, WireEvent::TurnUpdated { .. }));
    {
        let sessions = state.sessions.lock().unwrap();
        let queue = sessions[&session_id].message_queue.projection();
        assert_eq!(
            queue.items.len(),
            1,
            "direct resume must retain queued work"
        );
        assert_eq!(queue.items[0].command_id, "queued-after-failure");
    }

    let started = Instant::now();
    loop {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(&state) {
            handle_scoped_worker_event(&state, &event_session_id, &context_id, &worker_id, event);
        }
        let recovered = {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            prompts.lock().unwrap().len() >= 2
                && session.state == "ready"
                && session.message_queue.is_empty()
        };
        if recovered {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "direct resume did not recover and drain the failed continuation queue"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let prompts = prompts.lock().unwrap();
    assert!(prompts[0].contains(agent_core::DIRECT_RESUME_USER_INPUT));
    assert!(prompts[1].contains("queued task survives"));
}

#[tokio::test]
async fn direct_resume_survives_work_instruction_confirmation_as_shared_input() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_direct_resume_capture_worker(&state, Arc::clone(&prompts));
    let current_dir = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        PathBuf::from(&session.current_dir)
    };
    std::fs::write(
        current_dir.join("AGENTS.md"),
        "Use the direct resume guide.",
    )
    .unwrap();

    let event = handle_command(&state, TEST_PORT, direct_resume_command(&session_id))
        .unwrap()
        .expect("direct resume must create a pending turn");
    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("direct resume must return TurnUpdated")
    };
    assert_eq!(turn.user_entries[0].kind, "resume_directly");
    let request_id = {
        let sessions = state.sessions.lock().unwrap();
        let pending = sessions[&session_id]
            .pending_work_instruction_turn
            .as_ref()
            .expect("work instruction decision must be pending");
        assert!(pending.direct_resume);
        assert!(pending.text.is_empty());
        pending.request_id.clone()
    };

    assert!(resolve_work_instruction_decision(
        &state,
        &session_id,
        Some(&request_id),
        HostDecision::Accept,
    )
    .unwrap());
    drive_worker_until_session_ready(&state, &session_id, &prompts);
    let prompt = prompts.lock().unwrap().last().unwrap().clone();
    assert!(prompt.contains(agent_core::DIRECT_RESUME_USER_INPUT));
    assert!(prompt.contains("Use the direct resume guide."));
}

#[test]
fn manual_toolgen_uses_system_only_without_optional_user_guidance() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_toolgen_capture_worker(&state, Arc::clone(&prompts));
    let source_turn_id = add_completed_toolgen_source_turn(&state, &session_id);

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: String::new(),
            input_kind: Some("toolgen".to_string()),
            source_turn_id: Some(source_turn_id.clone()),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("manual ToolGen must create a Web turn");
    };
    assert_eq!(turn.state, "pending");
    assert!(turn.turn_id.starts_with("web_toolgen_turn_"));
    assert!(turn.user_entries.is_empty());
    drive_worker_until_session_ready(&state, &session_id, &prompts);

    let prompt = prompts.lock().unwrap().last().unwrap().clone();
    assert!(prompt.contains("[TOOL_GEN_TASK] Please extract the reusable function"));
    assert!(!prompt.contains("Referenced completed turn id:"));
    assert!(!prompt.contains("Completed task:"));
    assert!(!prompt.contains("Completed task result:"));
    assert!(!prompt.contains("Observed action evidence:"));
    assert!(prompt.contains("<ASSISTANT>"));
    assert!(!prompt.contains("<ASSISTANT id="));
    assert!(!prompt.contains("ToolGen test_TOOLGEN"));
    let marker = "[TOOL_GEN_TASK] Please extract the reusable function";
    let marker_at = prompt.find(marker).unwrap();
    let delta_start = prompt[..marker_at].rfind("<prompt_delta ").unwrap();
    let delta_end =
        prompt[marker_at..].find("</prompt_delta>").unwrap() + marker_at + "</prompt_delta>".len();
    let toolgen_delta = &prompt[delta_start..delta_end];
    assert!(toolgen_delta.contains("<RUNTIME>"));
    assert!(!toolgen_delta.contains("<USER>"));
    assert!(!toolgen_delta.contains("## RUNTIME"));
    assert!(!toolgen_delta.contains("## USER"));

    let sessions = state.sessions.lock().unwrap();
    let source = sessions[&session_id]
        .turns
        .iter()
        .find(|turn| turn.turn_id == source_turn_id)
        .unwrap();
    assert_eq!(
        source.final_answer.as_deref(),
        Some("source final answer must remain visible")
    );
}

#[test]
fn manual_toolgen_adds_optional_guidance_as_user_component() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_toolgen_capture_worker(&state, Arc::clone(&prompts));
    let source_turn_id = add_completed_toolgen_source_turn(&state, &session_id);

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "Prefer a Python CLI with JSON output.".to_string(),
            input_kind: Some("toolgen".to_string()),
            source_turn_id: Some(source_turn_id),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::TurnUpdated { turn, .. } = event else {
        panic!("manual ToolGen must create a Web turn");
    };
    assert_eq!(turn.user_entries.len(), 1);
    assert_eq!(turn.user_entries[0].kind, "toolgen_instruction");
    drive_worker_until_session_ready(&state, &session_id, &prompts);

    let prompt = prompts.lock().unwrap().last().unwrap().clone();
    let guidance_at = prompt
        .find("Prefer a Python CLI with JSON output.")
        .expect("optional ToolGen guidance must reach the model");
    let delta_start = prompt[..guidance_at].rfind("<prompt_delta ").unwrap();
    let delta_end = prompt[guidance_at..].find("</prompt_delta>").unwrap()
        + guidance_at
        + "</prompt_delta>".len();
    let toolgen_delta = &prompt[delta_start..delta_end];
    assert!(toolgen_delta.contains("<USER>"));
    let runtime_at = toolgen_delta.find("<RUNTIME>").unwrap();
    let user_at = toolgen_delta.find("<USER>").unwrap();
    assert!(
        runtime_at < user_at,
        "the fixed ToolGen RUNTIME instruction must precede optional USER guidance"
    );
    assert!(!toolgen_delta.contains("## RUNTIME"));
    assert!(!toolgen_delta.contains("## USER"));
}

#[cfg(unix)]
#[test]
fn manual_toolgen_publishes_tool_and_retains_the_complete_web_event_chain() {
    let state = routing_test_state();
    let session_id = register_toolgen_publish_worker(&state);
    let source_turn_id = add_completed_toolgen_source_turn(&state, &session_id);

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "Keep the generated CLI deterministic.".to_string(),
            input_kind: Some("toolgen".to_string()),
            source_turn_id: Some(source_turn_id.clone()),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();

    let started = Instant::now();
    'waiting: loop {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(&state) {
            handle_scoped_worker_event(&state, &event_session_id, &context_id, &worker_id, event);
            // Exercise a consumer observing every event boundary, not just
            // whichever events happened to arrive in one drain batch.
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            if session.state == "ready"
                && session.tools.len() == 1
                && session
                    .turns
                    .last()
                    .is_some_and(|turn| turn.state == "finished" && turn.completion.is_some())
            {
                break 'waiting;
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ToolGen publish workflow did not finish: {}",
            serde_json::to_string(&state.sessions.lock().unwrap()[&session_id]).unwrap()
        );
        thread::sleep(Duration::from_millis(5));
    }

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    let source = session
        .turns
        .iter()
        .find(|turn| turn.turn_id == source_turn_id)
        .unwrap();
    assert_eq!(
        source.final_answer.as_deref(),
        Some("source final answer must remain visible")
    );
    let toolgen_turn = session.turns.last().unwrap();
    assert_eq!(toolgen_turn.state, "finished");
    assert!(toolgen_turn.final_answer.is_none());
    assert_eq!(session.tools[0].name, "host-tool");
    assert_eq!(
        toolgen_turn.completion.as_ref().unwrap()["stats"]["llm_calls"],
        3
    );

    let serialized_events = serde_json::to_string(&toolgen_turn.events).unwrap();
    assert!(serialized_events.contains("Checking the reusable workflow"));
    assert!(serialized_events.contains("Publishing the verified draft"));
    assert!(serialized_events.contains("run_bash"));
    assert!(serialized_events.contains("toolgen"));
    assert!(serialized_events.contains("published"));
    assert!(serialized_events.contains("model_response"));
    assert!(serialized_events.contains("runtime_phase"));
    assert!(!serialized_events.contains("model_error"));
}

#[test]
fn manual_toolgen_rejects_bad_source_state_and_duplicate_clicks() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let session_id = register_toolgen_capture_worker(&state, Arc::clone(&prompts));

    let missing = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: String::new(),
            input_kind: Some("toolgen".to_string()),
            source_turn_id: Some("missing_turn".to_string()),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(missing, "toolgen_source_turn_not_found");

    let unfinished = start_web_turn(&state, &session_id, "unfinished task").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = None;
        session.state = "ready".to_string();
    }
    let incomplete = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: String::new(),
            input_kind: Some("toolgen".to_string()),
            source_turn_id: Some(unfinished.turn_id),
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap_err();
    assert_eq!(incomplete, "toolgen_source_turn_not_completed");

    let source_turn_id = add_completed_toolgen_source_turn(&state, &session_id);
    let request = || ClientCommand::TurnSubmit {
        session_id: session_id.clone(),
        text: String::new(),
        input_kind: Some("toolgen".to_string()),
        source_turn_id: Some(source_turn_id.clone()),
        attachment_ids: None,
        role_id: None,
        role_ids: Vec::new(),
    };
    assert!(handle_command(&state, TEST_PORT, request())
        .unwrap()
        .is_some());
    assert_eq!(
        handle_command(&state, TEST_PORT, request()).unwrap_err(),
        "turn_already_active"
    );
    drive_worker_until_session_ready(&state, &session_id, &prompts);
    assert_eq!(prompts.lock().unwrap().len(), 1);
}

#[test]
fn real_concurrent_workers_route_final_topics_to_matching_web_sessions() {
    let state = routing_test_state();
    let mut events = state.events.subscribe();
    let alpha = register_real_worker(&state, "ALPHA_DONE");
    let beta = register_real_worker(&state, "BETA_DONE");
    primary_worker_handle(&state, &alpha)
        .unwrap()
        .run_turn("alpha", None)
        .unwrap();
    primary_worker_handle(&state, &beta)
        .unwrap()
        .run_turn("beta", None)
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        for (session_id, context_id, worker_id, event) in drain_worker_events(&state) {
            handle_scoped_worker_event(&state, &session_id, &context_id, &worker_id, event);
        }
        let sessions = state.sessions.lock().unwrap();
        let complete = sessions[&alpha]
            .messages
            .iter()
            .any(|message| message.text == "ALPHA_DONE")
            && sessions[&beta]
                .messages
                .iter()
                .any(|message| message.text == "BETA_DONE");
        drop(sessions);
        if complete {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "concurrent workers did not publish both final responses before the deadline"
        );
        thread::sleep(Duration::from_millis(5));
    }

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(
        sessions[&alpha]
            .messages
            .last()
            .map(|message| message.text.as_str()),
        Some("ALPHA_DONE"),
        "alpha worker did not publish a final response: {:#?}",
        sessions[&alpha]
    );
    assert_eq!(
        sessions[&beta]
            .messages
            .last()
            .map(|message| message.text.as_str()),
        Some("BETA_DONE"),
        "beta worker did not publish a final response: {:#?}",
        sessions[&beta]
    );
    assert!(sessions[&alpha]
        .messages
        .iter()
        .all(|message| message.text != "BETA_DONE"));
    assert!(sessions[&beta]
        .messages
        .iter()
        .all(|message| message.text != "ALPHA_DONE"));
    drop(sessions);

    let topic_session_ids = drain_wire_events(&mut events)
        .into_iter()
        .filter_map(|event| match event {
            WireEvent::CoreTopic { event, .. }
                if event["topic"]["name"] == CORE_TOPIC_MODEL_RESPONSE =>
            {
                event["session_id"].as_str().map(str::to_string)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(topic_session_ids.contains(&alpha));
    assert!(topic_session_ids.contains(&beta));
}

#[test]
fn real_worker_self_tool_path_call_is_read_only_for_web_session_cwd() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(format!("timem_web_cwd_e2e_{}", now_ms()));
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let mut core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        root.join("memory"),
    );
    core.change_prompt_cwd(root.display().to_string()).unwrap();
    let config = state.template.settings.lock().unwrap().config.clone();
    let session_id = unique_web_id("cwd_session");
    let context_id = test_context_id(&session_id);
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(&root, root.join("audit.json"), "test-web", "local"),
            session_id.clone(),
            context_id.clone(),
            Some("CWD_TEST".to_string()),
            None,
            InspectPathModel { round: 0 },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, 0, "CWD_TEST".to_string());
    session.current_dir = root.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: root.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    submit_turn(&state, &session_id, "change cwd".to_string()).unwrap();

    for _ in 0..200 {
        for (event_session_id, event_context_id, event_worker_id, event) in
            drain_worker_events(&state)
        {
            handle_scoped_worker_event(
                &state,
                &event_session_id,
                &event_context_id,
                &event_worker_id,
                event,
            );
        }
        if state.sessions.lock().unwrap()[&session_id]
            .active_turn_id
            .is_none()
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(
        state.sessions.lock().unwrap()[&session_id].current_dir,
        root.display().to_string()
    );
}

#[tokio::test]
async fn targeted_cancel_finishes_a_turn_waiting_for_work_instruction_permission() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "CANCEL_PENDING_GUIDE");
    let current_dir = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        PathBuf::from(&session.current_dir)
    };
    std::fs::write(
        current_dir.join("AGENTS.md"),
        "Never reaches Core after Stop.",
    )
    .unwrap();
    let mut wire_events = state.events.subscribe();

    handle_command_with_id(
        &state,
        TEST_PORT,
        Some("submit-guide"),
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "wait for permission".to_string(),
            attachment_ids: None,
            input_kind: None,
            source_turn_id: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    let pending_turn_id = state.sessions.lock().unwrap()[&session_id]
        .pending_turn_id
        .clone()
        .unwrap();

    assert!(handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnCancel {
            session_id: session_id.clone(),
            target_command_id: Some("submit-guide".to_string()),
        },
    )
    .unwrap()
    .is_none());

    let published = drain_wire_events(&mut wire_events);
    let finished = published.iter().find_map(|event| match event {
        WireEvent::TurnFinished {
            session_id: event_session_id,
            turn_id,
            outcome,
        } if event_session_id == &session_id => Some((turn_id, outcome)),
        _ => None,
    });
    let (turn_id, outcome) = finished.expect("Host-only pending cancel must publish TurnFinished");
    assert_eq!(turn_id.as_deref(), Some(pending_turn_id.as_str()));
    assert_eq!(outcome["completion"]["stop_reason"], "CancelledByUser");

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[&session_id];
    assert_eq!(session.pending_turn_id, None);
    assert_eq!(session.active_turn_id, None);
    assert_eq!(session.state, "ready");
    assert!(session.pending_work_instruction_turn.is_none());
    let turn = session
        .turns
        .iter()
        .find(|turn| turn.turn_id == pending_turn_id)
        .unwrap();
    assert_eq!(turn.state, "finished");
    assert_eq!(
        turn.completion.as_ref().unwrap()["stop_reason"],
        "CancelledByUser"
    );
}

#[tokio::test]
async fn ask_mode_queues_the_first_turn_then_loads_work_instructions_after_matching_reply() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "WORK_GUIDE_DONE");
    let current_dir = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        PathBuf::from(&session.current_dir)
    };
    std::fs::write(
        current_dir.join("AGENTS.md"),
        "Use the workspace-specific verification rule.",
    )
    .unwrap();
    let mut wire_events = state.events.subscribe();

    submit_turn(&state, &session_id, "continue the task".to_string()).unwrap();

    let request_event = drain_wire_events(&mut wire_events)
        .into_iter()
        .find_map(|event| match event {
            WireEvent::CoreTopic { event, .. }
                if event["topic"]["name"] == CORE_TOPIC_WORK_INSTRUCTION_LOAD =>
            {
                Some(event)
            }
            _ => None,
        })
        .expect("ask mode must publish a work-instruction request");
    let request_id = request_event["payload"]["request_id"].as_str().unwrap();
    assert_eq!(request_event["state"]["name"], "waiting_user_with_timeout");
    assert!(state.sessions.lock().unwrap()[&session_id]
        .pending_work_instruction_turn
        .is_some());

    assert!(resolve_work_instruction_decision(
        &state,
        &session_id,
        Some(request_id),
        HostDecision::Accept,
    )
    .unwrap());
    assert!(session_context(&state, &session_id, &[])
        .unwrap()
        .unwrap()
        .contains("workspace-specific verification rule"));

    for _ in 0..200 {
        for (event_session_id, event_context_id, event_worker_id, event) in
            drain_worker_events(&state)
        {
            handle_scoped_worker_event(
                &state,
                &event_session_id,
                &event_context_id,
                &event_worker_id,
                event,
            );
        }
        if state.sessions.lock().unwrap()[&session_id]
            .messages
            .iter()
            .any(|message| message.text == "WORK_GUIDE_DONE")
        {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let session = &state.sessions.lock().unwrap()[&session_id];
    assert_eq!(session.work_instruction_allowed, Some(true));
    assert!(session.pending_work_instruction_turn.is_none());
    assert!(session
        .messages
        .iter()
        .any(|message| message.text == "WORK_GUIDE_DONE"));
}

#[tokio::test]
async fn ask_mode_rejects_a_mismatched_reply_without_releasing_the_pending_turn() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "MISMATCH_DONE");
    let current_dir = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        PathBuf::from(&session.current_dir)
    };
    std::fs::write(current_dir.join("AGENTS.md"), "Apply this guide.").unwrap();

    submit_turn(&state, &session_id, "continue the task".to_string()).unwrap();
    let error = resolve_work_instruction_decision(
        &state,
        &session_id,
        Some("wrong_request_id"),
        HostDecision::Accept,
    )
    .unwrap_err();

    assert_eq!(error, "topic_reply_request_id_mismatch");
    let sessions = state.sessions.lock().unwrap();
    assert!(sessions[&session_id]
        .pending_work_instruction_turn
        .is_some());
    assert_eq!(sessions[&session_id].work_instruction_allowed, None);
}

#[tokio::test]
async fn ask_mode_decline_continues_the_turn_without_loading_work_instructions() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "DECLINE_DONE");
    let current_dir = {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Ask;
        PathBuf::from(&session.current_dir)
    };
    std::fs::write(current_dir.join("AGENTS.md"), "MUST_NOT_REACH_MODEL").unwrap();

    submit_turn(&state, &session_id, "continue the task".to_string()).unwrap();
    let request_id = state.sessions.lock().unwrap()[&session_id]
        .pending_work_instruction_turn
        .as_ref()
        .unwrap()
        .request_id
        .clone();
    assert!(resolve_work_instruction_decision(
        &state,
        &session_id,
        Some(&request_id),
        HostDecision::Decline,
    )
    .unwrap());

    let sessions = state.sessions.lock().unwrap();
    assert_eq!(sessions[&session_id].work_instruction_allowed, Some(false));
    assert!(sessions[&session_id]
        .pending_work_instruction_turn
        .is_none());
    drop(sessions);
    let context = session_context(&state, &session_id, &[]).unwrap();
    let context = context.as_deref().unwrap_or("");
    assert!(!context.contains("host: local_web"));
    assert!(!context.contains("transport: websocket"));
    assert!(!context.contains("MUST_NOT_REACH_MODEL"));
}

#[cfg(unix)]
fn publish_web_test_tool(repo: &SessionToolRepo, name: &str, searchable: &str) -> ToolSummary {
    let draft = repo.create_draft().unwrap();
    std::fs::write(
        draft.join("README.md"),
        format!("# {name}\n\n`{name} <file>`\n"),
    )
    .unwrap();
    std::fs::write(
        draft.join("tool.sh"),
        format!("#!/bin/bash\nprintf '%s\\n' {searchable}\n"),
    )
    .unwrap();
    std::fs::write(
        draft.join(".timem-tool.json"),
        serde_json::json!({
            "name": name,
            "type": "debug",
            "language": "bash",
            "entrypoint": "tool.sh",
            "synopsis": format!("{name} <file>"),
            "self_test": {"args": ["--self-test"], "timeout_ms": 2000}
        })
        .to_string(),
    )
    .unwrap();
    repo.publish(&draft).unwrap().summary
}

#[cfg(unix)]
#[test]
fn toolrepo_commands_are_session_scoped() {
    let state = routing_test_state();
    let repo_a = session_tool_repo(&state, "session_a").unwrap();
    let tool = publish_web_test_tool(&repo_a, "trace-window-finder", "exclusive-search-marker");

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ToolRepoSearch {
            session_id: "session_a".into(),
            query: "exclusive-search-marker".into(),
            limit: Some(10),
        },
    )
    .unwrap()
    .unwrap();
    assert!(
        matches!(event, WireEvent::ToolRepoSearchResult { session_id, ref tools, .. } if session_id == "session_a" && tools[0].tool_id == tool.tool_id)
    );
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ToolRepoSearch {
            session_id: "session_b".into(),
            query: "exclusive-search-marker".into(),
            limit: Some(10),
        },
    )
    .unwrap()
    .unwrap();
    assert!(matches!(event, WireEvent::ToolRepoSearchResult { ref tools, .. } if tools.is_empty()));
}

#[cfg(unix)]
#[test]
fn toolrepo_detail_rename_and_future_prompt_hint_share_the_published_state() {
    let state = routing_test_state();
    let repo = session_tool_repo(&state, "session_a").unwrap();
    let tool = publish_web_test_tool(&repo, "json-log-filter", "needle-in-code");

    let detail = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ToolRepoDetail {
            session_id: "session_a".into(),
            tool_id: tool.tool_id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    assert!(
        matches!(detail, WireEvent::ToolRepoDetail { ref detail, .. } if detail.readme.contains("json-log-filter") && detail.files.iter().any(|file| file.path == "tool.sh"))
    );

    let renamed = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ToolRepoRename {
            session_id: "session_a".into(),
            tool_id: tool.tool_id,
            new_name: "structured-log-filter".into(),
        },
    )
    .unwrap()
    .unwrap();
    assert!(
        matches!(renamed, WireEvent::ToolRepoUpdated { ref tools, .. } if tools[0].name == "structured-log-filter")
    );
    let context = session_context(&state, "session_a", &[]).unwrap().unwrap();
    assert!(context.contains(repo.root().to_string_lossy().as_ref()));
    assert!(context.contains("semantic names"));
    assert!(context.contains("run the script's --help"));
    let other_context = session_context(&state, "session_b", &[]).unwrap();
    assert!(!other_context
        .as_deref()
        .unwrap_or("")
        .contains("Previously accumulated reusable scripts"));
}

#[test]
fn workspace_lock_error_identifies_owner_and_escape_routes() {
    let root = std::env::temp_dir().join(unique_web_id("workspace_lock_message"));
    std::fs::create_dir_all(&root).unwrap();
    let lock = agent_core::WorkspaceInstanceLock::acquire(&root, "timem-shell").unwrap();

    let message = friendly_workspace_instance_error(
        "workspace_already_in_use".to_string(),
        root.to_string_lossy().as_ref(),
    );
    assert!(message.contains("already open"));
    assert!(message.contains("actively locked"));
    assert!(message.contains(&format!("PID:  {}", std::process::id())));
    assert!(message.contains("Host: timem-shell"));
    assert!(message.contains("workspace-instance.lock"));
    assert!(message.contains("PID identity matches"));
    assert!(message.contains("--space /absolute/path/to/another-mem"));
    assert!(message.contains("Do not delete the lock file"));
    #[cfg(unix)]
    {
        assert!(message.contains(&format!("ps -fp {}", std::process::id())));
        assert!(message.contains(&format!("kill -TERM {}", std::process::id())));
        assert!(message.contains("lsof"));
    }
    #[cfg(windows)]
    {
        assert!(message.contains(&format!("tasklist /FI \"PID eq {}\"", std::process::id())));
        assert!(message.contains(&format!("taskkill /PID {} /T", std::process::id())));
    }

    drop(lock);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn workspace_lock_error_handles_unreadable_owner_metadata() {
    let root = std::env::temp_dir().join(unique_web_id("workspace_lock_unknown_owner"));
    std::fs::create_dir_all(root.join(".guard")).unwrap();
    std::fs::write(
        agent_core::WorkspaceInstanceLock::lock_path(&root),
        b"not-json",
    )
    .unwrap();

    let message = friendly_workspace_instance_error(
        "workspace_already_in_use".to_string(),
        root.to_string_lossy().as_ref(),
    );
    assert!(message.contains("PID:  unavailable"));
    assert!(message.contains("--space /absolute/path/to/another-mem"));
    #[cfg(unix)]
    assert!(message.contains("fuser -v"));

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn friendly_web_instance_error_replaces_in_use_with_actionable_message() {
    let data_dir = std::path::PathBuf::from("/tmp/timem_test_data");
    let msg =
        friendly_web_instance_error("web_instance_in_use".to_string(), &data_dir, ".test_mem");
    assert!(msg.contains("already running on this memory space"));
    assert!(msg.contains("/tmp/timem_test_data"));
    assert!(msg.contains(".test_mem"));
    assert!(msg.contains("--space"));
    assert!(msg.contains("/absolute/path/to/mem"));
    assert!(!msg.contains("web_instance_in_use"));
    let passthrough =
        friendly_web_instance_error("other_error".to_string(), &data_dir, ".test_mem");
    assert_eq!(passthrough, "other_error");
}

#[test]
fn web_instance_registration_updates_mem_and_removes_only_its_own_record() {
    let root = std::env::temp_dir().join(unique_web_id("web_instance_registry"));
    let registry = root.join("registry");
    let first_mem = root.join("first mem");
    let second_mem = root.join("second mem");
    let info = WebInstanceInfo {
        pid: 4242,
        launch_parent_pid: None,
        port: Some(18080),
        token: Some("must-not-enter-registry".to_string()),
        browser_url: Some("http://127.0.0.1:18080/".to_string()),
        public_access: false,
        started_at_ms: 123,
    };

    let mut registration = WebInstanceRegistration::publish(&registry, &first_mem, &info).unwrap();
    let path = registration.path().to_path_buf();
    let first: agent_core::WebInstanceRegistryRecord =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(first.memory_dir, first_mem);
    assert_eq!(first.registration_id, "4242-123");
    assert!(!String::from_utf8(std::fs::read(&path).unwrap())
        .unwrap()
        .contains("must-not-enter-registry"));

    registration.update_memory_dir(&second_mem).unwrap();
    let second: agent_core::WebInstanceRegistryRecord =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(second.memory_dir, second_mem);

    let replacement = agent_core::WebInstanceRegistryRecord {
        registration_id: "replacement".to_string(),
        memory_dir: root.join("replacement"),
        pid: 999,
        started_at_ms: 999,
    };
    agent_core::atomic_write_file(&path, &serde_json::to_vec(&replacement).unwrap()).unwrap();
    drop(registration);
    assert_eq!(
        serde_json::from_slice::<agent_core::WebInstanceRegistryRecord>(
            &std::fs::read(&path).unwrap()
        )
        .unwrap(),
        replacement
    );

    let owned = WebInstanceRegistration::publish(&registry, &first_mem, &info).unwrap();
    let owned_path = owned.path().to_path_buf();
    drop(owned);
    assert!(!owned_path.exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn existing_instance_is_rejected_with_pid_url_and_stop_command() {
    let path = std::env::temp_dir().join(unique_web_id("existing_instance_recovery"));
    let mut lease = WebInstanceLease::acquire(&path).unwrap();
    lease
        .publish(&WebInstanceInfo {
            pid: 4242,
            launch_parent_pid: None,
            port: Some(18080),
            token: None,
            browser_url: Some("http://127.0.0.1:18080/".to_string()),
            public_access: false,
            started_at_ms: 123,
        })
        .unwrap();

    let info = WebInstanceLease::read_info(&path).unwrap();
    let error = existing_web_instance_error(&info);
    assert!(error.contains("never reused"));
    assert!(error.contains("PID:  4242"));
    assert!(error.contains("http://127.0.0.1:18080/"));
    assert!(error.contains("--space"));
    assert!(!error.contains("--data-dir"));
    #[cfg(unix)]
    assert!(error.contains("kill -TERM 4242"));
    #[cfg(windows)]
    assert!(error.contains("taskkill /PID 4242 /T"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    drop(lease);
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn healthy_existing_instance_is_detected_without_taking_its_lease() {
    let path = std::env::temp_dir().join(unique_web_id("healthy_existing_instance"));
    let mut owner = WebInstanceLease::acquire(&path).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    owner
        .publish(&WebInstanceInfo {
            pid: 4242,
            launch_parent_pid: Some(std::process::id()),
            port: Some(port),
            token: None,
            browser_url: Some(format!("http://127.0.0.1:{port}/")),
            public_access: false,
            started_at_ms: 123,
        })
        .unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 1024];
        let size = socket.read(&mut request).await.unwrap();
        assert!(String::from_utf8_lossy(&request[..size]).starts_with("GET /api/health "));
        let body = format!(r#"{{"ok":true,"port":{port}}}"#);
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });

    let outcome = open_web_instance_after_handoff(
        &path,
        Duration::from_secs(1),
        Duration::from_millis(10),
        Duration::from_millis(250),
    )
    .await
    .unwrap();
    assert!(matches!(
        outcome,
        WebInstanceOpenOutcome::Existing(ref info) if info.pid == 4242
    ));
    server.await.unwrap();
    assert_eq!(
        WebInstanceLease::acquire(&path).unwrap_err(),
        "web_instance_in_use"
    );

    drop(owner);
    remove_web_instance_files(&path);
}

#[cfg(unix)]
#[tokio::test]
async fn healthy_host_with_dead_launcher_is_not_reused_during_shutdown_handoff() {
    let path = std::env::temp_dir().join(unique_web_id("dead_launcher_handoff"));
    let mut owner = WebInstanceLease::acquire(&path).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    owner
        .publish(&WebInstanceInfo {
            pid: 4242,
            launch_parent_pid: Some(i32::MAX as u32),
            port: Some(port),
            token: None,
            browser_url: Some(format!("http://127.0.0.1:{port}/")),
            public_access: false,
            started_at_ms: 123,
        })
        .unwrap();

    let accepted = Arc::new(AtomicUsize::new(0));
    let accepted_for_server = Arc::clone(&accepted);
    let server = tokio::spawn(async move {
        if let Ok(Ok((_socket, _))) = timeout(Duration::from_millis(200), listener.accept()).await {
            accepted_for_server.fetch_add(1, Ordering::SeqCst);
        }
    });
    let release = tokio::spawn(async move {
        sleep(Duration::from_millis(80)).await;
        drop(owner);
    });

    let outcome = open_web_instance_after_handoff(
        &path,
        Duration::from_secs(1),
        Duration::from_millis(10),
        Duration::from_millis(100),
    )
    .await
    .unwrap();

    let WebInstanceOpenOutcome::Owned(new_owner) = outcome else {
        panic!("a Host whose launcher exited must not be reused");
    };
    release.await.unwrap();
    server.await.unwrap();
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        0,
        "launcher death must be checked before probing the dying Host"
    );

    drop(new_owner);
    remove_web_instance_files(&path);
}

#[tokio::test]
async fn startup_waits_for_exiting_instance_then_takes_over_its_lease() {
    let path = std::env::temp_dir().join(unique_web_id("instance_handoff"));
    let owner = WebInstanceLease::acquire(&path).unwrap();

    let release = tokio::spawn(async move {
        sleep(Duration::from_millis(80)).await;
        drop(owner);
    });
    let outcome = open_web_instance_after_handoff(
        &path,
        Duration::from_secs(1),
        Duration::from_millis(10),
        Duration::from_millis(20),
    )
    .await
    .unwrap();

    let WebInstanceOpenOutcome::Owned(new_owner) = outcome else {
        panic!("an inaccessible exiting instance must not be reported as reusable");
    };
    release.await.unwrap();
    assert_eq!(
        WebInstanceLease::acquire(&path).unwrap_err(),
        "web_instance_in_use"
    );
    drop(new_owner);
    remove_web_instance_files(&path);
}

#[tokio::test]
async fn inaccessible_instance_that_keeps_the_lock_fails_clearly() {
    let path = std::env::temp_dir().join(unique_web_id("inaccessible_instance"));
    let owner = WebInstanceLease::acquire(&path).unwrap();

    let error = match open_web_instance_after_handoff(
        &path,
        Duration::from_millis(80),
        Duration::from_millis(10),
        Duration::from_millis(10),
    )
    .await
    {
        Ok(_) => panic!("an inaccessible lock owner must not be treated as recovered"),
        Err(error) => error,
    };
    assert!(error.contains("still holding this workspace lock"));
    assert!(error.contains("not reachable"));
    assert!(!error.contains("web_instance_in_use"));

    drop(owner);
    remove_web_instance_files(&path);
}

fn remove_web_instance_files(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[test]
fn startup_resource_errors_are_actionable_instead_of_internal_codes() {
    let data_dir = std::path::PathBuf::from("/tmp/timem_test_data");
    let locked =
        friendly_memory_space_error("mem_guard_timeout".to_string(), &data_dir, ".test_mem");
    assert!(locked.contains("locked by another running operation"));
    assert!(locked.contains("automatically recovers locks"));
    assert!(locked.contains("cargo run -p timem -- --space"));
    assert!(!locked.contains("mem_guard_timeout"));

    let requested = friendly_bind_error("requested_port_unavailable".to_string(), Some(18080));
    assert!(requested.contains("Port 18080"));
    assert!(requested.contains("cargo run -p timem"));
    assert!(!requested.contains("requested_port_unavailable"));

    let exhausted = friendly_bind_error(
        format!("no_available_port_in_range:{PORT_START}..={PORT_END}"),
        None,
    );
    assert!(exhausted.contains("local web port"));
    assert!(exhausted.contains("firewall or sandbox"));
    assert!(!exhausted.contains("no_available_port_in_range"));
}

#[test]
fn saving_model_endpoints_writes_self_describing_readme_once() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_readme"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    let readme = model_endpoints_readme_path(&memory_dir);

    {
        let mem = state.mem.lock().unwrap();
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
    }
    let first = std::fs::read_to_string(&readme).expect("readme written on save");
    assert!(first.contains("model_endpoints.json"));
    assert!(first.contains("api_protocol"));
    assert!(first.contains("Authorization: Bearer"));
    assert!(first.contains("x-api-key"));

    std::fs::write(&readme, "user edited note").unwrap();
    {
        let mem = state.mem.lock().unwrap();
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
    }
    let second = std::fs::read_to_string(&readme).unwrap();
    assert_eq!(second, "user edited note");

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_import_scans_codex_and_claude_directories() {
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_import_scan"));
    let codex_dir = root.join("codex");
    let claude_dir = root.join("claude");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        codex_dir.join("config.toml"),
        r#"
model = "gpt-5-codex"
model_provider = "openrouter"
model_reasoning_effort = "medium"

[model_providers.openrouter]
name = "OpenRouter"
base_url = "https://openrouter.ai/api/v1"
env_key = "TIMEM_TEST_OPENROUTER_KEY"
env_http_headers = { "X-Tenant" = "TIMEM_TEST_TENANT" }
wire_api = "chat"

[model_providers.ollama]
name = "Ollama"
base_url = "http://127.0.0.1:11434/v1"
wire_api = "chat"

[model_providers.inline]
name = "Inline"
base_url = "https://inline.example.test/v1"
experimental_bearer_token = "inline-provider-secret"
wire_api = "responses"

[model_providers.zai]
name = "ZAI"
base_url = "https://zai.example.test/v1"
experimental_bearer_token = "zai-provider-secret"
wire_api = "responses"

[model_providers.ept-portal]
name = "EptPortal"
base_url = "https://ept-portal.example.test/v1"
env_key = "TIMEM_TEST_PORTAL_KEY"
wire_api = "responses"

[profiles.fast]
model = "gpt-5-mini"
model_provider = "openrouter"
model_reasoning_effort = "high"

[profiles.legacy]
model = "old-model"
model_provider = "legacy-gateway"

[model_providers.legacy-gateway]
name = "Legacy"
base_url = "https://legacy.example.test/v1"
wire_api = "weird"
"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("glm.config.toml"),
        r#"
model_provider = "zai"
model = "glm-5.3"
model_reasoning_effort = "high"
"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("portal.config.toml"),
        r#"
model_provider = "ept-portal"
model = "andes-glm-5.x-auto"
model_reasoning_effort = "high"
"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("inline.config.toml"),
        r#"
model_provider = "inline"
model = "inline-model"
model_reasoning_effort = "medium"
"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("auth.json"),
        r#"{"OPENAI_API_KEY":"codex-auth-key"}"#,
    )
    .unwrap();
    std::fs::write(
        claude_dir.join("settings.json"),
        r#"{"model":"sonnet","env":{"ANTHROPIC_BASE_URL":"https://gateway.example.test"}}"#,
    )
    .unwrap();
    std::fs::write(
        claude_dir.join("settings.local.json"),
        r#"{"env":{"ANTHROPIC_MODEL":"claude-sonnet-4-5","ANTHROPIC_AUTH_TOKEN":"claude-secret-key"}}"#,
    )
    .unwrap();
    std::env::set_var("TIMEM_TEST_OPENROUTER_KEY", "openrouter-secret-key");
    std::env::set_var("TIMEM_TEST_TENANT", "tenant-one");
    std::env::set_var("TIMEM_TEST_PORTAL_KEY", "portal-secret-key");

    let scan = scan_model_endpoint_imports(
        Some(codex_dir.to_str().unwrap()),
        Some(claude_dir.to_str().unwrap()),
    )
    .unwrap();
    std::env::remove_var("TIMEM_TEST_OPENROUTER_KEY");
    std::env::remove_var("TIMEM_TEST_TENANT");
    std::env::remove_var("TIMEM_TEST_TENANT");
    std::env::remove_var("TIMEM_TEST_PORTAL_KEY");
    assert_eq!(scan.candidates.len(), 6);
    let openrouter = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "OpenRouter")
        .unwrap();
    assert_eq!(openrouter.source, "codex");
    assert_eq!(openrouter.model, "gpt-5-codex");
    assert_eq!(openrouter.api_protocol, "openai-compatible");
    assert!(openrouter.stream);
    assert_eq!(openrouter.api_key, "openrouter-secret-key");
    assert_eq!(openrouter.reasoning_effort.as_deref(), Some("medium"));
    assert_eq!(
        openrouter.http_headers.get("X-Tenant").map(String::as_str),
        Some("tenant-one")
    );
    let fast = scan
        .candidates
        .iter()
        .find(|candidate| candidate.model == "gpt-5-mini")
        .unwrap();
    assert_eq!(fast.name, "OpenRouter");
    assert_eq!(fast.reasoning_effort.as_deref(), Some("high"));
    let zai = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "ZAI")
        .unwrap();
    assert_eq!(zai.model, "glm-5.3");
    assert_eq!(zai.reasoning_effort.as_deref(), Some("high"));
    let portal = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "EptPortal")
        .unwrap();
    assert_eq!(portal.model, "andes-glm-5.x-auto");
    assert_eq!(portal.api_key, "portal-secret-key");
    let inline = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "Inline")
        .unwrap();
    assert_eq!(inline.model, "inline-model");
    assert_eq!(inline.api_key, "inline-provider-secret");
    assert_eq!(inline.reasoning_effort.as_deref(), Some("medium"));
    let claude = scan
        .candidates
        .iter()
        .find(|candidate| candidate.source == "claude")
        .unwrap();
    assert_eq!(claude.name, "Claude Code");
    assert_eq!(claude.model, "claude-sonnet-4-5");
    assert_eq!(claude.base_url, "https://gateway.example.test");
    assert_eq!(claude.api_protocol, "anthropic");
    assert_eq!(claude.api_key, "claude-secret-key");
    assert_eq!(claude.max_llm_input_tokens, 200_000);
    assert!(scan
        .issues
        .iter()
        .any(|issue| issue.starts_with("codex_provider_wire_api_unsupported:legacy-gateway")));
    assert!(scan
        .issues
        .iter()
        .any(|issue| issue == "codex_provider_model_missing:ollama"));
    let reports: Vec<ModelEndpointImportCandidateReport> = scan
        .candidates
        .iter()
        .map(ModelEndpointImportCandidateReport::from)
        .collect();
    let serialized = serde_json::to_string(&reports).unwrap();
    assert!(serialized.contains("api_key_configured"));
    assert!(!serialized.contains("openrouter-secret-key"));
    assert!(!serialized.contains("inline-provider-secret"));
    assert!(!serialized.contains("zai-provider-secret"));
    assert!(!serialized.contains("portal-secret-key"));
    assert!(!serialized.contains("claude-secret-key"));
    assert!(!serialized.contains("codex-auth-key"));

    let missing = scan_model_endpoint_imports(
        Some(root.join("missing-codex").to_str().unwrap()),
        Some(root.join("missing-claude").to_str().unwrap()),
    )
    .unwrap();
    assert!(missing.candidates.is_empty());
    assert!(missing
        .issues
        .iter()
        .any(|issue| issue.starts_with("codex_config_read_failed")));
    assert!(missing
        .issues
        .iter()
        .any(|issue| issue == "claude_settings_missing"));
    assert_eq!(
        scan_model_endpoint_imports(Some("  "), None).unwrap_err(),
        "model_endpoint_import_directory_empty"
    );
    assert_eq!(
        scan_model_endpoint_imports(Some("~other-user/.codex"), None).unwrap_err(),
        "model_endpoint_import_home_user_unsupported"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_import_resolves_ept_portal_token_for_ept_portal() {
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_import_ept"));
    let codex_dir = root.join(".codex");
    let ept_dir = root.join(".config").join("ept");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::create_dir_all(&ept_dir).unwrap();
    std::fs::write(
        codex_dir.join("config.toml"),
        r#"
model = "glm-5.3"
model_provider = "zai"

[model_providers.zai]
name = "ZAI"
base_url = "https://zai.example.test/v1"
experimental_bearer_token = "zai-secret-key"
wire_api = "responses"

[model_providers.ept-portal]
name = "EptPortal"
base_url = "https://ept-portal.example.test/v1"
env_key = "EPT_PORTAL_TOKEN"
wire_api = "responses"
"#,
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("portal.config.toml"),
        r#"
model_provider = "ept-portal"
model = "andes-glm-5.x-auto"
model_reasoning_effort = "high"
"#,
    )
    .unwrap();
    std::fs::write(
        ept_dir.join("auth_session.json"),
        r#"{"access_token":"not-the-codex-key","portal_token":"ept-portal-token"}"#,
    )
    .unwrap();

    let previous_key = std::env::var("EPT_PORTAL_TOKEN").ok();
    std::env::remove_var("EPT_PORTAL_TOKEN");
    let valid_scanned = scan_model_endpoint_imports(Some(codex_dir.to_str().unwrap()), None);
    std::fs::write(ept_dir.join("auth_session.json"), r#"{"portal_token":""}"#).unwrap();
    let missing_token_scanned =
        scan_model_endpoint_imports(Some(codex_dir.to_str().unwrap()), None);
    if let Some(key) = previous_key {
        std::env::set_var("EPT_PORTAL_TOKEN", key);
    }
    let scan = valid_scanned.expect("valid EPT auth session scan");
    let missing_token_scan = missing_token_scanned.expect("EPT auth session scan");
    let portal = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "EptPortal")
        .expect("EptPortal profile overlay candidate");
    assert_eq!(portal.model, "andes-glm-5.x-auto");
    assert_eq!(portal.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(portal.api_key, "ept-portal-token");
    let report = ModelEndpointImportCandidateReport::from(portal);
    assert!(report.api_key_configured);
    let serialized = serde_json::to_string(&report).unwrap();
    assert!(!serialized.contains("ept-portal-token"));
    assert!(!serialized.contains("not-the-codex-key"));

    let scan = missing_token_scan;
    let portal = scan
        .candidates
        .iter()
        .find(|candidate| candidate.name == "EptPortal")
        .unwrap();
    assert_eq!(portal.api_key, "");
    assert!(scan
        .issues
        .iter()
        .any(|issue| issue == "codex_ept_auth_token_missing"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_import_maps_reasoning_and_vendor_request_fields() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_import_fields"));
    set_test_mem(&state, root.clone(), ".test_mem");
    std::fs::create_dir_all(root.join("codex")).unwrap();
    std::fs::create_dir_all(root.join("claude")).unwrap();
    std::fs::write(
        root.join("codex").join("config.toml"),
        r#"
model = "glm-5.3"
model_provider = "zai"
model_reasoning_effort = "high"
disable_response_storage = true
model_verbosity = "medium"

[model_providers.zai]
name = "ZAI"
base_url = "https://open.bigmodel.cn/api/v1"
wire_api = "responses"
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("claude").join("settings.json"),
        r#"{
            "model": "claude-sonnet-4-5",
            "effortLevel": "high",
            "env": {
                "MAX_THINKING_TOKENS": "16000",
                "ANTHROPIC_CUSTOM_HEADERS": "X-Tenant: tenant-one\nX-Region: cn"
            }
        }"#,
    )
    .unwrap();

    let scanned = scan_model_endpoint_imports(
        Some(root.join("codex").to_str().unwrap()),
        Some(root.join("claude").to_str().unwrap()),
    )
    .unwrap();
    let codex = scanned
        .candidates
        .iter()
        .find(|candidate| candidate.source == "codex")
        .unwrap();
    assert_eq!(codex.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(
        codex.request_fields.get("store"),
        Some(&serde_json::json!(false))
    );
    assert_eq!(
        codex.request_fields.get("text"),
        Some(&serde_json::json!({"verbosity": "medium"}))
    );
    let claude = scanned
        .candidates
        .iter()
        .find(|candidate| candidate.source == "claude")
        .unwrap();
    assert_eq!(claude.reasoning_effort, None);
    assert!(claude.request_fields.is_empty());
    assert_eq!(
        claude.http_headers.get("X-Tenant").map(String::as_str),
        Some("tenant-one")
    );
    assert!(scanned
        .issues
        .iter()
        .any(|issue| issue == "claude_effort_level_not_imported"));
    assert!(scanned
        .issues
        .iter()
        .any(|issue| issue == "claude_thinking_tokens_not_imported"));

    let codex_id = codex.id.clone();
    let claude_id = claude.id.clone();
    let codex_reasoning = codex.reasoning_effort.clone();
    *state.model_endpoint_imports.lock().unwrap() = scanned.candidates;
    assert_eq!(codex_reasoning.as_deref(), Some("high"));

    let endpoint_ids =
        import_model_endpoints(&state, &[codex_id.clone(), claude_id.clone()]).unwrap();
    assert_eq!(endpoint_ids.len(), 2);
    let mem = state.mem.lock().unwrap();
    let imported_codex = mem
        .model_endpoints
        .iter()
        .find(|endpoint| endpoint.name == "ZAI")
        .unwrap();
    assert_eq!(imported_codex.reasoning_effort.as_deref(), Some("high"));
    let imported_claude = mem
        .model_endpoints
        .iter()
        .find(|endpoint| endpoint.name == "Claude Code")
        .unwrap();
    assert_eq!(imported_claude.reasoning_effort, None);
    assert!(imported_claude.request_fields.is_empty());
    drop(mem);

    // Reasoning effort cannot be stored on an Anthropic endpoint directly.
    assert_eq!(
        normalize_model_endpoint_input(
            None,
            ModelEndpointInput {
                requirements: Default::default(),
                catalog_id: None,
                id: None,
                name: "Bad Claude".to_string(),
                model: "claude-sonnet-4-5".to_string(),
                api_protocol: "anthropic".to_string(),
                response_protocol: "xml".to_string(),
                base_url: "https://api.anthropic.com".to_string(),
                max_llm_input_tokens: 200_000,
                max_llm_output_tokens: 20_000,
                stream: false,
                api_key: None,
                reasoning_effort: Some("high".to_string()),
                function_calling: true,
                http_headers: Default::default(),
                request_fields: Default::default(),
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
            },
        )
        .unwrap_err(),
        "model_endpoint_reasoning_effort_requires_openai_protocol"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_import_scan_and_apply_round_trip() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_import_apply"));
    set_test_mem(&state, root.clone(), ".test_mem");
    std::fs::create_dir_all(root.join("claude")).unwrap();
    std::fs::write(
        root.join("claude").join("settings.json"),
        r#"{"env":{"ANTHROPIC_MODEL":"claude-sonnet-4-5","ANTHROPIC_AUTH_TOKEN":"claude-secret-key"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("claude").join("settings.local.json"),
        r#"{"env":{"ANTHROPIC_BASE_URL":"https://local-gateway.example.test"}}"#,
    )
    .unwrap();

    upsert_model_endpoint(
        &state,
        ModelEndpointInput {
            requirements: Default::default(),
            catalog_id: None,
            id: None,
            name: "Claude Code".to_string(),
            model: "existing-model".to_string(),
            api_protocol: "anthropic".to_string(),
            response_protocol: "xml".to_string(),
            base_url: "https://existing.example.test".to_string(),
            max_llm_input_tokens: 200_000,
            max_llm_output_tokens: 20_000,
            stream: false,
            api_key: Some("existing-secret".to_string()),
            http_headers: Default::default(),
            request_fields: Default::default(),
            allow_cross_origin_redirects: false,
            private_ca_pem: None,
            reasoning_effort: None,
            function_calling: true,
        },
    )
    .unwrap();

    let scanned = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointImportScan {
            codex_dir: None,
            claude_dir: Some(root.join("claude").to_str().unwrap().to_string()),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::ModelEndpointImportScanned { candidates, issues } = scanned else {
        panic!("scan must return the redacted candidate preview");
    };
    assert!(issues.is_empty());
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].api_key_configured);
    let serialized = serde_json::to_string(&candidates).unwrap();
    assert!(!serialized.contains("claude-secret-key"));

    let applied = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointImportApply {
            candidate_ids: vec![candidates[0].id.clone()],
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::ModelEndpointsUpdated { endpoints } = applied else {
        panic!("apply must publish the authoritative endpoint list");
    };
    assert_eq!(endpoints.len(), 2);
    let imported = endpoints
        .iter()
        .find(|endpoint| endpoint.name == "Claude Code 2")
        .expect("import deduplicates against the existing endpoint name");
    assert_eq!(imported.model, "claude-sonnet-4-5");
    assert_eq!(imported.base_url, "https://local-gateway.example.test");
    assert!(imported.api_key_configured);
    assert_eq!(
        model_endpoint_secrets(&state, &imported.id)
            .unwrap()
            .api_key,
        "claude-secret-key"
    );

    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointImportScan {
                codex_dir: Some("  ".to_string()),
                claude_dir: None,
            },
        )
        .unwrap_err(),
        "model_endpoint_import_directory_required"
    );

    // Applied candidates are consumed; reusing the id fails closed.
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointImportApply {
                candidate_ids: vec![candidates[0].id.clone()],
            },
        )
        .unwrap_err(),
        format!(
            "model_endpoint_import_candidate_not_found:{}",
            candidates[0].id
        )
    );
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointImportApply {
                candidate_ids: Vec::new(),
            },
        )
        .unwrap_err(),
        "model_endpoint_import_selection_empty"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_delete_many_is_atomic_and_bounded() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_delete_many"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let endpoint = |id: &str, name: &str| ModelEndpointConfig {
        requirements: Default::default(),
        catalog_id: None,
        id: id.to_string(),
        name: name.to_string(),
        model: format!("{name}-model"),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: format!("https://{id}.example.test/v1"),
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 10_000,
        stream: false,
        allow_cross_origin_redirects: false,
        private_ca_pem: String::new(),
        api_key: format!("secret-{id}"),
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        capability_probe: None,
        function_calling: true,
    };
    let endpoints = vec![
        endpoint("endpoint-one", "One"),
        endpoint("endpoint-two", "Two"),
        endpoint("endpoint-three", "Three"),
    ];
    let memory_dir = {
        let mut mem = state.mem.lock().unwrap();
        mem.model_endpoints = endpoints;
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
        mem.layout.memory_dir()
    };

    let result = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointDeleteMany {
            endpoint_ids: vec!["endpoint-one".to_string(), "endpoint-three".to_string()],
        },
    )
    .unwrap();
    let WireEvent::ModelEndpointsUpdated { endpoints } = result.unwrap() else {
        panic!("batch delete must return the authoritative endpoint list");
    };
    assert_eq!(
        endpoints
            .iter()
            .map(|endpoint| endpoint.id.as_str())
            .collect::<Vec<_>>(),
        ["endpoint-two"]
    );
    assert_eq!(
        load_model_endpoints_resilient(&memory_dir)
            .unwrap()
            .iter()
            .map(|endpoint| endpoint.id.clone())
            .collect::<Vec<_>>(),
        ["endpoint-two"]
    );

    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointDeleteMany {
                endpoint_ids: Vec::new(),
            },
        )
        .unwrap_err(),
        "model_endpoint_delete_selection_invalid"
    );
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointDeleteMany {
                endpoint_ids: vec!["endpoint-two".to_string(), "endpoint-two".to_string(),],
            },
        )
        .unwrap_err(),
        "model_endpoint_delete_selection_invalid"
    );
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointDeleteMany {
                endpoint_ids: vec!["endpoint-two".to_string(), "missing".to_string(),],
            },
        )
        .unwrap_err(),
        "model_endpoint_not_found"
    );
    let too_many_ids = (0..=MAX_MODEL_ENDPOINT_DELETE_IDS)
        .map(|index| format!("endpoint-{index}"))
        .collect::<Vec<_>>();
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointDeleteMany {
                endpoint_ids: too_many_ids,
            },
        )
        .unwrap_err(),
        "model_endpoint_delete_selection_invalid"
    );
    assert_eq!(
        load_model_endpoints_resilient(&memory_dir)
            .unwrap()
            .iter()
            .map(|endpoint| endpoint.id.clone())
            .collect::<Vec<_>>(),
        ["endpoint-two"]
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "manual endpoint scale/concurrency performance profile"]
fn model_endpoint_scale_and_concurrency_performance_profile() {
    fn percentile(mut samples: Vec<std::time::Duration>, percentile: usize) -> std::time::Duration {
        samples.sort_unstable();
        samples[(samples.len() - 1) * percentile / 100]
    }

    fn endpoint(index: usize) -> ModelEndpointConfig {
        ModelEndpointConfig {
            requirements: Default::default(),
            catalog_id: None,
            id: format!("endpoint-{index:05}"),
            name: format!("Endpoint {index:05}"),
            model: "gpt-4.1-mini".to_string(),
            api_protocol: "openai-compatible".to_string(),
            response_protocol: "xml".to_string(),
            base_url: format!("https://api-{index:05}.example.test/v1"),
            max_llm_input_tokens: 100_000,
            max_llm_output_tokens: 10_000,
            stream: false,
            allow_cross_origin_redirects: false,
            private_ca_pem: String::new(),
            api_key: format!("secret-{index:05}"),
            http_headers: Default::default(),
            request_fields: Default::default(),
            reasoning_effort: None,
            capability_probe: None,
            function_calling: true,
        }
    }

    for count in [100usize, 1_000, 5_000] {
        let state = routing_test_state();
        let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_perf"));
        set_test_mem(&state, root.clone(), ".test_mem");
        {
            let mut mem = state.mem.lock().unwrap();
            mem.model_endpoints = (0..count).map(endpoint).collect();
            save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
        }
        let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
        let file_bytes = std::fs::metadata(model_endpoints_path(&memory_dir))
            .unwrap()
            .len();

        let reports = model_endpoint_reports(&state).unwrap();
        assert_eq!(reports.len(), count);
        let report_json_bytes = serde_json::to_vec(&reports).unwrap().len();
        let report_samples = (0..25)
            .map(|_| {
                let started = std::time::Instant::now();
                let reports = model_endpoint_reports(&state).unwrap();
                assert_eq!(reports.len(), count);
                started.elapsed()
            })
            .collect::<Vec<_>>();
        let secret_samples = (0..25)
            .map(|_| {
                let started = std::time::Instant::now();
                assert_eq!(
                    model_endpoint_secrets(&state, &format!("endpoint-{:05}", count - 1))
                        .unwrap()
                        .api_key,
                    format!("secret-{:05}", count - 1)
                );
                started.elapsed()
            })
            .collect::<Vec<_>>();

        let update_started = std::time::Instant::now();
        upsert_model_endpoint(
            &state,
            ModelEndpointInput {
                requirements: Default::default(),
                catalog_id: None,
                id: Some(format!("endpoint-{:05}", count - 1)),
                name: format!("Endpoint {:05} renamed", count - 1),
                model: "gpt-4.1".to_string(),
                api_protocol: "openai-compatible".to_string(),
                response_protocol: "json".to_string(),
                base_url: "https://updated.example.test/v1".to_string(),
                max_llm_input_tokens: 100_000,
                max_llm_output_tokens: 10_000,
                stream: true,
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
                api_key: None,
                http_headers: BTreeMap::from([
                    ("Authorization".to_string(), "****".to_string()),
                    ("X-Tenant".to_string(), "****".to_string()),
                ]),
                request_fields: Default::default(),
                reasoning_effort: None,
                function_calling: true,
            },
        )
        .unwrap();
        let update_elapsed = update_started.elapsed();

        let reload_started = std::time::Instant::now();
        assert_eq!(
            load_model_endpoints_resilient(&memory_dir).unwrap().len(),
            count
        );
        let reload_elapsed = reload_started.elapsed();

        eprintln!(
            "endpoint_perf count={count} file_bytes={file_bytes} report_json_bytes={report_json_bytes} reports_p50_us={} reports_p95_us={} secret_p50_us={} secret_p95_us={} update_fsync_us={} reload_us={}",
            percentile(report_samples.clone(), 50).as_micros(),
            percentile(report_samples, 95).as_micros(),
            percentile(secret_samples.clone(), 50).as_micros(),
            percentile(secret_samples, 95).as_micros(),
            update_elapsed.as_micros(),
            reload_elapsed.as_micros(),
        );
        let _ = std::fs::remove_dir_all(root);
    }

    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_concurrency_perf"));
    set_test_mem(&state, root.clone(), ".test_mem");
    {
        let mut mem = state.mem.lock().unwrap();
        mem.model_endpoints = (0..1_000).map(endpoint).collect();
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
    }
    let started = std::time::Instant::now();
    let threads = (0..16)
        .map(|index| {
            let state = state.clone();
            std::thread::spawn(move || {
                upsert_model_endpoint(
                    &state,
                    ModelEndpointInput {
                        requirements: Default::default(),
                        catalog_id: None,
                        id: Some(format!("endpoint-{index:05}")),
                        name: format!("Concurrent {index:05}"),
                        model: "gpt-4.1-mini".to_string(),
                        api_protocol: "openai-compatible".to_string(),
                        response_protocol: "xml".to_string(),
                        base_url: format!("https://concurrent-{index}.example.test/v1"),
                        max_llm_input_tokens: 100_000,
                        max_llm_output_tokens: 10_000,
                        stream: false,
                        allow_cross_origin_redirects: false,
                        private_ca_pem: None,
                        api_key: None,
                        http_headers: Default::default(),
                        request_fields: Default::default(),
                        reasoning_effort: None,
                        function_calling: true,
                    },
                )
                .unwrap();
            })
        })
        .collect::<Vec<_>>();
    for thread in threads {
        thread.join().unwrap();
    }
    let elapsed = started.elapsed();
    eprintln!(
        "endpoint_perf concurrent_updates=16 list_count=1000 total_us={} mean_us={}",
        elapsed.as_micros(),
        elapsed.as_micros() / 16
    );
    assert_eq!(model_endpoint_reports(&state).unwrap().len(), 1_000);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn legacy_model_endpoints_load_with_default_token_limits() {
    let root = std::env::temp_dir().join(unique_web_id("timem_web_legacy_model_endpoint"));
    let memory_dir = root.join("memory");
    std::fs::create_dir_all(&memory_dir).unwrap();
    std::fs::write(
        model_endpoints_path(&memory_dir),
        r#"[{"id":"legacy","name":"Legacy","model":"gpt","api_protocol":"openai-compatible","response_protocol":"xml","base_url":"https://api.example.test/v1","api_key":""}]"#,
    )
    .unwrap();

    let endpoints = load_model_endpoints_resilient(&memory_dir).unwrap();
    assert!(endpoints[0].catalog_id.is_none());
    assert_eq!(endpoints[0].max_llm_input_tokens, 100_000);
    assert_eq!(endpoints[0].max_llm_output_tokens, 10_000);
    assert!(!endpoints[0].stream);
    assert!(!endpoints[0].allow_cross_origin_redirects);
    assert!(endpoints[0].private_ca_pem.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_headers_accept_safe_special_values_and_reject_injection() {
    let valid = BTreeMap::from([
        (
            "X-Signature_1".to_string(),
            "quoted=\"yes\"; path=C:\\tmp; city=东京".to_string(),
        ),
        ("X-Api.Key".to_string(), "a+b/c==".to_string()),
    ]);
    assert_eq!(agent_core::validate_model_http_headers(&valid), Ok(()));
    assert!(agent_core::validate_model_http_headers(&BTreeMap::from([(
        "Bad Header".to_string(),
        "value".to_string()
    )]))
    .is_err());
    assert!(agent_core::validate_model_http_headers(&BTreeMap::from([(
        "X-Test".to_string(),
        "ok\r\nInjected: yes".to_string()
    )]))
    .is_err());
    assert!(agent_core::validate_model_http_headers(&BTreeMap::from([(
        "X-Test".to_string(),
        "bad\0value".to_string()
    )]))
    .is_err());
}

#[test]
fn model_endpoint_rejects_token_limits_outside_supported_lists() {
    let zero_input = ModelEndpointInput {
        requirements: Default::default(),
        catalog_id: None,
        id: None,
        name: "Invalid input".to_string(),
        model: "gpt".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://api.example.test/v1".to_string(),
        max_llm_input_tokens: 0,
        max_llm_output_tokens: 10_000,
        stream: false,
        allow_cross_origin_redirects: false,
        private_ca_pem: None,
        api_key: None,
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        function_calling: true,
    };
    assert_eq!(
        normalize_model_endpoint_input(None, zero_input).unwrap_err(),
        "invalid_model_endpoint_max_input_tokens"
    );

    let custom_input = ModelEndpointInput {
        requirements: Default::default(),
        catalog_id: None,
        id: None,
        name: "Custom window".to_string(),
        model: "gpt".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://api.example.test/v1".to_string(),
        max_llm_input_tokens: 300_000,
        max_llm_output_tokens: 10_000,
        stream: false,
        allow_cross_origin_redirects: false,
        private_ca_pem: None,
        api_key: None,
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        function_calling: true,
    };
    assert!(normalize_model_endpoint_input(None, custom_input).is_ok());

    let invalid_output = ModelEndpointInput {
        requirements: Default::default(),
        catalog_id: None,
        id: None,
        name: "Invalid output".to_string(),
        model: "gpt".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://api.example.test/v1".to_string(),
        max_llm_input_tokens: 200_000,
        max_llm_output_tokens: 511,
        stream: false,
        allow_cross_origin_redirects: false,
        private_ca_pem: None,
        api_key: None,
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        function_calling: true,
    };
    assert_eq!(
        normalize_model_endpoint_input(None, invalid_output).unwrap_err(),
        "invalid_model_endpoint_max_output_tokens"
    );
}

#[test]
fn model_endpoint_rejects_invalid_private_ca_before_persisting() {
    let input = ModelEndpointInput {
        requirements: Default::default(),
        catalog_id: None,
        id: None,
        name: "Invalid private CA".to_string(),
        model: "gpt".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://api.example.test/v1".to_string(),
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 10_000,
        stream: false,
        allow_cross_origin_redirects: true,
        private_ca_pem: Some("not a PEM certificate".to_string()),
        api_key: None,
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        function_calling: true,
    };
    let error = normalize_model_endpoint_input(None, input).unwrap_err();
    assert!(
        error.starts_with("invalid_model_endpoint_private_ca:model_tls_error:"),
        "{error}"
    );
}

#[test]
fn model_endpoint_stream_accepts_responses_but_not_anthropic() {
    let input = ModelEndpointInput {
        requirements: Default::default(),
        catalog_id: None,
        id: None,
        name: "Responses stream".to_string(),
        model: "gpt".to_string(),
        api_protocol: "openai-responses".to_string(),
        response_protocol: "json".to_string(),
        base_url: "https://api.example.test/v1".to_string(),
        max_llm_input_tokens: 200_000,
        max_llm_output_tokens: 20_000,
        stream: true,
        allow_cross_origin_redirects: false,
        private_ca_pem: None,
        api_key: None,
        http_headers: Default::default(),
        request_fields: Default::default(),
        reasoning_effort: None,
        function_calling: true,
    };
    assert!(
        normalize_model_endpoint_input(None, input.clone())
            .unwrap()
            .stream
    );
    let mut input = input;
    input.api_protocol = "anthropic".into();
    assert_eq!(
        normalize_model_endpoint_input(None, input).unwrap_err(),
        "model_endpoint_stream_requires_openai_compatible"
    );
}

struct EndpointRequestBoundaryModel {
    captured: Arc<Mutex<Vec<ModelServiceConfig>>>,
    entered: std::sync::mpsc::Sender<usize>,
    release: std::sync::mpsc::Receiver<()>,
    calls: usize,
    protocol_repair_calls: usize,
    rate_limited_models: Vec<String>,
}

impl ModelClient for EndpointRequestBoundaryModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.captured.lock().unwrap().push(config.clone());
        self.calls += 1;
        self.entered
            .send(self.calls)
            .map_err(|error| format!("endpoint_boundary_entered_send_failed:{error}"))?;
        self.release
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("endpoint_boundary_release_failed:{error}"))?;
        if self.rate_limited_models.contains(&config.model) {
            return Err("model_http_429: endpoint boundary rate limited".to_string());
        }
        let content = if self.calls <= self.protocol_repair_calls {
            "not protocol compliant".to_string()
        } else {
            confirmed_xml_response("<final_answer>request complete</final_answer>")
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: config.model.clone(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

fn endpoint_boundary_input(id: &str, effort: &str) -> ModelEndpointInput {
    let endpoint_b = id == "endpoint-boundary-b";
    ModelEndpointInput {
        catalog_id: None,
        requirements: agent_core::model_requirements::EndpointRequirements {
            version: 1,
            provider: None,
            allowed_reasoning: Some(if endpoint_b {
                vec!["low".to_string(), "high".to_string()]
            } else {
                vec!["medium".to_string(), "high".to_string()]
            }),
            adaptive_reasoning: Some(false),
            field_sources: Default::default(),
        },
        id: Some(id.to_string()),
        name: if endpoint_b {
            "Boundary B".to_string()
        } else {
            "Boundary A".to_string()
        },
        model: if endpoint_b {
            "boundary-model-b".to_string()
        } else {
            "boundary-model-a".to_string()
        },
        api_protocol: if endpoint_b {
            "openai-responses".to_string()
        } else {
            "openai-compatible".to_string()
        },
        response_protocol: "xml".to_string(),
        base_url: if endpoint_b {
            "https://boundary-b.example.test/v1".to_string()
        } else {
            "https://boundary-a.example.test/v1".to_string()
        },
        max_llm_input_tokens: if endpoint_b { 64_000 } else { 32_000 },
        max_llm_output_tokens: if endpoint_b { 8_000 } else { 4_000 },
        stream: endpoint_b,
        api_key: Some(if endpoint_b {
            "boundary-secret-b".to_string()
        } else {
            "boundary-secret-a".to_string()
        }),
        http_headers: BTreeMap::from([(
            "X-Boundary".to_string(),
            if endpoint_b { "b" } else { "a" }.to_string(),
        )]),
        request_fields: BTreeMap::from([(
            "route".to_string(),
            json!(if endpoint_b { "b" } else { "a" }),
        )]),
        allow_cross_origin_redirects: endpoint_b,
        private_ca_pem: None,
        reasoning_effort: Some(effort.to_string()),
        function_calling: true,
    }
}

fn register_endpoint_boundary_worker(
    state: &AppState,
    captured: Arc<Mutex<Vec<ModelServiceConfig>>>,
    entered: std::sync::mpsc::Sender<usize>,
    release: std::sync::mpsc::Receiver<()>,
    worker_dir: &Path,
) -> String {
    let session_id = unique_web_id("endpoint_boundary_session");
    let context_id = test_context_id(&session_id);
    std::fs::create_dir_all(worker_dir).unwrap();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        worker_dir,
    );
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            state.template.settings.lock().unwrap().config.clone(),
            CoreSessionWorkerWorkspace::new(
                worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("Endpoint boundary".to_string()),
            None,
            EndpointRequestBoundaryModel {
                captured,
                entered,
                release,
                calls: 0,
                protocol_repair_calls: 2,
                rate_limited_models: Vec::new(),
            },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, 0, "Endpoint boundary".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id.clone();
    session.active_context_id = context_id;
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    persist_web_session(state, &session_id).unwrap();
    session_id
}

fn drive_endpoint_boundary_turn_until_ready(state: &AppState, session_id: &str) {
    let started = Instant::now();
    loop {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(state) {
            handle_scoped_worker_event(state, &event_session_id, &context_id, &worker_id, event);
        }
        let ready = {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[session_id];
            session.pending_turn_id.is_none()
                && session.active_turn_id.is_none()
                && session.state == "ready"
                && session
                    .turns
                    .last()
                    .is_some_and(|turn| turn.state != "pending" && turn.state != "working")
        };
        if ready {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "endpoint boundary Turn did not finish"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn endpoint_edits_and_switches_apply_at_the_next_api_request_boundary() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_boundary"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );

    for endpoint in [
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    ] {
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointUpsert {
                endpoint: Box::new(endpoint),
            },
        )
        .unwrap();
    }
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointApply {
            session_id: session_id.clone(),
            endpoint_id: "endpoint-boundary-a".to_string(),
        },
    )
    .unwrap();

    // One Turn deliberately makes three protocol-repair requests. Changes made
    // while request N is in flight must affect request N+1, never request N.
    submit_turn(
        &state,
        &session_id,
        "three requests in one Turn".to_string(),
    )
    .unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    {
        let calls = captured.lock().unwrap();
        assert_eq!(calls[0].model, "boundary-model-a");
        assert_eq!(
            calls[0].openai_compatible.reasoning_effort.as_deref(),
            Some("medium")
        );
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointUpsert {
            endpoint: Box::new(endpoint_boundary_input("endpoint-boundary-a", "high")),
        },
    )
    .unwrap();
    assert_eq!(
        captured.lock().unwrap()[0]
            .openai_compatible
            .reasoning_effort
            .as_deref(),
        Some("medium")
    );
    release_tx.send(()).unwrap();

    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    {
        let calls = captured.lock().unwrap();
        let config = &calls[1];
        assert_eq!(config.model, "boundary-model-a");
        assert_eq!(config.base_url, "https://boundary-a.example.test/v1");
        assert_eq!(config.api_key, "boundary-secret-a");
        assert_eq!(
            config.http_headers.get("X-Boundary").map(String::as_str),
            Some("a")
        );
        assert_eq!(config.request_fields.get("route"), Some(&json!("a")));
        assert_eq!(
            config.openai_compatible.reasoning_effort.as_deref(),
            Some("high")
        );
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointApply {
            session_id: session_id.clone(),
            endpoint_id: "endpoint-boundary-b".to_string(),
        },
    )
    .unwrap();
    assert_eq!(captured.lock().unwrap()[1].model, "boundary-model-a");
    release_tx.send(()).unwrap();

    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    {
        let calls = captured.lock().unwrap();
        let config = &calls[2];
        assert_eq!(config.model, "boundary-model-b");
        assert_eq!(config.base_url, "https://boundary-b.example.test/v1");
        assert_eq!(config.api_protocol.label(), "openai-responses");
        assert_eq!(config.max_llm_input_tokens, 64_000);
        assert_eq!(config.max_llm_output_tokens, 8_000);
        assert!(config.openai_compatible.stream);
        assert_eq!(config.api_key, "boundary-secret-b");
        assert_eq!(
            config.http_headers.get("X-Boundary").map(String::as_str),
            Some("b")
        );
        assert_eq!(config.request_fields.get("route"), Some(&json!("b")));
        assert!(config.http_transport.allow_cross_origin_redirects);
        assert_eq!(
            config.openai_compatible.reasoning_effort.as_deref(),
            Some("low")
        );
        assert_eq!(
            config
                .openai_compatible
                .requirements
                .allowed_reasoning
                .as_deref(),
            Some(["low".to_string(), "high".to_string()].as_slice())
        );
    }
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_reasoning_effort_applies_at_the_next_api_request_without_mutating_endpoints() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_reasoning_boundary"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );

    for endpoint in [
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    ] {
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointUpsert {
                endpoint: Box::new(endpoint),
            },
        )
        .unwrap();
    }
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointApply {
            session_id: session_id.clone(),
            endpoint_id: "endpoint-boundary-a".to_string(),
        },
    )
    .unwrap();

    submit_turn(
        &state,
        &session_id,
        "change Session reasoning during one Turn".to_string(),
    )
    .unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    assert_eq!(
        captured.lock().unwrap()[0]
            .openai_compatible
            .reasoning_effort
            .as_deref(),
        Some("medium")
    );

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionReasoningEffortUpdate {
            session_id: session_id.clone(),
            reasoning_effort: "high".to_string(),
        },
    )
    .unwrap();
    assert_eq!(
        captured.lock().unwrap()[0]
            .openai_compatible
            .reasoning_effort
            .as_deref(),
        Some("medium"),
        "the in-flight request must retain its original config"
    );
    {
        let mem = state.mem.lock().unwrap();
        assert_eq!(
            mem.model_endpoints
                .iter()
                .find(|endpoint| endpoint.id == "endpoint-boundary-a")
                .unwrap()
                .reasoning_effort
                .as_deref(),
            Some("medium"),
            "Session selection must not rewrite endpoint A"
        );
    }
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SessionReasoningEffortUpdate {
                session_id: session_id.clone(),
                reasoning_effort: "low".to_string(),
            },
        )
        .unwrap_err(),
        "session_reasoning_effort_unsupported"
    );
    release_tx.send(()).unwrap();

    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    assert_eq!(
        captured.lock().unwrap()[1]
            .openai_compatible
            .reasoning_effort
            .as_deref(),
        Some("high"),
        "the next API request must use the Session selection"
    );
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointApply {
            session_id: session_id.clone(),
            endpoint_id: "endpoint-boundary-b".to_string(),
        },
    )
    .unwrap();
    release_tx.send(()).unwrap();

    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    {
        let calls = captured.lock().unwrap();
        assert_eq!(calls[2].model, "boundary-model-b");
        assert_eq!(
            calls[2].openai_compatible.reasoning_effort.as_deref(),
            Some("high"),
            "the Session selection must survive an endpoint switch when supported"
        );
    }
    {
        let mem = state.mem.lock().unwrap();
        assert_eq!(
            mem.model_endpoints
                .iter()
                .find(|endpoint| endpoint.id == "endpoint-boundary-b")
                .unwrap()
                .reasoning_effort
                .as_deref(),
            Some("low"),
            "Session selection must not rewrite endpoint B"
        );
    }
    let stored = current_session_store(&state)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.reasoning_effort_override.as_deref(), Some("high"));
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .runtime_profile
            .reasoning_effort
            .as_deref(),
        Some("high")
    );

    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn chain_standby_edits_and_cooldown_apply_at_the_next_api_request_boundary() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_chain_boundary"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    )
    .unwrap();
    apply_model_endpoint(&state, &session_id, "endpoint-boundary-a").unwrap();

    submit_turn(
        &state,
        &session_id,
        "change route during one Turn".to_string(),
    )
    .unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    state.model_endpoint_health.lock().unwrap().insert(
        "endpoint-boundary-a".to_string(),
        ModelEndpointHealthState {
            rate_limited_since_ms: Some(now_ms()),
            ..Default::default()
        },
    );
    apply_model_endpoint_chain(
        &state,
        &session_id,
        &[
            "endpoint-boundary-a".to_string(),
            "endpoint-boundary-b".to_string(),
        ],
    )
    .unwrap();
    let mut latest_b = endpoint_boundary_input("endpoint-boundary-b", "high");
    latest_b.base_url = "https://latest-b.example.test/v1".to_string();
    latest_b.max_llm_input_tokens = 91_000;
    latest_b.max_llm_output_tokens = 9_000;
    latest_b.api_key = Some("latest-secret-b".to_string());
    latest_b
        .http_headers
        .insert("X-Boundary".to_string(), "latest-b".to_string());
    latest_b
        .request_fields
        .insert("route".to_string(), json!("latest-b"));
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointUpsert {
            endpoint: Box::new(latest_b),
        },
    )
    .unwrap();
    assert_eq!(captured.lock().unwrap()[0].model, "boundary-model-a");
    release_tx.send(()).unwrap();

    // Both queued snapshots are coalesced; the immediately following API
    // request gets the latest complete B config rather than an intermediate one.
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    {
        let calls = captured.lock().unwrap();
        let config = &calls[1];
        assert_eq!(config.model, "boundary-model-b");
        assert_eq!(config.base_url, "https://latest-b.example.test/v1");
        assert_eq!(config.api_key, "latest-secret-b");
        assert_eq!(config.max_llm_input_tokens, 91_000);
        assert_eq!(config.max_llm_output_tokens, 9_000);
        assert_eq!(
            config.http_headers.get("X-Boundary").map(String::as_str),
            Some("latest-b")
        );
        assert_eq!(config.request_fields.get("route"), Some(&json!("latest-b")));
        assert_eq!(
            config.openai_compatible.reasoning_effort.as_deref(),
            Some("high")
        );
    }
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn clearing_chain_during_a_turn_restores_unbound_config_on_the_next_api_request() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_unbind_boundary"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );
    let unbound_config = state
        .template
        .session_settings(&BTreeMap::new())
        .unwrap()
        .config;
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    apply_model_endpoint(&state, &session_id, "endpoint-boundary-a").unwrap();

    submit_turn(&state, &session_id, "unbind during one Turn".to_string()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    apply_model_endpoint_chain(&state, &session_id, &[]).unwrap();
    assert_eq!(captured.lock().unwrap()[0].model, "boundary-model-a");
    release_tx.send(()).unwrap();

    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    assert_eq!(captured.lock().unwrap()[1], unbound_config);
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    assert_eq!(captured.lock().unwrap()[2], unbound_config);
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert!(session.runtime.active_model_endpoint_id.is_none());
        assert!(session.runtime_profile.active_model_endpoint_id.is_none());
        assert_eq!(session.runtime.settings.config, unbound_config);
    }

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn rate_limit_failover_projects_the_committed_current_endpoint() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_failover_projection"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    std::fs::create_dir_all(&worker_dir).unwrap();
    let session_id = unique_web_id("endpoint_failover_session");
    let context_id = test_context_id(&session_id);
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            state.template.settings.lock().unwrap().config.clone(),
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some("Endpoint failover".to_string()),
            None,
            EndpointRequestBoundaryModel {
                captured: Arc::clone(&captured),
                entered: entered_tx,
                release: release_rx,
                calls: 0,
                protocol_repair_calls: 0,
                rate_limited_models: vec!["boundary-model-a".to_string()],
            },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, 0, "Endpoint failover".to_string());
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id.clone();
    session.active_context_id = context_id;
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    persist_web_session(&state, &session_id).unwrap();
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    )
    .unwrap();
    apply_model_endpoint_chain(
        &state,
        &session_id,
        &[
            "endpoint-boundary-a".to_string(),
            "endpoint-boundary-b".to_string(),
        ],
    )
    .unwrap();

    submit_turn(&state, &session_id, "fail over A".to_string()).unwrap();
    // Three consecutive rate-limit strikes on the primary, then the ordered
    // chain hands control to the standby for the same formal round.
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 4);
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    let calls = captured.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|config| config.model.as_str())
            .collect::<Vec<_>>(),
        [
            "boundary-model-a",
            "boundary-model-a",
            "boundary-model-a",
            "boundary-model-b"
        ]
    );
    drop(calls);
    let session = &state.sessions.lock().unwrap()[&session_id];
    assert_eq!(
        session.runtime.model_endpoint_id.as_deref(),
        Some("endpoint-boundary-a")
    );
    assert_eq!(
        session.runtime_profile.model_endpoint_id.as_deref(),
        Some("endpoint-boundary-a")
    );
    assert_eq!(
        session.runtime_profile.active_model_endpoint_id.as_deref(),
        Some("endpoint-boundary-b")
    );

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn deleted_standby_endpoint_is_pruned_from_the_chain_and_route() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_chain_prune"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, _entered_rx) = std::sync::mpsc::channel();
    let (_release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );
    for endpoint in [
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    ] {
        upsert_model_endpoint(&state, endpoint).unwrap();
    }
    let chain = [
        "endpoint-boundary-a".to_string(),
        "endpoint-boundary-b".to_string(),
    ];
    apply_model_endpoint_chain(&state, &session_id, &chain).unwrap();
    delete_model_endpoints(&state, &["endpoint-boundary-b".to_string()]).unwrap();

    // The stored chain still references the deleted standby. Route building
    // must skip the vanished entry instead of failing the whole session.
    let session = state.sessions.lock().unwrap()[&session_id].clone();
    let route = worker_model_service_route_for_session(&state, &session).unwrap();
    assert!(route.failover.is_empty());

    // The submit path refreshes the bound chain: the stale id is pruned and
    // the surviving chain is persisted so the session self-heals.
    apply_model_endpoint_chain(&state, &session_id, &chain).unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session.runtime.model_endpoint_ids,
            vec!["endpoint-boundary-a".to_string()]
        );
        assert_eq!(
            session.runtime_profile.model_endpoint_ids,
            vec!["endpoint-boundary-a".to_string()]
        );
    }

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn endpoint_chain_apply_fails_closed_when_no_chain_endpoint_exists() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_chain_fail_closed"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, _entered_rx) = std::sync::mpsc::channel();
    let (_release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );
    upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    apply_model_endpoint_chain(&state, &session_id, &["endpoint-boundary-a".to_string()]).unwrap();

    assert_eq!(
        apply_model_endpoint_chain(
            &state,
            &session_id,
            &[
                "endpoint-missing-x".to_string(),
                "endpoint-missing-y".to_string()
            ],
        )
        .unwrap_err(),
        "model_endpoint_not_found"
    );
    // The failed apply must not touch the stored chain.
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .runtime
            .model_endpoint_ids,
        vec!["endpoint-boundary-a".to_string()]
    );

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn endpoint_auto_probe_waits_for_the_bounded_retry_interval() {
    let now = 1_800_000_000_000u128;
    let threshold = MODEL_ENDPOINT_AUTO_PROBE_AFTER.as_millis();
    let mut entry = ModelEndpointHealthState {
        rate_limited_since_ms: Some(now.saturating_sub(threshold + 1)),
        ..Default::default()
    };
    assert!(endpoint_due_for_auto_probe(&entry, now));

    // A probe that ended in a transport error minutes ago must not be retried
    // on every scan tick.
    entry.last_probe_ms = Some(now - 60_000);
    assert!(!endpoint_due_for_auto_probe(&entry, now));
    entry.last_probe_ms = Some(now.saturating_sub(threshold + 1));
    assert!(endpoint_due_for_auto_probe(&entry, now));

    entry.probing = true;
    assert!(!endpoint_due_for_auto_probe(&entry, now));

    let healthy = ModelEndpointHealthState::default();
    assert!(!endpoint_due_for_auto_probe(&healthy, now));
}

#[test]
fn probe_transport_error_keeps_cooldown_and_stamps_the_retry_anchor() {
    let state = routing_test_state();
    state.model_endpoint_health.lock().unwrap().insert(
        "endpoint-probe-error".to_string(),
        ModelEndpointHealthState {
            rate_limited_since_ms: Some(1234),
            probing: true,
            last_probe_ms: None,
        },
    );
    apply_model_endpoint_probe_result(
        &state,
        "endpoint-probe-error",
        Err("probe_network_error".to_string()),
    );
    let health = state.model_endpoint_health.lock().unwrap();
    let entry = &health["endpoint-probe-error"];
    assert_eq!(entry.rate_limited_since_ms, Some(1234));
    assert!(!entry.probing);
    assert!(entry.last_probe_ms.is_some());
}

#[test]
fn availability_refresh_switches_back_to_recovered_primary_endpoint() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_endpoint_switch_back"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );
    for endpoint in [
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    ] {
        upsert_model_endpoint(&state, endpoint).unwrap();
    }
    let chain = [
        "endpoint-boundary-a".to_string(),
        "endpoint-boundary-b".to_string(),
    ];
    apply_model_endpoint_chain(&state, &session_id, &chain).unwrap();
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .runtime_profile
            .active_model_endpoint_id
            .as_deref(),
        Some("endpoint-boundary-a")
    );

    // The primary rate-limits: the availability pass moves the Session to the
    // Standby but must keep the full preference chain for the switch back.
    state.model_endpoint_health.lock().unwrap().insert(
        "endpoint-boundary-a".to_string(),
        ModelEndpointHealthState {
            rate_limited_since_ms: Some(now_ms()),
            ..Default::default()
        },
    );
    refresh_sessions_bound_to_endpoints(&state, &chain);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session.runtime_profile.active_model_endpoint_id.as_deref(),
            Some("endpoint-boundary-b")
        );
        assert_eq!(
            session.runtime.model_endpoint_ids,
            chain.to_vec(),
            "degrading to the Standby must keep the preference chain"
        );
    }

    // Still cooling: committing the probe keeps the Standby.
    commit_model_endpoint_probe_result(&state, "endpoint-boundary-a", Ok(false));
    assert_eq!(
        state.sessions.lock().unwrap()[&session_id]
            .runtime_profile
            .active_model_endpoint_id
            .as_deref(),
        Some("endpoint-boundary-b")
    );

    // Recovered: committing the probe alone switches back to the primary,
    // without waiting for the remaining probes of the same refresh pass.
    commit_model_endpoint_probe_result(&state, "endpoint-boundary-a", Ok(true));
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session.runtime_profile.active_model_endpoint_id.as_deref(),
            Some("endpoint-boundary-a")
        );
        assert_eq!(
            session.runtime.model_endpoint_id.as_deref(),
            Some("endpoint-boundary-a")
        );
        assert_eq!(session.runtime.model_endpoint_ids, chain.to_vec());
    }

    // The next API request must actually leave on the primary again.
    submit_turn(&state, &session_id, "back on the primary".to_string()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    assert_eq!(captured.lock().unwrap()[0].model, "boundary-model-a");
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    release_tx.send(()).unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_endpoint_apply_persistence_failure_rolls_back_worker_memory_and_disk() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("endpoint_apply_atomic"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let worker_dir = root.join("worker");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let session_id = register_endpoint_boundary_worker(
        &state,
        Arc::clone(&captured),
        entered_tx,
        release_rx,
        &worker_dir,
    );

    for endpoint in [
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    ] {
        upsert_model_endpoint(&state, endpoint).unwrap();
    }
    apply_model_endpoint(&state, &session_id, "endpoint-boundary-a").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session
            .runtime
            .env_overrides
            .insert("TIMEM_MODEL".to_string(), "stale-manual-model".to_string());
        session.runtime.env_overrides.insert(
            "TIMEM_BASE_URL".to_string(),
            "https://stale-manual.example.test/v1".to_string(),
        );
        session.runtime.forward_compatible_cache.insert(
            "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
            "false".to_string(),
        );
        session.runtime.forward_compatible_cache.insert(
            "TIMEM_PRIVATE_CA_PEM".to_string(),
            "stale-private-ca".to_string(),
        );
    }

    let (
        before_config,
        before_profile,
        before_max_input,
        before_binding,
        before_overrides,
        before_forward_cache,
    ) = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        (
            session.runtime.settings.config.clone(),
            session.runtime_profile.clone(),
            session.max_llm_input_tokens,
            session.runtime.model_endpoint_id.clone(),
            session.runtime.env_overrides.clone(),
            session.runtime.forward_compatible_cache.clone(),
        )
    };
    let store = current_session_store(&state).unwrap();
    let metadata = store.metadata_path_for_session(&session_id);
    let before_disk = std::fs::read(&metadata).unwrap();

    // The Worker receives B first. Replacing the destination file with a
    // directory then forces the later atomic rename to fail, exercising the
    // Worker rollback path rather than rejecting before any live update.
    std::fs::remove_file(&metadata).unwrap();
    std::fs::create_dir(&metadata).unwrap();
    assert_eq!(
        apply_model_endpoint(&state, &session_id, "endpoint-boundary-b").unwrap_err(),
        "session_metadata_write_failed"
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.runtime.settings.config, before_config);
        assert_eq!(session.runtime_profile, before_profile);
        assert_eq!(session.max_llm_input_tokens, before_max_input);
        assert_eq!(session.runtime.model_endpoint_id, before_binding);
        assert_eq!(session.runtime.env_overrides, before_overrides);
        assert_eq!(
            session.runtime.forward_compatible_cache,
            before_forward_cache
        );
    }
    let metadata_parent = metadata.parent().unwrap();
    assert!(std::fs::read_dir(metadata_parent).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".session.json.tmp-")
    }));

    std::fs::remove_dir(&metadata).unwrap();
    std::fs::write(&metadata, &before_disk).unwrap();
    assert_eq!(std::fs::read(&metadata).unwrap(), before_disk);

    submit_turn(
        &state,
        &session_id,
        "request after failed apply".to_string(),
    )
    .unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    {
        let calls = captured.lock().unwrap();
        assert_eq!(calls[0], before_config);
        assert_eq!(calls[0].model, "boundary-model-a");
        assert_eq!(calls[0].api_key, "boundary-secret-a");
        assert_eq!(calls[0].request_fields.get("route"), Some(&json!("a")));
    }
    release_tx.send(()).unwrap();
    for expected_call in 2..=3 {
        assert_eq!(
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            expected_call
        );
        assert_eq!(captured.lock().unwrap()[expected_call - 1], before_config);
        release_tx.send(()).unwrap();
    }
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    apply_model_endpoint(&state, &session_id, "endpoint-boundary-b").unwrap();
    submit_turn(
        &state,
        &session_id,
        "request after successful retry".to_string(),
    )
    .unwrap();
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 4);
    {
        let calls = captured.lock().unwrap();
        let config = &calls[3];
        assert_eq!(config.model, "boundary-model-b");
        assert_eq!(config.api_protocol.label(), "openai-responses");
        assert_eq!(config.base_url, "https://boundary-b.example.test/v1");
        assert_eq!(config.max_llm_input_tokens, 64_000);
        assert_eq!(config.max_llm_output_tokens, 8_000);
        assert_eq!(config.api_key, "boundary-secret-b");
        assert_eq!(
            config.http_headers.get("X-Boundary").map(String::as_str),
            Some("b")
        );
        assert_eq!(config.request_fields.get("route"), Some(&json!("b")));
        assert!(config.http_transport.allow_cross_origin_redirects);
        assert!(config.openai_compatible.stream);
        assert_eq!(
            config.openai_compatible.reasoning_effort.as_deref(),
            Some("low")
        );
    }
    release_tx.send(()).unwrap();
    drive_endpoint_boundary_turn_until_ready(&state, &session_id);

    let persisted = current_session_store(&state)
        .unwrap()
        .load_session(&session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        persisted.model_endpoint_id.as_deref(),
        Some("endpoint-boundary-b")
    );
    assert_eq!(persisted.profile.model, "boundary-model-b");
    assert_eq!(
        persisted.env.get("TIMEM_BASE_URL").map(String::as_str),
        Some("https://boundary-b.example.test/v1")
    );
    assert_eq!(
        persisted.env.get("TIMEM_API_KEY").map(String::as_str),
        Some("boundary-secret-b")
    );
    assert_eq!(
        persisted
            .env
            .get("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        persisted
            .env
            .get("TIMEM_PRIVATE_CA_PEM")
            .map(String::as_str),
        Some("")
    );
    let persisted_overrides = persisted.env_overrides.as_ref().unwrap();
    assert_eq!(
        persisted_overrides.get("TIMEM_MODEL").map(String::as_str),
        Some("boundary-model-b")
    );
    assert_eq!(
        persisted_overrides
            .get("TIMEM_BASE_URL")
            .map(String::as_str),
        Some("https://boundary-b.example.test/v1")
    );
    assert!(!persisted_overrides.contains_key("TIMEM_API_KEY"));
    assert!(!persisted_overrides.contains_key("TIMEM_HTTP_HEADERS"));
    assert!(!persisted_overrides.contains_key("TIMEM_REQUEST_FIELDS"));
    assert!(!persisted_overrides.contains_key("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"));
    assert!(!persisted_overrides.contains_key("TIMEM_PRIVATE_CA_PEM"));

    let restored_env = sanitize_restored_session_env(
        persisted.env.clone(),
        persisted.env_overrides.as_ref().unwrap(),
    );
    let restored_settings = state
        .template
        .restored_session_settings(&restored_env)
        .unwrap();
    assert_eq!(restored_settings.config.model, "boundary-model-b");
    assert_eq!(
        restored_settings.config.base_url,
        "https://boundary-b.example.test/v1"
    );
    assert_eq!(restored_settings.config.api_key, "boundary-secret-b");
    assert_eq!(
        restored_settings
            .config
            .http_headers
            .get("X-Boundary")
            .map(String::as_str),
        Some("b")
    );
    assert_eq!(
        restored_settings.config.request_fields.get("route"),
        Some(&json!("b"))
    );
    // Transport security options are intentionally not trusted from the
    // effective cache. A bound endpoint reapplies them authoritatively at the
    // next request boundary.
    assert!(
        !restored_settings
            .config
            .http_transport
            .allow_cross_origin_redirects
    );
    assert!(restored_settings
        .config
        .http_transport
        .private_ca_pem
        .is_none());
    let mut restored_session = state.sessions.lock().unwrap()[&session_id].clone();
    restored_session.runtime.settings = restored_settings;
    let endpoint_b = model_endpoint_config(&state, "endpoint-boundary-b").unwrap();
    let rebound = model_endpoint_session_candidate(&restored_session, &endpoint_b).unwrap();
    assert!(
        rebound
            .runtime
            .settings
            .config
            .http_transport
            .allow_cross_origin_redirects
    );
    assert!(rebound
        .runtime
        .settings
        .config
        .http_transport
        .private_ca_pem
        .is_none());

    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn session_sticky_key_is_scoped_per_session_and_shared_across_failover() {
    let sticky_endpoint = |id: &str, model: &str, static_key: &str| ModelEndpointConfig {
        catalog_id: None,
        requirements: Default::default(),
        id: id.to_string(),
        name: id.to_string(),
        model: model.to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://sticky.example.test/v1".to_string(),
        max_llm_input_tokens: 32_000,
        max_llm_output_tokens: 4_000,
        stream: false,
        api_key: "secret".to_string(),
        http_headers: BTreeMap::from([
            ("X-Sticky-Key".to_string(), static_key.to_string()),
            ("X-Tenant".to_string(), "shared-tenant".to_string()),
        ]),
        request_fields: Default::default(),
        allow_cross_origin_redirects: false,
        private_ca_pem: String::new(),
        reasoning_effort: None,
        function_calling: true,
        capability_probe: None,
    };
    let endpoint = sticky_endpoint("endpoint-sticky-a", "sticky-model-a", "endpoint-static-a");
    let session_a = test_web_session("abc123", 0, "A".to_string());
    let session_b = test_web_session("def456", 1, "B".to_string());
    let candidate_a = model_endpoint_session_candidate(&session_a, &endpoint).unwrap();
    let candidate_b = model_endpoint_session_candidate(&session_b, &endpoint).unwrap();
    assert_eq!(
        candidate_a
            .runtime
            .settings
            .config
            .http_headers
            .get("X-Sticky-Key")
            .map(String::as_str),
        Some("timem-abc123")
    );
    assert_eq!(
        candidate_b
            .runtime
            .settings
            .config
            .http_headers
            .get("X-Sticky-Key")
            .map(String::as_str),
        Some("timem-def456")
    );
    assert_eq!(
        candidate_a
            .runtime
            .settings
            .config
            .http_headers
            .get("X-Tenant")
            .map(String::as_str),
        Some("shared-tenant")
    );
    assert_eq!(
        endpoint
            .http_headers
            .get("X-Sticky-Key")
            .map(String::as_str),
        Some("endpoint-static-a")
    );
    assert!(session_uses_model_endpoint(&candidate_a, &endpoint));

    // A stale endpoint-wide key must not count as the current Session route:
    // the next refresh reapplies the Session-scoped key.
    let mut stale = candidate_a.clone();
    stale
        .runtime
        .settings
        .config
        .http_headers
        .insert("X-Sticky-Key".to_string(), "endpoint-static-a".to_string());
    assert!(!session_uses_model_endpoint(&stale, &endpoint));

    // Active and failover routes in one Session must carry the same key.
    let state = routing_test_state();
    let failover_endpoint =
        sticky_endpoint("endpoint-sticky-b", "sticky-model-b", "endpoint-static-b");
    {
        let mut mem = state.mem.lock().unwrap();
        mem.model_endpoints = vec![endpoint.clone(), failover_endpoint.clone()];
    }
    let session_id = "session_a";
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.runtime.model_endpoint_id = Some(endpoint.id.clone());
        session.runtime.active_model_endpoint_id = Some(endpoint.id.clone());
        session.runtime.model_endpoint_ids =
            vec![endpoint.id.clone(), failover_endpoint.id.clone()];
        session.runtime.settings.config = model_endpoint_session_candidate(session, &endpoint)
            .unwrap()
            .runtime
            .settings
            .config;
    }
    let route =
        worker_model_service_route_for_session(&state, &state.sessions.lock().unwrap()[session_id])
            .unwrap();
    assert_eq!(
        route
            .config
            .http_headers
            .get("X-Sticky-Key")
            .map(String::as_str),
        Some("timem-session_a")
    );
    assert_eq!(route.failover.len(), 1);
    assert_eq!(
        route.failover[0]
            .http_headers
            .get("X-Sticky-Key")
            .map(String::as_str),
        Some("timem-session_a")
    );

    // Endpoints without the header must stay untouched.
    let mut plain = sticky_endpoint("endpoint-plain", "plain-model", "unused");
    plain.http_headers = BTreeMap::from([("X-Tenant".to_string(), "plain".to_string())]);
    let plain_candidate = model_endpoint_session_candidate(&session_a, &plain).unwrap();
    assert!(!plain_candidate
        .runtime
        .settings
        .config
        .http_headers
        .contains_key("X-Sticky-Key"));
    assert_eq!(
        plain_candidate
            .runtime
            .settings
            .config
            .http_headers
            .get("X-Tenant")
            .map(String::as_str),
        Some("plain")
    );
}

#[test]
fn shared_model_endpoints_are_persisted_redacted_editable_and_deletable() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_model_endpoints"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let session_id = register_real_worker(&state, "MODEL_ENDPOINT_APPLY");

    let created = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointUpsert {
            endpoint: Box::new(ModelEndpointInput {
                requirements: Default::default(),
                catalog_id: None,
                id: Some("endpoint-one".to_string()),
                name: "Production".to_string(),
                model: "gpt-4.1".to_string(),
                api_protocol: "openai-compatible".to_string(),
                response_protocol: "xml".to_string(),
                base_url: "https://api.example.test/v1".to_string(),
                max_llm_input_tokens: 100_000,
                max_llm_output_tokens: 10_000,
                stream: false,
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
                api_key: Some("secret-endpoint-key".to_string()),
                http_headers: BTreeMap::from([
                    ("X-Tenant".to_string(), "tenant\"one\\东京".to_string()),
                    ("Authorization".to_string(), "Basic special==".to_string()),
                ]),
                request_fields: BTreeMap::from([
                    ("service_tier".to_string(), json!("fast")),
                    (
                        "vendor_options".to_string(),
                        json!({"priority": 2, "enabled": true}),
                    ),
                ]),
                reasoning_effort: None,
                function_calling: true,
            }),
        },
    )
    .unwrap()
    .unwrap();
    let serialized = serde_json::to_string(&created).unwrap();
    assert!(serialized.contains("Production"));
    assert!(serialized.contains("api_key_configured"));
    assert!(serialized.contains("private_ca_configured"));
    assert!(!serialized.contains("secret-endpoint-key"));
    assert!(!serialized.contains("BEGIN CERTIFICATE"));
    assert!(!serialized.contains("tenant\"one"));
    assert!(serialized.contains("\"X-Tenant\":\"****\""));
    assert!(serialized.contains("\"service_tier\":\"****\""));
    assert!(serialized.contains("\"vendor_options\":\"****\""));
    assert!(!serialized.contains("priority"));
    assert_eq!(
        model_endpoint_secrets(&state, "endpoint-one")
            .unwrap()
            .api_key,
        "secret-endpoint-key"
    );
    let applied = apply_model_endpoint(&state, &session_id, "endpoint-one").unwrap();
    assert_eq!(applied.model, "gpt-4.1");
    assert_eq!(applied.max_llm_input_tokens, 100_000);
    assert_eq!(applied.max_llm_output_tokens, 10_000);
    assert!(!applied.stream);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session
                .runtime
                .env
                .get("TIMEM_MAX_LLM_INPUT")
                .map(String::as_str),
            Some("100000")
        );
        assert_eq!(
            session
                .runtime
                .env
                .get("TIMEM_MAX_LLM_OUTPUT")
                .map(String::as_str),
            Some("10000")
        );
        assert_eq!(
            session.runtime.env.get("TIMEM_STREAM").map(String::as_str),
            Some("false")
        );
        assert_eq!(
            session
                .runtime
                .settings
                .config
                .request_fields
                .get("service_tier"),
            Some(&json!("fast"))
        );
        let request_fields: Value =
            serde_json::from_str(session.runtime.env.get("TIMEM_REQUEST_FIELDS").unwrap()).unwrap();
        assert_eq!(request_fields["vendor_options"]["priority"], 2);
    }
    let reveal = execute_browser_command(
        &state,
        TEST_PORT,
        BrowserCommand {
            command_id: None,
            accepted_mem_epoch: 1,
            accepted_lane: None,
            accepted_at_ms: now_ms(),
            performance_sent_at_ms: None,
            command: ClientCommand::ModelEndpointSecretReveal {
                endpoint_id: "endpoint-one".to_string(),
            },
        },
    );
    assert!(matches!(
        reveal.event,
        Some(WireEvent::ModelEndpointSecretRevealed {
            ref endpoint_id,
            ref api_key,
            ref http_headers,
            ref request_fields,
            ..
        }) if endpoint_id == "endpoint-one" && api_key == "secret-endpoint-key"
            && http_headers.get("X-Tenant").map(String::as_str) == Some("tenant\"one\\东京")
            && request_fields.get("service_tier") == Some(&json!("fast"))
    ));

    let mut endpoint_events = state.events.subscribe();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointUpsert {
            endpoint: Box::new(ModelEndpointInput {
                requirements: Default::default(),
                catalog_id: None,
                id: Some("endpoint-one".to_string()),
                name: "Production".to_string(),
                model: "gpt-4.1".to_string(),
                api_protocol: "openai-compatible".to_string(),
                response_protocol: "xml".to_string(),
                base_url: "https://api.example.test/v1".to_string(),
                max_llm_input_tokens: 1_000_000,
                max_llm_output_tokens: 50_000,
                stream: true,
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
                api_key: None,
                http_headers: Default::default(),
                request_fields: Default::default(),
                reasoning_effort: None,
                function_calling: true,
            }),
        },
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(session.max_llm_input_tokens, 1_000_000);
        assert_eq!(session.runtime_profile.max_llm_input_tokens, 1_000_000);
        assert_eq!(session.runtime_profile.max_llm_output_tokens, 50_000);
        assert!(session.runtime_profile.stream);
        assert!(session.runtime.settings.config.openai_compatible.stream);
        assert_eq!(
            session.runtime.env.get("TIMEM_STREAM").map(String::as_str),
            Some("true")
        );
    }
    let endpoint_update_events = drain_wire_events(&mut endpoint_events);
    assert!(endpoint_update_events.iter().any(|event| matches!(
        event,
        WireEvent::SessionRuntimeUpdated {
            session_id: updated_session_id,
            runtime_profile,
        } if updated_session_id == &session_id
            && runtime_profile.max_llm_input_tokens == 1_000_000
            && runtime_profile.max_llm_output_tokens == 50_000
            && runtime_profile.stream
    )));

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointUpsert {
            endpoint: Box::new(ModelEndpointInput {
                requirements: Default::default(),
                catalog_id: None,
                id: Some("endpoint-one".to_string()),
                name: "Production renamed".to_string(),
                model: "gpt-4.1-mini".to_string(),
                api_protocol: "openai-responses".to_string(),
                response_protocol: "json".to_string(),
                base_url: "https://responses.example.test/v1".to_string(),
                max_llm_input_tokens: 1_000_000,
                max_llm_output_tokens: 50_000,
                stream: false,
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
                api_key: None,
                http_headers: Default::default(),
                request_fields: Default::default(),
                reasoning_effort: None,
                function_calling: true,
            }),
        },
    )
    .unwrap();
    assert_eq!(
        model_endpoint_secrets(&state, "endpoint-one")
            .unwrap()
            .api_key,
        "secret-endpoint-key"
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert_eq!(
            session.runtime_profile.model_endpoint_id.as_deref(),
            Some("endpoint-one")
        );
        assert_eq!(session.runtime_profile.model, "gpt-4.1-mini");
        assert_eq!(
            session.runtime_profile.base_url,
            "https://responses.example.test/v1"
        );
        assert_eq!(session.runtime_profile.api_protocol, "openai-responses");
        assert_eq!(session.runtime_profile.response_protocol, "json");
        let stored = stored_session_from_web_session(&state, session);
        assert_eq!(stored.model_endpoint_id.as_deref(), Some("endpoint-one"));
        let restored: StoredSession =
            serde_json::from_str(&serde_json::to_string(&stored).unwrap()).unwrap();
        assert_eq!(restored.model_endpoint_id, stored.model_endpoint_id);
    }
    let memory_dir = state.mem.lock().unwrap().layout.memory_dir();
    let restored = load_model_endpoints_resilient(&memory_dir).unwrap();
    assert_eq!(restored[0].name, "Production renamed");
    assert_eq!(restored[0].max_llm_input_tokens, 1_000_000);
    assert_eq!(restored[0].max_llm_output_tokens, 50_000);
    assert!(!restored[0].stream);
    assert_eq!(restored[0].api_key, "secret-endpoint-key");

    // Editing during an active Turn commits the newest complete route snapshot.
    // A request already in flight retains its immutable copy; the Worker polls
    // this snapshot immediately before its next model API request.
    let previous = model_endpoint_config(&state, "endpoint-one").unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        session.active_turn_id = Some("endpoint-active".to_string());
        session.turns.push(WebTurn {
            turn_id: "endpoint-active".to_string(),
            state: "working".to_string(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: None,
            preview: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            file_change_state: TurnFileChangeAccumulator::default(),
        });
    }
    let mut updated = previous.clone();
    updated.base_url = "https://latest.example.test/v1".to_string();
    updated.api_key = "replacement-secret".to_string();
    updated.http_headers = BTreeMap::from([("X-Route".to_string(), "latest".to_string())]);
    {
        let mut mem = state.mem.lock().unwrap();
        mem.model_endpoints[0] = updated.clone();
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
    }
    sync_endpoint_runtime_fields(&state, &previous, &updated).unwrap();
    refresh_bound_model_endpoint(&state, &session_id).unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        assert!(session_uses_model_endpoint(session, &updated));
        session.active_turn_id = None;
    }
    refresh_bound_model_endpoint(&state, &session_id).unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        assert!(session_uses_model_endpoint(
            &sessions[&session_id],
            &updated
        ));
    }
    // Restore the persisted binding and stale cached settings; resolving it must
    // still select the latest endpoint rather than compare route content.
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&session_id).unwrap();
        let stored = stored_session_from_web_session(&state, session);
        session.runtime.model_endpoint_id = stored.model_endpoint_id;
        session.runtime.settings.config.base_url = previous.base_url.clone();
    }
    refresh_bound_model_endpoint(&state, &session_id).unwrap();
    assert!(session_uses_model_endpoint(
        &state.sessions.lock().unwrap()[&session_id],
        &updated
    ));

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::ModelEndpointDelete {
            endpoint_id: "endpoint-one".to_string(),
        },
    )
    .unwrap();
    assert!(load_model_endpoints_resilient(&memory_dir)
        .unwrap()
        .is_empty());
    // Deleting the endpoint prunes every bound Session chain immediately; the
    // Session falls back to the template default instead of keeping a
    // dangling endpoint reference.
    refresh_bound_model_endpoint(&state, &session_id).unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        assert!(session.runtime.model_endpoint_id.is_none());
        assert!(session.runtime.model_endpoint_ids.is_empty());
    }
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn auto_port_candidates_prefer_the_mem_port_once() {
    let offset = 777;
    let preferred = DEFAULT_MEM_PREFERRED_PORT;
    let candidates = automatic_web_port_candidates(preferred, offset);
    assert_eq!(candidates.first().copied(), Some(preferred));
    assert_eq!(
        candidates.iter().filter(|port| **port == preferred).count(),
        1
    );
    assert_eq!(candidates.len(), usize::from(PORT_END - PORT_START + 1));
    assert!(candidates
        .iter()
        .all(|port| (PORT_START..=PORT_END).contains(port)));
    // 首选端口被占用时才轮到扫描顺序，扫描仍覆盖整个区间。
    assert_eq!(candidates[1], PORT_START + offset);
}

#[test]
fn every_mem_gets_a_stable_preferred_port() {
    // 端口决定浏览器 origin。同一 MEM 每次启动必须解析到同一个首选端口，
    // 否则 localStorage 里的界面偏好（折叠、外观、草稿）会随重启像是被重置。
    let default = agent_core::default_memory_dir().unwrap();
    assert_eq!(
        preferred_web_port(default.to_str().unwrap()),
        DEFAULT_MEM_PREFERRED_PORT
    );
    for space in ["/spaces/one", "/spaces/two", "/home/user/repo/.test_mem"] {
        let port = preferred_web_port(space);
        assert_eq!(port, preferred_web_port(space));
        // 尾随斜杠不算另一个 MEM。
        assert_eq!(port, preferred_web_port(&format!("{space}/")));
        assert!((PORT_START..=PORT_END).contains(&port));
        let candidates = automatic_web_port_candidates(port, 777);
        assert_eq!(candidates.first().copied(), Some(port));
        assert_eq!(candidates.iter().filter(|value| **value == port).count(), 1);
        assert_eq!(candidates.len(), usize::from(PORT_END - PORT_START + 1));
    }
}

#[test]
fn system_default_mem_detection_uses_the_resolved_path() {
    let default = agent_core::default_memory_dir().unwrap();
    assert!(uses_system_default_mem(default.to_str().unwrap()));
    assert!(!uses_system_default_mem(
        default.with_file_name("different-mem").to_str().unwrap()
    ));
}

#[tokio::test]
async fn occupied_preferred_port_falls_back_to_another_supported_port() {
    let preferred = preferred_web_port("/spaces/occupied-preferred-port");
    let occupied = match TcpListener::bind((Ipv4Addr::LOCALHOST, preferred)).await {
        Ok(listener) => Some(listener),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => None,
        Err(error) => panic!("failed to occupy preferred port: {error}"),
    };
    let selected = bind_web_listener(None, false, preferred).await.unwrap();
    let selected_port = selected.local_addr().unwrap().port();
    assert_ne!(selected_port, preferred);
    assert!((PORT_START..=PORT_END).contains(&selected_port));
    drop(selected);
    drop(occupied);
}

#[tokio::test]
async fn explicit_port_remains_higher_priority_than_default_mem_preference() {
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let explicit_port = probe.local_addr().unwrap().port();
    drop(probe);
    if !(PORT_START..=PORT_END).contains(&explicit_port) {
        return;
    }
    let selected = bind_web_listener(Some(explicit_port), false, DEFAULT_MEM_PREFERRED_PORT)
        .await
        .unwrap();
    assert_eq!(selected.local_addr().unwrap().port(), explicit_port);
}

#[test]
fn browser_url_highlight_is_ansi_only_when_color_is_enabled() {
    let url = "http://127.0.0.1:13764/?token=test-token";
    assert_eq!(highlighted_browser_url(url, false), url);
    assert_eq!(
        highlighted_browser_url(url, true),
        format!("{ANSI_BOLD_BRIGHT_CYAN}{url}{ANSI_RESET}")
    );
}

#[tokio::test]
async fn performance_trace_endpoint_authenticates_validates_and_records_browser_stages() {
    let mut state = routing_test_state();
    state.public_access = true;
    let path = std::env::temp_dir().join(unique_web_id("timem_web_runtime.log"));
    state.runtime_log = RuntimeLog::with_path_and_limit(path.clone(), 4096);
    let denied = performance_trace(
        State((state.clone(), 13764)),
        Query(AuthQuery { token: None }),
        HeaderMap::new(),
        remote_client(),
        Json(ClientPerformanceTrace {
            stage: "browser_turn_updated".to_string(),
            session_id: "session_a".to_string(),
            command_id: "command_1".to_string(),
            turn_id: Some("turn_1".to_string()),
            elapsed_ms: Some(12.5),
            event_count: Some(7),
        }),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    assert!(!path.exists());

    let recorded = performance_trace(
        State((state.clone(), 13764)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        HeaderMap::new(),
        remote_client(),
        Json(ClientPerformanceTrace {
            stage: "browser_turn_updated".to_string(),
            session_id: "session_a".to_string(),
            command_id: "command_1".to_string(),
            turn_id: Some("turn_1".to_string()),
            elapsed_ms: Some(12.5),
            event_count: Some(7),
        }),
    )
    .await;
    assert_eq!(recorded.status(), StatusCode::NO_CONTENT);
    let value: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&path).unwrap().trim()).unwrap();
    assert_eq!(value["stage"], "browser_turn_updated");
    assert_eq!(value["fields"]["command_id"], "command_1");
    assert_eq!(value["fields"]["event_count"], 7);

    let rejected = performance_trace(
        State((state, 13764)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        HeaderMap::new(),
        remote_client(),
        Json(ClientPerformanceTrace {
            stage: "server_forgery".to_string(),
            session_id: "session_a".to_string(),
            command_id: "command_2".to_string(),
            turn_id: None,
            elapsed_ms: None,
            event_count: None,
        }),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_file(path);
}

#[test]
fn resolve_debug_browse_target_rejects_escape_attempts() {
    let dir = std::env::temp_dir().join("timem_debug_browse_test");
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("inside.txt");
    std::fs::write(&marker, "ok").unwrap();
    assert!(resolve_debug_browse_target(&dir, "").unwrap().is_dir());
    assert!(resolve_debug_browse_target(&dir, "inside.txt")
        .unwrap()
        .is_file());
    let escaped = std::path::Path::new(&dir)
        .parent()
        .unwrap()
        .to_string_lossy()
        .to_string();
    let rel = format!(
        "../{}",
        std::path::Path::new(&escaped)
            .file_name()
            .unwrap()
            .to_string_lossy()
    );
    assert!(resolve_debug_browse_target(&dir, &rel).is_err());
    assert!(resolve_debug_browse_target(&dir, "/etc/passwd").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn html_escape_covers_markup_characters() {
    assert_eq!(
        html_escape("<a href=\"x\">&</a>"),
        "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;"
    );
}

#[test]
fn is_html_debug_file_matches_html_suffixes_only() {
    let dir = std::env::temp_dir().join("timem_debug_browse_html_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("page.html"), "<p>hi</p>").unwrap();
    std::fs::write(dir.join("page.htm"), "<p>hi</p>").unwrap();
    std::fs::write(dir.join("notes.txt"), "text").unwrap();
    std::fs::write(dir.join("weird.HTML"), "<p>hi</p>").unwrap();
    assert!(is_html_debug_file(&dir.join("page.html"), "page.html"));
    assert!(is_html_debug_file(&dir.join("page.htm"), "page.htm"));
    assert!(!is_html_debug_file(&dir.join("notes.txt"), "notes.txt"));
    assert!(is_html_debug_file(&dir.join("weird.HTML"), "weird.HTML"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn debug_browse_listing_renders_links_and_parent() {
    let dir = std::env::temp_dir().join("timem_debug_browse_listing_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("audit")).unwrap();
    std::fs::write(dir.join("audit/api.json"), "{}").unwrap();
    let html = debug_browse_listing("session_1", "", &dir);
    assert!(html.contains("DEBUG: session_1/"));
    assert!(html.contains("path=audit"));
    let nested = debug_browse_listing("session_1", "audit", &dir.join("audit"));
    assert!(nested.contains("../"));
    assert!(nested.contains("api.json"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn debug_browse_file_previews_head_of_oversized_file_with_download_link() {
    let dir = std::env::temp_dir().join("timem_debug_browse_oversize_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut oversized = String::from("record newest received_at\n");
    while (oversized.len() as u64) <= MAX_DEBUG_FILE_PREVIEW_BYTES {
        oversized.push_str("padding line 0123456789abcdef\n");
    }
    oversized.push_str("record tail beyond_preview_marker\n");
    let oversized_path = dir.join("llm_response.dump");
    std::fs::write(&oversized_path, &oversized).unwrap();
    let html = debug_browse_file("session_1", "llm_response.dump", &oversized_path);
    assert!(html.contains("record newest received_at"));
    assert!(html.contains("truncated at a line boundary"));
    assert!(html.contains(&format!("File is {} bytes", oversized.len())));
    assert!(html.contains("download=true"));
    assert!(!html.contains("beyond_preview_marker"));

    let small_path = dir.join("small.txt");
    std::fs::write(&small_path, "small body\n").unwrap();
    let full = debug_browse_file("session_1", "small.txt", &small_path);
    assert!(full.contains("<pre>small body\n</pre>"));
    assert!(!full.contains("truncated"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn debug_browse_file_boundary_cases_stay_well_formed() {
    let dir = std::env::temp_dir().join("timem_debug_browse_boundary_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Exactly at the cap: full render, no truncation notice.
    let exact = "x".repeat(MAX_DEBUG_FILE_PREVIEW_BYTES as usize);
    let exact_path = dir.join("exact.txt");
    std::fs::write(&exact_path, &exact).unwrap();
    let html = debug_browse_file("session_1", "exact.txt", &exact_path);
    assert!(html.contains("<pre>xxx"));
    assert!(!html.contains("truncated"));

    // One byte over the cap: head preview plus notice, tail not shown.
    let over = format!(
        "{}tail\n",
        "y".repeat(MAX_DEBUG_FILE_PREVIEW_BYTES as usize)
    );
    let over_path = dir.join("over.txt");
    std::fs::write(&over_path, &over).unwrap();
    let html = debug_browse_file("session_1", "over.txt", &over_path);
    assert!(html.contains("showing the first"));
    assert!(html.contains("truncated"));
    assert!(!html.contains(">tail"));

    // Single line larger than the cap (no newline inside the head): the
    // notice must not claim a line-boundary cut.
    let single = "z".repeat(MAX_DEBUG_FILE_PREVIEW_BYTES as usize + 4096);
    let single_path = dir.join("single.txt");
    std::fs::write(&single_path, &single).unwrap();
    let html = debug_browse_file("session_1", "single.txt", &single_path);
    assert!(html.contains("truncated"));
    assert!(!html.contains("truncated at a line boundary"));

    // Multi-byte UTF-8 content cut at a line boundary stays char-clean.
    let mut utf8 = String::new();
    let line = "思维链思考记录一行中文内容用于边界测试\n";
    while utf8.len() <= MAX_DEBUG_FILE_PREVIEW_BYTES as usize {
        utf8.push_str(line);
    }
    utf8.push_str("final tail line beyond_preview\n");
    let utf8_path = dir.join("utf8.txt");
    std::fs::write(&utf8_path, &utf8).unwrap();
    let html = debug_browse_file("session_1", "utf8.txt", &utf8_path);
    assert!(!html.contains('\u{FFFD}'));
    assert!(!html.contains("beyond_preview"));
    assert!(html.contains("思维链思考记录一行中文内容用于边界测试"));

    // Binary bytes neither panic nor break the page structure.
    let mut binary = vec![0u8; 1024];
    binary.extend_from_slice([0xFF, 0xFE, 0x00, 0x01].as_slice());
    let binary_path = dir.join("binary.bin");
    std::fs::write(&binary_path, &binary).unwrap();
    let html = debug_browse_file("session_1", "binary.bin", &binary_path);
    assert!(html.contains("<pre>"));

    // Empty file renders an empty preview block.
    let empty_path = dir.join("empty.txt");
    std::fs::write(&empty_path, b"").unwrap();
    let html = debug_browse_file("session_1", "empty.txt", &empty_path);
    assert!(html.contains("<pre></pre>"));

    // Markup in file content stays escaped inside the text preview.
    let evil_path = dir.join("evil.txt");
    std::fs::write(&evil_path, "<script>alert(1)</script>\n").unwrap();
    let html = debug_browse_file("session_1", "evil.txt", &evil_path);
    assert!(!html.contains("<script>alert"));
    assert!(html.contains("&lt;script&gt;"));

    let _ = std::fs::remove_dir_all(&dir);
}

// --- task_finished summary persists as final answer across Host restore ---

#[test]
fn task_finished_outcome_persists_assistant_history_and_turn_final_answer() {
    let state = routing_test_state();
    let session_id = "session_a";
    start_web_turn(&state, session_id, "long task").unwrap();

    // Simulate a task_finished outcome: text carries the final summary and the
    // stop reason marks an explicit TurnFinished.
    let outcome = {
        let mut outcome = TurnOutcome::final_response(
            "task_finished summary as final answer",
            UsageStats::zero(),
            None,
            None,
            Duration::ZERO,
        );
        outcome.stop_reason = Some(agent_core::TurnStopReason::TurnFinished);
        outcome
    };
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[session_id];
        let turn = session.turns.last().unwrap();
        assert_eq!(turn.state, "finished");
        assert_eq!(
            turn.final_answer.as_deref(),
            Some("task_finished summary as final answer")
        );
        assert!(session.messages.iter().any(|message| message.text
            == "task_finished summary as final answer"
            && message.role == "assistant"));
    }

    // Raw-history reconstruction must restore the final answer for a restarted
    // Host or a later attach snapshot.
    let history_path = current_session_store(&state)
        .unwrap()
        .history_path_for_session(session_id);
    let records = std::fs::read_to_string(&history_path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<ChatHistoryRecord>(line).unwrap())
        .collect::<Vec<_>>();
    let restored = restored_turns_from_history_records(&records);
    let restored_turn = restored
        .iter()
        .find(|turn| turn.final_answer.is_some())
        .expect("final answer restored from history");
    assert_eq!(
        restored_turn.final_answer.as_deref(),
        Some("task_finished summary as final answer")
    );
}

#[test]
fn queued_message_turn_uses_consume_time_not_enqueue_time_for_chat_order() {
    let _home_sandbox = home_sandbox_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let worker_id = state.sessions.lock().unwrap()[session_id]
        .primary_worker_id
        .clone();

    // Enqueue at an old timestamp, then simulate a reorder-to-later consumption.
    let enqueue_at_ms = 1u128;
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session
            .message_queue
            .enqueue(
                "queued_early_command",
                WebNextTurnPayload {
                    send_after_cancel: false,
                    turn_id: "queued_early_turn".to_string(),
                    created_at_ms: enqueue_at_ms,
                    text: "typed early, consumed later".to_string(),
                    attachments: Vec::new(),
                    worker_roles: Vec::new(),
                    dispatch_deadline_ms: None,
                },
            )
            .unwrap();
        session
            .message_queue
            .begin_immediate_dispatch("queued_early_command")
            .unwrap();
    }

    let started =
        activate_core_started_turn(&state, session_id, &worker_id, Some("queued_early_command"))
            .expect("dispatching queued command should materialize a turn");

    // The chat timeline must reflect real consumption order, not enqueue order:
    // a reordered-to-later message consumed now sorts at now, not at its
    // original enqueue timestamp.
    assert!(started.0.created_at_ms > enqueue_at_ms);
    assert!(started.0.user_entries[0].created_at_ms > enqueue_at_ms);

    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[session_id];
    assert!(session.turns.last().unwrap().created_at_ms > enqueue_at_ms);
    let chat = session.messages.last().unwrap();
    assert_eq!(chat.text, "typed early, consumed later");
    assert!(chat.created_at_ms > enqueue_at_ms);
    assert!(
        session.message_queue.item("queued_early_command").is_none(),
        "confirmed turn must consume the queue item"
    );
}

#[tokio::test]
async fn static_assets_cache_by_path_class_and_negotiate_gzip() {
    let state = routing_test_state();

    // Content-hashed build assets are immutable and cached for a year.
    // Discover the current hashed entry asset from the embedded shell so the
    // test survives dist rebuilds that change content hashes.
    let shell_html = std::str::from_utf8(embedded_web_asset("/index.html").unwrap()).unwrap();
    let hashed_path = shell_html
        .split('"')
        .find(|part| part.starts_with("/assets/index-") && part.ends_with(".js"))
        .expect("embedded shell must reference a hashed index asset")
        .to_string();
    let hashed = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        HeaderMap::new(),
        loopback_client(),
        Uri::try_from(hashed_path.as_str()).unwrap(),
    )
    .await;
    assert_eq!(hashed.status(), StatusCode::OK);
    assert_eq!(
        hashed.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=31536000, immutable"
    );
    assert!(hashed.headers().get(header::CONTENT_ENCODING).is_none());
    assert_eq!(
        hashed.headers().get(header::VARY).unwrap(),
        "Accept-Encoding"
    );

    // The HTML shell revalidates so a new release is always picked up.
    let shell = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        HeaderMap::new(),
        loopback_client(),
        Uri::from_static("/"),
    )
    .await;
    assert_eq!(shell.status(), StatusCode::OK);
    assert_eq!(
        shell.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache"
    );

    // A request advertising gzip receives the precompressed representation.
    let mut gzip_headers = HeaderMap::new();
    gzip_headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("gzip, br"),
    );
    let gzipped = static_asset(
        State((state.clone(), TEST_PORT)),
        Query(AuthQuery {
            token: Some("test".to_string()),
        }),
        gzip_headers,
        loopback_client(),
        Uri::try_from(hashed_path.as_str()).unwrap(),
    )
    .await;
    assert_eq!(gzipped.status(), StatusCode::OK);
    assert_eq!(
        gzipped.headers().get(header::CONTENT_ENCODING).unwrap(),
        "gzip"
    );
    assert_eq!(
        gzipped.headers().get(header::VARY).unwrap(),
        "Accept-Encoding"
    );
    let body = axum::body::to_bytes(gzipped.into_body(), 1 << 20)
        .await
        .expect("gzip body");
    let mut decoder = flate2::read::GzDecoder::new(&body[..]);
    let mut plain = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut plain).expect("decode gzip body");
    assert_eq!(plain, embedded_web_asset(&hashed_path).unwrap());
}

#[tokio::test]
async fn background_restore_publishes_sessions_newest_first() {
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("restore_newest_first"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "restore_newest_mem";
    set_test_mem(&state, data_dir.clone(), space);
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    state.sessions.lock().unwrap().clear();

    // Three sessions with strictly increasing updated_at_ms timestamps.
    let mut ids = Vec::new();
    for index in 0..3 {
        let session_id = create_session(
            &state,
            Some(format!("Session {index}")),
            Some(root.display().to_string()),
            BTreeMap::new(),
        )
        .unwrap();
        ids.push(session_id.clone());
        let store = current_session_store(&state).unwrap();
        let mut stored = store.load_session(&session_id).unwrap().unwrap();
        stored.updated_at_ms = 1_000 + index as i64;
        store.upsert_session(&stored).unwrap();
    }
    state.sessions.lock().unwrap().clear();

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);
    let mut receiver = restarted.events.subscribe();

    let restored = restore_stored_sessions(&restarted).unwrap();
    assert_eq!(restored, 3);

    // Each restored session must have been published progressively; the
    // newest session (updated_at_ms=1002) must arrive before the older ones.
    let mut published = Vec::new();
    loop {
        match receiver.try_recv() {
            Ok(WireEvent::SessionCreated { session }) => {
                published.push(session.session_id.clone());
            }
            Ok(WireEvent::SemanticEvent { event, .. })
                if matches!(*event, WireEvent::SessionCreated { .. }) =>
            {
                let WireEvent::SessionCreated { session } = *event else {
                    unreachable!()
                };
                published.push(session.session_id.clone());
            }
            Ok(_) => continue,
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => break,
            Err(broadcast::error::TryRecvError::Lagged(_)) => break,
        }
    }
    assert_eq!(published.len(), 3, "every restored session publishes once");
    assert_eq!(
        published.first(),
        Some(&ids[2]),
        "newest session must be the first progressively visible session"
    );
    let mut published_sorted = published.clone();
    published_sorted.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(published_sorted, expected);
}

#[test]
fn task_finished_hands_manual_compact_off_to_direct_resume() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "compact-finish-handoff");
    let first = start_web_turn(&state, &session_id, "Q1").unwrap();
    let (context_id, worker_id) = primary_worker_scope(&state, &session_id).unwrap();
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::UnconsumedSupplements {
            supplements: vec![timem_session::UnconsumedSupplement {
                manual_context_compress: true,
                system_input: false,
                text: String::new(),
                additional_context: None,
                command_id: None,
            }],
        },
    );
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.clone(),
                    turn_id: first.turn_id,
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Completed,
            },
        )),
    );
    let mut outcome =
        TurnOutcome::final_response("done", UsageStats::zero(), None, None, Duration::ZERO);
    outcome.stop_reason = Some(agent_core::TurnStopReason::TurnFinished);
    handle_scoped_worker_event(
        &state,
        &session_id,
        &context_id,
        &worker_id,
        CoreSessionWorkerEvent::TurnFinished { outcome },
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let session = sessions.get(&session_id).unwrap();
        assert_eq!(session.turns.len(), 2);
        let next = session.turns.last().unwrap();
        assert_eq!(next.user_entries[0].kind, "resume_directly");
        assert_eq!(
            session.pending_turn_id.as_deref(),
            Some(next.turn_id.as_str())
        );
        assert!(session.pending_unconsumed_supplements.is_empty());
    }
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn idle_manual_compact_broadcasts_requested_event_inside_turn_snapshot() {
    let state = routing_test_state();
    let session_id = register_real_worker(&state, "compact-idle-snapshot");
    let mut receiver = state.events.subscribe();
    request_session_context_compress(&state, &session_id).unwrap();
    let mut saw_requested_topic = false;
    let mut snapshot_turn_kind = None;
    let mut snapshot_carries_event = false;
    while let Ok(event) = receiver.try_recv() {
        let WireEvent::SemanticEvent { event, .. } = event else {
            continue;
        };
        match *event {
            WireEvent::CoreTopic { turn_id, event, .. } => {
                if event["topic"]["name"] == CORE_TOPIC_CONTEXT_COMPRESS
                    && event["payload"]["phase"] == "requested"
                {
                    saw_requested_topic = true;
                    assert!(
                        turn_id.is_some(),
                        "the requested notice must anchor to its host turn"
                    );
                }
            }
            WireEvent::TurnUpdated { turn, .. }
                if turn
                    .user_entries
                    .iter()
                    .any(|entry| entry.kind == "resume_directly") =>
            {
                snapshot_turn_kind = Some("resume_directly".to_string());
                snapshot_carries_event = turn.events.iter().any(|turn_event| {
                    turn_event.source == "core_topic"
                        && turn_event.payload["topic"]["name"] == CORE_TOPIC_CONTEXT_COMPRESS
                        && turn_event.payload["payload"]["phase"] == "requested"
                });
            }
            _ => {}
        }
    }
    assert!(
        saw_requested_topic,
        "the idle manual compaction must publish the requested notice"
    );
    assert_eq!(
        snapshot_turn_kind.as_deref(),
        Some("resume_directly"),
        "the idle resume turn must be broadcast"
    );
    assert!(
        snapshot_carries_event,
        "the broadcast turn snapshot must already carry the requested event; a \
         stale pre-append snapshot is filtered out by the web timeline"
    );
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

#[test]
fn live_worker_wire_preserves_snapshot_timeline_metadata() {
    let state = routing_test_state();
    let id = "session_a";
    start_web_turn(&state, id, "timeline").unwrap();
    let mut receiver = state.events.subscribe();
    emit_worker_activity(
        &state,
        id,
        &test_context_id(id),
        &test_worker_id(id),
        json!({"kind":"model_request"}),
    );
    let events = drain_wire_events(&mut receiver);
    let wire = events
        .iter()
        .find(|event| matches!(event, WireEvent::WorkerActivity { .. }))
        .unwrap();
    let json = serde_json::to_value(wire).unwrap();
    let sessions = state.sessions.lock().unwrap();
    let saved = sessions[id].turns.last().unwrap().events.last().unwrap();
    assert_eq!(json["timeline_seq"], json!(saved.timeline_seq));
    assert_eq!(json["created_at_ms"], json!(saved.created_at_ms));
    assert_eq!(json["turn_event_id"], json!(saved.event_id));
}

#[test]
fn bounded_turn_history_pages_recover_all_events_beyond_snapshot_tail() {
    let state = routing_test_state();
    let id = "session_a";
    let turn = start_web_turn(&state, id, "history pages").unwrap();
    for index in 0..150 {
        append_turn_event(
            &state,
            id,
            Some(&turn.turn_id),
            "core_topic",
            json!({
                "topic": {"name":"core.model.response"},
                "payload": {"free_talk":format!("progress-{index}-{}", "x".repeat(600))}
            }),
        )
        .unwrap();
    }
    let store = current_session_store(&state).unwrap();
    let mut offset = 0;
    let mut records = Vec::new();
    loop {
        let (page, next) = store
            .read_turn_history_page(id, &turn.turn_id, offset)
            .unwrap();
        assert!(page.len() <= 64);
        records.extend(page);
        if let Some(next) = next {
            assert!(next > offset);
            offset = next;
        } else {
            break;
        }
    }
    let events: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            ChatHistoryRecord::Event { extra, .. }
                if extra.get("source") == Some(&json!("core_topic")) =>
            {
                Some(extra)
            }
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 150);
    assert!(
        events[0]["payload"]["payload"]["free_talk"]
            .as_str()
            .unwrap()
            .len()
            > 600
    );
    let sessions = state.sessions.lock().unwrap();
    let live = sessions[id].turns.last().unwrap();
    assert!(!live.events_slimmed);
    let slim = slim_restored_turn_for_snapshot(live);
    assert_eq!(slim.events.len(), 40);
    // Both the 256-byte string cap and the snapshot tail cap slim this turn;
    // the projection must tell clients the events are previews.
    assert!(slim.events_slimmed);
    assert_eq!(
        store
            .read_turn_history_page(id, "missing-turn", 0)
            .unwrap()
            .0
            .len(),
        0
    );
}

#[test]
fn restored_history_events_mark_events_slimmed_only_when_slimmed() {
    let state = routing_test_state();
    let long_turn = start_web_turn(&state, "session_a", "long events").unwrap();
    // A second session avoids the active-turn guard on the first session.
    let short_turn = start_web_turn(&state, "session_b", "short events").unwrap();
    append_turn_event(
        &state,
        "session_a",
        Some(&long_turn.turn_id),
        "core_topic",
        json!({
            "topic": {"name":"core.model.response"},
            "payload": {"free_talk": "你说得对——".to_string() + &"很长的过程文本".repeat(80)}
        }),
    )
    .unwrap();
    append_turn_event(
        &state,
        "session_b",
        Some(&short_turn.turn_id),
        "core_topic",
        json!({
            "topic": {"name":"core.model.response"},
            "payload": {"free_talk": "fits"}
        }),
    )
    .unwrap();
    let store = current_session_store(&state).unwrap();
    let mut restored = restored_turns_from_history_records(
        &read_all_history_records(&store.history_path_for_session("session_a")).unwrap(),
    );
    restored.extend(restored_turns_from_history_records(
        &read_all_history_records(&store.history_path_for_session("session_b")).unwrap(),
    ));
    let long = restored
        .iter()
        .find(|turn| turn.turn_id == long_turn.turn_id)
        .unwrap();
    let short = restored
        .iter()
        .find(|turn| turn.turn_id == short_turn.turn_id)
        .unwrap();
    assert!(
        long.events_slimmed,
        "oversized restored event must be flagged"
    );
    assert!(
        !short.events_slimmed,
        "turns whose restored events fit the preview budget must stay unflagged"
    );
}

#[test]
fn restored_final_response_turn_edits_do_not_mark_events_slimmed() {
    let state = routing_test_state();
    let turn = start_web_turn(&state, "session_a", "edit one file").unwrap();
    append_turn_event(
        &state,
        "session_a",
        Some(&turn.turn_id),
        "core_topic",
        json!({
            "topic": {"name": "core.model.response"},
            "payload": {
                "free_talk": "done",
                "final_answer": "done",
                "turn_edits": [{
                    "path": "src/main.rs",
                    "op": "modified",
                    "diff": "--- a/src/main.rs\n+++ b/src/main.rs\n-old\n+new\n",
                    "added_lines": 1,
                    "removed_lines": 1,
                    "truncated": false,
                    "skip_reason": null,
                    "size_bytes": 12
                }]
            }
        }),
    )
    .unwrap();
    let store = current_session_store(&state).unwrap();
    let restored = restored_turns_from_history_records(
        &read_all_history_records(&store.history_path_for_session("session_a")).unwrap(),
    );
    let restored_turn = restored
        .iter()
        .find(|item| item.turn_id == turn.turn_id)
        .unwrap();
    assert!(
        !restored_turn.events_slimmed,
        "stripping the redundant turn_edits is not a lossy event trim"
    );
    let summary = restored_turn
        .file_changes
        .as_ref()
        .expect("restored summary");
    assert!(summary.edits[0]
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("+new")));
}

#[test]
fn restored_turns_report_the_pre_trim_event_count() {
    let state = routing_test_state();
    let turn = start_web_turn(&state, "session_a", "long turn").unwrap();
    for index in 0..60 {
        append_turn_event(
            &state,
            "session_a",
            Some(&turn.turn_id),
            "core_topic",
            json!({"payload": {"free_talk": format!("step-{index}")}}),
        )
        .unwrap();
    }
    let store = current_session_store(&state).unwrap();
    let restored = restored_turns_from_history_records(
        &read_all_history_records(&store.history_path_for_session("session_a")).unwrap(),
    );
    let restored_turn = restored
        .iter()
        .find(|item| item.turn_id == turn.turn_id)
        .unwrap();
    assert_eq!(
        restored_turn.events.len(),
        40,
        "transport window stays bounded"
    );
    assert_eq!(
        restored_turn.history_event_count, 60,
        "clients need the untrimmed size to decide whether to hydrate"
    );
}

#[test]
fn turn_history_detail_rejects_unsafe_session_and_oversized_record() {
    let state = routing_test_state();
    let store = current_session_store(&state).unwrap();
    assert!(store
        .read_turn_history_page("../outside", "turn", 0)
        .is_err());
    let turn = start_web_turn(&state, "session_a", "large record").unwrap();
    append_turn_event(
        &state,
        "session_a",
        Some(&turn.turn_id),
        "core_topic",
        json!({
            "payload": {"text": "x".repeat(2 * 1024 * 1024 + 1)}
        }),
    )
    .unwrap();
    let (_, next) = store
        .read_turn_history_page("session_a", &turn.turn_id, 0)
        .unwrap();
    let error = store
        .read_turn_history_page("session_a", &turn.turn_id, next.unwrap())
        .unwrap_err();
    assert_eq!(error, "turn_history_record_too_large");
}

#[test]
fn restart_heavy_history_restores_chat_and_only_latest_consecutive_notice() {
    let state = routing_test_state();
    let store = current_session_store(&state).unwrap();
    for (role, text) in [
        (ChatHistoryRole::User, "legacy task"),
        (ChatHistoryRole::Assistant, "legacy answer"),
    ] {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role,
                    turn_id: "legacy_chat".to_string(),
                    created_at_ms: 1,
                    kind: None,
                    command_id: None,
                    delivery_state: None,
                    content: text.to_string(),
                },
            )
            .unwrap();
    }
    for n in 0..40 {
        store
            .append_history_record(
                "session_a",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::System,
                    turn_id: format!("restart_marker_{n}"),
                    created_at_ms: 100 + n,
                    kind: Some("runtime_restart".to_string()),
                    command_id: None,
                    delivery_state: None,
                    content: "Runtime restarted".to_string(),
                },
            )
            .unwrap();
    }
    let page = store
        .read_history_page("session_a", None, SESSION_HISTORY_PAGE_LIMIT)
        .unwrap();
    let turns = restored_turns_from_history_records(&page.records);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].user_entries[0].text, "legacy task");
    assert_eq!(turns[0].final_answer.as_deref(), Some("legacy answer"));
    let messages = restored_messages_from_history_records(&page.records);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages.last().unwrap().created_at_ms, 139);
    assert!(!page.has_more);
}

fn context_handoff_fixture(id: &str) -> agent_core::DynamicContextSnapshot {
    serde_json::from_value(json!({
        "deltas": [{"delta_id": id, "time_ms": 1, "slices": [], "hidden_slice_ids": []}],
        "native_exchanges": [], "last_observed_prompt_tokens": 213371
    }))
    .unwrap()
}

#[test]
fn context_handoff_persists_runtime_state_without_text_deltas() {
    let state = routing_test_state();
    let id = "handoff-runtime-state-only";
    let snapshot = agent_core::DynamicContextSnapshot {
        deltas: Vec::new(),
        native_exchanges: Vec::new(),
        last_observed_prompt_tokens: 0,
        active_memo: Some("resume the long task".to_string()),
        pending_forcible_memo_note: Some("memo was closed by runtime".to_string()),
        pending_interrupted_memo_note: None,
        active_timers: Vec::new(),
    };

    write_prompt_context_snapshot(&state, id, &snapshot).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(id);
    assert!(
        path.exists(),
        "Core-owned runtime context state must not be discarded because text deltas are empty"
    );
    let saved: agent_core::DynamicContextSnapshot =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved, snapshot);

    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn context_handoff_is_consumed_before_import_and_cannot_replay_after_crash() {
    let state = routing_test_state();
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    let id = register_real_worker(&state, "handoff-consume");
    let snapshot = context_handoff_fixture("pd_76");
    write_prompt_context_snapshot(&state, &id, &snapshot).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&id);
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(
        !path.exists(),
        "restored generation must not remain replayable"
    );
    let handle = session_worker_handle(&state, &id, None).unwrap();
    assert_eq!(
        handle.export_dynamic_context().unwrap().unwrap().deltas,
        snapshot.deltas
    );
    // Simulate the next runtime's empty worker after an ungraceful exit.
    handle.clear_dynamic_context().unwrap();
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert!(handle
        .export_dynamic_context()
        .unwrap()
        .unwrap()
        .deltas
        .is_empty());
    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn context_handoff_shutdown_uses_registered_primary_not_first_worker() {
    let state = routing_test_state();
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    state.sessions.lock().unwrap().clear();
    let id = register_real_worker(&state, "handoff-primary");
    let old = session_worker_handle(&state, &id, None).unwrap();
    old.import_dynamic_context(context_handoff_fixture("pd_76"))
        .unwrap();
    let dir = state.template.data_dir.join("replacement");
    std::fs::create_dir_all(&dir).unwrap();
    let (_, primary) =
        create_context_with_worker(&state, &id, dir, Some("new primary".into()), None, true)
            .unwrap();
    let current = state.manager.lock().unwrap().handle(&primary).unwrap();
    let compacted = context_handoff_fixture("pd_82");
    current.import_dynamic_context(compacted.clone()).unwrap();
    persist_prompt_context_snapshots(&state, &state.manager.lock().unwrap()).unwrap();
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&id);
    let saved: agent_core::DynamicContextSnapshot =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.deltas, compacted.deltas);
    current.clear_dynamic_context().unwrap();
    restore_prompt_context_snapshot(&state, &id).unwrap();
    assert_eq!(
        current.export_dynamic_context().unwrap().unwrap().deltas,
        compacted.deltas
    );
    assert!(!path.exists());
    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn context_handoff_failed_export_invalidates_previous_snapshot() {
    let state = routing_test_state();
    state.sessions.lock().unwrap().clear();
    let id = register_real_worker(&state, "handoff-failure");
    write_prompt_context_snapshot(&state, &id, &context_handoff_fixture("pd_76")).unwrap();
    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    assert!(persist_prompt_context_snapshots(&state, &state.manager.lock().unwrap()).is_err());
    let path = current_session_store(&state)
        .unwrap()
        .prompt_context_path_for_session(&id);
    assert!(!path.exists());
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn context_handoff_real_compaction_survives_graceful_restart() {
    let state = routing_test_state();
    state
        .mem
        .lock()
        .unwrap()
        .settings
        .restore_prompt_context_on_startup = true;
    state.sessions.lock().unwrap().clear();
    let id = register_real_worker(&state, "handoff-compact");
    let mut core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test".into(),
        },
        &state.template.data_dir,
    );
    let mut initial = context_handoff_fixture("pd_76");
    initial.last_observed_prompt_tokens = 100;
    core.import_dynamic_context(initial);
    write_prompt_context_snapshot(&state, &id, &core.export_dynamic_context()).unwrap();
    core.set_capability_registry(
        agent_core::capability::CapabilityRegistry::builtin_for_host(
            agent_core::capability::CapabilityHostProfile::with_local_command_execution(),
        ),
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    core.set_interaction_profile(&agent_core::InteractionProfile {
        api_protocol: "openai_compatible".into(),
        model: "test".into(),
        gateway: "test".into(),
        requested_mode: agent_core::ToolCallMode::Native,
        resolved_mode: agent_core::ToolCallMode::Native,
        active_prompt_protocol: "json".into(),
        parallel_supported: true,
        parallel_enabled: true,
        source: agent_core::CapabilityProbeSource::Explicit,
        reason: "test".into(),
        probe_latency_ms: None,
        observed_tool_calls: 1,
    });
    let arguments = json!({"summary": "ONLY_COMPACTED_STATE", "keywords": "checkpoint keywords"});
    let step = core.apply_model_response(LlmResponse {
        content: String::new(),
        tool_calls: vec![agent_core::NativeToolCall {
            assistant_continuation: None,
            id: "compact_handoff".into(),
            name: "context_compress".into(),
            raw_arguments: arguments.to_string(),
            arguments,
        }],
        model_name: "test".into(),
        usage: UsageStats::zero(),
        truncated: false,
    });
    assert!(matches!(step, agent_core::CoreStep::NeedModel { .. }));
    let compacted = core.export_dynamic_context();
    assert!(!compacted.deltas.iter().any(|d| d.delta_id == "pd_76"));
    assert!(
        core.render_prompt().contains("ONLY_COMPACTED_STATE"),
        "step={step:?} snapshot={compacted:?}"
    );
    let handle = session_worker_handle(&state, &id, None).unwrap();
    handle.import_dynamic_context(compacted.clone()).unwrap();
    persist_prompt_context_snapshots(&state, &state.manager.lock().unwrap()).unwrap();
    handle.clear_dynamic_context().unwrap();
    restore_prompt_context_snapshot(&state, &id).unwrap();
    let restored = handle.export_dynamic_context().unwrap().unwrap();
    assert_eq!(restored.deltas, compacted.deltas);
    let mut next = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test".into(),
        },
        &state.template.data_dir,
    );
    next.import_dynamic_context(restored);
    let prompt = next.build_next_prompt();
    assert!(prompt.contains("ONLY_COMPACTED_STATE"));
    assert!(!prompt.contains("delta_id: pd_76,"));
    std::mem::take(&mut *state.manager.lock().unwrap())
        .shutdown_all_detached()
        .unwrap();
    std::fs::remove_dir_all(&state.template.data_dir).unwrap();
}

#[test]
fn catalog_endpoint_admission_enforces_rules_and_preserves_overrides() {
    let value = serde_json::json!({
        "name":"Catalog test", "catalog_id":"openai/gpt-6-sol", "model":"gpt-6-sol",
        "api_protocol":"openai-compatible", "response_protocol":"xml",
        "base_url":"https://proxy.example.test/v1", "max_llm_input_tokens":120000,
        "max_llm_output_tokens":30000, "reasoning_effort":"none"
    });
    let input: ModelEndpointInput = serde_json::from_value(value).unwrap();
    let saved = normalize_model_endpoint_input(None, input.clone()).unwrap();
    assert_eq!(saved.catalog_id.as_deref(), Some("openai/gpt-6-sol"));
    assert_eq!(saved.max_llm_output_tokens, 30000);
    assert_eq!(saved.base_url, "https://proxy.example.test/v1");
    let mut invalid = input.clone();
    invalid.reasoning_effort = Some("high".into());
    assert!(normalize_model_endpoint_input(None, invalid).is_err());
    let mut invalid = input.clone();
    invalid.max_llm_output_tokens = 128001;
    assert!(normalize_model_endpoint_input(None, invalid).is_err());
    let mut custom = input;
    custom.catalog_id = None;
    custom.reasoning_effort = Some("high".into());
    assert!(normalize_model_endpoint_input(None, custom).is_ok());
}

#[test]
fn catalog_legacy_session_restore_accepts_missing_empty_and_explicit_binding() {
    let state = routing_test_state();
    state
        .template
        .settings
        .lock()
        .unwrap()
        .config
        .openai_compatible
        .catalog_id = Some("openai/gpt-6-sol".into());
    let restored = state
        .template
        .restored_session_settings(&BTreeMap::new())
        .unwrap();
    assert!(restored.config.openai_compatible.catalog_id.is_none());
    for value in ["", "  "] {
        let env = BTreeMap::from([("TIMEM_MODEL_CATALOG_ID".into(), value.into())]);
        let restored = state.template.restored_session_settings(&env).unwrap();
        assert!(restored.config.openai_compatible.catalog_id.is_none());
        let configured = state.template.session_settings(&env).unwrap();
        assert!(configured.config.openai_compatible.catalog_id.is_none());
        let cached = session_cached_env_values(&restored);
        let again = state.template.restored_session_settings(&cached).unwrap();
        assert!(again.config.openai_compatible.catalog_id.is_none());
    }
    let env = BTreeMap::from([("TIMEM_MODEL_CATALOG_ID".into(), "openai/gpt-6-astra".into())]);
    let restored = state.template.restored_session_settings(&env).unwrap();
    assert_eq!(
        restored.config.openai_compatible.catalog_id.as_deref(),
        Some("openai/gpt-6-astra")
    );
    let env = BTreeMap::from([("TIMEM_MODEL_CATALOG_ID".into(), "unknown/model".into())]);
    assert!(state
        .template
        .restored_session_settings(&env)
        .unwrap()
        .config
        .openai_compatible
        .catalog_id
        .is_none());
}

#[test]
fn catalog_persisted_sessions_restore_missing_and_empty_bindings_with_history() {
    let _home_sandbox = home_sandbox_guard();
    let mut state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("timem_web_restore_legacy_sessions"));
    std::fs::create_dir_all(&root).unwrap();
    let data_dir = root.join("data");
    let space = "legacy_sessions_mem";
    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    template.data_dir = data_dir.clone();
    template.initial_space = space.to_string();
    state.template = Arc::new(template.clone());
    set_test_mem(&state, data_dir.clone(), space);
    state.sessions.lock().unwrap().clear();

    for name in ["ADstart", "self-dev"] {
        let session_id = create_session(
            &state,
            Some(name.to_string()),
            Some(root.display().to_string()),
            BTreeMap::new(),
        )
        .unwrap();
        start_web_turn(&state, &session_id, &format!("legacy history {name}")).unwrap();
        let store = current_session_store(&state).unwrap();
        let mut stored = store.load_session(&session_id).unwrap().unwrap();
        stored.env.insert(
            "TIMEM_GATEWAY_PROVIDER".to_string(),
            "retired-provider".to_string(),
        );
        stored.env_overrides = None;
        if name == "ADstart" {
            stored.env.remove("TIMEM_MODEL_CATALOG_ID");
        } else {
            stored
                .env
                .insert("TIMEM_MODEL_CATALOG_ID".into(), String::new());
        }
        store.upsert_session(&stored).unwrap();
    }

    let mut restarted = routing_test_state();
    restarted.sessions.lock().unwrap().clear();
    template
        .settings
        .lock()
        .unwrap()
        .config
        .openai_compatible
        .catalog_id = Some("openai/gpt-6-sol".into());
    restarted.template = Arc::new(template);
    set_test_mem(&restarted, data_dir, space);

    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 2);
    let sessions = restarted.sessions.lock().unwrap();
    let names = sessions
        .values()
        .map(|session| session.display_name.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(names, BTreeSet::from(["ADstart", "self-dev"]));
    for session in sessions.values() {
        assert!(session
            .runtime
            .settings
            .config
            .openai_compatible
            .catalog_id
            .is_none());
        assert_eq!(
            session.messages[0].text,
            format!("legacy history {}", session.display_name)
        );
    }
    drop(sessions);

    for stored in current_session_store(&restarted)
        .unwrap()
        .list_sessions()
        .unwrap()
    {
        assert!(!stored.env.contains_key("TIMEM_GATEWAY_PROVIDER"));
    }
    // Read the persisted result a second time, not only the original fixture.
    restarted.sessions.lock().unwrap().clear();
    assert_eq!(restore_stored_sessions(&restarted).unwrap(), 2);
    let sessions = restarted.sessions.lock().unwrap();
    for session in sessions.values() {
        assert!(session
            .runtime
            .settings
            .config
            .openai_compatible
            .catalog_id
            .is_none());
        assert_eq!(
            session.messages[0].text,
            format!("legacy history {}", session.display_name)
        );
    }
}

#[test]
fn catalog_legacy_endpoint_file_round_trip_preserves_configuration_and_log_bytes() {
    let root = std::env::temp_dir().join(unique_web_id("legacy_endpoint_roundtrip"));
    std::fs::create_dir_all(&root).unwrap();
    let value = json!([{
        "id":"old", "name":"旧配置", "model":"gpt-6-sol",
        "api_protocol":"openai-compatible", "response_protocol":"xml",
        "base_url":"https://proxy.example.test/v1", "api_key":"legacy-secret",
        "max_llm_input_tokens":200000, "max_llm_output_tokens":8000,
        "stream":true, "reasoning_effort":"high",
        "http_headers":{"X-Tenant":"历史用户"},
        "request_fields":{"vendor_options":{"custom":true}}
    }]);
    let bytes = serde_json::to_vec(&value).unwrap();
    std::fs::write(model_endpoints_path(&root), &bytes).unwrap();
    let log = root.join("legacy-audit.jsonl");
    let log_bytes = b"{\"type\":\"legacy_event\",\"content\":\"preserve me\"}\n";
    std::fs::write(&log, log_bytes).unwrap();
    let mut endpoints = load_model_endpoints_resilient(&root).unwrap();
    assert!(endpoints[0].catalog_id.is_none());
    assert_eq!(std::fs::read(model_endpoints_path(&root)).unwrap(), bytes);
    endpoints[0].name = "修改名称".into();
    save_model_endpoints(&root, &endpoints).unwrap();
    let loaded = load_model_endpoints_resilient(&root).unwrap();
    let actual = serde_json::to_value(&loaded[0]).unwrap();
    for (key, expected) in value[0].as_object().unwrap() {
        if key != "name" {
            assert_eq!(&actual[key], expected, "{key}");
        }
    }
    assert_eq!(loaded[0].name, "修改名称");
    assert!(loaded[0].catalog_id.is_none());
    assert_eq!(std::fs::read(&log).unwrap(), log_bytes);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unknown_catalog_import_and_persisted_endpoint_become_custom_without_parameter_loss() {
    let root = std::env::temp_dir().join(unique_web_id("unknown_catalog_custom"));
    std::fs::create_dir_all(&root).unwrap();
    let value = json!({"id":"unknown", "catalog_id":"other/future-model", "name":"Imported",
        "model":"private-model", "api_protocol":"openai-compatible", "response_protocol":"xml",
        "base_url":"https://private.example.test/v1", "api_key":"retained-secret",
        "max_llm_input_tokens":100000,"max_llm_output_tokens":8000,"reasoning_effort":"high",
        "request_fields":{"vendor_options":{"flag":true}}});
    let input: ModelEndpointInput = serde_json::from_value(value.clone()).unwrap();
    let normalized = normalize_model_endpoint_input(None, input).unwrap();
    assert!(normalized.catalog_id.is_none());
    let original = serde_json::to_vec(&json!([value])).unwrap();
    std::fs::write(model_endpoints_path(&root), &original).unwrap();
    let loaded = load_model_endpoints_resilient(&root).unwrap();
    assert!(loaded[0].catalog_id.is_none());
    assert_eq!(
        std::fs::read(model_endpoints_path(&root)).unwrap(),
        original
    );
    for endpoint in [&normalized, &loaded[0]] {
        assert_eq!(endpoint.model, "private-model");
        assert_eq!(endpoint.api_key, "retained-secret");
        assert_eq!(endpoint.max_llm_output_tokens, 8000);
        assert_eq!(
            endpoint.request_fields["vendor_options"],
            json!({"flag":true})
        );
    }
    save_model_endpoints(&root, &loaded).unwrap();
    assert!(load_model_endpoints_resilient(&root).unwrap()[0]
        .catalog_id
        .is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn zhipu_catalog_endpoints_roundtrip_and_reject_forbidden_efforts() {
    let root = std::env::temp_dir().join(unique_web_id("zhipu_catalog"));
    std::fs::create_dir_all(&root).unwrap();
    let mut endpoints = Vec::new();
    for suffix in ["5.2", "5.3", "5.3-flash", "5.4"] {
        let value = json!({"name":format!("z-glm{suffix}"),"catalog_id":format!("z-glm{suffix}"),
            "model":format!("glm-{suffix}"),"api_protocol":"openai-compatible","response_protocol":"xml",
            "base_url":"https://open.bigmodel.cn/api/paas/v4","max_llm_input_tokens":200000,
            "max_llm_output_tokens":131072,"reasoning_effort":"max","stream":true});
        let input: ModelEndpointInput = serde_json::from_value(value).unwrap();
        let endpoint = normalize_model_endpoint_input(None, input.clone()).unwrap();
        assert_eq!(
            endpoint.catalog_id.as_deref(),
            Some(format!("z-glm{suffix}").as_str())
        );
        assert_eq!(endpoint.reasoning_effort.as_deref(), Some("max"));
        let mut wrong = input.clone();
        wrong.reasoning_effort = Some("none".into());
        assert_eq!(
            normalize_model_endpoint_input(None, wrong).is_ok(),
            suffix == "5.2"
        );
        let mut switched = input.clone();
        switched.api_protocol = "openai-responses".into();
        if suffix.ends_with("5.3") || suffix == "5.4" {
            switched.base_url = "https://open.bigmodel.cn/api/v1".into();
            let admitted = normalize_model_endpoint_input(None, switched.clone()).unwrap();
            assert_eq!(admitted.api_protocol, "openai-responses");
            switched.reasoning_effort = Some("medium".into());
            assert!(normalize_model_endpoint_input(None, switched).is_err());
        } else {
            assert!(normalize_model_endpoint_input(None, switched).is_err());
        }
        endpoints.push(endpoint);
    }
    save_model_endpoints(&root, &endpoints).unwrap();
    let restored = load_model_endpoints_resilient(&root).unwrap();
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(&endpoints).unwrap()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn every_catalog_template_default_is_saveable_with_versioned_requirements() {
    for model in agent_core::model_catalog::models() {
        let protocol = model
            .protocols
            .iter()
            .find(|protocol| protocol.disabled_reason.is_none())
            .expect("catalog parser requires an enabled protocol");
        // Mirror Web templateBudgetSuggestion. This end-to-end contract catches
        // both catalog/provider drift and defaults that the Host would reject.
        let output_budget = 20_000u32
            .min(model.max_output)
            .min(model.context_window - model.min_input);
        let input_budget = 256_000u32
            .min(model.max_input)
            .min(model.context_window - output_budget);
        let effort = protocol
            .fixed_effort
            .as_deref()
            .unwrap_or(&model.default_effort);
        let input: ModelEndpointInput = serde_json::from_value(json!({
            "name": model.label,
            "catalog_id": model.id,
            "model": model.model,
            "api_protocol": protocol.protocol,
            "response_protocol": "xml",
            "base_url": protocol.base_url,
            "max_llm_input_tokens": input_budget,
            "max_llm_output_tokens": output_budget,
            "reasoning_effort": effort,
            "stream": true,
            "function_calling": protocol.protocol == "openai-responses"
                || protocol.function_calling
                    != agent_core::model_catalog::FunctionCallingSupport::Unsupported,
            "requirements": {
                "version": 1,
                "provider": model.provider,
                "allowed_reasoning": model.efforts,
                "adaptive_reasoning": model.default_effort != "none",
                "field_sources": {
                    "name": "template",
                    "model": "template",
                    "provider": "template",
                    "api_protocol": "template",
                    "base_url": "template",
                    "function_calling": "template",
                    "stream": "template",
                    "reasoning_effort": "template",
                    "allowed_reasoning": "template",
                    "adaptive_reasoning": "template",
                    "max_llm_input_tokens": "template",
                    "max_llm_output_tokens": "template"
                }
            }
        }))
        .unwrap();
        normalize_model_endpoint_input(None, input).unwrap_or_else(|error| {
            panic!(
                "catalog template {} ({}) must be saveable: {error}",
                model.id, model.provider
            )
        });
    }
}

#[test]
fn kimi_catalog_endpoints_roundtrip_and_reject_forbidden_efforts() {
    let root = std::env::temp_dir().join(unique_web_id("kimi_catalog"));
    std::fs::create_dir_all(&root).unwrap();
    let mut endpoints = Vec::new();
    for (catalog_id, model_id, effort, input_budget) in [
        ("k-k3.1-pro", "kimi-k3.1-pro", "max", 200000u32),
        (
            "k-k3.1-pro-highspeed",
            "kimi-k3.1-pro-highspeed",
            "max",
            200000,
        ),
        ("k-k3", "kimi-k3", "max", 200000),
        // K2 context window is 256k: input+output must fit.
        ("k-k2.6", "kimi-k2.6", "high", 120000),
        ("k-k2.7-code", "kimi-k2.7-code", "high", 120000),
    ] {
        let value = json!({"name":catalog_id,"catalog_id":catalog_id,
            "model":model_id,"api_protocol":"openai-compatible","response_protocol":"xml",
            "base_url":"https://api.moonshot.cn/v1","max_llm_input_tokens":input_budget,
            "max_llm_output_tokens":131072,"reasoning_effort":effort,"stream":true});
        let input: ModelEndpointInput = serde_json::from_value(value).unwrap();
        let endpoint = normalize_model_endpoint_input(None, input.clone()).unwrap();
        assert_eq!(endpoint.catalog_id.as_deref(), Some(catalog_id));
        assert_eq!(endpoint.reasoning_effort.as_deref(), Some(effort));
        let mut wrong = input.clone();
        wrong.reasoning_effort = Some("none".into());
        assert_eq!(
            normalize_model_endpoint_input(None, wrong).is_err(),
            catalog_id != "k-k2.6"
        );
        let mut switched = input.clone();
        switched.api_protocol = "openai-responses".into();
        // K2 templates are Chat-only: the Responses protocol is not admitted.
        assert_eq!(
            normalize_model_endpoint_input(None, switched.clone()).is_err(),
            catalog_id.starts_with("k-k2")
        );
        if catalog_id.starts_with("k-k3") {
            let admitted = normalize_model_endpoint_input(None, switched.clone()).unwrap();
            assert_eq!(admitted.api_protocol, "openai-responses");
            switched.reasoning_effort = Some("medium".into());
            assert!(normalize_model_endpoint_input(None, switched).is_err());
        }
        let mut forbidden = input.clone();
        forbidden.reasoning_effort = Some("medium".into());
        assert!(normalize_model_endpoint_input(None, forbidden).is_err());
        endpoints.push(endpoint);
    }
    save_model_endpoints(&root, &endpoints).unwrap();
    let restored = load_model_endpoints_resilient(&root).unwrap();
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(&endpoints).unwrap()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn kimi_code_catalog_endpoints_roundtrip_and_protocol_defaults() {
    let root = std::env::temp_dir().join(unique_web_id("kimi_code_catalog"));
    std::fs::create_dir_all(&root).unwrap();
    let mut endpoints = Vec::new();
    for (catalog_id, model_id, effort, input_budget) in [
        ("kimicode_k3.1-pro", "k3.1-pro", "high", 200000u32),
        (
            "kimicode_k3.1-pro-highspeed",
            "k3.1-pro-highspeed",
            "high",
            200000,
        ),
        ("kimicode_k3", "k3", "high", 200000),
        ("kimicode_k3-256k", "k3-256k", "high", 120000),
        ("kimicode_kimi-for-coding", "kimi-for-coding", "max", 200000),
    ] {
        // Match the browser template submission: versioned requirements name
        // kimi_code explicitly instead of relying on the legacy catalog_id path.
        let value = json!({"name":catalog_id,"catalog_id":catalog_id,
            "model":model_id,"api_protocol":"openai-responses","response_protocol":"xml",
            "base_url":"https://api.kimi.com/coding/v1","max_llm_input_tokens":input_budget,
            "max_llm_output_tokens":131072,"reasoning_effort":effort,"stream":true,
            "requirements":{"version":1,"provider":"kimi_code",
                "allowed_reasoning":["low","high","max"],"adaptive_reasoning":true,
                "field_sources":{"provider":"template","model":"template",
                    "api_protocol":"template","base_url":"template",
                    "reasoning_effort":"template","allowed_reasoning":"template",
                    "adaptive_reasoning":"template","max_llm_input_tokens":"template",
                    "max_llm_output_tokens":"template"}}});
        let input: ModelEndpointInput = serde_json::from_value(value).unwrap();
        let endpoint = normalize_model_endpoint_input(None, input.clone()).unwrap();
        assert_eq!(endpoint.catalog_id.as_deref(), Some(catalog_id));
        assert_eq!(endpoint.reasoning_effort.as_deref(), Some(effort));
        let mut wrong = input.clone();
        wrong.reasoning_effort = Some("none".into());
        assert!(normalize_model_endpoint_input(None, wrong).is_err());
        let mut chat = input.clone();
        chat.api_protocol = "openai-compatible".into();
        let admitted = normalize_model_endpoint_input(None, chat).unwrap();
        assert_eq!(admitted.api_protocol, "openai-compatible");
        endpoints.push(endpoint);
    }
    save_model_endpoints(&root, &endpoints).unwrap();
    let restored = load_model_endpoints_resilient(&root).unwrap();
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(&endpoints).unwrap()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn endpoint_requirements_and_cleared_preferences_survive_session_cache_roundtrip() {
    let state = routing_test_state();
    {
        let mut settings = state.template.settings.lock().unwrap();
        settings.config.openai_compatible.enable_thinking = Some(false);
        settings.config.openai_compatible.reasoning_effort = Some("max".into());
        settings.config.openai_compatible.requirements =
            serde_json::from_value(json!({"version":1,"provider":"zhipu"})).unwrap();
    }
    assert_eq!(
        state
            .template
            .restored_session_settings(&BTreeMap::new())
            .unwrap()
            .config
            .openai_compatible
            .requirements
            .version,
        0
    );
    let demand = json!({"version":1,"provider":"openai","allowed_reasoning":["low","high"],"adaptive_reasoning":false,"field_sources":{"model":"user","provider":"template"}});
    let env = BTreeMap::from([
        ("TIMEM_MODEL_REQUIREMENTS".into(), demand.to_string()),
        ("TIMEM_ENABLE_THINKING".into(), "".into()),
        ("TIMEM_REASONING_EFFORT".into(), "".into()),
    ]);
    let restored = state.template.restored_session_settings(&env).unwrap();
    let cached = session_cached_env_values(&restored);
    assert_eq!(cached["TIMEM_ENABLE_THINKING"], "");
    assert_eq!(cached["TIMEM_REASONING_EFFORT"], "");
    let again = state.template.restored_session_settings(&cached).unwrap();
    assert_eq!(again.config.openai_compatible.enable_thinking, None);
    assert_eq!(again.config.openai_compatible.reasoning_effort, None);
    assert_eq!(
        serde_json::to_value(again.config.openai_compatible.requirements).unwrap(),
        demand
    );
    let root = std::env::temp_dir().join(unique_web_id("requirements_roundtrip"));
    let input: ModelEndpointInput = serde_json::from_value(json!({
        "name":"Requirements", "model":"custom-openai-fixture", "api_protocol":"openai-responses", "response_protocol":"xml",
        "base_url":"https://proxy.example.test/v1", "max_llm_input_tokens":120000, "max_llm_output_tokens":20000,
        "requirements":demand,"reasoning_effort":"low"
    })).unwrap();
    let endpoint = normalize_model_endpoint_input(None, input).unwrap();
    save_model_endpoints(&root, &[endpoint]).unwrap();
    let loaded = load_model_endpoints_resilient(&root).unwrap();
    assert_eq!(
        serde_json::to_value(&loaded[0].requirements).unwrap(),
        demand
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn endpoint_share_commands_roundtrip_categories_collisions_and_private_delivery() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("endpoint_share"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let input: ModelEndpointInput = serde_json::from_value(json!({
        "name":"mygpt", "model":"custom-model", "api_protocol":"openai-compatible",
        "response_protocol":"xml", "base_url":"https://example.test/v1",
        "max_llm_input_tokens":100000, "max_llm_output_tokens":10000,
        "stream":true, "api_key":"share-test-secret", "reasoning_effort":"high",
        "http_headers":{"X-Tenant":"tenant-secret"},
        "request_fields":{"vendor_options":{"custom":"中文"}},
        "allow_cross_origin_redirects":true
    }))
    .unwrap();
    let id = upsert_model_endpoint(&state, input).unwrap();
    let original = model_endpoint_config(&state, &id).unwrap();
    let mut events = state.events.subscribe();
    for (basic, advanced, personal) in [
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
        (false, true, false),
        (false, false, true),
        (false, true, true),
    ] {
        let command = ClientCommand::ModelEndpointShareExport {
            request_id: "share-request".into(),
            endpoint_id: id.clone(),
            basic,
            advanced,
            personal,
        };
        assert!(command.result_is_direct() && command.result_is_sensitive());
        let completion = execute_browser_command(
            &state,
            TEST_PORT,
            BrowserCommand {
                command_id: Some("share-request".into()),
                accepted_mem_epoch: 1,
                accepted_lane: None,
                accepted_at_ms: now_ms(),
                performance_sent_at_ms: None,
                command,
            },
        );
        let Some(WireEvent::ModelEndpointShareExported { request_id, data }) = completion.event
        else {
            panic!("export must be a direct reply");
        };
        assert_eq!(request_id, "share-request");
        assert!(events.try_recv().is_err(), "export must not broadcast");
        assert!(!state
            .command_dedup
            .lock()
            .unwrap()
            .contains("share-request"));
        let raw = STANDARD.decode(&data).unwrap();
        let share: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(share["format"], "timem.endpoint");
        assert_eq!(share["version"], 1);
        assert_eq!(share.get("basic").is_some(), basic);
        assert_eq!(share.get("advanced").is_some(), advanced);
        assert_eq!(share.get("personal").is_some(), personal);
        assert!(share.get("id").is_none());
        if !personal {
            assert!(!String::from_utf8(raw).unwrap().contains("secret"));
        }
        if !basic {
            assert_eq!(
                model_endpoint_share::import(&state, &data).unwrap_err(),
                "model_endpoint_share_basic_required"
            );
            continue;
        }
        let result = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::ModelEndpointShareImport {
                request_id: "import-request".into(),
                data,
            },
        )
        .unwrap()
        .unwrap();
        let WireEvent::ModelEndpointShareImported { name, request_id } = result else {
            panic!("missing import reply")
        };
        assert_eq!(request_id, "import-request");
        let report = model_endpoint_reports(&state)
            .unwrap()
            .into_iter()
            .find(|v| v.name == name)
            .unwrap();
        let imported = model_endpoint_config(&state, &report.id).unwrap();
        assert_ne!(imported.id, id);
        assert_eq!(imported.model, original.model);
        assert_eq!(imported.stream, original.stream);
        assert_eq!(imported.reasoning_effort, original.reasoning_effort);
        assert_eq!(imported.requirements, original.requirements);
        assert_eq!(!imported.api_key.is_empty(), personal);
        assert_eq!(!imported.http_headers.is_empty(), personal);
        assert_eq!(!imported.request_fields.is_empty(), advanced);
        assert_eq!(imported.allow_cross_origin_redirects, advanced);
        while let Ok(event) = events.try_recv() {
            let json = serde_json::to_string(&event).unwrap();
            assert!(!json.contains("share-test-secret") && !json.contains("tenant-secret"));
            assert!(!json.contains("model_endpoint_share_exported"));
        }
    }
    let reports = model_endpoint_reports(&state).unwrap();
    assert_eq!(
        reports.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
        vec!["mygpt", "mygpt1", "mygpt2", "mygpt3", "mygpt4"]
    );
    assert_eq!(model_endpoint_config(&state, &id).unwrap(), original);
    let mem = state.mem.lock().unwrap();
    assert_eq!(
        load_model_endpoints_resilient(&mem.layout.memory_dir()).unwrap(),
        mem.model_endpoints
    );
    drop(mem);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn endpoint_share_invalid_input_is_bounded_redacted_and_never_mutates() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("endpoint_share_invalid"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let input: ModelEndpointInput = serde_json::from_value(json!({
        "name":"中文接入点", "model":"model", "api_protocol":"openai-compatible",
        "response_protocol":"xml", "base_url":"https://example.test/v1",
        "max_llm_input_tokens":100000, "max_llm_output_tokens":10000
    }))
    .unwrap();
    let endpoint = normalize_model_endpoint_input(None, input).unwrap();
    let valid = model_endpoint_share::export(&endpoint, true, true, true).unwrap();
    let share: Value = serde_json::from_slice(&STANDARD.decode(&valid).unwrap()).unwrap();
    let mut invalids = vec![
        "not base64!!!".into(),
        STANDARD.encode(b"not json"),
        "A".repeat(262145),
    ];
    for (path, value) in [
        ("/version", json!(2)),
        ("/format", json!("other-format")),
        ("/basic/max_llm_input_tokens", json!(0)),
        ("/basic/api_protocol", json!("secret-invalid-protocol")),
        ("/personal/api_key", json!({"secret":"do-not-echo"})),
    ] {
        let mut changed = share.clone();
        *changed.pointer_mut(path).unwrap() = value;
        invalids.push(STANDARD.encode(serde_json::to_vec(&changed).unwrap()));
    }
    let mut injected_id = share.clone();
    injected_id["id"] = json!("existing-id");
    invalids.push(STANDARD.encode(serde_json::to_vec(&injected_id).unwrap()));
    for data in invalids {
        let error = model_endpoint_share::import(&state, &data).unwrap_err();
        assert!(error.starts_with("model_endpoint_share_"));
        assert!(!error.contains("secret") && !error.contains("do-not-echo"));
        assert!(model_endpoint_reports(&state).unwrap().is_empty());
    }
    assert!(model_endpoint_share::export(&endpoint, false, false, false).is_err());
    assert_eq!(
        model_endpoint_share::import(&state, &format!(" \n{valid}\n ")).unwrap(),
        "中文接入点"
    );
    let command = ClientCommand::ModelEndpointShareImport {
        request_id: "import".into(),
        data: valid,
    };
    assert_eq!(command.mutation_lane().as_deref(), Some("global"));
    assert!(command.uses_global_mutation_barrier() && command.result_is_direct());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn endpoint_share_failed_persistence_is_atomic_and_concurrent_names_are_unique() {
    let state = Arc::new(routing_test_state());
    let root = std::env::temp_dir().join(unique_web_id("endpoint_share_atomic"));
    set_test_mem(&state, root.clone(), ".test_mem");
    let input: ModelEndpointInput = serde_json::from_value(json!({
        "name":"mygpt", "model":"model", "api_protocol":"openai-compatible",
        "response_protocol":"xml", "base_url":"https://example.test/v1",
        "max_llm_input_tokens":100000, "max_llm_output_tokens":10000
    }))
    .unwrap();
    let id = upsert_model_endpoint(&state, input).unwrap();
    let endpoint = model_endpoint_config(&state, &id).unwrap();
    let data = model_endpoint_share::export(&endpoint, true, false, false).unwrap();
    let path = model_endpoints_path(&state.mem.lock().unwrap().layout.memory_dir());
    let before = std::fs::read(&path).unwrap();
    // A directory at the temp-file path forces a portable open failure.
    let temporary = path.with_extension("json.tmp");
    std::fs::create_dir(&temporary).unwrap();
    assert!(model_endpoint_share::import(&state, &data).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        state.mem.lock().unwrap().model_endpoints,
        vec![endpoint.clone()]
    );
    std::fs::remove_dir(&temporary).unwrap();
    let jobs: Vec<_> = (0..8)
        .map(|_| {
            let state = state.clone();
            let data = data.clone();
            std::thread::spawn(move || model_endpoint_share::import(&state, &data).unwrap())
        })
        .collect();
    let names: BTreeSet<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
    assert_eq!(names, (1..=8).map(|n| format!("mygpt{n}")).collect());
    assert_eq!(model_endpoint_config(&state, &id).unwrap(), endpoint);
    let mem = state.mem.lock().unwrap();
    assert_eq!(
        load_model_endpoints_resilient(&mem.layout.memory_dir()).unwrap(),
        mem.model_endpoints
    );
    drop(mem);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_endpoint_persistence_failures_leave_memory_and_disk_unchanged() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("endpoint_store_atomic"));
    set_test_mem(&state, root.clone(), ".test_mem");

    let original_id = upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    let original = model_endpoint_config(&state, &original_id).unwrap();
    let path = model_endpoints_path(&state.mem.lock().unwrap().layout.memory_dir());
    let before = std::fs::read(&path).unwrap();
    let temporary = path.with_extension("json.tmp");
    std::fs::create_dir(&temporary).unwrap();

    assert!(upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-b", "low"),
    )
    .is_err());

    let mut edited = endpoint_boundary_input("endpoint-boundary-a", "high");
    edited.name = "Boundary A edited".to_string();
    assert!(upsert_model_endpoint(&state, edited).is_err());
    assert!(delete_model_endpoint(&state, &original_id).is_err());

    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        state.mem.lock().unwrap().model_endpoints,
        vec![original.clone()]
    );
    assert_eq!(
        model_endpoint_config(&state, &original_id).unwrap(),
        original
    );

    std::fs::remove_dir(&temporary).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_endpoint_import_persistence_failure_is_atomic_and_retryable() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("endpoint_import_atomic"));
    set_test_mem(&state, root.clone(), ".test_mem");

    let original_id = upsert_model_endpoint(
        &state,
        endpoint_boundary_input("endpoint-boundary-a", "medium"),
    )
    .unwrap();
    let original = model_endpoint_config(&state, &original_id).unwrap();
    let candidates = vec![
        ModelEndpointImportCandidate {
            id: "atomic-import-a".to_string(),
            source: "codex",
            name: "Imported A".to_string(),
            model: "imported-a".to_string(),
            api_protocol: "openai-compatible".to_string(),
            response_protocol: "xml".to_string(),
            base_url: "https://import-a.example.test/v1".to_string(),
            max_llm_input_tokens: 64_000,
            max_llm_output_tokens: 8_000,
            stream: true,
            api_key: "import-secret-a".to_string(),
            reasoning_effort: Some("medium".to_string()),
            http_headers: BTreeMap::from([("X-Import".to_string(), "a".to_string())]),
            request_fields: BTreeMap::from([("route".to_string(), json!("a"))]),
        },
        ModelEndpointImportCandidate {
            id: "atomic-import-b".to_string(),
            source: "claude",
            name: "Imported B".to_string(),
            model: "imported-b".to_string(),
            api_protocol: "anthropic".to_string(),
            response_protocol: "xml".to_string(),
            base_url: "https://import-b.example.test".to_string(),
            max_llm_input_tokens: 200_000,
            max_llm_output_tokens: 20_000,
            stream: false,
            api_key: "import-secret-b".to_string(),
            reasoning_effort: None,
            http_headers: BTreeMap::new(),
            request_fields: BTreeMap::new(),
        },
    ];
    let candidate_ids: Vec<_> = candidates
        .iter()
        .map(|candidate| candidate.id.clone())
        .collect();
    *state.model_endpoint_imports.lock().unwrap() = candidates;

    let path = model_endpoints_path(&state.mem.lock().unwrap().layout.memory_dir());
    let before = std::fs::read(&path).unwrap();
    let temporary = path.with_extension("json.tmp");
    std::fs::create_dir(&temporary).unwrap();

    assert!(import_model_endpoints(&state, &candidate_ids).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        state.mem.lock().unwrap().model_endpoints,
        vec![original.clone()]
    );
    assert_eq!(
        state
            .model_endpoint_imports
            .lock()
            .unwrap()
            .iter()
            .map(|candidate| candidate.id.as_str())
            .collect::<Vec<_>>(),
        vec!["atomic-import-a", "atomic-import-b"]
    );

    std::fs::remove_dir(&temporary).unwrap();
    let imported_ids = import_model_endpoints(&state, &candidate_ids).unwrap();
    assert_eq!(imported_ids.len(), 2);
    assert!(state.model_endpoint_imports.lock().unwrap().is_empty());
    let mem = state.mem.lock().unwrap();
    assert_eq!(mem.model_endpoints.len(), 3);
    assert_eq!(
        load_model_endpoints_resilient(&mem.layout.memory_dir()).unwrap(),
        mem.model_endpoints
    );
    drop(mem);

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_capability_probe_event_cannot_overwrite_an_edited_endpoint() {
    let state = routing_test_state();
    let root = std::env::temp_dir().join(unique_web_id("stale_capability_probe"));
    set_test_mem(&state, root.clone(), ".test_mem");

    let old_endpoint = ModelEndpointConfig {
        catalog_id: None,
        requirements: Default::default(),
        id: "capability-race-endpoint".to_string(),
        name: "Capability race".to_string(),
        model: "old-model".to_string(),
        api_protocol: "openai-compatible".to_string(),
        response_protocol: "xml".to_string(),
        base_url: "https://old.example.test/v1".to_string(),
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 4_096,
        stream: true,
        api_key: "secret".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        allow_cross_origin_redirects: false,
        private_ca_pem: String::new(),
        reasoning_effort: None,
        function_calling: true,
        capability_probe: None,
    };
    let old_session = {
        let session = state.sessions.lock().unwrap()["session_a"].clone();
        model_endpoint_session_candidate(&session, &old_endpoint).unwrap()
    };
    let old_identity =
        agent_core::capability_probe_identity(&old_session.runtime.settings.config).unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .insert("session_a".to_string(), old_session);

    let mut edited_endpoint = ModelEndpointConfig {
        model: "new-model".to_string(),
        base_url: "https://new.example.test/v1".to_string(),
        ..old_endpoint
    };
    let edited_identity = {
        let session = state.sessions.lock().unwrap()["session_a"].clone();
        let candidate = model_endpoint_session_candidate(&session, &edited_endpoint).unwrap();
        agent_core::capability_probe_identity(&candidate.runtime.settings.config).unwrap()
    };
    edited_endpoint.capability_probe = Some(agent_core::PersistedCapabilityProbe {
        identity: edited_identity,
        native_supported: true,
        parallel_supported: true,
        observed_tool_calls: 2,
        reason: "new endpoint capability".to_string(),
    });
    {
        let mut mem = state.mem.lock().unwrap();
        mem.model_endpoints = vec![edited_endpoint.clone()];
        save_model_endpoints(&mem.layout.memory_dir(), &mem.model_endpoints).unwrap();
    }
    let stale_record = agent_core::PersistedCapabilityProbe {
        identity: old_identity.clone(),
        native_supported: false,
        parallel_supported: false,
        observed_tool_calls: 0,
        reason: "explicit native tools unsupported".to_string(),
    };

    persist_capability_probe_event(&state, "session_a", &old_identity, Some(stale_record)).unwrap();
    persist_capability_probe_event(&state, "session_a", &old_identity, None).unwrap();

    let mem = state.mem.lock().unwrap();
    assert_eq!(mem.model_endpoints, vec![edited_endpoint]);
    assert_eq!(
        load_model_endpoints_resilient(&mem.layout.memory_dir()).unwrap(),
        mem.model_endpoints
    );
    drop(mem);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_endpoint_native_tools_knowledge_requires_an_exact_catalog_route() {
    use agent_core::model_catalog::FunctionCallingSupport;

    agent_core::model_catalog::ensure_loaded().unwrap();
    let find = |support| {
        agent_core::model_catalog::models()
            .iter()
            .find_map(|model| {
                model
                    .protocols
                    .iter()
                    .find(|protocol| {
                        protocol.protocol != "openai-responses"
                            && protocol.function_calling == support
                    })
                    .map(|protocol| (model, protocol))
            })
            .unwrap_or_else(|| panic!("catalog must contain a non-Responses {support:?} profile"))
    };
    let endpoint_for =
        |model: &agent_core::model_catalog::CatalogModel,
         protocol: &agent_core::model_catalog::CatalogProtocol| {
            ModelEndpointConfig {
                catalog_id: Some(model.id.clone()),
                requirements: agent_core::model_requirements::EndpointRequirements {
                    provider: Some(model.provider.clone()),
                    ..Default::default()
                },
                id: format!("catalog-route-{}-{}", model.id, protocol.protocol),
                name: model.label.clone(),
                model: model.model.clone(),
                api_protocol: protocol.protocol.clone(),
                response_protocol: "xml".to_string(),
                base_url: protocol.base_url.clone(),
                max_llm_input_tokens: model.max_input,
                max_llm_output_tokens: model.max_output,
                stream: true,
                api_key: String::new(),
                http_headers: Default::default(),
                request_fields: Default::default(),
                allow_cross_origin_redirects: false,
                private_ca_pem: String::new(),
                reasoning_effort: None,
                function_calling: true,
                capability_probe: None,
            }
        };

    for support in [
        FunctionCallingSupport::Supported,
        FunctionCallingSupport::Conditional,
    ] {
        let (model, protocol) = find(support);
        let endpoint = endpoint_for(model, protocol);
        assert_eq!(model_endpoint_native_tools_knowledge(&endpoint), Some(true));
    }

    let (model, protocol) = find(FunctionCallingSupport::Supported);
    let exact = endpoint_for(model, protocol);
    for changed in [
        ModelEndpointConfig {
            model: format!("{}-custom", exact.model),
            ..exact.clone()
        },
        ModelEndpointConfig {
            requirements: agent_core::model_requirements::EndpointRequirements {
                provider: Some("custom-provider".to_string()),
                ..exact.requirements.clone()
            },
            ..exact.clone()
        },
        ModelEndpointConfig {
            base_url: format!("{}/proxy", exact.base_url.trim_end_matches('/')),
            ..exact.clone()
        },
    ] {
        assert_eq!(model_endpoint_native_tools_knowledge(&changed), None);
    }

    let custom = ModelEndpointConfig {
        catalog_id: None,
        ..exact.clone()
    };
    assert_eq!(model_endpoint_native_tools_knowledge(&custom), None);
    let disabled = ModelEndpointConfig {
        function_calling: false,
        ..exact.clone()
    };
    assert_eq!(
        model_endpoint_native_tools_knowledge(&disabled),
        Some(false)
    );

    let (unsupported_model, unsupported_protocol) = find(FunctionCallingSupport::Unsupported);
    let unsupported = endpoint_for(unsupported_model, unsupported_protocol);
    assert_eq!(model_endpoint_native_tools_knowledge(&unsupported), None);

    let responses = ModelEndpointConfig {
        api_protocol: "openai-responses".to_string(),
        function_calling: false,
        catalog_id: None,
        ..exact
    };
    assert_eq!(
        model_endpoint_native_tools_knowledge(&responses),
        Some(true)
    );
}

#[test]
fn restored_history_message_ids_stay_unique_for_same_millisecond_entries() {
    let record = |kind: Option<&str>, content: &str| ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "turn_1".to_string(),
        created_at_ms: 1_791_125_099_126,
        kind: kind.map(str::to_string),
        command_id: None,
        delivery_state: None,
        content: content.to_string(),
    };
    let records = vec![
        record(Some("task"), "first task"),
        record(Some("supplement"), "supplement while working"),
        // An identical duplicated record must collapse instead of producing a
        // second message with the same id.
        record(Some("task"), "first task"),
    ];
    let messages = restored_messages_from_history_records(&records);
    assert_eq!(messages.len(), 2, "identical duplicates must collapse");
    // Locked to the TypeScript mirror in interfaces/web/src/view_model.ts
    // (historyMessageId + fnv1a32Hex); diverging either side strands restored
    // ids across restarts. FNV-1a("first task") = fe687892,
    // FNV-1a("supplement while working") = 8e15f2ec.
    assert_eq!(
        messages[0].id,
        "history_msg_turn_1_1791125099126_user_task_fe687892"
    );
    assert_eq!(
        messages[1].id,
        "history_msg_turn_1_1791125099126_user_supplement_8e15f2ec"
    );
}

#[test]
fn interrupted_queued_message_id_follows_the_shared_history_formula() {
    let item = timem_session::message_queue::MessageQueueItem {
        command_id: "cmd_1".to_string(),
        enqueue_seq: 0,
        payload: WebNextTurnPayload {
            send_after_cancel: false,
            turn_id: "turn_q".to_string(),
            created_at_ms: 1_791_125_099_999,
            text: "queued text".to_string(),
            attachments: Vec::new(),
            worker_roles: Vec::new(),
            dispatch_deadline_ms: None,
        },
    };
    let (message, turn) = interrupted_turn_from_queued_message(&item, 5000);
    // FNV-1a("queued text") = eeb4203b; the live queued-interrupt path must
    // derive the same identity scheme as restored history records, otherwise
    // a restart turns one message into two (or drops it on id collision).
    assert_eq!(
        message.id,
        "history_msg_turn_q_1791125099999_user_queued_interrupted_eeb4203b"
    );
    assert_eq!(turn.turn_id, "turn_q");
    assert_eq!(turn.state, "interrupted");
}

// ---------------------------------------------------------------------------
// Timers
// ---------------------------------------------------------------------------

fn web_timer_fixture(name: &str, mode: &str, next_fire_ms: u64) -> WebTimer {
    WebTimer {
        spec: TimerSpec {
            timer_id: unique_web_id("timer"),
            name: name.to_string(),
            prompt: format!("prompt {name}"),
            mode: mode.to_string(),
            after_ms: Some(1000),
            at: None,
            interval_ms: if mode == "repeat" { Some(60_000) } else { None },
            trigger: None,
            queue_timeout_minutes: u64::MAX,
            created_by: "user".to_string(),
            allow_agent_edit: true,
        },
        created_at_ms: now_ms(),
        enabled: true,
        next_fire_ms,
        last_fired_ms: None,
        parked_reason: None,
    }
}

#[test]
fn web_timer_compute_next_fire_ms_parses_at_and_rejects_invalid() {
    let spec = TimerSpec {
        timer_id: "t".into(),
        name: "t".into(),
        prompt: "p".into(),
        mode: "once".into(),
        after_ms: Some(1500),
        at: None,
        interval_ms: None,
        trigger: None,
        queue_timeout_minutes: 0,
        created_by: "user".into(),
        allow_agent_edit: true,
    };
    assert_eq!(compute_next_fire_ms(&spec, 10_000).unwrap(), 11_500);
    let spec = TimerSpec {
        after_ms: None,
        at: Some("2026-01-01T00:00:00Z".into()),
        ..spec
    };
    assert_eq!(
        compute_next_fire_ms(&spec, 0).unwrap(),
        1_767_225_600_000_u64
    );
    let spec = TimerSpec {
        after_ms: None,
        at: Some("not-a-timestamp".into()),
        ..spec
    };
    assert!(compute_next_fire_ms(&spec, 0).is_err());
}

#[test]
fn web_timer_user_input_validation() {
    assert!(validate_user_timer_input("once", Some(1000), None, None, None).is_ok());
    assert!(
        validate_user_timer_input("once", None, Some("2026-01-01T00:00:00Z"), None, None).is_ok()
    );
    assert!(
        validate_user_timer_input("once", Some(1000), None, Some(50), None)
            .unwrap_err()
            .contains("interval_requires_repeat")
    );
    assert!(
        validate_user_timer_input("repeat", Some(1000), None, None, None)
            .unwrap_err()
            .contains("interval_required")
    );
    assert!(
        validate_user_timer_input("repeat", Some(1000), None, Some(0), None)
            .unwrap_err()
            .contains("interval_invalid")
    );
    assert!(
        validate_user_timer_input("hourly", Some(1000), None, None, None)
            .unwrap_err()
            .contains("mode_invalid")
    );
    assert!(validate_user_timer_input("once", None, None, None, None)
        .unwrap_err()
        .contains("schedule_invalid"));
    assert!(validate_user_timer_input(
        "once",
        Some(1000),
        Some("2026-01-01T00:00:00Z"),
        None,
        None
    )
    .unwrap_err()
    .contains("schedule_invalid"));
    assert!(validate_user_timer_input("once", Some(0), None, None, None)
        .unwrap_err()
        .contains("after_ms_invalid"));
}

#[test]
fn web_timer_trigger_input_validation() {
    // Valid event-driven specs.
    assert!(validate_user_timer_input("trigger", None, None, None, Some("session_idle")).is_ok());
    assert!(
        validate_user_timer_input("trigger", None, None, None, Some("after_compression")).is_ok()
    );
    // The event kind is mandatory and must be a known event.
    assert!(validate_user_timer_input("trigger", None, None, None, None)
        .unwrap_err()
        .contains("trigger_invalid"));
    assert!(
        validate_user_timer_input("trigger", None, None, None, Some("whenever"))
            .unwrap_err()
            .contains("trigger_invalid")
    );
    // Trigger timers carry no calendar.
    assert!(
        validate_user_timer_input("trigger", Some(1000), None, None, Some("session_idle"))
            .unwrap_err()
            .contains("schedule_not_allowed_for_trigger")
    );
    assert!(validate_user_timer_input(
        "trigger",
        None,
        Some("2030-01-01T00:00:00Z"),
        None,
        Some("session_idle")
    )
    .unwrap_err()
    .contains("schedule_not_allowed_for_trigger"));
    assert!(
        validate_user_timer_input("trigger", None, None, Some(50), Some("session_idle"))
            .unwrap_err()
            .contains("schedule_not_allowed_for_trigger")
    );
    // An event kind on a time-based mode is rejected.
    assert!(
        validate_user_timer_input("once", Some(1000), None, None, Some("session_idle"))
            .unwrap_err()
            .contains("trigger_requires_trigger_mode")
    );
    assert!(validate_user_timer_input(
        "repeat",
        Some(1000),
        None,
        Some(60_000),
        Some("session_idle")
    )
    .unwrap_err()
    .contains("trigger_requires_trigger_mode"));
}

#[test]
fn web_timer_trigger_timer_scheduling_is_event_owned() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("idle-watch".into()),
        "wake".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("session_idle".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    let timer_id = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .timer_id
        .clone();
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.mode, "trigger");
        assert_eq!(timer.spec.trigger.as_deref(), Some("session_idle"));
        assert_eq!(timer.spec.after_ms, None);
        assert_eq!(timer.spec.at, None);
        assert_eq!(timer.spec.interval_ms, None);
        assert_eq!(timer.next_fire_ms, u64::MAX);
        assert!(timer.enabled);
    }
    // compute_next_fire_ms keeps trigger mode permanently non-schedulable.
    let spec = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .clone();
    assert_eq!(compute_next_fire_ms(&spec, 1_000).unwrap(), u64::MAX);
    // The wall-clock scheduler must never fire a trigger timer, even when an
    // old snapshot or resume path clamped next_fire_ms to the past.
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut("session_a").unwrap().timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert!(timer.enabled);
        assert_eq!(timer.last_fired_ms, None);
        assert_eq!(timer.parked_reason, None);
    }
    // A schedule replacement clears the event kind and restores a calendar.
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "wake",
        None,
        Some("once".into()),
        Some(60_000),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.mode, "once");
        assert_eq!(timer.spec.trigger, None);
        assert!(timer.next_fire_ms > now_ms() as u64);
    }
    // Deleting a trigger timer works like any other timer.
    delete_session_timer(&state, "session_a", &timer_id).unwrap();
    assert!(state.sessions.lock().unwrap()["session_a"]
        .timers
        .is_empty());
}

#[test]
fn fire_trigger_timers_matches_event_and_parks_failed_delivery() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("idle-watch".into()),
        "wake".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("session_idle".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    create_session_timer(
        &state,
        "session_a",
        Some("compress-watch".into()),
        "check".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("after_compression".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    // A disabled timer is invisible to its event: it stays parked-free.
    create_session_timer(
        &state,
        "session_a",
        Some("idle-off".into()),
        "quiet".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("session_idle".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    let idle_off_id = state.sessions.lock().unwrap()["session_a"].timers[2]
        .spec
        .timer_id
        .clone();
    toggle_session_timer(&state, "session_a", &idle_off_id, false).unwrap();

    // A session_idle event selects only the armed session_idle timer: it
    // fires (delivery is recorded), stays armed for the next occurrence, and
    // is never parked by a successful delivery.
    fire_trigger_timers(&state, "session_a", "session_idle");
    let idle_fired_at = {
        let sessions = state.sessions.lock().unwrap();
        let idle = &sessions["session_a"].timers[0];
        assert!(idle.enabled, "a trigger timer stays armed after firing");
        assert_eq!(idle.parked_reason, None);
        assert!(idle.last_fired_ms.is_some(), "the matching timer fired");
        let compress = &sessions["session_a"].timers[1];
        assert!(compress.enabled);
        assert_eq!(compress.last_fired_ms, None);
        assert_eq!(compress.parked_reason, None);
        let idle_off = &sessions["session_a"].timers[2];
        assert!(!idle_off.enabled);
        assert_eq!(idle_off.last_fired_ms, None);
        assert_eq!(idle_off.parked_reason, None);
        idle.last_fired_ms
    };
    // An after_compression event fires only its own timer; the session_idle
    // timer keeps its fire history and stays armed for the next idle event.
    fire_trigger_timers(&state, "session_a", "after_compression");
    {
        let sessions = state.sessions.lock().unwrap();
        let idle = &sessions["session_a"].timers[0];
        assert!(idle.enabled);
        assert_eq!(idle.last_fired_ms, idle_fired_at);
        let compress = &sessions["session_a"].timers[1];
        assert!(compress.enabled);
        assert!(compress.last_fired_ms.is_some());
        assert_eq!(compress.parked_reason, None);
        let idle_off = &sessions["session_a"].timers[2];
        assert_eq!(idle_off.last_fired_ms, None);
    }
}

#[test]
fn timer_commands_accept_trigger_fields_on_the_wire() {
    let state = routing_test_state();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TimerCreate {
            session_id: "session_a".into(),
            name: Some("c-watch".into()),
            prompt: "after every compression, continue the work file".into(),
            mode: Some("trigger".into()),
            after_ms: None,
            at: None,
            interval_ms: None,
            trigger: Some("after_compression".into()),
            queue_timeout_minutes: 0,
            allow_agent_edit: false,
        },
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.mode, "trigger");
        assert_eq!(timer.spec.trigger.as_deref(), Some("after_compression"));
        assert!(!timer.spec.allow_agent_edit, "wire flag must be persisted");
    }
    // A trigger schedule mixed with calendar fields is rejected over the wire.
    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TimerCreate {
            session_id: "session_a".into(),
            name: Some("bad".into()),
            prompt: "p".into(),
            mode: Some("trigger".into()),
            after_ms: Some(1000),
            at: None,
            interval_ms: None,
            trigger: Some("session_idle".into()),
            queue_timeout_minutes: 0,
            allow_agent_edit: true,
        },
    )
    .unwrap_err();
    assert!(
        error.contains("schedule_not_allowed_for_trigger"),
        "{error}"
    );
    // TimerUpdate can move an existing timer into trigger mode.
    let timer_id = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .timer_id
        .clone();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TimerUpdate {
            session_id: "session_a".into(),
            timer_id,
            prompt: "after every compression, continue the work file".into(),
            name: None,
            mode: Some("trigger".into()),
            after_ms: None,
            at: None,
            interval_ms: None,
            trigger: Some("session_idle".into()),
            queue_timeout_minutes: None,
        },
    )
    .unwrap();
    let sessions = state.sessions.lock().unwrap();
    let timer = &sessions["session_a"].timers[0];
    assert_eq!(timer.spec.mode, "trigger");
    assert_eq!(timer.spec.trigger.as_deref(), Some("session_idle"));
    assert_eq!(timer.next_fire_ms, u64::MAX);
}

fn context_compress_completed_topic(session_id: &str, worker_id: &str) -> CoreTopicEvent {
    CoreTopicEvent::new(
        session_id,
        CoreTopic::new(
            CORE_TOPIC_CONTEXT_COMPRESS,
            json!({"name": CORE_TOPIC_CONTEXT_COMPRESS}),
        ),
        CoreSessionState::Running,
        json!({
            "phase": "completed",
            "estimated_before_tokens": 200_000_u64,
            "estimated_after_tokens": 80_000_u64,
        }),
    )
    .with_worker_scope(test_context_id(session_id), worker_id.to_string())
}

fn primary_worker_id_of(state: &AppState, session_id: &str) -> String {
    state.sessions.lock().unwrap()[session_id]
        .primary_worker_id
        .clone()
}

fn turn_finished_outcome(summary: &str, finished: bool) -> TurnOutcome {
    let mut outcome =
        TurnOutcome::final_response(summary, UsageStats::zero(), None, None, Duration::ZERO);
    outcome.stop_reason = if finished {
        Some(agent_core::TurnStopReason::TurnFinished)
    } else {
        Some(agent_core::TurnStopReason::CancelledByUser)
    };
    outcome
}

#[test]
fn real_worker_turn_finished_fires_session_idle_trigger_timer() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let session_id = register_timer_model_worker(
        &state,
        TimerPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
        "idle_trig",
    );
    create_session_timer(
        &state,
        &session_id,
        Some("idle-watch".into()),
        "session idle wake job".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("session_idle".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    // A user turn is in flight when the model ends it through task_finished:
    // the TurnFinished boundary (dispatched with the real worker scope) must
    // fire the trigger timer.
    start_web_turn(&state, &session_id, "long task").unwrap();
    let worker_id = primary_worker_id_of(&state, &session_id);
    handle_scoped_worker_event(
        &state,
        &session_id,
        &test_context_id(&session_id),
        &worker_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: turn_finished_outcome("task_finished summary as final answer", true),
        },
    );

    // A session_idle timer stays armed by design (every idle boundary fires
    // it again), so once the fired turn has run and reached the model the
    // test deletes the timer - the documented way to end the wake chain.
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session
                .timers
                .first()
                .map(|timer| timer.last_fired_ms.is_some())
                .unwrap_or(false)
                && session
                    .messages
                    .iter()
                    .any(|message| message.text == "timer turn done")
        },
        "session_idle-fired turn to finish",
    );
    let timer_id = state.sessions.lock().unwrap()[&session_id].timers[0]
        .spec
        .timer_id
        .clone();
    delete_session_timer(&state, &session_id, &timer_id).unwrap();
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session.state == "ready" && session.timers.is_empty()
        },
        "session to settle after the timer is deleted",
    );
    let sessions = state.sessions.lock().unwrap();
    assert!(sessions[&session_id].timers.is_empty());
    assert!(
        prompts
            .lock()
            .unwrap()
            .iter()
            .any(|prompt| prompt.contains("session idle wake job")),
        "the trigger prompt must reach the model"
    );
}

#[test]
fn cancelled_turn_does_not_fire_session_idle_trigger_timer() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let session_id = register_timer_model_worker(
        &state,
        TimerPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
        "idle_cancel",
    );
    create_session_timer(
        &state,
        &session_id,
        Some("idle-watch".into()),
        "session idle wake job".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("session_idle".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    start_web_turn(&state, &session_id, "long task").unwrap();
    handle_worker_event(
        &state,
        &session_id,
        CoreSessionWorkerEvent::TurnFinished {
            outcome: turn_finished_outcome("cancelled run", false),
        },
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions[&session_id].timers[0];
        assert!(timer.enabled);
        assert_eq!(timer.last_fired_ms, None);
        assert_eq!(timer.parked_reason, None);
    }
    assert!(prompts.lock().unwrap().is_empty());
}

#[test]
fn real_worker_compression_completed_fires_after_compression_trigger_timer() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let session_id = register_timer_model_worker(
        &state,
        TimerPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
        "compress_trig",
    );
    create_session_timer(
        &state,
        &session_id,
        Some("compress-watch".into()),
        "post compression continuation job".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("after_compression".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    let worker_id = primary_worker_id_of(&state, &session_id);
    handle_scoped_worker_event(
        &state,
        &session_id,
        &test_context_id(&session_id),
        &worker_id,
        CoreSessionWorkerEvent::Topics(vec![context_compress_completed_topic(
            &session_id,
            &worker_id,
        )]),
    );

    // The primary worker's compression boundary fires the timer; the fired
    // turn reaches the model. The test then deletes the timer so no further
    // compression can re-fire it.
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session
                .timers
                .first()
                .map(|timer| timer.last_fired_ms.is_some())
                .unwrap_or(false)
                && session
                    .messages
                    .iter()
                    .any(|message| message.text == "timer turn done")
        },
        "after_compression-fired turn to finish",
    );
    assert!(
        prompts
            .lock()
            .unwrap()
            .iter()
            .any(|prompt| prompt.contains("post compression continuation job")),
        "the trigger prompt must reach the model"
    );
    let timer_id = state.sessions.lock().unwrap()[&session_id].timers[0]
        .spec
        .timer_id
        .clone();
    delete_session_timer(&state, &session_id, &timer_id).unwrap();
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session.state == "ready" && session.timers.is_empty()
        },
        "session to settle after the timer is deleted",
    );
}

#[test]
fn child_worker_compression_does_not_fire_after_compression_trigger_timer() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let session_id = register_timer_model_worker(
        &state,
        TimerPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
        "compress_child",
    );
    create_session_timer(
        &state,
        &session_id,
        Some("compress-watch".into()),
        "post compression continuation job".into(),
        Some("trigger".into()),
        None,
        None,
        None,
        Some("after_compression".into()),
        u64::MAX,
        true,
    )
    .unwrap();
    let child_worker_id = format!("worker_child_{}", session_id);
    let topic = context_compress_completed_topic(&session_id, &child_worker_id);
    handle_scoped_worker_event(
        &state,
        &session_id,
        &test_context_id(&session_id),
        &child_worker_id,
        CoreSessionWorkerEvent::Topics(vec![topic]),
    );
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions[&session_id].timers[0];
        assert!(timer.enabled);
        assert_eq!(timer.last_fired_ms, None);
        assert_eq!(timer.parked_reason, None);
    }
    assert!(prompts.lock().unwrap().is_empty());
}

#[test]
fn web_timer_create_auto_names_rejects_duplicates_and_persists() {
    let state = routing_test_state();
    // Empty prompt is rejected.
    assert!(create_session_timer(
        &state,
        "session_a",
        None,
        "   ".to_string(),
        None,
        Some(1000),
        None,
        None,
        None,
        0,
        true
    )
    .unwrap_err()
    .contains("prompt_required"));

    create_session_timer(
        &state,
        "session_a",
        None,
        "first".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    create_session_timer(
        &state,
        "session_a",
        None,
        "second".into(),
        None,
        None,
        Some("2030-01-01T00:00:00Z".to_string()),
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let names: Vec<String> = sessions["session_a"]
            .timers
            .iter()
            .map(|timer| timer.spec.name.clone())
            .collect();
        assert_eq!(names, vec!["timer0".to_string(), "timer1".to_string()]);
    }
    // Duplicate explicit name.
    assert!(create_session_timer(
        &state,
        "session_a",
        Some("timer1".into()),
        "dup".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        0,
        true
    )
    .unwrap_err()
    .contains("name_exists"));
    // timers.json persisted with the projection.
    let persisted = load_session_timers(&state, "session_a");
    assert_eq!(persisted.len(), 2);
    assert!(persisted[0].next_fire_ms > 0);
    assert!(persisted[1].next_fire_ms > now_ms() as u64);
}

#[test]
fn web_timer_update_edits_prompt_schedule_name_and_delivery() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("alpha".into()),
        "work".into(),
        Some("once".into()),
        Some(60_000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    create_session_timer(
        &state,
        "session_a",
        Some("beta".into()),
        "other".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    let timer_id = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .timer_id
        .clone();
    let next_fire_before = state.sessions.lock().unwrap()["session_a"].timers[0].next_fire_ms;

    // Prompt-only edits keep the calendar untouched.
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "work2",
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.prompt, "work2");
        assert_eq!(timer.next_fire_ms, next_fire_before);
        assert_eq!(timer.spec.queue_timeout_minutes, u64::MAX);
    }

    // Renaming onto a sibling is rejected.
    assert!(update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "work2",
        Some("beta".into()),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap_err()
    .contains("name_exists"));

    // Full schedule replacement validates, clears omitted members, renames,
    // flips delivery, and recomputes the next fire from now.
    let update_started = now_ms() as u64;
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "work2",
        Some("gamma".into()),
        Some("repeat".into()),
        Some(30_000),
        None,
        Some(120_000),
        None,
        Some(5),
    )
    .unwrap();
    let update_finished = now_ms() as u64;
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.name, "gamma");
        assert_eq!(timer.spec.mode, "repeat");
        assert_eq!(timer.spec.after_ms, Some(30_000));
        assert_eq!(timer.spec.at, None);
        assert_eq!(timer.spec.interval_ms, Some(120_000));
        assert_eq!(timer.spec.queue_timeout_minutes, 5);
        assert!(timer.next_fire_ms >= update_started + 30_000);
        assert!(timer.next_fire_ms <= update_finished + 30_000);
    }

    // A rejected edit leaves no partial mutation behind. once without any
    // first-fire anchor is schedule_invalid (an interval alone would be
    // interval_requires_repeat).
    assert!(update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "work3",
        None,
        Some("once".into()),
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap_err()
    .contains("schedule_invalid"));
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.prompt, "work2");
        assert_eq!(timer.spec.mode, "repeat");
    }
}

#[test]
fn web_timer_toggle_and_delete() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("work".into()),
        "p".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    let timer_id = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .timer_id
        .clone();
    toggle_session_timer(&state, "session_a", &timer_id, false).unwrap();
    assert!(!state.sessions.lock().unwrap()["session_a"].timers[0].enabled);
    // Disabled timers never fire.
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    assert_eq!(state.sessions.lock().unwrap()["session_a"].timers.len(), 1);
    toggle_session_timer(&state, "session_a", &timer_id, true).unwrap();
    assert!(state.sessions.lock().unwrap()["session_a"].timers[0].enabled);
    assert!(delete_session_timer(&state, "session_a", &timer_id).is_ok());
    assert!(state.sessions.lock().unwrap()["session_a"]
        .timers
        .is_empty());
    assert!(delete_session_timer(&state, "session_a", &timer_id)
        .unwrap_err()
        .contains("timer_not_found"));
}

#[test]
fn web_timer_merge_from_core_preserves_host_metadata() {
    let state = routing_test_state();
    let mut seeded = web_timer_fixture("existing", "once", 123_456);
    seeded.created_at_ms = 42;
    seeded.enabled = false;
    seeded.last_fired_ms = Some(7);
    seeded.parked_reason = Some("delivery_failed".to_string());
    let existing_id = seeded.spec.timer_id.clone();
    let existing_spec = seeded.spec.clone();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut("session_a").unwrap().timers = vec![seeded];
    }
    // Core reports the existing timer with a differing spec. Core never
    // mutates a known spec (its tool only creates and deletes), so a differing
    // spec is a stale projection: the host keeps its own spec content.
    let mut stale = existing_spec.clone();
    stale.prompt = "stale core mirror".into();
    let model_timer = TimerSpec {
        timer_id: "timer_model_1".into(),
        name: "timer0".into(),
        prompt: "model job".into(),
        mode: "once".into(),
        after_ms: Some(2000),
        at: None,
        interval_ms: None,
        trigger: None,
        queue_timeout_minutes: u64::MAX,
        created_by: "model".into(),
        allow_agent_edit: true,
    };
    merge_session_timers_from_core(&state, "session_a", &[stale, model_timer], "created", None)
        .unwrap();
    let timers = state.sessions.lock().unwrap()["session_a"].timers.clone();
    assert_eq!(timers.len(), 2);
    let kept = timers
        .iter()
        .find(|t| t.spec.timer_id == existing_id)
        .unwrap();
    assert_eq!(
        kept.spec.prompt, existing_spec.prompt,
        "a stale Core mirror must never overwrite the host spec"
    );
    assert_eq!(kept.created_at_ms, 42);
    assert!(!kept.enabled);
    assert_eq!(kept.last_fired_ms, Some(7));
    assert_eq!(kept.next_fire_ms, 123_456);
    assert_eq!(kept.parked_reason.as_deref(), Some("delivery_failed"));
    let fresh = timers
        .iter()
        .find(|t| t.spec.timer_id == "timer_model_1")
        .unwrap();
    assert!(fresh.enabled);
    assert!(fresh.next_fire_ms > now_ms() as u64);
    assert_eq!(fresh.last_fired_ms, None);
}

#[test]
fn web_timer_merge_from_core_never_reverts_user_edited_prompt() {
    // Regression: a user edit is applied on the Host and persisted, but the
    // worker's TimerSync queues behind a running turn. If the model then calls
    // the timer tool, Core reports its stale full set and the merge must not
    // roll the edit back (in memory or in timers.json).
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("userjob".into()),
        "original prompt".into(),
        Some("once".into()),
        Some(60_000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    let timer_id = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .timer_id
        .clone();
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "edited prompt",
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();

    let stale = {
        let sessions = state.sessions.lock().unwrap();
        let mut spec = sessions["session_a"].timers[0].spec.clone();
        spec.prompt = "original prompt".into();
        spec
    };
    let model_timer = TimerSpec {
        timer_id: "timer_model_1".into(),
        name: "timer0".into(),
        prompt: "model job".into(),
        mode: "once".into(),
        after_ms: Some(2000),
        at: None,
        interval_ms: None,
        trigger: None,
        queue_timeout_minutes: u64::MAX,
        created_by: "model".into(),
        allow_agent_edit: true,
    };
    merge_session_timers_from_core(&state, "session_a", &[stale, model_timer], "created", None)
        .unwrap();

    let timers = state.sessions.lock().unwrap()["session_a"].timers.clone();
    let kept = timers.iter().find(|t| t.spec.timer_id == timer_id).unwrap();
    assert_eq!(kept.spec.prompt, "edited prompt");
    assert!(timers.iter().any(|t| t.spec.timer_id == "timer_model_1"));
    let persisted = std::fs::read(timers_path(&state, "session_a").unwrap()).unwrap();
    let persisted = String::from_utf8_lossy(&persisted);
    assert!(
        persisted.contains("edited prompt"),
        "the stale merge must not repersist the pre-edit prompt"
    );
    assert!(!persisted.contains("original prompt"));
}

#[test]
fn web_timer_core_deletion_honors_user_agent_permission() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("open".into()),
        "open prompt".into(),
        Some("once".into()),
        Some(60_000),
        None,
        None,
        None,
        0,
        true,
    )
    .unwrap();
    let open_spec = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .clone();
    // An explicit agent deletion removes the user timer instead of being
    // mistaken for a creation whose TimerSync is still queued.
    merge_session_timers_from_core(&state, "session_a", &[], "deleted", Some(&open_spec)).unwrap();
    assert!(state.sessions.lock().unwrap()["session_a"]
        .timers
        .is_empty());

    create_session_timer(
        &state,
        "session_a",
        Some("locked".into()),
        "locked prompt".into(),
        Some("once".into()),
        Some(60_000),
        None,
        None,
        None,
        0,
        false,
    )
    .unwrap();
    let locked_spec = state.sessions.lock().unwrap()["session_a"].timers[0]
        .spec
        .clone();
    assert!(!locked_spec.allow_agent_edit);
    // Defense in depth: even a stray deletion event cannot remove a timer the
    // user made read-only for the agent.
    merge_session_timers_from_core(&state, "session_a", &[], "deleted", Some(&locked_spec))
        .unwrap();
    let timers = state.sessions.lock().unwrap()["session_a"].timers.clone();
    assert_eq!(
        timers.len(),
        1,
        "agent changes disabled must keep the timer"
    );
    assert_eq!(timers[0].spec.name, "locked");

    // Any non-deletion event still keeps user timers missing from Core's
    // reported set (in-flight creation race guard).
    merge_session_timers_from_core(&state, "session_a", &[], "created", None).unwrap();
    assert_eq!(state.sessions.lock().unwrap()["session_a"].timers.len(), 1);
}

#[test]
fn web_timer_fire_due_enqueues_into_active_turn() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("tick".into()),
        "do the thing".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    // Simulate a turn in flight: pending_turn_id alone satisfies the
    // enqueue precondition without a live worker.
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.pending_turn_id = Some("turn_fake_active".into());
        session.timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions["session_a"];
        // once timer removed after successful delivery.
        assert!(session.timers.is_empty());
        assert_eq!(session.message_queue.projection().items.len(), 1);
        assert_eq!(
            session.message_queue.projection().items[0].payload.text,
            "[timer:tick] do the thing"
        );
    }
    // repeat timers advance instead of being removed.
    create_session_timer(
        &state,
        "session_a",
        Some("loop".into()),
        "loop job".into(),
        Some("repeat".into()),
        Some(1000),
        None,
        Some(60_000),
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions["session_a"];
        assert_eq!(session.timers.len(), 1);
        assert!(session.timers[0].next_fire_ms > now_ms() as u64);
        assert!(session.timers[0].last_fired_ms.is_some());
        assert_eq!(session.message_queue.projection().items.len(), 2);
    }
}

#[test]
fn timer_immediate_delivery_queue_fallback_has_retry_deadline() {
    let state = routing_test_state();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut("session_a").unwrap().pending_turn_id = Some("turn_fake_active".into());
    }
    assert!(enqueue_timer_fire(
        &state,
        "session_a",
        "timer_immediate",
        "[timer:immediate] retry me".to_string(),
        0,
    ));
    let sessions = state.sessions.lock().unwrap();
    let item = &sessions["session_a"].message_queue.projection().items[0];
    let deadline = item
        .payload
        .dispatch_deadline_ms
        .expect("immediate fallback must not wait for a turn boundary");
    assert!(deadline <= now_ms() as u64 + 1_000);
}

#[test]
fn web_timer_fire_due_idle_session_starts_new_timer_turn() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("wakeup".into()),
        "deliver me as a turn".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut("session_a").unwrap().timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions["session_a"];
    // once timer is consumed by delivery.
    assert!(session.timers.is_empty());
    // The prompt became a real turn entry with the timer kind. (Without a
    // live worker the dispatch step falls back to the queue; that fallback
    // is environment detail, not what this test pins down.)
    let turn = session
        .turns
        .iter()
        .find(|turn| turn.user_entries.iter().any(|entry| entry.kind == "timer"))
        .expect("timer turn entry");
    let entry = turn
        .user_entries
        .iter()
        .find(|entry| entry.kind == "timer")
        .unwrap();
    assert_eq!(entry.text, "[timer:wakeup] deliver me as a turn");
}

#[test]
fn web_timer_serde_flattens_spec_fields() {
    let timer = web_timer_fixture("flat", "once", 99);
    let value = serde_json::to_value(&timer).unwrap();
    assert_eq!(value["name"], "flat");
    assert_eq!(value["prompt"], "prompt flat");
    assert_eq!(value["created_by"], "user");
    assert_eq!(value["enabled"], true);
    assert_eq!(value["next_fire_ms"], 99);
    let parsed: WebTimer = serde_json::from_value(value).unwrap();
    assert_eq!(parsed, timer);
}

// ---------------------------------------------------------------------------
// Timers: real-worker end-to-end (spawned CoreSessionWorker + injected model)
// ---------------------------------------------------------------------------

struct TimerPromptCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for TimerPromptCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response("<final_answer>timer turn done</final_answer>"),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct BlockingTimerQueueModel {
    calls: Arc<AtomicUsize>,
    prompts: Arc<Mutex<Vec<String>>>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl ModelClient for BlockingTimerQueueModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            let (lock, release) = &*self.release;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = release.wait(released).unwrap();
            }
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: confirmed_xml_response("<final_answer>timer queue delivered</final_answer>"),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct TimerToolCallModel {
    calls: u8,
}

impl ModelClient for TimerToolCallModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        // Round 1: call the timer tool through the XML protocol. The child
        // element text form exercises the same parsing a real model uses.
        let content = if self.calls == 1 {
            "<ASSISTANT><free_talk>Scheduling a reminder.</free_talk><actions><timer_after name=\"schedule reminder\"><name>build-watch</name><prompt>check the long build</prompt><delay_ms>60000</delay_ms></timer_after></actions></ASSISTANT>".to_string()
        } else {
            confirmed_xml_response("<final_answer>Reminder scheduled.</final_answer>")
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 10,
                completion_tokens: 2,
                total_tokens: 12,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

fn register_timer_model_worker<M>(state: &AppState, model: M, label: &str) -> String
where
    M: ModelClient + Send + 'static,
{
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("timer_session");
    let context_id = test_context_id(&session_id);
    let worker_dir = std::env::temp_dir().join(format!("timem_web_timer_{label}_{}", now_ms()));
    std::fs::create_dir_all(&worker_dir).unwrap();
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &worker_dir,
    );
    let config = state.template.settings.lock().unwrap().config.clone();
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(
                &worker_dir,
                worker_dir.join("audit.json"),
                "test-web",
                "local",
            ),
            session_id.clone(),
            context_id.clone(),
            Some(format!("Timer {label}")),
            None,
            model,
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, format!("Timer {label}"));
    session.current_dir = worker_dir.display().to_string();
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: worker_dir.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);
    session_id
}

fn shutdown_timer_workers(state: &AppState) {
    let manager = {
        let mut guard = state.manager.lock().unwrap();
        std::mem::replace(&mut *guard, CoreSessionWorkerManager::new())
    };
    manager.shutdown_all().unwrap();
}

fn drain_until(state: &AppState, deadline_ms: u64, ready: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    loop {
        for (event_session_id, context_id, worker_id, event) in drain_worker_events(state) {
            handle_scoped_worker_event(state, &event_session_id, &context_id, &worker_id, event);
        }
        if ready() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn real_worker_timer_fire_delivers_prompt_and_completes_turn() {
    let state = routing_test_state();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let session_id = register_timer_model_worker(
        &state,
        TimerPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
        "fire",
    );

    create_session_timer(
        &state,
        &session_id,
        Some("tick".into()),
        "do the timed job".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    // Force the timer due on the next scheduler tick.
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&session_id).unwrap().timers[0].next_fire_ms = 0;
    }

    fire_due_timers(&state);

    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session.state == "ready"
                && session.timers.is_empty()
                && session
                    .messages
                    .iter()
                    .any(|message| message.text == "timer turn done")
        },
        "timer-fired turn to finish",
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        // The fired prompt reached the real model inside a real turn.
        assert!(
            prompts
                .lock()
                .unwrap()
                .iter()
                .any(|prompt| prompt.contains("[timer:tick] do the timed job")),
            "model never received the fired timer prompt"
        );
        // The once timer was consumed and its turn carries the timer kind.
        assert!(session.timers.is_empty());
        assert!(session.message_queue.is_empty());
        assert!(session
            .turns
            .iter()
            .any(|turn| { turn.user_entries.iter().any(|entry| entry.kind == "timer") }));
    }
    shutdown_timer_workers(&state);
}

#[test]
fn real_worker_timer_queue_timeout_appends_to_active_turn_without_turn_boundary() {
    let state = routing_test_state();
    let calls = Arc::new(AtomicUsize::new(0));
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let session_id = register_timer_model_worker(
        &state,
        BlockingTimerQueueModel {
            calls: Arc::clone(&calls),
            prompts: Arc::clone(&prompts),
            release: Arc::clone(&release),
        },
        "queue_timeout",
    );
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "hold the turn".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            sessions[&session_id].active_turn_id.is_some() && calls.load(Ordering::SeqCst) > 0
        },
        "blocking active turn",
    );

    create_session_timer(
        &state,
        &session_id,
        Some("deadline".into()),
        "deliver at deadline".into(),
        None,
        Some(60_000),
        None,
        None,
        None,
        1,
        true,
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&session_id).unwrap().timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    let (command_id, mut payload) = {
        let sessions = state.sessions.lock().unwrap();
        let queue = &sessions[&session_id].message_queue;
        assert_eq!(queue.len(), 1, "active timer must wait in the queue");
        let item = &queue.projection().items[0];
        assert!(
            item.payload.dispatch_deadline_ms.is_some(),
            "positive queue timeout must carry a wall-clock deadline"
        );
        (item.command_id.clone(), item.payload.clone())
    };
    payload.dispatch_deadline_ms = Some(1);
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions
            .get_mut(&session_id)
            .unwrap()
            .message_queue
            .update_payload(&command_id, payload)
            .unwrap();
    }
    dispatch_timed_out_queue_intents(&state);
    // The scheduler runs repeatedly; a delivered entry must not be appended twice.
    dispatch_timed_out_queue_intents(&state);
    let (queue_empty, timer_entry_count) = {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        let active_turn_id = session.active_turn_id.as_deref().unwrap_or_default();
        let count = session
            .turns
            .iter()
            .find(|turn| turn.turn_id == active_turn_id)
            .map(|turn| {
                turn.user_entries
                    .iter()
                    .filter(|entry| {
                        entry.kind == "supplement"
                            && entry.text == "[timer:deadline] deliver at deadline"
                    })
                    .count()
            })
            .unwrap_or(0);
        (session.message_queue.is_empty(), count)
    };
    {
        let (lock, release) = &*release;
        *lock.lock().unwrap() = true;
        release.notify_all();
    }
    assert!(
        queue_empty,
        "expired timer must leave the queue without waiting for turn completion"
    );
    assert_eq!(
        timer_entry_count, 1,
        "expired timer must enter the active turn immediately exactly once"
    );
    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session.state == "ready"
                && session
                    .turns
                    .iter()
                    .any(|turn| turn.final_answer.as_deref() == Some("timer queue delivered"))
        },
        "timer queue supplement to finish",
    );
    assert!(
        prompts
            .lock()
            .unwrap()
            .iter()
            .any(|prompt| prompt.contains("[timer:deadline] deliver at deadline")),
        "the supplement must reach a model request"
    );
    shutdown_timer_workers(&state);
}

#[test]
fn real_worker_timer_tool_call_projects_into_web_timers() {
    let state = routing_test_state();
    let session_id = register_timer_model_worker(&state, TimerToolCallModel { calls: 0 }, "tool");

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::TurnSubmit {
            session_id: session_id.clone(),
            text: "schedule a reminder".to_string(),
            input_kind: None,
            source_turn_id: None,
            attachment_ids: None,
            role_id: None,
            role_ids: Vec::new(),
        },
    )
    .unwrap();

    drain_until(
        &state,
        20_000,
        || {
            let sessions = state.sessions.lock().unwrap();
            let session = &sessions[&session_id];
            session.state == "ready"
                && session
                    .messages
                    .iter()
                    .any(|message| message.text == "Reminder scheduled.")
        },
        "timer tool-call turn to finish",
    );

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[&session_id];
        let timers = &session.timers;
        assert_eq!(
            timers.len(),
            1,
            "model timer must be projected: {timers:#?}"
        );
        assert_eq!(timers[0].spec.created_by, "model");
        assert_eq!(timers[0].spec.name, "build-watch");
        assert_eq!(timers[0].spec.prompt, "check the long build");
        assert_eq!(timers[0].spec.after_ms, Some(60000));
        assert!(timers[0].enabled);
        assert!(timers[0].next_fire_ms > now_ms() as u64);
        // The chat carries a core.timer topic event for the timeline.
        assert!(session.turns.iter().any(|turn| {
            turn.events.iter().any(|event| {
                event.source == "core_topic"
                    && event.payload["topic"]["name"]
                        .as_str()
                        .is_some_and(|name| name == "core.timer")
            })
        }));
    }
    // Persisted projection matches the session state.
    let persisted = load_session_timers(&state, &session_id);
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].spec.created_by, "model");
    shutdown_timer_workers(&state);
}

#[test]
fn web_snapshot_serializes_documented_input_modalities_for_every_catalog_model() {
    let state = routing_test_state();
    let snapshot = serde_json::to_value(snapshot_for(&state, TEST_PORT)).unwrap();
    let catalog = snapshot["server"]["model_catalog"]
        .as_array()
        .expect("model_catalog array");
    // The web attachment warning depends on this projection; a struct rename
    // or silent field drop must fail here, not in the UI.
    for model in catalog {
        let modalities = model["input_modalities"]
            .as_array()
            .unwrap_or_else(|| panic!("missing input_modalities on {}", model["id"]));
        assert!(!modalities.is_empty(), "{}", model["id"]);
        assert!(
            modalities
                .iter()
                .all(|m| matches!(m.as_str(), Some("text" | "image" | "video" | "file"))),
            "{}",
            model["id"]
        );
    }
    let glm = catalog
        .iter()
        .find(|m| m["id"] == "z-glm5.3")
        .expect("z-glm5.3 entry");
    assert_eq!(glm["input_modalities"], serde_json::json!(["text"]));
    let flash = catalog
        .iter()
        .find(|m| m["id"] == "z-glm5.3-flash")
        .expect("z-glm5.3-flash entry");
    assert_eq!(
        flash["input_modalities"],
        serde_json::json!(["text", "image", "video", "file"])
    );
    let latest = catalog
        .iter()
        .find(|m| m["id"] == "z-glm5.4")
        .expect("z-glm5.4 entry");
    assert_eq!(
        latest["input_modalities"],
        serde_json::json!(["text", "image"])
    );
}

#[test]
fn web_timer_update_prompt_preserves_schedule_and_persists() {
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("work".into()),
        "original prompt".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    let (timer_id, next_fire, enabled) = {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        (
            timer.spec.timer_id.clone(),
            timer.next_fire_ms,
            timer.enabled,
        )
    };
    // Empty and whitespace-only prompts are rejected.
    assert!(update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "  ",
        None,
        None,
        None,
        None,
        None,
        None,
        None
    )
    .unwrap_err()
    .contains("prompt_required"));
    // Oversized prompts are rejected.
    assert!(update_session_timer(
        &state,
        "session_a",
        &timer_id,
        &"x".repeat(8001),
        None,
        None,
        None,
        None,
        None,
        None,
        None
    )
    .unwrap_err()
    .contains("timer_prompt_too_long"));
    // Unknown timer/session ids fail closed.
    assert!(update_session_timer(
        &state,
        "session_a",
        "missing",
        "p",
        None,
        None,
        None,
        None,
        None,
        None,
        None
    )
    .unwrap_err()
    .contains("timer_not_found"));
    assert!(update_session_timer(
        &state, "missing", &timer_id, "p", None, None, None, None, None, None, None,
    )
    .unwrap_err()
    .contains("session_not_found"));
    // Valid edit trims, persists, and keeps schedule state untouched.
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "  revised prompt  ",
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        let timer = &sessions["session_a"].timers[0];
        assert_eq!(timer.spec.prompt, "revised prompt");
        assert_eq!(timer.next_fire_ms, next_fire);
        assert_eq!(timer.enabled, enabled);
    }
    // Identical prompt is a no-op success (no churn).
    update_session_timer(
        &state,
        "session_a",
        &timer_id,
        "revised prompt",
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    // persisted projection carries the new prompt.
    let persisted = load_session_timers(&state, "session_a");
    assert_eq!(persisted[0].spec.prompt, "revised prompt");
}

#[test]
fn web_timer_fire_immediate_contrasts_with_queue_delivery() {
    // Same scenario for both modes: idle session, one message already queued.
    // Without a live worker the submit dispatch falls back to the queue
    // (environment detail, not pinned); the product difference pinned here is
    // the turn: immediate mode puts the prompt into the conversation right
    // away instead of waiting behind queued messages.
    let state = routing_test_state();
    create_session_timer(
        &state,
        "session_a",
        Some("urgent".into()),
        "urgent job".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        0,
        true,
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session
            .message_queue
            .enqueue(
                "queued_1",
                WebNextTurnPayload {
                    send_after_cancel: false,
                    turn_id: "web_turn_q1".into(),
                    created_at_ms: now_ms(),
                    text: "queued work".into(),
                    attachments: Vec::new(),
                    worker_roles: Vec::new(),
                    dispatch_deadline_ms: None,
                },
            )
            .unwrap();
        session.timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions["session_a"];
        assert!(session.timers.is_empty(), "once timer consumed");
        let urgent_turn = session.turns.iter().any(|turn| {
            turn.user_entries
                .iter()
                .any(|entry| entry.kind == "timer" && entry.text == "[timer:urgent] urgent job")
        });
        assert!(urgent_turn, "immediate timer must enter the conversation");
    }

    // Default mode under the same conditions only enqueues behind the queue.
    create_session_timer(
        &state,
        "session_a",
        Some("patient".into()),
        "patient job".into(),
        None,
        Some(1000),
        None,
        None,
        None,
        u64::MAX,
        true,
    )
    .unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session_a").unwrap();
        session.timers[0].next_fire_ms = 0;
    }
    fire_due_timers(&state);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions["session_a"];
        assert!(session.timers.is_empty(), "once timer consumed");
        let patient_turn = session.turns.iter().any(|turn| {
            turn.user_entries
                .iter()
                .any(|entry| entry.text == "[timer:patient] patient job")
        });
        assert!(
            !patient_turn,
            "queued delivery must not create a turn behind the queue"
        );
        let texts: Vec<&str> = session
            .message_queue
            .projection()
            .items
            .iter()
            .map(|item| item.payload.text.as_str())
            .collect();
        assert!(texts.contains(&"[timer:patient] patient job"), "{texts:?}");
    }
}

fn mailbox_test_entry(id: &str, dir: &str, peer: &str, state: &str) -> MailboxEntry {
    MailboxEntry {
        id: id.to_string(),
        dir: dir.to_string(),
        peer: peer.to_string(),
        created_at_ms: 0,
        state: state.to_string(),
        notified: state != "sent",
        receipt_sent: dir == "out" || state == "read",
        resp_timeout_secs: 300,
    }
}

fn mailbox_test_body(state: &AppState, id: &str, from: &str, to: &str, msg: &str) {
    store_mem_mail(
        state,
        &MemMail {
            id: id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            msg: msg.to_string(),
            created_at_ms: 0,
        },
    )
    .unwrap();
}

#[test]
fn mailbox_prune_caps_indexes_and_preserves_pending_evidence() {
    let mut entries = vec![
        mailbox_test_entry("m1", "in", "mb-from", "read"),
        mailbox_test_entry("m2", "in", "mb-from", "queued"),
        {
            let mut entry = mailbox_test_entry("m3", "in", "mb-from", "read");
            entry.receipt_sent = false;
            entry
        },
    ];
    entries
        .extend((0..200).map(|i| mailbox_test_entry(&format!("old{i}"), "in", "mb-from", "read")));
    entries.extend((0..205).map(|i| {
        let mut entry = mailbox_test_entry(
            &format!("s{i}"),
            "out",
            "mb-to",
            if i == 0 { "sent" } else { "read" },
        );
        entry.created_at_ms = i as u128;
        entry.notified = i != 0;
        entry
    }));

    assert!(prune_mailbox_entries(&mut entries));
    assert_eq!(
        entries.iter().filter(|entry| entry.dir == "in").count(),
        200,
        "the cap is reached while the two protected evidence entries survive"
    );
    assert_eq!(
        entries.iter().filter(|entry| entry.dir == "out").count(),
        200
    );
    assert!(!entries.iter().any(|entry| entry.id == "m1"));
    assert!(entries.iter().any(|entry| entry.id == "m2"));
    assert!(entries.iter().any(|entry| entry.id == "m3"));
    assert!(entries.iter().any(|entry| entry.id == "s0"));
    assert!(entries.iter().any(|entry| entry.id == "s204"));
    assert!(!prune_mailbox_entries(&mut entries));
}

#[test]
fn mailbox_snapshot_assembles_bodies_and_counts_unread() {
    let (_guard, app, _session_id) = mailbox_e2e_setup("mailbox_e2e_snapshot");
    for (id, from, to, msg) in [
        ("m1", "mb-from", "mb-abcd", "first body"),
        ("m2", "mb-from", "mb-abcd", "second body"),
        ("s1", "mb-abcd", "mb-peer", "outgoing body"),
    ] {
        mailbox_test_body(&app, id, from, to, msg);
    }
    let mailbox = MailboxState {
        mailbox_name: "mb-abcd".to_string(),
        entries: vec![
            mailbox_test_entry("m1", "in", "mb-from", "queued"),
            mailbox_test_entry("m2", "in", "mb-from", "read"),
            mailbox_test_entry("s1", "out", "mb-peer", "sent"),
        ],
    };
    let snapshot = mailbox_snapshot(&app, &mailbox);
    assert_eq!(snapshot.unread, 1);
    assert_eq!(snapshot.mailbox_name, "mb-abcd");
    assert_eq!(snapshot.mails.len(), 2);
    assert_eq!(snapshot.mails[0].msg, "first body");
    assert!(!snapshot.mails[0].delivered && !snapshot.mails[0].read);
    assert!(snapshot.mails[1].delivered && snapshot.mails[1].read);
    assert_eq!(snapshot.sent.len(), 1);
    assert_eq!(snapshot.sent[0].msg, "outgoing body");
    let raw = serde_json::to_string(&mailbox).unwrap();
    assert!(!raw.contains("first body") && !raw.contains("outgoing body"));
}

#[test]
fn mailbox_commands_lane_to_their_session() {
    let clear: BrowserCommand = serde_json::from_value(json!({
        "type": "mailbox_clear",
        "session_id": "session_b"
    }))
    .unwrap();
    assert_eq!(
        clear.command.mutation_lane().as_deref(),
        Some("session:session_b")
    );
    let get: BrowserCommand = serde_json::from_value(json!({
        "type": "mailbox_get",
        "session_id": "session_c"
    }))
    .unwrap();
    assert_eq!(
        get.command.mutation_lane().as_deref(),
        Some("session:session_c")
    );
}

#[test]
fn mailbox_receipt_application_is_idempotent_and_reconciles_timeouts() {
    let mut timed_out = mailbox_test_entry("t1", "out", "mb-b", "timeout");
    timed_out.notified = true;
    let mut waiting = mailbox_test_entry("w1", "out", "mb-c", "sent");
    waiting.notified = false;
    let mut mailbox = MailboxState {
        mailbox_name: "mb-a".to_string(),
        entries: vec![timed_out, waiting],
    };
    let receipt = |id: &str, status: &str| crate::mailbox::MailboxMail {
        id: format!("r-{id}"),
        from: "mb-a".to_string(),
        to: "mb-b".to_string(),
        msg: String::new(),
        created_at_ms: 0,
        queue_timeout_secs: 0,
        resp_timeout_secs: -1,
        kind: "receipt".to_string(),
        receipt_for: Some(id.to_string()),
        receipt_status: Some(status.to_string()),
    };
    assert!(apply_mailbox_receipt(&mut mailbox, &receipt("t1", "read")));
    assert_eq!(mailbox.entries[0].state, "read");
    assert!(!mailbox.entries[0].notified);
    assert!(!apply_mailbox_receipt(&mut mailbox, &receipt("t1", "read")));
    assert!(apply_mailbox_receipt(
        &mut mailbox,
        &receipt("w1", "timeout")
    ));
    assert_eq!(mailbox.entries[1].state, "timeout");
    assert!(!apply_mailbox_receipt(
        &mut mailbox,
        &receipt("w1", "failed")
    ));
    assert!(!apply_mailbox_receipt(
        &mut mailbox,
        &receipt("ghost", "read")
    ));
}

#[test]
fn mailbox_terminal_notices_surface_once() {
    let sent = |status: &str, notified: bool| {
        let mut entry = mailbox_test_entry("m1", "out", "mb-b", status);
        entry.notified = notified;
        entry
    };
    assert!(mailbox_terminal_notice(&sent("sent", false)).is_none());
    for status in ["read", "timeout", "discarded", "failed"] {
        let notice = mailbox_terminal_notice(&sent(status, false)).expect(status);
        assert!(notice.starts_with("[mailbox]"), "{notice}");
        assert!(notice.contains("m1"), "{notice}");
    }
    assert!(mailbox_terminal_notice(&sent("timeout", true)).is_none());
}

#[test]
fn mailbox_deadline_reached_honors_zero_negative_and_boundary() {
    assert!(mailbox_deadline_reached(0, 0, 0));
    assert!(!mailbox_deadline_reached(1_000, 1, 1_999));
    assert!(mailbox_deadline_reached(1_000, 1, 2_000));
    assert!(!mailbox_deadline_reached(0, -1, u128::MAX));
}

// ===== Mailbox end-to-end delivery, receipt and notice guards =====
// These tests run against a fake HOME and never touch the developer's spool.
static MAILBOX_E2E_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Any test that directly or indirectly triggers `restore_stored_sessions`
/// (whose one-time spool sweep reads the HOME-derived mailbox root) must hold
/// this guard, so it cannot interleave with the mailbox-e2e tests that
/// repoint the process-global HOME at a per-test fake home. Without the
/// mutual exclusion a foreign sweep can claim another test's acquired
/// `mb-` directory first and strand its envelopes before the identity pass.
fn home_sandbox_guard() -> std::sync::MutexGuard<'static, ()> {
    MAILBOX_E2E_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct MailboxE2eGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    original_home: Option<PathBuf>,
    original_max_bytes: Option<String>,
    original_max_files: Option<String>,
    original_orphan_grace: Option<String>,
}

impl Drop for MailboxE2eGuard {
    fn drop(&mut self) {
        match self.original_home.take() {
            Some(home) => std::env::set_var("HOME", home),
            None => std::env::remove_var("HOME"),
        }
        match self.original_max_bytes.take() {
            Some(value) => std::env::set_var("TIMEM_MAILBOX_MAX_BYTES", value),
            None => std::env::remove_var("TIMEM_MAILBOX_MAX_BYTES"),
        }
        match self.original_max_files.take() {
            Some(value) => std::env::set_var("TIMEM_MAILBOX_MAX_FILES", value),
            None => std::env::remove_var("TIMEM_MAILBOX_MAX_FILES"),
        }
        match self.original_orphan_grace.take() {
            Some(value) => std::env::set_var("TIMEM_MAILBOX_ORPHAN_GRACE_SECS", value),
            None => std::env::remove_var("TIMEM_MAILBOX_ORPHAN_GRACE_SECS"),
        }
    }
}

fn mailbox_e2e_setup(worker_label: &'static str) -> (MailboxE2eGuard, AppState, String) {
    let lock = home_sandbox_guard();
    let original_home = std::env::var("HOME").ok().map(PathBuf::from);
    let fake_home = std::env::temp_dir().join(unique_web_id("mailbox_e2e_home"));
    std::fs::create_dir_all(&fake_home).unwrap();
    std::env::set_var("HOME", &fake_home);
    let guard = MailboxE2eGuard {
        _lock: lock,
        original_home,
        original_max_bytes: std::env::var("TIMEM_MAILBOX_MAX_BYTES").ok(),
        original_max_files: std::env::var("TIMEM_MAILBOX_MAX_FILES").ok(),
        original_orphan_grace: std::env::var("TIMEM_MAILBOX_ORPHAN_GRACE_SECS").ok(),
    };
    let state = routing_test_state();
    let session_id = register_real_worker(&state, worker_label);
    (guard, state, session_id)
}

fn e2e_spool() -> PathBuf {
    crate::mailbox::mailbox_spool_root()
}

fn e2e_mail(
    id: &str,
    from: &str,
    to: &str,
    queue_timeout_secs: i64,
    resp_timeout_secs: i64,
) -> crate::mailbox::MailboxMail {
    crate::mailbox::MailboxMail {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        msg: format!("msg-{id}"),
        created_at_ms: 0,
        queue_timeout_secs,
        resp_timeout_secs,
        kind: "mail".to_string(),
        receipt_for: None,
        receipt_status: None,
    }
}

fn e2e_receipt(id: &str, from: &str, to: &str, for_id: &str) -> crate::mailbox::MailboxMail {
    crate::mailbox::MailboxMail {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        msg: format!("mail {for_id}: read"),
        created_at_ms: 0,
        queue_timeout_secs: 0,
        resp_timeout_secs: -1,
        kind: "receipt".to_string(),
        receipt_for: Some(for_id.to_string()),
        receipt_status: Some("read".to_string()),
    }
}

fn e2e_inbox(name: &str) -> PathBuf {
    crate::mailbox::mailbox_spool_dir(&e2e_spool(), name)
}

#[test]
fn mailbox_tick_intake_is_idempotent_and_acknowledges_read_mail() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_intake");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("mail_a", "mb-peer1", &self_name, -1, -1),
    )
    .unwrap();
    mailbox_tick(&state);

    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    let entry = &mailbox.entries[0];
    assert_eq!(entry.id, "mail_a");
    assert_eq!(entry.dir, "in");
    assert_eq!(entry.state, "read");
    assert!(entry.receipt_sent);
    assert_eq!(load_mem_mail(&state, "mail_a").unwrap().msg, "msg-mail_a");
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());
    let back = crate::mailbox::scan_mails(&e2e_inbox("mb-peer1"));
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].1.kind, "receipt");
    assert_eq!(back[0].1.receipt_for.as_deref(), Some("mail_a"));
    assert!(state.sessions.lock().unwrap()[&session_id]
        .turns
        .iter()
        .any(|turn| turn.user_entries.iter().any(|entry| {
            entry.text.contains("[mailbox] mb-peer1 发来 mail") && entry.text.contains("msg-mail_a")
        })));

    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("mail_a", "mb-peer1", &self_name, -1, -1),
    )
    .unwrap();
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());
}

#[test]
fn mailbox_send_receipt_wait_folds_fast_reads_and_falls_back() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_send_receipt_wait");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;

    // Case 1: a synchronous local receiver folds the read receipt into the
    // send action result; the tick must never re-deliver it as a notice.
    std::env::set_var("TIMEM_MAILBOX_RECEIPT_WAIT_MS", "2000");
    let (mail_id, initially_read) = handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": self_name, "msg": "consume me"}),
    )
    .expect("send should succeed");
    assert!(initially_read, "local delivery is synchronous: {mail_id}");
    {
        let mailbox = load_mailbox_state(&state, &session_id).unwrap();
        let entry = mailbox
            .entries
            .iter()
            .find(|entry| entry.dir == "out" && entry.id == mail_id)
            .expect("out entry recorded");
        assert_eq!(entry.state, "read");
        assert!(
            entry.notified,
            "notice folded into the action result, tick must not re-deliver"
        );
    }
    mailbox_tick(&state);
    let status_notices = state.sessions.lock().unwrap()[&session_id]
        .turns
        .iter()
        .flat_map(|turn| turn.user_entries.iter())
        .filter(|entry| entry.kind == "mailbox_status")
        .count();
    assert_eq!(
        status_notices, 0,
        "the consumed receipt must not re-appear as a notice"
    );

    // Case 2: no receipt inside the window keeps the fallback path intact.
    std::env::set_var("TIMEM_MAILBOX_RECEIPT_WAIT_MS", "0");
    // The peer inbox must exist or the send fails outright. A non-compact
    // legacy address is kept verbatim, so the spool location is unchanged.
    std::fs::create_dir_all(e2e_inbox("mb-faraway")).unwrap();
    let (mail_id2, initially_read2) = handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": "mb-faraway", "msg": "slow receiver"}),
    )
    .expect("send should succeed");
    assert!(!initially_read2);
    {
        let mailbox = load_mailbox_state(&state, &session_id).unwrap();
        let entry = mailbox
            .entries
            .iter()
            .find(|entry| entry.dir == "out" && entry.id == mail_id2)
            .expect("out entry recorded");
        assert_eq!(entry.state, "sent");
        assert!(
            !entry.notified,
            "the notice stays deliverable after the window"
        );
    }
    std::env::remove_var("TIMEM_MAILBOX_RECEIPT_WAIT_MS");
}

#[test]
fn mailbox_send_dispatch_off_bridge_folds_local_reads_and_serializes() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_dispatch");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    // Synchronous test context: no tokio runtime, so the dispatch must fall
    // back to the inline path. The local receiver consumes synchronously, so
    // the fast-read window still folds the receipt into the handshake reply.
    std::env::set_var("TIMEM_MAILBOX_RECEIPT_WAIT_MS", "2000");
    // The topic scope must match the bridge parameters or the Topics loop
    // skips the event as a scope mismatch before the mailbox branch runs.
    let event = CoreSessionWorkerEvent::Topics(vec![agent_core::host::mailbox_send_topic_event(
        &session_id,
        &self_name,
        "dispatch me",
        300,
        600,
        "dispatch_req_1",
    )
    .with_worker_scope("ctx", "worker")]);
    dispatch_mailbox_send_event(&state, &session_id, "ctx", "worker", event);
    {
        let mailbox = load_mailbox_state(&state, &session_id).unwrap();
        let entry = mailbox
            .entries
            .iter()
            .find(|entry| entry.dir == "out")
            .expect("out entry recorded");
        assert_eq!(entry.state, "read");
        assert!(
            entry.notified,
            "local fast read folded on the dispatch path"
        );
    }
    // Same-session lane: the second send appends its own entry; both survive
    // on the shared mailbox state file.
    let event2 = CoreSessionWorkerEvent::Topics(vec![agent_core::host::mailbox_send_topic_event(
        &session_id,
        &self_name,
        "dispatch me again",
        300,
        600,
        "dispatch_req_2",
    )
    .with_worker_scope("ctx", "worker")]);
    dispatch_mailbox_send_event(&state, &session_id, "ctx", "worker", event2);
    let outs = load_mailbox_state(&state, &session_id)
        .unwrap()
        .entries
        .iter()
        .filter(|entry| entry.dir == "out")
        .count();
    assert_eq!(outs, 2, "both dispatched sends persist their entries");
    std::env::remove_var("TIMEM_MAILBOX_RECEIPT_WAIT_MS");
}

#[test]
fn unconsumed_supplement_handoff_keeps_runtime_origin() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_handoff_system");
    // An all-system batch (mailbox delivery supplements handed over by a
    // finishing turn) must replay through the system turn channel and record
    // the mailbox origin kind, not degrade into a user task entry (## USER
    // plus a user timestamp).
    let system_batch = vec![timem_session::UnconsumedSupplement {
        manual_context_compress: false,
        system_input: true,
        text: "[mailbox] mb-x 发来 mail:\nhello".to_string(),
        additional_context: None,
        command_id: None,
    }];
    let turn = submit_unconsumed_supplement_handoff(&state, &session_id, &system_batch)
        .expect("system handoff submits");
    assert_eq!(turn.user_entries.len(), 1);
    assert_eq!(
        turn.user_entries[0].kind, "mailbox",
        "runtime-originated handoff keeps the mailbox kind"
    );
}

#[test]
fn unconsumed_supplement_handoff_mixed_batch_keeps_user_origin() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_handoff_mixed");
    // A batch mixed with real user input stays on the user channel: the
    // entries keep the task/supplement origin kinds. One setup per test: the
    // e2e lock is not re-entrant.
    let mixed_batch = vec![
        timem_session::UnconsumedSupplement {
            manual_context_compress: false,
            system_input: true,
            text: "[mailbox] mb-x 发来 mail:\nhello".to_string(),
            additional_context: None,
            command_id: None,
        },
        timem_session::UnconsumedSupplement {
            manual_context_compress: false,
            system_input: false,
            text: "用户手动补充".to_string(),
            additional_context: None,
            command_id: None,
        },
    ];
    let turn = submit_unconsumed_supplement_handoff(&state, &session_id, &mixed_batch)
        .expect("mixed handoff submits");
    assert_eq!(turn.user_entries[0].kind, "task");
    assert_eq!(turn.user_entries[1].kind, "supplement");
}

#[test]
fn mailbox_tick_delivers_all_mail_immediately() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_queue");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    for id in ["mail_due", "mail_wait"] {
        crate::mailbox::write_mail(&e2e_spool(), &e2e_mail(id, "mb-peer2", &self_name, 0, -1))
            .unwrap();
    }
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 2);
    assert!(mailbox
        .entries
        .iter()
        .all(|entry| { entry.dir == "in" && entry.state == "read" && entry.receipt_sent }));
    let delivered = state.sessions.lock().unwrap()[&session_id]
        .turns
        .iter()
        .map(|turn| {
            turn.user_entries
                .iter()
                .filter(|entry| {
                    entry.text.contains("[mailbox] ") && entry.text.contains("发来 mail")
                })
                .count()
        })
        .sum::<usize>();
    assert_eq!(delivered, 2);
}

#[test]
fn mailbox_resp_timeout_notifies_once_and_clear_preserves_pending_evidence() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_notice");
    let mut mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let mut outgoing = mailbox_test_entry("s1", "out", "mb-peer3", "sent");
    outgoing.resp_timeout_secs = 0;
    outgoing.notified = false;
    mailbox_test_body(&state, "s1", &mailbox.mailbox_name, "mb-peer3", "hello");
    mailbox.entries.push(outgoing);
    save_mailbox_state(&state, &session_id, &mailbox).unwrap();
    mailbox_tick(&state);

    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let s1 = &mailbox.entries[0];
    assert_eq!(s1.state, "timeout");
    assert!(s1.notified);
    assert!(state.sessions.lock().unwrap()[&session_id]
        .turns
        .iter()
        .any(|turn| turn
            .user_entries
            .iter()
            .any(|entry| { entry.text.contains("[mailbox] 邮件 s1") })));
    let after_first = (s1.state.clone(), s1.notified);
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(
        (
            mailbox.entries[0].state.clone(),
            mailbox.entries[0].notified
        ),
        after_first
    );

    let mut mailbox = load_mailbox_state(&state, &session_id).unwrap();
    mailbox.entries.clear();
    for (id, dir, state_name, receipt_sent, notified) in [
        ("m_pending", "in", "read", false, true),
        ("m_done", "in", "read", true, true),
        ("m_new", "in", "queued", false, true),
        ("s_sent", "out", "sent", true, false),
        ("s_old", "out", "read", true, true),
        ("s_late", "out", "timeout", true, false),
    ] {
        let mut entry = mailbox_test_entry(id, dir, "mb-peer3", state_name);
        entry.receipt_sent = receipt_sent;
        entry.notified = notified;
        mailbox.entries.push(entry);
    }
    save_mailbox_state(&state, &session_id, &mailbox).unwrap();
    handle_command_with_id(
        &state,
        TEST_PORT,
        None,
        ClientCommand::MailboxClear {
            session_id: session_id.clone(),
        },
    )
    .unwrap();
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let ids: Vec<&str> = mailbox
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(ids, vec!["m_pending", "s_sent", "s_late"]);
    assert!(crate::mailbox::scan_mails(&e2e_inbox("mb-peer3"))
        .iter()
        .any(|(_, mail)| {
            mail.receipt_status.as_deref() == Some("discarded")
                && mail.receipt_for.as_deref() == Some("m_new")
        }));
}

#[test]
fn mailbox_send_topic_adopts_the_tool_supplied_mail_id() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_send_id");
    let peer = "mb-e2e-peer-id";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({
            "to": peer,
            "msg": "same id please",
            "mail_id": "mail_00ff00ff00ff",
        }),
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(
        mailbox.entries.last().unwrap().id,
        "mail_00ff00ff00ff",
        "the Host must persist the id the tool already returned to the model"
    );
    assert!(mem_mail_exists(&state, "mail_00ff00ff00ff"));
}

#[test]
fn mailbox_send_topic_returns_the_runtime_generated_mail_id() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_send_runtime_id");
    let peer = "mb-e2e-peer-runtime-id";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    let (mail_id, _initially_read) = handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({
            "to": peer,
            "msg": "runtime id please",
            "request_id": "mailbox_send_test",
        }),
    )
    .expect("the Host must answer the send with the id it assigned");
    assert_eq!(mail_id.len(), 11, "mail_ plus 6 base36 chars");
    assert!(mail_id.starts_with("mail_"), "{mail_id}");
    assert!(
        mail_id[5..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
        "{mail_id}"
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(
        mailbox.entries.last().unwrap().id,
        mail_id,
        "the Host must persist the id it returned to the tool"
    );
}

#[test]
fn mailbox_send_topic_resolves_timeout_args_and_failed_peers() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_send");
    let peer = "mb-e2e-peer4";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": peer, "msg": "explicit", "queue_timeout_secs": 5, "resp_timeout_secs": 60}),
    );
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": peer, "msg": "legacy alias", "max_wait_secs": 7}),
    );
    handle_mailbox_send_topic(&state, &session_id, &json!({"to": peer, "msg": "defaults"}));
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": "mb-missing-peer", "msg": "nobody home"}),
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let snapshot = mailbox_snapshot(&state, &mailbox);
    let find = |msg: &str| snapshot.sent.iter().find(|sent| sent.msg == msg).unwrap();
    assert_eq!(find("explicit").status, "sent");
    assert_eq!(find("explicit").resp_timeout_secs, 60);
    assert_eq!(find("legacy alias").status, "sent");
    assert_eq!(find("defaults").status, "sent");
    assert_eq!(find("nobody home").status, "failed");
    assert_eq!(mailbox.entries.len(), 4);
    assert!(mailbox.entries.iter().all(|entry| entry.dir == "out"));

    let envelopes = crate::mailbox::scan_mails(&e2e_inbox(peer));
    assert_eq!(envelopes.len(), 3);
    let queue_of = |msg: &str| {
        envelopes
            .iter()
            .find(|(_, mail)| mail.msg == msg)
            .unwrap()
            .1
            .queue_timeout_secs
    };
    assert_eq!(queue_of("explicit"), 5);
    assert_eq!(queue_of("legacy alias"), 7);
    assert_eq!(
        queue_of("defaults"),
        agent_core::host::MAILBOX_DEFAULT_QUEUE_TIMEOUT_SECS
    );
    for sent in &snapshot.sent {
        assert_eq!(load_mem_mail(&state, &sent.id).unwrap().msg, sent.msg);
    }
}

#[test]
fn mailbox_stress_burst_receipts_timeouts_and_delivery() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_stress");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    let total = 200usize;
    let started = Instant::now();
    for i in 0..total {
        crate::mailbox::write_mail(
            &e2e_spool(),
            &e2e_mail(&format!("burst{i}"), "mb-peer5", &self_name, 0, -1),
        )
        .unwrap();
    }
    mailbox_tick(&state);
    let burst_elapsed = started.elapsed();
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), total);
    assert!(mailbox
        .entries
        .iter()
        .all(|entry| { entry.dir == "in" && entry.state == "read" && entry.receipt_sent }));
    assert_eq!(
        crate::mailbox::scan_mails(&e2e_inbox("mb-peer5")).len(),
        total
    );
    assert!(burst_elapsed < Duration::from_secs(30));

    for i in 0..total {
        crate::mailbox::write_mail(
            &e2e_spool(),
            &e2e_mail(&format!("burst{i}"), "mb-peer5", &self_name, 0, -1),
        )
        .unwrap();
    }
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), total);
    assert_eq!(
        crate::mailbox::scan_mails(&e2e_inbox("mb-peer5")).len(),
        total
    );

    let mut mailbox = load_mailbox_state(&state, &session_id).unwrap();
    mailbox.entries.retain(|entry| entry.dir == "in");
    mailbox.entries.extend((0..500).map(|i| {
        let mut entry = mailbox_test_entry(&format!("s{i}"), "out", "mb-peer5", "sent");
        entry.resp_timeout_secs = -1;
        entry.notified = false;
        entry
    }));
    save_mailbox_state(&state, &session_id, &mailbox).unwrap();
    for i in 0..500 {
        crate::mailbox::write_mail(
            &e2e_spool(),
            &e2e_receipt(&format!("rb{i}"), "mb-peer5", &self_name, &format!("s{i}")),
        )
        .unwrap();
    }
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox
        .entries
        .iter()
        .filter(|entry| entry.dir == "out")
        .all(|entry| { entry.state == "read" && entry.notified }));
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());

    let mut mailbox = load_mailbox_state(&state, &session_id).unwrap();
    mailbox.entries.retain(|entry| entry.dir == "in");
    mailbox.entries.extend((0..500).map(|i| {
        let mut entry = mailbox_test_entry(&format!("w{i}"), "out", "mb-peer5", "sent");
        entry.resp_timeout_secs = 0;
        entry.notified = true;
        entry
    }));
    save_mailbox_state(&state, &session_id, &mailbox).unwrap();
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox
        .entries
        .iter()
        .filter(|entry| entry.dir == "out")
        .all(|entry| { entry.state == "timeout" && entry.notified }));
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(
        mailbox
            .entries
            .iter()
            .filter(|entry| entry.dir == "out")
            .count(),
        200
    );
}

#[test]
fn session_upgraded_from_mailboxless_version_mints_short_address() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_upgrade");
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.mailbox_name.len(), 9);
    assert!(mailbox.entries.is_empty());
}

#[test]
fn compact_session_id_derives_mailbox_name() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_derived");
    let compact = generate_session_id(&state).unwrap();
    assert!(is_compact_session_id(&compact));
    let path = mailbox_state_path(&state, &compact).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mailbox = load_mailbox_state(&state, &compact).unwrap();
    assert_eq!(mailbox.mailbox_name, format!("id_{compact}"));
}

#[test]
fn corrupt_mailbox_state_is_backed_up_not_silently_discarded() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_corrupt");
    let path = mailbox_state_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"{not json").unwrap();
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox.entries.is_empty());
    assert_eq!(
        std::fs::read(path.with_extension("json.corrupt")).unwrap(),
        b"{not json"
    );
    assert!(serde_json::from_slice::<MailboxState>(&std::fs::read(&path).unwrap()).is_ok());
}

#[test]
fn local_recipient_delivery_never_touches_the_spool() {
    let (_guard, state, sender_sid) = mailbox_e2e_setup("mailbox_e2e_local");
    let recipient_sid = register_real_worker(&state, "mailbox_e2e_local_peer");
    let sender_name = load_mailbox_state(&state, &sender_sid)
        .unwrap()
        .mailbox_name;
    let recipient_name = load_mailbox_state(&state, &recipient_sid)
        .unwrap()
        .mailbox_name;
    handle_mailbox_send_topic(
        &state,
        &sender_sid,
        &json!({"to": recipient_name, "msg": "local hand-off"}),
    );

    let sender = load_mailbox_state(&state, &sender_sid).unwrap();
    let recipient = load_mailbox_state(&state, &recipient_sid).unwrap();
    assert_eq!(sender.entries.len(), 1);
    assert_eq!(recipient.entries.len(), 1);
    assert_eq!(sender.entries[0].id, recipient.entries[0].id);
    assert_eq!(sender.entries[0].state, "read");
    assert_eq!(recipient.entries[0].state, "read");
    assert!(recipient.entries[0].receipt_sent);
    let mail = load_mem_mail(&state, &sender.entries[0].id).unwrap();
    assert_eq!(mail.from, sender_name);
    assert_eq!(mail.to, recipient_name);
    assert_eq!(mail.msg, "local hand-off");
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&mail.from)).is_empty());
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&mail.to)).is_empty());
    let raw = std::fs::read_to_string(mailbox_state_path(&state, &recipient_sid).unwrap()).unwrap();
    assert!(!raw.contains("local hand-off"));

    let remote = "mb-e2e-remote";
    std::fs::create_dir_all(e2e_inbox(remote)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &sender_sid,
        &json!({"to": remote, "msg": "cross instance"}),
    );
    assert_eq!(crate::mailbox::scan_mails(&e2e_inbox(remote)).len(), 1);
    let sender = load_mailbox_state(&state, &sender_sid).unwrap();
    assert_eq!(sender.entries[1].state, "sent");
}

#[test]
fn mailbox_send_refuses_oversized_bodies_without_touching_the_spool() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_oversize");
    let peer = "mb-e2e-peer6";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": peer, "msg": "x".repeat(64 * 1024 + 1)}),
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert_eq!(mailbox.entries[0].state, "failed");
    assert!(load_mem_mail(&state, &mailbox.entries[0].id)
        .unwrap()
        .msg
        .starts_with("[refused oversized body:"));
    assert!(crate::mailbox::scan_mails(&e2e_inbox(peer)).is_empty());
}

#[test]
fn mailbox_spool_directory_is_self_healing_after_out_of_band_removal() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_selfheal");
    let name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    std::fs::remove_dir_all(e2e_inbox(&name)).unwrap();
    load_mailbox_state(&state, &session_id).unwrap();
    assert!(crate::mailbox::mailbox_exists(&e2e_spool(), &name));
    crate::mailbox::write_mail(&e2e_spool(), &e2e_mail("heal", "mb-peer7", &name, -1, -1)).unwrap();
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox
        .entries
        .iter()
        .any(|entry| entry.id == "heal" && entry.state == "read"));
}

#[test]
fn legacy_mailbox_load_extracts_bodies_drops_receipts_and_is_idempotent() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_legacy_load");
    let path = mailbox_state_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "mailbox_name": "mb-legacy",
            "mails": [
                {"id":"m1","from":"mb-peer","msg":"incoming body","created_at_ms":1,"read":false,"delivered":false,"receipt_sent":false},
                {"id":"r1","from":"mb-peer","msg":"receipt body","created_at_ms":2,"kind":"receipt","receipt_for":"s1","read":true,"delivered":true,"receipt_sent":true}
            ],
            "sent": [{"id":"s1","to":"mb-peer","msg":"outgoing body","created_at_ms":3,"status":"read","notified":true}]
        }))
        .unwrap(),
    )
    .unwrap();
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 2);
    assert_eq!(mailbox.entries[0].state, "queued");
    assert_eq!(mailbox.entries[1].state, "read");
    assert_eq!(load_mem_mail(&state, "m1").unwrap().msg, "incoming body");
    assert_eq!(load_mem_mail(&state, "s1").unwrap().msg, "outgoing body");
    assert!(!mem_mail_exists(&state, "r1"));
    let first = std::fs::read(&path).unwrap();
    let again = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(again.entries.len(), 2);
    assert_eq!(std::fs::read(&path).unwrap(), first);
}

#[test]
fn first_start_migrates_sessions_mailboxes_peers_history_and_spool() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_first_start");
    let store = current_session_store(&state).unwrap();
    let old_a = "session_1700000000000_0";
    let old_b = "session_1700000000001_1";
    let mut stored = Vec::new();
    for (id, name) in [(old_a, "A"), (old_b, "B")] {
        let session = agent_core::session_store::new_stored_session(
            id,
            name,
            "/work",
            StoredSessionProfile::default(),
            store.history_path_for_session(id),
        );
        store.upsert_session(&session).unwrap();
        std::fs::write(store.history_path_for_session(id), b"").unwrap();
        stored.push(session);
    }
    let path_a = store
        .metadata_path_for_session(old_a)
        .with_file_name("mailbox.json");
    let path_b = store
        .metadata_path_for_session(old_b)
        .with_file_name("mailbox.json");
    std::fs::write(
        &path_a,
        serde_json::to_vec(&json!({
            "mailbox_name":"mb-old-a", "mails":[],
            "sent":[{"id":"shared","to":"mb-old-b","msg":"same body","created_at_ms":7,"status":"read","notified":true}]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        &path_b,
        serde_json::to_vec(&json!({
            "mailbox_name":"mb-old-b",
            "mails":[{"id":"shared","from":"mb-old-a","msg":"same body","created_at_ms":7,"read":true,"delivered":true,"receipt_sent":true}],
            "sent":[]
        }))
        .unwrap(),
    )
    .unwrap();
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("pending", "mb-old-a", "mb-old-b", -1, -1),
    )
    .unwrap();

    // Reverse the normal A-then-B order so the recipient index is converted
    // first; the shared body's direction must remain A -> B either way.
    stored.reverse();
    migrate_legacy_session_ids(&state, &store, &mut stored).unwrap();
    assert!(stored
        .iter()
        .all(|session| is_compact_session_id(&session.session_id)));
    let new_a = stored
        .iter()
        .find(|session| session.display_name == "A")
        .unwrap();
    let new_b = stored
        .iter()
        .find(|session| session.display_name == "B")
        .unwrap();
    assert_ne!(new_a.session_id, new_b.session_id);
    assert!(!store.metadata_path_for_session(old_a).exists());
    assert!(!store.metadata_path_for_session(old_b).exists());
    assert_eq!(
        new_a.raw_chat_history_path,
        store
            .history_path_for_session(&new_a.session_id)
            .display()
            .to_string()
    );
    assert!(Path::new(&new_a.raw_chat_history_path).is_file());
    assert!(Path::new(&new_b.raw_chat_history_path).is_file());

    let mailbox_a = load_mailbox_state(&state, &new_a.session_id).unwrap();
    let mailbox_b = load_mailbox_state(&state, &new_b.session_id).unwrap();
    assert_eq!(mailbox_a.mailbox_name, format!("id_{}", new_a.session_id));
    assert_eq!(mailbox_b.mailbox_name, format!("id_{}", new_b.session_id));
    assert_eq!(mailbox_a.entries[0].peer, mailbox_b.mailbox_name);
    assert_eq!(mailbox_b.entries[0].peer, mailbox_a.mailbox_name);
    assert_eq!(mailbox_a.entries[0].id, mailbox_b.entries[0].id);
    let mail = load_mem_mail(&state, "shared").unwrap();
    assert_eq!(mail.from, mailbox_a.mailbox_name);
    assert_eq!(mail.to, mailbox_b.mailbox_name);
    assert_eq!(mail.msg, "same body");
    assert_eq!(
        mailbox_snapshot(&state, &mailbox_a).sent[0].msg,
        "same body"
    );
    assert_eq!(
        mailbox_snapshot(&state, &mailbox_b).mails[0].msg,
        "same body"
    );
    assert!(!e2e_inbox("mb-old-b").exists());
    let pending = crate::mailbox::scan_mails(&e2e_inbox(&mailbox_b.mailbox_name));
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].1.from, mailbox_a.mailbox_name);
    assert_eq!(pending[0].1.to, mailbox_b.mailbox_name);

    // A second startup is a no-op and must not rename or duplicate anything.
    let before_a = std::fs::read(mailbox_state_path(&state, &new_a.session_id).unwrap()).unwrap();
    let before_b = std::fs::read(mailbox_state_path(&state, &new_b.session_id).unwrap()).unwrap();
    let mut again = store.list_sessions().unwrap();
    migrate_legacy_session_ids(&state, &store, &mut again).unwrap();
    assert_eq!(
        std::fs::read(mailbox_state_path(&state, &new_a.session_id).unwrap()).unwrap(),
        before_a
    );
    assert_eq!(
        std::fs::read(mailbox_state_path(&state, &new_b.session_id).unwrap()).unwrap(),
        before_b
    );
}

#[test]
fn restore_migrates_legacy_identities_before_the_global_prefix_sweep() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_sweep_order");
    let store = current_session_store(&state).unwrap();

    // 1) A pre-id legacy session (long machine-minted id) whose mailbox
    //    address is an acquired random name: mb- plus 6 base36 chars, exactly
    //    the shape the global prefix sweep matches. The sweep must not claim
    //    this directory before the identity migration renames it itself.
    let old_legacy = "session_1700000000002_2";
    let acquired = "mb-x7k2p9";
    let legacy_session = agent_core::session_store::new_stored_session(
        old_legacy,
        "L",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session(old_legacy),
    );
    store.upsert_session(&legacy_session).unwrap();
    std::fs::write(store.history_path_for_session(old_legacy), b"").unwrap();
    let legacy_mailbox_path = store
        .metadata_path_for_session(old_legacy)
        .with_file_name("mailbox.json");
    std::fs::write(
        &legacy_mailbox_path,
        serde_json::to_vec(&json!({
            "mailbox_name": acquired,
            "entries": []
        }))
        .unwrap(),
    )
    .unwrap();
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("legacy_pending", "mb-sender", acquired, -1, -1),
    )
    .unwrap();

    // 2) The previous generation's compact session: canonical session id,
    //    mailbox address still mb-{sid}.
    let compact_old = "c0ffee";
    let compact_session = agent_core::session_store::new_stored_session(
        compact_old,
        "C",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session(compact_old),
    );
    store.upsert_session(&compact_session).unwrap();
    std::fs::write(store.history_path_for_session(compact_old), b"").unwrap();
    let compact_mailbox_path = store
        .metadata_path_for_session(compact_old)
        .with_file_name("mailbox.json");
    std::fs::create_dir_all(compact_mailbox_path.parent().unwrap()).unwrap();
    std::fs::write(
        &compact_mailbox_path,
        serde_json::to_vec(&json!({
            "mailbox_name": "mb-c0ffee",
            "entries": []
        }))
        .unwrap(),
    )
    .unwrap();
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("compact_pending", "mb-sender", "mb-c0ffee", -1, -1),
    )
    .unwrap();

    // 3) An unclaimed agent mailbox: no session will ever rename it, so only
    //    the final sweep moves it.
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("agent_pending", "mb-sender", "mb-d4e5f6", -1, -1),
    )
    .unwrap();

    restore_stored_sessions(&state).unwrap();

    // The legacy session redraws onto a compact id with the canonical
    // address, and its acquired directory was moved by the identity pass.
    let migrated = current_session_store(&state)
        .unwrap()
        .list_sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.display_name == "L")
        .unwrap();
    assert!(is_compact_session_id(&migrated.session_id));
    assert_ne!(migrated.session_id, old_legacy);
    let legacy_mailbox = load_mailbox_state(&state, &migrated.session_id).unwrap();
    assert_eq!(
        legacy_mailbox.mailbox_name,
        format!("id_{}", migrated.session_id)
    );
    assert!(!e2e_inbox(acquired).exists());
    // Regression probe for the sweep order: a premature prefix sweep would
    // strand the envelopes under this renamed orphan directory.
    assert!(!e2e_inbox("id-x7k2p9").exists());
    let legacy_pending = crate::mailbox::scan_mails(&e2e_inbox(&legacy_mailbox.mailbox_name));
    assert_eq!(legacy_pending.len(), 1);
    assert_eq!(legacy_pending[0].1.id, "legacy_pending");
    assert_eq!(legacy_pending[0].1.to, legacy_mailbox.mailbox_name);

    // The compact session upgrades in place onto the canonical address.
    let compact_mailbox = load_mailbox_state(&state, compact_old).unwrap();
    assert_eq!(compact_mailbox.mailbox_name, "id_c0ffee");
    assert_eq!(crate::mailbox::scan_mails(&e2e_inbox("id_c0ffee")).len(), 1);
    assert!(!e2e_inbox("mb-c0ffee").exists());

    // The unclaimed agent mailbox is moved by the sweep with its mail intact.
    assert!(e2e_inbox("id_d4e5f6").is_dir());
    assert_eq!(crate::mailbox::scan_mails(&e2e_inbox("id_d4e5f6")).len(), 1);
    assert!(!e2e_inbox("mb-d4e5f6").exists());

    // After the one-time migration no mb- directory remains in the spool.
    let leftovers: Vec<String> = std::fs::read_dir(e2e_spool())
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("mb-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn legacy_mail_id_collision_redraws_without_overwriting_body() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_id_collision");
    store_mem_mail(
        &state,
        &MemMail {
            id: "taken".to_string(),
            from: "mb-other".to_string(),
            to: "mb-other2".to_string(),
            msg: "unrelated existing body".to_string(),
            created_at_ms: 99,
        },
    )
    .unwrap();
    let path = mailbox_state_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({
            "mailbox_name":"mb-legacy", "mails":[],
            "sent":[{"id":"taken","to":"mb-peer","msg":"legacy body","created_at_ms":7,"status":"sent","notified":false}]
        }))
        .unwrap(),
    )
    .unwrap();
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_ne!(mailbox.entries[0].id, "taken");
    assert_eq!(
        load_mem_mail(&state, "taken").unwrap().msg,
        "unrelated existing body"
    );
    assert_eq!(
        load_mem_mail(&state, &mailbox.entries[0].id).unwrap().msg,
        "legacy body"
    );
}

#[test]
fn mailbox_burst_index_io_is_bounded_and_idle_ticks_hit_cache() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_io_budget");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    for i in 0..200 {
        crate::mailbox::write_mail(
            &e2e_spool(),
            &e2e_mail(&format!("io{i}"), "mb-io-peer", &self_name, 0, -1),
        )
        .unwrap();
    }
    state
        .mem_mail_runtime
        .index_loads
        .store(0, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .index_saves
        .store(0, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .body_writes
        .store(0, Ordering::Relaxed);

    mailbox_tick(&state);

    assert_eq!(
        state.mem_mail_runtime.index_loads.load(Ordering::Relaxed),
        0,
        "the pre-warmed cache serves the whole burst without a disk reload"
    );
    assert_eq!(
        state.mem_mail_runtime.index_saves.load(Ordering::Relaxed),
        3,
        "intake, read evidence, and receipt/notice evidence are three batch commits"
    );
    assert_eq!(
        state.mem_mail_runtime.body_writes.load(Ordering::Relaxed),
        200
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 200);
    assert!(mailbox
        .entries
        .iter()
        .all(|entry| { entry.dir == "in" && entry.state == "read" && entry.receipt_sent }));
    assert_eq!(
        state.mem_mail_runtime.index_loads.load(Ordering::Relaxed),
        0,
        "the post-tick read hits the metadata cache"
    );

    mailbox_tick(&state);
    assert_eq!(
        state.mem_mail_runtime.index_loads.load(Ordering::Relaxed),
        0,
        "an unchanged idle tick does not reload and parse mailbox.json"
    );
    assert_eq!(
        state.mem_mail_runtime.index_saves.load(Ordering::Relaxed),
        3,
        "an unchanged idle tick performs no index write"
    );
}

#[test]
fn mem_mail_capacity_backpressure_keeps_spool_for_retry() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_capacity_retry");
    std::env::set_var("TIMEM_MAILBOX_MAX_BYTES", "32");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("capacity", "mb-capacity-peer", &self_name, -1, -1),
    )
    .unwrap();

    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox.entries.is_empty());
    assert_eq!(
        crate::mailbox::scan_mails(&e2e_inbox(&self_name)).len(),
        1,
        "capacity rejection must not unlink the transient envelope"
    );
    assert!(!mem_mail_exists(&state, "capacity"));
    assert!(
        state
            .mem_mail_runtime
            .capacity_rejections
            .load(Ordering::Relaxed)
            >= 1
    );

    std::env::set_var("TIMEM_MAILBOX_MAX_BYTES", "65536");
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert_eq!(mailbox.entries[0].state, "read");
    assert!(mailbox.entries[0].receipt_sent);
    assert_eq!(
        load_mem_mail(&state, "capacity").unwrap().msg,
        "msg-capacity"
    );
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());
}

#[test]
fn mem_mail_maintenance_reclaims_only_expired_unreferenced_bodies() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_orphan_gc");
    let mut mailbox = load_mailbox_state(&state, &session_id).unwrap();
    mailbox
        .entries
        .push(mailbox_test_entry("referenced", "in", "mb-peer", "queued"));
    save_mailbox_state(&state, &session_id, &mailbox).unwrap();
    for (id, msg) in [("referenced", "keep"), ("orphan", "collect later")] {
        store_mem_mail(
            &state,
            &MemMail {
                id: id.to_string(),
                from: "mb-peer".to_string(),
                to: mailbox.mailbox_name.clone(),
                msg: msg.to_string(),
                created_at_ms: 1,
            },
        )
        .unwrap();
    }
    let dir = mem_mail_dir(&state).unwrap();
    let now = now_ms();

    let first = maintain_mem_mail_locked(&state, &dir, now).unwrap();
    assert_eq!(first.referenced_files, 1);
    assert_eq!(first.orphan_files, 1);
    assert_eq!(first.reclaimed_files, 0);
    assert!(mem_mail_exists(&state, "orphan"));
    assert_eq!(first.usage_files, 2);

    let later = now.saturating_add(mem_mail_orphan_grace_ms() + 1);
    let second = maintain_mem_mail_locked(&state, &dir, later).unwrap();
    assert_eq!(second.reclaimed_files, 1);
    assert!(second.reclaimed_bytes > 0);
    assert!(!mem_mail_exists(&state, "orphan"));
    assert_eq!(load_mem_mail(&state, "referenced").unwrap().msg, "keep");
    assert_eq!(second.usage_files, 1);
    assert_eq!(
        state
            .mem_mail_runtime
            .reclaimed_files
            .load(Ordering::Relaxed),
        1
    );
}

#[test]
fn mem_mail_maintenance_fails_closed_on_corrupt_index() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_gc_fail_closed");
    store_mem_mail(
        &state,
        &MemMail {
            id: "orphan".to_string(),
            from: "mb-a".to_string(),
            to: "mb-b".to_string(),
            msg: "must survive uncertain references".to_string(),
            created_at_ms: 1,
        },
    )
    .unwrap();
    let path = mailbox_state_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"{not-json").unwrap();
    let error = maintain_mem_mail_locked(
        &state,
        &mem_mail_dir(&state).unwrap(),
        now_ms().saturating_add(10 * 24 * 60 * 60 * 1000),
    )
    .unwrap_err();
    assert_eq!(error, "mem_mail_reference_parse_failed");
    assert!(mem_mail_exists(&state, "orphan"));
}

#[test]
fn mailbox_capacity_failure_is_terminal_without_body_or_spool() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_send_capacity");
    std::env::set_var("TIMEM_MAILBOX_MAX_BYTES", "32");
    let peer = "mb-capacity-send";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": peer, "msg": "this body exceeds the tiny test budget"}),
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert_eq!(mailbox.entries[0].dir, "out");
    assert_eq!(mailbox.entries[0].state, "failed");
    assert!(!mailbox.entries[0].notified);
    assert!(!mem_mail_exists(&state, &mailbox.entries[0].id));
    assert!(crate::mailbox::scan_mails(&e2e_inbox(peer)).is_empty());

    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert!(mailbox.entries[0].notified);
    let notice_kind = state.sessions.lock().unwrap()[&session_id]
        .turns
        .iter()
        .flat_map(|turn| turn.user_entries.iter())
        .find(|entry| entry.text.contains("[mailbox] 邮件") && entry.text.contains("失败"))
        .map(|entry| entry.kind.clone());
    assert_eq!(
        notice_kind.as_deref(),
        Some("mailbox_status"),
        "machine-generated delivery notices must carry a structured kind"
    );
}

#[test]
fn mem_mail_file_budget_rolls_oldest_block_into_new_mail() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_file_budget");
    std::env::set_var("TIMEM_MAILBOX_MAX_FILES", "1");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;

    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("file-budget-old", "mb-file-budget-peer", &self_name, -1, -1),
    )
    .unwrap();
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert_eq!(mailbox.entries[0].id, "file-budget-old");

    // The archive is at its block limit; the new mail must evict the oldest
    // block instead of being left in the spool.
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("file-budget-new", "mb-file-budget-peer", &self_name, -1, -1),
    )
    .unwrap();
    mailbox_tick(&state);

    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries.len(), 1);
    assert_eq!(mailbox.entries[0].id, "file-budget-new");
    assert!(
        !mem_mail_exists(&state, "file-budget-old"),
        "the oldest block must be deleted to admit the new one"
    );
    assert!(mem_mail_exists(&state, "file-budget-new"));
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());
    assert_eq!(
        state.mem_mail_runtime.usage_files.load(Ordering::Relaxed),
        1
    );
}

#[test]
fn mem_mail_maintenance_fails_closed_on_invalid_index_schema() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_schema_fail_closed");
    store_mem_mail(
        &state,
        &MemMail {
            id: "orphan".to_string(),
            from: "mb-a".to_string(),
            to: "mb-b".to_string(),
            msg: "must survive incomplete references".to_string(),
            created_at_ms: 1,
        },
    )
    .unwrap();
    let path = mailbox_state_path(&state, &session_id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let invalid_indexes = [
        json!({"mailbox_name": "mb-b", "entries": {}}),
        json!({"mailbox_name": "mb-b", "entries": [{"dir": "in"}]}),
        json!({"mailbox_name": "mb-b", "entries": [{
            "id": "referenced", "dir": "sideways", "peer": "mb-a",
            "created_at_ms": 1, "state": "queued", "notified": false,
            "receipt_sent": false, "resp_timeout_secs": 120
        }]}),
        json!({"mailbox_name": "mb-b", "mails": {}, "sent": []}),
        json!({"mailbox_name": "mb-b", "mails": [{"from": "mb-a"}], "sent": []}),
    ];
    for value in invalid_indexes {
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let error = maintain_mem_mail_locked(
            &state,
            &mem_mail_dir(&state).unwrap(),
            now_ms().saturating_add(10 * 24 * 60 * 60 * 1000),
        )
        .unwrap_err();
        assert_eq!(error, "mem_mail_reference_parse_failed", "{value}");
        assert!(mem_mail_exists(&state, "orphan"), "{value}");
    }
}

#[test]
fn mem_mail_maintenance_fails_closed_on_nonregular_body_entry() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_body_scan_fail_closed");
    load_mailbox_state(&state, &session_id).unwrap();
    store_mem_mail(
        &state,
        &MemMail {
            id: "orphan".to_string(),
            from: "mb-a".to_string(),
            to: "mb-b".to_string(),
            msg: "must survive an incomplete body scan".to_string(),
            created_at_ms: 1,
        },
    )
    .unwrap();
    std::fs::create_dir(mem_mail_path(&state, "not-a-file").unwrap()).unwrap();
    let error = maintain_mem_mail_locked(
        &state,
        &mem_mail_dir(&state).unwrap(),
        now_ms().saturating_add(10 * 24 * 60 * 60 * 1000),
    )
    .unwrap_err();
    assert_eq!(error, "mem_mail_usage_read_failed");
    assert!(mem_mail_exists(&state, "orphan"));
}

#[test]
fn mailbox_state_cache_is_bounded_and_session_delete_evicts_entry() {
    let (_guard, mut state, session_id) = mailbox_e2e_setup("mailbox_e2e_cache_lifecycle");
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let root = std::env::temp_dir().join(unique_web_id("mailbox_cache_entries"));
    std::fs::create_dir_all(&root).unwrap();
    for index in 0..(MAILBOX_STATE_CACHE_LIMIT + 8) {
        let path = root.join(format!("mailbox-{index}.json"));
        save_mailbox_state_at(&path, &mailbox).unwrap();
        cache_mailbox_state(&state, &path, &mailbox);
    }
    assert_eq!(
        state.mailbox_state_cache.lock().unwrap().len(),
        MAILBOX_STATE_CACHE_LIMIT
    );

    let mut template = (*state.template).clone();
    template.current_dir = root.clone();
    template.workspace_dirs = vec![root.clone()];
    state.template = Arc::new(template);
    let session_id = create_session(&state, None, None, BTreeMap::new()).unwrap();
    load_mailbox_state(&state, &session_id).unwrap();
    let path = mailbox_state_path(&state, &session_id).unwrap();
    assert!(state
        .mailbox_state_cache
        .lock()
        .unwrap()
        .contains_key(&path));
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionDelete {
            session_id: session_id.clone(),
        },
    )
    .unwrap();
    assert!(!state
        .mailbox_state_cache
        .lock()
        .unwrap()
        .contains_key(&path));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mem_switch_reset_clears_mailbox_cache_usage_and_maintenance_schedule() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_mem_reset");
    load_mailbox_state(&state, &session_id).unwrap();
    store_mem_mail(
        &state,
        &MemMail {
            id: "usage".to_string(),
            from: "mb-a".to_string(),
            to: "mb-b".to_string(),
            msg: "body".to_string(),
            created_at_ms: 1,
        },
    )
    .unwrap();
    state
        .mem_mail_runtime
        .next_maintenance_ms
        .store(123, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .next_capacity_maintenance_ms
        .store(456, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .index_loads
        .store(7, Ordering::Relaxed);

    reset_mem_mail_runtime(&state).unwrap();

    assert!(state.mailbox_state_cache.lock().unwrap().is_empty());
    assert!(!state
        .mem_mail_runtime
        .usage_initialized
        .load(Ordering::Relaxed));
    assert!(state.mem_mail_runtime.usage_root.lock().unwrap().is_none());
    assert_eq!(
        state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        state.mem_mail_runtime.usage_files.load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        state
            .mem_mail_runtime
            .next_maintenance_ms
            .load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        state
            .mem_mail_runtime
            .next_capacity_maintenance_ms
            .load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        state.mem_mail_runtime.index_loads.load(Ordering::Relaxed),
        7,
        "cumulative operational counters remain useful across MEM switches"
    );
}

#[test]
fn routine_mailbox_maintenance_stays_quiet_without_expert_verbose_flag() {
    // Orphan reclamation is routine at every 15-minute maintenance tick, so
    // the default must stay silent regardless of the reclaim counts: the
    // debug UI must not flood with per-run statistics. Genuine anomalies keep
    // dedicated warning logs, and operators can still request the full
    // per-run summary via TIMEM_MAILBOX_MAINTENANCE_LOG=1.
    assert!(!mailbox_maintenance_should_log(false));
    assert!(mailbox_maintenance_should_log(true));
}

// ===== Mailbox capacity settings, usage accounting and shared quota =====

#[test]
fn mailbox_capacity_settings_are_legacy_compatible_validated_and_persistent() {
    let root = std::env::temp_dir().join(unique_web_id("mem_mailbox_capacity_settings"));
    std::fs::create_dir_all(&root).unwrap();

    // A settings file written before Mailbox capacity existed keeps every
    // legacy field and adopts the independent 128 MB default.
    std::fs::write(
        web_mem_settings_path(&root),
        br#"{"temporary_retention_days":10,"conversation_capacity_bytes":536870912}"#,
    )
    .unwrap();
    let legacy = load_web_mem_settings(&root, false).unwrap();
    assert_eq!(legacy.mailbox_capacity_bytes, Some(MEM_CAPACITY_128_MB));
    assert_eq!(
        legacy.conversation_capacity_bytes,
        Some(MEM_CAPACITY_512_MB)
    );
    assert_eq!(legacy.temporary_retention_days, Some(10));

    for bytes in [
        None,
        Some(MEM_CAPACITY_32_MB),
        Some(MEM_CAPACITY_64_MB),
        Some(MEM_CAPACITY_128_MB),
        Some(MEM_CAPACITY_256_MB),
        Some(MEM_CAPACITY_512_MB),
        Some(MEM_CAPACITY_1_GB),
    ] {
        validate_mem_mailbox_capacity_bytes(bytes).unwrap();
    }
    for bytes in [
        Some(0),
        Some(1),
        Some(MEM_CAPACITY_32_MB - 1),
        Some(MEM_CAPACITY_1_GB + 1),
    ] {
        assert_eq!(
            validate_mem_mailbox_capacity_bytes(bytes).unwrap_err(),
            "mem_mailbox_capacity_bytes_invalid"
        );
    }

    let mut settings = legacy;
    settings.mailbox_capacity_bytes = Some(MEM_CAPACITY_64_MB);
    save_web_mem_settings(&root, &settings).unwrap();
    assert_eq!(
        load_web_mem_settings(&root, false)
            .unwrap()
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_64_MB)
    );

    // A later writer that predates the field still reloads as the default.
    std::fs::write(
        web_mem_settings_path(&root),
        br#"{"temporary_retention_days":5}"#,
    )
    .unwrap();
    assert_eq!(
        load_web_mem_settings(&root, false)
            .unwrap()
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mailbox_capacity_update_is_authoritative_persistent_and_rejects_below_usage() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_capacity_cmd");
    let memory_dir = current_mem_state(&state).unwrap().layout.memory_dir();
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_128_MB)
    );

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemMailboxCapacityUpdate {
            max_bytes: Some(MEM_CAPACITY_64_MB),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::MemSettingsUpdated {
        mailbox_capacity_bytes,
        ..
    } = event
    else {
        panic!("expected MEM settings event")
    };
    assert_eq!(mailbox_capacity_bytes, Some(MEM_CAPACITY_64_MB));
    assert_eq!(
        current_mem_state(&state)
            .unwrap()
            .settings
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_64_MB)
    );
    assert_eq!(
        load_web_mem_settings(&memory_dir, false)
            .unwrap()
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_64_MB)
    );
    assert_eq!(
        snapshot_for(&state, TEST_PORT)
            .server
            .mem
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_64_MB)
    );

    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MemMailboxCapacityUpdate { max_bytes: Some(1) },
        )
        .unwrap_err(),
        "mem_mailbox_capacity_bytes_invalid"
    );

    // A sparse body makes the footprint exceed the smallest tier without
    // writing 32 MB of real data; the update is refused and not persisted.
    let dir = mem_mail_dir(&state).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let sparse = dir.join("mail_sparse_capacity.json");
    std::fs::File::create(&sparse)
        .unwrap()
        .set_len(MEM_CAPACITY_32_MB + 1)
        .unwrap();
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MemMailboxCapacityUpdate {
                max_bytes: Some(MEM_CAPACITY_32_MB),
            },
        )
        .unwrap_err(),
        "mem_mailbox_capacity_below_usage"
    );
    assert_eq!(
        current_mem_state(&state)
            .unwrap()
            .settings
            .mailbox_capacity_bytes,
        Some(MEM_CAPACITY_64_MB)
    );

    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemMailboxCapacityUpdate { max_bytes: None },
    )
    .unwrap()
    .unwrap();
    let WireEvent::MemSettingsUpdated {
        mailbox_capacity_bytes,
        ..
    } = event
    else {
        panic!("expected MEM settings event")
    };
    assert_eq!(mailbox_capacity_bytes, None);
    std::fs::remove_file(&sparse).unwrap();
}

#[test]
fn conversation_capacity_rejects_shrinking_below_mailbox_footprint() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_conversation_floor");
    let dir = mem_mail_dir(&state).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let sparse = dir.join("mail_sparse_conversation.json");
    // 125 MB still fits the independent Mailbox limit but exceeds the 124 MB
    // stable Conversation budget of the smallest tier.
    std::fs::File::create(&sparse)
        .unwrap()
        .set_len(125 * 1024 * 1024)
        .unwrap();
    assert_eq!(
        handle_command(
            &state,
            TEST_PORT,
            ClientCommand::MemConversationCapacityUpdate {
                max_bytes: Some(MEM_CAPACITY_128_MB),
            },
        )
        .unwrap_err(),
        "mem_conversation_capacity_below_mailbox_usage"
    );
    assert_eq!(
        current_mem_state(&state)
            .unwrap()
            .settings
            .conversation_capacity_bytes,
        Some(MEM_CAPACITY_128_MB),
        "a rejected update must not be persisted"
    );
    std::fs::remove_file(&sparse).unwrap();
}

#[test]
fn storage_usage_query_reports_temporary_conversation_mailbox_and_favorite() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_storage_usage");
    let memory_dir = current_mem_state(&state).unwrap().layout.memory_dir();
    std::fs::create_dir_all(&memory_dir).unwrap();

    let temporary = memory_dir.join("tmp-storage-usage.tmp");
    std::fs::write(&temporary, vec![b't'; 4096]).unwrap();

    let store = current_session_store(&state).unwrap();
    // In-memory workers are not persisted sessions; usage accounting walks the
    // stored index, so persist one session with a sparse history file.
    let stored = agent_core::session_store::new_stored_session(
        "usage_history_session",
        "usage",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session("usage_history_session"),
    );
    store.upsert_session(&stored).unwrap();
    let history = store.history_path_for_session("usage_history_session");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&history)
        .unwrap()
        .set_len(3 * 1024 * 1024)
        .unwrap();

    store_mem_mail(
        &state,
        &MemMail {
            id: "usage_mail".to_string(),
            from: "mb-usage-a".to_string(),
            to: "mb-usage-b".to_string(),
            msg: "usage body".to_string(),
            created_at_ms: 1,
        },
    )
    .unwrap();
    let body_path = mem_mail_dir(&state).unwrap().join("mail_usage_mail.json");
    let expected_mailbox =
        std::fs::metadata(&body_path).unwrap().len() + mem_mail_index_usage(&state).unwrap();
    let expected_favorite = ChatLibrary::new(&memory_dir).capacity().unwrap().used_bytes;

    let event = handle_command(&state, TEST_PORT, ClientCommand::MemStorageUsageQuery)
        .unwrap()
        .unwrap();
    let WireEvent::MemStorageUsage {
        temporary_bytes,
        conversation_bytes,
        mailbox_bytes,
        mailbox_files,
        favorite_bytes,
        dialogue_bytes,
        process_bytes,
    } = event
    else {
        panic!("expected storage usage event")
    };
    assert_eq!(temporary_bytes, 4096);
    assert_eq!(conversation_bytes, 3 * 1024 * 1024);
    assert_eq!(mailbox_bytes, expected_mailbox);
    assert_eq!(mailbox_files, 1);
    assert_eq!(favorite_bytes, expected_favorite);
    // The sparse fixture holds no parseable dialogue lines, so every byte is
    // reported as the process trail and the two tiers sum to the total.
    assert_eq!(dialogue_bytes, 0);
    assert_eq!(process_bytes, 3 * 1024 * 1024);
    assert_eq!(dialogue_bytes + process_bytes, conversation_bytes);
}

#[test]
fn storage_usage_query_splits_dialogue_and_process_tiers() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_tier_usage");
    let store = current_session_store(&state).unwrap();
    let session_id = "tier_usage_session";
    let stored = agent_core::session_store::new_stored_session(
        session_id,
        session_id,
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session(session_id),
    );
    store.upsert_session(&stored).unwrap();
    store
        .append_history_record(
            session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "t-1".to_string(),
                created_at_ms: 1,
                kind: Some("task".to_string()),
                command_id: None,
                delivery_state: None,
                content: "user input".to_string(),
            },
        )
        .unwrap();
    store
        .append_history_record(
            session_id,
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::Assistant,
                turn_id: "t-1".to_string(),
                created_at_ms: 2,
                kind: None,
                command_id: None,
                delivery_state: None,
                content: "final answer".to_string(),
            },
        )
        .unwrap();
    store
        .append_history_record(
            session_id,
            &ChatHistoryRecord::Event {
                role: ChatHistoryRole::System,
                turn_id: "t-1".to_string(),
                created_at_ms: 3,
                kind: agent_core::session_store::ChatHistoryEventKind::Progress,
                content: "p".repeat(5000),
                extra: Default::default(),
            },
        )
        .unwrap();

    let event = handle_command(&state, TEST_PORT, ClientCommand::MemStorageUsageQuery)
        .unwrap()
        .unwrap();
    let WireEvent::MemStorageUsage {
        conversation_bytes,
        dialogue_bytes,
        process_bytes,
        ..
    } = event
    else {
        panic!("expected storage usage event")
    };
    assert!(
        dialogue_bytes > 0,
        "user/assistant lines must be counted as dialogue bytes"
    );
    assert!(
        process_bytes > 0,
        "process lines must count toward the process trail"
    );
    assert_eq!(
        dialogue_bytes + process_bytes,
        conversation_bytes,
        "tiers must sum to the total conversation usage"
    );
}

#[test]
fn session_resource_usage_query_returns_a_direct_well_formed_sample() {
    let (_guard, state, session_id) = mailbox_e2e_setup("session_resource_usage_query_direct");
    let event = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionResourceUsageQuery {
            session_id: session_id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    let WireEvent::SessionResourceUsage {
        session_id: answered,
        sampled_at_ms,
        ..
    } = event
    else {
        panic!("expected a session resource usage event")
    };
    assert_eq!(answered, session_id);
    assert!(sampled_at_ms > 0);
    // A test Host has no managed job cgroup: the platform answers "no
    // accounting" instead of fabricating zeros, and the event stays
    // connection-local so polls never enter the replay stream.
    let command = ClientCommand::SessionResourceUsageQuery {
        session_id: session_id.clone(),
    };
    assert!(command.result_is_direct());
    let error = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionResourceUsageQuery {
            session_id: "missing_session".to_string(),
        },
    )
    .unwrap_err();
    assert_eq!(error, "session_not_found");
}

#[test]
fn mailbox_body_is_admitted_when_conversation_history_budget_is_exhausted() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_shared_quota");
    let store = current_session_store(&state).unwrap();
    let stored = agent_core::session_store::new_stored_session(
        "quota_history_session",
        "quota",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session("quota_history_session"),
    );
    store.upsert_session(&stored).unwrap();
    let history = store.history_path_for_session("quota_history_session");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&history)
        .unwrap()
        .set_len(0)
        .unwrap();

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::MemConversationCapacityUpdate {
            max_bytes: Some(MEM_CAPACITY_128_MB),
        },
    )
    .unwrap();
    let stable = RollingCapacity::from_total_bytes(MEM_CAPACITY_128_MB)
        .unwrap()
        .stable_bytes;
    assert_eq!(stable, 124 * 1024 * 1024);
    // Sparse history over the stable budget: the conversation archive is full,
    // but mail storage rolls on its own block budget.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&history)
        .unwrap()
        .set_len(stable)
        .unwrap();

    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    let before = state
        .mem_mail_runtime
        .capacity_rejections
        .load(Ordering::Relaxed);
    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_mail("shared-quota", "mb-shared-peer", &self_name, -1, -1),
    )
    .unwrap();
    mailbox_tick(&state);

    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(
        mailbox.entries.len(),
        1,
        "conversation history pressure must not block a mailbox body"
    );
    assert_eq!(mailbox.entries[0].id, "shared-quota");
    assert_eq!(mailbox.entries[0].state, "read");
    assert!(mem_mail_exists(&state, "shared-quota"));
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&self_name)).is_empty());
    assert_eq!(
        state
            .mem_mail_runtime
            .capacity_rejections
            .load(Ordering::Relaxed),
        before
    );
}

#[test]
fn conversation_rolling_eviction_reclaims_process_first_and_spares_dormant_dialogue() {
    let (_guard, state, _session_id) = mailbox_e2e_setup("mailbox_e2e_rolling_history");
    let store = current_session_store(&state).unwrap();
    // The settings command only accepts preset capacities, so the rolling
    // primitive is exercised directly with a small block budget.
    let budget = 8 * 1024 * 1024;
    let stable = RollingCapacity::from_total_bytes(budget)
        .unwrap()
        .stable_bytes;
    assert_eq!(stable, 4 * 1024 * 1024);

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let dormant_updated_at = now_ms - 20 * 24 * 60 * 60 * 1000;

    // Dormant archive holding only dialogue: tiered eviction must never
    // drain it, no matter how much pressure the active side generates.
    let mut dormant = agent_core::session_store::new_stored_session(
        "roll_dormant",
        "roll_dormant",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session("roll_dormant"),
    );
    dormant.updated_at_ms = dormant_updated_at;
    store.upsert_session(&dormant).unwrap();
    for (turn_id, created_at_ms) in [("d-1", now_ms - 100_000), ("d-2", now_ms - 90_000)] {
        store
            .append_history_record(
                "roll_dormant",
                &ChatHistoryRecord::Message {
                    role: ChatHistoryRole::User,
                    turn_id: turn_id.to_string(),
                    created_at_ms,
                    kind: None,
                    command_id: None,
                    delivery_state: None,
                    content: "x".repeat(1024 * 1024),
                },
            )
            .unwrap();
    }

    // Active session dominated by one large process record plus its dialogue.
    let active = agent_core::session_store::new_stored_session(
        "roll_active",
        "roll_active",
        "/work",
        StoredSessionProfile::default(),
        store.history_path_for_session("roll_active"),
    );
    store.upsert_session(&active).unwrap();
    store
        .append_history_record(
            "roll_active",
            &ChatHistoryRecord::Event {
                role: ChatHistoryRole::System,
                turn_id: "a-1".to_string(),
                created_at_ms: now_ms - 1_000,
                kind: agent_core::session_store::ChatHistoryEventKind::Progress,
                content: "p".repeat(2 * 1024 * 1024 + 500_000),
                extra: std::collections::BTreeMap::new(),
            },
        )
        .unwrap();
    store
        .append_history_record(
            "roll_active",
            &ChatHistoryRecord::Message {
                role: ChatHistoryRole::User,
                turn_id: "a-1".to_string(),
                created_at_ms: now_ms,
                kind: None,
                command_id: None,
                delivery_state: None,
                content: "x".repeat(1024 * 1024),
            },
        )
        .unwrap();

    assert!(
        mem_maintenance::conversation_history_usage(&store).unwrap() > stable,
        "fixture must exceed the shared stable budget"
    );

    let reclaimed =
        mem_maintenance::apply_conversation_rolling_eviction(&state, &store, Some(budget)).unwrap();
    assert!(reclaimed > 0);

    // Phase A reclaimed the process record; the dormant dialogue is intact.
    let dormant_records =
        read_all_history_records(&store.history_path_for_session("roll_dormant")).unwrap();
    assert_eq!(
        dormant_records.len(),
        2,
        "dormant dialogue must never be drained by rolling eviction"
    );
    let active_records =
        read_all_history_records(&store.history_path_for_session("roll_active")).unwrap();
    assert_eq!(
        active_records.len(),
        1,
        "the process record goes first while the dialogue record stays"
    );
    assert!(matches!(
        &active_records[0],
        ChatHistoryRecord::Message {
            role: ChatHistoryRole::User,
            ..
        }
    ));
    assert!(mem_maintenance::conversation_history_usage(&store).unwrap() <= stable);
}

#[test]
fn mailbox_local_delivery_is_bidirectional_between_two_sessions() {
    let (_guard, state, session_a) = mailbox_e2e_setup("mailbox_e2e_bidir_a");
    let session_b = register_real_worker(&state, "mailbox_e2e_bidir_b");
    let name_a = load_mailbox_state(&state, &session_a).unwrap().mailbox_name;
    let name_b = load_mailbox_state(&state, &session_b).unwrap().mailbox_name;

    handle_mailbox_send_topic(&state, &session_a, &json!({"to": name_b, "msg": "a to b"}));
    handle_mailbox_send_topic(&state, &session_b, &json!({"to": name_a, "msg": "b to a"}));

    let mailbox_a = load_mailbox_state(&state, &session_a).unwrap();
    let mailbox_b = load_mailbox_state(&state, &session_b).unwrap();
    assert_eq!(mailbox_a.entries.len(), 2);
    assert_eq!(mailbox_b.entries.len(), 2);
    let find = |mailbox: &MailboxState, dir: &str, msg: &str| -> MailboxEntry {
        mailbox
            .entries
            .iter()
            .find(|entry| entry.dir == dir && load_mem_mail(&state, &entry.id).unwrap().msg == msg)
            .cloned()
            .unwrap()
    };
    let a_out = find(&mailbox_a, "out", "a to b");
    let b_in = find(&mailbox_b, "in", "a to b");
    let b_out = find(&mailbox_b, "out", "b to a");
    let a_in = find(&mailbox_a, "in", "b to a");
    assert_eq!(a_out.state, "read");
    assert_eq!(b_in.state, "read");
    assert_eq!(b_out.state, "read");
    assert_eq!(a_in.state, "read");
    assert_eq!(b_in.peer, name_a);
    assert_eq!(a_in.peer, name_b);
    assert_eq!(a_out.peer, name_b);
    assert_eq!(b_out.peer, name_a);
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&name_a)).is_empty());
    assert!(crate::mailbox::scan_mails(&e2e_inbox(&name_b)).is_empty());
}

#[test]
fn local_mailbox_handoff_failure_falls_back_to_spool() {
    let (_guard, state, sender) = mailbox_e2e_setup("mailbox_e2e_local_fallback");
    let recipient = register_real_worker(&state, "mailbox_e2e_local_fallback_peer");
    let to = load_mailbox_state(&state, &recipient).unwrap().mailbox_name;
    // The recipient already has a turn but its worker is gone, so the
    // in-process hand-off cannot accept a supplement or start another turn.
    start_web_turn(&state, &recipient, "busy").unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&recipient)
        .unwrap()
        .workers
        .clear();

    handle_mailbox_send_topic(
        &state,
        &sender,
        &json!({"to": to, "msg": "retry through the spool"}),
    );

    let mailbox = load_mailbox_state(&state, &sender).unwrap();
    let entry = mailbox
        .entries
        .iter()
        .find(|entry| entry.peer == to)
        .unwrap();
    assert_eq!(
        entry.state, "sent",
        "a transient same-instance hand-off failure must stay retryable"
    );
    assert!(mem_mail_exists(&state, &entry.id));
    assert_eq!(
        crate::mailbox::scan_mails(&e2e_inbox(&to)).len(),
        1,
        "the envelope must wait in the recipient spool for the next tick"
    );
}

#[test]
fn local_mailbox_handoff_pending_restart_cwd_decision_is_spooled() {
    let (_guard, state, sender) = mailbox_e2e_setup("mailbox_e2e_restart_cwd");
    let recipient = register_real_worker(&state, "mailbox_e2e_restart_cwd_peer");
    let to = load_mailbox_state(&state, &recipient).unwrap().mailbox_name;
    // A session restored from a different working directory cannot start a
    // host-initiated turn until the browser answers the cwd prompt.
    let decision = RestartCwdDecision {
        runtime_cwd: "/runtime/workspace".to_string(),
        session_cwd: "/restored/workspace".to_string(),
        session_cwd_available: true,
        runtime_cwd_path: std::path::PathBuf::from("/runtime/workspace"),
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(&recipient).unwrap();
        session.restart_cwd_decision = Some(decision);
        session.workers.clear();
    }

    handle_mailbox_send_topic(
        &state,
        &sender,
        &json!({"to": to, "msg": "wait for the cwd decision"}),
    );

    let mailbox = load_mailbox_state(&state, &sender).unwrap();
    let entry = mailbox
        .entries
        .iter()
        .find(|entry| entry.peer == to)
        .unwrap();
    assert_eq!(
        entry.state, "sent",
        "a pending restart cwd decision must not become a terminal delivery failure"
    );
    assert!(mem_mail_exists(&state, &entry.id));
    assert_eq!(
        crate::mailbox::scan_mails(&e2e_inbox(&to)).len(),
        1,
        "the mail waits in the spool until the recipient opens and resolves its cwd"
    );
}

#[test]
fn mailbox_cross_instance_receipt_updates_out_and_notifies_once() {
    let (_guard, state, session_id) = mailbox_e2e_setup("mailbox_e2e_receipt_notice");
    let self_name = load_mailbox_state(&state, &session_id)
        .unwrap()
        .mailbox_name;
    let peer = "mb-e2e-receipt-peer";
    std::fs::create_dir_all(e2e_inbox(peer)).unwrap();
    handle_mailbox_send_topic(
        &state,
        &session_id,
        &json!({"to": peer, "msg": "cross receipt"}),
    );
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    let out_id = mailbox.entries[0].id.clone();
    assert_eq!(mailbox.entries[0].dir, "out");
    assert_eq!(mailbox.entries[0].state, "sent");
    let envelopes = crate::mailbox::scan_mails(&e2e_inbox(peer));
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].1.from, self_name);
    assert_eq!(envelopes[0].1.to, peer);

    crate::mailbox::write_mail(
        &e2e_spool(),
        &e2e_receipt("receipt-1", peer, &self_name, &out_id),
    )
    .unwrap();
    mailbox_tick(&state);
    let mailbox = load_mailbox_state(&state, &session_id).unwrap();
    assert_eq!(mailbox.entries[0].state, "read");
    assert!(mailbox.entries[0].notified);
    let notices = |state: &AppState| {
        state.sessions.lock().unwrap()[&session_id]
            .turns
            .iter()
            .flat_map(|turn| turn.user_entries.iter())
            .filter(|entry| {
                entry.text.contains("[mailbox] 邮件")
                    && entry.text.contains(&out_id)
                    && entry.text.contains("读取")
            })
            .count()
    };
    assert_eq!(notices(&state), 1);
    mailbox_tick(&state);
    assert_eq!(notices(&state), 1, "the read notice surfaces exactly once");
}

#[test]
fn streaming_preview_broadcasts_are_throttled_and_terminal_answer_drops_pending() {
    let state = routing_test_state();
    let session_id = "session_a";
    let web_turn = start_web_turn(&state, session_id, "throttle the preview stream").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_throttle";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );
    let mut receiver = state.events.subscribe();
    let preview = |attempt: u64, revision: u64, text: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": attempt,
                "revision": revision,
                "interruption": null,
                "response": {
                    "attempt": attempt,
                    "revision": revision,
                    "text": text,
                    "status": "streaming"
                }
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    // The first frame of a turn is outside any window and broadcasts at once.
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 1, "first"));
    assert_eq!(drain_wire_events(&mut receiver).len(), 1);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());

    // Frames inside the window are withheld from the wire while the
    // server-side projection keeps tracking the newest revision.
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 2, "second"));
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 3, "third"));
    assert_eq!(drain_wire_events(&mut receiver).len(), 0);
    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[session_id];
        let turn = session
            .turns
            .iter()
            .find(|turn| turn.turn_id == web_turn.turn_id)
            .unwrap();
        assert_eq!(turn.preview.as_ref().unwrap()["revision"], 3);
        assert!(session.preview_throttle.pending.is_some());
    }

    // Once the window elapses the drain releases the newest withheld frame
    // exactly once.
    std::thread::sleep(std::time::Duration::from_millis(160));
    response_preview::flush_pending(&state, session_id);
    let drained = drain_wire_events(&mut receiver);
    assert_eq!(drained.len(), 1);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());

    // A withheld frame of a finished turn is dropped, never broadcast late on
    // top of the terminal answer.
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 4, "stale"));
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_some());
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Completed,
            },
        )),
    );
    response_preview::flush_pending(&state, session_id);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());
    // The Finished projection itself is broadcast, but the withheld stale
    // preview frame must never leak on top of the terminal answer.
    let drained = drain_wire_events(&mut receiver);
    assert!(
        drained.iter().all(|event| match event {
            WireEvent::CoreTopic { event, .. } => {
                event["topic"]["name"] != json!("core.model.preview")
            }
            _ => true,
        }),
        "a finished turn must not leak its withheld preview frame"
    );
}

#[test]
fn settled_intermediate_preview_bypasses_broadcast_throttle_without_later_events() {
    let state = routing_test_state();
    let session_id = "session_a";
    let _web_turn = start_web_turn(&state, session_id, "settle the intermediate preview").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_intermediate_preview";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );
    let mut receiver = state.events.subscribe();
    let preview = |revision: u64, status: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": 1,
                "revision": revision,
                "interruption": null,
                "response": {
                    "attempt": 1,
                    "revision": revision,
                    "text": "partial answer",
                    "status": status
                }
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    // A streaming frame opens the throttle window and broadcasts at once.
    response_preview::publish(&state, session_id, &worker_id, &preview(1, "streaming"));
    assert_eq!(drain_wire_events(&mut receiver).len(), 1);

    // The parser settles the attempt as intermediate. This is a one-shot state
    // transition, not another streaming tick; it must not wait for a later
    // topic event, because the next event may be a long-running foreground tool
    // with no preview traffic until it finishes.
    response_preview::publish(&state, session_id, &worker_id, &preview(2, "intermediate"));
    let drained = drain_wire_events(&mut receiver);
    assert_eq!(
        drained.len(),
        1,
        "settled intermediate frame must broadcast immediately: {drained:?}"
    );
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());
    let status = match &drained[0] {
        WireEvent::CoreTopic { event, .. } => event["payload"]["response"]["status"].clone(),
        _ => json!(null),
    };
    assert_eq!(status, json!("intermediate"));

    // If a streaming frame is already withheld, the settled frame must flush it
    // first so wire order remains monotonic.
    response_preview::publish(&state, session_id, &worker_id, &preview(3, "streaming"));
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_some());
    response_preview::publish(&state, session_id, &worker_id, &preview(4, "intermediate"));
    let drained = drain_wire_events(&mut receiver);
    assert_eq!(drained.len(), 2);
    let statuses = drained
        .iter()
        .map(|event| match event {
            WireEvent::CoreTopic { event, .. } => event["payload"]["response"]["status"].clone(),
            _ => json!(null),
        })
        .collect::<Vec<_>>();
    assert_eq!(statuses, vec![json!("streaming"), json!("intermediate")]);
}

#[test]
fn streaming_preview_interruption_frame_survives_terminal_flush() {
    let state = routing_test_state();
    let session_id = "session_a";
    let _web_turn =
        start_web_turn(&state, session_id, "stop keeps the interruption banner").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_stop";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );
    let mut receiver = state.events.subscribe();
    let preview = |attempt: u64, revision: u64, interruption: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": attempt,
                "revision": revision,
                "interruption": if interruption.is_empty() {
                    json!(null)
                } else {
                    json!(interruption)
                },
                "response": {
                    "attempt": attempt,
                    "revision": revision,
                    "text": "HTTP early response",
                    "status": "streaming"
                }
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    // The last streaming chunk broadcasts immediately; the Stop frame that
    // follows lands inside the same throttle window and is withheld.
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 1, ""));
    assert_eq!(drain_wire_events(&mut receiver).len(), 1);
    response_preview::publish(&state, session_id, &worker_id, &preview(1, 2, "cancelled"));
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_some());

    // The turn reaches its terminal cancelled projection before the window
    // elapses. Ordinary stale stream frames are dropped on terminal flush,
    // but the interruption frame is the only carrier of the Stopped banner
    // and must be broadcast instead.
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(
            agent_core::FinishedTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                outcome: agent_core::TurnProjectionOutcome::Cancelled,
            },
        )),
    );
    // The terminal projection itself reaches the wire; drain it before the
    // flush so the remaining assertions only see the interruption frame.
    drain_wire_events(&mut receiver);
    response_preview::flush_pending(&state, session_id);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());
    let drained = drain_wire_events(&mut receiver);
    assert_eq!(
        drained.len(),
        1,
        "the interruption frame must be broadcast, not dropped as stale"
    );
    assert!(drained.iter().any(|event| match event {
        WireEvent::CoreTopic { event, .. } => {
            event["payload"]["interruption"] == json!("cancelled")
        }
        _ => false,
    }));
}

#[test]
fn thinking_preview_frames_bypass_answer_throttle() {
    let state = routing_test_state();
    let session_id = "session_a";
    let _web_turn = start_web_turn(&state, session_id, "keep thinking fluid").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_thinking_live";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );
    let mut receiver = state.events.subscribe();
    let thinking = |revision: u64, tail: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": 1,
                "revision": revision,
                "interruption": null,
                "response": null,
                "stream_phase": "thinking",
                "thinking_words": 12,
                "thinking_tail": tail,
                "thinking_elapsed_ms": 500
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    // Thinking frames are cheap and must not wait behind the answer-preview
    // throttle: each new tail should reach the wire immediately.
    for revision in 1..=3 {
        response_preview::publish(
            &state,
            session_id,
            &worker_id,
            &thinking(revision, &format!("tail-{revision}")),
        );
        assert_eq!(
            drain_wire_events(&mut receiver).len(),
            1,
            "thinking frame {revision} was withheld"
        );
        assert!(
            state.sessions.lock().unwrap()[session_id]
                .preview_throttle
                .pending
                .is_none(),
            "thinking frame {revision} left a pending preview"
        );
    }

    // The answer-preview path keeps the original throttle.
    let answer = CoreTopicEvent::new(
        session_id,
        CoreTopic::new("core.model.preview", json!({})),
        CoreSessionState::WaitingModel,
        json!({
            "turn_id": core_turn_id,
            "attempt": 1,
            "revision": 4,
            "interruption": null,
            "response": {"attempt": 1, "revision": 4, "text": "answer", "status": "streaming"},
            "stream_phase": "responding",
            "thinking_tail": ""
        }),
    )
    .with_worker_scope(test_context_id(session_id), worker_id.clone());
    response_preview::publish(&state, session_id, &worker_id, &answer);
    assert_eq!(drain_wire_events(&mut receiver).len(), 0);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_some());
}

#[test]
fn settled_final_preview_bypasses_broadcast_throttle_and_keeps_wire_order() {
    let state = routing_test_state();
    let session_id = "session_a";
    let _web_turn = start_web_turn(&state, session_id, "publish the final preview").unwrap();
    let worker_id = test_worker_id(session_id);
    let core_turn_id = "core_turn_final_preview";
    handle_worker_event(
        &state,
        session_id,
        CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
            agent_core::ActiveTurnProjection {
                token: agent_core::TurnToken {
                    session_id: session_id.to_string(),
                    turn_id: core_turn_id.to_string(),
                    epoch: 1,
                },
                stop_requested: false,
                input_admission: agent_core::TurnInputAdmission::Open,
                activity: agent_core::TurnActivity::Running,
            },
        )),
    );
    let mut receiver = state.events.subscribe();
    let preview = |attempt: u64, revision: u64, text: &str, status: &str| {
        CoreTopicEvent::new(
            session_id,
            CoreTopic::new("core.model.preview", json!({})),
            CoreSessionState::WaitingModel,
            json!({
                "turn_id": core_turn_id,
                "attempt": attempt,
                "revision": revision,
                "interruption": null,
                "response": {
                    "attempt": attempt,
                    "revision": revision,
                    "text": text,
                    "status": status
                }
            }),
        )
        .with_worker_scope(test_context_id(session_id), worker_id.clone())
    };

    // First frame broadcasts at once; the next streaming frame falls inside
    // the throttle window and is withheld.
    response_preview::publish(
        &state,
        session_id,
        &worker_id,
        &preview(1, 1, "partial answer", "streaming"),
    );
    response_preview::publish(
        &state,
        session_id,
        &worker_id,
        &preview(1, 2, "final answer", "streaming"),
    );
    assert_eq!(drain_wire_events(&mut receiver).len(), 1);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_some());

    // The settled Final frame is the answer itself. It must flush the withheld
    // streaming frame and broadcast immediately; otherwise the following
    // terminal turn event drops it as a stale pending preview and the UI never
    // receives a Final model preview.
    response_preview::publish(
        &state,
        session_id,
        &worker_id,
        &preview(1, 3, "final answer", "final"),
    );
    let drained = drain_wire_events(&mut receiver);
    assert_eq!(
        drained.len(),
        2,
        "final frame must flush pending and broadcast: {drained:?}"
    );
    let statuses = drained
        .iter()
        .map(|event| match event {
            WireEvent::CoreTopic { event, .. } => event["payload"]["response"]["status"].clone(),
            _ => json!(null),
        })
        .collect::<Vec<_>>();
    assert_eq!(statuses, vec![json!("streaming"), json!("final")]);
    assert!(state.sessions.lock().unwrap()[session_id]
        .preview_throttle
        .pending
        .is_none());
}

mod session_resource_observation_tests {
    use super::{handle_command, routing_test_state, ClientCommand, WireEvent, TEST_PORT};
    use crate::server::session_resource_monitor::{
        dominant_memory_session, dominant_share_suffix, render_observation, CachedResourceSweep,
        ResourceObservation, ResourceSampleCache, SessionObservationState,
    };
    use agent_core::resource_caps::{JobResourceUsage, SessionResourceUsage, SystemResourceUsage};

    fn usage(
        cpu_usage_usec: u64,
        memory_current_bytes: Option<u64>,
        memory_high_bytes: Option<u64>,
        oom_kill_count: u64,
    ) -> SessionResourceUsage {
        SessionResourceUsage {
            cpu_usage_usec: Some(cpu_usage_usec),
            cpu_quota_cores: Some(2.8),
            memory_current_bytes,
            memory_anon_bytes: None,
            memory_file_bytes: None,
            memory_file_mapped_bytes: None,
            memory_peak_bytes: None,
            swap_current_bytes: None,
            memory_high_bytes,
            memory_max_bytes: None,
            oom_kill_count,
            jobs: Vec::new(),
        }
    }

    fn usage_with_jobs(
        memory_current_bytes: Option<u64>,
        memory_high_bytes: Option<u64>,
        jobs: Vec<JobResourceUsage>,
    ) -> SessionResourceUsage {
        SessionResourceUsage {
            cpu_usage_usec: Some(0),
            cpu_quota_cores: Some(2.8),
            memory_current_bytes,
            memory_anon_bytes: None,
            memory_file_bytes: None,
            memory_file_mapped_bytes: None,
            memory_peak_bytes: None,
            swap_current_bytes: None,
            memory_high_bytes,
            memory_max_bytes: None,
            oom_kill_count: jobs.iter().map(|job| job.oom_kill_count).sum(),
            jobs,
        }
    }

    fn job(scope_name: &str, oom_kill_count: u64) -> JobResourceUsage {
        JobResourceUsage {
            scope_name: scope_name.to_string(),
            oom_kill_count,
            memory_current_bytes: Some(1024),
        }
    }

    #[test]
    fn resource_usage_query_shares_the_monitor_sweep_across_tabs() {
        let state = routing_test_state();
        let cached = SessionResourceUsage {
            memory_current_bytes: Some(4_000),
            memory_anon_bytes: Some(3_000),
            cpu_usage_usec: Some(1_000_000),
            ..Default::default()
        };
        let mut sessions = std::collections::HashMap::new();
        sessions.insert("session_a".to_string(), cached);
        state.resource_samples.publish_sweep(CachedResourceSweep {
            sampled_at_ms: 12345,
            system: Some(SystemResourceUsage {
                cpu_busy_ticks: Some(10),
                cpu_total_ticks: Some(20),
                memory_total_bytes: Some(32 * 1024 * 1024 * 1024),
                memory_available_bytes: Some(16 * 1024 * 1024 * 1024),
            }),
            sessions,
        });

        let event = handle_command(
            &state,
            TEST_PORT,
            ClientCommand::SessionResourceUsageQuery {
                session_id: "session_a".to_string(),
            },
        )
        .unwrap()
        .unwrap();
        let WireEvent::SessionResourceUsage {
            sampled_at_ms,
            usage,
            system,
            ..
        } = event
        else {
            panic!("expected a session resource usage event")
        };
        // The cached sweep timestamp, not a fresh wall-clock sample: every
        // tab reads the same monitor sweep.
        assert_eq!(sampled_at_ms, 12345);
        let usage = usage.expect("cached session sample must surface");
        assert_eq!(usage.memory_current_bytes, Some(4_000));
        assert_eq!(usage.memory_anon_bytes, Some(3_000));
        let system = system.expect("cached system sample must surface");
        assert_eq!(system.cpu_total_ticks, Some(20));
    }

    #[test]
    fn resource_sample_cache_replaces_the_whole_sweep_atomically() {
        let cache = ResourceSampleCache::new();
        let mut sessions = std::collections::HashMap::new();
        sessions.insert("a".to_string(), SessionResourceUsage::default());
        sessions.insert("b".to_string(), SessionResourceUsage::default());
        // A sweep without a usable machine-wide snapshot is never served:
        // queries keep their direct-probe fallback.
        cache.publish_sweep(CachedResourceSweep {
            sampled_at_ms: 1,
            system: None,
            sessions,
        });
        assert!(cache.lookup_sweep("a").is_none());

        let mut sessions = std::collections::HashMap::new();
        sessions.insert("a".to_string(), SessionResourceUsage::default());
        sessions.insert("b".to_string(), SessionResourceUsage::default());
        cache.publish_sweep(CachedResourceSweep {
            sampled_at_ms: 2,
            system: Some(SystemResourceUsage {
                cpu_busy_ticks: Some(1),
                cpu_total_ticks: Some(2),
                memory_total_bytes: Some(8),
                memory_available_bytes: Some(4),
            }),
            sessions,
        });
        assert!(cache.lookup_sweep("a").is_some());
        assert!(cache.lookup_sweep("b").is_some());

        // A later sweep only contains sessions still in the live set, so
        // replacing it drops everything that left — atomically, with no
        // per-session bookkeeping and no way for the cache to grow.
        cache.publish_sweep(CachedResourceSweep {
            sampled_at_ms: 3,
            system: Some(SystemResourceUsage {
                cpu_busy_ticks: Some(1),
                cpu_total_ticks: Some(2),
                memory_total_bytes: Some(8),
                memory_available_bytes: Some(4),
            }),
            sessions: std::collections::HashMap::new(),
        });
        assert!(cache.lookup_sweep("a").is_none());
        assert!(cache.lookup_sweep("b").is_none());
    }

    #[test]
    fn cpu_alert_requires_forty_seconds_of_sustained_load() {
        let mut state = SessionObservationState::default();
        let step = std::time::Duration::from_secs(2);
        let mut usage_usec = 1_000_000u64;
        // First sample only establishes the baseline.
        assert!(state
            .observe(&usage(usage_usec, None, None, 0), step, Some(28))
            .is_empty());
        for sample in 1..=19 {
            usage_usec += 5_600_000; // 2.8 cores over two seconds
            assert!(
                state
                    .observe(&usage(usage_usec, None, None, 0), step, Some(28))
                    .is_empty(),
                "must stay quiet at {}s",
                sample * 2
            );
        }
        usage_usec += 5_600_000;
        let observations = state.observe(&usage(usage_usec, None, None, 0), step, Some(28));
        assert_eq!(observations.len(), 1);
        assert!(matches!(
            observations[0],
            ResourceObservation::CpuHigh { .. }
        ));
    }

    #[test]
    fn cpu_alert_resets_after_a_low_load_window() {
        let mut state = SessionObservationState::default();
        let step = std::time::Duration::from_secs(2);
        let mut usage_usec = 1_000_000u64;
        state.observe(&usage(usage_usec, None, None, 0), step, Some(28));
        for _ in 0..20 {
            usage_usec += 5_600_000;
            state.observe(&usage(usage_usec, None, None, 0), step, Some(28));
        }
        for _ in 0..3 {
            state.observe(&usage(usage_usec, None, None, 0), step, Some(28));
        }
        for _ in 0..19 {
            usage_usec += 5_600_000;
            assert!(state
                .observe(&usage(usage_usec, None, None, 0), step, Some(28))
                .is_empty());
        }
        usage_usec += 5_600_000;
        assert_eq!(
            state
                .observe(&usage(usage_usec, None, None, 0), step, Some(28))
                .len(),
            1
        );
    }

    #[test]
    fn oom_counter_increment_names_the_killed_job_once_per_kill() {
        let mut state = SessionObservationState::default();
        let step = std::time::Duration::from_secs(2);
        assert!(state
            .observe(
                &usage_with_jobs(Some(1024), None, vec![job("job-1-1", 0)]),
                step,
                Some(28)
            )
            .is_empty());
        let killed = state.observe(
            &usage_with_jobs(Some(2048), None, vec![job("job-1-1", 1)]),
            step,
            Some(28),
        );
        assert_eq!(killed.len(), 1);
        assert!(matches!(
            &killed[0],
            ResourceObservation::OomKilled {
                killed_jobs,
                killed_job_total: 1,
                peak_bytes: Some(1024),
                ..
            } if killed_jobs == &vec!["job-1-1".to_string()]
        ));
        assert!(state
            .observe(
                &usage_with_jobs(Some(2048), None, vec![job("job-1-1", 1)]),
                step,
                Some(28)
            )
            .is_empty());
        let second = state.observe(
            &usage_with_jobs(Some(2048), None, vec![job("job-1-1", 2)]),
            step,
            Some(28),
        );
        assert_eq!(second.len(), 1);
        assert!(matches!(
            &second[0],
            ResourceObservation::OomKilled {
                killed_jobs,
                killed_job_total: 1,
                ..
            } if killed_jobs == &vec!["job-1-1".to_string()]
        ));
    }

    #[test]
    fn historical_oom_counts_are_baselined_and_never_replayed() {
        let mut state = SessionObservationState::default();
        let step = std::time::Duration::from_secs(2);
        let historical = vec![job("job-a", 3), job("job-b", 2)];
        // First sample: counters already nonzero, but they predate this
        // monitor and must not produce a prompt.
        assert!(state
            .observe(
                &usage_with_jobs(Some(1024), None, historical.clone()),
                step,
                Some(28)
            )
            .is_empty());
        // Unchanged counters stay silent.
        assert!(state
            .observe(
                &usage_with_jobs(Some(1024), None, historical),
                step,
                Some(28)
            )
            .is_empty());
        // Only job-b moved in this window; job-a's history is not mentioned.
        let killed = state.observe(
            &usage_with_jobs(Some(1536), None, vec![job("job-a", 3), job("job-b", 3)]),
            step,
            Some(28),
        );
        assert_eq!(killed.len(), 1);
        assert!(matches!(
            &killed[0],
            ResourceObservation::OomKilled {
                killed_jobs,
                killed_job_total: 1,
                peak_bytes: Some(1024),
                ..
            } if killed_jobs == &vec!["job-b".to_string()]
        ));
    }

    #[test]
    fn oom_without_a_job_leaf_still_reports_the_session() {
        let mut state = SessionObservationState::default();
        let step = std::time::Duration::from_secs(2);
        state.observe(&usage(0, Some(1024), None, 0), step, Some(28));
        let killed = state.observe(&usage(0, Some(2048), None, 1), step, Some(28));
        assert_eq!(killed.len(), 1);
        assert!(matches!(
            &killed[0],
            ResourceObservation::OomKilled {
                killed_jobs,
                killed_job_total: 0,
                peak_bytes: Some(1024),
                ..
            } if killed_jobs.is_empty()
        ));
    }

    #[test]
    fn dominant_share_picks_the_largest_current_session() {
        let samples = vec![
            ("session-a".to_string(), Some(3 * 1024 * 1024 * 1024)),
            ("session-b".to_string(), Some(1024 * 1024 * 1024)),
            ("session-c".to_string(), None),
        ];
        assert_eq!(
            dominant_memory_session(&samples),
            Some((
                "session-a".to_string(),
                3 * 1024 * 1024 * 1024,
                4 * 1024 * 1024 * 1024
            ))
        );
        assert_eq!(
            dominant_memory_session(&[("empty".to_string(), Some(0))]),
            None
        );
    }

    #[test]
    fn observations_render_the_requested_runtime_wording() {
        let cpu = render_observation(
            &ResourceObservation::CpuHigh {
                cores: 2.8,
                quota_cores: Some(2.8),
                memory_current_bytes: Some(3 * 1024 * 1024 * 1024),
            },
            Some(32 * 1024 * 1024 * 1024),
        );
        assert!(cpu.starts_with(
            "Runtime observation: task CPU load in this session has stayed high for more than 40s"
        ));
        assert!(cpu.contains("3.0G"));
        assert!(cpu.contains("9% of total memory"));

        let oom = render_observation(
            &ResourceObservation::OomKilled {
                killed_jobs: vec!["job-1-1".to_string()],
                killed_job_total: 1,
                peak_bytes: Some(2 * 1024 * 1024 * 1024),
                high_bytes: Some(1_600_000_000),
            },
            Some(32 * 1024 * 1024 * 1024),
        );
        assert!(oom.starts_with(
            "Runtime observation: job-1-1 in this session was OOM-killed; total task memory usage 2.0G (6% of total memory)"
        ));
        assert!(oom.ends_with("above the quota threshold."));

        let oom_without_quota = render_observation(
            &ResourceObservation::OomKilled {
                killed_jobs: vec!["job-1-1".to_string(), "job-1-2".to_string()],
                killed_job_total: 3,
                peak_bytes: Some(2 * 1024 * 1024 * 1024),
                high_bytes: Some(3 * 1024 * 1024 * 1024),
            },
            None,
        );
        assert!(oom_without_quota.starts_with(
            "Runtime observation: job-1-1, job-1-2 and 1 more job in this session were OOM-killed"
        ));
        assert!(oom_without_quota.contains("total task memory usage 2.0G."));
        assert!(!oom_without_quota.contains("quota threshold"));

        let oom_unattributed = render_observation(
            &ResourceObservation::OomKilled {
                killed_jobs: Vec::new(),
                killed_job_total: 0,
                peak_bytes: None,
                high_bytes: None,
            },
            None,
        );
        assert!(oom_unattributed.starts_with(
            "Runtime observation: Tasks in this session were OOM-killed; total task memory usage memory stats unavailable."
        ));

        let dominant = render_observation(
            &ResourceObservation::OomDominantShare {
                top_bytes: 3 * 1024 * 1024 * 1024,
                total_bytes: 4 * 1024 * 1024 * 1024,
            },
            Some(32 * 1024 * 1024 * 1024),
        );
        assert!(dominant.contains("an OOM kill just happened"));
        assert!(dominant.contains("largest memory usage of all sessions"));
        assert!(dominant.contains("3.0G, 75% of the total across sessions"));

        let suffix = dominant_share_suffix(75.4);
        assert_eq!(
            suffix,
            " This session now has the largest memory usage of all sessions (75% of the total across sessions)."
        );
    }
}

mod session_work_file_update_tests {
    use crate::server::session_work_file_monitor::{WorkFileStamp, WorkFileWatchState};
    use std::collections::HashSet;
    use std::time::{Duration, Instant, SystemTime};

    fn stamp(seconds: u64, len: u64) -> WorkFileStamp {
        WorkFileStamp {
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
            len,
        }
    }

    #[test]
    fn existing_file_is_only_a_baseline() {
        let mut state = WorkFileWatchState::default();
        let start = Instant::now();
        assert!(!state.observe("s1", Some(stamp(1, 10)), start));
        assert!(!state.observe("s1", Some(stamp(1, 10)), start + Duration::from_secs(1)));
    }

    #[test]
    fn a_changed_stamp_notifies_once() {
        let mut state = WorkFileWatchState::default();
        let start = Instant::now();
        assert!(!state.observe("s1", Some(stamp(1, 10)), start));
        assert!(state.observe("s1", Some(stamp(2, 11)), start + Duration::from_secs(2)));
        assert!(!state.observe("s1", Some(stamp(2, 11)), start + Duration::from_secs(3)));
    }

    #[test]
    fn burst_writes_coalesce_inside_the_cooldown_window() {
        let mut state = WorkFileWatchState::default();
        let start = Instant::now();
        assert!(!state.observe("s1", Some(stamp(1, 10)), start));
        assert!(state.observe("s1", Some(stamp(2, 11)), start + Duration::from_secs(1)));
        assert!(!state.observe("s1", Some(stamp(3, 12)), start + Duration::from_secs(2)));
        assert!(state.observe("s1", Some(stamp(4, 13)), start + Duration::from_secs(4)));
    }

    #[test]
    fn creating_a_missing_file_is_a_change_but_deletion_is_quiet() {
        let mut state = WorkFileWatchState::default();
        let start = Instant::now();
        assert!(!state.observe("s1", None, start));
        assert!(state.observe("s1", Some(stamp(1, 10)), start + Duration::from_secs(2)));
        assert!(!state.observe("s1", None, start + Duration::from_secs(3)));
    }

    #[test]
    fn removed_sessions_lose_their_baseline() {
        let mut state = WorkFileWatchState::default();
        let start = Instant::now();
        assert!(!state.observe("s1", Some(stamp(1, 10)), start));
        state.retain_sessions(&HashSet::new());
        assert!(!state.observe("s1", Some(stamp(2, 11)), start + Duration::from_secs(3)));
    }

    #[test]
    fn legacy_work_file_update_is_no_longer_a_user_entry_kind() {
        assert_eq!(
            crate::server::history_user_entry_kind(Some("work_file_update")),
            "task"
        );
    }
}

mod session_work_file_update_persistence_tests {
    use super::*;

    #[test]
    fn update_notice_is_appended_to_the_latest_turn_and_persisted() {
        let state = routing_test_state();
        let created_at_ms = now_ms();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let session = sessions.get_mut("session_a").expect("test session");
            session.turns.push(WebTurn {
                preview: None,
                turn_id: "turn-work-file".to_string(),
                state: "finished".to_string(),
                created_at_ms,
                interrupted_at_ms: None,
                user_entries: vec![WebTurnUserEntry {
                    kind: "task".to_string(),
                    text: "do the work".to_string(),
                    attachments: Vec::new(),
                    created_at_ms,
                    timeline_seq: Some(0),
                    command_id: None,
                    delivery_state: None,
                    worker_roles: Vec::new(),
                }],
                events: Vec::new(),
                final_answer: Some("done".to_string()),
                completion: Some(serde_json::json!({ "stop_reason": "Completed" })),
                events_slimmed: false,
                history_event_count: 0,

                file_changes: None,
                file_change_state: TurnFileChangeAccumulator::default(),
            });
        }

        let turn = crate::server::session_work_file_monitor::append_work_file_update_notice(
            &state,
            "session_a",
        )
        .unwrap()
        .expect("a session with a turn can host the notice");
        assert_eq!(turn.turn_id, "turn-work-file");
        // The notice rides the work-stream event chain; it never becomes a
        // user entry or model input.
        let event = turn.events.last().expect("notice event");
        assert_eq!(event.source, "ui_activity");
        assert_eq!(event.payload["kind"], "work_file_notice");
        assert!(event.timeline_seq.is_some());
        assert_eq!(turn.user_entries.len(), 1);
        assert_eq!(turn.user_entries[0].kind, "task");

        let store = current_session_store(&state).unwrap();
        let records = read_all_history_records(&store.history_path_for_session("session_a"))
            .expect("history records");
        assert!(records.iter().any(|record| matches!(
            record,
            agent_core::session_store::ChatHistoryRecord::Event {
                kind: agent_core::session_store::ChatHistoryEventKind::RuntimeNotice,
                turn_id,
                extra,
                ..
            } if turn_id == "turn-work-file"
                && extra.get("source").and_then(serde_json::Value::as_str) == Some("ui_activity")
                && extra
                    .get("payload")
                    .and_then(|payload| payload.get("kind"))
                    .and_then(serde_json::Value::as_str)
                    == Some("work_file_notice")
        )));

        // The persisted shape must round-trip through restore as a work-stream
        // notice, not as user input.
        let restored = crate::server::restored_turns_from_history_records(&records);
        let restored_turn = restored
            .iter()
            .find(|turn| turn.turn_id == "turn-work-file")
            .expect("restored turn");
        // Only the notice event was persisted, so restore must not invent a
        // user entry for it.
        assert!(restored_turn.user_entries.is_empty());
        assert!(restored_turn.events.iter().any(|event| {
            event.source == "ui_activity" && event.payload["kind"] == "work_file_notice"
        }));
    }

    #[test]
    fn update_notice_has_no_position_without_a_turn() {
        let state = routing_test_state();
        let appended = crate::server::session_work_file_monitor::append_work_file_update_notice(
            &state,
            "session_a",
        )
        .unwrap();
        assert!(appended.is_none());
    }

    #[test]
    fn restore_migrates_a_legacy_notice_into_the_work_stream() {
        let records = vec![agent_core::session_store::ChatHistoryRecord::Message {
            role: agent_core::session_store::ChatHistoryRole::User,
            turn_id: "turn-legacy".to_string(),
            created_at_ms: 10,
            kind: Some("work_file_update".to_string()),
            command_id: None,
            delivery_state: None,
            content: "Session work notes updated.".to_string(),
        }];

        let turns = crate::server::restored_turns_from_history_records(&records);

        assert_eq!(turns.len(), 1);
        let turn = &turns[0];
        assert_eq!(turn.turn_id, "turn-legacy");
        // Legacy rows were user entries; restoring must move them onto the
        // notice event chain instead of replaying them as user input.
        assert!(turn.user_entries.is_empty());
        let event = turn.events.last().expect("restored notice event");
        assert_eq!(event.source, "ui_activity");
        assert_eq!(event.payload["kind"], "work_file_notice");
    }
}

#[test]
fn resource_caps_startup_summary_reports_both_dimensions() {
    let caps = WireResourceCaps {
        cpu: WireResourceCapDimension {
            enabled: true,
            percent: 85.0,
            kernel: "applied".to_string(),
            limit: Some("2380000 100000".to_string()),
            reason: None,
            blocker: None,
            escalation_required: false,
        },
        mem: WireResourceCapDimension {
            enabled: true,
            percent: 85.0,
            kernel: "unavailable".to_string(),
            limit: None,
            reason: Some("shared cgroup root is not owned by this instance".to_string()),
            blocker: None,
            escalation_required: false,
        },
        scope: "/sys/fs/cgroup/test.scope".to_string(),
    };
    let lines = resource_caps_summary_lines(&caps);
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        "[resource_caps] CPU limit: 85% applied (23.8 cores)"
    );
    assert_eq!(
        lines[1],
        "[resource_caps] MEM limit: 85% unavailable (shared cgroup root is not owned by this instance)"
    );
}

#[test]
fn resource_caps_startup_summary_marks_disabled_dimensions() {
    let caps = WireResourceCaps {
        cpu: WireResourceCapDimension {
            enabled: false,
            percent: 85.0,
            kernel: "disabled".to_string(),
            limit: None,
            reason: None,
            blocker: None,
            escalation_required: false,
        },
        mem: WireResourceCapDimension {
            enabled: true,
            percent: 50.0,
            kernel: "applied".to_string(),
            limit: Some("123456".to_string()),
            reason: None,
            blocker: None,
            escalation_required: false,
        },
        scope: String::new(),
    };
    let lines = resource_caps_summary_lines(&caps);
    assert_eq!(lines[0], "[resource_caps] CPU limit: off disabled");
    assert_eq!(
        lines[1],
        "[resource_caps] MEM limit: 50% applied (123456 B)"
    );
}

#[test]
fn wire_cap_dimension_prefers_structural_readiness_reason_and_marks_shared_root() {
    let applied = agent_core::resource_caps::ResourceCapStatus::Unavailable {
        reason: "clearing the existing bound failed: EACCES".to_string(),
    };
    let readiness = agent_core::resource_caps::ResourceCapReadiness::Unavailable {
        reason: agent_core::resource_caps::SHARED_INSTANCE_ROOT_REASON.to_string(),
    };
    let dimension = wire_cap_dimension(true, 85.0, Some(&applied), &readiness);
    assert_eq!(dimension.kernel, "unavailable");
    assert_eq!(
        dimension.reason.as_deref(),
        Some(agent_core::resource_caps::SHARED_INSTANCE_ROOT_REASON)
    );
    assert_eq!(dimension.blocker.as_deref(), Some("shared-instance-root"));
    assert!(!dimension.escalation_required);
}

#[test]
fn wire_cap_dimension_keeps_apply_error_when_readiness_is_ready() {
    let applied = agent_core::resource_caps::ResourceCapStatus::Unavailable {
        reason: "write failed: EACCES".to_string(),
    };
    let readiness = agent_core::resource_caps::ResourceCapReadiness::Ready;
    let dimension = wire_cap_dimension(true, 85.0, Some(&applied), &readiness);
    assert_eq!(dimension.reason.as_deref(), Some("write failed: EACCES"));
    assert!(dimension.blocker.is_none());
    assert!(!dimension.escalation_required);
}

#[test]
fn resource_caps_startup_summary_humanizes_applied_limits() {
    let caps = WireResourceCaps {
        cpu: WireResourceCapDimension {
            enabled: true,
            percent: 85.0,
            kernel: "applied".to_string(),
            limit: Some("2380000 100000".to_string()),
            reason: None,
            blocker: None,
            escalation_required: false,
        },
        mem: WireResourceCapDimension {
            enabled: true,
            percent: 85.0,
            kernel: "applied".to_string(),
            limit: Some("high=24063819806; max=28310376243".to_string()),
            reason: None,
            blocker: None,
            escalation_required: false,
        },
        scope: String::new(),
    };
    let lines = resource_caps_summary_lines(&caps);
    assert_eq!(
        lines[0],
        "[resource_caps] CPU limit: 85% applied (23.8 cores)"
    );
    assert_eq!(
        lines[1],
        "[resource_caps] MEM limit: 85% applied (high 22.41 GB, max 26.37 GB)"
    );
    assert_eq!(format_memory_limit("524288000"), "500 MB");
    assert_eq!(format_memory_limit("28310351872"), "26.37 GB");
    assert_eq!(format_cpu_cores("100000 100000").as_deref(), Some("1 core"));
}

fn work_instruction_env_guard() -> std::sync::MutexGuard<'static, ()> {
    static ENV_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    ENV_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap()
}

fn work_instruction_fixture_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(unique_web_id(prefix))
}

#[test]
fn work_instruction_selection_updates_are_authoritative_and_persisted() {
    let _env = work_instruction_env_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let root = work_instruction_fixture_root("timem_web_wi_sel");
    let workspace = root.join("workspace");
    let home = root.join("home");
    std::fs::create_dir_all(workspace.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(workspace.join("AGENTS.md"), "project agents rules").unwrap();
    std::fs::write(workspace.join(".claude/CLAUDE.md"), "nested claude rules").unwrap();
    std::fs::write(home.join(".codex/AGENTS.md"), "global codex rules").unwrap();
    std::env::set_var("TIMEM_WORK_INSTRUCTION_HOME", &home);
    set_test_mem(&state, root.join("data"), ".test_mem");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.current_dir = workspace.display().to_string();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Silent;
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionRefresh {
            session_id: session_id.to_string(),
        },
    )
    .unwrap();

    let agents_path = workspace.join("AGENTS.md").display().to_string();
    let claude_path = workspace.join(".claude/CLAUDE.md").display().to_string();
    let codex_path = home.join(".codex/AGENTS.md").display().to_string();
    {
        let sessions = state.sessions.lock().unwrap();
        let view = &sessions[session_id].work_instruction;
        assert_eq!(view.mode, "silent");
        let paths: Vec<_> = view.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                agents_path.as_str(),
                claude_path.as_str(),
                codex_path.as_str()
            ]
        );
        assert!(view.files.iter().all(|file| file.selected));
        assert_eq!(view.files[0].source, "project");
        assert_eq!(view.files[2].source, "global");
        assert_eq!(
            view.files[0].size_bytes,
            "project agents rules".len() as u64
        );
        assert_eq!(view.files[1].size_bytes, "nested claude rules".len() as u64);
        assert_eq!(view.files[2].size_bytes, "global codex rules".len() as u64);
        assert!(view.session_work_file.ends_with("Timem.md"));
    }

    // The always-resident session work file reports its live byte size, so the
    // picker can show size and token estimates without a separate read path.
    let work_file_path = {
        let sessions = state.sessions.lock().unwrap();
        PathBuf::from(&sessions[session_id].work_instruction.session_work_file)
    };
    std::fs::create_dir_all(work_file_path.parent().unwrap()).unwrap();
    std::fs::write(&work_file_path, "work state").unwrap();
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionRefresh {
            session_id: session_id.to_string(),
        },
    )
    .unwrap();
    {
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id]
                .work_instruction
                .session_work_file_size_bytes,
            "work state".len() as u64
        );
    }

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionSelectionUpdate {
            session_id: session_id.to_string(),
            path: agents_path.clone(),
            selected: false,
        },
    )
    .unwrap();

    {
        let sessions = state.sessions.lock().unwrap();
        let session = &sessions[session_id];
        let selection = session.work_instruction_selection.as_ref().unwrap();
        assert!(!selection.contains(&agents_path));
        let deselected = session
            .work_instruction
            .files
            .iter()
            .find(|file| file.path == agents_path)
            .unwrap();
        assert!(!deselected.selected);
        assert!(session
            .work_instruction
            .files
            .iter()
            .filter(|file| file.path != agents_path)
            .all(|file| file.selected));
    }
    let stored = current_session_store(&state)
        .unwrap()
        .load_session(session_id)
        .unwrap()
        .unwrap();
    // The selection persists in stable sorted order, independent of the
    // project-first discovery order used for context injection.
    let mut expected_selection = vec![claude_path.clone(), codex_path.clone()];
    expected_selection.sort();
    assert_eq!(
        stored.work_instruction_selected_files,
        Some(expected_selection.clone())
    );

    let rejected = handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionSelectionUpdate {
            session_id: session_id.to_string(),
            path: root.join("escape.md").display().to_string(),
            selected: true,
        },
    );
    assert_eq!(rejected.unwrap_err(), "work_instruction_selection_invalid");
    // The rejected patch must not have mutated the persisted selection.
    let stored = current_session_store(&state)
        .unwrap()
        .load_session(session_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.work_instruction_selected_files,
        Some(expected_selection.clone())
    );

    std::env::remove_var("TIMEM_WORK_INSTRUCTION_HOME");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_context_includes_only_selected_work_instructions() {
    let _env = work_instruction_env_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let root = work_instruction_fixture_root("timem_web_wi_ctx");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(workspace.join(".claude")).unwrap();
    std::fs::write(
        workspace.join("AGENTS.md"),
        "project agents unique_wi_agents",
    )
    .unwrap();
    std::fs::write(
        workspace.join(".claude/CLAUDE.md"),
        "nested claude unique_wi_claude",
    )
    .unwrap();
    std::env::remove_var("TIMEM_WORK_INSTRUCTION_HOME");
    set_test_mem(&state, root.join("data"), ".test_mem");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.current_dir = workspace.display().to_string();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Silent;
    }

    let default_context = session_context(&state, session_id, &[]).unwrap().unwrap();
    assert!(default_context.contains("unique_wi_agents"));
    assert!(default_context.contains("unique_wi_claude"));

    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionSelectionUpdate {
            session_id: session_id.to_string(),
            path: workspace.join("AGENTS.md").display().to_string(),
            selected: false,
        },
    )
    .unwrap();
    let filtered = session_context(&state, session_id, &[]).unwrap().unwrap();
    assert!(!filtered.contains("unique_wi_agents"));
    assert!(filtered.contains("unique_wi_claude"));

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn restored_sessions_keep_work_instruction_selection() {
    let _env = work_instruction_env_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let root = work_instruction_fixture_root("timem_web_wi_restore");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("AGENTS.md"), "keep selection rules").unwrap();
    // The fixture home contains no instruction files, so the only candidate
    // is the project AGENTS.md.
    std::env::set_var("TIMEM_WORK_INSTRUCTION_HOME", root.join("home"));
    set_test_mem(&state, root.join("data"), ".test_mem");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.current_dir = workspace.display().to_string();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Silent;
    }
    handle_command(
        &state,
        TEST_PORT,
        ClientCommand::SessionWorkInstructionSelectionUpdate {
            session_id: session_id.to_string(),
            path: workspace.join("AGENTS.md").display().to_string(),
            selected: true,
        },
    )
    .unwrap();

    state.sessions.lock().unwrap().clear();
    assert_eq!(
        restore_stored_sessions_after_runtime_restart(&state).unwrap(),
        1
    );
    let sessions = state.sessions.lock().unwrap();
    let selection = sessions[session_id]
        .work_instruction_selection
        .as_ref()
        .unwrap();
    assert_eq!(
        selection,
        &BTreeSet::from([workspace.join("AGENTS.md").display().to_string()])
    );
    let view = &sessions[session_id].work_instruction;
    assert_eq!(view.files.len(), 1);
    assert!(view.files[0].selected);

    std::env::remove_var("TIMEM_WORK_INSTRUCTION_HOME");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn snapshot_orders_sessions_by_lru_and_fits_each_turns_independently() {
    // 用户反馈：hello 按 session LRU 排序装载，8MiB turns 预算内的随帧携带，
    // 超限会话置空 turns 并标记 `turns_omitted`，客户端选中时按需拉取。
    // LRU 头号会话永远完整携带，保证落地视图可用。
    // 用户反馈：每个会话独立判断装不装得下——装不下的只省略自己，不再把其后
    // 的小会话一并截掉。
    let state = routing_test_state();
    let big_answer = "x".repeat(3 * 1024 * 1024);
    let mk_turn = |turn_id: &str, created_at_ms: u128, answer: Option<String>| WebTurn {
        preview: None,
        turn_id: turn_id.to_string(),
        state: "finished".to_string(),
        created_at_ms,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: answer,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,
        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    let mk_session = |id: &str, ordinal: u32, created_at_ms: u128, answer: Option<String>| {
        let mut session = test_web_session(id, ordinal, format!("Session {id}"));
        session.turns = vec![mk_turn(&format!("turn_{id}"), created_at_ms, answer)];
        session
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        // ordinal 越大越"新"，但 focus 才是 LRU 头：focus_top 必须排最前。
        sessions.insert(
            "zz_ordinal_top".to_string(),
            mk_session("zz_ordinal_top", 900, 9_000, Some(big_answer.clone())),
        );
        sessions.insert(
            "zz_big_keep".to_string(),
            mk_session("zz_big_keep", 800, 8_000, Some(big_answer.clone())),
        );
        sessions.insert(
            "zz_big_omit".to_string(),
            mk_session("zz_big_omit", 700, 7_000, Some(big_answer)),
        );
        sessions.insert(
            "zz_empty".to_string(),
            mk_session("zz_empty", 600, 6_000, None),
        );
    }
    state
        .session_view_focus
        .lock()
        .unwrap()
        .insert("zz_empty".to_string(), 10_000);

    let snapshot = snapshot_for(&state, TEST_PORT);
    let ids: Vec<&str> = snapshot
        .sessions
        .iter()
        .map(|session| session.session_id.as_str())
        .collect();
    assert_eq!(ids.first(), Some(&"zz_empty"), "view-focus 必须排到 LRU 头");
    let find = |id: &str| {
        snapshot
            .sessions
            .iter()
            .find(|session| session.session_id == id)
            .expect("session must ship in the snapshot")
    };
    assert!(
        !find("zz_empty").turns_omitted,
        "LRU 头号会话永远携带完整（瘦身）turns"
    );
    assert!(
        !find("zz_big_keep").turns_omitted && !find("zz_big_keep").turns.is_empty(),
        "预算内的后续会话照常携带 turns"
    );
    // 实际 LRU：empty(focus 10000) → ordinal_top(turn 9000) → big_keep(8000) → big_omit(7000)。
    // empty(161B) + ordinal_top(3M) + big_keep(3M) ≈ 6M 在预算内：三个都带。
    assert!(
        !find("zz_ordinal_top").turns_omitted && !find("zz_big_keep").turns_omitted,
        "预算内的第二、三个会话照常携带 turns"
    );
    // 第四个 3M 会把总量推到 9.4M，超出 8MiB：只省略它自己。
    let omitted = find("zz_big_omit");
    assert!(
        omitted.turns_omitted && omitted.turns.is_empty(),
        "超预算会话置空 turns 并标记 turns_omitted"
    );
    // 夹具里另有两个 2 字节的小会话排在后面：装得下就装，不被大会话连累。
    assert!(
        !find("session_a").turns_omitted && !find("session_b").turns_omitted,
        "排在超预算会话后面的小会话随帧携带"
    );
    // 权威内存态不被投影污染：省略只发生在快照克隆里。
    let memory = state.sessions.lock().unwrap();
    assert!(!memory.get("zz_big_omit").unwrap().turns_omitted);
    assert_eq!(memory.get("zz_big_omit").unwrap().turns.len(), 1);
}

#[test]
fn snapshot_ships_working_sessions_before_lru_within_turns_budget() {
    // 用户反馈：刷新时多个会话并行工作，若按 LRU 让当前选中的会话先吃掉
    // 8MiB 预算，其他活跃会话的 turns 会被省略，切换时只能按需拉取，而拉取
    // 又会被 Hello/事件重放占满的 socket 背压拒绝，表现为"切过去没有内容"。
    // 正在工作的会话必须排在 LRU 之前装进预算。
    let state = routing_test_state();
    let big_answer = "x".repeat(3 * 1024 * 1024);
    let mk_turn = |turn_id: &str, created_at_ms: u128, answer: Option<String>| WebTurn {
        preview: None,
        turn_id: turn_id.to_string(),
        state: "finished".to_string(),
        created_at_ms,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: answer,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,
        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    let mk_session = |id: &str, ordinal: u32, created_at_ms: u128, answer: Option<String>| {
        let mut session = test_web_session(id, ordinal, format!("Session {id}"));
        session.turns = vec![mk_turn(&format!("turn_{id}"), created_at_ms, answer)];
        session
    };
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.insert(
            "zz_lru_big".to_string(),
            mk_session("zz_lru_big", 900, 9_000, Some(big_answer.clone())),
        );
        sessions.insert(
            "zz_working".to_string(),
            mk_session("zz_working", 100, 1_000, Some(big_answer.clone())),
        );
        sessions.insert(
            "zz_idle_small".to_string(),
            mk_session("zz_idle_small", 800, 8_000, Some("small".to_string())),
        );
        sessions.insert(
            "zz_lru_big_2".to_string(),
            mk_session("zz_lru_big_2", 700, 7_000, Some(big_answer)),
        );
        // 只有 zz_working 在工作；LRU 头是 zz_lru_big（view-focus 最新）。
        sessions.get_mut("zz_working").unwrap().state = "working".to_string();
    }
    state
        .session_view_focus
        .lock()
        .unwrap()
        .insert("zz_lru_big".to_string(), 10_000);
    state
        .session_view_focus
        .lock()
        .unwrap()
        .insert("zz_lru_big_2".to_string(), 9_500);

    let snapshot = snapshot_for(&state, TEST_PORT);
    let ids: Vec<&str> = snapshot
        .sessions
        .iter()
        .map(|session| session.session_id.as_str())
        .collect();
    assert_eq!(
        ids.first(),
        Some(&"zz_working"),
        "正在工作的会话必须排在 LRU 头之前：{:?}",
        ids
    );
    let find = |id: &str| {
        snapshot
            .sessions
            .iter()
            .find(|session| session.session_id == id)
            .expect("session must ship in the snapshot")
    };
    assert!(
        !find("zz_working").turns_omitted && !find("zz_working").turns.is_empty(),
        "活跃会话的 turns 必须随 Hello 携带，不能依赖选中后按需拉取"
    );
    assert!(
        !find("zz_lru_big").turns_omitted,
        "LRU 头在 working 之后仍完整携带"
    );
    // 排序 working(3M) → lru_big(3M) → lru_big_2(3M, 超出 8MiB) → idle_small(小)。
    assert!(find("zz_lru_big_2").turns_omitted, "超预算的会话只省略自己");
    assert!(
        !find("zz_idle_small").turns_omitted && !find("zz_idle_small").turns.is_empty(),
        "排在超预算大会话后面的小会话装得下就装，不再被连累"
    );
}

#[test]
fn session_view_recency_prefers_the_latest_of_focus_and_turn_activity() {
    let mut focus = BTreeMap::new();
    focus.insert("a".to_string(), 300u64);
    focus.insert("b".to_string(), 9_000u64);
    let mut session = test_web_session("a", 0, "Session a".to_string());
    session.turns = vec![WebTurn {
        preview: None,
        turn_id: "turn_a".to_string(),
        state: "finished".to_string(),
        created_at_ms: 5_000,
        interrupted_at_ms: None,
        user_entries: Vec::new(),
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,
        file_changes: None,
        file_change_state: TurnFileChangeAccumulator::default(),
    }];
    assert_eq!(session_view_recency(&focus, &session), 5_000);
    let mut session_b = test_web_session("b", 1, "Session b".to_string());
    session_b.turns = session.turns.clone();
    assert_eq!(session_view_recency(&focus, &session_b), 9_000);
    let silent = test_web_session("c", 2, "Session c".to_string());
    assert_eq!(session_view_recency(&focus, &silent), 0);
}

#[test]
fn prune_session_view_focus_drops_dead_sessions_and_caps_entries() {
    let mut focus = BTreeMap::new();
    focus.insert("live_new".to_string(), 3_000u64);
    focus.insert("dead".to_string(), 9_999u64);
    focus.insert("live_old".to_string(), 1_000u64);
    let mut live = BTreeSet::new();
    live.insert("live_new".to_string());
    live.insert("live_old".to_string());
    let pruned = prune_session_view_focus(&focus, &live);
    assert_eq!(pruned.len(), 2);
    assert_eq!(pruned.get("live_new"), Some(&3_000));
    assert_eq!(pruned.get("live_old"), Some(&1_000));
}

#[test]
fn session_context_surfaces_unreadable_instruction_files_and_ancestors() {
    use std::os::unix::fs::PermissionsExt;
    let _env = work_instruction_env_guard();
    let state = routing_test_state();
    let session_id = "session_a";
    let root = work_instruction_fixture_root("timem_web_wi_unreadable");
    let repo = root.join("repo");
    let workspace = repo.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::write(repo.join("CLAUDE.md"), "parent claude unique_wi_parent").unwrap();
    let agents = workspace.join("AGENTS.md");
    std::fs::write(&agents, "project agents unique_wi_agents").unwrap();
    let claude = workspace.join("CLAUDE.md");
    std::fs::write(&claude, "secret unique_wi_claude").unwrap();
    std::env::set_var("TIMEM_WORK_INSTRUCTION_HOME", root.join("home"));
    set_test_mem(&state, root.join("data"), ".test_mem");
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id).unwrap();
        session.current_dir = workspace.display().to_string();
        session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Silent;
    }

    // One unreadable file: the others still load and the gap is named.
    let mut permissions = std::fs::metadata(&claude).unwrap().permissions();
    permissions.set_mode(0o000);
    std::fs::set_permissions(&claude, permissions).unwrap();
    let partial = session_context(&state, session_id, &[]).unwrap().unwrap();
    assert!(partial.contains("unique_wi_agents"), "{partial}");
    assert!(partial.contains("unique_wi_parent"), "{partial}");
    assert!(partial.contains("could not be read"), "{partial}");
    assert!(partial.contains("CLAUDE.md"), "{partial}");
    assert!(!partial.contains("secret unique_wi_claude"));
    assert!(
        !partial.contains(agent_core::WORK_INSTRUCTIONS_UNAVAILABLE_PREFIX),
        "{partial}"
    );

    // Every file unreadable: the marker replaces the block instead of a
    // silent None, so Core keeps the previous anchor and the model sees why.
    let mut permissions = std::fs::metadata(&agents).unwrap().permissions();
    permissions.set_mode(0o000);
    std::fs::set_permissions(&agents, permissions).unwrap();
    let mut permissions = std::fs::metadata(repo.join("CLAUDE.md"))
        .unwrap()
        .permissions();
    permissions.set_mode(0o000);
    std::fs::set_permissions(repo.join("CLAUDE.md"), permissions).unwrap();
    let failed = session_context(&state, session_id, &[]).unwrap().unwrap();
    assert!(
        failed.contains(agent_core::WORK_INSTRUCTIONS_UNAVAILABLE_PREFIX),
        "{failed}"
    );
    assert!(failed.contains("read_work_instruction_failed"), "{failed}");
    assert!(!failed.contains("[BEGIN PROJECT INSTRUCTION"), "{failed}");

    for path in [&agents, &claude, &repo.join("CLAUDE.md")] {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o644);
        let _ = std::fs::set_permissions(path, permissions);
    }
    let _ = std::fs::remove_dir_all(root);
}

/// JSON-protocol scripted model. The first call compacts and only returns once
/// the test releases it; later calls keep working until the test sets
/// `finish`, so the Host's completed-compression hook always has a model
/// round left to receive the refreshed block. Every prompt is captured.
struct CompactionRefreshCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
    compact_released: Arc<AtomicBool>,
    finish: Arc<AtomicBool>,
}

impl ModelClient for CompactionRefreshCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call = {
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(prompt.to_string());
            prompts.len()
        };
        let response = |content: &str| LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                ..UsageStats::zero()
            },
            truncated: false,
        };
        if call == 1 {
            let started = std::time::Instant::now();
            while !self.compact_released.load(Ordering::SeqCst) {
                if should_cancel() || started.elapsed() > Duration::from_secs(10) {
                    return Err("compact_wait_timeout".to_string());
                }
                thread::sleep(Duration::from_millis(5));
            }
            return Ok(response(
                r#"{"free_talk":"compact","context_compress":{"summary":"checkpoint","keywords":"k"}}"#,
            ));
        }
        if self.finish.load(Ordering::SeqCst) {
            Ok(response(
                r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
            ))
        } else {
            Ok(response(r#"{"free_talk":"still working"}"#))
        }
    }
}

#[test]
fn compaction_completion_refreshes_resident_instructions_through_the_supplement_shuttle() {
    let _env = work_instruction_env_guard();
    let mut state = routing_test_state();
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("wi_refresh_session");
    let context_id = test_context_id(&session_id);
    let root = work_instruction_fixture_root("timem_web_wi_refresh");
    let workspace = root.join("workspace");
    let home = root.join("home");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("TIMEM_WORK_INSTRUCTION_HOME", &home);
    set_test_mem(&state, root.join("data"), ".test_mem");
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let compact_released = Arc::new(AtomicBool::new(false));
    let finish = Arc::new(AtomicBool::new(false));
    let runtime_log_path = root.join("runtime.log");
    state.runtime_log = RuntimeLog::with_path_and_limit(runtime_log_path.clone(), 64 * 1024);
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &root,
    );
    let mut config = state.template.settings.lock().unwrap().config.clone();
    config.response_protocol = ResponseProtocolKind::Json;
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(&root, root.join("audit.json"), "test-web", "local"),
            session_id.clone(),
            context_id.clone(),
            Some("WI refresh test".to_string()),
            None,
            CompactionRefreshCaptureModel {
                prompts: prompts.clone(),
                compact_released: compact_released.clone(),
                finish: finish.clone(),
            },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "WI refresh test".to_string());
    session.current_dir = workspace.display().to_string();
    session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Silent;
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: workspace.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);

    // The turn starts with no instruction files at all: the turn-start
    // context is empty and Core has no anchor to re-inject after compaction.
    submit_turn(&state, &session_id, "long running task".to_string()).unwrap();
    let started = std::time::Instant::now();
    while prompts.lock().unwrap().is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "model not called"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!prompts.lock().unwrap()[0].contains("work_directory_instructions"));

    // The instruction file appears mid-turn; the compaction completes while
    // the turn keeps running. The Host's completed-compression hook must push
    // the fresh block through the supplement shuttle on its own (no direct
    // call from the test).
    std::fs::write(workspace.join("AGENTS.md"), "unique_wi_refresh_rules").unwrap();
    compact_released.store(true, Ordering::SeqCst);
    let started = std::time::Instant::now();
    let mut hook_fired = false;
    loop {
        for (event_session_id, event_context_id, event_worker_id, event) in
            drain_worker_events(&state)
        {
            handle_scoped_worker_event(
                &state,
                &event_session_id,
                &event_context_id,
                &event_worker_id,
                event,
            );
        }
        if !hook_fired
            && std::fs::read_to_string(&runtime_log_path)
                .map(|log| log.contains("work_instruction_refreshed_after_compaction"))
                .unwrap_or(false)
        {
            hook_fired = true;
            finish.store(true, Ordering::SeqCst);
        }
        let done = state.sessions.lock().unwrap()[&session_id]
            .messages
            .iter()
            .any(|message| message.text == "done");
        if done || started.elapsed() > Duration::from_secs(20) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(hook_fired, "the Host hook must refresh after compaction");
    let captured = prompts.lock().unwrap().clone();
    assert!(captured.len() >= 3, "prompts: {captured:?}");
    assert!(
        captured[captured.len() - 1].contains("unique_wi_refresh_rules"),
        "the post-compaction prompt must carry the refreshed block: {}",
        captured[captured.len() - 1]
    );
    assert!(state.sessions.lock().unwrap()[&session_id]
        .messages
        .iter()
        .any(|message| message.text == "done"));
    let _ = std::fs::remove_dir_all(root);
}

/// JSON-protocol scripted model for the mid-turn screenshot path: the first
/// call blocks until released, later calls finish once `finish` is set. Every
/// rendered prompt is captured.
struct SupplementImageCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
    bodies: Arc<Mutex<Vec<serde_json::Value>>>,
    released: Arc<AtomicBool>,
    finish: Arc<AtomicBool>,
}

impl ModelClient for SupplementImageCaptureModel {
    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &agent_core::ModelInteractionRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        // Render the real wire body so the test sees what the provider sees.
        let body = agent_core::prepare_model_interaction_http_request(config, request)
            .model_request
            .body;
        self.bodies.lock().unwrap().push(body);
        self.call_model(config, &request.rendered_prompt, audit_file, should_cancel)
    }

    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let response = |content: &str| LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                ..UsageStats::zero()
            },
            truncated: false,
        };
        let started = std::time::Instant::now();
        while !self.released.load(Ordering::SeqCst) {
            if should_cancel() || started.elapsed() > Duration::from_secs(10) {
                return Err("release_wait_timeout".to_string());
            }
            thread::sleep(Duration::from_millis(5));
        }
        self.prompts.lock().unwrap().push(prompt.to_string());
        if self.finish.load(Ordering::SeqCst) {
            Ok(response(
                r#"{"status":"ALL_FINISHED","final_answer":"SUPPLEMENT_IMAGE_DONE"}"#,
            ))
        } else {
            // A working round needs an action under the Json protocol; a
            // trivial shell command keeps the turn alive until the
            // supplement has been consumed.
            Ok(response(
                r#"{"free_talk":"still working","working_still_action":[{"run_bash":{"cmd":"printf ok"}}]}"#,
            ))
        }
    }
}

#[test]
fn mid_turn_screenshot_supplement_reaches_the_model_as_an_image_part() {
    // User feedback (session nkm3jo): a .jpg sent while the model was working
    // only produced an "uploaded files" line; the model called readfile on the
    // binary, got InvalidEncoding and fell back to OCR. The Host must hand
    // the picture to the supplement shuttle (image parts are asserted at the
    // Core wire level by
    // `mid_turn_supplement_images_reach_the_model_anchored_to_their_own_user_block`)
    // and tell the model in the same block that the visual content arrives.
    let state = routing_test_state();
    let ordinal = state.sessions.lock().unwrap().len() as u32;
    let session_id = unique_web_id("wi_supplement_image_session");
    let context_id = test_context_id(&session_id);
    let root = work_instruction_fixture_root("timem_web_supplement_image");
    std::fs::create_dir_all(&root).unwrap();
    set_test_mem(&state, root.join("data"), ".test_mem");
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let bodies: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let released = Arc::new(AtomicBool::new(false));
    let finish = Arc::new(AtomicBool::new(false));
    let core = AgentCore::new(
        STATIC_PROMPT,
        CoreProfile {
            model: "test-model".to_string(),
        },
        &root,
    );
    let mut config = state.template.settings.lock().unwrap().config.clone();
    config.response_protocol = ResponseProtocolKind::Json;
    // Same protocol family as the user's real session (openai-responses).
    config.api_protocol = agent_core::ApiProtocol::OpenAiResponses;
    let worker_id = state
        .manager
        .lock()
        .unwrap()
        .spawn_worker_in_session_with_model_client(
            core,
            config,
            CoreSessionWorkerWorkspace::new(&root, root.join("audit.json"), "test-web", "local"),
            session_id.clone(),
            context_id.clone(),
            Some("Supplement image test".to_string()),
            None,
            SupplementImageCaptureModel {
                prompts: prompts.clone(),
                bodies: bodies.clone(),
                released: released.clone(),
                finish: finish.clone(),
            },
        )
        .unwrap();
    let mut session = test_web_session(&session_id, ordinal, "Supplement image test".to_string());
    session.current_dir = root.display().to_string();
    session.runtime.settings.work_instruction_mode = WorkInstructionLoadMode::Off;
    session.runtime.settings.bash_approval_mode = BashApprovalMode::Approve;
    session.contexts[0] = WebContext {
        context_id: context_id.clone(),
        current_dir: root.display().to_string(),
        worker_ids: vec![worker_id.clone()],
    };
    session.workers[0].worker_id = worker_id.clone();
    session.workers[0].context_id = context_id;
    session.active_context_id = session.contexts[0].context_id.clone();
    session.primary_worker_id = worker_id;
    state
        .sessions
        .lock()
        .unwrap()
        .insert(session_id.clone(), session);

    submit_turn(
        &state,
        &session_id,
        "inspect the measurement chart".to_string(),
    )
    .unwrap();
    // Round one is blocked inside the model while the screenshot arrives as a
    // pending upload and is sent as a mid-turn supplement.
    let started = std::time::Instant::now();
    while !session_has_active_turn(&state, &session_id).unwrap() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "turn not active"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let image_path = root.join("chart.png");
    std::fs::write(
        &image_path,
        [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3],
    )
    .unwrap();
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&session_id)
        .unwrap()
        .attachments
        .push(WebAttachment {
            id: "upload_chart".to_string(),
            name: "chart.png".to_string(),
            path: image_path.display().to_string(),
            bytes: 12,
        });
    // Same entry the browser uses (Send while a turn is running).
    let updated = append_supplement_or_submit_turn(
        &state,
        &session_id,
        "compare the D column in this screenshot".to_string(),
        Some(&["upload_chart".to_string()]),
        Some("cmd_supplement_chart"),
        &[],
        None,
    )
    .unwrap();
    assert_eq!(
        updated.user_entries.len(),
        2,
        "must stay in the active turn"
    );
    assert_eq!(updated.user_entries[1].attachments[0].name, "chart.png");
    assert!(state.sessions.lock().unwrap()[&session_id]
        .attachments
        .is_empty());
    released.store(true, Ordering::SeqCst);

    let started = std::time::Instant::now();
    let mut seen_supplement = false;
    while !seen_supplement && started.elapsed() < Duration::from_secs(15) {
        for (event_session_id, event_context_id, event_worker_id, event) in
            drain_worker_events(&state)
        {
            handle_scoped_worker_event(
                &state,
                &event_session_id,
                &event_context_id,
                &event_worker_id,
                event,
            );
        }
        seen_supplement = prompts
            .lock()
            .unwrap()
            .iter()
            .any(|prompt| prompt.contains("compare the D column in this screenshot"));
        if !seen_supplement {
            thread::sleep(Duration::from_millis(5));
        }
    }
    finish.store(true, Ordering::SeqCst);
    assert!(seen_supplement, "the supplement must reach the model");
    let started = std::time::Instant::now();
    loop {
        for (event_session_id, event_context_id, event_worker_id, event) in
            drain_worker_events(&state)
        {
            handle_scoped_worker_event(
                &state,
                &event_session_id,
                &event_context_id,
                &event_worker_id,
                event,
            );
        }
        let done = state.sessions.lock().unwrap()[&session_id]
            .messages
            .iter()
            .any(|message| message.text == "SUPPLEMENT_IMAGE_DONE");
        if done || started.elapsed() > Duration::from_secs(15) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let captured = prompts.lock().unwrap().clone();
    assert!(
        state.sessions.lock().unwrap()[&session_id]
            .messages
            .iter()
            .any(|message| message.text == "SUPPLEMENT_IMAGE_DONE"),
        "turn must finish"
    );
    let with_supplement = captured
        .iter()
        .find(|prompt| prompt.contains("compare the D column in this screenshot"))
        .expect("the supplement must reach the model");
    assert!(
        with_supplement.contains("The user attached image file(s) to this message: chart.png"),
        "the image note rides with the supplement: {with_supplement}"
    );
    assert!(with_supplement.contains("chart.png ("), "{with_supplement}");
    // The wire body the provider receives: the supplement's user item carries
    // one image part with the real bytes, next to its own text.
    use base64::Engine as _;
    let bodies = bodies.lock().unwrap().clone();
    let with_image = bodies
        .iter()
        .rev()
        .find_map(|body| {
            let input = body.get("input")?.as_array()?;
            input.iter().find_map(|item| {
                let parts = item.get("content")?.as_array()?;
                let text = parts
                    .iter()
                    .filter(|part| part["type"] == "input_text")
                    .map(|part| part["text"].as_str().unwrap_or(""))
                    .collect::<String>();
                let images = parts
                    .iter()
                    .filter(|part| part["type"] == "input_image")
                    .count();
                if text.contains("compare the D column") && images == 1 {
                    parts
                        .iter()
                        .find(|part| part["type"] == "input_image")
                        .and_then(|part| part["image_url"].as_str())
                        .map(str::to_string)
                } else {
                    None
                }
            })
        })
        .expect("the supplement's user item must carry exactly one image part");
    let expected_png = base64::engine::general_purpose::STANDARD
        .encode([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3]);
    assert_eq!(
        with_image,
        format!("data:image/png;base64,{expected_png}"),
        "the image part must carry the attachment's bytes"
    );
    let _ = std::fs::remove_dir_all(root);
}
