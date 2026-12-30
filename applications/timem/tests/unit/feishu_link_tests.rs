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
                scope: Default::default(),
                group_name: None,
                group_names: std::collections::BTreeMap::new(),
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

/// The ready marker is not a registration. A consumer that delivered a
/// business event (here: a normal message and, right behind it, the
/// `/outputs` diagnostic) between its ready marker and its adoption waits
/// at the registration gate: the event is seen (the task's one peek found
/// bytes) but nothing is consumed — no admission, no reaction, no reply,
/// not even the local command — until the row that admits it exists. The
/// same event is then served exactly once, not dropped as "not a binding"
/// and not served twice.
#[tokio::test]
async fn an_event_delivered_before_the_adoption_waits_and_is_then_served_once() {
    let cli = FakeCli::install();
    let mut state = tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log = RuntimeLog::with_path_and_limit(log_path, 64 * 1024);
    let id = tests::register_real_worker(&state, "LINK_PRE_ADOPT_EVENT");
    let epoch = *state.mem_epoch.read().unwrap();
    {
        let mut sessions = state.sessions.lock().unwrap();
        sessions.get_mut(&id).unwrap().external_access =
            ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                profile: "team-a".into(),
                app_id: Some("cli_a".into()),
                scope: Default::default(),
                group_name: None,
                group_names: std::collections::BTreeMap::new(),
            }])
            .unwrap();
    }
    // The events are on the stream before the consumer even starts: it
    // prints its ready marker and has them waiting at once.
    cli.push_event(&question("om_e1", "which files are there"));
    cli.push_event(&question("om_o1", "/outputs"));
    // The baseline is read before the start: the task is spawned by it and
    // may reach its gate before `live_link` returns.
    let waiters = test_api::gate_waiters(&state);
    let link = test_api::live_link(&state, &id, "team-a", "cli_a", epoch).await;
    // The bounded signal: the task peeked at the open stream and waits.
    until(|| test_api::gate_waiters(&state) > waiters).await;
    // Nothing is consumed while the link is not adopted. The wait is a
    // stability check, not the proof: the proof is that the same events are
    // served after the adoption (so they were neither consumed nor lost).
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        api::admitted(&state, &id).is_empty(),
        "no request before the adoption"
    );
    assert!(
        cli.reactions().is_empty(),
        "no reaction before the adoption"
    );
    assert!(cli.replies().is_empty(), "no reply before the adoption");
    // The real production adoption, the way `activate` runs it after its
    // start: is_running, claim, insert, release, project.
    test_api::adopt(&state, &id, "team-a", "cli_a", "cli_a", epoch, link)
        .expect("the adoption lands");
    let (_key, text, _files) = first_admission(&state, &id).await;
    assert!(text.ends_with("which files are there"), "{text}");
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, t)| t.contains("不提供 /outputs"))
            && !cli.reactions().is_empty()
    })
    .await;
    // Exactly one admission of that message, and one reaction for it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let admitted: Vec<String> = api::admitted(&state, &id)
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    assert_eq!(
        admitted.len(),
        1,
        "the event waiting before the adoption was served once: {admitted:?}"
    );
    assert_eq!(cli.reactions().len(), 1, "{:?}", cli.reactions());
    assert_eq!(
        cli.replies()
            .iter()
            .filter(|(_, t)| t.contains("不提供 /outputs"))
            .count(),
        1,
        "the diagnostic command was answered once"
    );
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

/// How many of the fake CLI's calls carry `part` anywhere in their
/// arguments (the shared `calls` matches a suffix, which a download call
/// never has: it ends in its `--output` path).
fn calls_with(cli: &FakeCli, part: &str) -> usize {
    std::fs::read_to_string(cli.root.join("log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(part))
        .count()
}

/// Check only the directories assigned to this fixture's downloads. The
/// shared temp directory can contain artifacts from other tests or Hosts.
fn assert_download_dirs_removed(cli: &FakeCli, expected: usize) {
    let log = std::fs::read_to_string(cli.root.join("downloads.log")).unwrap();
    assert_eq!(log.lines().count(), expected, "download paths: {log:?}");
    for path in log.lines().map(std::path::Path::new) {
        assert!(
            path.is_absolute(),
            "expected an absolute output path: {path:?}"
        );
        let dir = path.parent().expect("download output has no parent");
        assert!(
            !dir.try_exists().unwrap(),
            "download directory not removed: {dir:?}"
        );
    }
}

/// The `mget` reply in the real CLI's shape: `data.messages[]`, each with
/// the message's `message_id`, `msg_type` and the rendered `content`; a
/// thread's replies ride along under the first message and must never be
/// taken for the message asked about.
fn mget_reply(messages: &[(&str, &str, &str)]) -> serde_json::Value {
    json!({
        "ok": true,
        "data": {
            "messages": messages
                .iter()
                .map(|(id, kind, content)| json!({
                    "message_id": id,
                    "msg_type": kind,
                    "content": content,
                }))
                .collect::<Vec<_>>(),
            "total": messages.len(),
        }
    })
}

#[tokio::test]
async fn a_png_image_follows_the_text_through_two_cli_hops() {
    let (cli, state, id, _epoch) = connected("LINK_PNG").await;
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[
            ("om_other", "image", "![Image](img_not_asked_for)"),
            ("om_p1", "image", "![Image](img_key1)"),
        ])
        .to_string(),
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
        "the message's own key, not the first message's: {log}"
    );
    assert_eq!(
        calls_with(&cli, "+messages-resources-download"),
        1,
        "one download for one image"
    );
    assert_download_dirs_removed(&cli, 1);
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
        mget_reply(&[(
            "om_b1",
            "file",
            "<file key=\"file_key1\" name=\"notes.txt\"/>",
        )])
        .to_string(),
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
            .any(|(_, text)| text.contains("以下附件未能读取") && text.contains("notes.txt"))
    })
    .await;
    let (_, notice) = cli.replies().into_iter().next().unwrap();
    assert!(
        notice.contains("下载失败"),
        "a failed CLI call is a failed download, in the user's words: {notice}"
    );
    // RLIMIT_FSIZE cut the write short: the CLI failed, nothing stays behind.
    assert_download_dirs_removed(&cli, 1);
}

/// A file the Web UI would accept locally (a PDF, not a PNG or TXT) reaches
/// the Agent as its bytes under its own name: a managed binding's user
/// approved the connection as a whole, and the General API's narrow rule
/// is not what gates it. The event's own content names the key, so no
/// `mget` is needed.
#[tokio::test]
async fn a_pdf_file_follows_the_text_and_reaches_the_agent_as_its_bytes() {
    let (cli, state, id, _epoch) = connected("LINK_PDF").await;
    let pdf = b"%PDF-1.4\n1 0 obj<<>>endobj\n%%EOF\n";
    std::fs::write(cli.root.join("payload.bin"), pdf).unwrap();
    // A file message carries no words: its content is the descriptor alone.
    let mut event = question("om_d1", "");
    event["message_type"] = json!("file");
    event["content"] = json!(r#"{"file_key":"file_key2","file_name":"paper.pdf"}"#);
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(
        text.starts_with("飞书请求来源: ")
            && !text.contains("file_key2")
            && !text.contains("paper.pdf"),
        "the descriptor is not the words: {text}"
    );
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with("paper.pdf"), "{}", files[0]);
    assert_eq!(std::fs::read(&files[0]).unwrap(), pdf);
    assert_eq!(
        calls_with(&cli, "+messages-mget"),
        0,
        "the event named the key"
    );
    assert_download_dirs_removed(&cli, 1);
    assert!(cli.replies().is_empty(), "no notice for a taken file");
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

/// An image whose key nothing names: the event carries only the placeholder
/// and the `mget` reply has no image either. Nothing is taken, nothing is
/// downloaded, and the notice alone answers the wordless message.
#[tokio::test]
async fn a_wordless_image_nothing_names_is_answered_by_the_notice_alone() {
    let (cli, state, id, _epoch) = connected("LINK_IMAGE_UNTAKEN").await;
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[("om_img_bare", "image", "[Image]")]).to_string(),
    )
    .unwrap();
    let mut event = question("om_img_bare", "");
    event["message_type"] = json!("image");
    event["content"] = json!("[Image]");
    cli.push_event(&event);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("附件读取失败"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        api::admitted(&state, &id).is_empty(),
        "a wordless image nothing names is not submitted"
    );
    assert_eq!(
        cli.replies().len(),
        1,
        "the notice is the whole answer: {:?}",
        cli.replies()
    );
    assert_eq!(calls_with(&cli, "+messages-resources-download"), 0);
}

/// An image the event names by its raw key, with no words: the image alone
/// is the request. It is downloaded and reaches the Agent as an image part
/// (its name carries the image extension the bytes confirm), and no notice
/// is sent.
#[tokio::test]
async fn a_wordless_image_named_by_the_event_is_admitted_on_its_own() {
    let (cli, state, id, _epoch) = connected("LINK_IMAGE_BARE").await;
    std::fs::write(cli.root.join("payload.bin"), PNG).unwrap();
    let mut event = question("om_img_raw", "");
    event["message_type"] = json!("image");
    // The event content is the raw Feishu JSON *string*.
    event["content"] = json!(r#"{"image_key":"img_v3_general"}"#);
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(
        text.starts_with("飞书请求来源: ") && !text.contains("img_v3_general"),
        "{text}"
    );
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".png"), "{}", files[0]);
    assert_eq!(std::fs::read(&files[0]).unwrap(), PNG);
    assert_eq!(
        calls_with(&cli, "+messages-mget"),
        0,
        "the event named the key"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(cli.replies().is_empty(), "{:?}", cli.replies());
}

/// A caption that survives a failed attachment is still the user's request:
/// the notice goes on the message and the words are admitted on their own,
/// with no attachment.
#[tokio::test]
async fn a_failed_download_keeps_its_caption_as_the_request() {
    let (cli, state, id, _epoch) = connected("LINK_IMAGE_CAPTION").await;
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[("om_img_caption", "image", "![Image](img_cap1)")]).to_string(),
    )
    .unwrap();
    std::fs::write(cli.root.join("download_fail"), "").unwrap();
    let mut event = question("om_img_caption", "看看这张图里的表格");
    event["message_type"] = json!("image");
    cli.push_event(&event);
    let (key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("看看这张图里的表格"), "{text}");
    assert!(files.is_empty(), "{files:?}");
    assert_eq!(api::staged_files(&state, &key), 0);
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("以下附件未能读取") && text.contains("下载失败") && text.contains("图片")
        })
    })
    .await;
    assert_download_dirs_removed(&cli, 1);
}

/// A placeholder with no caption and a download that fails: nothing is
/// taken and nothing is admitted; the notice alone answers.
#[tokio::test]
async fn a_wordless_placeholder_with_a_failed_download_admits_nothing() {
    let (cli, state, id, _epoch) = connected("LINK_IMAGE_UNTAKEN_FAIL").await;
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[("om_img_fail", "image", "![Image](img_cap1)")]).to_string(),
    )
    .unwrap();
    std::fs::write(cli.root.join("download_fail"), "").unwrap();
    let mut event = question("om_img_fail", "");
    event["message_type"] = json!("image");
    event["content"] = json!("[Image]");
    cli.push_event(&event);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("下载失败"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(api::admitted(&state, &id).is_empty(), "nothing admitted");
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
                    scope: Default::default(),
                    group_name: None,
                    group_names: std::collections::BTreeMap::new(),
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
                    scope: Default::default(),
                    group_name: None,
                    group_names: std::collections::BTreeMap::new(),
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
                    scope: Default::default(),
                    group_name: None,
                    group_names: std::collections::BTreeMap::new(),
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
/// whitespace content, and a sticker, are not admitted (the sticker still
/// gets the notice on its message).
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
    // Other media: a sticker is answered with the notice and admitted as
    // nothing (it has no downloadable resource).
    let mut sticker = question("om_a1", "");
    sticker["message_type"] = json!("sticker");
    sticker["content"] = json!("");
    cli.push_event(&sticker);
    until(|| cli.replies().iter().any(|(_, text)| text.contains("表情"))).await;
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

// ---------------------------------------------------------------------------
// Attachments: what the event and the `mget` rendering name, how the bytes
// are classified, and what the link does with each kind of resource.
// ---------------------------------------------------------------------------

/// A 1×1 GIF87a.
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
/// A complete lossless WebP: a VP8L chunk of exactly the 6 bytes it
/// declares (the signature byte, the 14+14-bit size of 1×1, and one pixel
/// byte); the smallest the header rule can walk, as the Web UI accepts.
const WEBP: &[u8] = b"RIFF\x12\x00\x00\x00WEBPVP8L\x06\x00\x00\x00\x2f\x00\x00\x00\x00\x00";
/// A JPEG with a short APP0 segment before a baseline SOF0 of the given
/// size and nothing after it: every segment declares exactly the bytes it
/// holds, so the header rule can walk to the frame; not a decodable picture.
fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46]); // APP0: length 4, 2 bytes
    out.push(0xFF);
    out.push(0xC0); // SOF0
    out.extend_from_slice(&11u16.to_be_bytes()); // length: 2 + precision + h + w + 1 + 3
    out.push(8); // precision
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[1, 0x11, 0, 0]); // one component, its sampling and table
    out
}

#[test]
fn the_event_names_its_resources_by_type_and_a_post_keeps_the_order_of_its_parts() {
    use crate::server::feishu_link::{event_resources, post_text};
    let image = event_resources("image", r#"{"image_key":"img_a"}"#);
    assert_eq!(image.len(), 1);
    assert_eq!((image[0].kind, image[0].key.as_str()), ("image", "img_a"));
    assert!(image[0].name.is_none(), "an image has no name");
    let file = event_resources("file", r#"{"file_key":"file_b","file_name":"report.pdf"}"#);
    assert_eq!(file.len(), 1);
    assert_eq!(file[0].key, "file_b");
    assert_eq!(file[0].name.as_deref(), Some("report.pdf"));
    // audio/video carry a file_key like a file and are taken as files.
    for kind in ["audio", "video", "media"] {
        assert_eq!(
            event_resources(kind, r#"{"file_key":"file_c","file_name":"clip.mp4"}"#)[0].kind,
            "file",
            "{kind}"
        );
    }
    // A post: two paragraphs, text then image then file then text.
    let post = json!({
        "title": "周报",
        "content": [
            [{"tag":"text","text":"第一段"},{"tag":"img","image_key":"img_p1"}],
            [{"tag":"file","file_key":"file_p1","file_name":"a.pdf"},{"tag":"text","text":"见附件"}]
        ],
        "files": [{"file_key":"file_p1","file_name":"a.pdf"},{"file_key":"file_p2","file_name":"b.csv"}]
    })
    .to_string();
    let resources = event_resources("post", &post);
    let keys: Vec<_> = resources.iter().map(|r| (r.kind, r.key.as_str())).collect();
    assert_eq!(
        keys,
        vec![
            ("image", "img_p1"),
            ("file", "file_p1"),
            ("file", "file_p2")
        ],
        "in place, images and files alike"
    );
    assert_eq!(resources[1].name.as_deref(), Some("a.pdf"));
    assert_eq!(post_text(&post), "周报\n第一段\n见附件");
    // A post of only a title and an image has no words.
    let bare = json!({"content":[[{"tag":"img","image_key":"img_p2"}]]}).to_string();
    assert_eq!(post_text(&bare), "");
    for placeholder in ["", "[post]", "[富文本]", "[图片]", "[文件]", "  [Post]  "] {
        assert_eq!(post_text(placeholder), "", "{placeholder:?}");
    }
    // Placeholders and text name nothing.
    for content in [
        "[Image]",
        "[File]",
        "[图片]",
        "看看这个",
        "",
        "[[不是资源]]",
    ] {
        assert!(event_resources("image", content).is_empty(), "{content:?}");
    }
    // A key that is not a key (a path, an option) names nothing.
    assert!(event_resources("image", r#"{"image_key":"../x"}"#).is_empty());
    for not_a_key in ["--output", "-x", "_x", "a b", "a/b", "img_\u{00e9}"] {
        assert!(
            event_resources("file", &json!({"file_key": not_a_key}).to_string()).is_empty(),
            "{not_a_key:?}"
        );
    }
}

#[test]
fn the_mget_rendering_is_read_in_place_and_only_the_message_asked_for() {
    use crate::server::feishu_link::{mget_message, rendered_resources};
    let rendered = "看这个 ![Image](img_r1) 和 <file key=\"file_r1\" name=\"notes.csv\"/>，还有 ![Image](img_r1) 再来 <file key=\"file_r2\"/>";
    let resources = rendered_resources(rendered);
    let found: Vec<_> = resources
        .iter()
        .map(|r| (r.kind, r.key.as_str(), r.name.as_deref()))
        .collect();
    assert_eq!(
        found,
        vec![
            ("image", "img_r1", None),
            ("file", "file_r1", Some("notes.csv")),
            ("file", "file_r2", None),
        ],
        "in order, the repeated key once"
    );
    // Not resources: a folder, a link, a sticker, a malformed tag.
    for text in [
        "<folder key=\"file_f\" name=\"assets\"/>",
        "[链接](https://x/img_1)",
        "![Image](https://download/abc)",
        "<file key=\"../etc\" name=\"x\"/>",
        "<file name=\"x\"/>",
    ] {
        assert!(rendered_resources(text).is_empty(), "{text}");
    }
    // mget: the message by its id, never the first one, never a reply.
    let mget = json!({"data":{"messages":[
        {"message_id":"om_x","msg_type":"image","content":"![Image](img_other)"},
        {"message_id":"om_y","msg_type":"image","content":"![Image](img_y)","thread_replies":[
            {"message_id":"om_z","msg_type":"image","content":"![Image](img_z)"}
        ]}
    ]}});
    assert!(mget_message(&mget, "om_missing").is_none());
    let y = mget_message(&mget, "om_y").unwrap();
    assert_eq!(y["content"], "![Image](img_y)");
    assert_eq!(
        rendered_resources(y["content"].as_str().unwrap())[0].key,
        "img_y"
    );
    // The old shape (`items`) is not the CLI's and names nothing.
    assert!(mget_message(&json!({"data":{"items":[{"message_id":"om_y"}]}}), "om_y").is_none());
}

#[test]
fn bytes_are_classified_by_magic_number_and_an_image_name_must_match_them() {
    use crate::server::feishu_link::classify;
    // A PNG is a PNG whatever it was called; the name keeps its stem.
    let (name, media) = classify(Some("photo.jpg"), "img_x", PNG).unwrap();
    assert_eq!((name.as_str(), media.as_str()), ("photo.png", "image/png"));
    // A JPEG whose name has no stem of its own takes the key's tail.
    let (name, media) = classify(None, "img_v3_abcdef12", &jpeg(3, 2)).unwrap();
    assert_eq!(name, "img_v3_abcdef12.jpg");
    assert_eq!(media, "image/jpeg");
    let (_, media) = classify(Some("a.gif"), "img_x", GIF).unwrap();
    assert_eq!(media, "image/gif");
    let (_, media) = classify(Some("a.webp"), "img_x", WEBP).unwrap();
    assert_eq!(media, "image/webp");
    // A file that is not an image keeps its name; its type is by extension.
    let (name, media) = classify(Some("paper.pdf"), "file_x", b"%PDF-1.4").unwrap();
    assert_eq!(
        (name.as_str(), media.as_str()),
        ("paper.pdf", "application/pdf")
    );
    let (_, media) = classify(Some("notes.csv"), "file_x", b"a,b\n1,2\n").unwrap();
    assert_eq!(media, "text/plain");
    let (_, media) = classify(Some("data.json"), "file_x", b"{}").unwrap();
    assert_eq!(media, "application/json");
    let (name, media) = classify(Some("blob.bin"), "file_x", b"\x00\x01").unwrap();
    assert_eq!(
        (name.as_str(), media.as_str()),
        ("blob.bin", "application/octet-stream")
    );
    // A file with no name takes the key's tail.
    let (name, _) = classify(None, "file_v3_12345678", b"\x00\x01").unwrap();
    assert_eq!(name, "file_v3_12345678.bin");
    // A key longer than a name has room for keeps its tail, so two
    // resources of one message still differ.
    let long = format!("img_v3_{}aaaa", "0".repeat(44));
    let (name, _) = classify(None, &long, PNG).unwrap();
    assert_eq!(name, format!("{}.png", &long[long.len() - 48..]));
    // A renamed file: not the image its name claims, refused before the
    // visual channel could take it.
    for claimed in ["fake.png", "fake.jpg", "fake.JPEG", "fake.gif", "fake.webp"] {
        assert!(
            classify(Some(claimed), "file_x", b"MZ\x90\x00 not an image").is_none(),
            "{claimed}"
        );
    }
}

#[test]
fn the_visual_rule_reads_the_size_from_the_header_and_refuses_what_is_cut_short() {
    use crate::server::agent_api::visual_accepts;
    assert!(visual_accepts("a.png", PNG));
    assert!(
        visual_accepts("a.jpg", &jpeg(4096, 976)),
        "at the pixel budget"
    );
    assert!(!visual_accepts("a.jpg", &jpeg(4097, 1)), "too wide");
    assert!(
        !visual_accepts("a.jpg", &jpeg(2049, 2049)),
        "too many pixels"
    );
    assert!(!visual_accepts("a.jpg", &jpeg(0, 1)), "no size");
    assert!(visual_accepts("a.gif", GIF));
    assert!(visual_accepts("a.webp", WEBP));
    // The name must agree with the bytes.
    assert!(!visual_accepts("a.png", &jpeg(2, 2)));
    assert!(!visual_accepts("a.jpg", PNG));
    assert!(!visual_accepts("a.webp", GIF));
    assert!(!visual_accepts("a.txt", PNG));
    // Cut short: every byte the header rule reads must be there.
    for len in 0..jpeg(2, 2).len() {
        assert!(!visual_accepts("a.jpg", &jpeg(2, 2)[..len]), "cut at {len}");
    }
    for len in 0..WEBP.len() {
        assert!(!visual_accepts("a.webp", &WEBP[..len]), "cut at {len}");
    }
    for len in 0..GIF.len().min(10) {
        assert!(!visual_accepts("a.gif", &GIF[..len]), "cut at {len}");
    }
    // VP8X (extended): a file that ends before the canvas size is not an image.
    let vp8x = b"RIFF\x14\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
    for len in 0..vp8x.len() {
        assert!(!visual_accepts("a.webp", &vp8x[..len]), "cut at {len}");
    }
    // A JPEG whose frame segment declares more than the file holds.
    let mut overlong = jpeg(2, 2);
    overlong[9] = 0xFF; // SOF0 length 0xFF11: more than the file holds
    overlong[10] = 0x11;
    assert!(!visual_accepts("a.jpg", &overlong));
    // A JPEG with no frame before the scan.
    let scan_only = [
        0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x02,
        0x00, 0x02, 0x01, 0x01, 0x11, 0x00, 0x00, 0x00,
    ];
    assert!(!visual_accepts("a.jpg", &scan_only));
    // A PNG is decoded whole: the signature alone, or a broken stream, is not enough.
    assert!(!visual_accepts("a.png", &PNG[..PNG.len() - 12]));
}

#[test]
fn the_general_api_keeps_its_narrow_rule_whatever_the_managed_binding_may_bring() {
    use crate::server::agent_api::staging_accepts;
    let pdf = b"%PDF-1.4";
    assert!(!staging_accepts(false, "application/pdf", "p.pdf", pdf));
    assert!(!staging_accepts(
        false,
        "application/octet-stream",
        "a.bin",
        b"\x00"
    ));
    assert!(!staging_accepts(false, "text/plain", "n.csv", b"a,b"));
    assert!(!staging_accepts(false, "text/plain", "n.txt", b"a\x00b"));
    assert!(!staging_accepts(false, "text/plain", "n.txt", b"\xff"));
    assert!(staging_accepts(
        false,
        "text/plain",
        "n.txt",
        "你好".as_bytes()
    ));
    assert!(staging_accepts(false, "image/png", "a.png", PNG));
    assert!(!staging_accepts(false, "image/jpeg", "a.jpg", &jpeg(2, 2)));
    // Managed: the same PNG, plus what the Web UI takes locally.
    assert!(staging_accepts(true, "image/png", "a.png", PNG));
    assert!(staging_accepts(true, "image/jpeg", "a.jpg", &jpeg(2, 2)));
    assert!(staging_accepts(true, "application/pdf", "p.pdf", pdf));
    assert!(staging_accepts(true, "text/plain", "n.csv", b"a,b"));
    assert!(staging_accepts(
        true,
        "application/octet-stream",
        "a.bin",
        b"\x00\x01"
    ));
    // Managed, but still not an image: wrong extension for the type, a
    // non-image under an image type, or a file whose name claims an image.
    assert!(!staging_accepts(true, "image/jpeg", "a.png", &jpeg(2, 2)));
    assert!(!staging_accepts(true, "image/png", "a.png", &jpeg(2, 2)));
    assert!(!staging_accepts(
        true,
        "application/octet-stream",
        "a.png",
        PNG
    ));
    assert!(!staging_accepts(
        true,
        "application/octet-stream",
        "x.jpeg",
        PNG
    ));
    assert!(!staging_accepts(
        true,
        "application/octet-stream",
        "a.jpg",
        b"MZ"
    ));
    // A downgraded image (name without an image extension) is a file.
    assert!(staging_accepts(
        true,
        "application/octet-stream",
        "a.image",
        PNG
    ));
}

// ---------------------------------------------------------------------------
// Attachments through the link: what reaches the Agent, in what order, and
// what the user is told about what did not.
// ---------------------------------------------------------------------------

/// The name a staged file was given, without the Host's own
/// `upload_<ts>_<n>_` prefix.
fn staged_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    // `upload_<ts>_<n>_<name>`: the name is the fourth `_`-separated part,
    // and keeps every `_` of its own.
    let mut parts = file.splitn(4, '_');
    let (_upload, _ts, _n) = (parts.next(), parts.next(), parts.next());
    parts.next().unwrap_or(file).to_owned()
}

/// Stage one resource's bytes for the fake CLI, under its key.
fn payload(cli: &FakeCli, key: &str, bytes: &[u8]) {
    let dir = cli.root.join("payloads");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(key), bytes).unwrap();
}

/// A post (rich text) event: text, an image, a file, more text. The words
/// are the request in their order, both resources are taken in their
/// order under names the bytes confirm, and nothing is refused.
#[tokio::test]
async fn a_post_keeps_its_words_and_takes_its_image_and_file_in_order() {
    let (cli, state, id, _epoch) = connected("LINK_POST_MIXED").await;
    let csv = "name,value\na,1\n".as_bytes();
    payload(&cli, "img_m1", PNG);
    payload(&cli, "file_m1", csv);
    let post = json!({
        "title": "本周数据",
        "content": [
            [{"tag":"text","text":"先看图："},{"tag":"img","image_key":"img_m1"}],
            [{"tag":"text","text":"再核对表："},{"tag":"file","file_key":"file_m1","file_name":"data.csv"}]
        ]
    });
    let mut event = question("om_m1", "");
    event["message_type"] = json!("post");
    event["content"] = json!(post.to_string());
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(
        text.ends_with("本周数据\n先看图：\n再核对表："),
        "the words in order, no placeholders: {text}"
    );
    let names: Vec<_> = files.iter().map(|f| staged_name(f)).collect();
    assert_eq!(
        names,
        vec!["img_m1.png", "data.csv"],
        "in place, named by their bytes"
    );
    assert_eq!(std::fs::read(&files[0]).unwrap(), PNG);
    assert_eq!(std::fs::read(&files[1]).unwrap(), csv);
    assert_eq!(
        calls_with(&cli, "+messages-mget"),
        0,
        "the post named everything"
    );
    let log = std::fs::read_to_string(cli.root.join("log")).unwrap();
    assert!(
        log.contains("--file-key img_m1 --type image")
            && log.contains("--file-key file_m1 --type file"),
        "{log}"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        cli.replies().is_empty(),
        "nothing to tell: {:?}",
        cli.replies()
    );
}

/// More resources than one message may carry: the first four are taken and
/// the rest are named in the notice, each by what the user called it.
#[tokio::test]
async fn the_fifth_resource_of_a_message_is_refused_by_name_and_the_first_four_taken() {
    let (cli, state, id, _epoch) = connected("LINK_FIVE_FILES").await;
    for index in 1..=5 {
        payload(
            &cli,
            &format!("file_f{index}"),
            format!("file {index}\n").as_bytes(),
        );
    }
    let files: Vec<_> = (1..=5)
        .map(|i| {
            json!({"tag":"file","file_key":format!("file_f{i}"),"file_name":format!("part{i}.txt")})
        })
        .collect();
    let post = json!({"content": [[{"tag":"text","text":"五份文件"}], files]});
    let mut event = question("om_f5", "");
    event["message_type"] = json!("post");
    event["content"] = json!(post.to_string());
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("五份文件"), "{text}");
    assert_eq!(files.len(), 4, "{files:?}");
    for (index, file) in files.iter().enumerate() {
        assert!(file.ends_with(&format!("part{}.txt", index + 1)), "{file}");
    }
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("以下附件未能读取")
                && text.contains("part5.txt")
                && text.contains("超过单条消息附件数量上限")
                && !text.contains("part1.txt")
        })
    })
    .await;
    assert_eq!(calls_with(&cli, "+messages-resources-download"), 4);
}

/// One resource fails and the others are taken: the failure is named with
/// its reason, and the taken ones reach the Agent.
#[tokio::test]
async fn one_failed_download_leaves_the_other_resources_taken_and_names_the_reason() {
    let (cli, state, id, _epoch) = connected("LINK_PARTIAL").await;
    payload(&cli, "img_ok1", PNG);
    std::fs::create_dir_all(cli.root.join("download_fail")).unwrap();
    std::fs::write(cli.root.join("download_fail/bad_key1"), "").unwrap();
    let post = json!({"content":[[
        {"tag":"text","text":"两张图对比一下"},
        {"tag":"img","image_key":"img_ok1"},
        {"tag":"img","image_key":"bad_key1"}
    ]]});
    let mut event = question("om_mix2", "");
    event["message_type"] = json!("post");
    event["content"] = json!(post.to_string());
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("两张图对比一下"), "{text}");
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".png"));
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("以下附件未能读取")
                && text.contains("图片：下载失败")
                && text.lines().count() == 2
        })
    })
    .await;
}

/// The CLI's `saved_path` is followed only inside the resource's own
/// directory: a path elsewhere is refused as a download that produced
/// nothing usable, nothing of that path reaches the user, and a wordless
/// image message is admitted as nothing.
#[tokio::test]
async fn a_saved_path_outside_the_resource_directory_is_refused() {
    let (cli, state, id, _epoch) = connected("LINK_ESCAPE").await;
    std::fs::write(cli.root.join("payload.bin"), PNG).unwrap();
    std::fs::write(cli.root.join("saved_path_escape"), "").unwrap();
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[("om_esc", "image", "![Image](img_esc1)")]).to_string(),
    )
    .unwrap();
    let mut event = question("om_esc", "");
    event["message_type"] = json!("image");
    event["content"] = json!("[Image]");
    cli.push_event(&event);
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("图片：下载结果不在预期位置") && !text.contains("payload.bin")
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(api::admitted(&state, &id).is_empty(), "nothing admitted");
    assert_eq!(cli.replies().len(), 1, "{:?}", cli.replies());
    assert_download_dirs_removed(&cli, 1);
}

/// A post with words whose one file is saved outside its directory: the
/// words are admitted on their own and the file is named with the reason.
#[tokio::test]
async fn a_post_word_survives_a_file_saved_outside_its_directory() {
    let (cli, state, id, _epoch) = connected("LINK_ESCAPE_POST").await;
    std::fs::write(cli.root.join("payload.bin"), b"secret").unwrap();
    std::fs::write(cli.root.join("saved_path_escape"), "").unwrap();
    let post = json!({
        "content": [[
            {"tag":"text","text":"请审阅"},
            {"tag":"file","file_key":"file_esc2","file_name":"plan.docx"}
        ]]
    });
    let mut event = question("om_esc2", "");
    event["message_type"] = json!("post");
    event["content"] = json!(post.to_string());
    cli.push_event(&event);
    let (key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("请审阅"), "{text}");
    assert!(files.is_empty(), "{files:?}");
    assert_eq!(api::staged_files(&state, &key), 0);
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("plan.docx：下载结果不在预期位置") && !text.contains("secret")
        })
    })
    .await;
}

#[tokio::test]
async fn a_renamed_file_is_refused_and_a_misnamed_image_keeps_its_real_type() {
    // The second case needs a JPEG the visual rule accepts.
    let (cli, state, id, _epoch) = connected("LINK_RENAMED").await;
    payload(&cli, "file_fake1", b"MZ\x90\x00 not a picture");
    payload(&cli, "img_real1", &jpeg(2, 2));
    let post = json!({
        "content": [[
            {"tag":"text","text":"两张都看看"},
            {"tag":"file","file_key":"file_fake1","file_name":"photo.jpg"},
            {"tag":"img","image_key":"img_real1"}
        ]]
    });
    let mut event = question("om_rn1", "");
    event["message_type"] = json!("post");
    event["content"] = json!(post.to_string());
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(text.ends_with("两张都看看"), "{text}");
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".jpg"), "{}", files[0]);
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("photo.jpg：文件内容与图片后缀不符"))
    })
    .await;
}

/// An image past the visual budget (one byte over the per-image limit) is
/// kept as a plain file under a name no image rule will pick up, and the
/// user is told so; the request itself is admitted with it.
#[tokio::test]
async fn an_image_past_the_visual_budget_is_kept_as_a_file_and_the_user_is_told() {
    let (cli, state, id, _epoch) = connected("LINK_OVER_BUDGET").await;
    // A PNG whose IDAT is padded well past 8 MiB: the signature and header
    // are real, the size is not what the visual channel takes.
    let mut big = PNG.to_vec();
    big.extend(std::iter::repeat_n(0u8, 8 * 1024 * 1024 + 16));
    payload(&cli, "img_big1", &big);
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[("om_big", "image", "![Image](img_big1)")]).to_string(),
    )
    .unwrap();
    // An image message carries no words: the image alone is the request.
    let mut event = question("om_big", "");
    event["message_type"] = json!("image");
    event["content"] = json!("[Image]");
    cli.push_event(&event);
    let (_key, text, files) = first_admission(&state, &id).await;
    assert!(text.starts_with("飞书请求来源: "), "{text}");
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with(".image"), "{}", files[0]);
    assert_eq!(
        std::fs::metadata(&files[0]).unwrap().len(),
        big.len() as u64
    );
    until(|| {
        cli.replies()
            .iter()
            .any(|(_, text)| text.contains("已作为文件保留") && text.contains("图片"))
    })
    .await;
}

/// A file with no name at all is given one from its key, and a file whose
/// name the Host could not stage (a path in it) is refused by name while
/// the rest of the message is taken.
#[tokio::test]
async fn a_file_without_a_name_gets_one_from_its_key_and_a_bad_name_is_refused_alone() {
    let (cli, state, id, _epoch) = connected("LINK_NAMES").await;
    payload(&cli, "file_nn1", b"plain\n");
    payload(&cli, "file_bn1", b"other\n");
    std::fs::write(
        cli.root.join("mget.json"),
        mget_reply(&[(
            "om_nn1",
            "post",
            "<file key=\"file_nn1\"/> <file key=\"file_bn1\" name=\"../escape.txt\"/>",
        )])
        .to_string(),
    )
    .unwrap();
    let mut event = question("om_nn1", "");
    event["message_type"] = json!("post");
    event["content"] = json!("[文件]");
    cli.push_event(&event);
    let (_key, _text, files) = first_admission(&state, &id).await;
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(staged_name(&files[0]), "file_nn1.bin", "{}", files[0]);
    until(|| {
        cli.replies().iter().any(|(_, text)| {
            text.contains("../escape.txt：文件名无法作为附件名使用") && !text.contains("file_nn1")
        })
    })
    .await;
}

// ---- in-place restore: a connection the user approved and that was
// ---- running is restarted after a transient loss; nothing else is.

/// `connected`, with the reconnect intent kept as `adopt` keeps it: the
/// state a connection is in once the user approved it and it ran.
async fn approved_connected(
    name: &'static str,
) -> (FakeCli, AppState, String, u64, std::path::PathBuf) {
    approved_connected_with(name, |_| {}).await
}

/// `approved_connected`, with a hook on the fake CLI's root before the
/// link starts.
async fn approved_connected_with(
    name: &'static str,
    before_link: impl FnOnce(&FakeCli),
) -> (FakeCli, AppState, String, u64, std::path::PathBuf) {
    approved_connected_in_scope(name, FeishuScope::PrivateOnly, before_link).await
}

async fn approved_connected_in_scope(
    name: &'static str,
    scope: FeishuScope,
    before_link: impl FnOnce(&FakeCli),
) -> (FakeCli, AppState, String, u64, std::path::PathBuf) {
    let (cli, state, id, epoch, log) = {
        let cli = FakeCli::install();
        before_link(&cli);
        let mut state = tests::routing_test_state();
        let log_path = cli.root.join("runtime.log");
        state.runtime_log = RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
        let id = tests::register_real_worker(&state, name);
        let epoch = *state.mem_epoch.read().unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(&id).unwrap().external_access =
                ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
                    profile: "team-a".into(),
                    app_id: Some("cli_a".into()),
                    scope,
                    group_name: None,
                    group_names: std::collections::BTreeMap::new(),
                }])
                .unwrap();
            sessions
                .get_mut(&id)
                .unwrap()
                .external_access
                .feishu_reconnect
                .push("team-a".into());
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
        test_api::publish_binding(&state, &Key::new(&id, "team-a"), epoch);
        (cli, state, id, epoch, log_path)
    };
    (cli, state, id, epoch, log)
}

/// Whether the Agent's projection says it takes external input now.
fn accepts_external_input(state: &AppState, id: &str) -> bool {
    state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .is_some_and(|session| session.accepts_external_input)
}

fn log_stages(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .map(|line| line["stage"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The consumer dies while the approval stands: the task restores the
/// connection in place — one replacement child, the row running again
/// under the same epoch, the projection down meanwhile and up after — and
/// an event the CLI delivers again after it reconnects is answered once.
#[tokio::test]
async fn a_dead_consumer_is_restored_in_place_and_a_redelivered_event_is_answered_once() {
    let (cli, state, id, epoch, log) = approved_connected("LINK_RESTORE").await;
    assert!(
        accepts_external_input(&state, &id),
        "connected: accepts external input"
    );
    // Delivered, and answered, while the first consumer is up.
    cli.push_event(&question("om_again", "hello again"));
    let (_key, _text, _files) = first_admission(&state, &id).await;
    let before = consume_children(&cli);
    test_api::kill_binding(&state, &Key::new(&id, "team-a"));
    // Down first: the projection must not keep reading a dead child as up.
    until(|| !accepts_external_input(&state, &id)).await;
    assert!(!state
        .external_access
        .allows_key(&Key::new(&id, "team-a"), epoch));
    assert!(state
        .external_access
        .holds_key(&Key::new(&id, "team-a"), epoch));
    // Then up again, with exactly one replacement child.
    until(|| state.external_access.running_binding(&id, "team-a", epoch)).await;
    assert_eq!(consume_children(&cli), before + 1, "one replacement child");
    until(|| accepts_external_input(&state, &id)).await;
    // The CLI delivers the same event again after it reconnected: what
    // the first consumer saw is still known, so it is not admitted twice.
    cli.push_event(&question("om_again", "hello again"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        api::admitted(&state, &id).len(),
        1,
        "the redelivery is not admitted again"
    );
    let stages = log_stages(&log);
    assert_eq!(
        stages
            .iter()
            .filter(|s| *s == "feishu_gateway_restored")
            .count(),
        1,
        "{stages:?}"
    );
    assert!(
        !stages.contains(&"feishu_gateway_retry_stopped".to_owned()),
        "{stages:?}"
    );
}

/// The identity behind the profile changed while the connection was down:
/// the restore proves it, refuses, and the task ends with that reason —
/// nothing is retried against an identity the user did not approve.
#[tokio::test]
async fn a_restore_ends_when_the_identity_changed() {
    let (cli, state, id, epoch, log) = approved_connected("LINK_RESTORE_IDENTITY").await;
    let before = consume_children(&cli);
    // A different user signed in under the same profile.
    std::fs::write(cli.root.join("users"), "team-a ou_someone_else\n").unwrap();
    test_api::kill_binding(&state, &Key::new(&id, "team-a"));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if state.external_access.binding_failure(&id, "team-a", epoch)
            == Some("feishu_profile_mismatch")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the identity change ended the restore: stages={:?} failure={:?} running={}",
            log_stages(&log),
            state.external_access.binding_failure(&id, "team-a", epoch),
            state.external_access.running_binding(&id, "team-a", epoch)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!state.external_access.running_binding(&id, "team-a", epoch));
    assert_eq!(consume_children(&cli), before, "no child was spawned");
    let stages = log_stages(&log);
    assert_eq!(
        stages
            .iter()
            .filter(|s| *s == "feishu_gateway_retry_failed")
            .count(),
        1,
        "{stages:?}"
    );
    assert!(
        !stages.contains(&"feishu_gateway_retry_stopped".to_owned()),
        "{stages:?}"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(consume_children(&cli), before, "nothing is retried");
}

/// A consumer that cannot be started at all spends the whole budget, one
/// entry per failure, and then the connection stays down: the task is not
/// an endless loop around a CLI that keeps refusing.
#[tokio::test]
async fn a_consumer_that_keeps_failing_exhausts_the_budget_and_stops() {
    let (cli, state, id, epoch, log) = approved_connected("LINK_RESTORE_BUDGET").await;
    std::fs::write(cli.root.join("consume_fail"), "").unwrap();
    test_api::kill_binding(&state, &Key::new(&id, "team-a"));
    // Eight attempts, each a resolve and a refused start: well past the
    // default deadline.
    assert!(
        test_api::wait_retired_for(
            &state,
            &id,
            "team-a",
            epoch,
            "feishu_reconnect_exhausted",
            Duration::from_secs(90),
        )
        .await,
        "the budget ends with the row retired"
    );
    let stages = log_stages(&log);
    assert_eq!(
        stages
            .iter()
            .filter(|s| *s == "feishu_gateway_retry_failed")
            .count(),
        8,
        "{stages:?}"
    );
    assert!(
        stages.iter().any(|s| s == "feishu_gateway_retry_stopped"),
        "{stages:?}"
    );
    let children = consume_children(&cli);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(consume_children(&cli), children, "nothing after the budget");
}

/// The consumer's stream ended while its process stayed alive (a CLI that
/// lost its bus keeps running). The task reaps it before replacing it, so
/// the old consumer is gone by the time the new one is up: never two
/// consumers of one stream.
#[tokio::test]
async fn a_consumer_alive_after_its_stream_ended_is_reaped_before_it_is_replaced() {
    let (cli, state, id, epoch, _log) = approved_connected_with("LINK_RESTORE_EOF", |cli| {
        std::fs::write(cli.root.join("ready_then_eof"), "").unwrap();
    })
    .await;
    let old_pid: u32 = std::fs::read_to_string(cli.root.join("consume_pid.team-a"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(alive(old_pid));
    std::fs::write(cli.root.join("close_stream"), "").unwrap();
    until(|| !alive(old_pid)).await;
    // First the EOF is seen (the child is reaped: dead), then the replacement.
    until(|| state.external_access.running_binding(&id, "team-a", epoch)).await;
    let new_pid: u32 = std::fs::read_to_string(cli.root.join("consume_pid.team-a"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_ne!(new_pid, old_pid, "a new consumer");
    assert!(alive(new_pid));
}

/// The user removes the binding while the connection is down for a
/// restore: the row is taken away, and the pending restore lands nothing.
#[tokio::test]
async fn a_binding_removed_during_a_restore_is_not_restored() {
    let (cli, state, id, epoch, _log) = approved_connected("LINK_RESTORE_REVOKED").await;
    let before = consume_children(&cli);
    // Hold the restore after its reap so the removal lands before any
    // attempt; the projection already shows the connection down.
    let _release = test_api::pause_before_restore(&state);
    test_api::kill_binding(&state, &Key::new(&id, "team-a"));
    until(|| test_api::restore_is_paused(&state)).await;
    assert!(!accepts_external_input(&state, &id));
    assert!(test_api::take_binding(&state, &Key::new(&id, "team-a")));
    // Release: the approval no longer stands, nothing is attempted.
    drop(_release);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!state.external_access.running_binding(&id, "team-a", epoch));
    assert!(test_api::bindings_empty(&state));
    assert_eq!(consume_children(&cli), before, "no child was spawned");
}

#[tokio::test]
async fn feishu_scope_pending_outbound_waits_for_verified_restore_or_revocation() {
    for revoke in [false, true] {
        let (cli, state, id, epoch, _) = approved_connected_in_scope(
            "LINK_GROUP_OUTBOUND_DURING_RESTORE",
            FeishuScope::PrivateAndGroup {
                chat_id: "oc_alpha".into(),
            },
            |cli| std::fs::write(cli.root.join("reply_hold"), "").unwrap(),
        )
        .await;
        let key = Key::new(&id, "team-a");
        let link_id = test_api::binding_link_id(&state, &key).unwrap();
        let consume_count = consume_children(&cli);
        let verification_count =
            cli.calls("im +chat-list --as bot --types group --page-size 20 --format json");
        let reaction_gate = test_api::pause_before_reaction_spawn(&state);
        let restore_gate = test_api::pause_before_restore(&state);
        let mut group = question("om_outbound", "@Bot A question");
        group["chat_type"] = json!("group");
        group["chat_id"] = json!("oc_alpha");
        group["mentions"] = json!([{"id":"ou_bota","key":"@_user_1","name":"Bot A"}]);
        cli.push_event(&group);
        let (request, _, _) = first_admission(&state, &id).await;
        until(|| test_api::reaction_spawn_is_paused(&state)).await;
        let (context, worker) = api::request_scope(&state, &request);
        for (text, final_reply) in [("first reply", false), ("queued reply", true)] {
            agent_api::record_topic(
                &state,
                &id,
                &context,
                &worker,
                api::reply_event(&state, &id, &request, text, final_reply),
            );
        }
        until(|| cli.replies().len() == 1).await;
        assert_eq!(
            cli.replies()[0].1,
            "",
            "the first send has started and is held"
        );
        test_api::kill_binding(&state, &key);
        until(|| test_api::restore_is_paused(&state)).await;
        assert!(!accepts_external_input(&state, &id));
        assert!(state.external_access.holds_link(&key, epoch, link_id));
        // Release both delivery lanes while recovery is held. Each must
        // actually reach the down verdict before we decide what happens next.
        reaction_gate.send(()).unwrap();
        std::fs::write(cli.root.join("reply_release"), "").unwrap();
        until(|| test_api::outbound_waiters(&state) == 2).await;
        assert_eq!(cli.replies().len(), 1);
        assert_eq!(cli.replies()[0].1, "first reply");
        assert!(cli.reactions().is_empty());
        assert_eq!(consume_children(&cli), consume_count);
        if revoke {
            assert!(test_api::take_binding(&state, &key));
            let mut child = Command::new("/definitely-not-started");
            assert!(matches!(
                state
                    .external_access
                    .spawn_outbound(&key, epoch, link_id, &mut child),
                Err("external_access_disabled")
            ));
            // The restoration task either sees the removed row or is already
            // cancelled. The passed down barrier cannot authorize later sends.
            let _ = restore_gate.send(()).await;
            assert!(!state.external_access.holds_link(&key, epoch, link_id));
            assert_eq!(cli.replies().len(), 1);
            assert!(cli.reactions().is_empty());
        } else {
            restore_gate.send(()).await.unwrap();
            until(|| {
                cli.replies().iter().any(|(_, text)| text == "queued reply")
                    && cli.reactions().len() == 1
            })
            .await;
            assert_eq!(cli.replies().len(), 2);
            assert!(cli.replies()[1].0.contains("--message-id om_outbound"));
            assert_eq!(cli.reactions(), ["om_outbound"]);
            assert_eq!(test_api::binding_link_id(&state, &key), Some(link_id));
            assert_eq!(consume_children(&cli), consume_count + 1);
            assert_eq!(
                cli.calls("im +chat-list --as bot --types group --page-size 20 --format json"),
                verification_count + 1
            );
            assert!(test_api::take_binding(&state, &key));
        }
    }
}
