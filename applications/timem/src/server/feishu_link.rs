//! One managed Feishu connection owned by the Host: an `lark-cli event
//! consume` child and the Tokio task that serves it. The task reads the
//! child's NDJSON events, admits a message through the same scoped path the
//! HTTP adapter uses (`agent_api::submit_scoped`), follows that request's
//! replies in-process and answers Feishu with a short-lived
//! `lark-cli im +messages-reply` child. The Host never speaks the Feishu
//! long connection itself; `lark-cli` does.
//!
//! Lifetime: the binding table owns the `Link`; dropping the row drops the
//! link, which cancels the task and kills the child's process group. When
//! the child ends on its own, the task retires its own row through
//! `external_access::retire_link` and records why. Nothing restarts it.
use super::{
    agent_api::{self, Access, Incoming},
    external_access::Key,
    AppState,
};
use crate::server::feishu_process::{self, Identity};
use ring::digest::{digest, SHA256};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{self, Read},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::mpsc,
    task::JoinHandle,
    time::timeout,
};

const START_TIMEOUT: Duration = Duration::from_secs(12);
/// One line of `event consume` output. lark-cli renders an image or file
/// message's content as text, so no event ever carries bytes.
const MAX_LINE: usize = 64 * 1024;
const CLI_OUTPUT_LIMIT: usize = 128 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const MGET_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
const REPLY_CAP: usize = 4000;
const WAIT_TIMEOUT: Duration = Duration::from_secs(300);
/// The Host's result retention after a request closes; a follow never
/// outlives it.
const RESULT_RETENTION: Duration = Duration::from_secs(600);
/// The slice between two reads of one request's replies.
const FOLLOW_SLICE: Duration = Duration::from_millis(200);
const MAX_SEEN: usize = 4096;
const SEEN_TTL: Duration = Duration::from_secs(600);
/// Backpressure: requests admitted whose follow has not finished. A message
/// that finds this full is refused before it reaches the Host. The manual
/// gateway's bound was 4 requests followed at once plus 32 waiting (36 in
/// flight in all); the link follows every admitted request in the same set,
/// so one set of 36 keeps that contract: 33 requests arriving in one Turn
/// are all admitted, the 37th is refused.
const MAX_WAITING_REPLIES: usize = 36;
/// Replies leave through one worker with a bounded queue, so reply children
/// never pile up and the event loop never waits on one. A full queue drops
/// the reply and logs it.
const REPLY_QUEUE: usize = 64;
/// The receipt reaction on the original message: at most this many CLI
/// calls in flight; a message that finds both slots busy gets none.
const MAX_PENDING_REACTIONS: usize = 2;
const REACTION_TIMEOUT: Duration = Duration::from_secs(3);
/// The receipt reactions, weighted: `Get` and `Typing` four times as
/// often as each of the others (the same table the manual gateway uses).
const REACTION_EMOJIS: [&str; 15] = [
    "Get",
    "Typing",
    "WAVE",
    "SMILE",
    "EatingFood",
    "Coffee",
    "BubbleTea",
    "Lemon",
    "CANDIEDHAWS",
    "StickyRiceBalls",
    "BEAR",
    "MoonRabbit",
    "Snowman",
    "HEADSET",
    "Music",
];
const REACTION_TOTAL_WEIGHT: u32 = 4 + 4 + 13;
const MAX_ATTACHMENT_BYTES: usize = 2 * 1024 * 1024;
const DOWNLOAD_DIR_PREFIX: &str = "timem-feishu-";
const UNSUPPORTED_ATTACHMENT: &str = "暂不支持该附件类型，请用文字。";
const BUSY_REPLY: &str = "⏳ 正在处理太多请求，请稍后再试。";
const SESSION_BUSY_REPLY: &str = "⏳ 正在处理上一条，请稍后再试。";

static NEXT_LINK_ID: AtomicU64 = AtomicU64::new(1);

/// The child and its task. Owned by the binding table through `Binding`.
pub(super) struct Link {
    /// The process handle: the authority for the kill, and for the liveness
    /// check the task makes on every slice. Shared with the task for that
    /// check only.
    child: Arc<Mutex<feishu_process::Gateway>>,
    handle: JoinHandle<()>,
    /// Identifies this connection among the ones that held the same key, so
    /// a late exit never retires a newer connection's row.
    id: u64,
}

impl Link {
    /// Authoritative: the task is still serving, and the child it reads
    /// has not exited.
    pub(super) fn is_running(&mut self) -> bool {
        !self.handle.is_finished()
            && self
                .child
                .lock()
                .map(|mut child| child.is_running())
                .unwrap_or(false)
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    /// The child's pid, for tests that must observe the process from outside.
    #[cfg(test)]
    pub(super) fn pid_for_test(&self) -> u32 {
        self.child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pid_for_test()
    }

    /// A connection whose task never reads and never retires: a live child
    /// and a task that waits forever, for tests that only need a binding
    /// that is listening and running. Dropping it kills the child as usual.
    #[cfg(test)]
    pub(super) fn stub_for_test(child: feishu_process::Gateway) -> Link {
        let (hold, release) = tokio::sync::oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = release.await;
        });
        drop(hold);
        Link {
            child: Arc::new(Mutex::new(child)),
            handle,
            id: NEXT_LINK_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Kill the child from outside (as a crash would) without reaping it:
    /// the task's own read end must be what notices the exit.
    #[cfg(test)]
    pub(super) fn kill_for_test(&self) {
        self.child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .kill_for_test();
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // The row is gone: stop the task first so it never writes a failure
        // for a deliberate stop, then kill the process group. Both are
        // synchronous; this runs under the binding table's lock.
        self.handle.abort();
        if let Ok(mut child) = self.child.lock() {
            child.kill();
        }
    }
}

/// Start the consumer for `identity` and its task. The identity is resolved
/// again and the consumer gate checked exactly as every start is; the child
/// must print the ready marker on stderr within the start budget, and a child
/// that does not is killed and reported as a start failure. The caller lands
/// the link in the binding table (`external_access::adopt`); the task itself
/// never touches the table before its exit.
pub(super) async fn start(
    state: &AppState,
    identity: &Identity,
    session: &str,
    app_id: &str,
    scope: &str,
    epoch: u64,
    spawn_guarded: impl FnOnce(&mut Command) -> Result<Child, &'static str>,
) -> Result<Link, &'static str> {
    if !cfg!(unix) {
        return Err("feishu_managed_platform_unavailable");
    }
    let verified = feishu_process::resolve(&identity.profile).await?;
    if verified.app_id != identity.app_id
        || verified.user_open_id != identity.user_open_id
        || verified.bot_open_id != identity.bot_open_id
    {
        return Err("feishu_profile_mismatch");
    }
    feishu_process::require_no_consumer(&verified).await?;
    // The command is built here, after this function's last await, and the
    // caller's `spawn_guarded` is what spawns it: it takes its locks,
    // re-checks that the start is still allowed and calls `spawn()` while
    // still holding them. So the process is created under the same gate a
    // delete closes, with no await in between, and a start that was refused
    // spawns nothing.
    let mut command = Command::new(feishu_process::cli_path());
    command.args([
        "--profile",
        &verified.profile,
        "event",
        "consume",
        feishu_process::EVENT,
        "--as",
        "bot",
    ]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    // Never `--quiet` (it hides the ready marker), `--timeout` or
    // `--max-events` (a bounded run ignores stdin EOF, so the Host could not
    // end it deliberately).
    let child = spawn_guarded(&mut command)?;
    let mut child = feishu_process::Gateway::from_child(child);
    let stdin = child.take_stdin().ok_or("feishu_gateway_start_failed")?;
    let stdout = child.take_stdout().ok_or("feishu_gateway_start_failed")?;
    let stderr = child.take_stderr().ok_or("feishu_gateway_start_failed")?;
    let mut stderr = BufReader::new(stderr);
    let ready = timeout(START_TIMEOUT, async {
        let mut line = Vec::new();
        loop {
            line.clear();
            // Bounded before it reads: a child that prints without a newline
            // cannot make the Host allocate past MAX_LINE.
            match read_bounded_line(&mut stderr, &mut line, MAX_LINE).await {
                Ok(LineRead::Complete) => {}
                Ok(LineRead::Eof | LineRead::Overlong) | Err(_) => return Err(()),
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if text.starts_with("[event] ready event_key=") {
                return Ok(());
            }
        }
    })
    .await;
    match ready {
        Ok(Ok(())) if child.is_running() => {}
        _ => {
            child.stop().await;
            return Err(match ready {
                Err(_) => "feishu_gateway_start_timeout",
                _ => "feishu_gateway_start_failed",
            });
        }
    }
    let id = NEXT_LINK_ID.fetch_add(1, Ordering::Relaxed);
    let child = Arc::new(Mutex::new(child));
    let (replies, queue) = mpsc::channel(REPLY_QUEUE);
    let reactions = Arc::new(tokio::sync::Semaphore::new(MAX_PENDING_REACTIONS));
    let (reaction_queue, reaction_rx) =
        mpsc::channel::<(String, tokio::sync::OwnedSemaphorePermit)>(MAX_PENDING_REACTIONS);
    let job = Job {
        state: state.clone(),
        key: Key::new(session, &verified.profile),
        app_id: app_id.to_owned(),
        scope: scope.to_owned(),
        allow: verified.user_open_id.clone(),
        allow_name: verified.user_name.clone(),
        bot: json!({
            "app_id": verified.app_id,
            "open_id": verified.bot_open_id,
            "name": verified.bot_name,
        }),
        epoch,
        link_id: id,
        child: child.clone(),
        replies,
        reactions,
        reaction_queue,
        stdout: Some(stdout),
        stderr: Some(stderr),
        _stdin: stdin,
    };
    let handle = tokio::spawn(job.run(queue, reaction_rx));
    Ok(Link { child, handle, id })
}

/// One short-lived reply: the Feishu message it answers, the stable
/// idempotency key, the body, and whether it is markdown or goes to a thread.
struct ReplyJob {
    profile: String,
    message_id: String,
    key: String,
    text: String,
    markdown: bool,
    in_thread: bool,
}

/// Stable per (message, suffix) key within the CLI's 50-character limit:
/// short ids keep the readable form; a long id is replaced by a digest of the
/// message id so the suffix stays intact and two seqs never collide.
fn idempotency_key(message_id: &str, suffix: &str) -> String {
    let key = format!("{message_id}:{suffix}");
    if key.len() <= 50 {
        return key;
    }
    let hex: String = digest(&SHA256, message_id.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{}:{suffix}", &hex[..16])
        .chars()
        .take(50)
        .collect()
}

impl Job {
    /// Put one receipt reaction on `message_id`, as a task of this link's
    /// runtime: a permit is taken for the reaction's whole life and released
    /// when it ends, so at most `MAX_PENDING_REACTIONS` CLI calls are in
    /// flight; a message that finds both taken gets none, and nothing waits.
    /// A failed or timed-out call is recorded by reason class and changes
    /// nothing else: the request and its replies never depended on it.
    fn acknowledge(&self, message_id: &str) {
        let Ok(permit) = self.reactions.clone().try_acquire_owned() else {
            self.state.runtime_log.record(
                "feishu_reaction_skipped",
                json!({"reason": "reaction_slots_busy"}),
            );
            return;
        };
        if self
            .reaction_queue
            .try_send((message_id.to_owned(), permit))
            .is_err()
        {
            // Unreachable while the channel bound equals the slot count (a
            // permit is only outstanding while its id is queued or running);
            // dropping the permit here would still free the slot correctly.
            self.state.runtime_log.record(
                "feishu_reaction_skipped",
                json!({"reason": "reaction_queue_closed"}),
            );
        }
    }
}

/// Run the ready receipt reactions, each holding its permit until its
/// CLI call ends. The in-flight set is a `JoinSet` owned by this future:
/// dropped with the link's task, it aborts every call in it, so a revoked
/// binding starts none afterwards. A failed or timed-out call is recorded
/// by reason class and changes nothing else.
async fn reaction_worker(
    state: AppState,
    profile: String,
    mut queue: mpsc::Receiver<(String, tokio::sync::OwnedSemaphorePermit)>,
) {
    let mut in_flight = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            ready = queue.recv() => {
                let Some((message_id, permit)) = ready else { break };
                let state = state.clone();
                let profile = profile.clone();
                in_flight.spawn(async move {
                    let _permit = permit;
                    let data = json!({"reaction_type": {"emoji_type": pick_reaction()}});
                    let args = [
                        "im",
                        "reactions",
                        "create",
                        "--as",
                        "bot",
                        "--message-id",
                        &message_id,
                        "--data",
                        &data.to_string(),
                    ];
                    if let Err(reason) = lark(&state, &profile, &args, None, REACTION_TIMEOUT).await {
                        state.runtime_log.record(
                            "feishu_reaction_failed",
                            json!({"reason": reason, "message_id": message_id}),
                        );
                    }
                });
            }
            _ = in_flight.join_next(), if !in_flight.is_empty() => {}
        }
    }
}

/// Whether an attachment message's content is the resource descriptor rather
/// than words: a JSON object whose every field is part of the raw event's
/// descriptor (`image_key`, `file_key`, `file_name`; the shape lark-cli
/// otherwise renders as `[Image]` / `[File]`). Any other field makes the
/// content something else, and it stays a caption.
fn resource_descriptor(content: &str) -> bool {
    const DESCRIPTOR_FIELDS: [&str; 3] = ["image_key", "file_key", "file_name"];
    serde_json::from_str::<Value>(content).is_ok_and(|value| {
        matches!(value, Value::Object(ref fields)
            if !fields.is_empty()
                && fields.keys().all(|key| DESCRIPTOR_FIELDS.contains(&key.as_str())))
    })
}

/// One reaction per the weighted table: `SystemRandom` picks a weight unit.
fn pick_reaction() -> &'static str {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 4];
    let unit = SystemRandom::new()
        .fill(&mut bytes)
        .map(|_| u32::from_be_bytes(bytes) % REACTION_TOTAL_WEIGHT)
        .unwrap_or(0);
    reaction_for_unit(unit)
}

/// The weighted table as a pure function of one unit in `0..21`:
/// units 0–3 → `Get`, 4–7 → `Typing`, then one unit per emoji in order.
fn reaction_for_unit(unit: u32) -> &'static str {
    let mut lo = 0u32;
    for (index, emoji) in REACTION_EMOJIS.iter().enumerate() {
        let weight = if index < 2 { 4 } else { 1 };
        if unit < lo + weight {
            return emoji;
        }
        lo += weight;
    }
    REACTION_EMOJIS[0]
}

/// Send the queued replies one at a time. A reply that fails is not retried
/// (every reply carries a stable idempotency key, and the model's voice is
/// not repeated), but the failure is recorded with its reason class, never
/// the text. Runs inside the link's own task: aborting that task stops the
/// next reply from being started; a CLI already started is killed on drop.
async fn reply_worker(
    state: AppState,
    mut queue: mpsc::Receiver<ReplyJob>,
    _replies: mpsc::Sender<ReplyJob>,
) {
    // Holding the sender too, so the queue closes only when this future
    // (and the Job that shares the sender) are both gone.
    while let Some(job) = queue.recv().await {
        let mut args = vec![
            "im",
            "+messages-reply",
            "--as",
            "bot",
            "--message-id",
            job.message_id.as_str(),
            if job.markdown { "--markdown" } else { "--text" },
            "-",
            "--idempotency-key",
            job.key.as_str(),
        ];
        if job.in_thread {
            args.push("--reply-in-thread");
        }
        if let Err(reason) = lark(
            &state,
            &job.profile,
            &args,
            Some(job.text.as_bytes()),
            REPLY_TIMEOUT,
        )
        .await
        {
            state.runtime_log.record(
                "feishu_reply_failed",
                json!({"reason": reason, "message_id": job.message_id}),
            );
        }
    }
}

/// A follow of one admitted request: what has been forwarded and when the
/// follow ends.
struct Waiter {
    message_id: String,
    command: String,
    in_thread: bool,
    cursor: usize,
    deadline: Instant,
    admitted_at: Instant,
}

/// What one task owns. Nothing here is a borrow into the binding table.
struct Job {
    state: AppState,
    key: Key,
    app_id: String,
    scope: String,
    allow: String,
    /// The name the Host verified for `allow` at connect time (`api auth`
    /// `onBehalfOf.userName`, or the display name the CLI reports for that
    /// open id). The event stream's own `sender_name` is never used: it is
    /// sender-controlled and would let a message name its sender.
    allow_name: Option<String>,
    bot: Value,
    epoch: u64,
    link_id: u64,
    child: Arc<Mutex<feishu_process::Gateway>>,
    replies: mpsc::Sender<ReplyJob>,
    /// The receipt-reaction slots: a permit is taken in `acknowledge` for
    /// the reaction's whole life (through its CLI exit), so at most
    /// `MAX_PENDING_REACTIONS` are ever in flight and a message that finds
    /// them taken gets none — never a queue, never a wait.
    reactions: Arc<tokio::sync::Semaphore>,
    /// Reactions ready to run: the permit travels with the id, so the
    /// channel never holds more than the slot count.
    reaction_queue: mpsc::Sender<(String, tokio::sync::OwnedSemaphorePermit)>,
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<BufReader<tokio::process::ChildStderr>>,
    /// Held open for the task's life: closing it is how lark-cli is told to
    /// end (the Host kills the process group instead, so this only matters
    /// for a child the Host cannot signal).
    _stdin: tokio::process::ChildStdin,
}

impl Job {
    fn stopped(&self) -> bool {
        !self
            .child
            .lock()
            .map(|mut child| child.is_running())
            .unwrap_or(false)
    }

    /// Queue one reply to `message_id` with the idempotency key `suffix`
    /// gives it. Never blocks: a full queue drops the reply and logs it.
    fn reply(&self, waiter: &Waiter, suffix: String, text: String, markdown: bool) {
        self.send(
            &waiter.message_id,
            &suffix,
            text,
            markdown,
            waiter.in_thread,
        );
    }

    fn send(&self, message_id: &str, suffix: &str, text: String, markdown: bool, in_thread: bool) {
        let job = ReplyJob {
            profile: self.key.profile.clone(),
            message_id: message_id.to_owned(),
            key: idempotency_key(message_id, suffix),
            text,
            markdown,
            in_thread,
        };
        if self.replies.try_send(job).is_err() {
            self.state.runtime_log.record(
                "feishu_reply_dropped",
                json!({"reason": "reply_queue_full"}),
            );
        }
    }

    /// The task: the reply worker beside the event loop, then the exit path.
    async fn run(
        mut self,
        queue: mpsc::Receiver<ReplyJob>,
        reaction_queue: mpsc::Receiver<(String, tokio::sync::OwnedSemaphorePermit)>,
    ) {
        // The reply worker runs inline beside the event loop, as a future
        // of this same task: there is no spawned handle to detach. Whichever
        // side ends first drops the other (a dropped future never resumes),
        // so a revoked binding — whose task is aborted — starts no reply CLI
        // afterwards, and a loop that ended on its own stops the worker
        // before the row is retired.
        let replies = self.replies.clone();
        tokio::select! {
            _ = reply_worker(self.state.clone(), queue, replies) => {}
            _ = reaction_worker(self.state.clone(), self.key.profile.clone(), reaction_queue) => {}
            _ = self.run_loop() => {}
        }
        drop(self.replies);
        drop(self.reaction_queue);
        drop(self.reactions);
        self.state
            .external_access
            .retire_link(&self.state, &self.key, self.epoch, self.link_id);
    }

    async fn run_loop(&mut self) {
        let stdout = self.stdout.take().expect("stdout is taken once");
        let mut stderr = BufReader::new(self.stderr.take().expect("stderr is taken once"));
        let mut stdout = BufReader::with_capacity(MAX_LINE, stdout);
        let mut seen: HashMap<String, Instant> = HashMap::new();
        let mut waiting: Vec<Waiter> = Vec::new();
        // Drain stderr so the child never blocks on it, with a fixed buffer:
        // its content is the CLI's diagnostics, not protocol, and is never
        // kept. A line past MAX_LINE (or a read error) ends the drain; the
        // child's exit, not this, ends the task.
        let drain = tokio::spawn(async move {
            let mut sink = Vec::with_capacity(MAX_LINE);
            while let Ok(LineRead::Complete) =
                read_bounded_line(&mut stderr, &mut sink, MAX_LINE).await
            {
                sink.clear();
            }
        });
        // The partial line lives across follow ticks: the tick cancels the
        // read, `read_bounded_line` keeps what it appended, and the next
        // read continues the same line.
        let mut line = Vec::with_capacity(MAX_LINE);
        loop {
            let read = tokio::select! {
                read = read_bounded_line(&mut stdout, &mut line, MAX_LINE) => Some(read),
                _ = tokio::time::sleep(FOLLOW_SLICE) => None,
            };
            match read {
                // The consumer's stdout ended: the stream is over whether or
                // not the child has exited yet. Retire now rather than spin
                // on a closed pipe; the link's drop kills the child.
                Some(Ok(LineRead::Eof)) => break,
                // The bound: a line past MAX_LINE is a broken stream.
                Some(Ok(LineRead::Overlong)) => {
                    self.state.runtime_log.record(
                        "feishu_event_stream_stopped",
                        json!({"reason": "overlong_line"}),
                    );
                    break;
                }
                Some(Err(_)) => {
                    self.state.runtime_log.record(
                        "feishu_event_stream_stopped",
                        json!({"reason": "read_error"}),
                    );
                    break;
                }
                Some(Ok(LineRead::Complete)) => {
                    let parsed = std::str::from_utf8(&line)
                        .ok()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .and_then(|text| serde_json::from_str::<Value>(text).ok());
                    line.clear();
                    if let Some(event) = parsed {
                        self.handle(event, &mut seen, &mut waiting).await;
                    }
                }
                None => {}
            }
            if self.stopped() {
                break;
            }
            self.follow(&mut waiting).await;
        }
        drain.abort();
    }

    /// Forward what is new for every followed request and drop the finished
    /// ones. Nothing here sends a fixed text on the model's behalf.
    async fn follow(&self, waiting: &mut Vec<Waiter>) {
        let now = Instant::now();
        let mut done = Vec::new();
        for (index, waiter) in waiting.iter_mut().enumerate() {
            let remaining = waiter
                .deadline
                .min(waiter.admitted_at + RESULT_RETENTION)
                .saturating_duration_since(now);
            let read = {
                let Some((fresh, finished)) =
                    self.state.agent_api.follow(&waiter.command, waiter.cursor)
                else {
                    done.push(index);
                    continue;
                };
                for (seq, text) in fresh {
                    waiter.cursor = seq;
                    self.reply(waiter, format!("seq{seq}"), clip(&text, REPLY_CAP), true);
                }
                finished
            };
            if read || remaining.is_zero() {
                done.push(index);
            }
        }
        for index in done.into_iter().rev() {
            waiting.swap_remove(index);
        }
    }

    async fn handle(
        &self,
        event: Value,
        seen: &mut HashMap<String, Instant>,
        waiting: &mut Vec<Waiter>,
    ) {
        if event["type"] != feishu_process::EVENT {
            return;
        }
        // Managed: the user who approved the connection, in a private chat.
        if event["sender_type"] != "user" || event["chat_type"] != "p2p" {
            return;
        }
        // lark-cli names the message `message_id`; a raw Feishu frame may
        // still say `id`. Both must be a well-formed `om_` id.
        let Some(message_id) = event["message_id"]
            .as_str()
            .or_else(|| event["id"].as_str())
            .filter(|id| id_ok(id, "om_"))
        else {
            return;
        };
        let Some(sender) = event["sender_id"].as_str().filter(|s| *s == self.allow) else {
            return;
        };
        let Some(message_type) = event["message_type"].as_str() else {
            return;
        };
        // A text message must say something: content that is missing, not a
        // string, or whitespace is not a request and takes no dedup slot. An
        // image or file message renders its content as a placeholder
        // (lark-cli: "[Image]", "[File]"; Feishu clients: "[图片]", "[文件]"),
        // as the raw resource descriptor (a JSON object naming the
        // `image_key` / `file_key`) or carries nothing; only real words are a
        // caption. The descriptor is machine data, never the user's text.
        let raw_caption = event["content"].as_str().unwrap_or_default().trim();
        if message_type == "text" && (event["content"].as_str().is_none() || raw_caption.is_empty())
        {
            return;
        }
        let caption = if message_type == "text" {
            raw_caption
        } else {
            match raw_caption.to_ascii_lowercase().as_str() {
                "" | "[image]" | "[file]" | "[图片]" | "[文件]" => "",
                _ if resource_descriptor(raw_caption) => "",
                _ => raw_caption,
            }
        };
        let now = Instant::now();
        seen.retain(|_, at| now.saturating_duration_since(*at) < SEEN_TTL);
        if seen.contains_key(message_id) || waiting.iter().any(|w| w.message_id == message_id) {
            return;
        }
        if seen.len() >= MAX_SEEN {
            self.state.runtime_log.record(
                "feishu_message_skipped",
                json!({"reason": "dedup_capacity"}),
            );
            return;
        }
        seen.insert(message_id.to_owned(), now);
        let thread = event["thread_id"].as_str().filter(|t| id_ok(t, "omt_"));
        let root = event["root_id"].as_str().filter(|r| id_ok(r, "om_"));
        let in_thread = thread.is_some() || root.is_some();
        let source = format!(
            "飞书请求来源: {}",
            json!({
                "platform": "feishu",
                "bot": self.bot,
                "sender": {"open_id": sender, "name": self.allow_name.as_deref(), "type": "user"},
                "conversation": {"type": "p2p", "id": event["chat_id"].as_str().filter(|c| id_ok(c, "oc_")), "group_id": null, "group_name": null},
                "message": {"id": message_id, "thread_id": thread, "root_id": root, "parent_id": event["reply_to"].as_str().filter(|p| id_ok(p, "om_"))},
            })
        );
        if caption == "/status" {
            let busy = self.status_busy();
            let state = match busy {
                Some(true) => "忙碌",
                Some(false) => "空闲",
                None => "未知",
            };
            self.send(
                message_id,
                "status",
                format!("Agent {}：{state}", self.key.session),
                false,
                in_thread,
            );
            return;
        }
        if caption == "/outputs" {
            self.send(
                message_id,
                "outputs-disabled",
                "此连接不提供 /outputs；请查看原消息下的回复。".to_owned(),
                false,
                in_thread,
            );
            return;
        }
        // The receipt acknowledges the message, not its admission: it goes on
        // the original message before any decision below, like the manual
        // gateway, and a full slot set or a failed call never holds the
        // request up. The dedup table already covers redelivery.
        self.acknowledge(message_id);
        // Backpressure is decided before admission: the bounded follow set is
        // the only queue, and a message that finds it full is refused here.
        if waiting.len() >= MAX_WAITING_REPLIES {
            self.state
                .runtime_log
                .record("feishu_message_refused", json!({"reason": "wait_capacity"}));
            self.send(message_id, "busy", BUSY_REPLY.to_owned(), false, in_thread);
            return;
        }
        let text = if caption.is_empty() {
            source.clone()
        } else {
            format!("{source}\n\n{caption}")
        };
        let request_id = format!("feishu_{}", &message_id[3..]);
        let command = agent_api::managed_command_id(&self.scope, &request_id);
        let (incoming, notice) = match message_type {
            "text" => (Vec::new(), None),
            "image" | "file" => self.attachments(message_id, message_type, caption).await,
            // Any other media (audio, video, sticker, …) is answered with the
            // notice on its message and admitted as nothing: a source line
            // with no words would only spend a model call on an empty ask.
            _ => {
                self.send(
                    message_id,
                    "attachment",
                    UNSUPPORTED_ATTACHMENT.to_owned(),
                    false,
                    in_thread,
                );
                return;
            }
        };
        // An attachment that could not be taken, with no words of its own,
        // is the same case as an unsupported media type: the notice on its
        // message is the whole answer, and a source line with no ask is never
        // given to the model. A caption that survived is still the user's
        // request and is admitted on its own; a taken attachment (with or
        // without a caption) is admitted as before.
        if let Some(notice) = notice.filter(|_| incoming.is_empty() && caption.is_empty()) {
            self.send(
                message_id,
                "attachment",
                notice.to_owned(),
                false,
                in_thread,
            );
            return;
        }
        let permit = self.permit(incoming);
        let submitted =
            agent_api::submit_scoped(&self.state, &self.key.session, &command, text, &permit);
        match submitted.as_ref().map_err(String::as_str) {
            Ok(_) => waiting.push(Waiter {
                message_id: message_id.to_owned(),
                command,
                in_thread,
                cursor: 0,
                deadline: now + WAIT_TIMEOUT,
                admitted_at: now,
            }),
            Err("session_busy") => {
                self.send(
                    message_id,
                    "busy",
                    SESSION_BUSY_REPLY.to_owned(),
                    false,
                    in_thread,
                );
            }
            // The Host's answer to a duplicate or a revoked binding needs no
            // words of its own: the first copy is being answered, or the
            // connection the user revoked is gone.
            Err("external_request_already_admitted" | "external_access_disabled") => {}
            Err(reason) => {
                self.state
                    .runtime_log
                    .record("feishu_request_refused", json!({"reason": reason}));
                self.send(
                    message_id,
                    "err",
                    format!("⚠️ Timem 拒绝了请求（{reason}）。"),
                    false,
                    in_thread,
                );
            }
        }
        if let Some(notice) = notice {
            self.send(
                message_id,
                "attachment",
                notice.to_owned(),
                false,
                in_thread,
            );
        }
    }

    /// Whether the Agent is busy, as the HTTP status route would answer:
    /// `None` when the binding or the Agent is gone (404 there, "未知" here).
    fn status_busy(&self) -> Option<bool> {
        let epoch = *self.state.mem_epoch.read().ok()?;
        if epoch != self.epoch || !self.state.external_access.allows_key(&self.key, epoch) {
            return None;
        }
        let sessions = self.state.sessions.lock().ok()?;
        sessions.get(&self.key.session).map(agent_api::session_busy)
    }

    fn permit(&self, incoming: Vec<Incoming>) -> Access {
        let file_generation = self
            .state
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(&self.key.session)
                    .map(|s| s.file_generation.clone())
            })
            .unwrap_or_default();
        Access::for_binding(
            self.key.clone(),
            agent_core::session_store::FeishuBinding {
                profile: self.key.profile.clone(),
                app_id: Some(self.app_id.clone()),
            },
            self.scope.clone(),
            self.epoch,
            file_generation,
            incoming,
        )
    }

    /// The attachments of one image or file message, and the notice to send
    /// when they could not be taken. Two short-lived children per message:
    /// the key lookup, then the download into a private directory under a
    /// 2 MiB file-size limit. The Host's own staging rules decide what is
    /// admitted; the CLI bounds only what reaches the disk.
    async fn attachments(
        &self,
        message_id: &str,
        message_type: &str,
        caption: &str,
    ) -> (Vec<Incoming>, Option<&'static str>) {
        let mget = match lark(
            &self.state,
            &self.key.profile,
            &[
                "im",
                "+messages-mget",
                "--as",
                "bot",
                "--message-ids",
                message_id,
            ],
            None,
            MGET_TIMEOUT,
        )
        .await
        {
            Ok(value) => value,
            Err(code) => {
                self.state.runtime_log.record(
                    "feishu_attachment_failed",
                    json!({"stage": "lookup", "reason": code}),
                );
                return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT));
            }
        };
        let item = mget["data"]["items"][0]
            .as_object()
            .or_else(|| mget["data"].as_object());
        let Some(item) = item else {
            return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT));
        };
        let item = Value::Object(item.clone());
        let (file_key, media_type, name) = match message_type {
            "image" => match item["image_key"].as_str() {
                Some(key) => (
                    key.to_owned(),
                    "image/png".to_owned(),
                    "image.png".to_owned(),
                ),
                None => return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT)),
            },
            _ => {
                let Some(key) = item["file_key"].as_str() else {
                    return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT));
                };
                // Only TXT is staged in this version; a file by any other
                // name is refused before anything is downloaded.
                let name = item["file_name"].as_str().unwrap_or_default();
                if !name.to_ascii_lowercase().ends_with(".txt") {
                    return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT));
                }
                (key.to_owned(), "text/plain".to_owned(), name.to_owned())
            }
        };
        let dir = match DownloadDir::new() {
            Ok(dir) => dir,
            Err(_) => return (Vec::new(), Some(UNSUPPORTED_ATTACHMENT)),
        };
        let out = dir.path.join("item");
        let download = run_cli(
            &self.key.profile,
            &[
                "im",
                "+messages-resources-download",
                "--as",
                "bot",
                "--message-id",
                message_id,
                "--file-key",
                &file_key,
                "--type",
                if message_type == "image" {
                    "image"
                } else {
                    "file"
                },
                "--output",
                &out.display().to_string(),
            ],
            None,
            CLI_OUTPUT_LIMIT,
            DOWNLOAD_TIMEOUT,
            Some(MAX_ATTACHMENT_BYTES as u64),
        )
        .await;
        // The Host's own staging rule is applied before the bytes become a
        // permit: a file that `stage` would reject is refused here, so the
        // words of the message are still admitted and the user is told,
        // instead of `stage` refusing the whole request with its text.
        let taken = match download {
            Ok(finished) if finished.status.success() => match take_file(&out) {
                Ok(bytes) if agent_api::staging_accepts(&media_type, &name, &bytes) => Some(bytes),
                Ok(_) => None,
                Err(_) => None,
            },
            _ => None,
        };
        drop(dir);
        match taken {
            Some(data) => {
                use base64::Engine as _;
                let data_base64 = base64::engine::general_purpose::STANDARD.encode(&data);
                (
                    vec![Incoming {
                        name,
                        media_type,
                        data_base64,
                    }],
                    None,
                )
            }
            None => {
                self.state.runtime_log.record(
                    "feishu_attachment_failed",
                    json!({"stage": "download", "type": message_type, "caption_chars": caption.chars().count()}),
                );
                (Vec::new(), Some(UNSUPPORTED_ATTACHMENT))
            }
        }
    }
}

/// What one bounded read returned. `Overlong` is its own variant, not an
/// `io::Error`: the bound is the Host's decision, while `Err` is a real
/// I/O failure of the pipe, and the two are logged differently.
enum LineRead {
    /// The pipe closed and the buffer is empty.
    Eof,
    /// The buffer holds one line: newline-terminated, or the pipe's last
    /// bytes when it closed without a final newline (returned once, then
    /// `Eof`).
    Complete,
    /// The next chunk would push the line past `max`: nothing of that chunk
    /// was consumed, and the buffer keeps what fit before it.
    Overlong,
}

/// Read one line of at most `max` bytes **into** `buf`, like
/// `BufRead::read_until` but bounded before it reads: the buffer never
/// grows past `max`. Appends to `buf` and never clears it: a call cancelled
/// by the caller (the follow tick) keeps the partial line, and the next call
/// continues it. The caller clears the buffer once a line is complete.
async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<LineRead> {
    loop {
        let available = match reader.fill_buf().await {
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Complete
            });
        }
        let (taken, complete) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (&available[..=i], true),
            None => (available, false),
        };
        if buf.len() + taken.len() > max {
            return Ok(LineRead::Overlong);
        }
        buf.extend_from_slice(taken);
        let n = taken.len();
        reader.consume(n);
        if complete {
            return Ok(LineRead::Complete);
        }
    }
}

/// A private directory under the temp dir, created for one download and
/// removed with its contents when dropped, on every path.
struct DownloadDir {
    path: PathBuf,
}

impl DownloadDir {
    fn new() -> io::Result<Self> {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut bytes = [0u8; 8];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| io::Error::other("entropy_unavailable"))?;
        let path = std::env::temp_dir().join(format!(
            "{DOWNLOAD_DIR_PREFIX}{:016x}",
            u64::from_be_bytes(bytes)
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(Self { path })
    }
}

impl Drop for DownloadDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// The size check after the limit: the file is read only within the bound,
/// then removed before the bytes are returned.
fn take_file(path: &std::path::Path) -> io::Result<Vec<u8>> {
    let len = path.metadata()?.len();
    if len == 0 || len > MAX_ATTACHMENT_BYTES as u64 {
        let _ = std::fs::remove_file(path);
        return Err(io::Error::other("attachment_size"));
    }
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(len as usize);
    file.read_to_end(&mut bytes)?;
    drop(file);
    let _ = std::fs::remove_file(path);
    Ok(bytes)
}

struct Finished {
    status: std::process::ExitStatus,
    out: Vec<u8>,
}

/// Spawn one short-lived CLI child. `rlimit_fsize` bounds the bytes the child
/// may write to any file (the download path); the child is killed on drop,
/// inside its own process group, still in the Host's cgroup.
async fn run_cli(
    profile: &str,
    args: &[&str],
    stdin: Option<&[u8]>,
    limit: usize,
    budget: Duration,
    rlimit_fsize: Option<u64>,
) -> Result<Finished, &'static str> {
    let mut command = Command::new(feishu_process::cli_path());
    command.arg("--profile").arg(profile).args(args);
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(unix)]
    if let Some(bytes) = rlimit_fsize {
        // SAFETY: setrlimit touches only the child's own limits before
        // exec; no allocation, no lock, no async-signal-unsafe call.
        unsafe {
            command.pre_exec(move || {
                let limit = libc::rlimit {
                    rlim_cur: bytes as libc::rlim_t,
                    rlim_max: bytes as libc::rlim_t,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = rlimit_fsize;
    let mut child = command.spawn().map_err(|_| "feishu_cli_unavailable")?;
    // The stdin write, the stdout read and the wait share one budget: a
    // child that never reads its stdin, never exits, or writes forever is
    // killed by the same timeout, not only the reader.
    let input = child.stdin.take();
    let mut out = child.stdout.take().ok_or("feishu_cli_incompatible")?;
    let result = timeout(budget, async {
        if let Some(mut input) = input {
            let bytes = stdin.unwrap_or_default();
            input
                .write_all(bytes)
                .await
                .map_err(|_| "feishu_cli_incompatible")?;
            input
                .shutdown()
                .await
                .map_err(|_| "feishu_cli_incompatible")?;
        }
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = out
                .read(&mut chunk)
                .await
                .map_err(|_| "feishu_cli_incompatible")?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.len() > limit {
                return Err("feishu_cli_incompatible");
            }
        }
        let status = child.wait().await.map_err(|_| "feishu_cli_incompatible")?;
        Ok::<_, &'static str>(Finished { status, out: bytes })
    })
    .await;
    match result {
        Ok(Ok(finished)) => Ok(finished),
        Ok(Err(code)) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            Err(code)
        }
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            Err("feishu_cli_timeout")
        }
    }
}

/// One confirmed `lark-cli` call: a successful exit and an `ok` envelope.
async fn lark(
    state: &AppState,
    profile: &str,
    args: &[&str],
    stdin: Option<&[u8]>,
    budget: Duration,
) -> Result<Value, &'static str> {
    let finished = match run_cli(profile, args, stdin, CLI_OUTPUT_LIMIT, budget, None).await {
        Ok(finished) => finished,
        Err(reason) => {
            state.runtime_log.record(
                "feishu_cli_failed",
                json!({"reason": reason, "call": args.first().copied().unwrap_or("")}),
            );
            return Err(reason);
        }
    };
    if !finished.status.success() {
        return Err("feishu_cli_probe_failed");
    }
    let value: Value =
        serde_json::from_slice(&finished.out).map_err(|_| "feishu_cli_incompatible")?;
    if value["ok"] != true {
        return Err("feishu_cli_incompatible");
    }
    Ok(value)
}

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(limit - 1).collect();
    clipped.push('…');
    clipped
}

/// `prefix` followed by 1–80 identifier characters.
fn id_ok(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|tail| {
        !tail.is_empty()
            && tail.len() <= 80
            && tail
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    })
}

// The fixtures spawn a real `sh` CLI and observe its exit through Linux's
// `/proc`; both the fake and the observation are Linux-only.
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/unit/feishu_link_tests.rs"]
mod tests;
