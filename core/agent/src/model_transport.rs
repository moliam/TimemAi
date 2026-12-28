use crate::{
    append_audit_event, interpret_model_http_response, model_request_audit_event,
    model_response_audit_event, prepare_model_http_request, prepare_model_interaction_http_request,
    without_openai_compatible_cache_control, ApiProtocol, LlmResponse, ModelClient,
    ModelHttpResponseInterpretation, ModelInteractionRequest, ModelServiceConfig,
    NativeCompactionFailure, OpenAiCompatibleCacheMode, PreparedModelHttpRequest,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Certificate, StatusCode, Url};
use std::cell::RefCell;
use std::future::Future;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::{Builder, Runtime};
use tokio::time::sleep;

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_MODEL_REQUEST_BYTES: usize = 32 * 1024 * 1024;
const MAX_MODEL_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MODEL_REDIRECTS: usize = 10;
const MAX_PRIVATE_CA_PEM_BYTES: usize = 256 * 1024;

/// A model request's inactivity budget grows with its input: prompt prefill
/// and the provider's reasoning queue scale with the number of input tokens,
/// so a fixed base timeout fails large requests that the provider would serve.
/// Each step adds ten seconds once the input passes another 20K tokens.
const ADAPTIVE_TIMEOUT_INPUT_STEP_TOKENS: u64 = 20_000;
const ADAPTIVE_TIMEOUT_STEP_SECS: u64 = 10;
/// Hard ceiling for the adaptive budget. An explicit larger base is user
/// intent and is never shortened.
const ADAPTIVE_TIMEOUT_MAX_SECS: u64 = 300;

/// Grace the watchdog allows beyond the inactivity budget before it declares
/// the transport wedged. The inactivity timer itself fires exactly at the
/// budget when the runtime is polled; the watchdog only matters when the
/// transport thread is not reaching its poll point, so a small grace avoids
/// racing a healthy timeout.
pub(crate) const WATCHDOG_GRACE: Duration = Duration::from_secs(10);
/// Upper bound on rows in a `model_watchdog` event's `thread_states`; the
/// transport thread's own row is always kept when present.
const MAX_WATCHDOG_THREAD_STATES: usize = 64;
/// Transport stages reported by the watchdog. Updated at every synchronous
/// step around `block_on` and inside the two callbacks that run on the
/// transport thread, so a wedge can be attributed to the exact step.
const STAGE_CLIENT: &str = "client_for";
const STAGE_REQUEST_BODY: &str = "request_body";
const STAGE_RESPONSE_HEADERS: &str = "block_on:response_headers";
const STAGE_RESPONSE_BODY: &str = "block_on:response_body";
const STAGE_SHOULD_CANCEL: &str = "should_cancel";
const STAGE_ON_CONTENT: &str = "on_content";

thread_local! {
    static THREAD_HTTP_MODEL_CLIENT: RefCell<HttpModelClient> =
        RefCell::new(HttpModelClient::default());
}

/// Typed diagnosis the transport watchdog emits when it declares the
/// transport thread wedged. Mirrors the `model_watchdog` audit event; the
/// per-thread rows are structured kernel facts (`tid`, `comm`, `wchan`,
/// `syscall`, `running`, `is_transport_thread`), never flattened text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelWatchdogReport {
    /// Last synchronous stage the transport thread entered.
    pub stage: String,
    /// Kernel thread id of the transport thread (Linux; `None` elsewhere).
    pub transport_tid: Option<u64>,
    /// Bounded kernel-side state of the process's threads; the transport
    /// thread's own row is always kept when present.
    pub thread_states: Vec<serde_json::Value>,
    /// Whether `thread_states` dropped rows because of the cap.
    pub thread_states_truncated: bool,
    /// Time since the watchdog started, i.e. since the request dispatched.
    pub elapsed_ms: u64,
    /// Effective inactivity timeout (seconds) the request ran under.
    pub timeout_secs: u64,
    /// The `audit_request_id` of the request *last* dispatched by this
    /// execute, so the report pairs with that `llm_request`.
    pub audit_request_id: String,
}

type ModelWatchdogSink = std::sync::Arc<dyn Fn(ModelWatchdogReport) + Send + Sync>;

thread_local! {
    /// Owner of watchdog reports for `execute` calls on this thread. Set by
    /// the thread that runs the session worker before its first model call
    /// (the transport is thread-local, so the thread that runs `execute`
    /// is the worker thread); `execute` copies it into the watchdog thread.
    static MODEL_WATCHDOG_SINK: RefCell<Option<ModelWatchdogSink>> = const { RefCell::new(None) };
}

/// Installs the per-thread sink for [`ModelWatchdogReport`]; `None` clears
/// it. Callers outside a session worker (catalog probes, tests) leave the
/// default `None`: the report still reaches the audit file and stderr.
pub fn set_thread_model_watchdog_sink(sink: Option<ModelWatchdogSink>) {
    MODEL_WATCHDOG_SINK.with(|current| *current.borrow_mut() = sink);
}

pub struct HttpModelClient {
    transport: Option<NativeHttpTransport>,
    use_environment_proxy: bool,
    /// Latched only by a watchdog that *won the arbitration* of its own
    /// request (the request's transport thread never reached its poll point
    /// again before that call ended) and kept across `discard_transport`,
    /// which replaces the runtime and client but must not forget that this
    /// client's transport thread wedged once. A watchdog that fires after
    /// its request completed loses the arbitration and touches nothing.
    poisoned: Arc<AtomicBool>,
}

impl Default for HttpModelClient {
    fn default() -> Self {
        Self {
            transport: None,
            use_environment_proxy: true,
            poisoned: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Verdict of one `execute` call, decided by exactly one atomic
/// arbitration between "the owner returned" and "the watchdog fired".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchVerdict {
    /// Still running: neither side has claimed the call.
    Open = 0,
    /// The owner returned; a late watchdog must stay silent.
    Completed = 1,
    /// The watchdog won: the owner reports the wedge when it next can.
    Fired = 2,
}

impl WatchVerdict {
    fn from_bits(bits: u8) -> Self {
        match bits {
            1 => Self::Completed,
            2 => Self::Fired,
            _ => Self::Open,
        }
    }
}

/// Observation state of exactly one `execute` call, shared between the
/// transport thread (the owner) and that call's watchdog thread. The
/// watchdog cannot interrupt a wedged `block_on` (a current-thread runtime
/// can only be shut down by its owner, and a thread stuck in synchronous
/// code never returns to a poll point); what it can do is win the
/// arbitration, name the stage that wedged, record the kernel-side thread
/// state, and poison the client so the *next* `execute` fails fast instead
/// of wedging again. Nothing here outlives the call: a watchdog that fires
/// after the owner returned finds `Completed` and writes nothing, so a
/// stale observer can neither fail a later request nor label it.
#[derive(Default)]
struct TransportWatch {
    /// The arbitration point. `Completed` and `Fired` are both terminal and
    /// mutually exclusive; whichever `compare_exchange` succeeds first decides.
    verdict: AtomicU8,
    /// The typed report of the wedge, stored *before* the verdict becomes
    /// `Fired`, so an owner that observes `Fired` always finds it here.
    report: Mutex<Option<ModelWatchdogReport>>,
    /// Last synchronous stage the transport thread entered.
    stage: Mutex<&'static str>,
    /// The `wait_for_progress` stage currently surrounding the callbacks;
    /// callbacks restore this on exit so a wedge is attributed correctly.
    poll_stage: Mutex<&'static str>,
    /// Kernel thread id of the thread running `execute`, so the watchdog can
    /// flag which row of `thread_states` is the wedged transport thread.
    transport_tid: Mutex<Option<u64>>,
    /// Last instant the transport thread proved it is still reaching its
    /// poll point (a chunk arrived, or a callback was invoked). The watchdog
    /// measures *inactivity* from this instant, never total duration, so a
    /// long but progressing stream is never mistaken for a wedge.
    last_progress: Mutex<Option<Instant>>,
}

impl TransportWatch {
    fn set_stage(&self, stage: &'static str) {
        if let Ok(mut current) = self.stage.lock() {
            *current = stage;
        }
    }

    /// Enter a poll stage: both the reported stage and the restore target.
    fn set_poll_stage(&self, stage: &'static str) {
        self.set_stage(stage);
        if let Ok(mut poll) = self.poll_stage.lock() {
            *poll = stage;
        }
    }

    /// Leave a callback: restore the surrounding poll stage.
    fn restore_poll_stage(&self) {
        let poll = self
            .poll_stage
            .lock()
            .map(|poll| *poll)
            .unwrap_or(STAGE_RESPONSE_BODY);
        self.set_stage(poll);
    }

    fn stage(&self) -> &'static str {
        self.stage.lock().map(|stage| *stage).unwrap_or("unknown")
    }

    fn mark_progress(&self) {
        if let Ok(mut at) = self.last_progress.lock() {
            *at = Some(Instant::now());
        }
    }

    fn last_progress(&self) -> Option<Instant> {
        self.last_progress.lock().ok().and_then(|at| *at)
    }

    fn set_transport_tid(&self, tid: u64) {
        if let Ok(mut current) = self.transport_tid.lock() {
            *current = Some(tid);
        }
    }

    fn transport_tid(&self) -> Option<u64> {
        self.transport_tid.lock().ok().and_then(|tid| *tid)
    }

    fn verdict(&self) -> WatchVerdict {
        WatchVerdict::from_bits(self.verdict.load(Ordering::SeqCst))
    }

    fn fired(&self) -> bool {
        self.verdict() == WatchVerdict::Fired
    }

    /// Watchdog side: store the report, then try to win the arbitration.
    /// Returns `false` when the owner already completed, in which case the
    /// caller must act as if it had never fired.
    fn fire(&self, report: ModelWatchdogReport) -> bool {
        if let Ok(mut slot) = self.report.lock() {
            *slot = Some(report);
        }
        self.verdict
            .compare_exchange(
                WatchVerdict::Open as u8,
                WatchVerdict::Fired as u8,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
    }

    /// Owner side, exactly once when the call ends: claim completion and
    /// report whether the watchdog won first (its report is then waiting).
    fn complete(&self) -> Option<ModelWatchdogReport> {
        let previous = WatchVerdict::from_bits(
            self.verdict
                .swap(WatchVerdict::Completed as u8, Ordering::SeqCst),
        );
        if previous == WatchVerdict::Fired {
            return self.report.lock().ok().and_then(|mut slot| slot.take());
        }
        None
    }
}

/// Kernel thread id of the calling thread (Linux `gettid`); `None` elsewhere.
fn current_kernel_thread_id() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: gettid takes no arguments and cannot fault.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };
        u64::try_from(tid).ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClientTransportKey {
    private_ca_pem: Option<String>,
}

struct NativeHttpTransport {
    runtime: Runtime,
    client: Option<(ClientTransportKey, reqwest::Client)>,
    use_environment_proxy: bool,
}

#[derive(Debug)]
struct NativeHttpResponse {
    status: u16,
    body: String,
    request_id: Option<String>,
    ttfb: Duration,
    elapsed: Duration,
    response_bytes: usize,
    redirect_count: usize,
    stream_error: Option<(String, serde_json::Value)>,
}

impl NativeHttpTransport {
    fn new(use_environment_proxy: bool) -> Result<Self, String> {
        let runtime = Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|error| {
                format!("model_internal_error: runtime initialization failed: {error}")
            })?;
        Ok(Self {
            runtime,
            client: None,
            use_environment_proxy,
        })
    }

    fn client_for(&mut self, config: &ModelServiceConfig) -> Result<reqwest::Client, String> {
        let key = ClientTransportKey {
            private_ca_pem: config.http_transport.private_ca_pem.clone(),
        };
        if let Some((current_key, client)) = &self.client {
            if current_key == &key {
                return Ok(client.clone());
            }
        }

        let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
        if !self.use_environment_proxy {
            builder = builder.no_proxy();
        }
        if let Some(pem) = &key.private_ca_pem {
            let certificates = parse_model_private_ca_pem(pem)?;
            for certificate in certificates {
                builder = builder.add_root_certificate(certificate);
            }
        }
        let client = builder.build().map_err(|error| {
            format!("model_internal_error: client initialization failed: {error}")
        })?;
        self.client = Some((key, client.clone()));
        Ok(client)
    }

    fn execute(
        &mut self,
        config: &ModelServiceConfig,
        request: &PreparedModelHttpRequest,
        controlled: bool,
        refresh: &mut dyn FnMut() -> Result<Option<Vec<u8>>, String>,
        inactivity_timeout: Duration,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: Option<&mut dyn FnMut(&serde_json::Value)>,
        audit_file: &Path,
        current_request_id: &std::sync::Arc<std::sync::Mutex<String>>,
        client_poisoned: &Arc<AtomicBool>,
    ) -> Result<NativeHttpResponse, String> {
        if client_poisoned.load(Ordering::SeqCst) {
            // A previous execute on this client never returned to its poll
            // point before its watchdog won; its runtime may still hold a
            // wedged connection. Fail fast so the caller's retry/terminal
            // policy runs instead of wedging a second time on the same
            // client. Only a watchdog that won its own request latches this.
            return Err("model_timeout: stage=transport_poisoned".to_string());
        }
        // Observation state is per call: a late watchdog of an earlier call
        // has nothing in common with this one.
        let watchdog = Arc::new(TransportWatch::default());
        watchdog.set_stage(STAGE_CLIENT);
        if let Some(tid) = current_kernel_thread_id() {
            watchdog.set_transport_tid(tid);
        }
        // The sender lives exactly as long as this call; dropping it wakes
        // the watchdog immediately, so the healthy path costs one thread
        // create and zero polling.
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let report_sink = MODEL_WATCHDOG_SINK.with(|sink| sink.borrow().clone());
        let watchdog_thread = match spawn_transport_watchdog(
            Arc::clone(&watchdog),
            Arc::clone(client_poisoned),
            std::sync::Arc::clone(current_request_id),
            inactivity_timeout,
            done_rx,
            report_sink,
        ) {
            Ok(thread) => Some(thread),
            Err(error) => {
                // Diagnosis only: losing the watchdog must never fail the
                // request, which still runs under its in-flight timer.
                let _ = append_audit_event(
                    audit_file,
                    &serde_json::json!({
                        "type": "model_watchdog_spawn_failed",
                        "audit_request_id": *current_request_id.lock().unwrap_or_else(|e| e.into_inner()),
                        "error": error.to_string(),
                    }),
                );
                None
            }
        };
        let result = self.execute_inner(
            config,
            request,
            controlled,
            refresh,
            inactivity_timeout,
            should_cancel,
            on_content,
            &watchdog,
        );
        // The single arbitration point of this call. The watchdog may be
        // mid-flight; whichever side changes `verdict` from `Open` first
        // decides. A watchdog that finds `Completed` stays silent for good.
        let fired_report = watchdog.complete();
        drop(done_tx);
        // Detached on purpose: a wedged transport must not block the caller
        // on the watchdog; the watchdog exits on its own deadline or signal.
        drop(watchdog_thread);
        // The watchdog won while this call was still owned by this thread:
        // the owner writes the audit record itself (same path identity as
        // its own `llm_request`/`llm_error`, no epoch change) and the call
        // ends as a timeout instead of returning whatever the delayed
        // stream produced. If the thread never got here, the record is not
        // written to the audit at all (see the watchdog).
        if let Some(report) = fired_report {
            // The verdict is already `Fired`, so the client *is* wedged, but
            // the latch is a separate step the watchdog takes after its own
            // `fire()`: between the two, this owner may already have
            // returned and a later `execute` on the same client would reach
            // the network again. An owner that observed `Fired` latches the
            // poison itself before returning; the watchdog's store is the
            // same value and stays idempotent (it covers the case where the
            // owner thread never returns here).
            client_poisoned.store(true, Ordering::SeqCst);
            let _ = append_audit_event(
                audit_file,
                &watchdog_audit_event(&report, inactivity_timeout),
            );
            return Err("model_timeout: stage=watchdog".to_string());
        }
        result
    }

    fn execute_inner(
        &mut self,
        config: &ModelServiceConfig,
        request: &PreparedModelHttpRequest,
        controlled: bool,
        refresh: &mut dyn FnMut() -> Result<Option<Vec<u8>>, String>,
        inactivity_timeout: Duration,
        cancel: &mut dyn FnMut() -> bool,
        on_content: Option<&mut dyn FnMut(&serde_json::Value)>,
        watchdog: &TransportWatch,
    ) -> Result<NativeHttpResponse, String> {
        let client = self.client_for(config)?;
        watchdog.set_stage(STAGE_REQUEST_BODY);
        let headers = request_headers(request)?;
        let body = bounded_request_body(&request.model_request.body)?;
        let endpoint = Url::parse(&request.endpoint)
            .map_err(|error| format!("model_request_url_error: {error}"))?;
        // Both callbacks run synchronously on this thread inside the
        // future. Mark entry and restore the surrounding stage on exit so a
        // wedge inside a callback is attributed to it and not to the poll.
        let mut marked_cancel = || {
            watchdog.set_stage(STAGE_SHOULD_CANCEL);
            // Being asked at all means the transport thread is back at its
            // poll loop: that is progress for the watchdog.
            watchdog.mark_progress();
            // A watchdog that already fired means the previous gap was a
            // wedge; stop polling so `execute` can report it (the result is
            // overridden there, so the exact cancel value does not matter).
            let cancelled = watchdog.fired() || cancel();
            watchdog.restore_poll_stage();
            cancelled
        };
        let should_cancel: &mut dyn FnMut() -> bool = &mut marked_cancel;
        let mut marked_content = on_content.map(|callback| {
            move |event: &serde_json::Value| {
                watchdog.set_stage(STAGE_ON_CONTENT);
                watchdog.mark_progress();
                callback(event);
                watchdog.restore_poll_stage();
            }
        });
        let on_content = marked_content
            .as_mut()
            .map(|callback| callback as &mut dyn FnMut(&serde_json::Value));
        self.runtime.block_on(execute_with_redirects(
            &client,
            endpoint,
            headers,
            body,
            controlled,
            refresh,
            config.http_transport.allow_cross_origin_redirects,
            inactivity_timeout,
            should_cancel,
            on_content,
            watchdog,
        ))
    }
}

/// Kernel-side state of every thread in this process, read from `/proc` on
/// Linux. `wchan` names the kernel wait channel, `syscall` the current
/// system call number, and `running` means the thread is in user code rather
/// than in a system call. Together with the last transport stage this lets a
/// reader tell "parked in epoll/futex" from "stuck in a synchronous section",
/// which is the whole point of the watchdog.
fn thread_kernel_states(transport_tid: Option<u64>) -> (Vec<serde_json::Value>, bool) {
    let mut states: Vec<serde_json::Value> = Vec::new();
    let mut truncated = false;
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return (states, truncated);
    };
    for task in tasks.flatten() {
        let read = |name: &str| std::fs::read_to_string(task.path().join(name)).unwrap_or_default();
        let syscall = read("syscall");
        let wchan = read("wchan");
        let name = read("comm");
        let running = syscall.trim() == "running";
        if wchan.trim() == "0" && !running {
            continue;
        }
        let tid = task.file_name().to_string_lossy().to_string();
        let is_transport = transport_tid.is_some_and(|transport| tid == transport.to_string());
        let row = serde_json::json!({
            "tid": tid,
            "comm": name.trim(),
            "wchan": wchan.trim(),
            "syscall": syscall.split(' ').next().unwrap_or("").to_string(),
            "running": running,
            "is_transport_thread": is_transport,
        });
        if states.len() < MAX_WATCHDOG_THREAD_STATES {
            states.push(row);
            continue;
        }
        truncated = true;
        // Bound the record but never lose the one row that matters.
        if is_transport {
            if let Some(index) = states
                .iter()
                .position(|state| state["is_transport_thread"] != true)
            {
                states.swap_remove(index);
                states.push(row);
            }
        }
    }
    (states, truncated)
}

/// Audit shape of a watchdog report. The record is written by the owner
/// thread (`execute`), never by the watchdog thread: the owner holds the
/// path identity of its own `llm_request`/`llm_error`, while a detached
/// diagnostic thread could outlive the execute epoch and the mem space
/// that owned the path.
fn watchdog_audit_event(
    report: &ModelWatchdogReport,
    inactivity_timeout: Duration,
) -> serde_json::Value {
    let mut event = serde_json::to_value(report).unwrap_or_default();
    event["type"] = serde_json::json!("model_watchdog");
    event["time_ms"] = serde_json::json!(crate::now_ms());
    event["inactivity_budget_ms"] =
        serde_json::json!((inactivity_timeout + WATCHDOG_GRACE).as_millis() as u64);
    event
}

/// Watch the transport thread for a wedge: no progress mark for the whole
/// inactivity budget plus grace while `execute` has not returned. Progress
/// is measured from the last `mark_progress` (a chunk arrived, or a
/// callback ran), never from total duration, so a long but progressing
/// stream is never declared wedged. When the budget elapses the watchdog
/// first tries to win the call's arbitration (`TransportWatch::fire`). Only
/// the winner publishes the typed report, poisons the client latch, writes
/// two self-contained lines to stderr (for external process managers and
/// terminals; this is *not* the product runtime.log) and hands the report
/// to the thread's session sink, which is the path that reaches the product
/// `runtime.log`. A watchdog that lost (the owner already returned) is
/// inert: it can neither fail nor label a later request on this client.
///
/// The watchdog thread itself never touches the audit file. The owner
/// (`execute`) writes the audit record from its own thread when it next
/// reaches a poll point or returns, because only the owner holds the path
/// identity of its request records; a thread that never returns leaves no
/// audit record, and the diagnosis is then stderr plus a best-effort
/// `ModelWatchdog` event (lost if the worker's receiver is removed first).
///
/// The wedged thread itself cannot be interrupted from here (see
/// `TransportWatch`); the latch makes the next `execute` fail fast.
fn spawn_transport_watchdog(
    watch: Arc<TransportWatch>,
    client_poisoned: Arc<AtomicBool>,
    current_request_id: std::sync::Arc<std::sync::Mutex<String>>,
    inactivity_timeout: Duration,
    done_rx: std::sync::mpsc::Receiver<()>,
    report_sink: Option<ModelWatchdogSink>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let inactivity_budget = inactivity_timeout + WATCHDOG_GRACE;
    std::thread::Builder::new()
        .name("timem-model-watchdog".to_string())
        .spawn(move || {
            let started = Instant::now();
            loop {
                let anchor = watch.last_progress().unwrap_or(started);
                let Some(remaining) = anchor
                    .checked_add(inactivity_budget)
                    .and_then(|deadline| deadline.checked_duration_since(Instant::now()))
                else {
                    // The budget has fully elapsed since the last progress
                    // mark: this is the wedge, not a near-miss.
                    break;
                };
                match done_rx.recv_timeout(remaining) {
                    Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                // The wait ended against the anchor read before it. A chunk
                // or callback may have marked progress in the meantime; that
                // is a near-miss, so restart the wait from the new anchor.
                if watch
                    .last_progress()
                    .is_some_and(|at| at.elapsed() < inactivity_budget)
                {
                    continue;
                }
                break;
            }
            // `execute` may have returned in the instant since the budget
            // elapsed; its dropped sender shows up as Disconnected here and
            // this is a near-miss, not a wedge.
            if matches!(
                done_rx.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            ) {
                return;
            }
            let stage = watch.stage();
            let transport_tid = watch.transport_tid();
            let (thread_states, thread_states_truncated) = thread_kernel_states(transport_tid);
            let audit_request_id = current_request_id
                .lock()
                .map(|id| id.clone())
                .unwrap_or_default();
            let report = ModelWatchdogReport {
                stage: stage.to_string(),
                transport_tid,
                thread_states,
                thread_states_truncated,
                elapsed_ms: started.elapsed().as_millis() as u64,
                timeout_secs: inactivity_timeout.as_secs(),
                audit_request_id,
            };
            #[cfg(test)]
            tests::watchdog_fired(&report.audit_request_id);
            // The one arbitration with the owner. Losing it means the
            // request already completed: no report, no stderr line, no
            // sink event, no poison, no audit. The late observer is inert.
            if !watch.fire(report.clone()) {
                #[cfg(test)]
                tests::watchdog_lost_arbitration(&report.audit_request_id);
                return;
            }
            // Test-only pause point *after* the verdict is `Fired` and
            // *before* the client is poisoned: the window in which an owner
            // that observed `Fired` may already be returning. No-op in
            // production builds; the order of the two steps is unchanged.
            #[cfg(test)]
            tests::watchdog_won(&report.audit_request_id);
            client_poisoned.store(true, Ordering::SeqCst);
            eprintln!(
                "[timem_model_watchdog] transport wedged: stage={} audit_request_id={} \
                 the transport thread stopped reaching its poll point; the full event follows on the next line",
                report.stage, report.audit_request_id
            );
            eprintln!(
                "[timem_model_watchdog] event={}",
                serde_json::to_string(&report).unwrap_or_default()
            );
            #[cfg(test)]
            tests::watchdog_diagnostic(&report);
            if let Some(sink) = report_sink {
                // Best effort: the worker's channel is unbounded, so this
                // never blocks; it is dropped only if the worker's receiver
                // was already removed (see the delivery note in the docs).
                sink(report);
            }
        })
}

/// Audit record for a transport-level failure (timeout, network, TLS, cancel)
/// that produced no HTTP response. `error` keeps only the classifier prefix:
/// the full reqwest detail carries the endpoint URL, which must not land in
/// the audit file. Pairing with the request is by `audit_request_id`.
fn model_transport_error_audit_event(
    audit_request_id: &str,
    error: &str,
    elapsed: Duration,
    timeout_secs: u64,
) -> serde_json::Value {
    let facts = crate::model_error::parse_model_error(error);
    let kind = if error == "cancelled_by_user" {
        "cancelled_by_user".to_string()
    } else {
        facts.class.token().to_string()
    };
    let prefix = error
        .split_once(':')
        .map(|(head, _)| head)
        .unwrap_or(error)
        .chars()
        .take(64)
        .collect::<String>();
    serde_json::json!({
        "type": "llm_error",
        "audit_request_id": audit_request_id,
        "error_kind": kind,
        "error": prefix,
        "elapsed_ms": elapsed.as_millis() as u64,
        "timeout_secs": timeout_secs,
    })
}

// Prepared bytes are reusable within this loop, never inside reqwest for a
// controlled POST. A redirect receives its own decision and fresh body.
fn post_builder(
    client: &reqwest::Client,
    url: Url,
    mut headers: HeaderMap,
    body: Vec<u8>,
    controlled: bool,
) -> reqwest::RequestBuilder {
    let post = client.post(url);
    if !controlled {
        return post.headers(headers).body(body);
    }
    headers.remove(reqwest::header::TRANSFER_ENCODING);
    headers.insert(
        reqwest::header::CONTENT_LENGTH,
        HeaderValue::from(body.len()),
    );
    post.headers(headers).body(hyper::Body::from(body))
}

#[allow(clippy::too_many_arguments)]
async fn execute_with_redirects(
    client: &reqwest::Client,
    mut url: Url,
    original_headers: HeaderMap,
    mut body: Vec<u8>,
    controlled: bool,
    refresh: &mut dyn FnMut() -> Result<Option<Vec<u8>>, String>,
    allow_cross_origin_redirects: bool,
    inactivity_timeout: Duration,
    should_cancel: &mut dyn FnMut() -> bool,
    mut on_content: Option<&mut dyn FnMut(&serde_json::Value)>,
    watchdog: &TransportWatch,
) -> Result<NativeHttpResponse, String> {
    let started = Instant::now();
    let mut redirect_count = 0;
    let mut include_configured_headers = true;

    loop {
        let headers = if include_configured_headers {
            original_headers.clone()
        } else {
            let mut headers = HeaderMap::new();
            headers.insert(
                reqwest::header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            headers
        };
        // Each application-level POST, including a redirect, has its own
        // admission boundary. Bytes already handed to reqwest are in flight.
        let pending = loop {
            let post = post_builder(
                client,
                url.clone(),
                headers.clone(),
                body.clone(),
                controlled,
            );
            match refresh()? {
                Some(replacement) => body = replacement,
                None => break post.send(),
            }
        };
        watchdog.set_poll_stage(STAGE_RESPONSE_HEADERS);
        let mut response = wait_for_progress(
            pending,
            inactivity_timeout,
            "response_headers",
            should_cancel,
        )
        .await?
        .map_err(|error| map_reqwest_error(error, "response_headers"))?;
        let ttfb = started.elapsed();

        if is_redirect(response.status()) {
            if redirect_count >= MAX_MODEL_REDIRECTS {
                return Err(format!(
                    "model_redirect_error: exceeded {MAX_MODEL_REDIRECTS} redirects"
                ));
            }
            let location = response
                .headers()
                .get(LOCATION)
                .ok_or_else(|| {
                    "model_redirect_error: redirect missing Location header".to_string()
                })?
                .to_str()
                .map_err(|_| {
                    "model_redirect_error: Location header is not valid text".to_string()
                })?;
            let next = url
                .join(location)
                .map_err(|error| format!("model_redirect_error: invalid Location: {error}"))?;
            let crosses_origin = !same_origin(&url, &next);
            if crosses_origin && !allow_cross_origin_redirects {
                return Err(format!(
                    "model_redirect_blocked: cross-origin redirect from {} to {}",
                    redacted_origin(&url),
                    redacted_origin(&next)
                ));
            }
            if crosses_origin {
                include_configured_headers = false;
            }
            url = next;
            redirect_count += 1;
            continue;
        }

        let status = response.status().as_u16();
        let request_id = response_request_id(response.headers());
        if response
            .content_length()
            .is_some_and(|length| length > MAX_MODEL_RESPONSE_BYTES as u64)
        {
            return Err(model_response_too_large());
        }
        let is_sse = (200..300).contains(&status)
            && response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .eq_ignore_ascii_case("text/event-stream")
                });
        let mut stream = crate::model_stream::OpenAiContentStream::default();
        let mut response_body = Vec::new();
        loop {
            watchdog.set_poll_stage(STAGE_RESPONSE_BODY);
            let chunk = wait_for_progress(
                response.chunk(),
                inactivity_timeout,
                "response_body",
                should_cancel,
            )
            .await?
            .map_err(|error| map_reqwest_error(error, "response_body"))?;
            match chunk {
                Some(bytes) => {
                    watchdog.mark_progress();
                    if response_body.len().saturating_add(bytes.len()) > MAX_MODEL_RESPONSE_BYTES {
                        return Err(model_response_too_large());
                    }
                    response_body.extend_from_slice(&bytes);
                    if is_sse {
                        if let Some(observer) = on_content.as_deref_mut() {
                            if let Err(error) = stream.push_events(&bytes, observer) {
                                return Ok(NativeHttpResponse {
                                    status,
                                    body: String::new(), // Never retain failed response content in audit.
                                    request_id,
                                    ttfb,
                                    elapsed: started.elapsed(),
                                    response_bytes: response_body.len(),
                                    redirect_count,
                                    stream_error: Some((error, stream.diagnostics())),
                                });
                            }
                        }
                    }
                }
                None => break,
            }
        }
        if !is_sse {
            // Providers that ignore `stream: true` answer with one complete
            // JSON body. Its reasoning never passes through the SSE delta
            // pipeline, so synthesize the equivalent reasoning delta once the
            // body is complete: session capture and the visible thinking
            // chain then behave identically for stream and non-stream
            // providers. Bodies without plaintext reasoning (models without
            // thinking) synthesize nothing.
            if let Some(observer) = on_content.as_deref_mut() {
                if let Some(event) = synthesized_reasoning_delta(&response_body) {
                    observer(&event);
                }
            }
        }
        let response_bytes = response_body.len();
        return Ok(NativeHttpResponse {
            status,
            body: String::from_utf8_lossy(&response_body).into_owned(),
            request_id,
            ttfb,
            elapsed: started.elapsed(),
            response_bytes,
            redirect_count,
            stream_error: None,
        });
    }
}

/// Flatten one complete non-SSE JSON response body into the reasoning delta
/// event the session capture expects. Supports the two wire shapes that carry
/// plaintext reasoning: OpenAI-compatible `message.reasoning_content` and
/// Anthropic `content[].thinking` blocks. Returns `None` for bodies without
/// plaintext reasoning (including OpenAI Responses, whose reasoning items are
/// opaque), so models without thinking never fabricate an empty chain.
pub(crate) fn synthesized_reasoning_delta(body: &[u8]) -> Option<serde_json::Value> {
    let parsed: serde_json::Value = serde_json::from_slice(body).ok()?;
    if let Some(reasoning) = parsed
        .pointer("/choices/0/message/reasoning_content")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Some(serde_json::json!({
            "choices": [{"delta": {"reasoning_content": reasoning}}]
        }));
    }
    let anthropic_thinking = parsed
        .pointer("/content")
        .and_then(serde_json::Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| {
                    if block.get("type").and_then(serde_json::Value::as_str) != Some("thinking") {
                        return None;
                    }
                    block
                        .get("thinking")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
                .collect::<Vec<String>>()
                .join("")
        })
        .unwrap_or_default();
    if anthropic_thinking.is_empty() {
        return None;
    }
    Some(serde_json::json!({
        "type": "content_block_delta",
        "delta": {"type": "thinking_delta", "thinking": anthropic_thinking}
    }))
}

async fn wait_for_progress<F, T>(
    future: F,
    inactivity_timeout: Duration,
    timeout_stage: &str,
    should_cancel: &mut dyn FnMut() -> bool,
) -> Result<T, String>
where
    F: Future<Output = T>,
{
    let mut future = std::pin::pin!(future);
    let timeout = sleep(inactivity_timeout);
    let mut timeout = std::pin::pin!(timeout);

    loop {
        if should_cancel() {
            return Err("cancelled_by_user".to_string());
        }
        tokio::select! {
            output = &mut future => return Ok(output),
            _ = &mut timeout => {
                return Err(format!(
                    "model_timeout: stage={timeout_stage} no progress for {} seconds",
                    inactivity_timeout.as_secs()
                ));
            }
            _ = sleep(CANCEL_POLL_INTERVAL) => {}
        }
    }
}

fn request_headers(request: &PreparedModelHttpRequest) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for (name, value) in &request.headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| format!("invalid_model_http_header_name: {error}"))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| format!("invalid_model_http_header_value: {error}"))?;
        headers.append(name, value);
    }
    Ok(headers)
}

fn is_redirect(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

fn redacted_origin(url: &Url) -> String {
    let host = url.host_str().unwrap_or("<unknown>");
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

fn response_request_id(headers: &HeaderMap) -> Option<String> {
    [
        "x-request-id",
        "request-id",
        "x-amzn-requestid",
        "x-amz-request-id",
        "cf-ray",
    ]
    .iter()
    .find_map(|name| {
        let value = headers.get(*name)?.to_str().ok()?.trim();
        (!value.is_empty()
            && value.len() <= 256
            && value.chars().all(|character| !character.is_control()))
        .then(|| value.to_string())
    })
}

struct BoundedBodyWriter {
    bytes: Vec<u8>,
}

impl BoundedBodyWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(MAX_MODEL_REQUEST_BYTES.min(64 * 1024)),
        }
    }
}

impl Write for BoundedBodyWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(buffer.len()) > MAX_MODEL_REQUEST_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "model request body limit exceeded",
            ));
        }
        self.bytes.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn bounded_request_body(body: &serde_json::Value) -> Result<Vec<u8>, String> {
    let mut writer = BoundedBodyWriter::new();
    serde_json::to_writer(&mut writer, body).map_err(|error| {
        if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            model_request_too_large()
        } else {
            format!("model_request_serialization_failed: {error}")
        }
    })?;
    Ok(writer.bytes)
}

pub fn validate_model_private_ca_pem(pem: &str) -> Result<(), String> {
    parse_model_private_ca_pem(pem).map(|_| ())
}

fn parse_model_private_ca_pem(pem: &str) -> Result<Vec<Certificate>, String> {
    if pem.len() > MAX_PRIVATE_CA_PEM_BYTES {
        return Err(format!(
            "model_tls_error: private CA PEM exceeds {MAX_PRIVATE_CA_PEM_BYTES} bytes"
        ));
    }
    let certificates = Certificate::from_pem_bundle(pem.as_bytes())
        .map_err(|error| format!("model_tls_error: invalid private CA PEM: {error}"))?;
    if certificates.is_empty() {
        return Err("model_tls_error: private CA PEM contains no certificates".to_string());
    }
    Ok(certificates)
}

fn model_request_too_large() -> String {
    format!("model_request_too_large: request body exceeds {MAX_MODEL_REQUEST_BYTES} bytes")
}

fn model_response_too_large() -> String {
    format!("model_response_too_large: response exceeds {MAX_MODEL_RESPONSE_BYTES} bytes")
}

fn map_reqwest_error(error: reqwest::Error, stage: &str) -> String {
    let detail = error.to_string();
    let chain = error_chain_text(&error);
    let lower = chain.to_ascii_lowercase();
    if error.is_timeout() {
        format!("model_timeout: stage={stage} {detail}")
    } else if lower.contains("proxy error")
        || lower.contains("proxy connect")
        || lower.contains("proxy tunnel")
    {
        format!("model_proxy_error: stage={stage} {detail}")
    } else if lower.contains("dns")
        || lower.contains("failed to lookup address")
        || lower.contains("name or service not known")
        || lower.contains("nodename nor servname provided")
        || lower.contains("no such host")
    {
        format!("model_dns_error: stage={stage} {detail}")
    } else if lower.contains("certificate")
        || lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("invalid peer certificate")
    {
        format!("model_tls_error: stage={stage} {detail}")
    } else if error.is_connect() {
        format!("model_connect_error: stage={stage} {detail}")
    } else if error.is_body() || error.is_decode() {
        format!("model_body_error: stage={stage} {detail}")
    } else if error.is_request() && stage == "response_headers" {
        // URL parsing, headers, request serialization, and client construction
        // are validated before this mapper is called. An is_request() failure
        // while awaiting response headers therefore happened during send/I/O,
        // even when reqwest/hyper does not expose a more specific error kind.
        format!("model_network_error: stage={stage} {detail}")
    } else if has_retryable_socket_error(&error) || is_transient_connection_failure(&lower) {
        format!("model_network_error: stage={stage} {detail}")
    } else if error.is_request() {
        format!("model_request_error: stage={stage} {detail}")
    } else {
        format!("model_network_error: stage={stage} {detail}")
    }
}

fn has_retryable_socket_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(item) = current {
        if let Some(io_error) = item.downcast_ref::<std::io::Error>() {
            if matches!(
                io_error.kind(),
                std::io::ErrorKind::AddrNotAvailable
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::WouldBlock
            ) {
                return true;
            }
        }
        current = item.source();
    }
    false
}

fn is_transient_connection_failure(error_chain: &str) -> bool {
    let lower_error_chain = error_chain.to_ascii_lowercase();
    [
        "can't assign requested address",
        "cannot assign requested address",
        "address not available",
        "eaddrnotavail",
        "connection closed before message completed",
        "connection reset",
        "connection was closed",
        "peer closed connection",
        "broken pipe",
        "unexpected eof",
        "unexpected end of file",
        "incomplete message",
        "http2 framing",
        "h2 protocol error",
    ]
    .iter()
    .any(|marker| lower_error_chain.contains(marker))
}

fn error_chain_text(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = Vec::new();
    let mut current = Some(error);
    while let Some(item) = current {
        parts.push(item.to_string());
        current = item.source();
    }
    parts.join(": ")
}

/// Estimates the request's input tokens closely enough to size a timeout
/// budget. ASCII text averages about four characters per token; every
/// non-ASCII scalar (CJK, emoji) counts as one token. JSON syntax is not
/// tokenized by the provider, so only string content contributes.
fn estimate_request_input_tokens(value: &serde_json::Value) -> u64 {
    match value {
        serde_json::Value::String(text) => estimate_text_tokens(text),
        serde_json::Value::Array(items) => items.iter().map(estimate_request_input_tokens).sum(),
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(key, value)| estimate_text_tokens(key) + estimate_request_input_tokens(value))
            .sum(),
        serde_json::Value::Null => 0,
        _ => 1,
    }
}

fn estimate_text_tokens(text: &str) -> u64 {
    let mut ascii_chars = 0u64;
    let mut wide_chars = 0u64;
    for character in text.chars() {
        if character.is_ascii() {
            ascii_chars += 1;
        } else {
            wide_chars += 1;
        }
    }
    ascii_chars / 4 + wide_chars
}

/// Effective inactivity budget for one request: the configured base plus one
/// step per whole 20K estimated input tokens, capped at five minutes.
fn effective_model_timeout_secs(base_secs: u64, estimated_input_tokens: u64) -> u64 {
    if base_secs >= ADAPTIVE_TIMEOUT_MAX_SECS {
        return base_secs;
    }
    let steps = estimated_input_tokens / ADAPTIVE_TIMEOUT_INPUT_STEP_TOKENS;
    base_secs
        .saturating_add(steps.saturating_mul(ADAPTIVE_TIMEOUT_STEP_SECS))
        .min(ADAPTIVE_TIMEOUT_MAX_SECS)
}

#[derive(Clone, Copy)]
struct ImageGuard<'a> {
    request: &'a ModelInteractionRequest,
    live: &'a dyn Fn(&str) -> bool,
}

impl HttpModelClient {
    #[cfg(test)]
    fn without_environment_proxy() -> Self {
        Self {
            transport: None,
            use_environment_proxy: false,
            poisoned: Arc::new(AtomicBool::new(false)),
        }
    }

    fn discard_transport(&mut self) {
        if let Some(transport) = self.transport.take() {
            // A dropped response only notifies Hyper's connection task. Our
            // current-thread runtime stops polling when execute returns, so
            // that task may otherwise retain an unread socket indefinitely.
            // Cancel its async tasks now; do not wait for blocking DNS work.
            // Successful responses keep the runtime and connection pool.
            drop(transport.client);
            transport.runtime.shutdown_background();
        }
    }

    fn transport(&mut self) -> Result<&mut NativeHttpTransport, String> {
        if self.transport.is_none() {
            self.transport = Some(NativeHttpTransport::new(self.use_environment_proxy)?);
        }
        self.transport
            .as_mut()
            .ok_or_else(|| "model_internal_error: transport initialization failed".to_string())
    }

    fn execute_prepared_request_with_cache_fallback(
        &mut self,
        config: &ModelServiceConfig,
        http_request: PreparedModelHttpRequest,
        guard: Option<ImageGuard<'_>>,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        mut on_content: Option<&mut dyn FnMut(&serde_json::Value)>,
    ) -> Result<LlmResponse, String> {
        crate::model_catalog::validate_request(config, &http_request.model_request.body)?;
        crate::model_api::validate_reasoning_wire(
            config.api_protocol,
            &http_request.model_request.body,
        )?;
        crate::model_payload::validate_request(
            config,
            &http_request.model_request.body,
            http_request.model_request.critical_reasoning,
            http_request.model_request.reasoning_adjust,
        )?;
        let first = self.execute_model_http_request(
            config,
            &http_request,
            guard,
            audit_file,
            should_cancel,
            &mut on_content,
        )?;

        if should_retry_without_openai_cache_control(config, &http_request, &first) {
            let fallback_request = without_openai_compatible_cache_control(&http_request);
            return self
                .execute_model_http_request(
                    config,
                    &fallback_request,
                    guard,
                    audit_file,
                    should_cancel,
                    &mut on_content,
                )?
                .result;
        }

        first.result
    }

    fn execute_model_http_request(
        &mut self,
        config: &ModelServiceConfig,
        http_request: &PreparedModelHttpRequest,
        guard: Option<ImageGuard<'_>>,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut Option<&mut dyn FnMut(&serde_json::Value)>,
    ) -> Result<ModelHttpResponseInterpretation, String> {
        let mut audit_request_id = crate::unique_id("model_request");
        let timeout_secs = effective_model_timeout_secs(
            config.timeout_secs,
            estimate_request_input_tokens(&http_request.model_request.body),
        );
        let timeout = Duration::from_secs(timeout_secs);
        let audit = |request: &PreparedModelHttpRequest, id: &str| {
            let mut event = model_request_audit_event(config, &request.model_request);
            if guard.is_some() {
                event["dispatch_phase"] = serde_json::json!("prepared");
            }
            event["audit_request_id"] = serde_json::json!(id);
            event["timeout_secs"] = serde_json::json!(timeout_secs);
            event["estimated_input_tokens"] =
                serde_json::json!(estimate_request_input_tokens(&request.model_request.body));
            append_audit_event(audit_file, &event)
                .map_err(|_| "model_audit_write_failed:request".to_string())?;
            #[cfg(test)]
            tests::after_prepare_audit();
            Ok::<(), String>(())
        };
        // `refresh` owns `audit_request_id` (an image-excluded re-dispatch
        // takes a new id and audits it as a new `llm_request`). The error
        // path and the watchdog must pair with the id that was *last*
        // dispatched, so every re-dispatch publishes the new id through
        // this shared cell (also read from the watchdog thread).
        let current_request_id =
            std::sync::Arc::new(std::sync::Mutex::new(audit_request_id.clone()));
        if guard.is_none() {
            audit(http_request, &audit_request_id)?;
        }
        let mut audited = false;
        let mut excluded = std::collections::HashSet::new();
        let mut refresh = || {
            let Some(guard) = guard else { return Ok(None) };
            // Audit is synchronous and can race with revocation. After it,
            // always re-read the handles before releasing a prepared POST.
            loop {
                let previous = excluded.len();
                for (delta, _) in &guard.request.supplement_image_groups {
                    if !(guard.live)(delta) {
                        excluded.insert(delta.as_str());
                    }
                }
                if previous == excluded.len() {
                    if !audited {
                        audit(http_request, &audit_request_id)?;
                        audited = true;
                        continue;
                    }
                    return Ok(None);
                }
                let mut filtered = guard.request.clone();
                filtered
                    .supplement_image_groups
                    .retain(|(delta, _)| !excluded.contains(delta.as_str()));
                let mut prepared = prepare_model_interaction_http_request(config, &filtered);
                if http_request.model_request.cache_fallback {
                    prepared = without_openai_compatible_cache_control(&prepared);
                }
                let bytes = bounded_request_body(&prepared.model_request.body)?;
                if audited {
                    audit_request_id = crate::unique_id("model_request");
                }
                if let Ok(mut current) = current_request_id.lock() {
                    *current = audit_request_id.clone();
                }
                audit(&prepared, &audit_request_id)?;
                audited = true;
                return Ok(Some(bytes));
            }
        };
        let observer = on_content
            .as_mut()
            .map(|callback| &mut **callback as &mut dyn FnMut(&serde_json::Value));
        // The client's poison latch is the only state shared across calls;
        // everything the watchdog observes is created per call inside.
        let poisoned = Arc::clone(&self.poisoned);
        let dispatch_started = Instant::now();
        let result = self.transport()?.execute(
            config,
            http_request,
            guard.is_some(),
            &mut refresh,
            timeout,
            should_cancel,
            observer,
            audit_file,
            &current_request_id,
            &poisoned,
        );
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                self.discard_transport();
                // Transport failures used to leave no audit trace: only the
                // retry loop wrote `model_retry`, so a request that never
                // returned (and therefore never reached the retry loop) was
                // invisible except as an unanswered `llm_request`. Record the
                // failure here, before any retry decision, with the same
                // request id so request/response/error pair up by id.
                let final_request_id = current_request_id
                    .lock()
                    .map(|id| id.clone())
                    .unwrap_or_default();
                let event = model_transport_error_audit_event(
                    &final_request_id,
                    &error,
                    dispatch_started.elapsed(),
                    timeout_secs,
                );
                let _ = append_audit_event(audit_file, &event);
                return Err(error);
            }
        };
        if let Some((error, diagnostics)) = &response.stream_error {
            self.discard_transport();
            let event = serde_json::json!({
                "type": "llm_response", "time_ms": crate::now_ms(),
                "audit_request_id": audit_request_id,
                "status": response.status, "error_kind": "stream_decode_error",
                "error": error, "content_type": "text/event-stream",
                "stream_diagnostics": diagnostics,
                "transport": {
                    "request_id": response.request_id.as_deref().filter(|id| id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))),
                    "ttfb_ms": response.ttfb.as_millis(),
                    "elapsed_ms": response.elapsed.as_millis(),
                    "response_bytes": response.response_bytes,
                    "redirect_count": response.redirect_count,
                },
                "body_omitted": true,
            });
            append_audit_event(audit_file, &event)
                .map_err(|_| format!("{error}; model_audit_write_failed:stream_failure"))?;
            return Err(error.clone());
        }
        let interpreted =
            interpret_model_http_response(config, response.status, &response.body, "");
        let mut response_audit =
            model_response_audit_event(interpreted.status, &interpreted.raw_json);
        response_audit["audit_request_id"] = serde_json::json!(audit_request_id);
        if let Some(object) = response_audit.as_object_mut() {
            object.insert(
                "transport".to_string(),
                serde_json::json!({
                    "request_id": response.request_id,
                    "ttfb_ms": response.ttfb.as_millis(),
                    "elapsed_ms": response.elapsed.as_millis(),
                    "response_bytes": response.response_bytes,
                    "redirect_count": response.redirect_count,
                }),
            );
        }
        let _ = append_audit_event(audit_file, &response_audit);
        Ok(interpreted)
    }
}

impl ModelClient for HttpModelClient {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        prompt: &str,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let http_request = prepare_model_http_request(config, prompt);
        self.execute_prepared_request_with_cache_fallback(
            config,
            http_request,
            None,
            audit_file,
            should_cancel,
            None,
        )
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let http_request = prepare_model_interaction_http_request(config, request);
        self.execute_prepared_request_with_cache_fallback(
            config,
            http_request,
            None,
            audit_file,
            should_cancel,
            None,
        )
    }

    fn native_compact(
        &mut self,
        config: &ModelServiceConfig,
        http_request: &PreparedModelHttpRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<(serde_json::Value, u32), NativeCompactionFailure> {
        // Same transport, headers, private CA, redirect policy, timeout scaling
        // and audit trail as every other request to this endpoint.
        let interpretation = self
            .execute_model_http_request(
                config,
                http_request,
                None,
                audit_file,
                should_cancel,
                &mut None,
            )
            .map_err(NativeCompactionFailure::Transient)?;
        crate::native_compaction::interpret_native_compaction_response(
            interpretation.status,
            &interpretation.raw_json,
        )
    }

    fn call_model_interaction_streaming(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        self.stream_checked(config, request, None, audit_file, should_cancel, on_content)
    }
    fn stream_checked(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        live: Option<&dyn Fn(&str) -> bool>,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        // This entry point promises incremental delivery. Do not depend on a
        // separately configured TIMEM_STREAM flag: the browser preference only
        // controls presentation, while transport streaming is Core-owned.
        let mut streaming_config = config.clone();
        if matches!(
            streaming_config.api_protocol,
            ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses
        ) {
            streaming_config.openai_compatible.stream = true;
        }
        let http_request = prepare_model_interaction_http_request(&streaming_config, request);
        self.execute_prepared_request_with_cache_fallback(
            &streaming_config,
            http_request,
            live.map(|live| ImageGuard { request, live }),
            audit_file,
            should_cancel,
            Some(on_content),
        )
    }
}

pub fn call_model(
    config: &ModelServiceConfig,
    prompt: &str,
    audit_file: &Path,
) -> Result<LlmResponse, String> {
    call_model_with_cancel(config, prompt, audit_file, &mut || false)
}

pub fn call_model_with_cancel(
    config: &ModelServiceConfig,
    prompt: &str,
    audit_file: &Path,
    should_cancel: &mut dyn FnMut() -> bool,
) -> Result<LlmResponse, String> {
    THREAD_HTTP_MODEL_CLIENT.with(|client| {
        client
            .try_borrow_mut()
            .map_err(|_| "model_internal_error: reentrant model HTTP call".to_string())?
            .call_model(config, prompt, audit_file, should_cancel)
    })
}

fn should_retry_without_openai_cache_control(
    config: &ModelServiceConfig,
    request: &PreparedModelHttpRequest,
    response: &ModelHttpResponseInterpretation,
) -> bool {
    if config.api_protocol != ApiProtocol::OpenAiCompatible
        || config.openai_compatible.cache_mode != OpenAiCompatibleCacheMode::Ephemeral
        || request.model_request.cache_fallback
        || request.model_request.cache_mark_count == 0
        || !(400..500).contains(&response.status)
    {
        return false;
    }

    let error = response.raw_json.to_string().to_ascii_lowercase();
    let names_cache_control = error.contains("cache_control") || error.contains("cache control");
    let rejects_schema = [
        "unknown field",
        "unknown parameter",
        "unknown property",
        "unrecognized field",
        "unrecognized parameter",
        "unsupported field",
        "unsupported parameter",
        "not supported",
        "extra field",
        "extra input",
        "additional properties",
        "not permitted",
        "not allowed",
        "unexpected field",
        "unexpected parameter",
        "unexpected property",
    ]
    .iter()
    .any(|indicator| error.contains(indicator));

    names_cache_control && rejects_schema
}

#[cfg(test)]
#[path = "../tests/unit/model_transport_tests.rs"]
mod tests;
