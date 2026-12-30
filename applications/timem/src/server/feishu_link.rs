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
//! `external_access::retire_link` and records why — unless the connection
//! was running under the user's approval and may be restored in place
//! (`serve`): then the task starts the next child for the same binding
//! after a bounded backoff, proving identity, authorization and the row it
//! holds again, exactly as a first start does. A dropped row, a changed
//! identity or authorization, a MEM switch or a Host exit ends the task
//! for good; nothing here ever starts a connection the user did not have.
use super::{
    agent_api::{self, Access, Incoming},
    external_access::{self, Key},
    AppState,
};
use crate::server::feishu_process::{self, Identity};
use agent_core::session_store::{FeishuBinding, FeishuScope};
use ring::digest::{digest, SHA256};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io,
    path::Path,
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
    sync::{mpsc, Notify},
    task::JoinHandle,
    time::timeout,
};

const START_TIMEOUT: Duration = Duration::from_secs(12);
/// The wait before each in-place restore of a connection that ended on its
/// own. The list is the whole budget: a connection that is still down after
/// its last entry stays down as `feishu_gateway_exited`, as before, so a
/// child that keeps failing is not retried forever.
#[cfg(not(test))]
const RECONNECT_BACKOFF: [Duration; 8] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
    Duration::from_secs(60),
    Duration::from_secs(60),
];
/// Why a restore must not be retried: the identity or the authorization the
/// user approved no longer holds, or another consumer took the event
/// stream. Only the user can settle any of these, so the task ends.
const FINAL: [&str; 10] = [
    "feishu_profile_not_found",
    "feishu_profile_mismatch",
    "feishu_profile_not_authenticated",
    "feishu_profile_unverified",
    "feishu_bot_not_in_group",
    "feishu_group_invalid",
    "feishu_consumer_conflict",
    "feishu_subscription_unavailable",
    "feishu_cli_incompatible",
    "external_access_conflict",
];

fn final_reason(reason: &str) -> bool {
    FINAL.contains(&reason)
}
/// How long a restored child must serve before the connection counts as
/// stable again and the retry budget is reset. A child that is ready at
/// once and dies right after (a stream the CLI keeps dropping, or another
/// consumer winning the stream) spends one entry per death like any other
/// failure, so it can never be restarted endlessly.
#[cfg(not(test))]
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// The same two budgets under `cfg(test)`: the waits are short enough for
/// a test to see several attempts, and the stable bar is still far above
/// the backoff, so "a child that serves" and "a child that dies at once"
/// stay distinguishable.
#[cfg(test)]
const RECONNECT_BACKOFF: [Duration; 8] = [Duration::from_millis(100); 8];
#[cfg(test)]
const STABLE_AFTER: Duration = Duration::from_secs(2);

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
/// The attachment budget of one managed message, aligned with what the
/// Web UI accepts for one local message: at most four attachments, a
/// visual one at most 8 MiB, any one at most 20 MiB, and 20 MiB of raw
/// bytes for the whole message, counted while the downloads run.
const MAX_ATTACHMENTS: usize = 4;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
const MAX_MESSAGE_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// The visual channel's standing per-turn budget (`turn_image_parts`): an
/// image past it is kept as a file, never dropped.
const MAX_VISUAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_VISUAL_IMAGES: usize = 8;
const DOWNLOAD_DIR_PREFIX: &str = "timem-feishu-";
const UNSUPPORTED_ATTACHMENT: &str = "暂不支持该附件类型，请用文字。";
const STICKER_ATTACHMENT: &str = "表情贴纸无法作为附件读取，请用文字或图片。";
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
    audience: FeishuScope,
    /// The registration gate, as one atomic the task and the adoption both
    /// arbitrate on: `WAITING` until the adoption opens it or the task
    /// observes the child's stream ended, whichever comes first.
    ///
    /// - the adoption, under the table lock, moves WAITING → OPENED and
    ///   only then projects; finding ENDED, it refuses as
    ///   `feishu_gateway_exited` and projects nothing;
    /// - the task, seeing EOF, moves WAITING → ENDED and ends without
    ///   reading; finding OPENED, it keeps serving and `run_loop` retires
    ///   the row through the normal exit path.
    ///
    /// So a dead-before-adoption stream is never adopted, and an adopted
    /// stream that ends right after is retired like any other exit — never
    /// a dead row behind a success projection. A link dropped unopened (a
    /// refused adoption) aborts its task and kills the child as every
    /// dropped link does; no event is consumed while the binding cannot
    /// admit it, and none is lost to a dedup mark made before the gate.
    gate: Arc<AtomicU64>,
    /// Once serving, the same gate closes during an in-place restore and
    /// opens only when the verified replacement is installed.
    /// Wakes the task once the initial gate is open.
    registered: Option<tokio::sync::oneshot::Sender<()>>,
}

/// The gate's states (see `Link::gate`).
const GATE_WAITING: u64 = 0;
const GATE_ENDED: u64 = 1;
const GATE_OPENED: u64 = 2;
const GATE_DOWN: u64 = 3;

impl Link {
    /// Claim the registration gate from the adoption, which holds the
    /// table lock: `Ok` when the gate was waiting and is now claimed — the
    /// binding may be inserted and projected — and also when it was already
    /// open (a fixture link that never had a gate; nothing to do). `Err`
    /// when the task already saw the stream end: the adoption must refuse
    /// and publish nothing. Claiming only flips the atomic: the task is
    /// woken by `release` once the row is in the table, so it never serves
    /// before the binding that admits its events exists, and a claim that
    /// is not followed through (the link dropped) wakes nothing.
    pub(super) fn claim(&self) -> Result<(), &'static str> {
        match self.gate.compare_exchange(
            GATE_WAITING,
            GATE_OPENED,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Ok(()),
            // Already open (a stub that never waited): the same success.
            Err(GATE_OPENED) => Ok(()),
            Err(_) => Err("feishu_gateway_exited"),
        }
    }

    /// Wake the task whose gate was claimed: called after the binding is in
    /// the table. Idempotent (the sender is taken).
    pub(super) fn release(&mut self) {
        if let Some(open) = self.registered.take() {
            let _ = open.send(());
        }
    }

    /// Authoritative: the task is still serving, the child it reads has not
    /// exited, and its stream is not one the task saw ended before the gate.
    pub(super) fn is_running(&self) -> bool {
        !self.handle.is_finished()
            && matches!(
                self.gate.load(Ordering::Acquire),
                GATE_WAITING | GATE_OPENED
            )
            && self
                .child
                .lock()
                .map(|mut child| child.is_running())
                .unwrap_or(false)
    }

    pub(super) fn mark_down(&self) {
        self.gate.store(GATE_DOWN, Ordering::Release);
    }

    pub(super) fn audience(&self) -> &FeishuScope {
        &self.audience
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
            audience: FeishuScope::PrivateOnly,
            gate: Arc::new(AtomicU64::new(GATE_OPENED)),
            registered: None,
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

/// The prefix of the stderr line `lark-cli event consume <event>` prints
/// once it is subscribed; the whole line is compared exactly against
/// `ready_marker`, so a ready marker for another event key never passes.
const READY_PREFIX: &str = "[event] ready event_key=";

fn ready_marker(event: &str) -> String {
    format!("{READY_PREFIX}{event}")
}

/// One consumer child that printed its ready marker, with its pipes and
/// the identity the start proved.
struct Started {
    verified: Identity,
    child: feishu_process::Gateway,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    stderr: BufReader<tokio::process::ChildStderr>,
}

/// Resolve `identity` again, prove no other consumer holds the event
/// stream, spawn the consumer through `spawn_guarded` and wait for its
/// ready marker within the start budget; a child that prints none is killed
/// and reported as a start failure. A first start and an in-place restore
/// both come through here, so a restore proves exactly what a first start
/// proves. The command is built after the last await, and `spawn_guarded`
/// is what spawns it, under the caller's locks.
async fn spawn_ready(
    identity: &Identity,
    audience: &FeishuScope,
    spawn_guarded: impl FnOnce(&mut Command) -> Result<Child, &'static str>,
) -> Result<Started, &'static str> {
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
    // Every saved group, proven together from one fresh joined list: a
    // start (first or restore) never admits a group the bot has left.
    if !audience.groups().is_empty() {
        feishu_process::verify_groups(&verified, audience.groups())
            .await
            .map_err(<&'static str>::from)?;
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
        let expected = ready_marker(feishu_process::EVENT);
        loop {
            line.clear();
            // Bounded before it reads: a child that prints without a newline
            // cannot make the Host allocate past MAX_LINE.
            match read_bounded_line(&mut stderr, &mut line, MAX_LINE).await {
                Ok(LineRead::Complete) => {}
                Ok(LineRead::Eof | LineRead::Overlong) | Err(_) => return Err(false),
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            // Exactly the subscription this Host asked for. A ready marker
            // for another event key means the consumer is subscribed to
            // something this Agent does not serve: it ends the start at
            // once instead of waiting out the budget for a line that never
            // comes. Other lines are the CLI's diagnostics and are skipped.
            if text == expected {
                return Ok(());
            }
            if text.starts_with(READY_PREFIX) {
                return Err(true);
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
                // A subscription to another event is a CLI that no longer
                // serves the contract; name it apart from a child that
                // printed nothing usable.
                Ok(Err(true)) => "feishu_gateway_event_mismatch",
                _ => "feishu_gateway_start_failed",
            });
        }
    }
    Ok(Started {
        verified,
        child,
        stdin,
        stdout,
        stderr,
    })
}

/// Start the consumer for `identity` and its task. The caller lands the
/// link in the binding table (`external_access::adopt`); the task itself
/// never touches the table before its exit.
pub(super) async fn start(
    state: &AppState,
    identity: &Identity,
    session: &str,
    binding: FeishuBinding,
    scope: &str,
    epoch: u64,
    spawn_guarded: impl FnOnce(&mut Command) -> Result<Child, &'static str>,
) -> Result<Link, &'static str> {
    let app_id = binding.app_id.clone().ok_or("feishu_profile_unverified")?;
    let audience = binding.scope.clone();
    let Started {
        verified,
        child,
        stdin,
        stdout,
        stderr,
    } = spawn_ready(identity, &audience, spawn_guarded).await?;
    let id = NEXT_LINK_ID.fetch_add(1, Ordering::Relaxed);
    let child = Arc::new(Mutex::new(child));
    let (replies, queue) = mpsc::channel(REPLY_QUEUE);
    let reactions = Arc::new(tokio::sync::Semaphore::new(MAX_PENDING_REACTIONS));
    let (reaction_queue, reaction_rx) =
        mpsc::channel::<(String, tokio::sync::OwnedSemaphorePermit)>(MAX_PENDING_REACTIONS);
    // The registration gate: the task waits for it before its first read,
    // so an event the child delivers right after its ready marker is served
    // only once the binding can admit it (never refused and silently
    // dropped as "not a binding"). Dropped unopened, it ends the task.
    let (registered, registered_rx) = tokio::sync::oneshot::channel::<()>();
    let gate = Arc::new(AtomicU64::new(GATE_WAITING));
    let job = Job {
        gate: Arc::clone(&gate),
        state: state.clone(),
        key: Key::new(session, &verified.profile),
        app_id,
        binding,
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
        stdout: Some(BufReader::with_capacity(MAX_LINE, stdout)),
        stderr: Some(stderr),
        _stdin: stdin,
    };
    let handle = tokio::spawn(job.run(registered_rx, queue, reaction_rx));
    Ok(Link {
        child,
        handle,
        id,
        audience,
        gate,
        registered: Some(registered),
    })
}

/// One short-lived reply: the Feishu message it answers, the stable
/// idempotency key, the body, and whether it is markdown or goes to a thread.
struct ReplyJob {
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
    outbound: Outbound,
    mut queue: mpsc::Receiver<(String, tokio::sync::OwnedSemaphorePermit)>,
) {
    let mut in_flight = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            ready = queue.recv() => {
                let Some((message_id, permit)) = ready else { break };
                let outbound = outbound.clone();
                in_flight.spawn(async move {
                    let _permit = permit;
                    #[cfg(test)]
                    if let Some(release) = outbound.state.external_access.take_reaction_pause() {
                        let _ = release.await;
                    }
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
                    if let Err(reason) = lark(&outbound.state, &outbound.key.profile, &args,
                        None, REACTION_TIMEOUT, Some(&outbound)).await {
                        if reason == "external_access_disabled" { return; }
                        outbound.state.runtime_log.record(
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

/// Shared wake-up for the existing bounded reply and receipt lanes.
#[derive(Clone)]
struct Outbound {
    state: AppState,
    key: Key,
    epoch: u64,
    link_id: u64,
    restored: Arc<Notify>,
}

impl Outbound {
    async fn spawn(&self, command: &mut Command) -> Result<Child, &'static str> {
        loop {
            // Register before checking the row so a replacement that lands
            // during the check cannot leave this job asleep. The wake is
            // not authorization: spawn rechecks the exact row on each wake.
            let restored = self.restored.notified();
            tokio::pin!(restored);
            restored.as_mut().enable();
            match self.state.external_access.spawn_outbound(
                &self.key,
                self.epoch,
                self.link_id,
                command,
            ) {
                Err("feishu_gateway_restoring") => {
                    #[cfg(test)]
                    self.state.external_access.note_outbound_wait();
                    restored.await;
                }
                result => return result,
            }
        }
    }
}

/// Send replies one at a time. Temporary downtime waits before launching;
/// actual send failures are recorded, never retried. Revocation drops the
/// worker and any outstanding CLI (a send already made cannot be recalled).
async fn reply_worker(
    outbound: Outbound,
    mut queue: mpsc::Receiver<ReplyJob>,
    _replies: mpsc::Sender<ReplyJob>,
) {
    // Holding the sender too, so the queue closes only when this future
    // (and the Job that shares the sender) are both gone.
    let state = &outbound.state;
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
            state,
            &outbound.key.profile,
            &args,
            Some(job.text.as_bytes()),
            REPLY_TIMEOUT,
            Some(&outbound),
        )
        .await
        {
            if reason == "external_access_disabled" {
                break;
            }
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
    /// Shared with the task's `Link` (see `Link::gate`).
    gate: Arc<AtomicU64>,
    key: Key,
    app_id: String,
    binding: FeishuBinding,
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
    /// The child's stdout, buffered from the start: the registration gate
    /// peeks at it (`fill_buf`, never consuming), and `run_loop` then reads
    /// from the same reader, so a line delivered before the gate is served
    /// whole after it.
    stdout: Option<BufReader<tokio::process::ChildStdout>>,
    stderr: Option<BufReader<tokio::process::ChildStderr>>,
    /// Held open for the task's life: closing it is how lark-cli is told to
    /// end (the Host kills the process group instead, so this only matters
    /// for a child the Host cannot signal).
    _stdin: tokio::process::ChildStdin,
}

/// What the task sees when it peeks at the child's stream without reading.
#[derive(Clone, Copy)]
enum StreamPeek {
    /// The stream is open: bytes are waiting (left in the buffer for after
    /// the gate) or none have arrived yet (`fill_buf` does not tell which).
    Open,
    /// EOF or a read failure: the stream has ended.
    Ended,
}

impl Job {
    /// Peek at the child's stdout without consuming it: `fill_buf` returns
    /// the buffered slice without advancing the reader, so a line already
    /// delivered stays there for `run_loop`. Empty means EOF; an error means
    /// the stream cannot be read. Under the gate only; after it, `run_loop`
    /// owns the reader.
    async fn stdout_peek(&mut self) -> StreamPeek {
        let Some(stdout) = self.stdout.as_mut() else {
            return StreamPeek::Ended;
        };
        let peeked = stdout.fill_buf().await;
        // Empty means EOF; an error means the stream cannot be read.
        let ended = match &peeked {
            Ok(buf) => buf.is_empty(),
            Err(_) => true,
        };
        if ended {
            StreamPeek::Ended
        } else {
            StreamPeek::Open
        }
    }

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
        registered: tokio::sync::oneshot::Receiver<()>,
        queue: mpsc::Receiver<ReplyJob>,
        reaction_queue: mpsc::Receiver<(String, tokio::sync::OwnedSemaphorePermit)>,
    ) {
        // The registration gate comes first: no business event is consumed,
        // and no reply worker starts, until the binding is in the table. A
        // refused adoption drops the link, which aborts this task and kills
        // the child (the reason is reported by the adoption, not here). It
        // peeks at the child's stream once, without reading: an end seen
        // there (EOF, or a read failure) is recorded so the adoption refuses
        // a consumer whose stream ended before it — the process may still be
        // alive — and the task ends without reading. Data that is already
        // waiting stays in the reader's buffer, untouched, for after the gate.
        // One peek, not a poll: `fill_buf` returns the same waiting bytes
        // until they are consumed, so a loop around it would spin. A stream
        // with nothing waiting yet is watched only through the gate; one
        // that ends after this peek is caught by `run_loop` as before.
        // Both arms end in the same verdict — the wake-up's result — and
        // each awaits the receiver at most once. The peek arm arbitrates
        // with the adoption on one atomic when the stream ended: a gate
        // still waiting is ended here, and this start never became a
        // connection (the adoption, if it is still in flight, refuses on the
        // ENDED marker) — return. A gate already claimed (OPENED) means the
        // stream ended after a successful claim: the row may not be in the
        // table yet, so this task still waits for its wake-up, and
        // `run_loop` then retires the row it finds. A closed gate (the link
        // dropped, `registered` failed) is the refusal itself.
        let mut registered = registered;
        let opened = tokio::select! {
            opened = &mut registered => opened,
            peeked = self.stdout_peek() => {
                if matches!(peeked, StreamPeek::Ended)
                    && self
                        .gate
                        .compare_exchange(
                            GATE_WAITING,
                            GATE_ENDED,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                {
                    return;
                }
                // The stream is open (or ended after a claim): the task now
                // waits for its wake-up alone. Tests read this as the
                // bounded proof that bytes were seen and nothing consumed.
                #[cfg(test)]
                self.state.external_access.note_gate_wait();
                registered.await
            }
        };
        // Whether the gate woke this task first or the stream ended after a
        // claim, the row is in the table from here on: nothing is served
        // before the wake-up that follows the insert.
        if opened.is_err() {
            return;
        }
        // The reply worker runs inline beside the event loop, as a future
        // of this same task: there is no spawned handle to detach. Whichever
        // side ends first drops the other (a dropped future never resumes),
        // so a revoked binding — whose task is aborted — starts no reply CLI
        // afterwards, and a loop that ended on its own stops the worker
        // before the row is retired.
        let replies = self.replies.clone();
        let restored = Arc::new(Notify::new());
        let outbound = Outbound {
            state: self.state.clone(),
            key: self.key.clone(),
            epoch: self.epoch,
            link_id: self.link_id,
            restored: restored.clone(),
        };
        let mut reason = "feishu_gateway_exited";
        tokio::select! {
            _ = reply_worker(outbound.clone(), queue, replies) => {}
            _ = reaction_worker(outbound, reaction_queue) => {}
            r = self.serve(&restored) => reason = r,
        }
        drop(self.replies);
        drop(self.reaction_queue);
        drop(self.reactions);
        let state = self.state.clone();
        state
            .external_access
            .retire_link(&state, &self.key, self.epoch, self.link_id, reason);
    }

    /// The event loop across every child this task holds: one child's loop,
    /// then — while the user's approval of this exact binding still stands —
    /// the next child after a bounded backoff. The seen-event set and the
    /// followed requests live across the children, so an event the CLI
    /// delivers again after it reconnects is answered once, and a request
    /// admitted before the drop keeps being followed to its end. Returns
    /// why the connection is finally down.
    async fn serve(&mut self, restored: &Notify) -> &'static str {
        let mut seen: HashMap<String, Instant> = HashMap::new();
        let mut waiting: Vec<Waiter> = Vec::new();
        // Each failure (an exit, a refused restore) spends one entry. The
        // budget is reset only by a child that served `STABLE_AFTER`, so a
        // stream that keeps dropping cannot restart the connection forever.
        let mut attempt = 0usize;
        loop {
            let served = self.run_loop(&mut seen, &mut waiting).await;
            self.state
                .external_access
                .mark_link_down(&self.key, self.epoch, self.link_id);
            if served >= STABLE_AFTER {
                attempt = 0;
            }
            // The child's stream ended; the child itself may well be alive
            // (a CLI that lost its bus keeps running). Reap it before
            // anything else, so the row shows no running connection, the
            // next start finds no consumer of its own to conflict with,
            // and no second child is ever live at once.
            if !self.reap().await {
                self.state.runtime_log.record(
                    "feishu_gateway_retry_stopped",
                    json!({ "reason": "feishu_gateway_unreapable", "attempt": attempt }),
                );
                return "feishu_gateway_exited";
            }
            // The row shows the connection down from here until a
            // replacement is served: the panel must not read a restoring
            // connection as running.
            self.publish();
            // Tests may hold the restore here to interleave a removal or a
            // re-save (the hook is taken once, and is empty in production).
            #[cfg(test)]
            if let Some(mut release) = self.state.external_access.take_restore_pause() {
                release.recv().await;
            }
            if !self.approval_stands() {
                return "feishu_gateway_exited";
            }
            let reason = loop {
                if attempt >= RECONNECT_BACKOFF.len() {
                    break "feishu_reconnect_exhausted";
                }
                let backoff = RECONNECT_BACKOFF[attempt];
                attempt += 1;
                self.state.runtime_log.record(
                    "feishu_gateway_retry",
                    json!({
                        "reason": "feishu_gateway_exited",
                        "attempt": attempt,
                        "backoff_ms": backoff.as_millis() as u64,
                    }),
                );
                // The row keeps showing its exit while the restore is
                // pending: nothing claims a connection that is not up.
                self.wait(backoff).await;
                if !self.approval_stands() {
                    return "feishu_gateway_exited";
                }
                match self.restart().await {
                    Ok(()) => {
                        self.state
                            .runtime_log
                            .record("feishu_gateway_restored", json!({ "attempt": attempt }));
                        self.gate.store(GATE_OPENED, Ordering::Release);
                        self.publish();
                        restored.notify_waiters();
                        break "";
                    }
                    Err(reason) => {
                        self.state.runtime_log.record(
                            "feishu_gateway_retry_failed",
                            json!({ "reason": reason, "attempt": attempt }),
                        );
                        // Identity, authorization or the event stream:
                        // only the user can settle it.
                        if final_reason(reason) {
                            return reason;
                        }
                    }
                }
            };
            if !reason.is_empty() {
                self.state.runtime_log.record(
                    "feishu_gateway_retry_stopped",
                    json!({ "reason": reason, "attempt": attempt }),
                );
                return reason;
            }
            // The new child may deliver an event the old one delivered
            // just before it died; what the old one saw within the TTL is
            // still known, the rest is dropped so the set stays bounded.
            seen.retain(|_, seen_at| seen_at.elapsed() < SEEN_TTL);
        }
    }

    /// Wait `backoff` before the next restore attempt. Nothing is followed
    /// meanwhile: the profile's identity is not proven again until the
    /// replacement is up, and no reply goes out under an identity that
    /// may have changed. The followed requests keep their place and are
    /// read once the connection is back; the budget's waits alone sum to
    /// about three minutes, inside a request's wait and retention.
    async fn wait(&self, backoff: Duration) {
        tokio::time::sleep(backoff).await;
    }

    /// Kill the current child and wait until it is gone, so a restore
    /// never overlaps a live consumer of the same stream. The child's lock
    /// is taken for synchronous calls only: the binding table reads it.
    /// `false` when the leader outlived the start budget: a replacement
    /// must then not be started (it would find this consumer on the stream).
    async fn reap(&mut self) -> bool {
        let mut alive = {
            let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
            child.kill_and_report()
        };
        let mut waited = Duration::ZERO;
        while alive && waited < START_TIMEOUT {
            tokio::time::sleep(FOLLOW_SLICE).await;
            waited += FOLLOW_SLICE;
            alive = self
                .child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_running();
        }
        !alive
    }

    /// Republish the Agent's projection for this row (down while a restore
    /// is pending, up again once its replacement is served).
    fn publish(&self) {
        self.state
            .external_access
            .publish(&self.state, &self.key, self.epoch, self.link_id);
    }

    /// Whether the user's approval of this connection still stands: same
    /// epoch, the Agent still saves this binding with this App ID, the
    /// reconnect intent still kept, the row under this key still this
    /// link's. Read under the Host's lock order, for the decision only.
    fn approval_stands(&self) -> bool {
        self.state.external_access.restart_allowed(
            &self.state,
            &self.key,
            self.epoch,
            self.link_id,
            &self.app_id,
        )
    }

    /// Start the next child for this same binding and move the task onto
    /// it. Everything a first start proves is proved again: the identity
    /// the user approved, no other consumer on the stream, the ready
    /// marker. The spawn happens under the Host's locks after the last
    /// await, and the ready marker is awaited after that — so the gate is
    /// read once more under the same locks before the child is served: a
    /// delete, a MEM switch, a re-save or a user's explicit start that
    /// landed meanwhile ends the restore (the child is killed here, and
    /// nothing was ever published about it).
    async fn restart(&mut self) -> Result<(), &'static str> {
        let approved = Identity {
            profile: self.key.profile.clone(),
            app_id: self.app_id.clone(),
            user_open_id: self.allow.clone(),
            user_name: self.allow_name.clone(),
            bot_open_id: self.bot["open_id"]
                .as_str()
                .ok_or("feishu_profile_mismatch")?
                .to_owned(),
            bot_name: self.bot["name"].as_str().unwrap_or_default().to_owned(),
        };
        let state = self.state.clone();
        let key = self.key.clone();
        let epoch = self.epoch;
        let link_id = self.link_id;
        let app_id = self.app_id.clone();
        // The spawn happens under the Host's locks after the last await,
        // behind the same gate a first start passes plus the check that the
        // row is still this link's (so a user's explicit start that
        // replaced it is never doubled).
        let spawn_guarded =
            external_access::Runtime::spawn_replacement(&state, &key, epoch, link_id, &app_id);
        let Started {
            child,
            stdin,
            stdout,
            stderr,
            ..
        } = spawn_ready(&approved, &self.binding.scope, spawn_guarded).await?;
        let landed = state
            .external_access
            .restart_allowed(&state, &key, epoch, link_id, &app_id);
        if !landed {
            drop(child);
            return Err("external_access_conflict");
        }
        {
            let mut old = self.child.lock().map_err(|_| "feishu_gateway_exited")?;
            // The old child was reaped; dropping its handle kills nothing
            // live. The new one is what the task serves from now on.
            *old = child;
        }
        // Buffered like the first child's, for the same reader contract.
        self.stdout = Some(BufReader::with_capacity(MAX_LINE, stdout));
        self.stderr = Some(stderr);
        self._stdin = stdin;
        Ok(())
    }

    async fn run_loop(
        &mut self,
        seen: &mut HashMap<String, Instant>,
        waiting: &mut Vec<Waiter>,
    ) -> Duration {
        let since = Instant::now();
        // Buffered since `start`, so what the gate's peek left stays here.
        let mut stdout = self.stdout.take().expect("stdout is taken once");
        let mut stderr = BufReader::new(self.stderr.take().expect("stderr is taken once"));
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
                        self.handle(event, seen, waiting).await;
                    }
                }
                None => {}
            }
            if self.stopped() {
                break;
            }
            self.follow(waiting).await;
        }
        drain.abort();
        since.elapsed()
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
                    self.state
                        .agent_api
                        .follow(&waiter.command, waiter.cursor, self.link_id)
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
        if event["sender_type"] != "user" {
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
        let group = match event["chat_type"].as_str() {
            Some("p2p") => None,
            Some("group") if message_type == "text" => {
                // Exact-ID membership in the saved audience: a group the user
                // did not select, and a name that merely looks like one, are
                // not admitted. The chat ID is the event's own and is used
                // as it stands for the rest of this request.
                let Some(approved) = event["chat_id"].as_str().filter(|chat_id| {
                    agent_core::session_store::FeishuScope::valid_group_id(chat_id)
                        && self.binding.scope.contains_group(chat_id)
                }) else {
                    return;
                };
                let Some(text) =
                    group_words(&event, self.bot["open_id"].as_str().unwrap_or_default())
                else {
                    return;
                };
                Some((approved, text))
            }
            _ => return,
        };
        let raw_caption = group.map_or_else(
            || event["content"].as_str().unwrap_or_default().trim(),
            |(_, text)| text,
        );
        if message_type == "text" && (event["content"].as_str().is_none() || raw_caption.is_empty())
        {
            return;
        }
        // The words of the message, apart from its resources: a text message
        // is all words; an attachment message's content is a placeholder or
        // a resource descriptor, and only real words are a caption. A post
        // (rich text) keeps the text of its segments in order as the words.
        let caption: &str = if message_type == "text" {
            raw_caption
        } else {
            match raw_caption.to_ascii_lowercase().as_str() {
                "" | "[image]" | "[file]" | "[图片]" | "[文件]" => "",
                _ if resource_descriptor(raw_caption) => "",
                _ => raw_caption,
            }
        };
        // A post (rich text) keeps the text of its segments in order as its
        // words; its images and files are its resources.
        let post_words = (message_type == "post").then(|| post_text(raw_caption));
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
                "conversation": {"type": if group.is_some() { "group" } else { "p2p" }, "id": event["chat_id"].as_str().filter(|c| id_ok(c, "oc_")),
                    "group_id": group.map(|(id, _)| id), "group_name": group.and_then(|(id, _)| self.binding.name_of(id))},
                "message": {"id": message_id, "thread_id": thread, "root_id": root, "parent_id": event["reply_to"].as_str().filter(|p| id_ok(p, "om_"))},
            })
        );
        let words = post_words.as_deref().unwrap_or(caption);
        if words == "/status" {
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
        if words == "/outputs" {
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
        if group.is_none() {
            self.acknowledge(message_id);
        }
        // Backpressure is decided before admission: the bounded follow set is
        // the only queue, and a message that finds it full is refused here.
        if waiting.len() >= MAX_WAITING_REPLIES {
            self.state
                .runtime_log
                .record("feishu_message_refused", json!({"reason": "wait_capacity"}));
            if group.is_none() {
                self.send(message_id, "busy", BUSY_REPLY.to_owned(), false, in_thread);
            }
            return;
        }
        let request_id = format!("feishu_{}", &message_id[3..]);
        let command = agent_api::managed_command_id(&self.scope, &request_id);
        let (incoming, notice, looked_up_words) = match message_type {
            "text" => (Vec::new(), None, None),
            "image" | "file" | "audio" | "video" | "media" | "post" => {
                self.attachments(message_id, message_type, raw_caption)
                    .await
            }
            // Any other media (audio, video, sticker, …) is answered with the
            // notice on its message and admitted as nothing: a source line
            // with no words would only spend a model call on an empty ask.
            // A sticker has no downloadable resource and is not a file the
            // Agent could read; anything else the event stream may name is
            // not a resource this link knows how to take.
            "sticker" => {
                self.send(
                    message_id,
                    "attachment",
                    STICKER_ATTACHMENT.to_owned(),
                    false,
                    in_thread,
                );
                return;
            }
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
        let words = if words.trim().is_empty() {
            looked_up_words.as_deref().unwrap_or(words)
        } else {
            words
        };
        let text = if words.trim().is_empty() {
            source.clone()
        } else {
            format!("{source}\n\n{}", words.trim())
        };
        // Nothing could be taken and the message says nothing: the notice is
        // the whole answer. Resources that were taken, or words of the
        // message, are still the user's request and are admitted; the
        // notice for what failed goes on the message alongside.
        if incoming.is_empty() && words.trim().is_empty() {
            self.send(
                message_id,
                "attachment",
                notice.unwrap_or_else(|| UNSUPPORTED_ATTACHMENT.to_owned()),
                false,
                in_thread,
            );
            return;
        }
        let permit = self.permit(incoming);
        let submitted =
            agent_api::submit_scoped(&self.state, &self.key.session, &command, text, &permit);
        match submitted.as_ref().map_err(String::as_str) {
            Ok(_) => {
                if group.is_some() {
                    self.acknowledge(message_id);
                }
                waiting.push(Waiter {
                    message_id: message_id.to_owned(),
                    command,
                    in_thread,
                    cursor: 0,
                    deadline: now + WAIT_TIMEOUT,
                    admitted_at: now,
                });
            }
            // A group request is never answered with the refusal text (the
            // group sees nothing), so the code is the only evidence: name it.
            Err(reason) if group.is_some() => self
                .state
                .runtime_log
                .record("feishu_request_refused", json!({"reason": reason})),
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
            self.send(message_id, "attachment", notice, false, in_thread);
        }
    }

    /// Whether the Agent is busy, as the HTTP status route would answer:
    /// `None` when the binding or the Agent is gone (404 there, "未知" here).
    fn status_busy(&self) -> Option<bool> {
        let epoch = *self.state.mem_epoch.read().ok()?;
        if epoch != self.epoch
            || !self
                .state
                .external_access
                .allows_link(&self.key, epoch, self.link_id)
        {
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
            self.binding.clone(),
            self.link_id,
            self.scope.clone(),
            self.epoch,
            file_generation,
            incoming,
        )
    }

    /// The attachments of one image, file, audio, video, media or post
    /// message, and the notice to send for what could not be taken as asked.
    /// The event's own content names the resources first; the `mget`
    /// rendering of this very message is the fallback when it only carries a
    /// placeholder. Each resource is one download into a directory of its
    /// own, bounded while it runs by what is left of the message budget; the
    /// saved file is accepted only as a plain file directly inside that
    /// directory. A resource that fails leaves the others untouched, and
    /// every failure or downgrade is named in the notice, to the resource.
    async fn attachments(
        &self,
        message_id: &str,
        message_type: &str,
        raw_content: &str,
    ) -> (Vec<Incoming>, Option<String>, Option<String>) {
        let mut looked_up_words = None;
        let mut resources_full = event_resources(message_type, raw_content);
        if resources_full.is_empty() {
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
                None,
            )
            .await
            {
                Ok(value) => value,
                Err(code) => {
                    self.state.runtime_log.record(
                        "feishu_attachment_failed",
                        json!({"stage": "lookup", "reason": code}),
                    );
                    return (Vec::new(), Some(attachment_notice("lookup_failed")), None);
                }
            };
            let Some(message) = mget_message(&mget, message_id) else {
                self.state.runtime_log.record(
                    "feishu_attachment_failed",
                    json!({"stage": "lookup", "reason": "message_not_returned"}),
                );
                return (Vec::new(), Some(attachment_notice("lookup_failed")), None);
            };
            let rendered = message["content"].as_str().unwrap_or_default();
            if message_type == "post" {
                let mut words = String::new();
                let mut end = 0;
                resources_full = scan_rendered_resources(rendered, |start, next| {
                    words.push_str(&rendered[end..start]);
                    end = next;
                });
                words.push_str(&rendered[end..]);
                looked_up_words = Some(words.trim().to_owned());
            } else {
                resources_full = rendered_resources(rendered);
            }
            if resources_full.is_empty() {
                self.state.runtime_log.record(
                    "feishu_attachment_failed",
                    json!({"stage": "lookup", "reason": "no_resource"}),
                );
                return (
                    Vec::new(),
                    Some(attachment_notice("no_resource")),
                    looked_up_words,
                );
            }
        }
        let mut failures: Vec<(&str, &Resource)> = Vec::new();
        // More resources than one message may carry are named in the notice
        // rather than dropped silently; the first `MAX_ATTACHMENTS` are taken.
        let resources = &resources_full[..resources_full.len().min(MAX_ATTACHMENTS)];
        failures.extend(
            resources_full[MAX_ATTACHMENTS.min(resources_full.len())..]
                .iter()
                .map(|r| ("too_many_attachments", r)),
        );
        let mut taken = Vec::new();
        let mut downgraded = Vec::new();
        let mut visual_bytes = 0usize;
        let mut visual_count = 0usize;
        let mut budget = MAX_MESSAGE_ATTACHMENT_BYTES;
        let mut seen_keys = std::collections::BTreeSet::new();
        for resource in resources.iter() {
            if !seen_keys.insert(resource.key.as_str()) {
                continue;
            }
            let cap = MAX_ATTACHMENT_BYTES.min(budget);
            if cap == 0 {
                failures.push(("message_attachment_budget", resource));
                continue;
            }
            let Ok(dir) = DownloadDir::new() else {
                failures.push(("download_dir_failed", resource));
                continue;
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
                    &resource.key,
                    "--type",
                    resource.kind,
                    "--output",
                    &out.display().to_string(),
                ],
                None,
                CLI_OUTPUT_LIMIT,
                DOWNLOAD_TIMEOUT,
                Some(cap as u64),
                None,
            )
            .await;
            let finished = match download {
                Ok(finished) if finished.status.success() => finished,
                Ok(_) => {
                    failures.push(("download_failed", resource));
                    continue;
                }
                Err(reason) => {
                    failures.push((reason, resource));
                    continue;
                }
            };
            // The CLI may append the type's extension to the requested path
            // and names the result in its reply; that path is followed only
            // when it is a plain file directly inside this resource's own
            // directory, and the read is bounded by the cap, never by the
            // file's reported length.
            let bytes = match saved_file(&finished.out, &dir.path).and_then(|path| match path {
                Some(path) => read_bounded(&path, cap),
                None => Ok(None),
            }) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    failures.push(("download_no_file", resource));
                    continue;
                }
                Err(reason) => {
                    failures.push((reason, resource));
                    continue;
                }
            };
            budget = budget.saturating_sub(bytes.len());
            let Some((name, media_type)) =
                classify(resource.name.as_deref(), &resource.key, &bytes)
            else {
                failures.push(("not_the_named_image", resource));
                continue;
            };
            let mut as_file = false;
            if media_type.starts_with("image/") {
                // The visual channel has its own per-turn budget (what the
                // Web UI's `turn_image_parts` allows). An image past it, or
                // one whose bytes do not hold up as that image format, is
                // kept as a plain file instead of being dropped: its name
                // loses the image extension so no image part is made of it,
                // and the Agent can still open it from the upload directory.
                let within_visual = bytes.len() <= MAX_IMAGE_BYTES
                    && visual_bytes.saturating_add(bytes.len()) <= MAX_VISUAL_BYTES
                    && visual_count < MAX_VISUAL_IMAGES
                    && agent_api::visual_accepts(&name, &bytes);
                if within_visual {
                    visual_bytes += bytes.len();
                    visual_count += 1;
                } else {
                    as_file = true;
                }
            }
            let stem = Path::new(&name)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("attachment");
            let name = if as_file {
                format!("{stem}.image")
            } else {
                name
            };
            // A name the Host could not stage would refuse the whole
            // message at `stage`; it is refused here, per item, after the
            // name is final (a downgrade may have lengthened it).
            if name.contains(['/', '\\'])
                || name.chars().any(char::is_control)
                || name.chars().count() > 160
            {
                failures.push(("name_refused", resource));
                continue;
            }
            taken.push(Incoming {
                name,
                media_type: if as_file {
                    "application/octet-stream".to_owned()
                } else {
                    media_type
                },
                data_base64: {
                    use base64::Engine as _;
                    base64::engine::general_purpose::STANDARD.encode(&bytes)
                },
            });
            if as_file {
                downgraded.push(resource.label().to_owned());
            }
        }
        if !failures.is_empty() {
            self.state.runtime_log.record(
                "feishu_attachment_failed",
                json!({"stage": "download", "failures": failures.len(), "taken": taken.len()}),
            );
        }
        let mut notice = None;
        if !failures.is_empty() {
            notice = Some(attachment_failures_notice(&failures));
        }
        if !downgraded.is_empty() {
            let line = format!(
                "{} 超出单条消息的图片预算或未能通过图片校验，已作为文件保留，Agent 仍可读取。",
                downgraded.join("、")
            );
            notice = Some(match notice {
                Some(text) => format!("{text}\n{line}"),
                None => line,
            });
        }
        (taken, notice, looked_up_words)
    }
}

impl Resource {
    /// What the user called it, or its kind when the event named nothing.
    fn label(&self) -> String {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| match self.kind {
                "image" => "图片".to_owned(),
                _ => "文件".to_owned(),
            })
    }
}

/// The file the CLI saved for this resource: its reported `saved_path` when
/// that is a plain file directly inside the resource's own directory, else
/// the single plain file that directory holds. A link, a directory, a path
/// through `..` or anything outside is refused; the CLI's word is never
/// followed on its own.
fn saved_file(
    reply: &[u8],
    dir: &std::path::Path,
) -> Result<Option<std::path::PathBuf>, &'static str> {
    let direct = |path: &std::path::Path| -> bool {
        path.parent() == Some(dir)
            && std::fs::symlink_metadata(path)
                .map(|m| m.file_type().is_file())
                .unwrap_or(false)
    };
    if let Ok(value) = serde_json::from_slice::<Value>(reply) {
        if let Some(reported) = value["data"]["saved_path"]
            .as_str()
            .map(std::path::PathBuf::from)
        {
            if !direct(&reported) {
                return Err("download_path_refused");
            }
            return Ok(Some(reported));
        }
    }
    let entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|_| "download_no_file")?
        .flatten()
        .map(|e| e.path())
        .filter(|p| direct(p))
        .collect();
    Ok((entries.len() == 1).then(|| entries[0].clone()))
}

/// Read at most `cap` bytes of a plain file; one byte more is a refusal,
/// whatever the file's reported length says.
fn read_bounded(path: &std::path::Path, cap: usize) -> Result<Option<Vec<u8>>, &'static str> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|_| "download_no_file")?;
    let mut bytes = Vec::with_capacity(cap.min(1 << 20));
    let mut limited = (&mut file).take(cap as u64 + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|_| "download_no_file")?;
    if bytes.len() > cap {
        return Err("attachment_size");
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(bytes))
}

fn attachment_notice(reason: &str) -> String {
    format!("附件读取失败（{reason}），请重发或用文字说明。")
}

/// The notice for the resources that could not be taken, one line per
/// failed resource with the reason in the user's words and nothing of the
/// resource's key or the CLI's output.
fn attachment_failures_notice(failures: &[(&str, &Resource)]) -> String {
    let mut out = String::from("以下附件未能读取：");
    for (reason, resource) in failures {
        let why = match *reason {
            "too_many_attachments" => "超过单条消息附件数量上限",
            "message_attachment_budget" | "attachment_size" => "超过单条消息附件总大小限制",
            "not_the_named_image" => "文件内容与图片后缀不符",
            "name_refused" => "文件名无法作为附件名使用",
            "download_path_refused" => "下载结果不在预期位置",
            "download_no_file" | "download_dir_failed" => "下载未产生文件",
            _ => "下载失败",
        };
        out.push_str(&format!("\n- {}：{why}", resource.label()));
    }
    out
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
/// One resource of a message as the event stream names it: the kind the
/// download command takes (`image` or `file`), the resource key, and the
/// display name when the event carries one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resource {
    kind: &'static str,
    key: String,
    name: Option<String>,
}

/// The resources of a message, from the event's own content first (the raw
/// Feishu event names `image_key` / `file_key` directly; a post names each
/// embedded part in order), and from the `mget` rendering when the event
/// content is only a placeholder. A key is taken only as a key (letters,
/// digits, `_` and `-`), from the event as from the rendering. A rendering
/// is parsed for every
/// `![…](img_…)` and `<file key="…" name="…"/>` in place, so a rich text
/// keeps the order of its mixed parts; a folder is not a resource.
fn event_resources(message_type: &str, content: &str) -> Vec<Resource> {
    if let Ok(Value::String(raw)) = serde_json::from_str::<Value>(content) {
        return event_resources(message_type, &raw);
    }
    if let Ok(value) = serde_json::from_str::<Value>(content) {
        let mut found = Vec::new();
        match message_type {
            "image" => {
                if let Some(key) = value["image_key"].as_str().filter(|k| resource_key_ok(k)) {
                    found.push(Resource {
                        kind: "image",
                        key: key.to_owned(),
                        name: None,
                    });
                }
            }
            "file" | "audio" | "video" | "media" => {
                if let Some(key) = value["file_key"].as_str().filter(|k| resource_key_ok(k)) {
                    found.push(Resource {
                        kind: "file",
                        key: key.to_owned(),
                        name: value["file_name"].as_str().map(str::to_owned),
                    });
                }
            }
            "post" => {
                // A post is a titled rich text whose body is a list of
                // paragraphs, each a list of segments; an image segment
                // names an `image_key`, a file segment (or a media one) a
                // `file_key` with its `file_name`.
                for line in value["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array)
                    .flatten()
                {
                    let tag = line["tag"].as_str().unwrap_or_default();
                    match tag {
                        "img" => {
                            if let Some(key) =
                                line["image_key"].as_str().filter(|k| resource_key_ok(k))
                            {
                                found.push(Resource {
                                    kind: "image",
                                    key: key.to_owned(),
                                    name: None,
                                });
                            }
                        }
                        "file" | "media" => {
                            if let Some(key) =
                                line["file_key"].as_str().filter(|k| resource_key_ok(k))
                            {
                                found.push(Resource {
                                    kind: "file",
                                    key: key.to_owned(),
                                    name: line["file_name"].as_str().map(str::to_owned),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if message_type == "post" {
            for file in value["files"].as_array().into_iter().flatten() {
                if let Some(key) = file["file_key"].as_str().filter(|k| resource_key_ok(k)) {
                    if !found.iter().any(|r| r.key == key) {
                        found.push(Resource {
                            kind: "file",
                            key: key.to_owned(),
                            name: file["file_name"].as_str().map(str::to_owned),
                        });
                    }
                }
            }
        }
        return found;
    }
    rendered_resources(content)
}

/// The resources of an `mget` rendering: every `![alt](img_…)` image and
/// every `<file key="…" name="…"/>` in place, in the order they appear. The
/// rendering is the CLI's own text form, so the two shapes are scanned for
/// literally; nothing else in it names a resource.
fn rendered_resources(rendered: &str) -> Vec<Resource> {
    scan_rendered_resources(rendered, |_, _| {})
}

fn scan_rendered_resources(
    rendered: &str,
    mut resource_span: impl FnMut(usize, usize),
) -> Vec<Resource> {
    let mut found = Vec::new();
    let mut rest = rendered;
    let mut consumed = 0usize;
    loop {
        let image_at = rest.find("![");
        let file_at = rest.find("<file ");
        let (at, is_image) = match (image_at, file_at) {
            (None, None) => break,
            (Some(a), None) => (a, true),
            (None, Some(b)) => (b, false),
            (Some(a), Some(b)) if a < b => (a, true),
            (Some(_), Some(b)) => (b, false),
        };
        let (resource, width) = if is_image {
            let Some(close) = rest[at..].find(")") else {
                break;
            };
            let inner = &rest[at + 2..at + close];
            let Some((_, url)) = inner.rsplit_once("](") else {
                consumed += at + close + 1;
                rest = &rest[at + close + 1..];
                continue;
            };
            let url = url.trim();
            (
                url.strip_prefix("img_")
                    .filter(|k| resource_key_ok(k))
                    .map(|k| Resource {
                        kind: "image",
                        key: format!("img_{k}"),
                        name: None,
                    }),
                close + 1,
            )
        } else {
            let Some(close) = rest[at..].find("/>") else {
                break;
            };
            let tag = &rest[at..at + close];
            let key = tag
                .find("key=\"")
                .and_then(|i| tag[i + 5..].find('"').map(|j| &tag[i + 5..i + 5 + j]))
                .filter(|k| k.strip_prefix("file_").is_some_and(resource_key_ok))
                .map(str::to_owned);
            let name = tag
                .find("name=\"")
                .and_then(|i| tag[i + 6..].find('"').map(|j| &tag[i + 6..i + 6 + j]))
                .map(str::to_owned);
            (
                key.map(|key| Resource {
                    kind: "file",
                    key,
                    name,
                }),
                close + 2,
            )
        };
        let width = if width == 0 { 1 } else { width };
        if let Some(resource) = resource {
            resource_span(consumed + at, consumed + at + width);
            found.push(resource);
        }
        consumed += at + width;
        rest = &rendered[consumed.min(rendered.len())..];
    }
    // Same key twice in one rendering is one resource; the first position wins.
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|r| seen.insert(r.key.clone()));
    found
}

/// The words of a post (rich text) event: the text of its segments in
/// order, as the user wrote them. Images and files of the post are its
/// resources, not its words, and are not replaced by placeholders here: a
/// post with no words is a message of attachments only.
fn post_text(raw_content: &str) -> String {
    // A post's content is its JSON; a placeholder in its place (the event
    // names only the type, the rendering has the parts) has no words.
    let Ok(value) = serde_json::from_str::<Value>(raw_content) else {
        return match raw_content.trim().to_ascii_lowercase().as_str() {
            "" | "[post]" | "[rich text]" | "[富文本]" | "[图片]" | "[文件]" | "[image]"
            | "[file]" => String::new(),
            _ => raw_content.trim().to_owned(),
        };
    };
    if let Value::String(raw) = value {
        return post_text(&raw);
    }
    let mut lines = Vec::new();
    for paragraph in value["content"].as_array().into_iter().flatten() {
        let mut line = String::new();
        for segment in paragraph.as_array().into_iter().flatten() {
            match segment["tag"].as_str().unwrap_or_default() {
                "text" => line.push_str(segment["text"].as_str().unwrap_or_default()),
                "a" => {
                    line.push_str(segment["text"].as_str().unwrap_or_default());
                    if let Some(href) = segment["href"].as_str() {
                        line.push_str(&format!(" ({href})"));
                    }
                }
                "at" => line.push_str(segment["user_name"].as_str().unwrap_or_default()),
                _ => {}
            }
        }
        if !line.trim().is_empty() {
            lines.push(line);
        }
    }
    if let Some(title) = value["title"].as_str().filter(|t| !t.trim().is_empty()) {
        lines.insert(0, title.to_owned());
    }
    lines.join("\n")
}

/// A resource key as the CLI names it: a letter or digit first, then
/// letters, digits, `_` and `-`, at most 128 bytes; so a crafted event or
/// rendering cannot slip a path, a space or an option into the download
/// command.
fn resource_key_ok(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && key
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
}

/// The message of an `mget` reply that carries this very `message_id`, from
/// `data.messages[]`; never the first item, never one of `thread_replies`.
fn mget_message<'a>(mget: &'a Value, message_id: &str) -> Option<&'a Value> {
    mget["data"]["messages"]
        .as_array()?
        .iter()
        .find(|message| message["message_id"].as_str() == Some(message_id))
}

/// The media type of downloaded bytes, by magic number first and by the
/// display name's extension otherwise; `None` for an image name whose bytes
/// are not that image format (a renamed file must not reach the visual
/// channel). The returned name carries the extension of the real type.
fn classify(name_hint: Option<&str>, key: &str, data: &[u8]) -> Option<(String, String)> {
    let sniffed = match data {
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some(("image/png", "png")),
        [0xFF, 0xD8, 0xFF, ..] => Some(("image/jpeg", "jpg")),
        [b'G', b'I', b'F', b'8', ..] => Some(("image/gif", "gif")),
        [b'R', b'I', b'F', b'F', ..] if data.get(8..12) == Some(b"WEBP") => {
            Some(("image/webp", "webp"))
        }
        _ => None,
    };
    let stem = name_hint
        .map(Path::new)
        .and_then(Path::file_stem)
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            // The key is already a plain identifier (letters, digits, `_`
            // and `-`); it is the name, or its tail when it is so long
            // that the stem would crowd the extension.
            key.chars()
                .rev()
                .take(48)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        });
    if let Some((media_type, extension)) = sniffed {
        return Some((format!("{stem}.{extension}"), media_type.to_owned()));
    }
    // Not an image by magic number: a name that claims to be one is refused
    // before it could be presented as an image part.
    let name = name_hint.unwrap_or("");
    let lower = name.to_ascii_lowercase();
    if [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|e| lower.ends_with(e))
    {
        return None;
    }
    let media_type = match Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "log" | "csv" | "tsv") => "text/plain",
        Some("json") => "application/json",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("ppt") => "application/vnd.ms-powerpoint",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    };
    Some((
        if name.is_empty() {
            format!("{stem}.bin")
        } else {
            name.to_owned()
        },
        media_type.to_owned(),
    ))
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
    outbound: Option<&Outbound>,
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
    let mut child = match outbound {
        Some(outbound) => outbound.spawn(&mut command).await?,
        None => command.spawn().map_err(|_| "feishu_cli_unavailable")?,
    };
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
    outbound: Option<&Outbound>,
) -> Result<Value, &'static str> {
    let finished = match run_cli(
        profile,
        args,
        stdin,
        CLI_OUTPUT_LIMIT,
        budget,
        None,
        outbound,
    )
    .await
    {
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

/// The structured open ID grants access; rendered names and placeholder
/// keys only trim leading mentions for reading text and recognizing commands.
fn group_words<'a>(event: &'a Value, bot_open_id: &str) -> Option<&'a str> {
    if !id_ok(bot_open_id, "ou_") {
        return None;
    }
    let mentions = event["mentions"].as_array()?;
    if !mentions
        .iter()
        .any(|mention| mention["id"].as_str() == Some(bot_open_id))
    {
        return None;
    }
    let mut words = event["content"].as_str()?.trim();
    // The CLI converts @_user_N to @<name>. Do not use either as authority.
    // At most one removal per structured item; every removal shortens text.
    if mentions.len() > 100 {
        return None;
    }
    for _ in mentions {
        let mut remaining: Option<&str> = None;
        for mention in mentions {
            let by_key = mention["key"]
                .as_str()
                .filter(|k| {
                    k.starts_with("@_user_")
                        && k.len() > 7
                        && k[7..].bytes().all(|c| c.is_ascii_digit())
                })
                .and_then(|key| words.strip_prefix(key));
            let by_name = mention["name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .and_then(|name| words.strip_prefix('@')?.strip_prefix(name));
            for rest in [by_key, by_name].into_iter().flatten() {
                if (rest.is_empty()
                    || rest.starts_with(|c: char| {
                        c.is_whitespace() || matches!(c, ':' | '：' | ',' | '，' | '/')
                    }))
                    && remaining.is_none_or(|current| rest.len() < current.len())
                {
                    remaining = Some(rest);
                }
            }
        }
        let Some(rest) = remaining else {
            break;
        };
        words = rest.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, ':' | '：' | ',' | '，')
        });
    }
    let command = words.split_whitespace().next()?;
    if matches!(command, "/status" | "/outputs") {
        return None;
    }
    Some(words)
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
