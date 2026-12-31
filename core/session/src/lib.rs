pub mod choice;
pub mod message_queue;
pub mod skills;

use agent_core::{
    core_initialized_topic_event_with_worker, run_direct_resume_turn_with_model_client,
    run_direct_resume_turn_with_model_client_and_failover, run_session_turn_with_model_client,
    run_session_turn_with_model_client_and_failover, AgentCore, CoreGlobalWorkerStatus,
    CoreSessionWorkerIdentity, CoreSessionWorkerWorkspace, CoreTopicEvent, HostDecision,
    HostDecisionRequest, HttpModelClient, ModelClient, ModelServiceConfig, ResponseProtocolKind,
    RuntimeProfiler, TopicReply, TurnInput, TurnOutcome, TurnStopDetail, TurnStopSummary, TurnUi,
    UsageStats,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{
    self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError,
};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
pub use timem_ui_contract::commands::ToolGenRequest;
pub use timem_ui_contract::projections::{
    CoreSessionWorkerLifecycleState, CoreSessionWorkerStatus,
};

fn unix_timestamp_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Typed Agent compatibility API exposed through the Session boundary.
pub use agent_core as agent_api;

pub fn run_synchronous_turn(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    input: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
) -> TurnOutcome {
    agent_core::run_session_turn(core, config, input, ui, profiler)
}

pub fn resume_synchronous_turn(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    input: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
) -> TurnOutcome {
    agent_core::run_direct_resume_turn(core, config, input, ui, profiler)
}

pub fn resume_synchronous_turn_with_model_client(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    input: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_direct_resume_turn_with_model_client(core, config, input, ui, profiler, model_client)
}

pub fn run_synchronous_turn_with_model_client(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    input: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client(core, config, input, ui, profiler, model_client)
}

const TOOLGEN_CONTEXT_INSTRUCTIONS: &str =
    include_str!("../../../resources/toolgen/toolgen_context.md");
const TOOLGEN_XML_COMPLETION: &str =
    include_str!("../../../resources/protocol/xml/toolgen_retrospect.md");
const TOOLGEN_JSON_COMPLETION: &str =
    include_str!("../../../resources/protocol/json/toolgen_retrospect.md");

#[derive(Debug, Clone)]
pub struct CoreSessionWorkerConfig {
    pub identity: CoreSessionWorkerIdentity,
    pub workspace: CoreSessionWorkerWorkspace,
    pub assistant_speaker_name: Option<String>,
    pub continue_supplements_after_final_answer: bool,
    pub user_supplement_model_dispatch_timeout: Duration,
}

impl CoreSessionWorkerConfig {
    pub fn new(identity: CoreSessionWorkerIdentity, workspace: CoreSessionWorkerWorkspace) -> Self {
        Self {
            identity,
            workspace,
            assistant_speaker_name: None,
            continue_supplements_after_final_answer: true,
            user_supplement_model_dispatch_timeout:
                agent_core::USER_SUPPLEMENT_MODEL_DISPATCH_TIMEOUT,
        }
    }

    pub fn with_assistant_speaker_name(mut self, name: impl Into<String>) -> Self {
        self.assistant_speaker_name = Some(name.into());
        self
    }

    pub fn with_separate_turn_for_supplements_after_final_answer(mut self) -> Self {
        self.continue_supplements_after_final_answer = false;
        self
    }

    pub fn session_id(&self) -> &str {
        &self.identity.session_id
    }

    pub fn context_id(&self) -> &str {
        &self.identity.context_id
    }

    pub fn worker_id(&self) -> &str {
        &self.identity.worker_id
    }
}

#[derive(Debug, Default)]
struct WorkingWorkerCounts {
    total: usize,
    by_session: BTreeMap<String, usize>,
}

#[derive(Clone, Debug)]
pub struct CoreSessionWorkerRuntime {
    working_workers: Arc<Mutex<WorkingWorkerCounts>>,
}

impl CoreSessionWorkerRuntime {
    pub fn new() -> Self {
        Self {
            working_workers: Arc::new(Mutex::new(WorkingWorkerCounts::default())),
        }
    }

    pub fn working_worker_count(&self) -> usize {
        self.working_workers
            .lock()
            .map(|counts| counts.total)
            .unwrap_or(0)
    }

    fn worker_count_snapshot(&self, session_id: &str) -> (usize, usize) {
        self.working_workers
            .lock()
            .map(|counts| {
                (
                    counts.total,
                    counts.by_session.get(session_id).copied().unwrap_or(0),
                )
            })
            .unwrap_or((0, 0))
    }

    fn begin_worker_turn(&self, session_id: &str) -> WorkingWorkerGuard {
        let active = Arc::new(AtomicBool::new(true));
        if let Ok(mut counts) = self.working_workers.lock() {
            counts.total = counts.total.saturating_add(1);
            *counts.by_session.entry(session_id.to_string()).or_insert(0) += 1;
        }
        WorkingWorkerGuard {
            working_workers: Arc::clone(&self.working_workers),
            session_id: session_id.to_string(),
            active,
        }
    }

    fn finish_worker_turn_if_active(
        &self,
        session_id: &str,
        active: &Arc<AtomicBool>,
    ) -> (usize, usize) {
        if active.swap(false, Ordering::SeqCst) {
            decrement_working_count(&self.working_workers, session_id)
        } else {
            self.worker_count_snapshot(session_id)
        }
    }

    fn model_response_global_status(
        &self,
        session_id: &str,
        continue_work: bool,
        active: Option<&Arc<AtomicBool>>,
    ) -> CoreGlobalWorkerStatus {
        let (global_count, session_count) = if continue_work {
            self.worker_count_snapshot(session_id)
        } else if let Some(active) = active {
            self.finish_worker_turn_if_active(session_id, active)
        } else {
            self.worker_count_snapshot(session_id)
        };
        CoreGlobalWorkerStatus::with_session_working_worker_count(global_count, session_count)
    }

    fn enrich_topic_events(
        &self,
        session_id: &str,
        events: Vec<CoreTopicEvent>,
        active: Option<&Arc<AtomicBool>>,
    ) -> Vec<CoreTopicEvent> {
        events
            .into_iter()
            .map(|event| {
                let Some(model_response) = event.as_model_response() else {
                    return event;
                };
                event.with_global_worker_status(self.model_response_global_status(
                    session_id,
                    model_response.continue_work,
                    active,
                ))
            })
            .collect()
    }
}

impl Default for CoreSessionWorkerRuntime {
    fn default() -> Self {
        Self::new()
    }
}

struct WorkingWorkerGuard {
    working_workers: Arc<Mutex<WorkingWorkerCounts>>,
    session_id: String,
    active: Arc<AtomicBool>,
}

fn decrement_working_count(
    counts: &Arc<Mutex<WorkingWorkerCounts>>,
    session_id: &str,
) -> (usize, usize) {
    let Ok(mut counts) = counts.lock() else {
        return (0, 0);
    };
    counts.total = counts.total.saturating_sub(1);
    let remaining = counts
        .by_session
        .get_mut(session_id)
        .map(|count| {
            *count = count.saturating_sub(1);
            *count
        })
        .unwrap_or(0);
    if remaining == 0 {
        counts.by_session.remove(session_id);
    }
    (counts.total, remaining)
}

impl WorkingWorkerGuard {
    fn active_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }
}

impl Drop for WorkingWorkerGuard {
    fn drop(&mut self) {
        if self.active.swap(false, Ordering::SeqCst) {
            decrement_working_count(&self.working_workers, &self.session_id);
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum CoreSessionWorkerEvent {
    /// The worker has dequeued the durable Host intent. This is deliberately
    /// separate from the Host successfully writing the user entry: only this
    /// event permits the Host to terminally acknowledge delivery to Core.
    CommandAccepted {
        command_id: String,
    },
    /// Core has entered turn execution and now owns live working state.
    /// Hosts must not infer this state from history or command enqueueing.
    TurnStarted {
        command_id: Option<String>,
        /// Core's authoritative turn identity (`TurnToken.turn_id`) for a
        /// normal Turn; the Host-registered pending turn id for a zero-work
        /// cancellation (Core allocates no token there). Empty only when the
        /// Host supplied none (tests): the Host then fails closed.
        turn_id: String,
    },
    /// Complete Core-owned lifecycle projection. Hosts may cache and deliver it,
    /// but must not rewrite it from worker/topic arrival order.
    TurnProjection(agent_core::TurnProjection),
    Topics(Vec<CoreTopicEvent>),
    /// Private capability call. Never serialized into the public event stream.
    EndpointCommand {
        /// Present only while this Worker has an open Core Turn.
        turn_id: Option<String>,
        command: agent_core::endpoint::Command,
        reply: mpsc::SyncSender<Result<serde_json::Value, String>>,
        expires: Instant,
        cancelled: Arc<AtomicBool>,
    },
    CapabilityProbePersistence {
        identity: agent_core::CapabilityProbeIdentity,
        record: Option<agent_core::PersistedCapabilityProbe>,
    },
    NativeCompactionObservationPersistence {
        endpoint_id: String,
        observation: Option<agent_core::NativeCompactionObservation>,
    },
    ModelRequest {
        round: u32,
        emitted_at_ms: u128,
        prompt: String,
        interaction_profile: Option<agent_core::InteractionProfile>,
        interaction_request: Option<Box<agent_core::ModelInteractionRequest>>,
        api_payload: Option<Box<serde_json::Value>>,
    },
    ReasoningUpgrade(agent_core::model_requirements::ReasoningUpgrade),
    ModelRequestCompleted {
        round: u32,
        latency: Duration,
        ttft: Option<Duration>,
    },
    ModelResponseParsed {
        tool_count: usize,
    },
    ModelResponse {
        round: u32,
        usage: UsageStats,
        content: String,
        reasoning: String,
        reasoning_truncated: bool,
        tool_calls: Vec<agent_core::NativeToolCall>,
        truncated: bool,
        runtime_phase: Option<String>,
        /// Prompt composition measured for the request that produced this
        /// response (UI estimate only; compaction never reads it).
        composition: Option<agent_core::PromptCompositionBreakdown>,
    },
    ModelRetry {
        attempt: u32,
        max_attempts: u32,
        delay: Duration,
        error: String,
    },
    ModelError {
        error: String,
    },
    /// The transport watchdog declared the worker's model transport wedged
    /// (no progress for the whole inactivity budget while inside
    /// `execute`). Typed diagnosis, delivered on this worker's channel like
    /// `ModelError`; the wedged turn itself cannot be interrupted from here.
    ModelWatchdog {
        report: agent_core::ModelWatchdogReport,
    },
    UnconsumedSupplements {
        supplements: Vec<UnconsumedSupplement>,
    },
    TurnFinished {
        /// Same identity as this Turn's `TurnStarted`/`TurnProjection`.
        turn_id: String,
        outcome: TurnOutcome,
    },
    WorkerStopped,
}

enum CoreSessionWorkerCommand {
    RunTurn {
        input: String,
        additional_context: Option<String>,
        command_id: Option<String>,
        initial_supplements: Vec<QueuedSupplement>,
        direct_resume: bool,
        /// True when the Host produced this input itself (mailbox delivery,
        /// timer fire, queued interruption) instead of the user typing it.
        system_input: bool,
        cancel_generation: u64,
        turn_images: Vec<agent_core::ModelImagePart>,
        /// The Host's pending turn id for this command. Echoed only on a
        /// zero-work cancellation's `TurnStarted`/`TurnFinished`; a normal
        /// Turn always reports Core's own `TurnToken.turn_id` instead.
        host_turn_id: Option<String>,
    },
    RunToolGen {
        request: ToolGenRequest,
        command_id: Option<String>,
        cancel_generation: u64,
        host_turn_id: Option<String>,
    },
    Rename {
        display_name: String,
        assistant_speaker_name: Option<String>,
    },
    ChangeCwd {
        current_dir: PathBuf,
        result_tx: Sender<Result<PathBuf, String>>,
    },
    RuntimeConfigUpdated,
    MaxRoundsUpdated,
    ModelToolResultBytesUpdated,
    UpdateApiKey {
        api_key: String,
    },
    UpdateHttpHeaders {
        http_headers: BTreeMap<String, String>,
    },
    UpdateRequestFields {
        request_fields: BTreeMap<String, serde_json::Value>,
    },
    UpdateModelHttpTransport {
        options: agent_core::ModelHttpTransportOptions,
    },
    ModelServiceRouteUpdated,
    UpdateMcp {
        base_capabilities: agent_core::capability::CapabilityRegistry,
        runtime: agent_core::mcp::McpRuntime,
        servers: Vec<agent_core::mcp::McpServerConfig>,
        tools: Vec<agent_core::mcp::McpTool>,
        instructions: BTreeMap<String, String>,
    },
    /// Host-initiated export of the worker dynamic prompt context. The
    /// worker answers on result_tx, which also acts as a barrier: the Host
    /// must not persist the snapshot before the worker has gone idle.
    ExportContext {
        result_tx: Sender<Result<agent_core::DynamicContextSnapshot, String>>,
    },
    /// Drops the dynamic prompt context so the next turn starts from the
    /// tool-owned system prompt only, mirroring a fresh runtime restart.
    ClearContext,
    /// Restores a persisted dynamic prompt context snapshot into the worker.
    ImportContext {
        snapshot: agent_core::DynamicContextSnapshot,
    },
    /// Re-projects the Host-owned authoritative timer set (timers.json)
    /// into the worker's Core state. Silent by design: the Host already
    /// published the authoritative change, so no topic echo is emitted.
    TimerSync {
        timers: Vec<agent_core::TimerSpec>,
    },
    /// Projects the Host-owned mailbox address into Core. Core restates it
    /// only after a compaction or clear, so this is not prompt noise.
    MailboxNameUpdated {
        name: Option<String>,
    },
    /// Projects the Host-owned session work file path (Timem.md) into Core.
    /// Core restates it after a compaction or clear for the same reason.
    SessionWorkFileUpdated {
        path: Option<String>,
    },
    /// Projects the Host-owned team roster into the `resident_team` delta.
    /// Core re-renders it on every request, so roster changes need no
    /// synthetic message and are not exported with the context.
    SessionTeamUpdated {
        team: Option<String>,
        membership: Option<agent_core::TeamMembership>,
    },
    /// A Host-authored fact for the next model request that must not start a
    /// Turn by itself (silent team mail). Core presents it once.
    RuntimeNoteQueued {
        note: String,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnconsumedSupplement {
    #[serde(default)]
    pub manual_context_compress: bool,
    /// Keeps the runtime origin across a Host handoff so a replayed
    /// supplement still renders as a runtime observation.
    #[serde(default)]
    pub system_input: bool,
    /// External request origin preserved across a Host handoff so a replayed
    /// request still renders as a runtime observation, never as user text.
    /// Carries the requester's id so a structured reply can still be routed.
    #[serde(default)]
    pub external_request_id: Option<String>,
    pub text: String,
    pub additional_context: Option<String>,
    pub command_id: Option<String>,
    /// The typed mail receipt of a mailbox delivery still queued at the turn
    /// boundary. The Host re-submits the supplement as its own Turn and
    /// renders this card on it; absent on every non-mail and older item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_card: Option<agent_core::session_store::StoredMailCard>,
}

impl From<QueuedSupplement> for UnconsumedSupplement {
    fn from(supplement: QueuedSupplement) -> Self {
        Self {
            text: supplement.text,
            additional_context: supplement.additional_context,
            command_id: supplement.command_id,
            manual_context_compress: supplement.manual_context_compress,
            system_input: supplement.system_input,
            external_request_id: supplement.external_request_id,
            mail_card: supplement.mail_card,
        }
    }
}

#[derive(Default)]
struct SupplementMailbox {
    // Coalescing state, separate from the input queue and never handed off.
    resident_work_refresh: Option<String>,
    live_mcp: LiveMcpRefresh,
    accepting: bool,
    queue: Vec<QueuedSupplement>,
}

/// One complete snapshot, never a work item or a notification for wait_event.
#[derive(Default)]
struct LiveMcpRefresh {
    turn_id: Option<String>,
    pending: Option<agent_core::mcp::PreparedMcpUpdate>,
}

impl LiveMcpRefresh {
    fn set_turn(&mut self, turn_id: Option<&str>) {
        if self.turn_id.as_deref() != turn_id {
            self.pending = None;
            self.turn_id = turn_id.map(str::to_owned);
        }
    }
}

impl SupplementMailbox {
    /// Read-only membership check: is there a queued input the next request
    /// boundary will apply? The NeedModel drain takes the WHOLE queue under
    /// this lock, so anything still queued was admitted after the last
    /// request's input capture and has never been seen by the model — no
    /// clock comparison is needed (and none would be exact: two samples can
    /// read equal). Revoked inputs are dropped at drain and manual
    /// compaction never becomes an input, so neither counts. Nothing is
    /// taken, acked or reordered.
    fn has_pending_input(&self) -> bool {
        self.queue
            .iter()
            .any(QueuedSupplement::has_pending_prompt_input)
    }
}

/// One latched notification per wait, not an input queue. The slot lock
/// serializes publication, delivery and close; the mailbox owns inputs.
#[derive(Default)]
struct WaitEventSlot {
    active: Option<ActiveWait>,
    #[cfg(test)]
    job_attempt: Option<Sender<WakeOutcome>>,
}

struct ActiveWait {
    tx: SyncSender<()>,
    signaled: bool,
}

#[cfg(test)]
thread_local! {
    static SUPPLEMENT_PRE_PUSH_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static WAIT_AFTER_PROBE_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WakeOutcome {
    Signaled,
    AlreadySignaled,
    NotWaiting,
}

impl WaitEventSlot {
    fn deliver(&mut self) -> WakeOutcome {
        use WakeOutcome as O;
        let Some(active) = &mut self.active else {
            return O::NotWaiting;
        };
        if active.signaled {
            return O::AlreadySignaled;
        }
        match active.tx.try_send(()) {
            Ok(()) => {
                active.signaled = true;
                O::Signaled
            }
            Err(TrySendError::Full(_)) => O::AlreadySignaled,
            Err(TrySendError::Disconnected(_)) => O::NotWaiting,
        }
    }
}

/// A manual compaction request should not wait behind long local work as
/// long as a normal supplement: 10s is enough for a user-visible hint.
const MANUAL_CONTEXT_COMPRESS_DISPATCH_TIMEOUT: Duration = Duration::from_secs(10);
/// A connected client paints the SVG in the background and answers within this
/// bound; otherwise the static validation stands and the worker continues.
const RENDER_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

struct QueuedSupplement {
    text: String,
    additional_context: Option<String>,
    /// Images attached to a mid-turn user supplement; Core anchors them to the
    /// user block this supplement renders into.
    images: Vec<agent_core::ModelImagePart>,
    command_id: Option<String>,
    /// Runtime-triggered message (mailbox/timer/interruption) instead of a
    /// user-typed supplement.
    system_input: bool,
    /// External request (Agent API / chat gateway) accepted while the turn
    /// was busy. Rides the supplement shuttle for ordering and dispatch
    /// deadline, but keeps its own origin (the requester's id) so the Host
    /// can resolve its reply.
    external_request_id: Option<String>,
    /// Host-owned one-way revocation for this external request. The Host
    /// creates one token per request and revokes by setting it; Core Session
    /// only reads it when the item leaves the queue (drain or Host handoff),
    /// rolls back the command-id reservation and skips the item. There is no
    /// revocation history, table or batch: the token dies with the item.
    revoked: Option<agent_core::ExternalRequestRevocation>,
    /// The Host's typed mail receipt for one mailbox delivery. Core only
    /// carries it: a still-queued mail handed back to the Host at a turn
    /// boundary keeps its card so the replayed entry renders the same route
    /// as the original delivery. Never inferred from the text.
    mail_card: Option<agent_core::session_store::StoredMailCard>,
    queued_at: Instant,
    /// Manual context-compression request normalized onto the supplement
    /// shuttle: it rides the dispatch timeout to force the next model
    /// dispatch, then flips the manual compact flag instead of becoming
    /// prompt text.
    manual_context_compress: bool,
}

impl QueuedSupplement {
    fn has_pending_prompt_input(&self) -> bool {
        !self.manual_context_compress
            && agent_core::host::user_supplement_prompt_text(&self.text).is_some()
            && !self
                .revoked
                .as_ref()
                .is_some_and(|token| token.is_revoked())
    }
}

enum PendingRuntimeUpdate {
    Config {
        field: agent_core::RuntimeConfigField,
        value: String,
    },
    OpenAiCompatible {
        key: String,
        value: String,
    },
    MaxRounds(u32),
    UserSystemPrompt(String),
    TeamSystemPrompt(String),
    RoleSystemPrompt(String),
    ExternalReplyGuidance(agent_core::ExternalReplyGuidance),
    ModelToolResultBytes(usize),
    ContextCompressThresholdPercent(u8),
}

#[derive(Default)]
struct ModelRouteSlot {
    route: Option<(ModelServiceConfig, Vec<ModelServiceConfig>)>,
    notified: bool,
}

const CORE_COMMAND_ID_CAPACITY: usize = 1_024;

#[derive(Default)]
struct CoreCommandIdTracker {
    pending: BTreeSet<String>,
    recent_accepted: BTreeSet<String>,
    recent_order: VecDeque<String>,
}

impl CoreCommandIdTracker {
    fn contains(&self, command_id: &str) -> bool {
        self.pending.contains(command_id) || self.recent_accepted.contains(command_id)
    }

    fn reserve(&mut self, command_id: String) -> Result<bool, String> {
        if self.contains(&command_id) {
            return Ok(false);
        }
        if self.pending.len() >= CORE_COMMAND_ID_CAPACITY {
            return Err("core_command_pending_capacity_exhausted".to_string());
        }
        self.pending.insert(command_id);
        Ok(true)
    }

    fn accept(&mut self, command_id: &str) {
        self.pending.remove(command_id);
        if self.recent_accepted.insert(command_id.to_string()) {
            self.recent_order.push_back(command_id.to_string());
        }
        while self.recent_accepted.len() > CORE_COMMAND_ID_CAPACITY {
            let Some(oldest) = self.recent_order.pop_front() else {
                break;
            };
            self.recent_accepted.remove(&oldest);
        }
    }

    fn rollback(&mut self, command_id: &str) {
        self.pending.remove(command_id);
    }
}

/// Closes the supplement mailbox and turns everything still queued into
/// Host-owned handoff items: revoked external requests roll their command id
/// back, accepted ones publish acceptance, and a pending manual context
/// compress coalesces into one marker. Shared by the finishing turn
/// (`close_supplements_for_host_handoff`) and by cancellation
/// (`signal_turn_cancel`), which must return queued supplements to the Host
/// at once while the worker thread may still be stuck in a model request.
fn close_supplements_for_host_handoff_into(
    supplement_mailbox: &Arc<Mutex<SupplementMailbox>>,
    command_ids: &Arc<Mutex<CoreCommandIdTracker>>,
    event_tx: &Sender<CoreSessionWorkerEvent>,
    manual_compact_requested: &AtomicBool,
) -> Vec<UnconsumedSupplement> {
    let queued = supplement_mailbox
        .lock()
        .map(|mut mailbox| {
            mailbox.accepting = false;
            mailbox.resident_work_refresh = None;
            mailbox.live_mcp.set_turn(None);
            std::mem::take(&mut mailbox.queue)
        })
        .unwrap_or_default();
    let mut supplements = Vec::new();
    let mut compact = manual_compact_requested.swap(false, Ordering::SeqCst);
    for queued in queued {
        if queued
            .revoked
            .as_ref()
            .is_some_and(|token| token.is_revoked())
        {
            if let Some(command_id) = queued.command_id.as_deref() {
                if let Ok(mut command_ids) = command_ids.lock() {
                    command_ids.rollback(command_id);
                }
            }
            continue;
        }
        if let Some(command_id) = queued.command_id.as_ref() {
            publish_command_accepted(event_tx, command_ids, command_id.clone());
        }
        if queued.manual_context_compress {
            compact = true;
            continue;
        }
        supplements.push(UnconsumedSupplement::from(queued));
    }
    if compact {
        supplements.push(UnconsumedSupplement {
            text: String::new(),
            additional_context: None,
            command_id: None,
            manual_context_compress: true,
            system_input: false,
            external_request_id: None,
            mail_card: None,
        });
    }
    supplements
}

fn publish_command_accepted(
    event_tx: &Sender<CoreSessionWorkerEvent>,
    command_ids: &Arc<Mutex<CoreCommandIdTracker>>,
    command_id: String,
) {
    if let Ok(mut command_ids) = command_ids.lock() {
        command_ids.accept(&command_id);
    }
    let _ = event_tx.send(CoreSessionWorkerEvent::CommandAccepted { command_id });
}

#[derive(Clone)]
pub struct CoreSessionWorkerHandle {
    command_tx: Sender<CoreSessionWorkerCommand>,
    /// Event channel clone: cancellation hands queued supplements back to the
    /// Host immediately, even while the worker thread is still inside a model
    /// request that ignores the cancel signal.
    event_tx: Sender<CoreSessionWorkerEvent>,
    supplement_mailbox: Arc<Mutex<SupplementMailbox>>,
    wait_event_slot: Arc<Mutex<WaitEventSlot>>,
    command_ids: Arc<Mutex<CoreCommandIdTracker>>,
    cancel_requested: Arc<AtomicBool>,
    manual_compact_requested: Arc<AtomicBool>,
    cancel_generation: Arc<AtomicU64>,
    shutdown_requested: Arc<AtomicBool>,
    reply_tx: Sender<TopicReply>,
    pending_runtime_updates: Arc<Mutex<Vec<PendingRuntimeUpdate>>>,
    model_route_slot: Arc<Mutex<ModelRouteSlot>>,
    background_cancel: Arc<dyn Fn() + Send + Sync>,
}

impl CoreSessionWorkerHandle {
    pub fn run_turn(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_with_command_id(input, additional_context, None)
    }

    pub fn resume_turn_directly(&self, additional_context: Option<String>) -> Result<(), String> {
        self.resume_turn_directly_with_command_id(additional_context, None)
    }

    pub fn resume_turn_directly_with_command_id(
        &self,
        additional_context: Option<String>,
        command_id: Option<String>,
    ) -> Result<(), String> {
        self.resume_turn_directly_with_command_id_and_host_turn_id(
            additional_context,
            command_id,
            None,
        )
    }

    /// `resume_turn_directly_with_command_id` naming the Host's pending turn
    /// id (see `run_turn_with_command_id_images_and_host_turn_id`).
    pub fn resume_turn_directly_with_command_id_and_host_turn_id(
        &self,
        additional_context: Option<String>,
        command_id: Option<String>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            String::new(),
            additional_context,
            command_id,
            Vec::new(),
            true,
            false,
            Vec::new(),
            &[],
            false,
            host_turn_id,
        )
    }

    pub fn run_turn_with_command_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_with_command_id_and_images(input, additional_context, command_id, Vec::new())
    }

    /// Start a turn whose model requests also carry the given images (already
    /// validated and base64-encoded by the Host). The images stay attached to
    /// every round of this turn and are dropped when the turn ends.
    pub fn run_turn_with_command_id_and_images(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        images: Vec<agent_core::ModelImagePart>,
    ) -> Result<(), String> {
        self.run_turn_with_command_id_images_and_host_turn_id(
            input,
            additional_context,
            command_id,
            images,
            None,
        )
    }

    /// `run_turn_with_command_id_and_images` plus the Host's pending turn
    /// id. Core reports it back only on a zero-work cancellation; a normal
    /// Turn's events carry Core's own `TurnToken.turn_id`.
    pub fn run_turn_with_command_id_images_and_host_turn_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        images: Vec<agent_core::ModelImagePart>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_host_turn_id(
            input,
            additional_context,
            command_id,
            Vec::new(),
            images,
            host_turn_id,
        )
    }

    /// Batch form of `run_turn_with_command_id_images_and_host_turn_id` for
    /// the Host's unconsumed-supplement handoff.
    pub fn run_turn_batch_with_supplements_images_and_host_turn_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        images: Vec<agent_core::ModelImagePart>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            input,
            additional_context,
            command_id,
            supplements,
            false,
            false,
            images,
            &[],
            false,
            host_turn_id,
        )
    }

    fn run_turn_batch_with_supplements_kind_and_host_turn_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        turn_images: Vec<agent_core::ModelImagePart>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            input,
            additional_context,
            command_id,
            supplements,
            false,
            false,
            turn_images,
            &[],
            false,
            host_turn_id,
        )
    }

    pub fn run_turn_batch_with_command_ids(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(String, Option<String>)>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements(
            input,
            additional_context,
            command_id,
            supplements
                .into_iter()
                .map(|(text, command_id)| (agent_core::UserSupplement::from(text), command_id))
                .collect(),
        )
    }

    pub fn run_turn_batch_with_supplements(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind(
            input,
            additional_context,
            command_id,
            supplements,
            false,
            false,
            Vec::new(),
        )
    }

    /// Starts a user turn that also carries initial supplements and turn
    /// images. Used when a Host handoff mixes unconsumed local input (kept as
    /// the turn input and images) with external requests (carried as initial
    /// supplements so their keys are answerable from the first request).
    pub fn run_turn_batch_with_supplements_and_images(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        images: Vec<agent_core::ModelImagePart>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind(
            input,
            additional_context,
            command_id,
            supplements,
            false,
            false,
            images,
        )
    }

    /// `run_turn_batch_with_supplements_and_images` for a mixed Host handoff
    /// whose external requests carry Host-owned revocation tokens (looked up
    /// by `external_request_id`). Local input and images are unaffected.
    #[allow(clippy::too_many_arguments)]
    pub fn run_turn_batch_with_supplements_images_and_revocation_tokens(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        images: Vec<agent_core::ModelImagePart>,
        revocation_tokens: &[(String, agent_core::ExternalRequestRevocation)],
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_images_and_revocation_tokens_and_host_turn_id(
            input,
            additional_context,
            command_id,
            supplements,
            images,
            revocation_tokens,
            None,
        )
    }

    /// `run_turn_batch_with_supplements_images_and_revocation_tokens` naming
    /// the Host's pending turn id (see
    /// `run_turn_with_command_id_images_and_host_turn_id`).
    #[allow(clippy::too_many_arguments)]
    pub fn run_turn_batch_with_supplements_images_and_revocation_tokens_and_host_turn_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        images: Vec<agent_core::ModelImagePart>,
        revocation_tokens: &[(String, agent_core::ExternalRequestRevocation)],
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            input,
            additional_context,
            command_id,
            supplements,
            false,
            false,
            images,
            revocation_tokens,
            true,
            host_turn_id,
        )
    }

    /// Starts a Turn scoped to one or more external requests the Host admitted
    /// while the Agent was idle. The Turn's own input is a runtime observation
    /// (never a user question) and each request rides as an initial supplement
    /// carrying its Host-issued key, so the key is answerable from the first
    /// model request without a second supplement. The Turn's `final_answer`
    /// belongs to nobody: replies leave only through `external_reply`.
    pub fn run_external_request_turn(
        &self,
        requests: Vec<(agent_core::UserSupplement, Option<String>)>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind(
            agent_core::EXTERNAL_REQUEST_TURN_INPUT.to_string(),
            None,
            None,
            requests,
            false,
            true,
            Vec::new(),
        )
    }

    /// `run_external_request_turn` whose external requests carry Host-owned
    /// revocation tokens, looked up by request key (`external_request_id`).
    /// A token set before the worker takes the initial batch makes that
    /// request skipped (command-id reservation rolled back) exactly like a
    /// busy one: the Host revokes by setting its token, never by searching
    /// the queue.
    pub fn run_external_request_turn_with_revocation_tokens(
        &self,
        requests: Vec<(agent_core::UserSupplement, Option<String>)>,
        revocation_tokens: &[(String, agent_core::ExternalRequestRevocation)],
    ) -> Result<(), String> {
        self.run_external_request_turn_with_revocation_tokens_and_host_turn_id(
            requests,
            revocation_tokens,
            None,
        )
    }

    /// `run_external_request_turn_with_revocation_tokens` naming the Host's
    /// pending turn id (see `run_turn_with_command_id_images_and_host_turn_id`).
    pub fn run_external_request_turn_with_revocation_tokens_and_host_turn_id(
        &self,
        requests: Vec<(agent_core::UserSupplement, Option<String>)>,
        revocation_tokens: &[(String, agent_core::ExternalRequestRevocation)],
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            agent_core::EXTERNAL_REQUEST_TURN_INPUT.to_string(),
            None,
            None,
            requests,
            false,
            true,
            Vec::new(),
            revocation_tokens,
            true,
            host_turn_id,
        )
    }

    /// Starts a Turn whose input the Host generated itself (mailbox delivery,
    /// timer fire, queued interruption): Core renders it as a runtime
    /// observation instead of a user question.
    pub fn run_system_turn_with_command_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
    ) -> Result<(), String> {
        self.run_system_turn_with_command_id_and_host_turn_id(
            input,
            additional_context,
            command_id,
            None,
        )
    }

    /// `run_system_turn_with_command_id` naming the Host's pending turn id
    /// (see `run_turn_with_command_id_images_and_host_turn_id`).
    pub fn run_system_turn_with_command_id_and_host_turn_id(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            input,
            additional_context,
            command_id,
            Vec::new(),
            false,
            true,
            Vec::new(),
            &[],
            false,
            host_turn_id,
        )
    }

    fn run_turn_batch_with_supplements_kind(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        direct_resume: bool,
        system_input: bool,
        turn_images: Vec<agent_core::ModelImagePart>,
    ) -> Result<(), String> {
        self.run_turn_batch_with_supplements_kind_and_tokens(
            input,
            additional_context,
            command_id,
            supplements,
            direct_resume,
            system_input,
            turn_images,
            &[],
            false,
            None,
        )
    }

    /// `require_tokens` is set only by the revocable entries: there every
    /// external request must be bound to a token (fail closed). The legacy
    /// entries pass `false` and keep their contract: no token, never skipped.
    #[allow(clippy::too_many_arguments)]
    fn run_turn_batch_with_supplements_kind_and_tokens(
        &self,
        input: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        supplements: Vec<(agent_core::UserSupplement, Option<String>)>,
        direct_resume: bool,
        system_input: bool,
        turn_images: Vec<agent_core::ModelImagePart>,
        revocation_tokens: &[(String, agent_core::ExternalRequestRevocation)],
        require_tokens: bool,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        if require_tokens {
            if let Some(key) = supplements.iter().find_map(|(supplement, _)| {
                supplement.external_request_id.as_deref().filter(|key| {
                    !revocation_tokens
                        .iter()
                        .any(|(token_key, _)| token_key == key)
                })
            }) {
                return Err(format!("external_request_revocation_token_missing:{key}"));
            }
        }
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        let mut batch_command_ids = command_id.iter().cloned().collect::<Vec<_>>();
        batch_command_ids.extend(
            supplements
                .iter()
                .filter_map(|(_, command_id)| command_id.clone()),
        );
        let unique_ids = batch_command_ids.iter().cloned().collect::<BTreeSet<_>>();
        if unique_ids.len() != batch_command_ids.len() {
            return Err("core_command_batch_duplicate_id".to_string());
        }
        {
            let mut command_ids = self
                .command_ids
                .lock()
                .map_err(|_| "core_command_dedup_poisoned".to_string())?;
            if command_id
                .as_ref()
                .is_some_and(|command_id| command_ids.contains(command_id))
            {
                return Ok(());
            }
            if batch_command_ids.iter().any(|id| command_ids.contains(id)) {
                return Err("core_command_batch_id_conflict".to_string());
            }
            let mut reserved = Vec::new();
            for command_id in &batch_command_ids {
                match command_ids.reserve(command_id.clone()) {
                    Ok(true) => reserved.push(command_id.clone()),
                    Ok(false) => unreachable!("prechecked command id conflict"),
                    Err(error) => {
                        for command_id in reserved {
                            command_ids.rollback(&command_id);
                        }
                        return Err(error);
                    }
                }
            }
        }
        let cancel_generation = self.cancel_generation.load(Ordering::SeqCst);
        self.open_supplement_mailbox();
        let result = self
            .command_tx
            .send(CoreSessionWorkerCommand::RunTurn {
                input: input.into(),
                additional_context,
                command_id: command_id.clone(),
                initial_supplements: supplements
                    .into_iter()
                    .map(|(supplement, command_id)| QueuedSupplement {
                        revoked: supplement.external_request_id.as_deref().and_then(|key| {
                            revocation_tokens
                                .iter()
                                .find(|(token_key, _)| token_key == key)
                                .map(|(_, token)| token.clone())
                        }),
                        text: supplement.text,
                        additional_context: supplement.additional_context,
                        // The Host validated and encoded the images; an idle
                        // external request arrives with them attached exactly
                        // like a mid-turn supplement, and Core anchors them to
                        // the request's own external runtime observation delta
                        // (never to a user block).
                        images: supplement.images,
                        command_id,
                        system_input: supplement.system_input,
                        external_request_id: supplement.external_request_id,
                        mail_card: None,
                        queued_at: Instant::now(),
                        manual_context_compress: false,
                    })
                    .collect(),
                direct_resume,
                system_input,
                cancel_generation,
                turn_images,
                host_turn_id,
            })
            .map_err(|_| "core_session_worker_stopped".to_string());
        if result.is_err() {
            self.close_supplement_mailbox();
            if let Ok(mut command_ids) = self.command_ids.lock() {
                for command_id in &batch_command_ids {
                    command_ids.rollback(command_id);
                }
            }
        }
        result
    }

    pub fn run_toolgen(&self, request: ToolGenRequest) -> Result<(), String> {
        self.run_toolgen_with_command_id(request, None)
    }

    /// `run_toolgen_with_command_id` naming the Host's pending turn id, so a
    /// zero-work cancellation can report that id back to the Host.
    pub fn run_toolgen_with_command_id_and_host_turn_id(
        &self,
        request: ToolGenRequest,
        command_id: Option<String>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        self.run_toolgen_with_command_ids(request, command_id, host_turn_id)
    }

    pub fn run_toolgen_with_command_id(
        &self,
        request: ToolGenRequest,
        command_id: Option<String>,
    ) -> Result<(), String> {
        self.run_toolgen_with_command_ids(request, command_id, None)
    }

    fn run_toolgen_with_command_ids(
        &self,
        request: ToolGenRequest,
        command_id: Option<String>,
        host_turn_id: Option<String>,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        if let Some(command_id) = command_id.as_ref() {
            let mut command_ids = self
                .command_ids
                .lock()
                .map_err(|_| "core_command_dedup_poisoned".to_string())?;
            if !command_ids.reserve(command_id.clone())? {
                return Ok(());
            }
        }
        let cancel_generation = self.cancel_generation.load(Ordering::SeqCst);
        self.open_supplement_mailbox();
        let result = self
            .command_tx
            .send(CoreSessionWorkerCommand::RunToolGen {
                request,
                command_id: command_id.clone(),
                cancel_generation,
                host_turn_id,
            })
            .map_err(|_| "core_session_worker_stopped".to_string());
        if result.is_err() {
            self.close_supplement_mailbox();
            if let Some(command_id) = command_id.as_ref() {
                if let Ok(mut command_ids) = self.command_ids.lock() {
                    command_ids.rollback(command_id);
                }
            }
        }
        result
    }

    /// Whether a `wait_event` call is currently blocking this worker.
    pub fn wait_event_active(&self) -> bool {
        self.wait_event_slot
            .lock()
            .map(|slot| slot.active.is_some())
            .unwrap_or(false)
    }

    pub fn try_add_user_supplement(&self, supplement: impl Into<String>) -> bool {
        self.supplement_mailbox
            .lock()
            .map(|mut mailbox| {
                if !mailbox.accepting {
                    return false;
                }
                mailbox.queue.push(QueuedSupplement {
                    text: supplement.into(),
                    additional_context: None,
                    images: Vec::new(),
                    command_id: None,
                    system_input: false,
                    external_request_id: None,
                    revoked: None,
                    mail_card: None,
                    queued_at: Instant::now(),
                    manual_context_compress: false,
                });
                true
            })
            .unwrap_or(false)
    }

    /// Runs the Host's durable append while holding the supplement boundary.
    /// This prevents Core from closing the mailbox between Host persistence and
    /// enqueue, without making Core depend on the Host's storage implementation.
    pub fn try_add_user_supplement_after<F>(
        &self,
        supplement: impl Into<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        let mut mailbox = self
            .supplement_mailbox
            .lock()
            .map_err(|_| "supplement_mailbox_poisoned".to_string())?;
        if !mailbox.accepting {
            return Ok(false);
        }
        before_enqueue()?;
        mailbox.queue.push(QueuedSupplement {
            text: supplement.into(),
            additional_context: None,
            images: Vec::new(),
            command_id: None,
            system_input: false,
            external_request_id: None,
            revoked: None,
            mail_card: None,
            queued_at: Instant::now(),
            manual_context_compress: false,
        });
        Ok(true)
    }

    pub fn try_add_user_supplement_with_command_id_after<F>(
        &self,
        supplement: impl Into<String>,
        command_id: Option<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.try_add_user_supplement_with_context_and_command_id_after(
            supplement,
            None,
            command_id,
            before_enqueue,
        )
    }

    pub fn try_add_user_supplement_with_context_and_command_id_after<F>(
        &self,
        supplement: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.try_add_user_supplement_with_context_images_and_command_id_after(
            supplement,
            additional_context,
            Vec::new(),
            command_id,
            before_enqueue,
        )
    }

    /// User supplement carrying images (screenshots sent while the model was
    /// working). The images reach the model as image parts anchored to this
    /// supplement's own user block; the text and context ride as before.
    pub fn try_add_user_supplement_with_context_images_and_command_id_after<F>(
        &self,
        supplement: impl Into<String>,
        additional_context: Option<String>,
        images: Vec<agent_core::ModelImagePart>,
        command_id: Option<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.enqueue_supplement_with_context_and_command_id_after(
            supplement,
            additional_context,
            images,
            command_id,
            false,
            None,
            None,
            None,
            before_enqueue,
        )
    }

    /// External request (Agent API / chat gateway) accepted while the turn is
    /// busy. The Host has already decided admission; Core only queues it on the
    /// supplement shuttle under its own origin so it rides the same dispatch
    /// deadline as user supplements and keeps its `command_id` for reply lookup.
    /// `Ok(false)` means the mailbox is closed (turn finishing): the Host must
    /// resubmit it as a new turn instead of claiming it was appended.
    pub fn try_add_external_request_with_command_id_after<F>(
        &self,
        request_id: impl Into<String>,
        text: impl Into<String>,
        command_id: Option<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.enqueue_supplement_with_context_and_command_id_after(
            text,
            None,
            Vec::new(),
            command_id,
            false,
            Some(request_id.into()),
            None,
            None,
            before_enqueue,
        )
    }

    /// Busy external request with its Host-owned revocation token (and the
    /// unified context/images parameters every admission path shares). The
    /// token travels with the queue item; setting it later skips the item at
    /// drain (or Host handoff) and rolls back its command-id reservation.
    #[allow(clippy::too_many_arguments)]
    pub fn try_add_external_request_with_images_context_command_id_and_revocation_after<F>(
        &self,
        request_id: impl Into<String>,
        text: impl Into<String>,
        additional_context: Option<String>,
        images: Vec<agent_core::ModelImagePart>,
        command_id: Option<String>,
        revoked: agent_core::ExternalRequestRevocation,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.enqueue_supplement_with_context_and_command_id_after(
            text,
            additional_context,
            images,
            command_id,
            false,
            Some(request_id.into()),
            Some(revoked),
            None,
            before_enqueue,
        )
    }

    /// Runtime-triggered supplement (mailbox delivery, timer, interruption).
    /// It rides the same shuttle as user input so ordering and command-id
    /// dedup are unchanged, but Core renders it as a runtime observation.
    pub fn try_add_system_supplement_with_context_and_command_id_after<F>(
        &self,
        supplement: impl Into<String>,
        additional_context: Option<String>,
        command_id: Option<String>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.enqueue_supplement_with_context_and_command_id_after(
            supplement,
            additional_context,
            Vec::new(),
            command_id,
            true,
            None,
            None,
            None,
            before_enqueue,
        )
    }

    /// One mailbox delivery that joined a busy Turn. Same shuttle, same
    /// runtime origin and wake as any system supplement; the card is the
    /// Host's typed receipt, carried untouched so a handoff at the turn
    /// boundary can render the same route as the original delivery.
    pub fn try_add_mailbox_supplement_after<F>(
        &self,
        supplement: impl Into<String>,
        additional_context: Option<String>,
        mail_card: agent_core::session_store::StoredMailCard,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.enqueue_supplement_with_context_and_command_id_after(
            supplement,
            additional_context,
            Vec::new(),
            None,
            true,
            None,
            None,
            Some(mail_card),
            before_enqueue,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_supplement_with_context_and_command_id_after<F>(
        &self,
        supplement: impl Into<String>,
        additional_context: Option<String>,
        images: Vec<agent_core::ModelImagePart>,
        command_id: Option<String>,
        system_input: bool,
        external_request_id: Option<String>,
        revoked: Option<agent_core::ExternalRequestRevocation>,
        mail_card: Option<agent_core::session_store::StoredMailCard>,
        before_enqueue: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        // Signal-on-deliver: while a `wait_event` is blocking this worker,
        // plain runtime input (user text, mail prompts, timer prompts) wakes
        // it with a body-free signal; the input itself is still queued and
        // applied by the next request boundary like any other input.
        //
        // ONE mailbox critical section, the parent's extent: closed check →
        // command-id reserve → Host durable append → push → (optional) wake.
        // Admission and the old Turn's mailbox closure are serialized at
        // this boundary, and so are admission and a wait's registration
        // (`wait_for_wake` takes the same lock, then the slot). Two valid
        // orders, each with its own effects:
        //   admit → close: the callback ran, the record is queued, the
        //     existing handoff owns whatever is still pending at closure;
        //   close → admit: no old-Turn callback runs, the reserved id goes
        //     back, `Ok(false)` sends the caller down its normal path.
        // Either order appends before it notifies: the wake is delivered
        // only after the push, inside the same section, so a waiter that
        // returns on it always finds the record queued for its next drain.
        // When no wait is armed (or already signaled) the wake is a no-op
        // and the queued record is simply applied at the next boundary.
        let supplement = supplement.into();
        let mut mailbox = self
            .supplement_mailbox
            .lock()
            .map_err(|_| "supplement_mailbox_poisoned".to_string())?;
        if !mailbox.accepting {
            return Ok(false);
        }
        if let Some(command_id) = command_id.as_ref() {
            let mut command_ids = self
                .command_ids
                .lock()
                .map_err(|_| "core_command_dedup_poisoned".to_string())?;
            if !command_ids.reserve(command_id.clone())? {
                return Ok(true);
            }
        }
        // A closed-mailbox check before the persistence callback needs no
        // separate step: closure can only happen while another thread holds
        // this lock, i.e. never while the callback runs. After a closure
        // that raced ahead of this section, the entry check above already
        // answered `Ok(false)` without running the callback.
        if let Err(error) = before_enqueue() {
            if let Some(command_id) = command_id.as_ref() {
                if let Ok(mut command_ids) = self.command_ids.lock() {
                    command_ids.rollback(command_id);
                }
            }
            return Err(error);
        }
        #[cfg(test)]
        SUPPLEMENT_PRE_PUSH_HOOK.with(|hook| {
            if let Some(f) = hook.take() {
                f();
            }
        });
        mailbox.queue.push(QueuedSupplement {
            text: supplement,
            additional_context,
            images,
            command_id,
            system_input,
            external_request_id,
            revoked,
            mail_card,
            queued_at: Instant::now(),
            manual_context_compress: false,
        });
        // A scoped external request uses the same post-push signal, even
        // with attachments. Keep the existing live-wake exclusion for local
        // images. Revocation is still checked again by the ordinary drain.
        let queued = mailbox.queue.last().expect("supplement just pushed");
        if queued.external_request_id.is_some() || queued.images.is_empty() {
            let _ = self.wait_event_slot.lock().map(|mut slot| {
                if queued.has_pending_prompt_input() {
                    let _ = slot.deliver();
                }
            });
        }
        drop(mailbox);
        Ok(true)
    }

    pub fn add_user_supplement(&self, supplement: impl Into<String>) {
        let _ = self.try_add_user_supplement(supplement);
    }

    /// User-initiated context compression; effective even mid-turn because the
    /// turn loop polls this flag between model requests.
    pub fn request_manual_context_compress(&self) -> Result<(), String> {
        self.manual_compact_requested.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Queues a manual context-compression request as a mailbox marker so a
    /// busy turn forces the next model dispatch after the compact dispatch
    /// timeout instead of waiting for the current local work to finish.
    pub fn queue_manual_context_compress(&self) -> Result<bool, String> {
        let mut mailbox = self
            .supplement_mailbox
            .lock()
            .map_err(|_| "supplement_mailbox_poisoned".to_string())?;
        if !mailbox.accepting {
            return Ok(false);
        }
        mailbox.queue.push(QueuedSupplement {
            text: String::new(),
            additional_context: None,
            images: Vec::new(),
            command_id: None,
            system_input: false,
            external_request_id: None,
            revoked: None,
            mail_card: None,
            queued_at: Instant::now(),
            manual_context_compress: true,
        });
        Ok(true)
    }

    pub fn cancel_current_turn(&self) {
        self.signal_turn_cancel();
        (self.background_cancel)();
    }

    fn notify_wait_of_cancel(&self) {
        if let Ok(mut slot) = self.wait_event_slot.lock() {
            let _ = slot.deliver();
        }
    }

    fn signal_turn_cancel(&self) {
        self.cancel_generation.fetch_add(1, Ordering::SeqCst);
        self.cancel_requested.store(true, Ordering::SeqCst);
        // Cancellation closes this Turn's supplement entrance at once: a model
        // request that never returns must not keep accepting input into a Turn
        // the Host already projects as over. Supplements accepted before the
        // cancel are handed back to the Host now (the same handoff a finishing
        // turn performs), so the worker's late unwind finds nothing to sweep
        // and the next Turn reopens the mailbox from empty.
        let supplements = close_supplements_for_host_handoff_into(
            &self.supplement_mailbox,
            &self.command_ids,
            &self.event_tx,
            &self.manual_compact_requested,
        );
        if !supplements.is_empty() {
            let _ = self
                .event_tx
                .send(CoreSessionWorkerEvent::UnconsumedSupplements { supplements });
        }
        self.notify_wait_of_cancel();
    }

    pub fn reply_to_request(&self, reply: TopicReply) -> Result<(), String> {
        self.reply_tx
            .send(reply)
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    /// Exports the worker dynamic prompt context. Blocks until the worker
    /// answers, so a persisted snapshot always reflects an idle worker.
    pub fn export_dynamic_context(
        &self,
    ) -> Result<Result<agent_core::DynamicContextSnapshot, String>, String> {
        let (result_tx, result_rx) = mpsc::channel();
        self.command_tx
            .send(CoreSessionWorkerCommand::ExportContext { result_tx })
            .map_err(|_| "core_session_worker_stopped".to_string())?;
        // A busy worker dequeues commands only between turns; waiting for it
        // would delay Ctrl+C shutdown behind an active model call. The short
        // timeout keeps shutdown latency bounded; on timeout the Host simply
        // skips persisting that session's context.
        result_rx
            .recv_timeout(Duration::from_millis(150))
            .map_err(|_| "prompt_context_export_timeout".to_string())
    }

    pub fn import_dynamic_context(
        &self,
        snapshot: agent_core::DynamicContextSnapshot,
    ) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::ImportContext { snapshot })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    /// Projects the Host-authoritative timer set into the worker's Core
    /// state. Fire-and-forget: the worker merges it when idle between
    /// commands, and the Host does not need an ack.
    pub fn sync_timers(&self, timers: Vec<agent_core::TimerSpec>) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::TimerSync { timers })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn update_mailbox_name(&self, name: Option<String>) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::MailboxNameUpdated { name })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn refresh_resident_work(&self, context: String) -> Result<bool, String> {
        let mut mailbox = self
            .supplement_mailbox
            .lock()
            .map_err(|_| "supplement_mailbox_poisoned".to_string())?;
        if !mailbox.accepting {
            return Ok(false);
        }
        mailbox.resident_work_refresh = Some(context);
        Ok(true)
    }

    pub fn update_session_team(
        &self,
        team: Option<String>,
        membership: Option<agent_core::TeamMembership>,
    ) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::SessionTeamUpdated { team, membership })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn queue_runtime_note(&self, note: String) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::RuntimeNoteQueued { note })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn update_session_work_file(&self, path: Option<String>) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::SessionWorkFileUpdated { path })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn clear_dynamic_context(&self) -> Result<(), String> {
        self.command_tx
            .send(CoreSessionWorkerCommand::ClearContext)
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn request_shutdown(&self) -> Result<(), String> {
        self.close_supplement_mailbox();
        {
            // Serialize shutdown admission with a route commit, even when its
            // bounded notification is already queued.
            let _route = self
                .model_route_slot
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            self.shutdown_requested.store(true, Ordering::SeqCst);
        }
        self.cancel_requested.store(true, Ordering::SeqCst);
        self.notify_wait_of_cancel();
        self.command_tx
            .send(CoreSessionWorkerCommand::Shutdown)
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    fn close_supplement_mailbox(&self) {
        if let Ok(mut mailbox) = self.supplement_mailbox.lock() {
            mailbox.accepting = false;
            mailbox.resident_work_refresh = None;
            mailbox.live_mcp.set_turn(None);
            mailbox.queue.clear();
        }
    }

    fn open_supplement_mailbox(&self) {
        if let Ok(mut mailbox) = self.supplement_mailbox.lock() {
            if !mailbox.accepting {
                mailbox.accepting = true;
                mailbox.resident_work_refresh = None;
                mailbox.queue.clear();
            }
        }
    }

    pub fn is_accepting_user_supplements(&self) -> bool {
        self.supplement_mailbox
            .lock()
            .map(|mailbox| mailbox.accepting)
            .unwrap_or(false)
    }

    pub fn rename(&self, display_name: impl Into<String>) -> Result<(), String> {
        self.rename_with_assistant_speaker_name(display_name, None)
    }

    pub fn rename_with_assistant_speaker_name(
        &self,
        display_name: impl Into<String>,
        assistant_speaker_name: Option<String>,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::Rename {
                display_name: display_name.into(),
                assistant_speaker_name,
            })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    /// Queues a prompt/workspace cwd change before any subsequently queued turn.
    pub fn change_cwd(&self, current_dir: PathBuf) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        let (result_tx, result_rx) = mpsc::channel();
        self.command_tx
            .send(CoreSessionWorkerCommand::ChangeCwd {
                current_dir,
                result_tx,
            })
            .map_err(|_| "core_session_worker_stopped".to_string())?;
        result_rx
            .recv()
            .map_err(|_| "core_session_worker_stopped".to_string())?
            .map(|_| ())
    }

    pub fn update_runtime_config(
        &self,
        field: agent_core::RuntimeConfigField,
        value: String,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.enqueue_runtime_update(
            PendingRuntimeUpdate::Config { field, value },
            CoreSessionWorkerCommand::RuntimeConfigUpdated,
        )
    }

    pub fn update_openai_compatible_config(
        &self,
        key: String,
        value: String,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.enqueue_runtime_update(
            PendingRuntimeUpdate::OpenAiCompatible { key, value },
            CoreSessionWorkerCommand::RuntimeConfigUpdated,
        )
    }

    /// Coalesced; read at the next request boundary without creating a turn.
    pub fn update_user_system_prompt(&self, text: String) -> Result<(), String> {
        agent_core::validate_user_system_prompt(&text)?;
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".into());
        }
        let mut pending = self
            .pending_runtime_updates
            .lock()
            .map_err(|_| "core_runtime_update_poisoned")?;
        pending.retain(|update| !matches!(update, PendingRuntimeUpdate::UserSystemPrompt(_)));
        pending.push(PendingRuntimeUpdate::UserSystemPrompt(text));
        Ok(())
    }

    /// Queues the Host projection of the Session's team-wide prompt. Applied
    /// at the next model request boundary, exactly like the Agent's own
    /// prompt; only the newest projection is kept.
    pub fn update_team_system_prompt(&self, text: String) -> Result<(), String> {
        agent_core::validate_user_system_prompt(&text)?;
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".into());
        }
        let mut pending = self
            .pending_runtime_updates
            .lock()
            .map_err(|_| "core_runtime_update_poisoned")?;
        pending.retain(|update| !matches!(update, PendingRuntimeUpdate::TeamSystemPrompt(_)));
        pending.push(PendingRuntimeUpdate::TeamSystemPrompt(text));
        Ok(())
    }

    /// Queues the Host projection of the member's role prompt. Applied at
    /// the next model request boundary like the team prompt; only the newest
    /// projection is kept. Validated here so the Host learns a refusal at
    /// the call, not at the request.
    pub fn update_role_system_prompt(&self, text: String) -> Result<(), String> {
        agent_core::validate_user_system_prompt(&text)?;
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".into());
        }
        let mut pending = self
            .pending_runtime_updates
            .lock()
            .map_err(|_| "core_runtime_update_poisoned")?;
        pending.retain(|update| !matches!(update, PendingRuntimeUpdate::RoleSystemPrompt(_)));
        pending.push(PendingRuntimeUpdate::RoleSystemPrompt(text));
        Ok(())
    }

    /// Coalesced like the user prompt; applied at the next request boundary
    /// without creating a turn. Never persisted and never projected.
    pub fn update_external_reply_guidance(
        &self,
        guidance: agent_core::ExternalReplyGuidance,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".into());
        }
        let mut pending = self
            .pending_runtime_updates
            .lock()
            .map_err(|_| "core_runtime_update_poisoned")?;
        pending.retain(|update| !matches!(update, PendingRuntimeUpdate::ExternalReplyGuidance(_)));
        pending.push(PendingRuntimeUpdate::ExternalReplyGuidance(guidance));
        Ok(())
    }

    pub fn update_max_rounds(&self, max_rounds: u32) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.enqueue_runtime_update(
            PendingRuntimeUpdate::MaxRounds(max_rounds),
            CoreSessionWorkerCommand::MaxRoundsUpdated,
        )
    }

    pub fn update_model_tool_result_bytes(&self, max_bytes: usize) -> Result<(), String> {
        agent_core::validate_model_tool_result_bytes(max_bytes)?;
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.enqueue_runtime_update(
            PendingRuntimeUpdate::ModelToolResultBytes(max_bytes),
            CoreSessionWorkerCommand::ModelToolResultBytesUpdated,
        )
    }

    pub fn update_context_compress_threshold_percent(&self, percent: u8) -> Result<(), String> {
        agent_core::validate_context_compress_threshold_percent(percent)?;
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.enqueue_runtime_update(
            PendingRuntimeUpdate::ContextCompressThresholdPercent(percent),
            CoreSessionWorkerCommand::RuntimeConfigUpdated,
        )
    }

    fn enqueue_runtime_update(
        &self,
        update: PendingRuntimeUpdate,
        notification: CoreSessionWorkerCommand,
    ) -> Result<(), String> {
        let mut pending = self
            .pending_runtime_updates
            .lock()
            .map_err(|_| "core_runtime_update_poisoned".to_string())?;
        pending.push(update);
        if self.command_tx.send(notification).is_err() {
            pending.pop();
            return Err("core_session_worker_stopped".to_string());
        }
        Ok(())
    }

    pub fn update_api_key(&self, api_key: String) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::UpdateApiKey { api_key })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn update_http_headers(
        &self,
        http_headers: BTreeMap<String, String>,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::UpdateHttpHeaders { http_headers })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn update_model_http_transport(
        &self,
        options: agent_core::ModelHttpTransportOptions,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::UpdateModelHttpTransport { options })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    pub fn update_request_fields(
        &self,
        request_fields: BTreeMap<String, serde_json::Value>,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::UpdateRequestFields { request_fields })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }

    /// Replaces the complete model-service request configuration as one worker
    /// command. The response channel is a barrier: after this returns, every
    /// subsequently queued turn observes the new snapshot.
    pub fn replace_model_service_config(&self, config: ModelServiceConfig) -> Result<(), String> {
        self.replace_model_service_config_with_failover(config, Vec::new())
    }

    /// Replaces the active model-service configuration together with its
    /// ordered failover chain. A running Turn consumes the newest complete
    /// snapshot immediately before its next model API request; an in-flight
    /// request is never interrupted.
    pub fn replace_model_service_config_with_failover(
        &self,
        config: ModelServiceConfig,
        failover: Vec<ModelServiceConfig>,
    ) -> Result<(), String> {
        Self::publish_model_service_route_after(
            std::slice::from_ref(self),
            config,
            failover,
            || Ok(()),
        )
    }

    /// Reserve delivery before committing a Host route; publish the snapshot
    /// only if the commit succeeds. Notifications carry no route, and a
    /// worker reading its snapshot is serialized with the commit by the slot
    /// lock. Callers serialize transactions for these workers.
    pub fn publish_model_service_route_after<T>(
        handles: &[Self],
        config: ModelServiceConfig,
        failover: Vec<ModelServiceConfig>,
        commit: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let mut ordered = handles.iter().collect::<Vec<_>>();
        ordered.sort_unstable_by_key(|handle| Arc::as_ptr(&handle.model_route_slot));
        ordered.dedup_by_key(|handle| Arc::as_ptr(&handle.model_route_slot));
        let mut slots = Vec::with_capacity(ordered.len());
        for handle in ordered {
            let mut slot = handle
                .model_route_slot
                .lock()
                .map_err(|_| "core_runtime_update_poisoned".to_string())?;
            if handle.shutdown_requested.load(Ordering::SeqCst) {
                return Err("core_session_worker_stopped".to_string());
            }
            if !slot.notified {
                handle
                    .command_tx
                    .send(CoreSessionWorkerCommand::ModelServiceRouteUpdated)
                    .map_err(|_| "core_session_worker_stopped".to_string())?;
                slot.notified = true;
            }
            slots.push(slot);
        }
        let committed = commit()?;
        for mut slot in slots {
            slot.route = Some((config.clone(), failover.clone()));
        }
        Ok(committed)
    }

    pub fn update_mcp(
        &self,
        base_capabilities: agent_core::capability::CapabilityRegistry,
        runtime: agent_core::mcp::McpRuntime,
        servers: Vec<agent_core::mcp::McpServerConfig>,
        tools: Vec<agent_core::mcp::McpTool>,
    ) -> Result<(), String> {
        self.update_mcp_with_instructions(
            base_capabilities,
            runtime,
            servers,
            tools,
            BTreeMap::new(),
        )
    }

    /// Stage the authoritative post-commit selection for the next request in
    /// this exact Turn. The Host owns authorization and durable persistence;
    /// staging is not evidence that a request has already been dispatched.
    pub fn refresh_mcp_for_turn(
        &self,
        turn_id: &str,
        base: agent_core::capability::CapabilityRegistry,
        runtime: agent_core::mcp::McpRuntime,
        servers: Vec<agent_core::mcp::McpServerConfig>,
        tools: Vec<agent_core::mcp::McpTool>,
        instructions: BTreeMap<String, String>,
    ) -> Result<(), String> {
        let update = agent_core::mcp::PreparedMcpUpdate::for_active_turn(
            base,
            runtime,
            servers,
            tools,
            instructions,
        )?;
        let mut mailbox = self
            .supplement_mailbox
            .lock()
            .map_err(|_| "live_mcp_refresh_unavailable")?;
        if self.shutdown_requested.load(Ordering::SeqCst)
            || self.cancel_requested.load(Ordering::SeqCst)
            || mailbox.live_mcp.turn_id.as_deref() != Some(turn_id)
        {
            return Err("live_mcp_turn_not_active".into());
        }
        mailbox.live_mcp.pending = Some(update);
        Ok(())
    }

    pub fn update_mcp_with_instructions(
        &self,
        base_capabilities: agent_core::capability::CapabilityRegistry,
        runtime: agent_core::mcp::McpRuntime,
        servers: Vec<agent_core::mcp::McpServerConfig>,
        tools: Vec<agent_core::mcp::McpTool>,
        instructions: BTreeMap<String, String>,
    ) -> Result<(), String> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err("core_session_worker_stopped".to_string());
        }
        self.command_tx
            .send(CoreSessionWorkerCommand::UpdateMcp {
                base_capabilities,
                runtime,
                servers,
                tools,
                instructions,
            })
            .map_err(|_| "core_session_worker_stopped".to_string())
    }
}

pub struct CoreSessionWorker {
    handle: CoreSessionWorkerHandle,
    event_rx: Receiver<CoreSessionWorkerEvent>,
    join: Arc<WorkerJoin>,
}

/// The worker thread's join handle behind a shared cell: an owning shutdown
/// takes the handle, while a caller that must not block forever (a workspace
/// reset waiting for every writer to stop) waits on the completion flag with
/// a bound and leaves the thread to finish on its own.
#[derive(Default)]
struct WorkerJoin {
    handle: Mutex<Option<JoinHandle<()>>>,
    finished: Mutex<WorkerJoinState>,
    finished_signal: Condvar,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WorkerJoinState {
    #[default]
    Running,
    Finished,
    Panicked,
}

impl WorkerJoin {
    fn take(&self) -> Option<JoinHandle<()>> {
        self.handle.lock().ok().and_then(|mut guard| guard.take())
    }

    fn mark(&self, state: WorkerJoinState) {
        if let Ok(mut guard) = self.finished.lock() {
            *guard = state;
        }
        self.finished_signal.notify_all();
    }

    /// Waits until the thread has finished, or the bound passes. Returns
    /// `Ok(())` when finished, `Err(panicked)` when the thread panicked, and
    /// `Err(timeout)` when it is still running.
    fn wait_bounded(&self, timeout: Duration) -> Result<(), String> {
        let started = Instant::now();
        let mut guard = match self.finished.lock() {
            Ok(guard) => guard,
            Err(_) => return Err("core_session_worker_join_poisoned".to_string()),
        };
        loop {
            match *guard {
                WorkerJoinState::Finished => return Ok(()),
                WorkerJoinState::Panicked => {
                    return Err("core_session_worker_thread_panicked".to_string())
                }
                WorkerJoinState::Running => {}
            }
            let remaining = match timeout.checked_sub(started.elapsed()) {
                Some(remaining) => remaining,
                None => return Err("core_session_worker_shutdown_timeout".to_string()),
            };
            let (next, _) = match self.finished_signal.wait_timeout(guard, remaining) {
                Ok(pair) => pair,
                Err(_) => return Err("core_session_worker_join_poisoned".to_string()),
            };
            guard = next;
        }
    }
}

struct ManagedSessionWorker {
    identity: CoreSessionWorkerIdentity,
    state: CoreSessionWorkerLifecycleState,
    worker: CoreSessionWorker,
}

pub struct CoreSessionWorkerManager {
    runtime: CoreSessionWorkerRuntime,
    next_session_ordinal: u32,
    next_worker_ordinal: u32,
    workers: BTreeMap<String, ManagedSessionWorker>,
}

impl CoreSessionWorkerManager {
    pub fn new() -> Self {
        Self {
            runtime: CoreSessionWorkerRuntime::new(),
            next_session_ordinal: 0,
            next_worker_ordinal: 0,
            workers: BTreeMap::new(),
        }
    }

    pub fn runtime(&self) -> CoreSessionWorkerRuntime {
        self.runtime.clone()
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    pub fn working_worker_count(&self) -> usize {
        self.runtime.working_worker_count()
    }

    pub fn statuses(&self) -> Vec<CoreSessionWorkerStatus> {
        self.workers
            .values()
            .map(|worker| CoreSessionWorkerStatus {
                identity: worker.identity.clone(),
                state: worker.state,
            })
            .collect()
    }

    pub fn handle(&self, worker_id: &str) -> Option<CoreSessionWorkerHandle> {
        self.workers
            .get(worker_id)
            .map(|worker| worker.worker.handle())
    }

    /// Broadcast cancellation to every worker in a Session without waiting for
    /// model transports, tools, or worker cleanup to finish.
    pub fn cancel_session_turns(&self, session_id: &str) -> usize {
        let handles = self
            .workers
            .values()
            .filter(|worker| worker.identity.session_id == session_id)
            .map(|worker| worker.worker.handle())
            .collect::<Vec<_>>();
        for handle in &handles {
            handle.signal_turn_cancel();
        }
        if let Some(handle) = handles.first() {
            (handle.background_cancel)();
        }
        handles.len()
    }

    pub fn ensure_default_worker(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
    ) -> Result<String, String> {
        if let Some(worker_id) = self.workers.keys().next() {
            return Ok(worker_id.clone());
        }
        self.spawn_worker(core, config, workspace, None, None)
    }

    pub fn ensure_default_worker_with_model_client<M>(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        model_client: M,
    ) -> Result<String, String>
    where
        M: ModelClient + Send + 'static,
    {
        if let Some(worker_id) = self.workers.keys().next() {
            return Ok(worker_id.clone());
        }
        self.spawn_worker_with_model_client(core, config, workspace, None, None, model_client)
    }

    pub fn spawn_worker(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
    ) -> Result<String, String> {
        self.spawn_worker_with_model_client(
            core,
            config,
            workspace,
            display_name,
            parent_worker_id,
            HttpModelClient::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_worker_in_session(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
    ) -> Result<String, String> {
        self.spawn_worker_in_session_with_assistant_speaker_name(
            core,
            config,
            workspace,
            session_id,
            context_id,
            display_name,
            parent_worker_id,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_worker_in_session_with_separate_late_supplement_turn(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        assistant_speaker_name: Option<String>,
    ) -> Result<String, String> {
        self.spawn_worker_in_session_with_model_client_and_options(
            core,
            config,
            workspace,
            session_id,
            context_id,
            display_name,
            parent_worker_id,
            assistant_speaker_name,
            false,
            HttpModelClient::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_worker_in_session_with_assistant_speaker_name(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        assistant_speaker_name: Option<String>,
    ) -> Result<String, String> {
        self.spawn_worker_in_session_with_model_client_and_assistant_speaker_name(
            core,
            config,
            workspace,
            session_id,
            context_id,
            display_name,
            parent_worker_id,
            assistant_speaker_name,
            HttpModelClient::default(),
        )
    }

    pub fn spawn_worker_with_model_client<M>(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        model_client: M,
    ) -> Result<String, String>
    where
        M: ModelClient + Send + 'static,
    {
        let session_ordinal = self.next_session_ordinal;
        self.next_session_ordinal = self
            .next_session_ordinal
            .checked_add(1)
            .ok_or_else(|| "session_ordinal_overflow".to_string())?;
        self.spawn_worker_in_session_with_model_client(
            core,
            config,
            workspace,
            format!("session_{session_ordinal}"),
            "context_0",
            display_name,
            parent_worker_id,
            model_client,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_worker_in_session_with_model_client<M>(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        model_client: M,
    ) -> Result<String, String>
    where
        M: ModelClient + Send + 'static,
    {
        self.spawn_worker_in_session_with_model_client_and_assistant_speaker_name(
            core,
            config,
            workspace,
            session_id,
            context_id,
            display_name,
            parent_worker_id,
            None,
            model_client,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_worker_in_session_with_model_client_and_assistant_speaker_name<M>(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        assistant_speaker_name: Option<String>,
        model_client: M,
    ) -> Result<String, String>
    where
        M: ModelClient + Send + 'static,
    {
        self.spawn_worker_in_session_with_model_client_and_options(
            core,
            config,
            workspace,
            session_id,
            context_id,
            display_name,
            parent_worker_id,
            assistant_speaker_name,
            true,
            model_client,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_worker_in_session_with_model_client_and_options<M>(
        &mut self,
        core: AgentCore,
        config: ModelServiceConfig,
        workspace: CoreSessionWorkerWorkspace,
        session_id: impl Into<String>,
        context_id: impl Into<String>,
        display_name: Option<String>,
        parent_worker_id: Option<String>,
        assistant_speaker_name: Option<String>,
        continue_supplements_after_final_answer: bool,
        model_client: M,
    ) -> Result<String, String>
    where
        M: ModelClient + Send + 'static,
    {
        let session_id = session_id.into();
        let context_id = context_id.into();
        if self.workers.values().any(|worker| {
            worker.identity.session_id == session_id && worker.identity.context_id == context_id
        }) {
            return Err("session_context_worker_exists".to_string());
        }
        if let Some(parent_worker_id) = parent_worker_id.as_deref() {
            let parent = self
                .workers
                .get(parent_worker_id)
                .ok_or_else(|| "parent_worker_not_found".to_string())?;
            if parent.identity.session_id != session_id {
                return Err("parent_worker_session_mismatch".to_string());
            }
        }
        let ordinal = self.next_worker_ordinal;
        self.next_worker_ordinal = self
            .next_worker_ordinal
            .checked_add(1)
            .ok_or_else(|| "session_worker_ordinal_overflow".to_string())?;
        let worker_id = format!("worker_{ordinal}");
        let identity = CoreSessionWorkerIdentity::new_scoped(
            session_id,
            context_id,
            worker_id.clone(),
            ordinal,
            display_name,
            parent_worker_id,
        );
        let worker = CoreSessionWorker::spawn_with_runtime_model_client(
            core,
            config,
            {
                let mut worker_config = CoreSessionWorkerConfig::new(identity.clone(), workspace);
                if let Some(name) = assistant_speaker_name {
                    worker_config = worker_config.with_assistant_speaker_name(name);
                }
                if !continue_supplements_after_final_answer {
                    worker_config =
                        worker_config.with_separate_turn_for_supplements_after_final_answer();
                }
                worker_config
            },
            self.runtime.clone(),
            model_client,
        );
        self.workers.insert(
            worker_id.clone(),
            ManagedSessionWorker {
                identity,
                state: CoreSessionWorkerLifecycleState::Running,
                worker,
            },
        );
        Ok(worker_id)
    }

    pub fn try_recv_event(&mut self, worker_id: &str) -> Option<CoreSessionWorkerEvent> {
        let managed = self.workers.get_mut(worker_id)?;
        match managed.worker.events().try_recv() {
            Ok(event) => {
                if matches!(event, CoreSessionWorkerEvent::WorkerStopped) {
                    managed.state = CoreSessionWorkerLifecycleState::Stopped;
                }
                Some(event)
            }
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }

    pub fn request_shutdown(&mut self, worker_id: &str) -> Result<(), String> {
        let managed = self
            .workers
            .get_mut(worker_id)
            .ok_or_else(|| "session_worker_not_found".to_string())?;
        managed.state = CoreSessionWorkerLifecycleState::Stopping;
        managed.worker.handle().request_shutdown()
    }

    pub fn remove_stopped(&mut self, worker_id: &str) -> Result<(), String> {
        let Some(managed) = self.workers.get(worker_id) else {
            return Err("session_worker_not_found".to_string());
        };
        if managed.state != CoreSessionWorkerLifecycleState::Stopped {
            return Err("session_worker_not_stopped".to_string());
        }
        let managed = self.workers.remove(worker_id).unwrap();
        managed.worker.shutdown()
    }

    pub fn shutdown_worker(&mut self, worker_id: &str) -> Result<(), String> {
        let managed = self
            .workers
            .remove(worker_id)
            .ok_or_else(|| "session_worker_not_found".to_string())?;
        managed.worker.shutdown()
    }

    pub fn shutdown_all(mut self) -> Result<(), String> {
        for managed in self.workers.values_mut() {
            let _ = managed.worker.handle().request_shutdown();
            managed.state = CoreSessionWorkerLifecycleState::Stopping;
        }
        let mut first_error = None;
        for (_worker_id, managed) in self.workers {
            if let Err(err) = managed.worker.shutdown() {
                first_error.get_or_insert(err);
            }
        }
        if let Some(err) = first_error {
            Err(err)
        } else {
            Ok(())
        }
    }

    /// Signals every worker to stop and waits, with one bound for all of
    /// them, until their threads have finished. The manager is kept: on a
    /// timeout the caller still owns it and can keep serving the old
    /// workspace. `shutdown_all` afterwards finishes what this started.
    pub fn request_shutdown_all_and_wait_bounded(
        &mut self,
        timeout: Duration,
    ) -> Result<(), String> {
        let started = Instant::now();
        for managed in self.workers.values_mut() {
            let _ = managed.worker.handle().request_shutdown();
            managed.state = CoreSessionWorkerLifecycleState::Stopping;
        }
        for managed in self.workers.values() {
            let remaining = timeout.checked_sub(started.elapsed()).unwrap_or_default();
            managed
                .worker
                .request_shutdown_and_wait_bounded(remaining)?;
        }
        Ok(())
    }

    pub fn shutdown_all_detached(self) -> Result<(), String> {
        for (_worker_id, managed) in self.workers {
            managed.worker.shutdown_detached();
        }
        Ok(())
    }
}

impl Default for CoreSessionWorkerManager {
    fn default() -> Self {
        Self::new()
    }
}

fn session_runtime_identity_context(
    identity: &agent_core::CoreSessionWorkerIdentity,
    workspace: &CoreSessionWorkerWorkspace,
) -> String {
    format!(
        "Current session_id: {}\nCurrent session name: {}\nCurrent context_id: {}\nCurrent worker_id: {}\nCurrent runtime surface: {}\nCurrent command target: {}",
        identity.session_id,
        identity.display_name,
        identity.context_id,
        identity.worker_id,
        workspace.runtime,
        workspace.run_bash_target,
    )
}

impl CoreSessionWorker {
    pub fn spawn(
        core: AgentCore,
        config: ModelServiceConfig,
        worker_config: CoreSessionWorkerConfig,
    ) -> Self {
        Self::spawn_with_runtime_model_client(
            core,
            config,
            worker_config,
            CoreSessionWorkerRuntime::new(),
            HttpModelClient::default(),
        )
    }

    pub fn spawn_with_model_client<M>(
        core: AgentCore,
        config: ModelServiceConfig,
        worker_config: CoreSessionWorkerConfig,
        model_client: M,
    ) -> Self
    where
        M: ModelClient + Send + 'static,
    {
        Self::spawn_with_runtime_model_client(
            core,
            config,
            worker_config,
            CoreSessionWorkerRuntime::new(),
            model_client,
        )
    }

    pub fn spawn_with_runtime_model_client<M>(
        mut core: AgentCore,
        mut config: ModelServiceConfig,
        worker_config: CoreSessionWorkerConfig,
        runtime: CoreSessionWorkerRuntime,
        mut model_client: M,
    ) -> Self
    where
        M: ModelClient + Send + 'static,
    {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();
        let supplement_mailbox = Arc::new(Mutex::new(SupplementMailbox::default()));
        let wait_event_slot = Arc::new(Mutex::new(WaitEventSlot::default()));
        // Held by the shell-job exit listener below: a background job that
        // exits while this worker is blocked in `wait_event` wakes it.
        let exit_wait_event_slot = Arc::clone(&wait_event_slot);
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let manual_compact_requested = Arc::new(AtomicBool::new(false));
        let cancel_generation = Arc::new(AtomicU64::new(0));
        let shutdown_requested = Arc::new(AtomicBool::new(false));
        let command_ids = Arc::new(Mutex::new(CoreCommandIdTracker::default()));
        let pending_runtime_updates = Arc::new(Mutex::new(Vec::new()));
        let model_route_slot = Arc::new(Mutex::new(ModelRouteSlot::default()));
        let background_cancel =
            core.background_resource_cancel_callback(worker_config.identity.session_id.clone());
        let handle = CoreSessionWorkerHandle {
            command_tx,
            event_tx: event_tx.clone(),
            supplement_mailbox: Arc::clone(&supplement_mailbox),
            wait_event_slot: Arc::clone(&wait_event_slot),
            cancel_requested: Arc::clone(&cancel_requested),
            manual_compact_requested: Arc::clone(&manual_compact_requested),
            cancel_generation: Arc::clone(&cancel_generation),
            shutdown_requested: Arc::clone(&shutdown_requested),
            reply_tx,
            command_ids: Arc::clone(&command_ids),
            pending_runtime_updates: Arc::clone(&pending_runtime_updates),
            model_route_slot: Arc::clone(&model_route_slot),
            background_cancel,
        };
        let join = thread::spawn(move || {
            let mut identity = worker_config.identity.clone();
            let mut workspace = worker_config.workspace.clone();
            let mut assistant_speaker_name = worker_config
                .assistant_speaker_name
                .clone()
                .unwrap_or_else(|| identity.display_name.clone());
            let continue_supplements_after_final_answer =
                worker_config.continue_supplements_after_final_answer;
            core.set_response_protocol(config.response_protocol);
            core.set_assistant_speaker_name(&assistant_speaker_name);
            core.set_runtime_system_context(session_runtime_identity_context(
                &identity, &workspace,
            ));
            core.set_tool_repo_session_id(&identity.session_id);
            let init_event = core_initialized_topic_event_with_worker(
                &identity.session_id,
                core.profile(),
                core.response_protocol_name(),
                core.max_llm_input_tokens(),
                core.configured_round_budget(),
                core.capability_tool_count(),
                core.capability_skill_count(),
                Some(&identity),
                Some(&workspace),
                Some(core.dynamic_context_summary()),
            )
            .with_worker_scope(&identity.context_id, &identity.worker_id);
            let _ = event_tx.send(CoreSessionWorkerEvent::Topics(vec![init_event]));
            // Watchdog diagnoses are produced on a thread spawned from inside
            // the model transport, which runs on this thread. Route them to
            // this worker's own channel; they are FIFO-ordered before
            // `WorkerStopped` because the wedged `execute` has not returned
            // when they are sent.
            agent_core::set_thread_model_watchdog_sink(Some(model_watchdog_event_sink(
                event_tx.clone(),
            )));
            let mut profiler = RuntimeProfiler::default();
            let mut ui = WorkerTurnUi {
                event_tx: event_tx.clone(),
                session_id: identity.session_id.clone(),
                context_id: identity.context_id.clone(),
                worker_id: identity.worker_id.clone(),
                supplement_mailbox,
                wait_event_slot,
                command_ids: Arc::clone(&command_ids),
                cancel_requested: Arc::clone(&cancel_requested),
                manual_compact_requested: Arc::clone(&manual_compact_requested),
                reply_rx,
                runtime: runtime.clone(),
                current_turn_active: None,
                phase: None,
                accept_supplements: true,
                user_supplement_model_dispatch_timeout: worker_config
                    .user_supplement_model_dispatch_timeout,
                supplement_dispatch_timeout: None,
                continue_supplements_after_final_answer,
                pending_runtime_updates,
                model_route_slot,
                interaction_profile: None,
                pending_debug_reasoning: None,
                pending_prompt_composition: None,
                active_core_turn_id: None,
                starting_command_id: None,
            };

            let context_id = identity.context_id.clone();
            let worker_id = identity.worker_id.clone();
            // Event-driven shell-job exit push: the supervisor thread of a
            // background job publishes the finish topic immediately, so the
            // stream UI stops timing without waiting for worker harvest
            // (model-request prompt build or the idle 100ms poll).
            let exit_event_tx = event_tx.clone();
            let exit_session_id = identity.session_id.clone();
            core.set_shell_job_exit_listener(move |update| {
                let event = agent_core::running_shell_job_exit_topic_event(update)
                    .with_worker_scope(&context_id, &worker_id);
                let _ = exit_event_tx.send(CoreSessionWorkerEvent::Topics(vec![event]));
                // Finished is already published to the ordinary job store.
                if update.session_id != exit_session_id {
                    return;
                }
                if let Ok(mut slot) = exit_wait_event_slot.lock() {
                    let _outcome = slot.deliver();
                    #[cfg(test)]
                    if let Some(tx) = slot.job_attempt.take() {
                        let _ = tx.send(_outcome);
                    }
                }
            });

            // Ordered failover chain snapshot; replaced with each
            // ReplaceModelServiceConfig command at a turn boundary.
            let mut model_service_failover: Vec<ModelServiceConfig> = Vec::new();
            let mut has_running_shell_jobs = false;
            loop {
                let command = if has_running_shell_jobs {
                    match command_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(command) => command,
                        Err(RecvTimeoutError::Timeout) => {
                            let session_id = identity.session_id.clone();
                            has_running_shell_jobs = !core
                                .consume_completed_shell_jobs_for_session_with_runtime(
                                    &session_id,
                                    Some(&mut ui),
                                )
                                .is_empty();
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match command_rx.recv() {
                        Ok(command) => command,
                        Err(_) => break,
                    }
                };
                match command {
                    CoreSessionWorkerCommand::RunTurn { .. }
                    | CoreSessionWorkerCommand::RunToolGen { .. }
                    | CoreSessionWorkerCommand::Rename { .. }
                    | CoreSessionWorkerCommand::ChangeCwd { .. }
                    | CoreSessionWorkerCommand::RuntimeConfigUpdated
                    | CoreSessionWorkerCommand::MaxRoundsUpdated
                    | CoreSessionWorkerCommand::ModelToolResultBytesUpdated
                    | CoreSessionWorkerCommand::UpdateApiKey { .. }
                    | CoreSessionWorkerCommand::UpdateHttpHeaders { .. }
                    | CoreSessionWorkerCommand::UpdateRequestFields { .. }
                    | CoreSessionWorkerCommand::UpdateModelHttpTransport { .. }
                    | CoreSessionWorkerCommand::ModelServiceRouteUpdated
                    | CoreSessionWorkerCommand::UpdateMcp { .. }
                    | CoreSessionWorkerCommand::ExportContext { .. }
                    | CoreSessionWorkerCommand::ClearContext
                    | CoreSessionWorkerCommand::ImportContext { .. }
                    | CoreSessionWorkerCommand::TimerSync { .. }
                    | CoreSessionWorkerCommand::MailboxNameUpdated { .. }
                    | CoreSessionWorkerCommand::SessionWorkFileUpdated { .. }
                        if shutdown_requested.load(Ordering::SeqCst) =>
                    {
                        break;
                    }
                    CoreSessionWorkerCommand::RunTurn {
                        mut input,
                        mut additional_context,
                        command_id,
                        initial_supplements,
                        direct_resume,
                        mut system_input,
                        cancel_generation: command_generation,
                        turn_images,
                        host_turn_id,
                    } => {
                        if command_generation < cancel_generation.load(Ordering::SeqCst) {
                            if let Some(command_id) = command_id.as_ref() {
                                publish_command_accepted(
                                    &event_tx,
                                    &command_ids,
                                    command_id.clone(),
                                );
                            }
                            for supplement in initial_supplements {
                                if let Some(command_id) = supplement.command_id {
                                    publish_command_accepted(&event_tx, &command_ids, command_id);
                                }
                            }
                            // The Host has already recorded a pending turn before enqueueing
                            // this command. Complete a zero-work cancellation lifecycle so the
                            // pending turn cannot remain visually working until a UI timeout.
                            // No token is allocated for zero work: Core reports the
                            // Host-registered pending id as the authoritative "that Turn was
                            // cancelled" (empty when the Host supplied none).
                            let _ = event_tx.send(CoreSessionWorkerEvent::TurnStarted {
                                command_id: command_id.clone(),
                                turn_id: host_turn_id.clone().unwrap_or_default(),
                            });
                            let outcome = TurnOutcome::stopped(
                                "",
                                TurnStopSummary::cancelled_by_user().into_stopped_turn(),
                                Duration::ZERO,
                            );
                            let _ = event_tx.send(CoreSessionWorkerEvent::TurnFinished {
                                turn_id: host_turn_id.unwrap_or_default(),
                                outcome,
                            });
                            continue;
                        }
                        cancel_requested.store(false, Ordering::SeqCst);
                        ui.active_core_turn_id = None;
                        ui.starting_command_id = command_id.clone();
                        if !initial_supplements.is_empty() {
                            if let Ok(mut mailbox) = ui.supplement_mailbox.lock() {
                                mailbox.queue.extend(initial_supplements);
                            }
                        }
                        if let Some(command_id) = command_id.as_ref() {
                            publish_command_accepted(&event_tx, &command_ids, command_id.clone());
                        }
                        let outcome = {
                            let working = runtime.begin_worker_turn(&identity.session_id);
                            ui.current_turn_active = Some(working.active_handle());
                            // `TurnStarted` is published from the first `Active`
                            // projection with Core's own turn id (see
                            // `WorkerTurnUi::on_turn_projection`).
                            let outcome = loop {
                                let mut turn_failover = model_service_failover.clone();
                                let main_outcome = if direct_resume {
                                    run_direct_resume_turn_with_model_client_and_failover(
                                        &mut core,
                                        &mut config,
                                        &mut turn_failover,
                                        TurnInput {
                                            input: &input,
                                            session: &identity.session_id,
                                            audit_file: &workspace.audit_file,
                                            runtime: &workspace.runtime,
                                            run_bash_target: &workspace.run_bash_target,
                                            additional_context: additional_context.as_deref(),
                                            images: &turn_images,
                                        },
                                        &mut ui,
                                        Some(&mut profiler),
                                        &mut model_client,
                                    )
                                } else if system_input {
                                    agent_core::run_system_turn_with_model_client_and_failover(
                                        &mut core,
                                        &mut config,
                                        &mut turn_failover,
                                        TurnInput {
                                            input: &input,
                                            session: &identity.session_id,
                                            audit_file: &workspace.audit_file,
                                            runtime: &workspace.runtime,
                                            run_bash_target: &workspace.run_bash_target,
                                            additional_context: additional_context.as_deref(),
                                            images: &turn_images,
                                        },
                                        &mut ui,
                                        Some(&mut profiler),
                                        &mut model_client,
                                    )
                                } else {
                                    run_session_turn_with_model_client_and_failover(
                                        &mut core,
                                        &mut config,
                                        &mut turn_failover,
                                        TurnInput {
                                            input: &input,
                                            session: &identity.session_id,
                                            audit_file: &workspace.audit_file,
                                            runtime: &workspace.runtime,
                                            run_bash_target: &workspace.run_bash_target,
                                            additional_context: additional_context.as_deref(),
                                            images: &turn_images,
                                        },
                                        &mut ui,
                                        Some(&mut profiler),
                                        &mut model_client,
                                    )
                                };
                                // The Turn may consume a Host route update or
                                // fail over between API requests. Preserve the
                                // resulting chain for any continuation and the
                                // next Turn.
                                model_service_failover = turn_failover;
                                if main_outcome.stop_summary.is_some()
                                    || !ui.continue_supplements_after_final_answer
                                {
                                    // A structured stop is a hard boundary. Web-style turn UIs
                                    // also treat a visible final answer as a boundary so a late
                                    // supplement cannot create a second answer in the same turn.
                                    // A cancelled turn handed its queued supplements back when
                                    // the cancel was signalled; whatever is queued now belongs
                                    // to a later turn and must stay there.
                                    let supplements = if ui.is_cancel_requested() {
                                        Vec::new()
                                    } else {
                                        ui.close_supplements_for_host_handoff()
                                    };
                                    if !supplements.is_empty() {
                                        let _ = event_tx.send(
                                            CoreSessionWorkerEvent::UnconsumedSupplements {
                                                supplements,
                                            },
                                        );
                                    }
                                    break main_outcome;
                                }
                                let supplements = ui.take_or_close_supplements_for_main_context();
                                if supplements.is_empty() {
                                    break main_outcome;
                                }
                                input = supplements
                                    .iter()
                                    .map(|supplement| supplement.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n\n");
                                let supplement_contexts = supplements
                                    .iter()
                                    .filter_map(|supplement| {
                                        supplement.additional_context.as_deref()
                                    })
                                    .collect::<Vec<_>>();
                                additional_context = agent_core::combine_additional_contexts(
                                    std::iter::once(Some("These user messages arrived while the previous response was being finalized. Address them before finalizing again."))
                                        .chain(supplement_contexts.into_iter().map(Some)),
                                );
                                // A continuation keeps the runtime origin only when
                                // every batched message came from the runtime.
                                system_input =
                                    supplements.iter().all(|supplement| supplement.system_input);
                            };
                            ui.current_turn_active = None;
                            drop(working);
                            outcome
                        };
                        has_running_shell_jobs = !outcome.running_jobs.is_empty();
                        let turn_id = ui.active_core_turn_id.take().unwrap_or_default();
                        let _ = event_tx
                            .send(CoreSessionWorkerEvent::TurnFinished { turn_id, outcome });
                    }
                    CoreSessionWorkerCommand::RunToolGen {
                        request,
                        command_id,
                        cancel_generation: command_generation,
                        host_turn_id,
                    } => {
                        if command_generation < cancel_generation.load(Ordering::SeqCst) {
                            if let Some(command_id) = command_id.as_ref() {
                                publish_command_accepted(
                                    &event_tx,
                                    &command_ids,
                                    command_id.clone(),
                                );
                            }
                            let _ = event_tx.send(CoreSessionWorkerEvent::TurnStarted {
                                command_id: command_id.clone(),
                                turn_id: host_turn_id.clone().unwrap_or_default(),
                            });
                            let outcome = TurnOutcome::stopped(
                                "",
                                TurnStopSummary::cancelled_by_user().into_stopped_turn(),
                                Duration::ZERO,
                            );
                            let _ = event_tx.send(CoreSessionWorkerEvent::TurnFinished {
                                turn_id: host_turn_id.unwrap_or_default(),
                                outcome,
                            });
                            continue;
                        }
                        cancel_requested.store(false, Ordering::SeqCst);
                        if let Some(command_id) = command_id.as_ref() {
                            publish_command_accepted(&event_tx, &command_ids, command_id.clone());
                        }
                        let working = runtime.begin_worker_turn(&identity.session_id);
                        ui.active_core_turn_id = None;
                        ui.starting_command_id = command_id.clone();
                        ui.current_turn_active = Some(working.active_handle());
                        let toolgen_runner = ToolGenRunner {
                            core: &mut core,
                            config: &mut config,
                            workspace: &workspace,
                            identity: &identity,
                            ui: &mut ui,
                            profiler: &mut profiler,
                            model_client: &mut model_client,
                        };
                        let mut outcome = match toolgen_runner.run(&request) {
                            Ok(outcome) => outcome,
                            Err(error) => {
                                ui.emit_toolgen_failure(
                                    &error,
                                    core.tool_repo()
                                        .list()
                                        .map(|items| items.len())
                                        .unwrap_or(0),
                                );
                                let mut outcome = TurnOutcome::final_response(
                                    "",
                                    UsageStats::zero(),
                                    None,
                                    None,
                                    Duration::ZERO,
                                );
                                outcome.toolgen_retrospect =
                                    format!("ToolGen could not publish a verified tool: {error}");
                                outcome
                            }
                        };
                        outcome.toolgen_retrospect = outcome.toolgen_retrospect.trim().to_string();
                        ui.current_turn_active = None;
                        drop(working);
                        has_running_shell_jobs = !outcome.running_jobs.is_empty();
                        let turn_id = ui.active_core_turn_id.take().unwrap_or_default();
                        let _ = event_tx
                            .send(CoreSessionWorkerEvent::TurnFinished { turn_id, outcome });
                    }
                    CoreSessionWorkerCommand::Rename {
                        display_name,
                        assistant_speaker_name: updated_assistant_speaker_name,
                    } => {
                        identity.rename(display_name);
                        assistant_speaker_name = updated_assistant_speaker_name
                            .unwrap_or_else(|| identity.display_name.clone());
                        core.set_assistant_speaker_name(&assistant_speaker_name);
                        core.set_runtime_system_context(session_runtime_identity_context(
                            &identity, &workspace,
                        ));
                        let event = core_initialized_topic_event_with_worker(
                            &identity.session_id,
                            core.profile(),
                            core.response_protocol_name(),
                            core.max_llm_input_tokens(),
                            core.configured_round_budget(),
                            core.capability_tool_count(),
                            core.capability_skill_count(),
                            Some(&identity),
                            Some(&workspace),
                            Some(core.dynamic_context_summary()),
                        )
                        .with_worker_scope(&identity.context_id, &identity.worker_id);
                        let _ = event_tx.send(CoreSessionWorkerEvent::Topics(vec![event]));
                    }
                    CoreSessionWorkerCommand::ChangeCwd {
                        current_dir,
                        result_tx,
                    } => {
                        let result = core
                            .change_prompt_cwd(current_dir.display().to_string())
                            .inspect(|canonical| {
                                workspace.current_dir = Some(canonical.clone());
                            });
                        if let Err(error) = &result {
                            let _ = event_tx.send(CoreSessionWorkerEvent::ModelError {
                                error: error.clone(),
                            });
                        }
                        let _ = result_tx.send(result);
                    }
                    CoreSessionWorkerCommand::RuntimeConfigUpdated
                    | CoreSessionWorkerCommand::MaxRoundsUpdated => {
                        ui.apply_pending_runtime_updates(&mut core, &mut config);
                    }
                    CoreSessionWorkerCommand::ModelToolResultBytesUpdated => {
                        if let Some(max_bytes) = ui.take_model_tool_result_bytes_update() {
                            let _ = core.set_model_tool_result_bytes(max_bytes);
                        }
                    }
                    CoreSessionWorkerCommand::UpdateApiKey { api_key } => {
                        config.api_key = api_key;
                        core.notify_runtime_config_changed();
                    }
                    CoreSessionWorkerCommand::UpdateHttpHeaders { http_headers } => {
                        config.http_headers = http_headers;
                        core.notify_runtime_config_changed();
                    }
                    CoreSessionWorkerCommand::UpdateRequestFields { request_fields } => {
                        config.request_fields = request_fields;
                        core.notify_runtime_config_changed();
                    }
                    CoreSessionWorkerCommand::UpdateModelHttpTransport { options } => {
                        config.http_transport = options;
                        core.notify_runtime_config_changed();
                    }
                    CoreSessionWorkerCommand::ModelServiceRouteUpdated => {
                        if let Ok(mut slot) = ui.model_route_slot.lock() {
                            slot.notified = false;
                        }
                        ui.apply_pending_model_service_route(
                            &mut core,
                            &mut config,
                            &mut model_service_failover,
                        );
                    }
                    CoreSessionWorkerCommand::UpdateMcp {
                        base_capabilities,
                        runtime,
                        servers,
                        tools,
                        instructions,
                    } => {
                        if let Err(error) = core.apply_mcp_update_with_instructions(
                            base_capabilities,
                            runtime,
                            servers,
                            tools,
                            instructions,
                        ) {
                            let _ = event_tx.send(CoreSessionWorkerEvent::ModelError { error });
                        }
                    }
                    CoreSessionWorkerCommand::ImportContext { snapshot } => {
                        core.import_dynamic_context(snapshot);
                        let event = core_initialized_topic_event_with_worker(
                            &identity.session_id,
                            core.profile(),
                            core.response_protocol_name(),
                            core.max_llm_input_tokens(),
                            core.configured_round_budget(),
                            core.capability_tool_count(),
                            core.capability_skill_count(),
                            Some(&identity),
                            Some(&workspace),
                            Some(core.dynamic_context_summary()),
                        )
                        .with_worker_scope(&identity.context_id, &identity.worker_id);
                        let _ = event_tx.send(CoreSessionWorkerEvent::Topics(vec![event]));
                    }
                    CoreSessionWorkerCommand::TimerSync { timers } => {
                        core.replace_timers(timers);
                    }
                    CoreSessionWorkerCommand::MailboxNameUpdated { name } => {
                        core.update_session_mailbox_name(name);
                    }
                    CoreSessionWorkerCommand::SessionWorkFileUpdated { path } => {
                        core.update_session_work_file(path);
                    }
                    CoreSessionWorkerCommand::SessionTeamUpdated { team, membership } => {
                        core.update_session_team(team, membership);
                    }
                    CoreSessionWorkerCommand::RuntimeNoteQueued { note } => {
                        core.queue_runtime_note(note);
                    }
                    CoreSessionWorkerCommand::ExportContext { result_tx } => {
                        let _ = result_tx.send(Ok(core.export_dynamic_context()));
                    }
                    CoreSessionWorkerCommand::ClearContext => {
                        core.clear_dynamic_context();
                        let event = core_initialized_topic_event_with_worker(
                            &identity.session_id,
                            core.profile(),
                            core.response_protocol_name(),
                            core.max_llm_input_tokens(),
                            core.configured_round_budget(),
                            core.capability_tool_count(),
                            core.capability_skill_count(),
                            Some(&identity),
                            Some(&workspace),
                            Some(core.dynamic_context_summary()),
                        )
                        .with_worker_scope(&identity.context_id, &identity.worker_id);
                        let _ = event_tx.send(CoreSessionWorkerEvent::Topics(vec![event]));
                    }
                    CoreSessionWorkerCommand::Shutdown => break,
                }
            }
            let _ = event_tx.send(CoreSessionWorkerEvent::WorkerStopped);
        });

        Self {
            handle,
            event_rx,
            join: Arc::new(WorkerJoin {
                handle: Mutex::new(Some(join)),
                ..WorkerJoin::default()
            }),
        }
    }

    pub fn handle(&self) -> CoreSessionWorkerHandle {
        self.handle.clone()
    }

    pub fn events(&self) -> &Receiver<CoreSessionWorkerEvent> {
        &self.event_rx
    }

    pub fn shutdown(self) -> Result<(), String> {
        self.handle.cancel_current_turn();
        let _ = self.handle.request_shutdown();
        if let Some(join) = self.join.take() {
            let joined = join.join();
            self.join.mark(if joined.is_ok() {
                WorkerJoinState::Finished
            } else {
                WorkerJoinState::Panicked
            });
            joined.map_err(|_| "core_session_worker_thread_panicked".to_string())?;
        } else {
            // Someone else already took the handle (a bounded wait in flight):
            // the thread's own completion is the only honest signal.
            self.join.wait_bounded(Duration::from_secs(5))?;
        }
        Ok(())
    }

    /// Asks the worker to stop and waits for its thread with a bound. A model
    /// request that never returns keeps the thread past the cancel signal; a
    /// caller that must not move the directory out from under a live worker
    /// (a workspace reset) learns that in time instead of waiting forever.
    /// On timeout the worker keeps shutting down on its own; the caller is
    /// told and keeps its own state (nothing is consumed here).
    pub fn request_shutdown_and_wait_bounded(&self, timeout: Duration) -> Result<(), String> {
        self.handle.cancel_current_turn();
        // A worker whose command channel is already closed has stopped: that
        // is the state this call wants, not a failure of it.
        if let Err(error) = self.handle.request_shutdown() {
            if error != "core_session_worker_stopped" {
                return Err(error);
            }
        }
        let Some(join) = self.join.take() else {
            return self.join.wait_bounded(timeout);
        };
        let shared = Arc::clone(&self.join);
        std::thread::spawn(move || {
            let joined = join.join();
            shared.mark(if joined.is_ok() {
                WorkerJoinState::Finished
            } else {
                WorkerJoinState::Panicked
            });
        });
        self.join.wait_bounded(timeout)
    }

    pub fn shutdown_detached(self) {
        self.handle.cancel_current_turn();
        let _ = self.handle.request_shutdown();
        let _ = self.join.take();
    }
}

impl Drop for CoreSessionWorker {
    fn drop(&mut self) {
        self.handle.cancel_current_turn();
        let _ = self.handle.request_shutdown();
        if let Some(join) = self.join.take() {
            let joined = join.join();
            self.join.mark(if joined.is_ok() {
                WorkerJoinState::Finished
            } else {
                WorkerJoinState::Panicked
            });
        }
    }
}

fn model_watchdog_event_sink(
    event_tx: Sender<CoreSessionWorkerEvent>,
) -> std::sync::Arc<dyn Fn(agent_core::ModelWatchdogReport) + Send + Sync> {
    // `Sender` is `Send` but not `Sync`; the sink may be invoked from more
    // than one watchdog thread over the worker's life, so share it behind a
    // mutex. The channel is unbounded: sending never blocks the watchdog.
    let event_tx = std::sync::Mutex::new(event_tx);
    std::sync::Arc::new(move |report| {
        if let Ok(event_tx) = event_tx.lock() {
            let _ = event_tx.send(CoreSessionWorkerEvent::ModelWatchdog { report });
        }
    })
}

struct WorkerTurnUi {
    event_tx: Sender<CoreSessionWorkerEvent>,
    session_id: String,
    context_id: String,
    worker_id: String,
    supplement_mailbox: Arc<Mutex<SupplementMailbox>>,
    /// Shared with the Host-facing handle: the handle delivers wakes, this
    /// side blocks on the receiver inside `wait_for_wake`.
    wait_event_slot: Arc<Mutex<WaitEventSlot>>,
    command_ids: Arc<Mutex<CoreCommandIdTracker>>,
    cancel_requested: Arc<AtomicBool>,
    manual_compact_requested: Arc<AtomicBool>,
    reply_rx: Receiver<TopicReply>,
    runtime: CoreSessionWorkerRuntime,
    current_turn_active: Option<Arc<AtomicBool>>,
    phase: Option<String>,
    accept_supplements: bool,
    user_supplement_model_dispatch_timeout: Duration,
    supplement_dispatch_timeout: Option<Duration>,
    continue_supplements_after_final_answer: bool,
    pending_runtime_updates: Arc<Mutex<Vec<PendingRuntimeUpdate>>>,
    model_route_slot: Arc<Mutex<ModelRouteSlot>>,
    interaction_profile: Option<agent_core::InteractionProfile>,
    /// Reasoning captured for the in-flight round; attached to the matching
    /// ModelResponse event for the debug dump and never shown as content.
    pending_debug_reasoning: Option<(u32, String, bool)>,
    /// Prompt composition measured for the request in flight; carried on the
    /// matching `ModelResponse` so the Host can anchor it to exact usage.
    pending_prompt_composition: Option<agent_core::PromptCompositionBreakdown>,
    /// The `TurnToken.turn_id` Core allocated for the Turn now running, taken
    /// from the Turn's first `Active` projection. It is the identity reported
    /// on `TurnStarted`/`TurnFinished` so the Host closes exactly the Turn
    /// Core finished; a zero-work cancellation never reaches a projection and
    /// reports the Host-registered pending id instead.
    active_core_turn_id: Option<String>,
    /// The `command_id` of the command that started the Turn now running; it
    /// rides the `TurnStarted` published from the first `Active` projection.
    starting_command_id: Option<String>,
}

fn toolgen_completion_instruction(protocol: ResponseProtocolKind) -> &'static str {
    match protocol {
        ResponseProtocolKind::Xml => TOOLGEN_XML_COMPLETION,
        ResponseProtocolKind::Json => TOOLGEN_JSON_COMPLETION,
    }
}

struct ToolGenRunner<'a, M: ModelClient> {
    core: &'a mut AgentCore,
    config: &'a mut ModelServiceConfig,
    workspace: &'a CoreSessionWorkerWorkspace,
    identity: &'a CoreSessionWorkerIdentity,
    ui: &'a mut WorkerTurnUi,
    profiler: &'a mut RuntimeProfiler,
    model_client: &'a mut M,
}

impl<M: ModelClient> ToolGenRunner<'_, M> {
    fn run(self, request: &ToolGenRequest) -> Result<TurnOutcome, String> {
        let Self {
            core,
            config,
            workspace,
            identity,
            ui,
            profiler,
            model_client,
        } = self;
        let repo = core.tool_repo();
        let before = repo.list()?;
        let draft = repo.create_draft()?;
        if let Err(error) = core.enable_toolgen_capability() {
            let _ = repo.discard_draft(&draft);
            return Err(error);
        }
        let system_instruction = format!(
        "{TOOLGEN_CONTEXT_INSTRUCTIONS}\n\n{}\n\nWrite the new tool files only in this temporary staging directory:\n{}\n\nExisting verified tools for this Session are available here:\n{}\n\nCurrent working directory:\n{}",
        toolgen_completion_instruction(config.response_protocol),
        draft.display(),
        repo.root().display(),
        core.current_prompt_cwd().display(),
    );
        core.submit_prompt_component(
            agent_core::PromptComponentRole::system(),
            "runtime_note",
            system_instruction,
            "toolgen_request",
        );
        ui.begin_toolgen_run(before.len());
        let mut input = request.user_instruction.clone().unwrap_or_default();
        let mut additional_context = None;
        let mut outcome = loop {
            let current = run_session_turn_with_model_client(
                core,
                config,
                TurnInput {
                    input: &input,
                    session: &identity.session_id,
                    audit_file: &workspace.audit_file,
                    runtime: &workspace.runtime,
                    run_bash_target: &workspace.run_bash_target,
                    additional_context: additional_context.as_deref(),
                    images: &[],
                },
                ui,
                Some(profiler),
                model_client,
            );
            if current.stop_summary.is_some() || !ui.continue_supplements_after_final_answer {
                // Same rule as a normal turn: a cancelled run already returned
                // its queued supplements at the cancel signal.
                let supplements = if ui.is_cancel_requested() {
                    Vec::new()
                } else {
                    ui.close_supplements_for_host_handoff()
                };
                if !supplements.is_empty() {
                    let _ = ui
                        .event_tx
                        .send(CoreSessionWorkerEvent::UnconsumedSupplements { supplements });
                }
                break current;
            }
            let supplements = ui.take_or_close_supplements_for_main_context();
            if supplements.is_empty() {
                break current;
            }
            input = supplements
                .iter()
                .map(|supplement| supplement.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            additional_context = agent_core::combine_additional_contexts(
                supplements
                    .iter()
                    .filter_map(|supplement| supplement.additional_context.as_deref())
                    .map(Some),
            );
        };
        core.disable_toolgen_capability();
        let after = match repo.list() {
            Ok(after) => after,
            Err(error) => {
                let _ = repo.discard_draft(&draft);
                ui.finish_toolgen_run(
                    before.len(),
                    None,
                    &outcome.toolgen_retrospect,
                    Some(&error),
                );
                return Err(error);
            }
        };
        let published = after.iter().find(|tool| {
            !before
                .iter()
                .any(|old| old.tool_id == tool.tool_id && old.updated_at_ms == tool.updated_at_ms)
        });
        if published.is_none() {
            let _ = repo.discard_draft(&draft);
            if outcome.toolgen_retrospect.trim().is_empty() {
                outcome.toolgen_retrospect = toolgen_failure_detail(&outcome)
                    .map(|detail| format!("ToolGen did not publish a verified tool: {detail}"))
                    .unwrap_or_else(|| "ToolGen did not publish a verified tool.".to_string());
            }
        }
        let completion_error = if published.is_none() {
            Some(
                toolgen_failure_detail(&outcome)
                    .unwrap_or_else(|| "toolgen_no_verified_tool".to_string()),
            )
        } else {
            None
        };
        ui.finish_toolgen_run(
            after.len(),
            published,
            &outcome.toolgen_retrospect,
            completion_error.as_deref(),
        );
        Ok(outcome)
    }
}

fn toolgen_failure_detail(outcome: &TurnOutcome) -> Option<String> {
    let summary = outcome.stop_summary.as_ref()?;
    Some(match &summary.detail {
        TurnStopDetail::ModelError { error } => error.clone(),
        TurnStopDetail::RoundLimit { max_rounds } => {
            format!("toolgen_round_limit_reached:max_rounds={max_rounds}")
        }
        TurnStopDetail::OutputLimit { current_tokens } => {
            format!("toolgen_output_limit_reached:current_tokens={current_tokens}")
        }
        TurnStopDetail::ProtocolRepairFailure {
            first_issue,
            final_issue,
            truncated,
        } => format!(
            "toolgen_protocol_repair_failed:first_issue={first_issue},final_issue={final_issue},truncated={truncated}"
        ),
        TurnStopDetail::TurnFinished { .. } => {
            format!("toolgen_run_stopped:{:?}", summary.stop_reason)
        }
        TurnStopDetail::None => format!("toolgen_run_stopped:{:?}", summary.stop_reason),
    })
}

fn replace_worker_model_service_config(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    replacement: ModelServiceConfig,
) {
    *config = replacement;
    sync_worker_model_service_config(core, config);
}

fn sync_worker_model_service_config(core: &mut AgentCore, config: &ModelServiceConfig) {
    core.set_max_llm_input_tokens(config.max_llm_input_tokens);
    core.set_response_protocol(config.response_protocol);

    let requirements = serde_json::to_string(&config.openai_compatible.requirements)
        .expect("model endpoint requirements serialize");
    let runtime_params = [
        ("TIMEM_MODEL", config.model.clone()),
        (
            "TIMEM_API_PROTOCOL",
            config.api_protocol.label().to_string(),
        ),
        (
            "TIMEM_RESPONSE_PROTOCOL",
            config.response_protocol.name().to_string(),
        ),
        ("TIMEM_BASE_URL", config.base_url.clone()),
        ("TIMEM_TIMEOUT", config.timeout_secs.to_string()),
        (
            "TIMEM_MAX_LLM_INPUT",
            config.max_llm_input_tokens.to_string(),
        ),
        (
            "TIMEM_MAX_LLM_OUTPUT",
            config.max_llm_output_tokens.to_string(),
        ),
        (
            "TIMEM_MODEL_CATALOG_ID",
            config
                .openai_compatible
                .catalog_id
                .clone()
                .unwrap_or_default(),
        ),
        ("TIMEM_MODEL_REQUIREMENTS", requirements),
        (
            "TIMEM_ENABLE_THINKING",
            config
                .openai_compatible
                .enable_thinking
                .map(|value| value.to_string())
                .unwrap_or_default(),
        ),
        (
            "TIMEM_REASONING_EFFORT",
            config
                .openai_compatible
                .reasoning_effort
                .clone()
                .unwrap_or_default(),
        ),
        ("TIMEM_STREAM", config.openai_compatible.stream.to_string()),
        (
            "TIMEM_OPENAI_CACHE_MODE",
            config.openai_compatible.cache_mode.label().to_string(),
        ),
        (
            "TIMEM_TOOL_CALL_MODE",
            config.interaction.tool_call_mode.label().to_string(),
        ),
        (
            "TIMEM_PARALLEL_TOOL_CALLS",
            config.interaction.parallel_tool_calls.label().to_string(),
        ),
    ];
    for (key, value) in runtime_params {
        core.set_self_tool_runtime_param(key, value);
    }
    core.notify_runtime_config_changed();
}

fn apply_worker_runtime_update(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    update: PendingRuntimeUpdate,
) {
    use agent_core::RuntimeConfigField;

    match update {
        PendingRuntimeUpdate::Config { field, value } => match field {
            RuntimeConfigField::Model => {
                config.model = value;
                core.set_self_tool_runtime_param(field.label(), config.model.clone());
            }
            RuntimeConfigField::ApiProtocol => {
                if let Ok(protocol) = agent_core::parse_api_protocol(&value) {
                    config.api_protocol = protocol;
                    core.set_self_tool_runtime_param(field.label(), config.api_protocol.label());
                }
            }
            RuntimeConfigField::ResponseProtocol => {
                config.response_protocol = agent_core::ResponseProtocolKind::from_name(&value);
                core.set_response_protocol(config.response_protocol);
                core.set_self_tool_runtime_param(field.label(), config.response_protocol.name());
            }
            RuntimeConfigField::BaseUrl => {
                config.base_url = value;
                core.set_self_tool_runtime_param(field.label(), config.base_url.clone());
            }
            RuntimeConfigField::MaxInput => {
                if let Some(tokens) = agent_core::parse_token_count(&value) {
                    let tokens = tokens.max(3_000);
                    config.max_llm_input_tokens = tokens;
                    core.set_max_llm_input_tokens(tokens);
                    core.set_self_tool_runtime_param(field.label(), tokens.to_string());
                }
            }
            RuntimeConfigField::MaxOutput => {
                if let Some(tokens) = agent_core::parse_token_count(&value) {
                    config.max_llm_output_tokens = tokens.max(512);
                    core.set_self_tool_runtime_param(
                        field.label(),
                        config.max_llm_output_tokens.to_string(),
                    );
                }
            }
            RuntimeConfigField::WorkInstructions => {
                core.set_self_tool_runtime_param(field.label(), value);
            }
            RuntimeConfigField::IncludeReasoningInContext => {
                let on = match value.trim().to_ascii_lowercase().as_str() {
                    "on" | "true" | "1" | "enabled" => Some(true),
                    "off" | "false" | "0" | "disabled" => Some(false),
                    _ => None,
                };
                if let Some(on) = on {
                    core.set_include_reasoning_in_context(on);
                    core.set_self_tool_runtime_param(field.label(), if on { "on" } else { "off" });
                }
            }
        },
        PendingRuntimeUpdate::OpenAiCompatible { key, value } => {
            if agent_core::apply_openai_compatible_env_value(
                &mut config.openai_compatible,
                &key,
                &value,
            )
            .unwrap_or(false)
            {
                core.set_self_tool_runtime_param(&key, value);
            }
        }
        PendingRuntimeUpdate::MaxRounds(max_rounds) => core.set_max_rounds(max_rounds),
        PendingRuntimeUpdate::ModelToolResultBytes(max_bytes) => {
            let _ = core.set_model_tool_result_bytes(max_bytes);
        }
        PendingRuntimeUpdate::ContextCompressThresholdPercent(percent) => {
            let _ = core.set_context_compress_threshold_percent(percent);
        }
        PendingRuntimeUpdate::UserSystemPrompt(_)
        | PendingRuntimeUpdate::TeamSystemPrompt(_)
        | PendingRuntimeUpdate::RoleSystemPrompt(_)
        | PendingRuntimeUpdate::ExternalReplyGuidance(_) => {}
    }
    core.notify_runtime_config_changed();
}

impl WorkerTurnUi {
    fn enqueue_topics(&mut self, events: &[CoreTopicEvent]) -> bool {
        let events = self
            .runtime
            .enrich_topic_events(
                &self.session_id,
                events.to_vec(),
                self.current_turn_active.as_ref(),
            )
            .into_iter()
            .map(|mut event| {
                event.session_id = self.session_id.clone();
                if let Some(phase) = self.phase.as_deref() {
                    event.topic.attributes["runtime_phase"] = serde_json::json!(phase);
                    event.payload["runtime_phase"] = serde_json::json!(phase);
                }
                event.with_worker_scope(&self.context_id, &self.worker_id)
            })
            .collect();
        self.event_tx
            .send(CoreSessionWorkerEvent::Topics(events))
            .is_ok()
    }

    fn wait_for_topic_reply(
        &self,
        event: CoreTopicEvent,
        timeout: Option<Duration>,
    ) -> Option<agent_core::TopicReply> {
        self.event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event.clone()]))
            .ok()?;
        let deadline = timeout.map(|t| Instant::now() + t);
        while !self.cancel_requested.load(Ordering::SeqCst) {
            let poll = Duration::from_millis(50);
            let wait = match deadline {
                Some(end) => end.checked_duration_since(Instant::now())?.min(poll),
                None => poll,
            };
            match self.reply_rx.recv_timeout(wait) {
                Ok(reply) if agent_core::resolve_topic_reply(&event, None, &reply).is_ok() => {
                    return Some(reply)
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        None
    }
}

impl WorkerTurnUi {
    fn take_pending_model_service_route(
        &mut self,
        select: impl FnOnce(&ModelServiceConfig, &[ModelServiceConfig]) -> Option<usize>,
    ) -> Option<(ModelServiceConfig, Vec<ModelServiceConfig>)> {
        let mut slot = self.model_route_slot.lock().ok()?;
        let (config, failover) = slot.route.as_ref()?;
        let selected = select(config, failover)?;
        if selected > failover.len() {
            return None;
        }
        let (config, mut failover) = slot.route.take()?;
        if selected == 0 {
            return Some((config, failover));
        }
        // The remaining chain keeps its relative order. Core owns availability
        // and removes the routes already exhausted for this round.
        let active = failover.remove(selected - 1);
        failover.insert(0, config);
        Some((active, failover))
    }

    fn take_model_tool_result_bytes_update(&mut self) -> Option<usize> {
        let Ok(mut updates) = self.pending_runtime_updates.lock() else {
            return None;
        };
        let mut newest = None;
        updates.retain(|update| match update {
            PendingRuntimeUpdate::ModelToolResultBytes(max_bytes) => {
                newest = Some(*max_bytes);
                false
            }
            _ => true,
        });
        newest
    }
}

impl TurnUi for WorkerTurnUi {
    fn supports_wait_event(&self) -> bool {
        true
    }

    fn wait_for_wake(
        &mut self,
        request: agent_core::WaitEventRequest,
        pending_job: &dyn Fn() -> bool,
        effective_context: &dyn Fn(agent_core::WaitEventContext<'_>) -> bool,
    ) -> agent_core::WaitEventResult {
        use agent_core::{WaitEventContext as Context, WaitEventResult as Result};
        let started = Instant::now();
        let (tx, rx) = mpsc::sync_channel(1);
        {
            // Same lock order as append → signal. Preexisting input and
            // live admission cannot both signal for the same record.
            let Ok(mailbox) = self.supplement_mailbox.lock() else {
                return Result::Concurrent;
            };
            // Compare the current resident candidate while holding its owner,
            // but never parse while holding the wait slot.
            let resident_changed = mailbox
                .resident_work_refresh
                .as_deref()
                .is_some_and(|work| effective_context(Context::ResidentWork(work)));
            let Ok(mut slot) = self.wait_event_slot.lock() else {
                return Result::Concurrent;
            };
            if slot.active.is_some() {
                return Result::Concurrent;
            }
            slot.active = Some(ActiveWait {
                tx,
                signaled: false,
            });
            // Revocation is independent of the mailbox lock. Observe queued
            // input eligibility at selection, not before taking the slot.
            if mailbox.has_pending_input() || resident_changed {
                let _ = slot.deliver();
            }
        }
        // Settings are entry-only. Keep the pending owner through selection so
        // a replacement that wins this lock is the one checked. The normal
        // request build still takes whatever is latest; the latch pins nothing.
        if let Ok(updates) = self.pending_runtime_updates.lock() {
            let changed = updates.iter().any(|update| {
                let candidate = match update {
                    PendingRuntimeUpdate::UserSystemPrompt(text) => Context::UserSystemPrompt(text),
                    PendingRuntimeUpdate::TeamSystemPrompt(text) => Context::TeamSystemPrompt(text),
                    PendingRuntimeUpdate::RoleSystemPrompt(text) => Context::RoleSystemPrompt(text),
                    PendingRuntimeUpdate::ExternalReplyGuidance(guidance) => {
                        Context::ExternalReplyGuidance(*guidance)
                    }
                    _ => return false,
                };
                effective_context(candidate)
            });
            if changed {
                if let Ok(mut slot) = self.wait_event_slot.lock() {
                    let _ = slot.deliver();
                }
            }
        }
        // Completion publication can hold its gate while notifying the slot.
        // Probe only after releasing both pending owners and the slot.
        if !self.cancel_requested.load(Ordering::SeqCst) && pending_job() {
            if let Ok(mut slot) = self.wait_event_slot.lock() {
                let _ = slot.deliver();
            }
        }
        #[cfg(test)]
        WAIT_AFTER_PROBE_HOOK.with(|hook| {
            if let Some(f) = hook.take() {
                f();
            }
        });
        let observed = if self.cancel_requested.load(Ordering::SeqCst) {
            None
        } else {
            rx.recv_timeout(request.timeout.saturating_sub(started.elapsed()))
                .ok()
        };
        // A delivery that wins the close lock is visible even at timeout.
        // Otherwise the producer continues normally with no active wait.
        let at_close = self.wait_event_slot.lock().ok().and_then(|mut slot| {
            slot.active.take();
            rx.try_recv().ok()
        });
        if self.cancel_requested.load(Ordering::SeqCst) {
            Result::Cancelled
        } else if observed.or(at_close).is_some() {
            Result::EventReceived
        } else {
            Result::Timeout
        }
    }

    fn apply_pending_model_service_route(
        &mut self,
        core: &mut AgentCore,
        config: &mut ModelServiceConfig,
        failover: &mut Vec<ModelServiceConfig>,
    ) -> bool {
        let Some((replacement, replacement_failover)) =
            WorkerTurnUi::take_pending_model_service_route(self, |_, _| Some(0))
        else {
            return false;
        };
        replace_worker_model_service_config(core, config, replacement);
        *failover = replacement_failover;
        true
    }

    fn take_pending_model_service_route(
        &mut self,
        select: &mut dyn FnMut(&ModelServiceConfig, &[ModelServiceConfig]) -> Option<usize>,
    ) -> Option<(ModelServiceConfig, Vec<ModelServiceConfig>)> {
        WorkerTurnUi::take_pending_model_service_route(self, select)
    }

    fn on_model_service_route_applied(
        &mut self,
        core: &mut AgentCore,
        config: &ModelServiceConfig,
    ) {
        sync_worker_model_service_config(core, config);
    }

    fn on_turn_projection(&mut self, projection: &agent_core::TurnProjection) {
        if let agent_core::TurnProjection::Active(active) = projection {
            // The token is allocated before the first model request; publish
            // the authoritative start here (once per Turn) instead of letting
            // the worker loop guess an id before Core has one.
            if self.active_core_turn_id.is_none() {
                // Bind once. Mid-request projections must never wait for a
                // supplement producer that may itself be awaiting model parse.
                if let Ok(mut mailbox) = self.supplement_mailbox.lock() {
                    if mailbox.accepting
                        && !active.stop_requested
                        && !self.cancel_requested.load(Ordering::SeqCst)
                        && active.input_admission == agent_core::TurnInputAdmission::Open
                    {
                        mailbox.live_mcp.set_turn(Some(&active.token.turn_id));
                    }
                }
                self.active_core_turn_id = Some(active.token.turn_id.clone());
                let _ = self.event_tx.send(CoreSessionWorkerEvent::TurnStarted {
                    command_id: self.starting_command_id.take(),
                    turn_id: active.token.turn_id.clone(),
                });
            }
        }
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::TurnProjection(projection.clone()));
    }

    fn take_user_system_prompt_update(&mut self) -> Option<String> {
        let mut pending = self.pending_runtime_updates.lock().ok()?;
        let index = pending
            .iter()
            .position(|update| matches!(update, PendingRuntimeUpdate::UserSystemPrompt(_)))?;
        match pending.remove(index) {
            PendingRuntimeUpdate::UserSystemPrompt(text) => Some(text),
            _ => unreachable!("matched user system prompt update"),
        }
    }

    fn take_team_system_prompt_update(&mut self) -> Option<String> {
        let mut pending = self.pending_runtime_updates.lock().ok()?;
        let index = pending
            .iter()
            .position(|update| matches!(update, PendingRuntimeUpdate::TeamSystemPrompt(_)))?;
        match pending.remove(index) {
            PendingRuntimeUpdate::TeamSystemPrompt(text) => Some(text),
            _ => unreachable!("matched team system prompt update"),
        }
    }

    fn take_role_system_prompt_update(&mut self) -> Option<String> {
        let mut pending = self.pending_runtime_updates.lock().ok()?;
        let index = pending
            .iter()
            .position(|update| matches!(update, PendingRuntimeUpdate::RoleSystemPrompt(_)))?;
        match pending.remove(index) {
            PendingRuntimeUpdate::RoleSystemPrompt(text) => Some(text),
            _ => unreachable!("matched role system prompt update"),
        }
    }

    fn take_external_reply_guidance_update(&mut self) -> Option<agent_core::ExternalReplyGuidance> {
        let mut pending = self.pending_runtime_updates.lock().ok()?;
        let index = pending
            .iter()
            .position(|update| matches!(update, PendingRuntimeUpdate::ExternalReplyGuidance(_)))?;
        match pending.remove(index) {
            PendingRuntimeUpdate::ExternalReplyGuidance(guidance) => Some(guidance),
            _ => unreachable!("matched external reply guidance update"),
        }
    }

    fn take_resident_work_refresh(&mut self) -> Option<String> {
        self.supplement_mailbox
            .lock()
            .ok()?
            .resident_work_refresh
            .take()
    }

    fn take_live_mcp_update(&mut self) -> Option<agent_core::mcp::PreparedMcpUpdate> {
        let mut mailbox = self.supplement_mailbox.lock().ok()?;
        let update = mailbox.live_mcp.pending.take();
        if self.cancel_requested.load(Ordering::SeqCst) {
            return None;
        }
        update
    }

    fn apply_pending_runtime_updates(
        &mut self,
        core: &mut AgentCore,
        config: &mut ModelServiceConfig,
    ) -> bool {
        let updates =
            self.pending_runtime_updates
                .lock()
                .map(|mut updates| {
                    let (deferred, applicable) = std::mem::take(&mut *updates)
                        .into_iter()
                        .partition(|update| {
                            matches!(
                                update,
                                PendingRuntimeUpdate::ModelToolResultBytes(_)
                                    | PendingRuntimeUpdate::UserSystemPrompt(_)
                                    | PendingRuntimeUpdate::TeamSystemPrompt(_)
                                    | PendingRuntimeUpdate::RoleSystemPrompt(_)
                            )
                        });
                    *updates = deferred;
                    applicable
                })
                .unwrap_or_default();
        let changed = !updates.is_empty();
        for update in updates {
            apply_worker_runtime_update(core, config, update);
        }
        changed
    }

    fn take_model_tool_result_bytes_update(&mut self) -> Option<usize> {
        WorkerTurnUi::take_model_tool_result_bytes_update(self)
    }

    fn is_cancel_requested(&mut self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    fn take_cancel_request(&mut self) -> bool {
        self.cancel_requested.swap(false, Ordering::SeqCst)
    }

    fn take_manual_context_compress_request(&mut self) -> bool {
        self.manual_compact_requested.swap(false, Ordering::SeqCst)
    }

    fn drain_user_supplements_with_context(&mut self) -> Vec<agent_core::UserSupplement> {
        self.supplement_dispatch_timeout = None;
        if !self.accept_supplements {
            return Vec::new();
        }
        self.supplement_mailbox
            .lock()
            .map(|mut mailbox| {
                // The request-input capture boundary (T0 for `wait_event`)
                // is THIS take, under the mailbox lock: every record pushed
                // before it is applied here, every record pushed after it
                // stays in the queue and is what a later wait reports as
                // pending input. No timestamp is stored — the queue's
                // membership under the same lock IS the baseline.
                self.accept_queued_supplements(std::mem::take(&mut mailbox.queue))
            })
            .unwrap_or_default()
    }

    fn take_user_supplement_model_dispatch_timeout(&mut self) -> Option<Duration> {
        if !self.accept_supplements {
            self.supplement_dispatch_timeout = None;
            return None;
        }
        if self.supplement_dispatch_timeout.is_some() {
            return self.supplement_dispatch_timeout;
        }
        let timeout = self.supplement_mailbox.lock().ok().and_then(|mailbox| {
            let oldest = mailbox.queue.first()?;
            let waited = oldest.queued_at.elapsed();
            let threshold = if oldest.manual_context_compress {
                MANUAL_CONTEXT_COMPRESS_DISPATCH_TIMEOUT
            } else {
                self.user_supplement_model_dispatch_timeout
            };
            (waited >= threshold).then_some(waited)
        });
        self.supplement_dispatch_timeout = timeout;
        timeout
    }

    fn continue_supplements_after_final_answer(&self) -> bool {
        self.continue_supplements_after_final_answer
    }

    fn on_model_api_request(
        &mut self,
        round: u32,
        request: &agent_core::ModelInteractionRequest,
        api_payload: &serde_json::Value,
    ) {
        let _ = self.event_tx.send(CoreSessionWorkerEvent::ModelRequest {
            round,
            emitted_at_ms: unix_timestamp_ms(),
            prompt: request.rendered_prompt.clone(),
            interaction_profile: self.interaction_profile.clone(),
            interaction_request: Some(Box::new(request.clone())),
            api_payload: Some(Box::new(api_payload.clone())),
        });
    }

    fn on_reasoning_upgrade(
        &mut self,
        upgrade: Option<agent_core::model_requirements::ReasoningUpgrade>,
    ) {
        if let Some(upgrade) = upgrade {
            let _ = self
                .event_tx
                .send(CoreSessionWorkerEvent::ReasoningUpgrade(upgrade));
        }
    }

    fn on_model_request_completed(
        &mut self,
        round: u32,
        latency: Duration,
        ttft: Option<Duration>,
    ) {
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::ModelRequestCompleted {
                round,
                latency,
                ttft,
            });
    }

    fn on_model_response_parsed(&mut self, tool_count: usize) {
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::ModelResponseParsed { tool_count });
    }

    fn on_interaction_profile(&mut self, profile: &agent_core::InteractionProfile) {
        self.interaction_profile = Some(profile.clone());
    }

    fn on_persisted_capability_probe(
        &mut self,
        identity: &agent_core::CapabilityProbeIdentity,
        record: Option<&agent_core::PersistedCapabilityProbe>,
    ) {
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::CapabilityProbePersistence {
                identity: identity.clone(),
                record: record.cloned(),
            });
    }

    fn on_persisted_native_compaction_observation(
        &mut self,
        endpoint_id: &str,
        observation: Option<&agent_core::NativeCompactionObservation>,
    ) {
        let _ = self.event_tx.send(
            CoreSessionWorkerEvent::NativeCompactionObservationPersistence {
                endpoint_id: endpoint_id.to_string(),
                observation: observation.cloned(),
            },
        );
    }

    fn on_model_interaction_reasoning(&mut self, round: u32, reasoning: &str, truncated: bool) {
        self.pending_debug_reasoning = Some((round, reasoning.to_string(), truncated));
    }

    fn on_prompt_composition(&mut self, composition: &agent_core::PromptCompositionBreakdown) {
        self.pending_prompt_composition = Some(composition.clone());
    }

    fn on_model_interaction_response(&mut self, round: u32, response: &agent_core::LlmResponse) {
        let (reasoning, reasoning_truncated) = match self.pending_debug_reasoning.take() {
            Some((pending_round, reasoning, truncated)) if pending_round == round => {
                (reasoning, truncated)
            }
            _ => (String::new(), false),
        };
        let _ = self.event_tx.send(CoreSessionWorkerEvent::ModelResponse {
            round,
            usage: response.usage.clone(),
            content: response.content.clone(),
            reasoning,
            reasoning_truncated,
            tool_calls: response.tool_calls.clone(),
            truncated: response.truncated,
            runtime_phase: self.phase.clone(),
            composition: self.pending_prompt_composition.take(),
        });
    }

    fn post_local_content(&mut self, event: &CoreTopicEvent) -> bool {
        self.enqueue_topics(std::slice::from_ref(event))
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.enqueue_topics(events);
    }
    fn on_model_error(&mut self, error: &str) {
        let _ = self.event_tx.send(CoreSessionWorkerEvent::ModelError {
            error: error.to_string(),
        });
    }

    fn on_model_retry(&mut self, attempt: u32, max_attempts: u32, delay: Duration, error: &str) {
        let _ = self.event_tx.send(CoreSessionWorkerEvent::ModelRetry {
            attempt,
            max_attempts,
            delay,
            error: error.to_string(),
        });
    }

    fn request_host_decision_topic(
        &mut self,
        _session: &str,
        request: HostDecisionRequest,
    ) -> HostDecision {
        let mut event = request
            .topic_event(&self.session_id)
            .with_worker_scope(&self.context_id, &self.worker_id);
        if let Some(phase) = self.phase.as_deref() {
            event.topic.attributes["runtime_phase"] = serde_json::json!(phase);
            event.payload["runtime_phase"] = serde_json::json!(phase);
        }
        self.wait_for_topic_reply(event, request.timeout())
            .map(|reply| reply.decision)
            .unwrap_or_else(|| request.safe_default().into())
    }

    fn request_diagram_review(&mut self, event: &CoreTopicEvent) -> Option<agent_core::TopicReply> {
        if event.topic.name != agent_core::diagram::REVIEW {
            return None;
        }
        let mut scoped = event
            .clone()
            .with_worker_scope(&self.context_id, &self.worker_id);
        scoped.session_id = self.session_id.clone();
        // Bounded probe: no client (shell, disconnected browser) must not park
        // the worker; the static validation then stands as the verdict.
        let mut reply = self.wait_for_topic_reply(scoped, Some(RENDER_PROBE_TIMEOUT))?;
        // The agent may be a fork; only translate back after checking the
        // external session, worker channel, topic and exact request id.
        reply.session_id = event.session_id.clone();
        Some(reply)
    }

    fn endpoint_command(
        &mut self,
        command: agent_core::endpoint::Command,
    ) -> Result<serde_json::Value, String> {
        let turn_id = self
            .supplement_mailbox
            .lock()
            .ok()
            .and_then(|mailbox| mailbox.live_mcp.turn_id.clone());
        let (reply, rx) = mpsc::sync_channel(1);
        let expires = Instant::now() + Duration::from_secs(10);
        self.event_tx
            .send(CoreSessionWorkerEvent::EndpointCommand {
                turn_id,
                command,
                reply,
                expires,
                cancelled: self.cancel_requested.clone(),
            })
            .map_err(|_| "endpoint_host_unavailable")?;
        while !self.cancel_requested.load(Ordering::SeqCst) {
            let wait = expires
                .checked_duration_since(Instant::now())
                .ok_or("endpoint_result_unknown_check_before_retry")?;
            match rx.recv_timeout(wait.min(Duration::from_millis(50))) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("endpoint_result_unknown_check_before_retry".into())
                }
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
        Err("endpoint_cancelled".into())
    }

    fn confirm_endpoint(&mut self, event: &CoreTopicEvent) -> HostDecision {
        if event.topic.name != agent_core::endpoint::CONFIRM || event.request_id().is_none() {
            return HostDecision::Decline;
        }
        let mut event = event
            .clone()
            .with_worker_scope(&self.context_id, &self.worker_id);
        event.session_id = self.session_id.clone();
        self.wait_for_topic_reply(event, Some(agent_core::endpoint::CONFIRM_TIMEOUT))
            .map_or(HostDecision::Decline, |reply| reply.decision)
    }

    /// Submits one external reply draft to the Host and waits briefly for its
    /// receipt. The receipt only reports whether the draft was bound to a live
    /// pending request; delivery is the Host's policy.
    fn request_external_reply(
        &mut self,
        event: &CoreTopicEvent,
    ) -> Option<agent_core::ExternalReplyReceipt> {
        let mut event = event.clone();
        event.session_id = self.session_id.clone();
        if let Some(phase) = self.phase.as_deref() {
            event.topic.attributes["runtime_phase"] = serde_json::json!(phase);
            event.payload["runtime_phase"] = serde_json::json!(phase);
        }
        let event = event.with_worker_scope(&self.context_id, &self.worker_id);
        let request_id = event.payload["request_id"].as_str().map(str::to_owned)?;
        if self
            .event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event.clone()]))
            .is_err()
        {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if self.cancel_requested.load(Ordering::SeqCst) {
                return None;
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            match self
                .reply_rx
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(reply) => {
                    if reply.topic_name == event.topic.name
                        && reply.payload["request_id"].as_str() == Some(request_id.as_str())
                    {
                        let status = reply
                            .payload
                            .get("status")
                            .and_then(|value| value.as_str())
                            .unwrap_or("request_closed")
                            .to_string();
                        let accepted = reply
                            .payload
                            .get("accepted")
                            .and_then(|value| value.as_bool())
                            .unwrap_or(status == "recorded");
                        // `closed` is the Host's explicit word; absent means
                        // "not closed", so a non-final note keeps the key.
                        let closed = reply
                            .payload
                            .get("closed")
                            .and_then(|value| value.as_bool())
                            .unwrap_or(false);
                        return Some(agent_core::ExternalReplyReceipt {
                            accepted,
                            closed,
                            status,
                        });
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Hands one posted `choice` question to the Host without waiting for the
    /// pick; the pick is submitted later as a new user message. Returns false
    /// only when no Host is attached to receive topics.
    fn post_choice(&mut self, event: &CoreTopicEvent) -> bool {
        let mut event = event.clone();
        event.session_id = self.session_id.clone();
        if let Some(phase) = self.phase.as_deref() {
            event.topic.attributes["runtime_phase"] = serde_json::json!(phase);
            event.payload["runtime_phase"] = serde_json::json!(phase);
        }
        let event = event.with_worker_scope(&self.context_id, &self.worker_id);
        self.event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event]))
            .is_ok()
    }

    /// Sends a mailbox send topic and waits for the Host-owned mailbox ledger
    /// to answer with the mail id it assigned. Topic delivery is asynchronous,
    /// so the action result can only name the runtime id after this handshake.
    fn request_mail_send(&mut self, event: &CoreTopicEvent) -> Option<agent_core::MailSendReply> {
        let mut event = event.clone();
        event.session_id = self.session_id.clone();
        if let Some(phase) = self.phase.as_deref() {
            event.topic.attributes["runtime_phase"] = serde_json::json!(phase);
            event.payload["runtime_phase"] = serde_json::json!(phase);
        }
        let event = event.with_worker_scope(&self.context_id, &self.worker_id);
        if self
            .event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event.clone()]))
            .is_err()
        {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if self.cancel_requested.load(Ordering::SeqCst) {
                return None;
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            match self
                .reply_rx
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(reply) => {
                    if reply.topic_name == event.topic.name
                        && reply.request_id.as_deref() == event.request_id()
                    {
                        return reply
                            .payload
                            .get("mail_id")
                            .and_then(|value| value.as_str())
                            .map(|mail_id| agent_core::MailSendReply {
                                mail_id: mail_id.to_string(),
                                initially_read: reply
                                    .payload
                                    .get("initially_read")
                                    .and_then(|value| value.as_bool())
                                    .unwrap_or(false),
                                accepted_count: reply.payload["accepted_count"]
                                    .as_u64()
                                    .and_then(|n| usize::try_from(n).ok()),
                                failed_recipients: reply.payload["failed_recipients"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect(),
                                unresolved_team_members: reply.payload["unresolved_team_members"]
                                    .as_u64()
                                    .and_then(|n| usize::try_from(n).ok())
                                    .unwrap_or_default(),
                                error: reply
                                    .payload
                                    .get("error")
                                    .and_then(|value| value.as_str())
                                    .filter(|value| !value.is_empty())
                                    .map(str::to_string),
                            });
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl agent_core::ActionRuntime for WorkerTurnUi {
    fn should_cancel(&mut self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        TurnUi::on_core_topic_events(self, events);
    }
}

impl WorkerTurnUi {
    fn accept_queued_supplements(
        &self,
        queued: Vec<QueuedSupplement>,
    ) -> Vec<agent_core::UserSupplement> {
        let mut supplements = Vec::new();
        for queued in queued {
            if queued
                .revoked
                .as_ref()
                .is_some_and(|token| token.is_revoked())
            {
                // Revoked by the Host before it reached the model: never
                // accepted, so no ack; the reservation is released so the
                // same command id can be resubmitted.
                if let Some(command_id) = queued.command_id.as_deref() {
                    if let Ok(mut command_ids) = self.command_ids.lock() {
                        command_ids.rollback(command_id);
                    }
                }
                continue;
            }
            if let Some(command_id) = queued.command_id {
                publish_command_accepted(&self.event_tx, &self.command_ids, command_id);
            }
            if queued.manual_context_compress {
                self.manual_compact_requested.store(true, Ordering::SeqCst);
                continue;
            }
            let images = queued.images;
            let revoked = queued.revoked;
            supplements.push(
                if queued.system_input {
                    agent_core::UserSupplement::runtime(queued.text, queued.additional_context)
                } else {
                    agent_core::UserSupplement::new(queued.text, queued.additional_context)
                }
                .with_images(images),
            );
            if let Some(last) = supplements.last_mut() {
                last.external_request_id = queued.external_request_id;
                // Core decides answerability from the token at registration;
                // Session never keeps a closed-key history.
                last.revoked = revoked;
            }
        }
        supplements
    }

    fn take_or_close_supplements_for_main_context(&mut self) -> Vec<agent_core::UserSupplement> {
        self.supplement_dispatch_timeout = None;
        self.supplement_mailbox
            .lock()
            .map(|mut mailbox| {
                let supplements = std::mem::take(&mut mailbox.queue);
                if supplements.is_empty() {
                    mailbox.accepting = false;
                    mailbox.resident_work_refresh = None;
                    mailbox.live_mcp.set_turn(None);
                }
                self.accept_queued_supplements(supplements)
            })
            .unwrap_or_default()
    }

    fn close_supplements_for_host_handoff(&mut self) -> Vec<UnconsumedSupplement> {
        self.supplement_dispatch_timeout = None;
        close_supplements_for_host_handoff_into(
            &self.supplement_mailbox,
            &self.command_ids,
            &self.event_tx,
            &self.manual_compact_requested,
        )
    }

    fn begin_toolgen_run(&mut self, tool_count: usize) {
        self.phase = Some("toolgen".to_string());
        let event = agent_core::toolgen_topic_event(
            &self.session_id,
            "started",
            tool_count,
            None,
            None,
            None,
        )
        .with_worker_scope(&self.context_id, &self.worker_id);
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event]));
    }

    fn finish_toolgen_run(
        &mut self,
        tool_count: usize,
        tool: Option<&agent_core::ToolSummary>,
        retrospect: &str,
        error: Option<&str>,
    ) {
        let phase = if error.is_some() || tool.is_none() {
            "failed"
        } else {
            "published"
        };
        let event = agent_core::toolgen_topic_event(
            &self.session_id,
            phase,
            tool_count,
            tool,
            (!retrospect.trim().is_empty()).then_some(retrospect.trim()),
            error,
        )
        .with_worker_scope(&self.context_id, &self.worker_id);
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event]));
        self.phase = None;
    }

    fn emit_toolgen_failure(&mut self, error: &str, tool_count: usize) {
        let event = agent_core::toolgen_topic_event(
            &self.session_id,
            "failed",
            tool_count,
            None,
            None,
            Some(error),
        )
        .with_worker_scope(&self.context_id, &self.worker_id);
        let _ = self
            .event_tx
            .send(CoreSessionWorkerEvent::Topics(vec![event]));
    }
}

#[cfg(test)]
#[path = "../tests/unit/session_worker_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/message_queue_tests.rs"]
mod message_queue_tests;
