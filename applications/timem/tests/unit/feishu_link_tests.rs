//! The managed connection end to end against a fake `lark-cli`: an event is
//! admitted through the binding, its scoped replies are forwarded to
//! `+messages-reply` with stable idempotency keys, commands answer locally,
//! attachments follow the text, and an exit retires the row by itself.
use super::*;
use crate::runtime_log::RuntimeLog;
use crate::server::external_access::test_api::{self, FakeCli};
use crate::server::{
    agent_api::test_api as api,
    external_access::{Binding, Key},
    tests,
};
use agent_core::session_store::{ExternalAccessSettings, FeishuBinding};
use serde_json::json;

/// A session with one saved binding and a real primary worker, plus a live
/// connection for that binding started through the real start path.
async fn connected(name: &'static str) -> (FakeCli, AppState, String, u64) {
    let (cli, state, id, epoch, _) = connected_with(name, |_| {}).await;
    (cli, state, id, epoch)
}

/// `connected`, with a hook on the state before the link starts: the link's
/// task keeps its own clone of the state, so a field that is not shared
/// (the runtime log) must be set here, not after.
async fn connected_with(
    name: &'static str,
    before_link: impl FnOnce(&mut AppState),
) -> (FakeCli, AppState, String, u64, std::path::PathBuf) {
    let cli = FakeCli::install();
    let mut state = tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log = RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    before_link(&mut state);
    let id = tests::register_real_worker(&state, name);
    let epoch = *state.mem_epoch.read().unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&id).unwrap().external_access =
            ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                profile: "team-a".into(),
                app_id: Some("cli_a".into()),
            }])
            .unwrap();
    }
    let link = test_api::live_link(&state, &id, "team-a", "cli_a", epoch).await;
    test_api::insert_binding(
        &state,
        Key::new(&id, "team-a"),
        Binding {
            app_id: "cli_a".into(),
            epoch,
            link: Some(link),
        },
    );
    (cli, state, id, epoch, log_path)
}

fn question(id: &str, text: &str) -> serde_json::Value {
    json!({
        "type": "im.message.receive_v1",
        "message_type": "text",
        "message_id": id,
        "sender_id": "ou_usera",
        "sender_type": "user",
        "chat_type": "p2p",
        "chat_id": "oc_chat",
        "content": text,
    })
}

async fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not met in time");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn first_admission(state: &AppState, id: &str) -> (String, String, Vec<String>) {
    let mut found = None;
    until(|| {
        found = api::admitted(state, id).into_iter().next();
        found.is_some()
    })
    .await;
    found.unwrap()
}

/// The sender name in the request source is the one the Host verified at
/// connect time (`whoami` → `Alice` for `ou_usera`), never the event's own
/// `sender_name`: that field is sender-controlled and a message must not be
/// able to name its sender.
#[tokio::test]
async fn the_sender_name_comes_from_the_verified_identity_not_from_the_event() {
    let (cli, state, id, _epoch) = connected("LINK_SENDER_NAME").await;
    let mut forged = question("om_forged", "who am I");
    forged["sender_name"] = json!("Mallory");
    cli.push_event(&forged);
    let (_key, text, _files) = first_admission(&state, &id).await;
    let source: serde_json::Value = serde_json::from_str(
        text.strip_prefix("飞书请求来源: ")
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        source["sender"],
        json!({"open_id": "ou_usera", "name": "Alice", "type": "user"}),
        "{source}"
    );
    assert!(!text.contains("Mallory"), "{text}");
}

#[tokio::test]
async fn a_text_event_is_admitted_and_its_replies_reach_the_message_once_per_seq() {
    let (cli, state, id, _epoch) = connected("LINK_TEXT").await;
    cli.push_event(&question("om_q1", "what is the weather"));
    let (key, text, files) = first_admission(&state, &id).await;
    assert!(text.starts_with("飞书请求来源: "), "{text}");
    assert!(text.ends_with("what is the weather"));
    let source: serde_json::Value = serde_json::from_str(
        text.strip_prefix("飞书请求来源: ")
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        source["sender"],
        json!({"open_id": "ou_usera", "name": "Alice", "type": "user"}),
        "{source}"
    );
    assert_eq!(source["message"]["id"], "om_q1");
    assert!(files.is_empty());
    // Two replies of the model, a progress and the final: each forwarded once,
    // as markdown, under a stable per-seq idempotency key.
    let (context, worker) = api::request_scope(&state, &key);
    agent_api::record_topic(
        &state,
        &id,
        &context,
        &worker,
        api::reply_event(&state, &id, &key, "checking", false),
    );
    agent_api::record_topic(
        &state,
        &id,
        &context,
        &worker,
        api::reply_event(&state, &id, &key, "sunny", true),
    );
    until(|| cli.replies().len() >= 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let replies = cli.replies();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert!(replies
        .iter()
        .all(|(args, _)| args.contains("--message-id om_q1") && args.contains("--markdown")));
    assert!(replies[0].0.contains("--idempotency-key om_q1:seq1"));
    assert_eq!(replies[0].1, "checking");
    assert!(replies[1].0.contains("--idempotency-key om_q1:seq2"));
    assert_eq!(replies[1].1, "sunny");
    assert_eq!(cli.calls("im +messages-mget"), 0, "no lookup for text");
}

#[tokio::test]
async fn commands_answer_locally_and_foreign_senders_are_ignored() {
    let (cli, state, id, _epoch) = connected("LINK_STATUS").await;
    cli.push_event(&question("om_s1", "/status"));
    until(|| cli.replies().iter().any(|(_, text)| text.contains("空闲"))).await;
    cli.push_event(&question("om_o1", "/outputs"));
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("不提供 /outputs"))
    })
    .await;
    let answered = cli.replies().len();
    // A sender the user did not approve, and a group chat, never reach the Host.
    let mut foreign = question("om_f1", "hello");
    foreign["sender_id"] = json!("ou_other");
    cli.push_event(&foreign);
    let mut group = question("om_g1", "hello");
    group["chat_type"] = json!("group");
    cli.push_event(&group);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        api::admitted(&state, &id).is_empty(),
        "nothing was admitted"
    );
    assert_eq!(cli.replies().len(), answered);
    // A redelivered message id is dropped by the dedup table.
    cli.push_event(&question("om_s1", "/status"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        cli.replies().len(),
        answered,
        "a redelivery answers nothing twice"
    );
}

/// A valid 1×1 PNG: the same fixture the HTTP attachment tests stage.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc`\xf8\xcf\x00\x00\x02\x02\x01\x00{\t\x81x\x00\x00\x00\x00IEND\xaeB`\x82";

fn download_dirs() -> usize {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("timem-feishu-"))
        .count()
}

#[tokio::test]
async fn a_png_image_follows_the_text_through_two_cli_hops() {
    let (cli, state, id, _epoch) = connected("LINK_PNG").await;
    std::fs::write(
        cli.root.join("mget.json"),
        r#"{"ok":true,"data":{"items":[{"message_id":"om_p1","msg_type":"image","image_key":"img_key1"}]}}"#,
    )
    .unwrap();
    std::fs::write(cli.root.join("payload.bin"), PNG).unwrap();
    let mut event = question("om_p1", "");
    event["message_type"] = json!("image");
    event["content"] = json!("[Image]");
    cli.push_event(&event);
    let (_command, text, files) = first_admission(&state, &id).await;
    assert!(
        text.starts_with("飞书请求来源: ") && !text.contains("[Image]"),
        "{text}"
    );
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".png"), "{}", files[0]);
    assert_eq!(std::fs::read(&files[0]).unwrap(), PNG);
    let log = std::fs::read_to_string(cli.root.join("log")).unwrap();
    assert!(
        log.contains("im +messages-mget --as bot --message-ids om_p1"),
        "{log}"
    );
    assert!(
        log.contains("--file-key img_key1 --type image --output /"),
        "{log}"
    );
    assert_eq!(download_dirs(), 0, "the download directory is removed");
    assert!(
        cli.replies().is_empty(),
        "no notice for a supported attachment"
    );
}

#[tokio::test]
async fn an_oversize_download_is_refused_and_its_directory_is_removed() {
    let (cli, state, id, _epoch) = connected("LINK_OVERSIZE").await;
    std::fs::write(
        cli.root.join("mget.json"),
        r#"{"ok":true,"data":{"items":[{"message_id":"om_b1","msg_type":"file","file_key":"file_key1","file_name":"notes.txt"}]}}"#,
    )
    .unwrap();
    std::fs::write(cli.root.join("oversize"), "").unwrap();
    let mut event = question("om_b1", "see attached");
    event["message_type"] = json!("file");
    cli.push_event(&event);
    let (key, text, files) = first_admission(&state, &id).await;
    // The caption is admitted on its own; the cut-short file is not.
    assert!(text.starts_with("飞书请求来源: "), "{text}");
    assert!(text.ends_with("see attached"), "{text}");
    assert!(files.is_empty());
    assert_eq!(api::staged_files(&state, &key), 0);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("暂不支持该附件类型"))
    })
    .await;
    // RLIMIT_FSIZE cut the write short: the CLI failed, nothing stays behind.
    assert_eq!(
        download_dirs(),
        0,
        "the download directory is removed on every path"
    );
}

#[tokio::test]
async fn an_unsupported_file_is_refused_before_any_download() {
    let (cli, _state, _id, _epoch) = connected("LINK_PDF").await;
    std::fs::write(
        cli.root.join("mget.json"),
        r#"{"ok":true,"data":{"items":[{"message_id":"om_d1","msg_type":"file","file_key":"file_key2","file_name":"paper.pdf"}]}}"#,
    )
    .unwrap();
    let mut event = question("om_d1", "");
    event["message_type"] = json!("file");
    cli.push_event(&event);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("暂不支持该附件类型"))
    })
    .await;
    assert_eq!(
        cli.calls("+messages-resources-download"),
        0,
        "nothing was downloaded"
    );
}

/// The follow set holds the manual gateway's whole bound: 4 followed at once
/// plus 32 waiting, 36 in all, as one set. Thirty-three requests arriving in
/// one Turn are all admitted; the 37th is refused with the busy notice and
/// takes no slot.
#[tokio::test]
async fn the_follow_set_holds_thirty_six_requests_and_refuses_the_thirty_seventh() {
    let (cli, state, id, _epoch) = connected("LINK_WAIT_CAPACITY").await;
    for index in 0..36 {
        cli.push_event(&question(
            &format!("om_w{index:02}"),
            "question that waits for its reply",
        ));
    }
    until(|| api::admitted(&state, &id).len() == 36).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !cli.replies()
            .iter()
            .any(|(_, text)| text.contains("正在处理太多请求")),
        "nothing is refused while the set has room: {:?}",
        cli.replies()
    );
    cli.push_event(&question("om_w36", "one too many"));
    until(|| {
        cli.replies().iter().any(|(args, text)| {
            args.contains("--message-id om_w36") && text.contains("正在处理太多请求")
        })
    })
    .await;
    assert_eq!(
        api::admitted(&state, &id).len(),
        36,
        "the 37th takes no slot"
    );
}

/// An image the link cannot take, with no words of its own, is answered by
/// the notice alone: a source line with no ask never reaches the model, and
/// nothing is downloaded. The content is either lark-cli's `[Image]`
/// placeholder or the raw resource descriptor, and neither is a caption.
#[tokio::test]
async fn an_untaken_image_without_words_is_answered_by_the_notice_alone() {
    for content in ["[Image]", r#"{"image_key":"img_v3_general"}"#] {
        let (cli, state, id, _epoch) = connected("LINK_IMAGE_UNTAKEN").await;
        let mut event = question("om_img_bare", "");
        event["message_type"] = json!("image");
        event["content"] = json!(content);
        cli.push_event(&event);
        until(|| {
            cli.replies()
                .iter()
                .any(|(_, text)| text.contains("暂不支持该附件类型"))
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            api::admitted(&state, &id).is_empty(),
            "{content}: a wordless untaken image is not submitted"
        );
        assert_eq!(
            cli.replies().len(),
            1,
            "{content}: the notice is the whole answer"
        );
        assert_eq!(cli.calls("+messages-resources-download"), 0, "{content}");
    }
}

/// A caption that survives an untaken attachment is still the user's request:
/// the notice goes on the message and the words are admitted on their own,
/// with no attachment.
#[tokio::test]
async fn an_untaken_image_keeps_its_caption_as_the_request() {
    let (cli, state, id, _epoch) = connected("LINK_IMAGE_CAPTION").await;
    let mut event = question("om_img_caption", "");
    event["message_type"] = json!("image");
    event["content"] = json!("看看这张图里的表格");
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("看看这张图里的表格"), "{text}");
    assert!(files.is_empty(), "{files:?}");
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("暂不支持该附件类型"))
    })
    .await;
}

#[tokio::test]
async fn a_revoked_binding_stops_its_task_and_kills_the_consumer() {
    let (_cli, state, id, epoch) = connected("LINK_REVOKE").await;
    let pid = test_api::binding_pid(&state, &Key::new(&id, "team-a")).unwrap();
    assert!(alive(pid), "the consumer runs while its binding is live");
    // The settings PUT that removes the binding takes the row away.
    assert!(test_api::take_binding(&state, &Key::new(&id, "team-a")));
    // The signal is delivered by the kernel; give it a bounded moment.
    until(|| !alive(pid)).await;
    assert!(
        !alive(pid),
        "dropping the row killed the consumer's process group"
    );
    assert!(test_api::bindings_empty(&state));
    assert_eq!(
        state.external_access.binding_failure(&id, "team-a", epoch),
        None,
        "a deliberate stop is not a failure"
    );
}

/// Whether the process is still running: a zombie (already killed, not yet
/// reaped by the runtime) counts as gone.
fn alive(pid: u32) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    status
        .lines()
        .find(|l| l.starts_with("State:"))
        .is_some_and(|l| !l.contains('Z'))
}

#[tokio::test]
async fn an_exited_consumer_retires_its_row_and_nothing_restarts() {
    let (cli, state, id, epoch) = connected("LINK_EXIT").await;
    let before = consume_children(&cli);
    // End the consumer from outside; the task retires the row by itself.
    test_api::kill_binding(&state, &Key::new(&id, "team-a"));
    assert!(test_api::wait_retired(&state, &id, "team-a", epoch).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        consume_children(&cli),
        before,
        "nothing restarted on its own"
    );
    assert!(!state.sessions.lock().unwrap()[&id].accepts_external_input);
    let body = test_api::claim(&state).await;
    assert!(body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["session_id"] == id && item["profile"] == "team-a"));
}

fn consume_children(cli: &FakeCli) -> usize {
    cli.calls("event consume im.message.receive_v1 --as bot")
}

// ---- reviewer round: bounded reading, task ownership, recorded failures ----

/// The consumer's stdout "line" past the bound, with no newline: the task
/// ends at the bound (never allocating past it), the child is killed and
/// the row is retired with the exit reason.
#[tokio::test]
async fn an_overlong_line_without_a_newline_ends_the_connection_at_the_bound() {
    let (cli, state, id, epoch) = {
        let cli = FakeCli::install();
        std::fs::write(cli.root.join("overlong_no_newline"), "").unwrap();
        let mut state = tests::routing_test_state();
        state.runtime_log =
            RuntimeLog::with_path_and_limit(cli.root.join("runtime.log"), 64 * 1024);
        let id = tests::register_real_worker(&state, "LINK_OVERLONG");
        let epoch = *state.mem_epoch.read().unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(&id).unwrap().external_access =
                ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                    profile: "team-a".into(),
                    app_id: Some("cli_a".into()),
                }])
                .unwrap();
        }
        let link = test_api::live_link(&state, &id, "team-a", "cli_a", epoch).await;
        let pid = link.pid_for_test();
        assert!(
            alive(pid),
            "the consumer started and printed its ready line"
        );
        test_api::insert_binding(
            &state,
            Key::new(&id, "team-a"),
            Binding {
                app_id: "cli_a".into(),
                epoch,
                link: Some(link),
            },
        );
        (cli, state, id, epoch)
    };
    assert!(
        test_api::wait_retired(&state, &id, "team-a", epoch).await,
        "the task ended on the overlong line and retired its row"
    );
    assert_eq!(
        state.external_access.binding_failure(&id, "team-a", epoch),
        Some("feishu_gateway_exited"),
        "the exit is recorded like any consumer exit"
    );
    // The consumer was killed with the link: nothing keeps reading the
    // endless stream.
    let pid = std::fs::read_to_string(cli.root.join("consume_pid.team-a"))
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    until(|| !alive(pid)).await;
}

/// Diagnostics keep coming on stderr for the whole life of the connection:
/// the Host drains them without keeping them, and the event stream is
/// served meanwhile.
#[tokio::test]
async fn a_flood_of_stderr_diagnostics_is_drained_and_events_still_flow() {
    let (cli, state, id, _epoch) = {
        let cli = FakeCli::install();
        std::fs::write(cli.root.join("stderr_flood"), "").unwrap();
        let state = tests::routing_test_state();
        let id = tests::register_real_worker(&state, "LINK_STDERR");
        let epoch = *state.mem_epoch.read().unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(&id).unwrap().external_access =
                ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                    profile: "team-a".into(),
                    app_id: Some("cli_a".into()),
                }])
                .unwrap();
        }
        let link = test_api::live_link(&state, &id, "team-a", "cli_a", epoch).await;
        test_api::insert_binding(
            &state,
            Key::new(&id, "team-a"),
            Binding {
                app_id: "cli_a".into(),
                epoch,
                link: Some(link),
            },
        );
        (cli, state, id, epoch)
    };
    // Long enough for the flood to fill any pipe the Host did not drain.
    tokio::time::sleep(Duration::from_millis(600)).await;
    cli.push_event(&question("om_e1", "still there?"));
    let (_key, text, _files) = first_admission(&state, &id).await;
    assert!(text.ends_with("still there?"), "{text}");
    assert!(
        state.external_access.running_binding(&id, "team-a", _epoch),
        "the connection survived the flood"
    );
}

/// Replies queued behind a slow one are not sent after the binding is
/// revoked: the reply worker is a future of the link's own task, so the
/// revoke that aborts the task drops it, and no reply CLI is started for a
/// dead connection — not even the one that was waiting behind the held
/// reply once that reply is let go.
#[tokio::test]
async fn a_backlog_of_replies_is_dropped_when_the_binding_is_revoked() {
    let (cli, state, id, _epoch) = connected("LINK_BACKLOG").await;
    cli.push_event(&question("om_r1", "first"));
    let (command, _text, _files) = first_admission(&state, &id).await;
    // The first reply CLI hangs until the test lets it go; the next five
    // queue behind it in the Host.
    std::fs::write(cli.root.join("reply_hold"), "").unwrap();
    let (context, worker) = api::request_scope(&state, &command);
    for seq in 1..=6 {
        agent_api::record_topic(
            &state,
            &id,
            &context,
            &worker,
            api::reply_event(&state, &id, &command, &format!("r{seq}"), seq == 6),
        );
    }
    let reply_calls = || {
        std::fs::read_to_string(cli.root.join("log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("im +messages-reply --as bot"))
            .count()
    };
    until(|| reply_calls() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        reply_calls(),
        1,
        "the later replies wait behind the held one"
    );
    // Revoke while the first reply is held: the task is aborted.
    assert!(test_api::take_binding(&state, &Key::new(&id, "team-a")));
    assert!(test_api::bindings_empty(&state));
    // Let the held reply go: its CLI answers, but the worker that would
    // have taken the next job no longer exists.
    std::fs::write(cli.root.join("reply_release"), "").unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(
        reply_calls(),
        1,
        "exactly one reply CLI was ever started for this connection"
    );
    assert!(
        !cli.replies().is_empty(),
        "the held reply itself finished and is in the log"
    );
}

/// A line that arrives in two pieces with a follow tick between them is
/// one event: the partial line survives the cancelled read.
#[tokio::test]
async fn a_line_split_across_a_follow_tick_is_admitted_exactly_once() {
    let (cli, state, id, _epoch) = {
        let cli = FakeCli::install();
        std::fs::write(cli.root.join("events_raw"), "").unwrap();
        let mut state = tests::routing_test_state();
        state.runtime_log =
            RuntimeLog::with_path_and_limit(cli.root.join("runtime.log"), 64 * 1024);
        let id = tests::register_real_worker(&state, "LINK_SPLIT");
        let epoch = *state.mem_epoch.read().unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(&id).unwrap().external_access =
                ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                    profile: "team-a".into(),
                    app_id: Some("cli_a".into()),
                }])
                .unwrap();
        }
        let link = test_api::live_link(&state, &id, "team-a", "cli_a", epoch).await;
        test_api::insert_binding(
            &state,
            Key::new(&id, "team-a"),
            Binding {
                app_id: "cli_a".into(),
                epoch,
                link: Some(link),
            },
        );
        (cli, state, id, epoch)
    };
    let mut event = question("om_s1", "split line").to_string();
    event.push('\n');
    let (head, tail) = event.split_at(event.len() / 2 + 7);
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(cli.root.join("events.ndjson"))
            .unwrap();
        file.write_all(head.as_bytes()).unwrap();
    }
    // Longer than a follow slice, so the tick fires between the halves.
    tokio::time::sleep(Duration::from_millis(450)).await;
    cli.push_raw(tail);
    let (key, text, _files) = first_admission(&state, &id).await;
    assert!(text.ends_with("split line"), "{text}");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        api::admitted(&state, &id).len(),
        1,
        "the split line was one event, admitted once"
    );
    assert!(api::admitted(&state, &id).iter().any(|(k, _, _)| *k == key));
}

/// A reply CLI that fails is recorded with its reason class and message
/// id, never its text; the following replies are still sent.
#[tokio::test]
async fn a_failed_reply_is_recorded_without_its_text_and_the_rest_still_go() {
    let (cli, state, id, _epoch, log_path) = connected_with("LINK_REPLYFAIL", |_| {}).await;
    std::fs::write(cli.root.join("reply_fail"), "2").unwrap();
    cli.push_event(&question("om_f1", "question"));
    let (command, _text, _files) = first_admission(&state, &id).await;
    let (context, worker) = api::request_scope(&state, &command);
    for seq in 1..=3 {
        agent_api::record_topic(
            &state,
            &id,
            &context,
            &worker,
            api::reply_event(&state, &id, &command, &format!("secret-{seq}"), seq == 3),
        );
    }
    // Every reply CLI was started (the failed one included: its marker is
    // written before it answers), and the failure is on the runtime log.
    let reply_calls = || {
        std::fs::read_to_string(cli.root.join("log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("im +messages-reply --as bot"))
            .count()
    };
    until(|| reply_calls() >= 3).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let replies = cli.replies();
    let texts: Vec<&str> = replies.iter().map(|(_, text)| text.as_str()).collect();
    assert!(texts.contains(&"secret-1"), "{texts:?}");
    assert!(texts.contains(&"secret-3"), "{texts:?}");
    let log = std::fs::read_to_string(&log_path).unwrap_or_default();
    let failure = log
        .lines()
        .find(|line| line.contains("feishu_reply_failed"))
        .expect("the failed reply is recorded");
    assert!(failure.contains("om_f1"), "{failure}");
    assert!(failure.contains("reason"), "{failure}");
    assert!(
        !log.contains("secret-"),
        "the reply text never reaches the log"
    );
}

// ---- receipt reactions (the manual gateway's contract, restored) ----

/// The weighted table as a pure function: every one of the 21 units maps
/// to a table emoji, the first four to `Get`, the next four to `Typing`,
/// one each for the other thirteen, and nothing else.
#[test]
fn the_reaction_table_covers_every_weight_unit_exactly() {
    let picks: Vec<&str> = (0..REACTION_TOTAL_WEIGHT).map(reaction_for_unit).collect();
    assert_eq!(picks.len(), 21);
    assert_eq!(&picks[..4], &["Get"; 4]);
    assert_eq!(&picks[4..8], &["Typing"; 4]);
    assert_eq!(&picks[8..], &REACTION_EMOJIS[2..]);
    assert_eq!(
        reaction_for_unit(REACTION_TOTAL_WEIGHT + 7),
        "Get",
        "an out-of-range unit falls back"
    );
}

/// Every message that reaches the handler gets exactly one reaction on
/// its original message, commands get none, and a redelivered id is
/// reacted to once. Sent one at a time (each waits for its reaction), so
/// the two slots are never contended here; the busy case is the next test.
#[tokio::test]
async fn a_receipt_reaction_lands_on_every_request_but_commands_and_only_once() {
    let (cli, state, id, _epoch) = connected("LINK_REACTION").await;
    let mut reacted = Vec::new();
    for index in 0..4 {
        let message_id = format!("om_x{index}");
        cli.push_event(&question(&message_id, "question"));
        until(|| cli.reactions().len() > reacted.len()).await;
        reacted.push(cli.reactions().last().unwrap().clone());
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    // A redelivery of an id already handled: no second reaction, no request.
    cli.push_event(&question("om_x1", "question"));
    // Commands are answered locally and get no reaction.
    cli.push_event(&question("om_s9", "/status"));
    cli.push_event(&question("om_o9", "/outputs"));
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, t)| t.contains("不提供 /outputs"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reactions = cli.reactions();
    assert_eq!(
        reactions, reacted,
        "one per message, in order, none for commands, none twice: {reactions:?}"
    );
    assert!(
        reactions
            .iter()
            .all(|m| (0..4).any(|i| *m == format!("om_x{i}"))),
        "{reactions:?}"
    );
    assert!(
        !api::admitted(&state, &id).is_empty(),
        "at least the first was admitted"
    );
    // Every emoji is from the table (parsed from the --data payload).
    let emojis = reaction_emojis(&cli);
    assert_eq!(emojis.len(), 4, "{emojis:?}");
    assert!(
        emojis.iter().all(|e| REACTION_EMOJIS.contains(&e.as_str())),
        "table only: {emojis:?}"
    );
}

/// The emojis of the reactions the fake CLI recorded, parsed from each
/// call's `--data` JSON.
fn reaction_emojis(cli: &FakeCli) -> Vec<String> {
    std::fs::read_to_string(cli.root.join("reactions.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let data = line.split("--data ").nth(1)?;
            let value: Value = serde_json::from_str(data.trim()).ok()?;
            value["reaction_type"]["emoji_type"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// With both reaction slots held busy, a third request is still admitted
/// and answered but gets no reaction; nothing waits on the slots, and a
/// freed slot serves the next request.
#[tokio::test]
async fn with_both_reaction_slots_busy_a_third_request_is_admitted_without_a_reaction() {
    let (cli, state, id, _epoch) = connected("LINK_REACTION_BUSY").await;
    std::fs::write(cli.root.join("reaction_hold"), "").unwrap();
    cli.push_event(&question("om_h1", "one"));
    cli.push_event(&question("om_h2", "two"));
    until(|| cli.reactions().len() >= 2).await;
    cli.push_event(&question("om_h3", "three"));
    let _ = first_admission(&state, &id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let reactions = cli.reactions();
    assert_eq!(
        reactions.len(),
        2,
        "both slots busy: the third gets none, nothing queues: {reactions:?}"
    );
    assert!(!reactions.iter().any(|m| m == "om_h3"));
    // Let the two go: they finish, and a later request gets a slot again.
    std::fs::write(cli.root.join("reaction_release"), "").unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    cli.push_event(&question("om_h4", "four"));
    until(|| cli.reactions().len() >= 3).await;
    assert!(
        cli.reactions().iter().any(|m| m == "om_h4"),
        "a freed slot serves the next request"
    );
}

/// A reaction CLI that fails is recorded by reason and never touches the
/// request: the model's answer still reaches the message.
#[tokio::test]
async fn a_failed_reaction_is_recorded_and_the_request_still_answered() {
    let (cli, state, id, _epoch, log_path) = connected_with("LINK_REACTION_FAIL", |_| {}).await;
    std::fs::write(cli.root.join("reaction_fail"), "").unwrap();
    cli.push_event(&question("om_f7", "question"));
    let (command, _, _) = first_admission(&state, &id).await;
    until(|| {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .contains("feishu_reaction_failed")
    })
    .await;
    let (context, worker) = api::request_scope(&state, &command);
    agent_api::record_topic(
        &state,
        &id,
        &context,
        &worker,
        api::reply_event(&state, &id, &command, "still answered", true),
    );
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text == "still answered")
    })
    .await;
}

/// `id` in place of `message_id` is accepted; a text with missing or
/// whitespace content, and any media other than text/image/file, are not
/// admitted (the other media still get the notice on their message).
#[tokio::test]
async fn id_only_events_are_accepted_and_empty_text_or_other_media_are_not_admitted() {
    let (cli, state, id, _epoch) = connected("LINK_SHAPE").await;
    let mut by_id = question("om_i1", "by id");
    by_id["id"] = by_id["message_id"].clone();
    by_id.as_object_mut().unwrap().remove("message_id");
    cli.push_event(&by_id);
    let _ = first_admission(&state, &id).await;
    // Empty text: three shapes, none admitted, none reacted to.
    let before = api::admitted(&state, &id).len();
    for (index, content) in [json!("   "), json!({}), Value::Null]
        .into_iter()
        .enumerate()
    {
        let mut blank = question(&format!("om_b{index}"), "");
        blank["content"] = content;
        cli.push_event(&blank);
    }
    // Other media: answered with the notice, admitted as nothing.
    let mut audio = question("om_a1", "");
    audio["message_type"] = json!("audio");
    audio["content"] = json!("");
    cli.push_event(&audio);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("暂不支持该附件类型"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        api::admitted(&state, &id).len(),
        before,
        "no empty text and no other media admitted"
    );
    let reactions = cli.reactions();
    assert_eq!(
        reactions.len(),
        2,
        "by-id and audio get one each; blanks none: {reactions:?}"
    );
    assert!(reactions.iter().any(|m| m == "om_i1") && reactions.iter().any(|m| m == "om_a1"));
}
