use super::*;
use agent_core::{
    ApiProtocol, CoreProfile, InterfacePreferences, LlmResponse, ResponseProtocolKind,
    SessionToolRepo, UsageStats,
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier, Mutex};
use std::time::Instant;

#[test]
fn core_command_id_tracker_keeps_pending_and_bounds_recent_acceptance() {
    let mut tracker = CoreCommandIdTracker::default();
    assert!(tracker.reserve("pending".to_string()).unwrap());
    assert!(!tracker.reserve("pending".to_string()).unwrap());

    for ordinal in 0..=CORE_COMMAND_ID_CAPACITY {
        let command_id = format!("accepted-{ordinal}");
        assert!(tracker.reserve(command_id.clone()).unwrap());
        tracker.accept(&command_id);
    }

    assert!(tracker.pending.contains("pending"));
    assert_eq!(tracker.pending.len(), 1);
    assert_eq!(tracker.recent_accepted.len(), CORE_COMMAND_ID_CAPACITY);
    assert!(!tracker.recent_accepted.contains("accepted-0"));
    assert!(tracker
        .recent_accepted
        .contains(&format!("accepted-{CORE_COMMAND_ID_CAPACITY}")));
    assert!(tracker.reserve("accepted-0".to_string()).unwrap());
    tracker.rollback("accepted-0");
    assert!(!tracker.contains("accepted-0"));
}

#[test]
fn core_command_id_tracker_rejects_pending_capacity_without_evicting_inflight_ids() {
    let mut tracker = CoreCommandIdTracker::default();
    for ordinal in 0..CORE_COMMAND_ID_CAPACITY {
        assert!(tracker.reserve(format!("pending-{ordinal}")).unwrap());
    }
    assert_eq!(
        tracker.reserve("one-too-many".to_string()),
        Err("core_command_pending_capacity_exhausted".to_string())
    );
    assert_eq!(tracker.pending.len(), CORE_COMMAND_ID_CAPACITY);
    assert!(tracker.pending.contains("pending-0"));
    assert!(tracker
        .pending
        .contains(&format!("pending-{}", CORE_COMMAND_ID_CAPACITY - 1)));
}

/// Real WorkerTurnUi behaviors for the manual-compaction mailbox marker:
/// queueing, marker consumption into the compact flag (never prompt text),
/// and the dedicated short dispatch timeout.
fn manual_compact_ui(
    session_id: &str,
) -> (
    WorkerTurnUi,
    Arc<Mutex<SupplementMailbox>>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let (event_tx, _event_rx) = std::sync::mpsc::channel();
    let (_reply_tx, reply_rx) = std::sync::mpsc::channel();
    let mailbox = Arc::new(Mutex::new(SupplementMailbox {
        resident_work_refresh: None,
        live_mcp: LiveMcpRefresh::default(),
        accepting: true,
        queue: Vec::new(),
    }));
    let manual_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ui = WorkerTurnUi {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        event_tx,
        session_id: session_id.to_string(),
        context_id: "context_0".to_string(),
        worker_id: "worker_0".to_string(),
        supplement_mailbox: Arc::clone(&mailbox),
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        manual_compact_requested: Arc::clone(&manual_flag),
        reply_rx,
        runtime: CoreSessionWorkerRuntime::new(),
        current_turn_active: None,
        phase: None,
        accept_supplements: true,
        user_supplement_model_dispatch_timeout: Duration::from_secs(120),
        supplement_dispatch_timeout: None,
        continue_supplements_after_final_answer: true,

        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        interaction_profile: None,
        pending_debug_reasoning: None,
        pending_prompt_composition: None,
        active_core_turn_id: None,
        starting_command_id: None,
    };
    (ui, mailbox, manual_flag)
}

#[test]
fn manual_compact_marker_drains_into_flag_not_prompt_text() {
    use agent_core::TurnUi as _;
    let (mut ui, mailbox, manual_flag) = manual_compact_ui("session_manual_compact_drain");
    // Queue a real user supplement plus the manual compact marker.
    mailbox.lock().unwrap().queue.push(QueuedSupplement {
        images: Vec::new(),
        text: "user follow-up".to_string(),
        additional_context: None,
        command_id: None,
        system_input: false,
        external_request_id: None,
        revoked: None,
        mail_card: None,
        queued_at: Instant::now(),
        manual_context_compress: false,
    });
    mailbox.lock().unwrap().queue.push(QueuedSupplement {
        images: Vec::new(),
        text: String::new(),
        additional_context: None,
        command_id: None,
        system_input: false,
        external_request_id: None,
        revoked: None,
        mail_card: None,
        queued_at: Instant::now(),
        manual_context_compress: true,
    });
    let supplements = ui.drain_user_supplements_with_context();
    // The user text survives as a supplement; the marker becomes the compact
    // flag instead of an empty/blank prompt supplement.
    assert_eq!(supplements.len(), 1);
    assert_eq!(supplements[0].text, "user follow-up");
    assert!(manual_flag.load(std::sync::atomic::Ordering::SeqCst));
    assert!(ui.take_manual_context_compress_request());
    assert!(!ui.take_manual_context_compress_request());
}

#[test]
fn manual_compact_marker_uses_short_dispatch_timeout() {
    use agent_core::TurnUi as _;
    let (mut ui, mailbox, _flag) = manual_compact_ui("session_manual_compact_timeout");
    mailbox.lock().unwrap().queue.push(QueuedSupplement {
        images: Vec::new(),
        text: String::new(),
        additional_context: None,
        command_id: None,
        system_input: false,
        external_request_id: None,
        revoked: None,
        mail_card: None,
        queued_at: Instant::now() - Duration::from_secs(11),
        manual_context_compress: true,
    });
    // The normal supplement timeout is 120s; the marker must fire at 10s.
    let waited = ui.take_user_supplement_model_dispatch_timeout();
    assert!(waited.is_some(), "11s-old marker must be due immediately");
}

#[test]
fn manual_compact_queue_rejects_closed_mailbox() {
    let (command_tx, _command_rx) = std::sync::mpsc::channel();
    let handle = CoreSessionWorkerHandle {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        command_tx,
        event_tx: std::sync::mpsc::channel().0,
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: false,
            queue: Vec::new(),
        })),
        cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        manual_compact_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        cancel_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        shutdown_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        reply_tx: std::sync::mpsc::channel().0,
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        background_cancel: Arc::new(|| {}),
    };
    assert_eq!(handle.queue_manual_context_compress(), Ok(false));
}

#[test]
fn failed_durable_supplement_append_releases_command_id_for_retry() {
    let (command_tx, _command_rx) = std::sync::mpsc::channel();
    let (reply_tx, _reply_rx) = std::sync::mpsc::channel();
    let handle = CoreSessionWorkerHandle {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        command_tx,
        event_tx: std::sync::mpsc::channel().0,
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: true,
            queue: Vec::new(),
        })),
        cancel_requested: Arc::new(AtomicBool::new(false)),
        manual_compact_requested: Arc::new(AtomicBool::new(false)),
        cancel_generation: Arc::new(AtomicU64::new(0)),
        shutdown_requested: Arc::new(AtomicBool::new(false)),
        reply_tx,
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        background_cancel: Arc::new(|| {}),
    };

    assert_eq!(
        handle.try_add_user_supplement_with_command_id_after(
            "first",
            Some("supplement-command".to_string()),
            || Err("persist failed".to_string()),
        ),
        Err("persist failed".to_string())
    );
    assert!(handle.command_ids.lock().unwrap().pending.is_empty());
    assert!(handle
        .try_add_user_supplement_with_command_id_after(
            "retry",
            Some("supplement-command".to_string()),
            || Ok(()),
        )
        .unwrap());
    assert_eq!(handle.supplement_mailbox.lock().unwrap().queue.len(), 1);
}

#[test]
fn failed_runtime_update_notification_rolls_back_pending_update() {
    use agent_core::RuntimeConfigField;

    let (command_tx, command_rx) = std::sync::mpsc::channel();
    drop(command_rx);
    let (reply_tx, _reply_rx) = std::sync::mpsc::channel();
    let pending_runtime_updates = Arc::new(Mutex::new(Vec::new()));
    let handle = CoreSessionWorkerHandle {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        command_tx,
        event_tx: std::sync::mpsc::channel().0,
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: false,
            queue: Vec::new(),
        })),
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        cancel_requested: Arc::new(AtomicBool::new(false)),
        manual_compact_requested: Arc::new(AtomicBool::new(false)),
        cancel_generation: Arc::new(AtomicU64::new(0)),
        shutdown_requested: Arc::new(AtomicBool::new(false)),
        reply_tx,
        pending_runtime_updates: Arc::clone(&pending_runtime_updates),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        background_cancel: Arc::new(|| {}),
    };

    assert_eq!(
        handle.update_runtime_config(RuntimeConfigField::Model, "orphan-model".to_string()),
        Err("core_session_worker_stopped".to_string())
    );
    assert!(
        pending_runtime_updates.lock().unwrap().is_empty(),
        "failed model update must not remain pending"
    );

    assert_eq!(
        handle.update_max_rounds(77),
        Err("core_session_worker_stopped".to_string())
    );
    assert!(
        pending_runtime_updates.lock().unwrap().is_empty(),
        "failed max-rounds update must not remain pending"
    );
}

#[test]
fn recovered_turn_batch_rejects_duplicate_ids_and_rolls_back_closed_send() {
    let (command_tx, command_rx) = std::sync::mpsc::channel();
    drop(command_rx);
    let (reply_tx, _reply_rx) = std::sync::mpsc::channel();
    let handle = CoreSessionWorkerHandle {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        command_tx,
        event_tx: std::sync::mpsc::channel().0,
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: false,
            queue: Vec::new(),
        })),
        cancel_requested: Arc::new(AtomicBool::new(false)),
        manual_compact_requested: Arc::new(AtomicBool::new(false)),
        cancel_generation: Arc::new(AtomicU64::new(0)),
        shutdown_requested: Arc::new(AtomicBool::new(false)),
        reply_tx,
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        background_cancel: Arc::new(|| {}),
    };
    assert_eq!(
        handle.run_turn_batch_with_command_ids(
            "task",
            None,
            Some("same".to_string()),
            vec![("supplement".to_string(), Some("same".to_string()))],
        ),
        Err("core_command_batch_duplicate_id".to_string())
    );
    assert!(handle.command_ids.lock().unwrap().pending.is_empty());
    assert_eq!(
        handle.run_turn_batch_with_command_ids(
            "task",
            None,
            Some("task-id".to_string()),
            vec![("supplement".to_string(), Some("supplement-id".to_string()))],
        ),
        Err("core_session_worker_stopped".to_string())
    );
    assert!(handle.command_ids.lock().unwrap().pending.is_empty());
}

fn tmp_dir(name: &str) -> PathBuf {
    let mut dir = std::env::temp_dir();
    dir.push(format!(
        "timem_session_worker_{}_{}_{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_config() -> ModelServiceConfig {
    ModelServiceConfig {
        interaction: Default::default(),
        model: "test-model".to_string(),
        base_url: "http://127.0.0.1/v1".to_string(),
        api_key: "dummy".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        timeout_secs: 10,
        max_llm_output_tokens: 10_000,
        max_llm_input_tokens: 100_000,
        api_protocol: ApiProtocol::OpenAiCompatible,
        response_protocol: agent_core::ResponseProtocolKind::Json,
        openai_compatible: agent_core::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

fn confirmed_xml_response(content: &str) -> String {
    let confirmed = format!(
        "<finish_confirm>{}</finish_confirm>",
        agent_core::response_protocol::xml_suite::FINISH_CONFIRM_PREFIX
    );
    let insertion_point = content
        .find("<toolgen_retrospect")
        .or_else(|| content.find("<final_answer"))
        .expect("confirmed XML response must contain a final branch");
    format!(
        "{}{}{}",
        &content[..insertion_point],
        confirmed,
        &content[insertion_point..]
    )
}

fn test_worker_config(
    dir: &std::path::Path,
    session_id: &str,
    ordinal: u32,
) -> CoreSessionWorkerConfig {
    CoreSessionWorkerConfig::new(
        CoreSessionWorkerIdentity::new(session_id, ordinal, None, None),
        CoreSessionWorkerWorkspace::new(
            dir,
            dir.join("audit").join("api_audit.json"),
            "test_worker",
            "test_machine",
        ),
    )
}

struct SupplementReplayModel {
    calls: Arc<Mutex<u32>>,
}

struct ImmediateFinalPromptCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
}

#[cfg(unix)]
struct SupplementDispatchTimeoutModel {
    prompts: Arc<Mutex<Vec<String>>>,
    entered_first_call: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(unix)]
impl ModelClient for SupplementDispatchTimeoutModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call_no = {
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(prompt.to_string());
            prompts.len()
        };
        let _ = should_cancel;
        if call_no == 1 {
            self.entered_first_call
                .store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"working","free_talk":"开始长时间本地动作。","working_still_action":[{"run_bash":{"cmd":"sleep 3","timeout_ms":10000}}]}"#.to_string(),
                model_name: "test-model".to_string(),
                usage: UsageStats {
                    llm_calls: 1,
                    prompt_tokens: 1_000,
                    completion_tokens: 10,
                    total_tokens: 1_010,
                    ..UsageStats::zero()
                },
                truncated: false,
            });
        }

        // Scheduling is platform-dependent: the dispatch-timeout note may not
        // be injected yet when an early follow-up request is built (observed on
        // Windows). Keep working until the note actually arrives so the test
        // does not depend on timer granularity.
        let has_dispatch_timeout = prompt.contains("USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT")
            && prompt.contains("WORKER_SUPPLEMENT_AFTER_TIMEOUT");
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: if has_dispatch_timeout {
                r#"{"status":"ALL_FINISHED","final_answer":"WORKER_DISPATCH_TIMEOUT_OK"}"#
            } else {
                r#"{"status":"working","free_talk":"continue.","working_still_action":[{"run_bash":{"cmd":"sleep 3","timeout_ms":10000}}]}"#
            }
            .to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[cfg(unix)]
struct BackgroundThenFinalModel {
    calls: u32,
    command: String,
    final_delay: Duration,
}

#[cfg(unix)]
struct TimeoutThenFinalModel {
    calls: u32,
    command: String,
    final_delay: Duration,
}

struct TruncatedEventModel {
    truncated: bool,
}

impl ModelClient for TruncatedEventModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"EVENT_FLAG"}"#.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: self.truncated,
        })
    }
}

#[cfg(unix)]
impl ModelClient for TimeoutThenFinalModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = if self.calls == 1 {
            serde_json::json!({
                "status": "working",
                "working_still_action": [{"run_bash": {"cmd": self.command, "timeout_ms":50}}]
            })
            .to_string()
        } else {
            std::thread::sleep(self.final_delay);
            r#"{"status":"ALL_FINISHED","final_answer":"TIMEOUT_STARTED"}"#.to_string()
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[cfg(unix)]
impl ModelClient for BackgroundThenFinalModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = if self.calls == 1 {
            serde_json::json!({
                "status": "working",
                "working_still_action": [{"run_bash": {"cmd": self.command, "background":true}}]
            })
            .to_string()
        } else {
            std::thread::sleep(self.final_delay);
            r#"{"status":"ALL_FINISHED","final_answer":"BACKGROUND_STARTED"}"#.to_string()
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

impl ModelClient for ImmediateFinalPromptCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"IMMEDIATE_FINAL"}"#.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 1_000,
                completion_tokens: 10,
                total_tokens: 1_010,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

impl ModelClient for SupplementReplayModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let call_no = *calls;
        drop(calls);
        if call_no == 1 {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(200) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let has_supplement = prompt.contains("## USER") && prompt.contains("SUPPLEMENT");
        let content = if has_supplement {
            r#"{"status":"ALL_FINISHED","final_answer":"SUPPLEMENT_WORKER_OK"}"#
        } else {
            r#"{"status":"ALL_FINISHED","final_answer":"STALE"}"#
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: if has_supplement { 1_200 } else { 1_000 },
                completion_tokens: 10,
                total_tokens: if has_supplement { 1_210 } else { 1_010 },
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn model_response_event_preserves_truncated_flag() {
    for expected in [false, true] {
        let dir = tmp_dir(if expected {
            "truncated_event_true"
        } else {
            "truncated_event_false"
        });
        let mut core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        core.set_response_protocol(ResponseProtocolKind::Json);
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            test_config(),
            test_worker_config(&dir, "truncated_event", 1),
            TruncatedEventModel {
                truncated: expected,
            },
        );
        let handle = worker.handle();
        worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker lifecycle");
        handle.run_turn("check event flag", None).unwrap();

        let observed = loop {
            match worker
                .events()
                .recv_timeout(Duration::from_secs(3))
                .expect("worker should emit a model response")
            {
                CoreSessionWorkerEvent::ModelResponse { truncated, .. } => break truncated,
                CoreSessionWorkerEvent::TurnFinished { .. } => {
                    panic!("turn finished before model response event")
                }
                _ => {}
            }
        };
        assert_eq!(observed, expected);
        worker.shutdown().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(unix)]
fn idle_exit_command(release: &std::path::Path) -> String {
    let quoted = release.to_string_lossy().replace('\'', "'\"'\"'");
    // Hold the real child until the test observes TurnFinished, not for a
    // guessed model/turn duration. Bound the fixture even if the test fails.
    format!(
        "i=0; while [ ! -f '{quoted}' ]; do i=$((i + 1)); [ \"$i\" -lt 1000 ] || exit 124; sleep 0.01; done; printf idle_done"
    )
}

#[cfg(unix)]
#[test]
fn idle_worker_emits_terminal_topic_when_background_bash_exits_after_turn_finish() {
    check_idle_background_exit(Duration::ZERO);
}

#[cfg(unix)]
#[test]
fn idle_worker_emits_terminal_topic_when_background_bash_exits_after_turn_finish_with_slow_final() {
    check_idle_background_exit(Duration::from_millis(800));
}

#[cfg(unix)]
fn check_idle_background_exit(final_delay: Duration) {
    let dir = tmp_dir(&format!(
        "idle_background_exit_topic_{}",
        final_delay.as_millis()
    ));
    let release = dir.join("release child after turn");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "idle_background_exit_topic", 1),
        BackgroundThenFinalModel {
            calls: 0,
            command: idle_exit_command(&release),
            final_delay,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle
        .run_turn("start background work", None)
        .expect("turn should enqueue");

    let mut action_id = None;
    let mut turn_finished = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match worker.events().recv_timeout(Duration::from_millis(500)) {
            Ok(CoreSessionWorkerEvent::Topics(events)) => {
                for event in events {
                    if event.payload["status"] == "background_running" {
                        action_id = event.payload["action_id"].as_str().map(str::to_string);
                    }
                    if turn_finished
                        && event.payload["status"] == "completed"
                        && event.payload["action_id"].as_str() == action_id.as_deref()
                    {
                        assert_eq!(event.payload["exit_status"], "0");
                        assert_eq!(event.payload["action"], "run_bash");
                        worker.shutdown().unwrap();
                        let _ = std::fs::remove_dir_all(dir);
                        return;
                    }
                }
            }
            Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => {
                assert!(!outcome.running_jobs.is_empty());
                turn_finished = true;
                std::fs::write(&release, b"release").unwrap();
            }
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    panic!("idle worker did not publish the background process terminal topic");
}

/// Scripted model for the `wait_event` job wake: the first call starts a
/// short background job, the second call waits on it, the third call
/// captures the prompt (which carries the `wait_event` result) and finishes.
#[cfg(unix)]
struct BackgroundWaitThenCaptureModel {
    calls: u32,
    before_wait: Option<(Sender<()>, Receiver<()>)>,
    /// Gate for the background job: it exits (with code 3) once this file
    /// exists, so the test releases it while `wait_event` is blocking.
    command: String,
    prompt: Arc<Mutex<String>>,
}

#[cfg(unix)]
impl ModelClient for BackgroundWaitThenCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        if self.calls == 2 {
            if let Some((entered, resume)) = self.before_wait.take() {
                entered.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        }
        let content = match self.calls {
            1 => serde_json::json!({
                "status": "working",
                "working_still_action": [{"run_bash": {
                    "cmd": self.command,
                    "background": true
                }}]
            })
            .to_string(),
            2 => serde_json::json!({
                "status": "working",
                "working_still_action": [{"wait_event": {"timeout_secs": 5, "expect_event": "Waiting for the test's wake"}}]
            })
            .to_string(),
            _ => {
                *self.prompt.lock().unwrap() = prompt.to_string();
                r#"{"status":"ALL_FINISHED","final_answer":"WAITED_FOR_JOB"}"#.to_string()
            }
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

/// A background job that exits while this worker is blocked in `wait_event`
/// signals a reason; the ordinary next request carries the exit details.
#[cfg(unix)]
#[test]
fn a_background_job_exit_wakes_wait_and_reaches_the_next_request_normally() {
    let dir = tmp_dir("wait_event_job_wake");
    let release = dir.join("release job while waiting");
    let quoted = release.to_string_lossy().replace('\'', "'\"'\"'");
    let command = format!(
        "i=0; while [ ! -f '{quoted}' ]; do i=$((i + 1)); [ \"$i\" -lt 1000 ] || exit 124; sleep 0.01; done; exit 3"
    );
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let prompt = Arc::new(Mutex::new(String::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "wait_event_job_wake", 1),
        BackgroundWaitThenCaptureModel {
            calls: 0,
            before_wait: None,
            command,
            prompt: Arc::clone(&prompt),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle
        .run_turn("wait for the job", None)
        .expect("turn should enqueue");
    let mut finished = None;
    let mut released = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while finished.is_none() {
        // Release the job only once the worker is blocked in `wait_event`:
        // the exit must land inside the wait window, never before it.
        if !released && handle.wait_event_active() {
            std::fs::write(&release, b"release").unwrap();
            released = true;
        }
        match worker.events().recv_timeout(Duration::from_millis(50)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => finished = Some(outcome),
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "turn did not finish");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let outcome = finished.expect("turn finished");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        released,
        "the wait never became active; nothing was released"
    );
    let prompt = prompt.lock().unwrap().clone();
    assert_eq!(outcome.text, "WAITED_FOR_JOB");
    assert_eq!(wait_event_receipt(&prompt), "event received");
    assert_eq!(prompt.matches("RUNNING_JOB_UPDATE:").count(), 1);
    assert!(prompt.contains("Exit status: 3"));
}

#[cfg(unix)]
#[test]
fn pending_job_between_request_and_wait_is_reported_and_applied_once() {
    let dir = tmp_dir("wait_event_pending_job");
    let release = dir.join("release-job");
    let quoted = release.to_string_lossy().replace('\'', "'\"'\"'");
    let command = format!(
        "i=0; while [ ! -f '{quoted}' ]; do i=$((i + 1)); [ \"$i\" -lt 1000 ] || exit 124; sleep 0.01; done; exit 3"
    );
    let core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let prompt = Arc::new(Mutex::new(String::new()));
    let (entered, t0) = mpsc::channel();
    let (release_model, resume) = mpsc::channel();
    let (job_attempt, attempt) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "wait_event_pending_job", 1),
        BackgroundWaitThenCaptureModel {
            calls: 0,
            command,
            prompt: Arc::clone(&prompt),
            before_wait: Some((entered, resume)),
        },
    );
    let h = worker.handle();
    h.wait_event_slot.lock().unwrap().job_attempt = Some(job_attempt);
    h.run_turn("wait for the job", None).unwrap();
    t0.recv_timeout(Duration::from_secs(5)).unwrap();
    std::fs::write(&release, b"release").unwrap();
    assert_eq!(
        attempt.recv_timeout(Duration::from_secs(5)).unwrap(),
        WakeOutcome::NotWaiting
    );
    release_model.send(()).unwrap();
    assert_eq!(wait_turn_finished(&worker).text, "WAITED_FOR_JOB");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    let prompt = prompt.lock().unwrap();
    assert_eq!(prompt.matches("RUNNING_JOB_UPDATE:").count(), 1);
    assert!(prompt.contains("Exit status: 3"));
    assert_eq!(wait_event_receipt(&prompt), "event received");
}

/// Without an active wait, a job exit must leave the wait path untouched:
/// the worker never reports a wait, and the terminal topic is the only
/// trace of the job (the existing idle-exit tests cover the topic itself).
#[cfg(unix)]
#[test]
fn a_background_job_exit_without_an_active_wait_has_no_wait_side_effect() {
    let dir = tmp_dir("wait_event_job_no_wait");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "wait_event_job_no_wait", 1),
        BackgroundThenFinalModel {
            calls: 0,
            command: "true".to_string(),
            final_delay: Duration::ZERO,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    assert!(!handle.wait_event_active(), "idle worker has no wait");
    handle
        .run_turn("start and finish", None)
        .expect("turn should enqueue");
    let mut finished = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    while finished.is_none() {
        assert!(!handle.wait_event_active(), "no wait was ever active");
        match worker.events().recv_timeout(Duration::from_millis(200)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => finished = Some(outcome),
            Ok(CoreSessionWorkerEvent::Topics(events)) => {
                for event in &events {
                    assert_ne!(event.payload["action"], "wait_event", "{events:?}");
                }
            }
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "turn did not finish");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let outcome = finished.expect("turn finished");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!handle.wait_event_active(), "no wait left behind");
    assert_eq!(outcome.text, "BACKGROUND_STARTED");
}

struct WaitCatalogModel(Sender<(bool, bool)>);

impl ModelClient for WaitCatalogModel {
    fn call_model(
        &mut self,
        _: &ModelServiceConfig,
        _: &str,
        _: &std::path::Path,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        unreachable!("inspect the actual interaction request")
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &agent_core::ModelInteractionRequest,
        _: &std::path::Path,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.0
            .send((
                request.rendered_prompt.contains("#### `wait_event`"),
                request.tools.iter().any(|tool| tool.name == "wait_event"),
            ))
            .unwrap();
        let native = request.resolved_mode == agent_core::ToolCallMode::Native;
        Ok(LlmResponse {
            tool_calls: if native {
                vec![agent_core::NativeToolCall {
                    assistant_continuation: None,
                    id: "catalog_finish".into(),
                    name: "task_finished".into(),
                    arguments: serde_json::json!({"summary":"CATALOG_OK"}),
                    raw_arguments: r#"{"summary":"CATALOG_OK"}"#.into(),
                }]
            } else {
                vec![]
            },
            content: if native {
                String::new()
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"CATALOG_OK"}"#.into()
            },
            model_name: config.model.clone(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[test]
fn wait_event_catalog_matches_worker_and_synchronous_entry_capabilities() {
    use agent_core::ToolCallMode::{Inline, Native};
    let dir = tmp_dir("wait_event_catalog_gated");
    let new_core = || {
        AgentCore::new(
            "{{ response_protocol }}\n{{TOOL_CATALOG}}",
            CoreProfile {
                model: "test-model".into(),
            },
            &dir,
        )
    };
    for mode in [Inline, Native] {
        let mut config = test_config();
        config.interaction.tool_call_mode = mode;
        let (tx, rx) = mpsc::channel();
        let worker = CoreSessionWorker::spawn_with_model_client(
            new_core(),
            config.clone(),
            test_worker_config(&dir, "wait_catalog_worker", 1),
            WaitCatalogModel(tx),
        );
        worker.handle().run_turn("catalog", None).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            (mode == Inline, mode == Native)
        );
        assert_eq!(wait_turn_finished(&worker).text, "CATALOG_OK");
        worker.shutdown().unwrap();
        for resume in [false, true] {
            let (tx, rx) = mpsc::channel();
            let run = if resume {
                resume_synchronous_turn_with_model_client
            } else {
                run_synchronous_turn_with_model_client
            };
            let outcome = run(
                &mut new_core(),
                &mut config,
                TurnInput {
                    input: "catalog",
                    session: "wait_catalog_direct",
                    audit_file: &dir.join("audit.json"),
                    runtime: "test",
                    run_bash_target: "test",
                    additional_context: None,
                    images: &[],
                },
                &mut agent_core::NoopTurnUi,
                None,
                &mut WaitCatalogModel(tx),
            );
            assert_eq!(rx.try_recv().unwrap(), (false, false));
            assert_eq!(outcome.text, "CATALOG_OK");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Scripted model for the persist-then-wake tests: the first call blocks the
/// turn in `wait_event`, the second one captures the prompt the model sees
/// after the wait and finishes the turn.
struct WaitThenCaptureModel {
    calls: u32,
    after_probe: Option<(Sender<()>, Receiver<()>)>,
    prompt: Arc<Mutex<String>>,
}

impl ModelClient for WaitThenCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if let Some((entered, release)) = self.after_probe.take() {
            WAIT_AFTER_PROBE_HOOK.with(|hook| {
                hook.replace(Some(Box::new(move || {
                    entered.send(()).unwrap();
                    release.recv_timeout(Duration::from_secs(10)).unwrap();
                })));
            });
        }
        self.calls += 1;
        let content = match self.calls {
            1 => serde_json::json!({
                "status": "working",
                "working_still_action": [{"wait_event": {"timeout_secs": 2, "expect_event": "Waiting for the test's wake"}}]
            })
            .to_string(),
            _ => {
                *self.prompt.lock().unwrap() = prompt.to_string();
                r#"{"status":"ALL_FINISHED","final_answer":"AFTER_WAIT"}"#.to_string()
            }
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

/// Runs a turn that blocks in `wait_event`, calls `admit` once the wait is
/// active, and returns (admission result, captured follow-up prompt).
fn admit_supplement_during_wait(
    name: &str,
    admit: &dyn Fn(&CoreSessionWorkerHandle) -> Result<bool, String>,
) -> (Result<bool, String>, String) {
    let dir = tmp_dir(name);
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let prompt = Arc::new(Mutex::new(String::new()));
    let (entered, observed) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, name, 1),
        WaitThenCaptureModel {
            calls: 0,
            after_probe: Some((entered, resume)),
            prompt: Arc::clone(&prompt),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle
        .run_turn("wait for input", None)
        .expect("turn should enqueue");
    observed
        .recv_timeout(Duration::from_secs(5))
        .expect("wait completed its entry probe");
    let admitted = admit(&handle);
    release.send(()).unwrap();
    wait_turn_finished(&worker);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let captured = prompt.lock().unwrap().clone();
    (admitted, captured)
}

/// v2.2 ①: an input whose Host durable append is refused must not wake the
/// wait. The wait is still active right after the refused admission, the
/// turn ends by the wait's own timeout, and the follow-up prompt never
/// carries the refused text.
#[test]
fn a_refused_durable_append_does_not_wake_the_wait() {
    let wait_still_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = Arc::clone(&wait_still_active);
    let (admitted, prompt) = admit_supplement_during_wait("wait_event_refused_append", &|h| {
        let r = h.try_add_user_supplement_with_command_id_after(
            "REFUSED_DURABLE_APPEND",
            Some("cmd_refused".to_string()),
            || Err("QA_DURABLE_APPEND_REFUSED".to_string()),
        );
        observed.store(h.wait_event_active(), std::sync::atomic::Ordering::SeqCst);
        r
    });
    assert_eq!(
        admitted,
        Err("QA_DURABLE_APPEND_REFUSED".to_string()),
        "the refusal is the Host's answer, unchanged"
    );
    assert!(
        wait_still_active.load(std::sync::atomic::Ordering::SeqCst),
        "a refused input must leave the wait untouched"
    );
    assert!(
        !prompt.contains("REFUSED_DURABLE_APPEND"),
        "the model must never see an input the Host refused: {prompt}"
    );
}

/// Scripted model for the T0 tests. Call 1 plays "the model is generating
/// the wait_event call": before it returns the call, an input is queued on
/// the worker (the wait is not active yet, so the input lands in the
/// supplement queue after T0 — the model has never seen it). Call 2
/// captures the prompt the model sees after the wait.
struct QueueDuringGenerationModel {
    calls: u32,
    handle: Arc<Mutex<Option<CoreSessionWorkerHandle>>>,
    /// Inputs to queue while "generating" call 1.
    to_queue: Vec<&'static str>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
    prompt: Arc<Mutex<String>>,
}

impl ModelClient for QueueDuringGenerationModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = match self.calls {
            1 => {
                let handle = self.handle.lock().unwrap().clone();
                if let Some(handle) = handle {
                    for text in self.to_queue.clone() {
                        assert!(
                            !handle.wait_event_active(),
                            "the wait must not be active while the model generates its call"
                        );
                        assert!(
                            handle.try_add_user_supplement(text),
                            "queue accepts the input while the turn runs"
                        );
                        self.queued
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                serde_json::json!({
                    "status": "working",
                    "working_still_action": [{"wait_event": {"timeout_secs": 3, "expect_event": "Waiting for the test's wake"}}]
                })
                .to_string()
            }
            _ => {
                *self.prompt.lock().unwrap() = prompt.to_string();
                r#"{"status":"ALL_FINISHED","final_answer":"AFTER_WAIT"}"#.to_string()
            }
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

/// Runs a turn whose model queues `to_queue` while generating the
/// `wait_event` call (the T0–T1 window) and returns the captured follow-up
/// prompt together with how many inputs were queued.
fn run_t0_window(name: &str, to_queue: Vec<&'static str>) -> (usize, String) {
    let dir = tmp_dir(name);
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let handle_slot: Arc<Mutex<Option<CoreSessionWorkerHandle>>> = Arc::new(Mutex::new(None));
    let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let prompt = Arc::new(Mutex::new(String::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, name, 1),
        QueueDuringGenerationModel {
            calls: 0,
            handle: Arc::clone(&handle_slot),
            to_queue,
            queued: Arc::clone(&queued),
            prompt: Arc::clone(&prompt),
        },
    );
    *handle_slot.lock().unwrap() = Some(worker.handle());
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    worker
        .handle()
        .run_turn("wait for input", None)
        .expect("turn should enqueue");
    let mut finished = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !finished {
        match worker.events().recv_timeout(Duration::from_millis(20)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => finished = true,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "turn did not finish");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    assert!(finished, "turn finished");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let captured = prompt.lock().unwrap().clone();
    (queued.load(std::sync::atomic::Ordering::SeqCst), captured)
}

/// Parses every embedded `action_result` line of a prompt and returns the
/// `wait_event` reports (the parsed `tool_output.content`) in order.
fn wait_event_receipt(prompt: &str) -> String {
    let [receipt]: [String; 1] = wait_event_receipts(prompt)
        .try_into()
        .expect("one wait receipt");
    receipt
}

fn wait_event_receipts(prompt: &str) -> Vec<String> {
    prompt
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|value| {
            let result = &value["action_result"];
            let text = result["tool_output"]["content"].as_str()?;
            let status = match text {
                "event received" => "completed",
                "timeout" => "timeout",
                _ => return None,
            };
            assert_eq!(result["tool_output"], serde_json::json!({"content":text}));
            assert_eq!(
                result["runtime_metadata"],
                serde_json::json!({"status":status})
            );
            Some(text.to_owned())
        })
        .collect()
}

#[test]
fn two_inputs_queued_during_generation_wake_once_and_both_apply_in_order() {
    let (queued, prompt) = run_t0_window(
        "wait_event_t0_two",
        vec!["FIRST_DURING_GENERATION", "SECOND_DURING_GENERATION"],
    );
    assert_eq!(queued, 2);
    assert_eq!(wait_event_receipt(&prompt), "event received");
    let first = "FIRST_DURING_GENERATION";
    let second = "SECOND_DURING_GENERATION";
    assert_eq!(prompt.matches(first).count(), 1);
    assert_eq!(prompt.matches(second).count(), 1);
    assert!(prompt.find(first).unwrap() < prompt.find(second).unwrap());
}

#[test]
fn an_empty_queue_after_t0_lets_the_wait_block_until_timeout() {
    let (queued, prompt) = run_t0_window("wait_event_t0_empty", vec![]);
    assert_eq!(queued, 0);
    assert_eq!(wait_event_receipt(&prompt), "timeout");
}

struct EntryContextWaitModel {
    call: usize,
    requests: Sender<String>,
    release_entry: Option<Receiver<()>>,
    after_probe: Option<(Sender<()>, Receiver<()>)>,
}

impl ModelClient for EntryContextWaitModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.call += 1;
        self.requests.send(prompt.into()).unwrap();
        if let Some(release) = self.release_entry.take() {
            release.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        if let Some((entered, release)) = self.after_probe.take() {
            WAIT_AFTER_PROBE_HOOK.with(|hook| {
                hook.replace(Some(Box::new(move || {
                    entered.send(()).unwrap();
                    release.recv_timeout(Duration::from_secs(5)).unwrap();
                })));
            });
        }
        let content = if self.call <= 2 {
            r#"{"status":"working","working_still_action":[{"wait_event":{"timeout_secs":1,"expect_event":"Waiting for the scripted wake"}}]}"#
        } else {
            r#"{"status":"ALL_FINISHED","final_answer":"ENTRY_CONTEXT_DONE"}"#
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.into(),
            model_name: "test-model".into(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

const ENTRY_WORK: &str = "Session work file: Timem.md. You SHOULD update it.\n\n[BEGIN SESSION INSTRUCTION file=\"Timem.md\"]\nENTRY_WORK_BASE\n[END SESSION INSTRUCTION]";

fn context_entry_requests(
    name: &str,
    at_entry: impl FnOnce(&CoreSessionWorkerHandle),
    after_selection: Option<fn(&CoreSessionWorkerHandle)>,
) -> [String; 3] {
    let dir = tmp_dir(name);
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    core.set_user_system_prompt("ENTRY_USER_BASE".into())
        .unwrap();
    core.set_external_reply_guidance(agent_core::ExternalReplyGuidance {
        external: false,
        feishu: true,
    });
    let (request_tx, request_rx) = mpsc::channel();
    let (entry_tx, entry_rx) = mpsc::channel();
    let (selected_tx, selected_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, name, 1),
        EntryContextWaitModel {
            call: 0,
            requests: request_tx,
            release_entry: Some(entry_rx),
            after_probe: after_selection.map(|_| (selected_tx, resume_rx)),
        },
    );
    let h = worker.handle();
    h.run_turn("wait for pending context", Some(ENTRY_WORK.into()))
        .unwrap();
    let request = || request_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let first = request();
    assert!(!h.wait_event_active());
    at_entry(&h);
    entry_tx.send(()).unwrap();
    if let Some(update) = after_selection {
        selected_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            h.wait_event_slot
                .lock()
                .unwrap()
                .active
                .as_ref()
                .unwrap()
                .signaled
        );
        update(&h);
        resume_tx.send(()).unwrap();
    }
    let requests = [first, request(), request()];
    assert_eq!(wait_turn_finished(&worker).text, "ENTRY_CONTEXT_DONE");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    requests
}

#[test]
fn changed_setting_and_resident_wake_at_entry_apply_once_and_do_not_replay() {
    let [first, next, last] = context_entry_requests(
        "wait_effective_setting",
        |h| {
            h.update_user_system_prompt("ENTRY_USER_CHANGED".into())
                .unwrap();
        },
        None,
    );
    assert_eq!(wait_event_receipt(&next), "event received");
    assert!(first.contains("ENTRY_USER_BASE"));
    assert!(!next.contains("ENTRY_USER_BASE"));
    assert_eq!(next.matches("ENTRY_USER_CHANGED").count(), 1);
    assert_eq!(wait_event_receipts(&last), ["event received", "timeout"]);

    let [first, next, last] = context_entry_requests(
        "wait_effective_resident",
        |h| {
            assert!(h
                .refresh_resident_work(ENTRY_WORK.replace("ENTRY_WORK_BASE", "ENTRY_WORK_CHANGED"))
                .unwrap());
        },
        None,
    );
    assert!(first.contains("ENTRY_WORK_BASE"));
    assert_eq!(wait_event_receipt(&next), "event received");
    assert!(!next.contains("ENTRY_WORK_BASE"));
    assert_eq!(next.matches("ENTRY_WORK_CHANGED").count(), 1);
    assert_eq!(wait_event_receipts(&last), ["event received", "timeout"]);
}

#[test]
fn isolated_effective_entry_noops_and_blank_attachment_time_out() {
    for control in ["trim", "hidden_role", "guidance", "work", "blank_scoped"] {
        let [first, next, _] = context_entry_requests(
            control,
            |h| match control {
                "trim" => h
                    .update_user_system_prompt("  ENTRY_USER_BASE\n".into())
                    .unwrap(),
                "hidden_role" => h
                    .update_role_system_prompt("ENTRY_HIDDEN_ROLE".into())
                    .unwrap(),
                "guidance" => h
                    .update_external_reply_guidance(agent_core::ExternalReplyGuidance {
                        external: true,
                        feishu: true,
                    })
                    .unwrap(),
                "work" => assert!(h.refresh_resident_work(ENTRY_WORK.into()).unwrap()),
                "blank_scoped" => assert!(queue_blank_scoped_image(h).unwrap()),
                _ => unreachable!(),
            },
            None,
        );
        assert_eq!(wait_event_receipt(&next), "timeout", "{control}");
        assert!(first.contains("ENTRY_WORK_BASE"));
        assert_eq!(next.matches("ENTRY_WORK_BASE").count(), 1);
        assert!(first.contains(agent_core::EXTERNAL_REPLY_FEISHU_GUIDANCE));
        assert_eq!(
            next.matches(agent_core::EXTERNAL_REPLY_FEISHU_GUIDANCE)
                .count(),
            1
        );
        assert!(!next.contains("ENTRY_HIDDEN_ROLE"));
        assert!(!next.contains("BLANK_ATTACH_CONTEXT"));
    }
}

fn queue_blank_scoped_image(h: &CoreSessionWorkerHandle) -> Result<bool, String> {
    h.try_add_external_request_with_images_context_command_id_and_revocation_after(
        "blank-scope",
        " \t\n",
        Some("BLANK_ATTACH_CONTEXT".into()),
        vec![agent_core::ModelImagePart::with_id(
            "image/png",
            "QUJD",
            "blank-image",
        )],
        Some("blank-attachment".into()),
        agent_core::ExternalRequestRevocation::new(),
        || Ok(()),
    )
}

#[test]
fn blank_scoped_image_does_not_wake_a_live_wait_or_apply_context() {
    let (accepted, next) =
        admit_supplement_during_wait("wait_blank_scoped_live", &queue_blank_scoped_image);
    assert_eq!(accepted, Ok(true));
    assert_eq!(wait_event_receipt(&next), "timeout");
    assert!(!next.contains("BLANK_ATTACH_CONTEXT"));
}

#[test]
fn settings_supersession_before_and_after_selection_respects_request_authority() {
    let original = |h: &CoreSessionWorkerHandle| {
        h.update_user_system_prompt("ENTRY_USER_BASE".into())
            .unwrap()
    };
    for replace_after in [false, true] {
        let [first, next, last] = context_entry_requests(
            "wait_setting_supersession",
            |h| {
                h.update_user_system_prompt("ENTRY_NEVER_REPLAY".into())
                    .unwrap();
                if !replace_after {
                    original(h);
                }
            },
            replace_after.then_some(original as fn(&CoreSessionWorkerHandle)),
        );
        let receipt = if replace_after {
            "event received"
        } else {
            "timeout"
        };
        assert_eq!(wait_event_receipt(&next), receipt);
        assert!(first.contains("ENTRY_USER_BASE"));
        assert_eq!(next.matches("ENTRY_USER_BASE").count(), 1);
        assert!(!next.contains("ENTRY_NEVER_REPLAY"));
        assert_eq!(wait_event_receipts(&last), [receipt, "timeout"]);
    }
}

/// Pending-input membership (replaces the former T0 timestamp peek): the
/// queue's membership under the mailbox lock IS the request baseline. The
/// NeedModel drain takes the whole queue, so whatever is still queued was
/// admitted after the last request's capture — no clock comparison, exact
/// at equal readings. Only real inputs count: a manual-compaction marker
/// and a revoked external request are not input; nothing is consumed.
#[test]
fn pending_input_is_queue_membership_not_a_clock_comparison() {
    let (ui, _slot, _cancel) = wait_event_ui_fixture();
    let mut mailbox = ui.supplement_mailbox.lock().unwrap();
    assert!(
        !mailbox.has_pending_input(),
        "an empty queue after the drain has nothing pending"
    );
    // Same clock reading as the (removed) baseline would have been: a
    // record stamped "now" still counts, equal or not.
    let now = Instant::now();
    mailbox.queue.push(QueuedSupplement {
        text: "MANUAL_COMPACT".into(),
        additional_context: None,
        images: Vec::new(),
        command_id: None,
        system_input: true,
        external_request_id: None,
        revoked: None,
        mail_card: None,
        queued_at: now,
        manual_context_compress: true,
    });
    assert!(
        !mailbox.has_pending_input(),
        "a manual compaction marker is not an input"
    );
    let revoked = agent_core::ExternalRequestRevocation::new();
    revoked.revoke();
    mailbox.queue.push(QueuedSupplement {
        text: "REVOKED".into(),
        additional_context: None,
        images: Vec::new(),
        command_id: None,
        system_input: false,
        external_request_id: Some("req_revoked".into()),
        revoked: Some(revoked),
        mail_card: None,
        queued_at: now,
        manual_context_compress: false,
    });
    assert!(
        !mailbox.has_pending_input(),
        "a revoked external request is dropped at drain and is not input"
    );
    mailbox.queue.push(QueuedSupplement {
        text: "REAL_INPUT".into(),
        additional_context: None,
        images: Vec::new(),
        command_id: None,
        system_input: true,
        external_request_id: None,
        revoked: None,
        mail_card: None,
        queued_at: now,
        manual_context_compress: false,
    });
    assert!(
        mailbox.has_pending_input(),
        "a real queued record is pending input, at any clock reading"
    );
    assert_eq!(mailbox.queue.len(), 3, "the check consumed nothing");
}

/// v2.2 ①: a persisted input still wakes the wait at once, and the durable
/// append runs BEFORE the wake: inside the Host closure the wait is still
/// active (nothing has consumed it yet).
#[test]
fn a_persisted_input_wakes_the_wait_only_after_the_durable_append() {
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let order_in_closure = Arc::clone(&order);
    let (admitted, prompt) = admit_supplement_during_wait("wait_event_persisted_wake", &|h| {
        let r = h.try_add_user_supplement_with_command_id_after(
            "PERSISTED_THEN_WAKE",
            Some("cmd_persisted".to_string()),
            || {
                order_in_closure
                    .lock()
                    .unwrap()
                    .push(format!("append:wait_active={}", h.wait_event_active()));
                Ok(())
            },
        );
        order.lock().unwrap().push(format!("admitted={r:?}"));
        r
    });
    assert_eq!(
        admitted,
        Ok(true),
        "persisted input is consumed by the wait"
    );
    let order = order.lock().unwrap().clone();
    assert_eq!(
        order,
        vec![
            "append:wait_active=true".to_string(),
            "admitted=Ok(true)".to_string(),
        ],
        "durable append runs first, while the wait is still unconsumed"
    );
    assert_eq!(prompt.matches("PERSISTED_THEN_WAKE").count(), 1);
    assert_eq!(wait_event_receipt(&prompt), "event received");
}

#[cfg(unix)]
#[test]
fn idle_worker_emits_terminal_topic_when_timed_out_bash_exits_after_turn_finish() {
    check_idle_timed_out_exit(Duration::ZERO);
}

#[cfg(unix)]
#[test]
fn idle_worker_emits_terminal_topic_when_timed_out_bash_exits_after_turn_finish_with_slow_final() {
    check_idle_timed_out_exit(Duration::from_millis(800));
}

#[cfg(unix)]
fn check_idle_timed_out_exit(final_delay: Duration) {
    let dir = tmp_dir(&format!(
        "idle_timeout_exit_topic_{}",
        final_delay.as_millis()
    ));
    let release = dir.join("release child after turn");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "idle_timeout_exit_topic", 1),
        TimeoutThenFinalModel {
            calls: 0,
            command: idle_exit_command(&release),
            final_delay,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle
        .run_turn("start timeout work", None)
        .expect("turn should enqueue");

    let mut action_id = None;
    let mut turn_finished = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match worker.events().recv_timeout(Duration::from_millis(500)) {
            Ok(CoreSessionWorkerEvent::Topics(events)) => {
                for event in events {
                    if event.payload["status"] == "background_running" {
                        action_id = event.payload["action_id"].as_str().map(str::to_string);
                        assert_eq!(event.payload["kind"]["mode"], "normal");
                    }
                    if turn_finished
                        && event.payload["status"] == "completed"
                        && event.payload["action_id"].as_str() == action_id.as_deref()
                    {
                        assert_eq!(event.payload["exit_status"], "0");
                        assert_eq!(event.payload["kind"]["mode"], "timeout");
                        assert!(event.payload["turn_id"]
                            .as_str()
                            .is_some_and(|id| !id.is_empty()));
                        worker.shutdown().unwrap();
                        let _ = std::fs::remove_dir_all(dir);
                        return;
                    }
                }
            }
            Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => {
                assert!(!outcome.running_jobs.is_empty());
                assert_eq!(outcome.running_jobs[0].kind, "timeout");
                turn_finished = true;
                std::fs::write(&release, b"release").unwrap();
            }
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = worker.shutdown();
    panic!("idle worker did not publish the timed-out process terminal topic");
}

#[test]
fn initial_supplement_batch_is_visible_before_an_immediate_final_can_close_the_mailbox() {
    let dir = tmp_dir("atomic_initial_supplement_batch");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "atomic_initial_supplement_batch", 1),
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn_batch_with_command_ids(
            "primary request",
            None,
            Some("primary-command".to_string()),
            vec![
                (
                    "first restored supplement".to_string(),
                    Some("supplement-command-1".to_string()),
                ),
                (
                    "second restored supplement".to_string(),
                    Some("supplement-command-2".to_string()),
                ),
            ],
        )
        .expect("worker should atomically accept the restored batch");

    let mut accepted = Vec::new();
    let mut turn_started = Vec::new();
    let mut projections = Vec::new();
    let mut primary_accepted_before_start = false;
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("immediate model should finish the batched turn")
        {
            CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                accepted.push(command_id);
            }
            CoreSessionWorkerEvent::TurnStarted { command_id, .. } => {
                primary_accepted_before_start = accepted
                    .iter()
                    .any(|accepted| accepted == "primary-command");
                turn_started.push(command_id);
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnProjection(projection) => projections.push(projection),
            CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected worker event: {other:?}"),
        }
    };

    assert_eq!(outcome.text, "IMMEDIATE_FINAL");
    assert_eq!(
        accepted,
        vec![
            "primary-command",
            "supplement-command-1",
            "supplement-command-2"
        ]
    );
    assert!(
        primary_accepted_before_start,
        "CommandAccepted must precede the authoritative TurnStarted boundary"
    );
    assert_eq!(
        turn_started,
        vec![Some("primary-command".to_string())],
        "one Core turn should emit exactly one lifecycle start"
    );
    assert!(projections.len() >= 2, "{projections:?}");
    let first_token = match projections.first().unwrap() {
        agent_core::TurnProjection::Active(active) => active.token.clone(),
        projection => panic!("first projection must be active: {projection:?}"),
    };
    let last_token = match projections.last().unwrap() {
        agent_core::TurnProjection::Finished(finished) => finished.token.clone(),
        projection => panic!("last projection must be finished: {projection:?}"),
    };
    assert_eq!(first_token, last_token);
    assert!(projections.iter().all(|projection| match projection {
        agent_core::TurnProjection::Active(active) => active.token == first_token,
        agent_core::TurnProjection::Finished(finished) => finished.token == first_token,
    }));
    assert_eq!(
        projections
            .iter()
            .filter(|projection| matches!(projection, agent_core::TurnProjection::Finished(_)))
            .count(),
        1
    );
    let prompts = prompts.lock().unwrap();
    assert_eq!(
        prompts.len(),
        1,
        "the initial batch should precede model I/O"
    );
    assert!(prompts[0].contains("primary request"));
    assert!(prompts[0].contains("first restored supplement"));
    assert!(prompts[0].contains("second restored supplement"));

    handle.request_shutdown().unwrap();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should stop")
        {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while stopping worker: {other:?}"),
        }
    }
}

/// Timing-sensitive: relies on a 10ms dispatch timeout racing the local
/// action loop; Windows CI scheduler granularity makes it flaky there.
#[cfg(unix)]
#[test]
fn worker_forces_dispatch_when_a_live_supplement_times_out_during_local_action() {
    let dir = tmp_dir("live_supplement_dispatch_timeout");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let entered_first_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut worker_config = test_worker_config(&dir, "live_supplement_dispatch_timeout", 1);
    worker_config.user_supplement_model_dispatch_timeout = Duration::from_millis(10);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        worker_config,
        SupplementDispatchTimeoutModel {
            prompts: Arc::clone(&prompts),
            entered_first_call: Arc::clone(&entered_first_call),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("initial worker task", None)
        .expect("worker should start turn");
    let started = Instant::now();
    while !entered_first_call.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(handle.try_add_user_supplement("WORKER_SUPPLEMENT_AFTER_TIMEOUT"));

    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(3))
            .expect("worker should finish dispatched supplement turn")
        {
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::CommandAccepted { .. }
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected worker event: {other:?}"),
        }
    };

    assert_eq!(outcome.text, "WORKER_DISPATCH_TIMEOUT_OK");
    let prompts = prompts.lock().unwrap();
    // The first request precedes the supplement; later requests may poll while
    // the dispatch-timeout note is not injected yet, so only the last request
    // is required to carry it.
    assert!(prompts.len() >= 2);
    assert!(!prompts[0].contains("WORKER_SUPPLEMENT_AFTER_TIMEOUT"));
    let last = prompts.last().unwrap();
    assert!(last.contains("USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT"));
    assert!(last.contains("do not invent it"));
    assert!(last.contains("WORKER_SUPPLEMENT_AFTER_TIMEOUT"));

    let _ = worker.shutdown();
}

struct TerminalRepairModel {
    calls: Arc<Mutex<u32>>,
}

impl ModelClient for TerminalRepairModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let call = *calls;
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: if call <= agent_core::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1 {
                format!("{{invalid repair response {call}")
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"must not revive"}"#.to_string()
            },
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 1_000,
                completion_tokens: 10,
                total_tokens: 1_010,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn session_worker_emits_lifecycle_runs_turn_and_accepts_mid_turn_supplement() {
    let dir = tmp_dir("supplement");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_test", 1),
        SupplementReplayModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();

    let lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    match lifecycle {
        CoreSessionWorkerEvent::Topics(events) => {
            let lifecycle = events
                .first()
                .and_then(CoreTopicEvent::as_lifecycle)
                .expect("first worker topic should be lifecycle initialized");
            assert_eq!(lifecycle.event, agent_core::CoreLifecycleEvent::Initialized);
            assert_eq!(lifecycle.profile.model, "test-model");
            assert_eq!(
                lifecycle
                    .worker
                    .as_ref()
                    .map(|worker| worker.display_name.as_str()),
                Some("ID1")
            );
            assert_eq!(lifecycle.context.unwrap().visible_delta_count, 0);
        }
        other => panic!("unexpected first worker event: {other:?}"),
    }

    handle
        .run_turn("请等待补充后回答。", None)
        .expect("worker should accept run_turn");
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should emit model request")
        {
            CoreSessionWorkerEvent::ModelRequest {
                round,
                prompt,
                interaction_profile,
                interaction_request,
                api_payload,
                ..
            } => {
                assert_eq!(round, 1);
                let profile = interaction_profile
                    .expect("model request should carry the negotiated interaction profile");
                assert_eq!(profile.model, "test-model");
                assert_eq!(profile.resolved_mode, agent_core::ToolCallMode::Inline);
                let request = interaction_request
                    .expect("model request event should retain the structured API request");
                assert_eq!(request.rendered_prompt, prompt);
                let api_payload =
                    api_payload.expect("model request should carry exact API payload");
                assert_eq!(api_payload["model"], "test-model");
                assert!(
                    api_payload.get("messages").is_some() || api_payload.get("input").is_some()
                );
                handle.add_user_supplement("补充：最终答案必须使用 SUPPLEMENT_WORKER_OK。");
                break;
            }
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before first model request: {other:?}"),
        }
    }

    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("worker should finish supplemented turn")
        {
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected worker event: {other:?}"),
        }
    };
    assert_eq!(outcome.text, "SUPPLEMENT_WORKER_OK");
    assert_eq!(outcome.stats.llm_calls, 2);
    assert_eq!(outcome.stats.prompt_tokens, 2_200);
    assert_eq!(*calls.lock().unwrap(), 2);

    handle.request_shutdown().unwrap();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should stop")
        {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while stopping worker: {other:?}"),
        }
    }
    worker.shutdown().unwrap();
}

/// Captures every rendered prompt and keeps the first call busy long enough
/// for a Host supplement to land inside the same turn.
struct SystemSupplementCaptureModel {
    prompts: Arc<Mutex<Vec<String>>>,
    entered_first_call: Arc<std::sync::atomic::AtomicBool>,
}

impl ModelClient for SystemSupplementCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call_no = {
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(prompt.to_string());
            prompts.len()
        };
        if call_no == 1 {
            self.entered_first_call
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(200) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"SYSTEM_INPUT_OK"}"#.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

/// Closest rendered role heading before `needle`. The prompt itself describes
/// both role words, so only the nearest preceding heading is evidence.
fn rendered_role_before(prompt: &str, needle: &str) -> &'static str {
    let at = prompt.find(needle).expect("needle missing from prompt");
    let prefix = &prompt[..at];
    match (prefix.rfind("## USER"), prefix.rfind("## RUNTIME")) {
        (Some(user), Some(runtime)) if user > runtime => "user",
        (Some(_), Some(_)) => "runtime",
        (Some(_), None) => "user",
        (None, Some(_)) => "runtime",
        (None, None) => "none",
    }
}

#[test]
fn system_turn_input_is_rendered_under_the_runtime_role() {
    let dir = tmp_dir("system_turn_runtime_role");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "system_turn_runtime_role", 1),
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_system_turn_with_command_id("[mailbox] SYSTEM_DELIVERY_SENTINEL", None, None)
        .expect("worker should accept a runtime-triggered turn");

    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("runtime-triggered turn should finish")
        {
            break;
        }
    }

    let prompt = prompts
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("model prompt captured");
    assert_eq!(
        rendered_role_before(&prompt, "SYSTEM_DELIVERY_SENTINEL"),
        "runtime",
        "runtime-triggered input must never render as a user question"
    );
    assert!(!prompt.contains("[User input time"));

    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn system_supplement_is_rendered_under_the_runtime_role() {
    let dir = tmp_dir("system_supplement_runtime_role");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let entered_first_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "system_supplement_runtime_role", 1),
        SystemSupplementCaptureModel {
            prompts: Arc::clone(&prompts),
            entered_first_call: Arc::clone(&entered_first_call),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("USER_TURN_BASE_SENTINEL", None)
        .expect("worker should accept the user turn");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered_first_call.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "first model call never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    let accepted = handle
        .try_add_system_supplement_with_context_and_command_id_after(
            "[mailbox] MAILBOX_SUPPLEMENT_SENTINEL",
            None,
            None,
            || Ok(()),
        )
        .expect("system supplement enqueue should not fail");
    assert!(accepted, "system supplement should be accepted mid-turn");

    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("supplemented turn should finish")
        {
            break;
        }
    }

    let captured = prompts.lock().unwrap();
    assert!(
        captured.len() >= 2,
        "the system supplement must reach a model request"
    );
    assert_eq!(
        rendered_role_before(&captured[1], "MAILBOX_SUPPLEMENT_SENTINEL"),
        "runtime",
        "runtime-triggered supplement must never render as a user question"
    );

    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn external_request_rides_the_supplement_shuttle_and_keeps_its_origin() {
    // Worker-level: an external request accepted while the model is working
    // reaches the next model request as a runtime observation that names its
    // requester, never as a user question.
    let dir = tmp_dir("external_request_shuttle");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let entered_first_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_request_shuttle", 1),
        SystemSupplementCaptureModel {
            prompts: Arc::clone(&prompts),
            entered_first_call: Arc::clone(&entered_first_call),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    handle
        .run_turn("USER_TURN_BASE_SENTINEL", None)
        .expect("worker should accept the user turn");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered_first_call.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "first model call never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    let accepted = handle
        .try_add_external_request_with_command_id_after(
            "req_ext_1",
            "EXTERNAL_SHUTTLE_SENTINEL",
            Some("agent_req_ext_1".to_string()),
            || Ok(()),
        )
        .expect("external request enqueue should not fail");
    assert!(accepted, "an open mailbox accepts an external request");
    // The same command id is deduplicated like any other Host command.
    let duplicate = handle
        .try_add_external_request_with_command_id_after(
            "req_ext_1",
            "EXTERNAL_SHUTTLE_SENTINEL",
            Some("agent_req_ext_1".to_string()),
            || Ok(()),
        )
        .expect("duplicate enqueue should not fail");
    assert!(duplicate, "a duplicate is acknowledged, not queued twice");

    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("supplemented turn should finish")
        {
            break;
        }
    }
    let captured = prompts.lock().unwrap();
    assert!(
        captured.len() >= 2,
        "the request must reach a model request"
    );
    let second = &captured[1];
    assert_eq!(
        rendered_role_before(second, "EXTERNAL_SHUTTLE_SENTINEL"),
        "runtime",
        "an external request must never render as a user question"
    );
    assert!(
        second.contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_ext_1"),
        "the requester's id must be stated as a plain field"
    );
    assert_eq!(
        second.matches("EXTERNAL_SHUTTLE_SENTINEL").count(),
        1,
        "a deduplicated request is rendered once"
    );
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);

    // UI-level: a handoff before consumption keeps the origin, and a closed
    // mailbox refuses a new request instead of dropping it silently.
    let (mut ui, mailbox, _flag) = manual_compact_ui("external_request_handoff");
    mailbox.lock().unwrap().queue.push(QueuedSupplement {
        images: Vec::new(),
        text: "EXTERNAL_SHUTTLE_SENTINEL".to_string(),
        additional_context: None,
        command_id: Some("agent_req_ext_1".to_string()),
        system_input: false,
        external_request_id: Some("req_ext_1".to_string()),
        revoked: None,
        mail_card: None,
        queued_at: Instant::now(),
        manual_context_compress: false,
    });
    // It shares the user-supplement dispatch deadline: an entry older than the
    // threshold forces the next model dispatch.
    // This fixture configures a 120s deadline; the production default is the
    // agent_core constant. Either way the external request rides the same
    // deadline as user supplements.
    mailbox.lock().unwrap().queue[0].queued_at = Instant::now() - Duration::from_secs(121);
    assert!(
        ui.take_user_supplement_model_dispatch_timeout().is_some(),
        "a stale external request must force the next dispatch"
    );
    let unconsumed = ui.close_supplements_for_host_handoff();
    assert_eq!(unconsumed.len(), 1);
    assert_eq!(
        unconsumed[0].external_request_id.as_deref(),
        Some("req_ext_1")
    );
    assert_eq!(unconsumed[0].command_id.as_deref(), Some("agent_req_ext_1"));
    assert!(
        !unconsumed[0].system_input,
        "origin is carried by external_request_id, not by the system flag"
    );
    // After the handoff the shared `accepting` gate is closed; every entry
    // point on the mailbox (including the external one) reports `Ok(false)`
    // through that gate instead of dropping the request silently, so the Host
    // can submit a fresh turn.
    assert!(!mailbox.lock().unwrap().accepting);
    assert!(ui.drain_user_supplements_with_context().is_empty());
}

#[test]
fn scoped_external_request_turn_sees_keys_from_the_first_model_request() {
    // Idle admission: the Host starts a runtime turn whose initial supplements
    // carry the external requests. The first model request already sees the
    // frames, so no second supplement is needed, and the turn's input is a
    // runtime observation rather than a user question.
    let dir = tmp_dir("external_request_scoped_turn");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_request_scoped_turn", 1),
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    handle
        .run_external_request_turn(vec![
            (
                agent_core::UserSupplement::external("req_idle_1", "IDLE_BODY_ONE"),
                Some("agent_req_idle_1".to_string()),
            ),
            (
                agent_core::UserSupplement::external("req_idle_2", "IDLE_BODY_TWO"),
                None,
            ),
        ])
        .expect("scoped external turn should start");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("scoped turn should finish")
        {
            break;
        }
    }
    let captured = prompts.lock().unwrap();
    assert_eq!(
        captured.len(),
        1,
        "a single model request answers the whole turn"
    );
    let prompt = &captured[0];
    assert!(prompt.contains(agent_core::EXTERNAL_REQUEST_TURN_INPUT));
    assert_eq!(
        rendered_role_before(prompt, agent_core::EXTERNAL_REQUEST_TURN_INPUT),
        "runtime",
        "the scoped turn input is a runtime observation, never a user question"
    );
    assert!(prompt.contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_idle_1"));
    assert!(prompt.contains("IDLE_BODY_ONE"));
    assert!(prompt.contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_idle_2"));
    assert!(prompt.contains("IDLE_BODY_TWO"));
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn external_reply_guidance_update_applies_at_the_next_request_boundary() {
    let dir = tmp_dir("external_reply_guidance_boundary");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let entered_first_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_reply_guidance_boundary", 1),
        SystemSupplementCaptureModel {
            prompts: Arc::clone(&prompts),
            entered_first_call: Arc::clone(&entered_first_call),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    // Before any decision the guidance is absent from the first request.
    handle
        .run_turn("USER_TURN_BASE_SENTINEL", None)
        .expect("worker should accept the user turn");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !entered_first_call.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "first model call never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Two coalesced updates: only the last one reaches the next request.
    handle
        .update_external_reply_guidance(agent_core::ExternalReplyGuidance {
            external: false,
            feishu: true,
        })
        .expect("guidance update should not fail");
    handle
        .update_external_reply_guidance(agent_core::ExternalReplyGuidance {
            external: true,
            feishu: true,
        })
        .expect("guidance update should not fail");
    // The update never starts a turn by itself; a user supplement creates the
    // next request boundary where it is applied.
    handle
        .try_add_user_supplement_with_command_id_after("USER_SUPPLEMENT_SENTINEL", None, || Ok(()))
        .expect("supplement enqueue should not fail");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("turn should finish")
        {
            break;
        }
    }
    let captured = prompts.lock().unwrap();
    assert!(
        captured.len() >= 2,
        "the supplement must reach a model request"
    );
    assert!(
        !captured[0].contains(agent_core::EXTERNAL_REPLY_GUIDANCE_HEADING),
        "guidance is absent until the Host decides"
    );
    let second = &captured[1];
    assert_eq!(
        second
            .matches(agent_core::EXTERNAL_REPLY_GUIDANCE_HEADING)
            .count(),
        1
    );
    assert!(second.contains(agent_core::EXTERNAL_REPLY_GUIDANCE));
    assert!(second.contains(agent_core::EXTERNAL_REPLY_FEISHU_GUIDANCE));
    // Runtime-only: nothing about the guidance reaches the public stream.
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

fn external_reply_ui_fixture() -> (
    WorkerTurnUi,
    std::sync::mpsc::Receiver<CoreSessionWorkerEvent>,
    std::sync::mpsc::Sender<TopicReply>,
) {
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    let ui = WorkerTurnUi {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        event_tx,
        session_id: "session_external_reply".to_string(),
        context_id: "context_0".to_string(),
        worker_id: "worker_0".to_string(),
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: true,
            queue: Vec::new(),
        })),
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        manual_compact_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        reply_rx,
        runtime: CoreSessionWorkerRuntime::new(),
        current_turn_active: None,
        phase: Some("turn".to_string()),
        accept_supplements: true,
        user_supplement_model_dispatch_timeout: agent_core::USER_SUPPLEMENT_MODEL_DISPATCH_TIMEOUT,
        supplement_dispatch_timeout: None,
        continue_supplements_after_final_answer: true,

        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        interaction_profile: None,
        pending_debug_reasoning: None,
        pending_prompt_composition: None,
        active_core_turn_id: None,
        starting_command_id: None,
    };
    (ui, event_rx, reply_tx)
}

/// A `WorkerTurnUi` whose only live parts are the wait slot and the cancel
/// flag; `wait_for_wake` reads nothing else.
fn wait_event_ui_fixture() -> (
    WorkerTurnUi,
    Arc<Mutex<WaitEventSlot>>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let (ui, slot, cancel, _events) = wait_event_ui_fixture_with_events();
    (ui, slot, cancel)
}

/// Same fixture, plus the worker event receiver so a test can observe the
/// Host handoff events (`UnconsumedSupplements`, `CommandAccepted`).
fn wait_event_ui_fixture_with_events() -> (
    WorkerTurnUi,
    Arc<Mutex<WaitEventSlot>>,
    Arc<std::sync::atomic::AtomicBool>,
    std::sync::mpsc::Receiver<CoreSessionWorkerEvent>,
) {
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    let (_reply_tx, reply_rx) = std::sync::mpsc::channel();
    let ui = WorkerTurnUi {
        event_tx,
        session_id: "session_wait_event".to_string(),
        context_id: "context_0".to_string(),
        worker_id: "worker_0".to_string(),
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: true,
            queue: Vec::new(),
        })),
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        manual_compact_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        reply_rx,
        runtime: CoreSessionWorkerRuntime::new(),
        current_turn_active: None,
        phase: Some("turn".to_string()),
        accept_supplements: true,
        user_supplement_model_dispatch_timeout: agent_core::USER_SUPPLEMENT_MODEL_DISPATCH_TIMEOUT,
        supplement_dispatch_timeout: None,
        continue_supplements_after_final_answer: true,

        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        interaction_profile: None,
        pending_debug_reasoning: None,
        pending_prompt_composition: None,
        active_core_turn_id: None,
        starting_command_id: None,
    };
    let slot = Arc::clone(&ui.wait_event_slot);
    let cancel = Arc::clone(&ui.cancel_requested);
    (ui, slot, cancel, event_rx)
}

fn wait_request(secs: u64) -> agent_core::WaitEventRequest {
    agent_core::WaitEventRequest {
        timeout: Duration::from_secs(secs),
        expect_event: "Waiting for the test's wake".into(),
    }
}

#[test]
fn wait_admission_and_close_have_one_latched_winner() {
    use agent_core::WaitEventResult as W;
    let (mut ui, slot, _) = wait_event_ui_fixture();
    let producer = Arc::clone(&slot);
    WAIT_AFTER_PROBE_HOOK.with(|hook| {
        hook.replace(Some(Box::new(move || {
            let mut slot = producer.lock().unwrap();
            assert_eq!(slot.deliver(), WakeOutcome::Signaled);
            assert_eq!(slot.deliver(), WakeOutcome::AlreadySignaled);
        })))
    });
    assert_eq!(
        ui.wait_for_wake(wait_request(0), &|| false, &|_| false),
        W::EventReceived
    );
    assert_eq!(slot.lock().unwrap().deliver(), WakeOutcome::NotWaiting);
    assert_eq!(
        ui.wait_for_wake(wait_request(0), &|| false, &|_| false),
        W::Timeout
    );
}

#[test]
fn wait_cancel_before_registration_and_after_full_latch() {
    use agent_core::WaitEventResult as W;
    for cancel_first in [true, false] {
        let (mut ui, slot, _) = wait_event_ui_fixture();
        let (h, _) = handle_sharing_ui(&mut ui);
        if cancel_first {
            h.cancel_current_turn();
        } else {
            let slot = Arc::clone(&slot);
            WAIT_AFTER_PROBE_HOOK.with(|hook| {
                hook.replace(Some(Box::new(move || {
                    assert_eq!(slot.lock().unwrap().deliver(), WakeOutcome::Signaled);
                    h.cancel_current_turn();
                })))
            });
        }
        assert_eq!(
            ui.wait_for_wake(wait_request(10), &|| false, &|_| false),
            W::Cancelled
        );
        assert!(slot.lock().unwrap().active.is_none());
    }
}

#[test]
fn shutdown_notifies_registered_wait_and_keeps_terminal_outcome() {
    let dir = tmp_dir("wait_shutdown");
    let (worker, handle) = spawn_context_worker(
        &dir,
        "wait_shutdown",
        60,
        &Arc::new(Mutex::new(String::new())),
    );
    handle.run_turn("wait for shutdown", None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !handle.wait_event_active() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    handle.request_shutdown().unwrap();
    assert_eq!(
        wait_turn_finished(&worker).stop_reason,
        Some(agent_core::TurnStopReason::CancelledByUser)
    );
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// The text the Host feeds a mail through its normal system-supplement
/// path when no wait can take it: the same typed JSON a wait report would
/// carry (one rendering of the wake), stamped as a runtime input.
fn host_mail_input(mail_id: &str, body: &str) -> String {
    serde_json::json!({
        "kind": "mail",
        "mail_id": mail_id,
        "from": "id_sender",
        "also_sent_to": [],
        "body": body,
        "truncated": false,
    })
    .to_string()
}

/// A `CoreSessionWorkerHandle` sharing this UI's state (mailbox, slot,
/// command ids, cancel flag, pending updates), so a test can drive the real
/// public entry points against a `wait_for_wake` running on the fixture UI.
fn handle_sharing_ui(
    ui: &mut WorkerTurnUi,
) -> (
    CoreSessionWorkerHandle,
    std::sync::mpsc::Receiver<CoreSessionWorkerEvent>,
) {
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    ui.event_tx = event_tx.clone();
    let handle = CoreSessionWorkerHandle {
        command_tx: std::sync::mpsc::channel().0,
        event_tx,
        reply_tx: std::sync::mpsc::channel().0,
        supplement_mailbox: Arc::clone(&ui.supplement_mailbox),
        wait_event_slot: Arc::clone(&ui.wait_event_slot),
        model_route_slot: Arc::clone(&ui.model_route_slot),
        command_ids: Arc::clone(&ui.command_ids),
        cancel_requested: Arc::clone(&ui.cancel_requested),
        manual_compact_requested: Arc::clone(&ui.manual_compact_requested),
        cancel_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        shutdown_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        pending_runtime_updates: Arc::clone(&ui.pending_runtime_updates),
        background_cancel: Arc::new(|| {}),
    };
    (handle, event_rx)
}

/// I6 (user ruling 2026-12-29 02:08): a mail that reaches the worker at
/// ANY moment is serialized to exactly one authoritative position and
/// delivered exactly once in some later Turn; cancelling a Turn does not
/// change that. The forbidden case is "wait → stop → mail, and the mail is
/// then nobody's". Real worker: the Turn blocks in `wait_event`, the public
/// `cancel_current_turn()` stops it (Core hands nothing back — a stopped
/// Turn is over), THEN a mail arrives: the slot is closed so
/// no wait owns the input, and the Host's normal path
/// carries it — the supplement route answers `Ok(false)` for the closed
/// mailbox without running the persistence callback (v7), the id is rolled
/// back, and the Host opens the next Turn under the same id — and the next
/// Turn's first model request shows the body exactly once, with no handback
/// event on the way.
#[test]
fn a_mail_delivered_after_stop_reaches_the_next_turn_exactly_once() {
    let dir = tmp_dir("wait_event_i6_mail_after_stop");
    let capture = Arc::new(Mutex::new(String::new()));
    let (worker, h) = spawn_context_worker(&dir, "wait_event_i6_mail_after_stop", 10, &capture);
    h.run_turn("wait for authoritative input", None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !h.wait_event_active() {
        assert!(Instant::now() < deadline, "never reached the blocking wait");
        thread::yield_now();
    }
    // Public Stop retains the authoritative flag and closes the mailbox.
    h.cancel_current_turn();
    assert!(!h.is_accepting_user_supplements());
    let mut handbacks = 0;
    let mut accepted = 0;
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("cancelled turn")
        {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                handbacks += supplements.len()
            }
            CoreSessionWorkerEvent::CommandAccepted { .. } => accepted += 1,
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            _ => {}
        }
    };
    assert_eq!(
        outcome.stop_reason,
        Some(agent_core::TurnStopReason::CancelledByUser)
    );
    assert_eq!(handbacks, 0, "a stopped turn hands nothing back");
    assert_eq!(accepted, 0, "no handback command id is announced");
    // The mail arrives AFTER the stop. The slot is closed, and
    // the Host keeps its normal path.
    assert!(!h.wait_event_active());
    // Host normal path step 1: the supplement route. The cancelled Turn's
    // mailbox is closed, so the route answers `Ok(false)` BEFORE running
    // the persistence callback (lead, v7: a stopped Turn persists nothing
    // it cannot queue) — nothing is persisted for the dead Turn; the Host
    // carries the input as the next Turn and persists it there.
    let durable = Arc::new(Mutex::new(false));
    let durable_flag = Arc::clone(&durable);
    let queued = h
        .try_add_system_supplement_with_context_and_command_id_after(
            host_mail_input("i6-after-stop", "I6_MAIL_AFTER_STOP_BODY"),
            None,
            Some("i6-mail-after-stop".to_string()),
            move || {
                *durable_flag.lock().unwrap() = true;
                Ok(())
            },
        )
        .expect("the supplement route answers");
    assert!(
        !*durable.lock().unwrap(),
        "a closed mailbox is answered before the persistence callback runs"
    );
    assert!(
        !queued,
        "the cancelled turn's mailbox refuses: carry it as the next turn"
    );
    // Host normal path step 2: the next Turn.
    h.run_system_turn_with_command_id_and_host_turn_id(
        host_mail_input("i6-after-stop", "I6_MAIL_AFTER_STOP_BODY"),
        None,
        Some("i6-mail-after-stop".to_string()),
        Some("i6-next-turn".to_string()),
    )
    .unwrap();
    let mut requests = Vec::new();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("next turn")
        {
            CoreSessionWorkerEvent::ModelRequest { prompt, .. } => requests.push(prompt),
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                assert!(
                    supplements.is_empty(),
                    "nothing is handed back on a normal turn"
                )
            }
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            _ => {}
        }
    }
    let prompt = &requests[0];
    let body_count = prompt.matches("I6_MAIL_AFTER_STOP_BODY").count();
    println!(
        "next_turn_requests={} body_count={body_count} handbacks={handbacks} accepted={accepted}",
        requests.len()
    );
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        body_count, 1,
        "the mail is delivered exactly once in the next Turn"
    );
}

/// I7 (user ruling 2026-12-29 02:10): when an Agent stops, its LAST event
/// is the terminal one (`stop`, `task_finished`, or `interrupted` for the
/// wait's own report) and nothing that belongs to THAT Turn follows it. A
/// mail that arrives after the stop belongs to the next Turn (I6): the
/// slot answers `NotWaiting` and no event of the stopped Turn carries it.
/// Real worker: the Turn blocks in `wait_event`, the public stop lands,
/// the Turn finishes `CancelledByUser`; a mail delivered afterwards
/// produces no further event on this Turn's stream.
#[test]
fn an_interrupted_wait_is_the_turn_s_last_event() {
    let dir = tmp_dir("wait_event_i7_interrupted_last");
    let capture = Arc::new(Mutex::new(String::new()));
    let (worker, h) = spawn_context_worker(&dir, "wait_event_i7_interrupted_last", 10, &capture);
    h.run_turn("wait for authoritative input", None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !h.wait_event_active() {
        assert!(Instant::now() < deadline, "never reached the blocking wait");
        thread::yield_now();
    }
    h.cancel_current_turn();
    let mut turn_events = Vec::new();
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("cancelled turn")
        {
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => {
                turn_events.push("TurnFinished");
                break outcome;
            }
            CoreSessionWorkerEvent::TurnStarted { .. } => turn_events.push("TurnStarted"),
            CoreSessionWorkerEvent::ModelRequest { .. } => turn_events.push("ModelRequest"),
            CoreSessionWorkerEvent::UnconsumedSupplements { .. } => {
                turn_events.push("UnconsumedSupplements")
            }
            CoreSessionWorkerEvent::CommandAccepted { .. } => turn_events.push("CommandAccepted"),
            other => {
                if format!("{other:?}").contains("I7_MAIL_AFTER_STOP") {
                    turn_events.push("MAIL_LEAKED_BEFORE_FINISH");
                }
            }
        }
    };
    assert_eq!(
        outcome.stop_reason,
        Some(agent_core::TurnStopReason::CancelledByUser)
    );
    assert_eq!(turn_events.last().copied(), Some("TurnFinished"));
    assert!(!turn_events.contains(&"UnconsumedSupplements"));
    // The mail arrives after the Turn finished, and the
    // stopped Turn's stream stays closed — nothing follows its terminal
    // event.
    assert!(!h.wait_event_active());
    std::thread::sleep(Duration::from_millis(150));
    let mut after = Vec::new();
    while let Ok(ev) = worker.events().try_recv() {
        after.push(format!("{ev:?}").chars().take(60).collect::<String>());
    }
    println!("turn_events={turn_events:?} events_after_terminal={after:?}");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(
        after.is_empty(),
        "nothing that belongs to the stopped Turn follows its terminal event: {after:?}"
    );
}

/// Two independent normal inputs after the wait registers; no fixture replay.
#[test]
fn live_wait_reason_does_not_replace_normal_input_and_prompt_context() {
    let (admitted, prompt) = admit_supplement_during_wait("wait_live_two_sources", &|h| {
        h.update_team_system_prompt("LIVE_TEAM_CONTEXT".into())?;
        h.try_add_user_supplement_with_context_images_and_command_id_after(
            "LIVE_SUPPLEMENT_TEXT",
            Some("LIVE_SUPPLEMENT_CONTEXT".into()),
            vec![],
            Some("live-supplement".into()),
            || Ok(()),
        )
    });
    assert_eq!(admitted, Ok(true));
    assert_eq!(wait_event_receipt(&prompt), "event received");
    for marker in [
        "LIVE_TEAM_CONTEXT",
        "LIVE_SUPPLEMENT_TEXT",
        "LIVE_SUPPLEMENT_CONTEXT",
    ] {
        assert_eq!(prompt.matches(marker).count(), 1, "{marker}");
    }
}

#[test]
fn pending_context_during_block_does_not_replace_timeout() {
    let start = Instant::now();
    let (admitted, prompt) = admit_supplement_during_wait("wait_timeout_context", &|h| {
        h.update_user_system_prompt("PENDING_THROUGH_TIMEOUT".into())?;
        Ok(true)
    });
    assert_eq!(admitted, Ok(true));
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert_eq!(wait_event_receipt(&prompt), "timeout");
    assert_eq!(prompt.matches("PENDING_THROUGH_TIMEOUT").count(), 1);
}

/// C1 (lead: "test-owned armed slot with exactly one receiver; the exact
/// premature send must land on the completed side of the pre-push
/// barrier"). The slot is armed by the TEST with its own receiver — no
/// waiter thread, no `finish_wait`, no drain can mask the observation. The
/// producer runs the real route; it parks at the test-only pre-push hook
/// (inside the mailbox section, after the Host callback returned). While
/// parked the receiver must be EMPTY; after release it holds exactly one
/// body-free signal and the record is on the queue.
#[test]
fn c1_no_signal_between_callback_and_push() {
    let (ui, slot, _cancel) = wait_event_ui_fixture();
    let mailbox_arc = Arc::clone(&ui.supplement_mailbox);
    let (h, _events) = handle_sharing_ui(&mut { ui });
    let producer_handle = h.clone();
    // Arm the slot with a test-owned receiver.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    slot.lock().unwrap().active = Some(ActiveWait {
        tx,
        signaled: false,
    });
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let producer = thread::spawn(move || {
        crate::SUPPLEMENT_PRE_PUSH_HOOK.with(|hook| {
            hook.replace(Some(Box::new(move || {
                entered_tx.send(()).unwrap();
                release_rx.recv().expect("release");
            })))
        });
        producer_handle
            .try_add_user_supplement_with_context_images_and_command_id_after(
                "C1_TEXT".to_string(),
                None,
                Vec::new(),
                None,
                || Ok(()),
            )
            .expect("admission answers")
    });
    // Completed side of the barrier: callback done, push not yet.
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("producer reached the pre-push park");
    assert!(
        matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)),
        "premature signal: the slot received a wake before the push"
    );
    assert!(h.wait_event_active(), "the test-owned slot is still armed");
    release_tx.send(()).unwrap();
    assert!(producer.join().unwrap(), "queued");
    rx.recv_timeout(Duration::from_secs(2))
        .expect("exactly one wake after the push");
    assert!(matches!(
        rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    let texts: Vec<String> = mailbox_arc
        .lock()
        .unwrap()
        .queue
        .iter()
        .map(|q| q.text.clone())
        .collect();
    assert_eq!(texts, vec!["C1_TEXT"]);
}

/// C2 (user 03:38 UTC: either serialization is valid; effects must agree
/// with the order actually established at the mailbox boundary). Both
/// orders are forced deterministically by parking the callback on a barrier.
///
/// admit → close: the callback ran, the record is queued; the EXISTING
/// handoff (`signal_turn_cancel` → `close_supplements_for_host_handoff_into`)
/// owns what is still pending at closure → `UnconsumedSupplements` carries it.
#[test]
fn c2_admit_then_close_hands_the_pending_record_back() {
    let (mut ui, _slot, _cancel) = wait_event_ui_fixture();
    let (h, events) = handle_sharing_ui(&mut ui);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let durable = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let durable_flag = Arc::clone(&durable);
    let cancel_handle = h.clone();
    let producer = thread::spawn(move || {
        h.try_add_user_supplement_with_context_images_and_command_id_after(
            "C2_ADMIT_FIRST".to_string(),
            None,
            Vec::new(),
            Some("c2-admit-first".to_string()),
            move || {
                durable_flag.store(true, Ordering::SeqCst);
                entered_tx.send(()).unwrap();
                release_rx.recv().expect("release");
                Ok(())
            },
        )
        .expect("admission answers")
    });
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("callback entered");
    assert!(
        matches!(
            ui.supplement_mailbox.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ),
        "the callback holds the admission boundary"
    );
    let closer = thread::spawn(move || cancel_handle.signal_turn_cancel());
    release_tx.send(()).unwrap();
    assert!(producer.join().unwrap(), "queued: admission won");
    closer.join().unwrap();
    assert!(durable.load(Ordering::SeqCst), "the callback ran");
    let handed: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => Some(supplements),
            _ => None,
        })
        .flatten()
        .collect();
    let texts: Vec<String> = handed.iter().map(|u| u.text.clone()).collect();
    assert_eq!(
        texts,
        vec!["C2_ADMIT_FIRST"],
        "the existing handoff owns the pending record"
    );
}

/// A mail that joined a busy Turn is handed back at closure with its typed
/// card intact, so the Host replays it as its own Turn with the same route
/// (sender and recipients) as the original delivery instead of a card-less
/// entry the Web renders as `来自：<raw id>` / `接收：未知`.
#[test]
fn a_mail_supplement_keeps_its_typed_card_across_the_turn_boundary_handoff() {
    let (mut ui, _slot, _cancel) = wait_event_ui_fixture();
    let (h, events) = handle_sharing_ui(&mut ui);
    let card = agent_core::session_store::StoredMailCard {
        version: 1,
        direction: agent_core::session_store::StoredMailDirection::In,
        mail_id: "mail-card-handoff".to_string(),
        sender: agent_core::session_store::StoredMailParty {
            id: "id_sender".to_string(),
            name: None,
            status: agent_core::session_store::StoredMailStatus::Accepted,
        },
        recipients: vec![agent_core::session_store::StoredMailParty {
            id: "id_reader".to_string(),
            name: Some("ROLE_BUSY".to_string()),
            status: agent_core::session_store::StoredMailStatus::Accepted,
        }],
        opened_turn: false,
    };
    let expected = card.clone();
    assert!(
        h.try_add_mailbox_supplement_after(
            "[mailbox] card-carrying mail".to_string(),
            None,
            card,
            || Ok(()),
        )
        .expect("mail admission answers"),
        "queued: the busy Turn is still accepting"
    );
    h.signal_turn_cancel();
    let mut handed = events
        .try_iter()
        .filter_map(|event| match event {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => Some(supplements),
            _ => None,
        })
        .flatten();
    let supplement = handed.next().expect("one handed-back mail supplement");
    assert_eq!(
        supplement.text, "[mailbox] card-carrying mail",
        "the text rides the shuttle unchanged"
    );
    assert!(
        supplement.system_input,
        "a mail is a runtime-triggered supplement, never user text"
    );
    assert_eq!(
        supplement.mail_card.as_ref(),
        Some(&expected),
        "the typed card survives the handoff untouched"
    );
    assert!(handed.next().is_none(), "exactly one item handed back");
    // Cancel is a one-way closure for this Turn: without a fresh Turn the
    // mailbox stays closed, so a second mail cannot re-enter here (F48). The
    // card-less shape of every non-mail item is pinned by the `mail_card: None`
    // literals the other admission tests in this file already carry.
}

/// close → admit: no old-Turn callback runs; the id is rolled back and the
/// caller takes its normal path (`Ok(false)`).
#[test]
fn c2_close_then_admit_runs_no_callback() {
    let (ui, _slot, _cancel) = wait_event_ui_fixture();
    let mailbox_arc = Arc::clone(&ui.supplement_mailbox);
    let (h, _events) = handle_sharing_ui(&mut { ui });
    h.signal_turn_cancel();
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ran_flag = Arc::clone(&ran);
    let accepted = h
        .try_add_user_supplement_with_context_images_and_command_id_after(
            "C2_CLOSE_FIRST".to_string(),
            None,
            Vec::new(),
            Some("c2-close-first".to_string()),
            move || {
                ran_flag.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .expect("admission answers");
    assert!(!accepted, "Ok(false): the normal path");
    assert!(!ran.load(Ordering::SeqCst), "no old-Turn callback");
    let mailbox = mailbox_arc.lock().unwrap();
    assert!(mailbox.queue.is_empty(), "nothing queued");
}

/// Scripted model for the context end-to-end: call 1 waits (`wait_event`),
/// call 2 captures the prompt the model sees after the wait and finishes.
struct ContextWaitCaptureModel {
    calls: u32,
    prompt: Arc<Mutex<String>>,
    wait_secs: u64,
}

impl ModelClient for ContextWaitCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let content = match self.calls {
            1 => serde_json::json!({
                "status": "working",
                "working_still_action": [{"wait_event": {"timeout_secs": self.wait_secs, "expect_event": "Waiting for the test's wake"}}]
            })
            .to_string(),
            _ => {
                *self.prompt.lock().unwrap() = prompt.to_string();
                r#"{"status":"ALL_FINISHED","final_answer":"CONTEXT_APPLIED"}"#.to_string()
            }
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

fn spawn_context_worker(
    dir: &std::path::Path,
    name: &str,
    wait_secs: u64,
    prompt: &Arc<Mutex<String>>,
) -> (CoreSessionWorker, CoreSessionWorkerHandle) {
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(dir, name, 1),
        ContextWaitCaptureModel {
            calls: 0,
            prompt: Arc::clone(prompt),
            wait_secs,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    (worker, handle)
}

fn wait_turn_finished(worker: &CoreSessionWorker) -> TurnOutcome {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match worker.events().recv_timeout(Duration::from_millis(50)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => return outcome,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "turn did not finish");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("worker exited"),
        }
    }
}

#[test]
fn external_reply_topic_reaches_the_host_scoped_and_the_matching_receipt_returns() {
    let (mut ui, event_rx, reply_tx) = external_reply_ui_fixture();
    let waiter_event = agent_core::external_reply_topic_event(
        "session_external_reply",
        "req_ext_9",
        "the answer",
        true,
    );
    let waiter = std::thread::spawn(move || {
        use agent_core::TurnUi as _;
        ui.request_external_reply(&waiter_event)
    });
    let CoreSessionWorkerEvent::Topics(events) = event_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("external reply topic")
    else {
        panic!("expected topic event");
    };
    let event = events.into_iter().next().unwrap();
    assert_eq!(event.topic.name, agent_core::CORE_TOPIC_EXTERNAL_REPLY);
    assert_eq!(event.session_id, "session_external_reply");
    assert_eq!(event.context_id.as_deref(), Some("context_0"));
    assert_eq!(event.worker_id.as_deref(), Some("worker_0"));
    assert_eq!(event.payload["request_id"], "req_ext_9");
    assert_eq!(event.payload["reply"], "the answer");
    assert_eq!(event.payload["final"], true);
    // A reply for another request is ignored; only the matching key resolves.
    reply_tx
        .send(TopicReply::new(
            "session_external_reply",
            agent_core::CORE_TOPIC_EXTERNAL_REPLY,
            HostDecision::Decline,
            serde_json::json!({ "request_id": "req_other", "accepted": true, "status": "recorded" }),
        ))
        .unwrap();
    reply_tx
        .send(TopicReply::new(
            "session_external_reply",
            agent_core::CORE_TOPIC_EXTERNAL_REPLY,
            HostDecision::Decline,
            serde_json::json!({ "request_id": "req_ext_9", "accepted": true, "status": "recorded" }),
        ))
        .unwrap();
    let receipt = waiter.join().unwrap().expect("receipt");
    // The decision is not read: binding is expressed only by the payload.
    assert!(receipt.accepted);
    assert!(!receipt.closed, "closed is the Host's explicit word");
    assert_eq!(receipt.status, "recorded");
}

#[test]
fn choice_topic_reaches_the_host_scoped_without_waiting_for_a_pick() {
    let (mut ui, event_rx, _reply_tx) = external_reply_ui_fixture();
    let event = agent_core::choice_topic_event(
        "unscoped",
        "request_choice_7",
        "Which database?",
        &["PostgreSQL".to_string(), "SQLite".to_string()],
        120,
    );
    // Non-blocking: the call returns as soon as the topic is queued, with no
    // Host reply involved.
    assert!(ui.post_choice(&event));
    let CoreSessionWorkerEvent::Topics(events) = event_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("choice topic")
    else {
        panic!("expected topic event");
    };
    let event = events.into_iter().next().unwrap();
    assert_eq!(event.topic.name, agent_core::CORE_TOPIC_CHOICE);
    assert_eq!(event.session_id, "session_external_reply");
    assert_eq!(event.context_id.as_deref(), Some("context_0"));
    assert_eq!(event.worker_id.as_deref(), Some("worker_0"));
    assert_eq!(event.payload["runtime_phase"], "turn");
    assert_eq!(event.payload["choice_id"], "request_choice_7");
    assert_eq!(event.payload["question"], "Which database?");
    assert_eq!(
        event.payload["options"],
        serde_json::json!(["PostgreSQL", "SQLite"])
    );
    assert_eq!(event.payload["timeout_secs"], 120);
    // The topic carries no placement: the Interface routes the card by turn state.
    assert!(event.payload.get("placement").is_none(), "{event:?}");
    assert!(!event.expects_reply(), "the pick never answers this topic");
}

#[test]
fn choice_post_reports_no_host_once_the_worker_channel_is_closed() {
    let (mut ui, event_rx, _reply_tx) = external_reply_ui_fixture();
    drop(event_rx);
    let event =
        agent_core::choice_topic_event("s", "c", "Q?", &["a".to_string(), "b".to_string()], -1);
    assert!(
        !ui.post_choice(&event),
        "a closed channel is not a posted question"
    );
}

#[test]
fn mailbox_address_is_restated_once_after_context_clear() {
    let dir = tmp_dir("mailbox_address_reminder_clear");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "mailbox_address_reminder_clear", 1),
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .update_mailbox_name(Some("mb-test123".to_string()))
        .expect("worker should accept the mailbox address");
    handle
        .clear_dynamic_context()
        .expect("worker should clear the dynamic context");
    handle
        .run_turn("after clear", None)
        .expect("worker should accept the first turn after clear");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("first turn after clear should finish")
        {
            break;
        }
    }
    handle
        .run_turn("next turn", None)
        .expect("worker should accept the following turn");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("following turn should finish")
        {
            break;
        }
    }

    let captured = prompts.lock().unwrap();
    assert!(captured.len() >= 2, "both turns must reach the model");
    let reminder = "Current session's mailbox is: mb-test123";
    assert_eq!(
        captured[0].matches(reminder).count(),
        1,
        "the first turn after a clear restates the address once"
    );
    assert_eq!(
        rendered_role_before(&captured[0], reminder),
        "runtime",
        "the mailbox reminder belongs to the runtime role"
    );
    assert_eq!(
        captured[1].matches(reminder).count(),
        1,
        "the reminder must not be repeated on later turns"
    );

    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

struct PromptCutStressModel {
    call_tx: std::sync::mpsc::Sender<(usize, String)>,
    release_rx: std::sync::mpsc::Receiver<()>,
    seed: u64,
    calls: usize,
}

fn prompt_cut_stress_jitter_ms(seed: u64, iteration: usize) -> u64 {
    let mut value = seed ^ (iteration as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    if iteration % 50 == 49 {
        50 + value % 51
    } else {
        2 + value % 19
    }
}

impl ModelClient for PromptCutStressModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let iteration = self.calls;
        self.calls += 1;
        self.call_tx
            .send((iteration, prompt.to_string()))
            .map_err(|_| format!("prompt_cut_stress_observer_closed iteration={iteration}"))?;
        self.release_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| {
                format!(
                    "prompt_cut_stress_release_timeout seed={} iteration={} stage=model_waiting_release error={error}",
                    self.seed, iteration
                )
            })?;
        std::thread::sleep(Duration::from_millis(prompt_cut_stress_jitter_ms(
            self.seed, iteration,
        )));
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: format!(r#"{{"status":"ALL_FINISHED","final_answer":"FINAL_{iteration}"}}"#),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 1_000 + iteration as u32,
                completion_tokens: 10,
                total_tokens: 1_010 + iteration as u32,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
#[ignore = "run through scripts/turn_concurrency_stress.sh"]
fn prompt_cut_terminal_ownership_stress_is_seeded_and_bounded() {
    let iterations = std::env::var("TIMEM_TURN_STRESS_ITERATIONS")
        .ok()
        .map(|value| {
            value
                .parse::<usize>()
                .expect("TIMEM_TURN_STRESS_ITERATIONS must be an integer")
        })
        .unwrap_or(300);
    assert!(iterations >= 1, "TIMEM_TURN_STRESS_ITERATIONS must be >= 1");
    let seed = std::env::var("TIMEM_TURN_STRESS_SEED")
        .ok()
        .map(|value| {
            value
                .parse::<u64>()
                .expect("TIMEM_TURN_STRESS_SEED must be an integer")
        })
        .unwrap_or(0x5EED_C0DE_D15C_A11E);
    let started = Instant::now();
    let dir = tmp_dir("prompt_cut_terminal_ownership_stress");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let (call_tx, call_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "prompt_cut_terminal_ownership_stress", 1)
            .with_separate_turn_for_supplements_after_final_answer(),
        PromptCutStressModel {
            call_tx,
            release_rx,
            seed,
            calls: 0,
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("stress worker lifecycle");
    let mut turn_ids = std::collections::HashSet::new();
    let mut epochs = std::collections::HashSet::new();

    for iteration in 0..iterations {
        let task_id = format!("stress-{seed}-{iteration}-task");
        let early_id = format!("stress-{seed}-{iteration}-early");
        let in_flight_id = format!("stress-{seed}-{iteration}-in-flight");
        let parsed_id = format!("stress-{seed}-{iteration}-parsed");
        let early = format!("EARLY_{seed}_{iteration}");
        let in_flight = format!("IN_FLIGHT_{seed}_{iteration}");
        let parsed = format!("PARSED_{seed}_{iteration}");
        handle
            .run_turn_batch_with_command_ids(
                format!("TASK_{seed}_{iteration}"),
                None,
                Some(task_id.clone()),
                vec![(early.clone(), Some(early_id.clone()))],
            )
            .unwrap_or_else(|error| {
                panic!("seed={seed} iteration={iteration} stage=submit error={error}")
            });

        let mut accepted = std::collections::BTreeSet::new();
        let mut active_token = None;
        loop {
            let event = worker
                .events()
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|error| {
                    panic!("seed={seed} iteration={iteration} stage=await_prompt_cut error={error}")
                });
            match event {
                CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                    accepted.insert(command_id);
                }
                CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Active(
                    active,
                )) => {
                    active_token.get_or_insert(active.token);
                }
                CoreSessionWorkerEvent::ModelRequest { round, .. } => {
                    assert_eq!(
                        round, 1,
                        "seed={seed} iteration={iteration} stage=prompt_cut"
                    );
                    break;
                }
                CoreSessionWorkerEvent::TurnStarted { .. }
                | CoreSessionWorkerEvent::Topics(_)
                | CoreSessionWorkerEvent::ModelRequestCompleted { .. } => {}
                other => panic!(
                    "seed={seed} iteration={iteration} stage=await_prompt_cut unexpected={other:?}"
                ),
            }
        }
        let (model_iteration, prompt) = call_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|error| {
                panic!("seed={seed} iteration={iteration} stage=model_entered error={error}")
            });
        assert_eq!(
            model_iteration, iteration,
            "seed={seed} iteration={iteration}"
        );
        assert!(
            prompt.contains(&early),
            "seed={seed} iteration={iteration} stage=prompt_cut early input missing"
        );
        assert!(!prompt.contains(&in_flight), "seed={seed} iteration={iteration} stage=prompt_cut in-flight input leaked into sealed request");
        assert!(!prompt.contains(&parsed), "seed={seed} iteration={iteration} stage=prompt_cut parsed input leaked into sealed request");

        let producer_handle = handle.clone();
        let (boundary_tx, boundary_rx) = std::sync::mpsc::channel();
        let (parsed_tx, parsed_rx) = std::sync::mpsc::channel();
        let producer_in_flight = in_flight.clone();
        let producer_parsed = parsed.clone();
        let producer_in_flight_id = in_flight_id.clone();
        let producer_parsed_id = parsed_id.clone();
        let producer = std::thread::Builder::new()
            .name(format!("prompt-cut-producer-{iteration}"))
            .spawn(move || {
                let in_flight_accepted = producer_handle
                    .try_add_user_supplement_with_command_id_after(
                        producer_in_flight,
                        Some(producer_in_flight_id),
                        || Ok(()),
                    )?;
                let parsed_accepted = producer_handle
                    .try_add_user_supplement_with_command_id_after(
                        producer_parsed,
                        Some(producer_parsed_id),
                        || {
                            boundary_tx
                                .send(())
                                .map_err(|_| "boundary_observer_closed".to_string())?;
                            parsed_rx
                                .recv_timeout(Duration::from_secs(5))
                                .map_err(|error| format!("parsed_release_timeout:{error}"))?;
                            Ok(())
                        },
                    )?;
                Ok::<_, String>((in_flight_accepted, parsed_accepted))
            })
            .expect("spawn prompt-cut producer");
        boundary_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|error| {
                panic!("seed={seed} iteration={iteration} stage=mailbox_locked error={error}")
            });
        release_tx.send(()).unwrap_or_else(|error| {
            panic!("seed={seed} iteration={iteration} stage=release_model error={error}")
        });

        loop {
            let event = worker
                .events()
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|error| {
                    panic!("seed={seed} iteration={iteration} stage=await_terminal_parsed error={error}")
                });
            match event {
                CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                    accepted.insert(command_id);
                }
                CoreSessionWorkerEvent::ModelResponseParsed { .. } => break,
                CoreSessionWorkerEvent::TurnProjection(_)
                | CoreSessionWorkerEvent::Topics(_)
                | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
                | CoreSessionWorkerEvent::ModelResponse { .. } => {}
                other => panic!(
                    "seed={seed} iteration={iteration} stage=await_terminal_parsed unexpected={other:?}"
                ),
            }
        }
        parsed_tx.send(()).unwrap_or_else(|error| {
            panic!("seed={seed} iteration={iteration} stage=release_mailbox error={error}")
        });
        let producer_result = producer
            .join()
            .unwrap_or_else(|_| {
                panic!("seed={seed} iteration={iteration} stage=producer_join panic")
            })
            .unwrap_or_else(|error| {
                panic!("seed={seed} iteration={iteration} stage=producer error={error}")
            });
        assert_eq!(
            producer_result,
            (true, true),
            "seed={seed} iteration={iteration} stage=producer_acceptance"
        );

        let mut returned = Vec::new();
        let mut finished_token = None;
        let outcome = loop {
            let event = worker
                .events()
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|error| {
                    panic!("seed={seed} iteration={iteration} stage=await_terminal_commit error={error}")
                });
            match event {
                CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                    accepted.insert(command_id);
                }
                CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                    returned.extend(supplements);
                }
                CoreSessionWorkerEvent::TurnProjection(agent_core::TurnProjection::Finished(finished)) => {
                    finished_token = Some(finished.token);
                }
                CoreSessionWorkerEvent::TurnProjection(_)
                | CoreSessionWorkerEvent::Topics(_) => {}
                CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
                other => panic!(
                    "seed={seed} iteration={iteration} stage=await_terminal_commit unexpected={other:?}"
                ),
            }
        };
        let active_token = active_token.unwrap_or_else(|| {
            panic!("seed={seed} iteration={iteration} stage=active_token missing")
        });
        let finished_token = finished_token.unwrap_or_else(|| {
            panic!("seed={seed} iteration={iteration} stage=finished_token missing")
        });
        assert_eq!(
            active_token, finished_token,
            "seed={seed} iteration={iteration} stage=token_handoff"
        );
        assert!(
            turn_ids.insert(active_token.turn_id.clone()),
            "seed={seed} iteration={iteration} duplicate_turn_id={}",
            active_token.turn_id
        );
        assert!(
            epochs.insert(active_token.epoch),
            "seed={seed} iteration={iteration} duplicate_epoch={}",
            active_token.epoch
        );
        assert_eq!(
            outcome.text,
            format!("FINAL_{iteration}"),
            "seed={seed} iteration={iteration} stage=final_answer"
        );
        assert_eq!(
            outcome.stats.llm_calls, 1,
            "seed={seed} iteration={iteration} stage=stats"
        );
        assert_eq!(
            returned
                .iter()
                .map(|supplement| supplement.text.as_str())
                .collect::<Vec<_>>(),
            vec![in_flight.as_str(), parsed.as_str()],
            "seed={seed} iteration={iteration} stage=unconsumed_ownership"
        );
        assert_eq!(
            returned
                .iter()
                .filter_map(|supplement| supplement.command_id.as_deref())
                .collect::<Vec<_>>(),
            vec![in_flight_id.as_str(), parsed_id.as_str()],
            "seed={seed} iteration={iteration} stage=unconsumed_command_ownership"
        );
        let expected = [task_id, early_id, in_flight_id, parsed_id]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            accepted, expected,
            "seed={seed} iteration={iteration} stage=command_ownership"
        );
        assert!(
            !handle.try_add_user_supplement(format!("AFTER_COMMIT_{iteration}")),
            "seed={seed} iteration={iteration} stage=after_commit current turn accepted late input"
        );
    }

    let command_ids = handle.command_ids.lock().unwrap();
    assert!(
        command_ids.pending.is_empty(),
        "seed={seed} stage=resource_baseline pending command ids were not reclaimed"
    );
    assert!(
        command_ids.recent_accepted.len() <= CORE_COMMAND_ID_CAPACITY,
        "seed={seed} stage=resource_baseline recent command ids exceeded capacity"
    );
    drop(command_ids);
    handle.request_shutdown().unwrap();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("stress worker should stop")
        {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            other => panic!("seed={seed} stage=shutdown unexpected={other:?}"),
        }
    }
    worker.shutdown().unwrap();
    let elapsed = started.elapsed();
    println!(
        "turn_concurrency_stress scenario=prompt_cut_terminal_ownership seed={seed} iterations={iterations} elapsed_ms={}",
        elapsed.as_millis()
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn worker_option_returns_late_supplement_after_preserving_the_first_final_answer() {
    let dir = tmp_dir("separate_late_supplement_turn");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "separate_late_supplement_turn", 1)
            .with_separate_turn_for_supplements_after_final_answer(),
        SupplementReplayModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle.run_turn("Q1", None).unwrap();

    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("first model request")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => {
                handle.add_user_supplement("Q2 SUPPLEMENT");
                break;
            }
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before request: {other:?}"),
        }
    }

    let mut returned = Vec::new();
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("first turn completion")
        {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                returned.extend(supplements);
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before completion: {other:?}"),
        }
    };

    assert_eq!(outcome.text, "STALE");
    assert_eq!(outcome.stats.llm_calls, 1);
    assert_eq!(
        returned
            .iter()
            .map(|supplement| supplement.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Q2 SUPPLEMENT"]
    );
    assert_eq!(*calls.lock().unwrap(), 1);
    handle.request_shutdown().unwrap();
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_worker_does_not_revive_terminal_repair_failure_with_late_supplement() {
    let dir = tmp_dir("terminal_repair_late_supplement");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Json;
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "terminal_repair_worker", 1),
        TerminalRepairModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle.run_turn("触发 repair 边界", None).unwrap();

    let mut responses = 0;
    let mut unconsumed_supplements = Vec::new();
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("worker should stop after bounded repair")
        {
            CoreSessionWorkerEvent::ModelResponse { .. } => {
                responses += 1;
                if responses == agent_core::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1 {
                    handle.add_user_supplement("补充不能复活硬停止");
                }
            }
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                unconsumed_supplements.extend(supplements);
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected worker event: {other:?}"),
        }
    };

    assert_eq!(
        outcome.stop_reason,
        Some(agent_core::TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(
        *calls.lock().unwrap(),
        agent_core::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1
    );
    assert_eq!(
        unconsumed_supplements
            .iter()
            .map(|supplement| supplement.text.as_str())
            .collect::<Vec<_>>(),
        vec!["补充不能复活硬停止"],
        "a supplement accepted before a hard stop must be returned to the host before TurnFinished"
    );
    handle.request_shutdown().unwrap();
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_worker_lifecycle_uses_model_service_config_response_protocol_over_core_state() {
    let dir = tmp_dir("lifecycle_config_protocol_wins");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Xml;
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "session_worker_protocol_sync", 1),
        SupplementReplayModel {
            calls: Arc::new(Mutex::new(0)),
        },
    );

    let lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    let lifecycle = lifecycle
        .as_topics_first_lifecycle()
        .expect("worker lifecycle topic");
    assert_eq!(lifecycle.response_protocol, "xml");

    worker.handle().request_shutdown().unwrap();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should stop")
        {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while stopping worker: {other:?}"),
        }
    }
    worker.shutdown().unwrap();
}

struct ToolGenWorkflowModel {
    calls: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for ToolGenWorkflowModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let (phase, content) = if prompt.contains("Follow the ToolGen repository standard") {
            assert!(prompt.contains("[TOOL_GEN_TASK]"));
            assert!(prompt.contains(r#""self_type":"params""#));
            assert!(prompt.contains(
                "<ASSISTANT><actions><self_tool name=\"inspect runtime parameters\" type=\"params\"/></actions></ASSISTANT>"
            ));
            assert!(!prompt.contains(r#"<ASSISTANT name=""#));
            assert!(!prompt.contains("&lt;ASSISTANT&gt;"));
            assert!(!prompt.contains("ID0_TOOLGEN"));
            assert!(!prompt.contains("Referenced completed turn id:"));
            assert!(!prompt.contains("Completed task result:"));
            if prompt.contains(r#"status: ready"#) {
                (
                    "toolgen_finish",
                    confirmed_xml_response("<ASSISTANT><toolgen_retrospect>Created reusable-line-counter; runtime validation returned status: ready.</toolgen_retrospect><final_answer>ToolGen review complete.</final_answer></ASSISTANT>"),
                )
            } else {
                let marker = "Write the new tool files only in this temporary staging directory:\n";
                let draft = prompt
                    .split_once(marker)
                    .and_then(|(_, rest)| rest.lines().next())
                    .expect("ToolGen prompt must provide draft path");
                std::fs::write(
                    std::path::Path::new(draft).join("README.md"),
                    "# reusable-line-counter\n\n`reusable-line-counter <file>` counts lines.\n",
                )
                .unwrap();
                std::fs::write(
                    std::path::Path::new(draft).join("count.sh"),
                    "#!/bin/bash\nprintf 'validated\\n'\n",
                )
                .unwrap();
                std::fs::write(
                    std::path::Path::new(draft).join(".timem-tool.json"),
                    serde_json::json!({
                        "name": "reusable-line-counter",
                        "type": "text",
                        "language": "bash",
                        "entrypoint": "count.sh",
                        "synopsis": "reusable-line-counter <file>",
                        "self_test": {"args": ["--self-test"], "timeout_ms": 2000}
                    })
                    .to_string(),
                )
                .unwrap();
                (
                    "toolgen_publish",
                    format!("<ASSISTANT><free_talk>Writing and validating the reusable line counter.</free_talk><actions><toolgen name=\"publish validated tool draft\" op=\"publish\"><draft_path>{draft}</draft_path></toolgen></actions></ASSISTANT>"),
                )
            }
        } else if prompt.contains(r#""self_type":"params""#) {
            (
                "main_finish",
                confirmed_xml_response(
                    "<ASSISTANT><final_answer>Main task completed.</final_answer></ASSISTANT>",
                ),
            )
        } else {
            (
                "main_action",
                "<ASSISTANT><actions><self_tool name=\"inspect runtime parameters\" type=\"params\"/></actions></ASSISTANT>".to_string(),
            )
        };
        let prompt_tokens = if phase.starts_with("toolgen") {
            900
        } else {
            100
        };
        self.calls.lock().unwrap().push(phase.to_string());
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens,
                completion_tokens: 20,
                total_tokens: 120,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[cfg(unix)]
#[test]
fn manual_toolgen_continues_in_current_context_and_preserves_source_answer() {
    let dir = tmp_dir("toolgen_workflow");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Xml;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "session_toolgen", 0),
        ToolGenWorkflowModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    handle.run_turn("Create evidence.", None).unwrap();
    let main_outcome = wait_for_turn_finished(worker.events(), "main task");
    assert_eq!(main_outcome.text, "Main task completed.");
    assert_eq!(
        main_outcome
            .latest_usage
            .as_ref()
            .expect("main response should keep latest usage")
            .prompt_tokens,
        100
    );
    assert_eq!(main_outcome.stats.prompt_tokens, 200);

    handle.run_toolgen(ToolGenRequest::new(None)).unwrap();
    let mut phases = Vec::new();
    let mut toolgen_topic_names = Vec::new();
    let mut live_usage_rounds = Vec::new();
    let toolgen_outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
        {
            CoreSessionWorkerEvent::Topics(events) => {
                for event in events {
                    if event.payload["runtime_phase"] == "toolgen" {
                        toolgen_topic_names.push(event.topic.name.clone());
                    }
                    if event.topic.name == agent_core::CORE_TOPIC_TOOLGEN {
                        phases.push((
                            event.payload["phase"].as_str().unwrap().to_string(),
                            event.context_id.unwrap(),
                            event.worker_id.unwrap(),
                        ));
                    }
                }
            }
            CoreSessionWorkerEvent::ModelResponse {
                round,
                runtime_phase,
                ..
            } => {
                assert_eq!(runtime_phase.as_deref(), Some("toolgen"));
                live_usage_rounds.push(round);
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            _ => {}
        }
    };
    assert_eq!(toolgen_outcome.text, "ToolGen review complete.");
    assert_eq!(
        toolgen_outcome
            .latest_usage
            .as_ref()
            .expect("ToolGen response should keep latest usage")
            .prompt_tokens,
        900
    );
    assert_eq!(toolgen_outcome.stats.prompt_tokens, 1_800);
    assert!(
        toolgen_outcome
            .toolgen_retrospect
            .contains("reusable-line-counter"),
        "outcome={toolgen_outcome:?}, calls={:?}",
        calls.lock().unwrap()
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            "main_action",
            "main_finish",
            "toolgen_publish",
            "toolgen_finish"
        ]
    );
    assert_eq!(
        phases
            .iter()
            .map(|item| item.0.as_str())
            .collect::<Vec<_>>(),
        vec!["started", "published"]
    );
    assert_eq!(phases[0].1, "context_0");
    assert!(phases.iter().all(|item| item.2 == phases[0].2));
    assert!(toolgen_topic_names
        .iter()
        .any(|name| name == agent_core::CORE_TOPIC_MODEL_RESPONSE));
    assert!(toolgen_topic_names
        .iter()
        .any(|name| name == agent_core::CORE_TOPIC_ACTION));
    assert_eq!(live_usage_rounds, vec![1, 2]);
    let tools = SessionToolRepo::new(&dir, "session_toolgen")
        .list()
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "reusable-line-counter");
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn toolgen_approval_topic_keeps_session_context_and_worker_scope() {
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    let mut ui = WorkerTurnUi {
        wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
        model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
        event_tx,
        session_id: "session_toolgen_approval".to_string(),
        context_id: "context_0".to_string(),
        worker_id: "worker_0".to_string(),
        supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
            resident_work_refresh: None,
            live_mcp: LiveMcpRefresh::default(),
            accepting: false,
            queue: Vec::new(),
        })),
        command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
        cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        manual_compact_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        reply_rx,
        runtime: CoreSessionWorkerRuntime::new(),
        current_turn_active: None,
        phase: Some("toolgen".to_string()),
        accept_supplements: false,
        user_supplement_model_dispatch_timeout: agent_core::USER_SUPPLEMENT_MODEL_DISPATCH_TIMEOUT,
        supplement_dispatch_timeout: None,
        continue_supplements_after_final_answer: true,

        pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
        interaction_profile: None,
        pending_debug_reasoning: None,
        pending_prompt_composition: None,
        active_core_turn_id: None,
        starting_command_id: None,
    };
    let waiter = std::thread::spawn(move || {
        ui.request_host_decision_topic(
            "context_0",
            HostDecisionRequest::RoundLimitContinue(agent_core::RoundLimitDecisionRequest::new(20)),
        )
    });

    let CoreSessionWorkerEvent::Topics(events) = event_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("ToolGen approval topic")
    else {
        panic!("expected topic event");
    };
    let event = events.into_iter().next().unwrap();
    assert_eq!(event.session_id, "session_toolgen_approval");
    assert_eq!(event.context_id.as_deref(), Some("context_0"));
    assert_eq!(event.worker_id.as_deref(), Some("worker_0"));
    assert_eq!(event.payload["runtime_phase"], "toolgen");
    assert_eq!(event.payload["request"]["max_rounds"], 20);
    reply_tx
        .send(TopicReply::for_decision_request(&event, HostDecision::Accept).unwrap())
        .unwrap();
    assert_eq!(waiter.join().unwrap(), HostDecision::Accept);
}

#[test]
fn ordinary_session_turn_never_starts_toolgen_implicitly() {
    let dir = tmp_dir("toolgen_disabled");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Xml;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "session_no_toolgen", 0),
        ToolGenWorkflowModel {
            calls: Arc::clone(&calls),
        },
    );
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    worker.handle().run_turn("Create evidence.", None).unwrap();
    let outcome = wait_for_turn_finished(worker.events(), "toolgen disabled");
    assert_eq!(outcome.text, "Main task completed.");
    assert_eq!(*calls.lock().unwrap(), vec!["main_action", "main_finish"]);
    assert!(SessionToolRepo::new(&dir, "session_no_toolgen")
        .list()
        .unwrap()
        .is_empty());
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

struct FailingToolGenModel {
    child_calls: Arc<Mutex<u32>>,
}

#[cfg(unix)]
struct LongToolGenWorkflowModel {
    calls: Arc<Mutex<u32>>,
}

#[cfg(unix)]
impl ModelClient for LongToolGenWorkflowModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        let content = if call <= 11 {
            format!("<ASSISTANT><free_talk>ToolGen round {call}.</free_talk><actions><self_tool name=\"inspect runtime parameters\" type=\"params\"/></actions></ASSISTANT>")
        } else if prompt.contains(r#"status: ready"#) {
            confirmed_xml_response("<ASSISTANT><toolgen_retrospect>Created long-running-tool after normal runtime validation.</toolgen_retrospect><final_answer>Extended ToolGen workflow completed.</final_answer></ASSISTANT>")
        } else {
            let marker = "Write the new tool files only in this temporary staging directory:\n";
            let draft = prompt
                .split_once(marker)
                .and_then(|(_, rest)| rest.lines().next())
                .expect("ToolGen prompt must provide draft path");
            std::fs::write(
                std::path::Path::new(draft).join("README.md"),
                "# long-running-tool\n\nPurpose: verify extended ToolGen workflows.\nSynopsis: `long-running-tool --self-test`\nInput: optional self-test flag. Output: ready.\nExample: `./tool.sh --self-test`\n",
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
                    "name": "long-running-tool",
                    "type": "test-automation",
                    "language": "bash",
                    "entrypoint": "tool.sh",
                    "synopsis": "long-running-tool [--self-test]",
                    "self_test": {"args": ["--self-test"], "timeout_ms": 2000}
                })
                .to_string(),
            )
            .unwrap();
            format!("<ASSISTANT><free_talk>Publishing after {call} normal model calls.</free_talk><actions><toolgen name=\"publish validated tool draft\" op=\"publish\"><draft_path>{draft}</draft_path></toolgen></actions></ASSISTANT>")
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".into(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 100,
                completion_tokens: 10,
                total_tokens: 110,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn toolgen_completion_instruction_tracks_the_active_response_protocol() {
    let xml = toolgen_completion_instruction(ResponseProtocolKind::Xml);
    let json = toolgen_completion_instruction(ResponseProtocolKind::Json);
    assert!(xml.contains("<toolgen_retrospect>"));
    assert!(xml.contains("<finish_confirm>"));
    assert!(xml.contains("<final_answer>"));
    assert!(json.contains("\"toolgen_retrospect\""));
    assert!(json.contains("\"status\":\"ALL_FINISHED\""));
    assert!(!json.contains("## ToolGen_Retrospect"));
    assert!(!json.contains("<toolgen_retrospect>"));
}

#[test]
fn toolgen_system_task_is_marked_and_contains_a_complete_fence_free_reference() {
    assert!(TOOLGEN_CONTEXT_INSTRUCTIONS.starts_with("[TOOL_GEN_TASK] "));
    for required in [
        "log-error-counter/",
        "README.md",
        ".timem-tool.json",
        "count_errors.sh",
        "--help",
        "\"entrypoint\": \"count_errors.sh\"",
        "\"self_test\"",
        "lightweight repository metadata",
        "publishing:",
        "When creating multi-line files through `run_bash`",
        "Future turns can search this ToolRepo",
    ] {
        assert!(
            TOOLGEN_CONTEXT_INSTRUCTIONS.contains(required),
            "missing ToolGen reference element: {required}"
        );
    }
    assert!(!TOOLGEN_CONTEXT_INSTRUCTIONS.contains("```"));
}

#[test]
fn ordinary_prompt_does_not_advertise_manual_toolgen_response_fields() {
    for protocol in [ResponseProtocolKind::Xml, ResponseProtocolKind::Json] {
        let dir = tmp_dir("ordinary_prompt_without_toolgen");
        let mut core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".into(),
            },
            &dir,
        );
        core.set_response_protocol(protocol);
        let prompt = match core.begin_turn("ordinary task", None) {
            agent_core::CoreStep::NeedModel { prompt, .. } => prompt,
            other => panic!("ordinary turn should request a model: {other:?}"),
        };
        assert!(!prompt.contains("toolgen_retrospect"));
        assert!(!prompt.contains("ToolGen_Retrospect"));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn toolgen_publish_capability_can_be_scoped_to_one_run_on_the_same_context() {
    let dir = tmp_dir("toolgen_capability_scope");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let ordinary_tool_count = core.capability_tool_count();
    assert!(!core.capability_contains_tool("toolgen"));

    core.enable_toolgen_capability().unwrap();
    assert!(core.capability_contains_tool("toolgen"));
    assert_eq!(core.capability_tool_count(), ordinary_tool_count + 1);

    core.disable_toolgen_capability();
    assert!(!core.capability_contains_tool("toolgen"));
    assert_eq!(core.capability_tool_count(), ordinary_tool_count);
    let _ = std::fs::remove_dir_all(dir);
}

impl ModelClient for FailingToolGenModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let content = if prompt.contains("Follow the ToolGen repository standard") {
            *self.child_calls.lock().unwrap() += 1;
            "not xml".to_string()
        } else if prompt.contains(r#""self_type":"params""#) {
            confirmed_xml_response("<ASSISTANT><final_answer>Main task survives ToolGen failure.</final_answer></ASSISTANT>")
        } else {
            "<ASSISTANT><actions><self_tool name=\"inspect runtime parameters\" type=\"params\"/></actions></ASSISTANT>".to_string()
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".into(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 100,
                completion_tokens: 10,
                total_tokens: 110,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn failed_manual_toolgen_has_bounded_protocol_repair_and_does_not_replace_source_result() {
    let dir = tmp_dir("toolgen_failure_nonblocking");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Xml;
    let child_calls = Arc::new(Mutex::new(0));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "session_toolgen_failure", 0),
        FailingToolGenModel {
            child_calls: Arc::clone(&child_calls),
        },
    );
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let handle = worker.handle();
    handle.run_turn("Complete the main task.", None).unwrap();
    let main_outcome = wait_for_turn_finished(worker.events(), "main task");
    assert_eq!(main_outcome.text, "Main task survives ToolGen failure.");
    assert!(main_outcome.stop_reason.is_none());

    handle.run_toolgen(ToolGenRequest::new(None)).unwrap();
    let mut terminal_phase = None;
    let mut terminal_error = None;
    let outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("failed ToolGen child timed out")
        {
            CoreSessionWorkerEvent::Topics(events) => {
                for event in events {
                    if event.topic.name == agent_core::CORE_TOPIC_TOOLGEN
                        && event.payload["phase"] != "started"
                    {
                        terminal_phase = event.payload["phase"].as_str().map(str::to_string);
                        terminal_error = event.payload["error"].as_str().map(str::to_string);
                    }
                }
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("failed ToolGen child emitted unexpected event: {other:?}"),
        }
    };
    assert!(outcome.text.is_empty());
    assert!(outcome
        .toolgen_retrospect
        .contains("did not publish a verified tool"));
    assert_eq!(
        *child_calls.lock().unwrap(),
        agent_core::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1
    );
    assert_eq!(
        outcome.stats.repair_calls,
        agent_core::MAX_PROTOCOL_REPAIR_ATTEMPTS
    );
    assert_eq!(terminal_phase.as_deref(), Some("failed"));
    assert!(terminal_error
        .as_deref()
        .unwrap_or_default()
        .starts_with("toolgen_protocol_repair_failed:"));
    assert!(SessionToolRepo::new(&dir, "session_toolgen_failure")
        .list()
        .unwrap()
        .is_empty());
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn toolgen_runs_beyond_ten_model_calls_with_the_normal_round_budget() {
    let dir = tmp_dir("toolgen_normal_round_budget");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    let mut config = test_config();
    config.response_protocol = ResponseProtocolKind::Xml;
    let calls = Arc::new(Mutex::new(0));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        config,
        test_worker_config(&dir, "session_toolgen_normal_budget", 0),
        LongToolGenWorkflowModel {
            calls: Arc::clone(&calls),
        },
    );
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let handle = worker.handle();
    handle.run_toolgen(ToolGenRequest::new(None)).unwrap();

    let mut terminal_phase = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    let outcome = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "extended ToolGen workflow timed out");
        match worker.events().recv_timeout(remaining).unwrap() {
            CoreSessionWorkerEvent::Topics(events) => {
                for event in events {
                    assert_ne!(event.topic.name, agent_core::CORE_TOPIC_ROUND_LIMIT_REQUEST);
                    if event.topic.name == agent_core::CORE_TOPIC_TOOLGEN
                        && event.payload["phase"] != "started"
                    {
                        terminal_phase = event.payload["phase"].as_str().map(str::to_string);
                    }
                }
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected ToolGen limit event: {other:?}"),
        }
    };

    assert_eq!(*calls.lock().unwrap(), 13);
    assert!(outcome.stop_reason.is_none());
    assert_eq!(outcome.text, "Extended ToolGen workflow completed.");
    assert_eq!(terminal_phase.as_deref(), Some("published"));
    assert_eq!(
        SessionToolRepo::new(&dir, "session_toolgen_normal_budget")
            .list()
            .unwrap()
            .len(),
        1
    );
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_worker_rename_emits_updated_identity_topic() {
    let dir = tmp_dir("rename");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_rename", 3),
        SupplementReplayModel {
            calls: Arc::new(Mutex::new(0)),
        },
    );
    let handle = worker.handle();

    let lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    match lifecycle {
        CoreSessionWorkerEvent::Topics(events) => {
            let lifecycle = events[0].as_lifecycle().unwrap();
            assert_eq!(lifecycle.worker.unwrap().display_name, "ID3");
        }
        CoreSessionWorkerEvent::ModelRequestCompleted { .. }
        | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
        other => panic!("unexpected first worker event: {other:?}"),
    }

    handle.rename("日志分析").unwrap();
    let lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    match lifecycle {
        CoreSessionWorkerEvent::Topics(events) => {
            let lifecycle = events[0].as_lifecycle().unwrap();
            assert_eq!(lifecycle.worker.unwrap().display_name, "日志分析");
        }
        CoreSessionWorkerEvent::ModelRequestCompleted { .. }
        | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
        other => panic!("unexpected rename worker event: {other:?}"),
    }

    worker.shutdown().unwrap();
}

struct ManagerOkModel;

impl ModelClient for ManagerOkModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"MANAGER_OK"}"#.to_string(),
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

fn wait_for_manager_event(
    manager: &mut CoreSessionWorkerManager,
    session_id: &str,
    label: &str,
) -> CoreSessionWorkerEvent {
    let started = Instant::now();
    loop {
        if let Some(event) = manager.try_recv_event(session_id) {
            return event;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{label} timed out waiting for manager event"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn session_worker_manager_allocates_id0_default_and_tracks_lifecycle() {
    let dir = tmp_dir("manager_default");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let mut manager = CoreSessionWorkerManager::new();
    let session_id = manager
        .ensure_default_worker_with_model_client(
            core,
            test_config(),
            CoreSessionWorkerWorkspace::new(
                &dir,
                dir.join("api_audit.jsonl"),
                "test-runtime",
                "local",
            ),
            ManagerOkModel,
        )
        .expect("manager should spawn default worker");
    assert_eq!(session_id, "worker_0");
    assert_eq!(manager.statuses()[0].identity.session_id, "session_0");
    assert_eq!(manager.worker_count(), 1);
    assert_eq!(manager.statuses()[0].identity.display_name, "ID0");
    assert_eq!(
        manager.statuses()[0].state,
        CoreSessionWorkerLifecycleState::Running
    );

    match wait_for_manager_event(&mut manager, &session_id, "manager lifecycle") {
        CoreSessionWorkerEvent::Topics(events) => {
            let lifecycle = events[0].as_lifecycle().unwrap();
            assert_eq!(lifecycle.worker.unwrap().display_name, "ID0");
        }
        CoreSessionWorkerEvent::ModelRequestCompleted { .. }
        | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
        other => panic!("unexpected manager lifecycle event: {other:?}"),
    }

    let handle = manager.handle(&session_id).expect("manager handle");
    handle
        .run_turn("hello through manager", None)
        .expect("manager worker should accept turn");
    let outcome = loop {
        match wait_for_manager_event(&mut manager, &session_id, "manager turn") {
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected manager turn event: {other:?}"),
        }
    };
    assert_eq!(outcome.text, "MANAGER_OK");

    manager
        .request_shutdown(&session_id)
        .expect("manager should request shutdown");
    assert_eq!(
        manager.statuses()[0].state,
        CoreSessionWorkerLifecycleState::Stopping
    );
    loop {
        match wait_for_manager_event(&mut manager, &session_id, "manager shutdown") {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected manager shutdown event: {other:?}"),
        }
    }
    assert_eq!(
        manager.statuses()[0].state,
        CoreSessionWorkerLifecycleState::Stopped
    );
    manager
        .remove_stopped(&session_id)
        .expect("stopped worker should be removable");
    assert_eq!(manager.worker_count(), 0);
}

#[test]
fn session_worker_manager_allocates_multiple_workers_from_id0() {
    let mut manager = CoreSessionWorkerManager::new();
    let mut session_ids = Vec::new();
    for idx in 0..2 {
        let dir = tmp_dir(&format!("manager_multi_{idx}"));
        let core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        let session_id = manager
            .spawn_worker_with_model_client(
                core,
                test_config(),
                CoreSessionWorkerWorkspace::new(
                    &dir,
                    dir.join("api_audit.jsonl"),
                    "test-runtime",
                    "local",
                ),
                None,
                None,
                ManagerOkModel,
            )
            .expect("manager should spawn worker");
        session_ids.push(session_id);
    }
    assert_eq!(session_ids, vec!["worker_0", "worker_1"]);
    let names = manager
        .statuses()
        .into_iter()
        .map(|status| status.identity.display_name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["ID0", "ID1"]);
    manager.shutdown_all().unwrap();
}

#[test]
fn manager_scopes_multiple_context_workers_to_one_session() {
    let mut manager = CoreSessionWorkerManager::new();
    let mut worker_ids = Vec::new();
    for context_index in 0..2 {
        let dir = tmp_dir(&format!("shared_session_context_{context_index}"));
        let core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        let worker_id = manager
            .spawn_worker_in_session_with_model_client(
                core,
                test_config(),
                CoreSessionWorkerWorkspace::new(
                    &dir,
                    dir.join("api_audit.jsonl"),
                    "test-runtime",
                    "local",
                ),
                "shared_session",
                format!("context_{context_index}"),
                Some(format!("Context worker {context_index}")),
                worker_ids.first().cloned(),
                ManagerOkModel,
            )
            .expect("same-session worker should spawn");
        worker_ids.push(worker_id);
    }

    assert_eq!(worker_ids, vec!["worker_0", "worker_1"]);
    let statuses = manager.statuses();
    assert_eq!(statuses.len(), 2);
    assert!(statuses
        .iter()
        .all(|status| status.identity.session_id == "shared_session"));
    assert_eq!(statuses[0].identity.context_id, "context_0");
    assert_eq!(statuses[1].identity.context_id, "context_1");
    assert_eq!(
        statuses[1].identity.parent_worker_id.as_deref(),
        Some("worker_0")
    );

    let duplicate_dir = tmp_dir("duplicate_context_worker");
    let duplicate_core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &duplicate_dir,
    );
    assert_eq!(
        manager
            .spawn_worker_in_session_with_model_client(
                duplicate_core,
                test_config(),
                CoreSessionWorkerWorkspace::new(
                    &duplicate_dir,
                    duplicate_dir.join("api_audit.jsonl"),
                    "test-runtime",
                    "local",
                ),
                "shared_session",
                "context_0",
                None,
                None,
                ManagerOkModel,
            )
            .unwrap_err(),
        "session_context_worker_exists"
    );

    let wrong_parent_dir = tmp_dir("cross_session_parent");
    let wrong_parent_core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &wrong_parent_dir,
    );
    assert_eq!(
        manager
            .spawn_worker_in_session_with_model_client(
                wrong_parent_core,
                test_config(),
                CoreSessionWorkerWorkspace::new(
                    &wrong_parent_dir,
                    wrong_parent_dir.join("api_audit.jsonl"),
                    "test-runtime",
                    "local",
                ),
                "other_session",
                "context_0",
                None,
                Some("worker_0".to_string()),
                ManagerOkModel,
            )
            .unwrap_err(),
        "parent_worker_session_mismatch"
    );

    for (index, worker_id) in worker_ids.iter().enumerate() {
        match wait_for_manager_event(&mut manager, worker_id, "scoped lifecycle") {
            CoreSessionWorkerEvent::Topics(events) => {
                assert!(events.iter().all(|event| {
                    event.session_id == "shared_session"
                        && event.context_id.as_deref() == Some(format!("context_{index}").as_str())
                        && event.worker_id.as_deref() == Some(worker_id.as_str())
                }));
            }
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected scoped lifecycle event: {other:?}"),
        }
    }
    manager.shutdown_all().unwrap();
}

struct BlockingManagerModel {
    release: Arc<AtomicBool>,
}

impl ModelClient for BlockingManagerModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        while !self.release.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"COUNT_OK"}"#.to_string(),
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
fn session_worker_manager_tracks_global_working_count() {
    let release = Arc::new(AtomicBool::new(false));
    let mut manager = CoreSessionWorkerManager::new();
    let mut session_ids = Vec::new();
    for idx in 0..2 {
        let dir = tmp_dir(&format!("manager_count_{idx}"));
        let core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        let session_id = manager
            .spawn_worker_with_model_client(
                core,
                test_config(),
                CoreSessionWorkerWorkspace::new(
                    &dir,
                    dir.join("api_audit.jsonl"),
                    "test-runtime",
                    "local",
                ),
                None,
                None,
                BlockingManagerModel {
                    release: Arc::clone(&release),
                },
            )
            .unwrap();
        let _ = wait_for_manager_event(&mut manager, &session_id, "manager count lifecycle");
        manager
            .handle(&session_id)
            .unwrap()
            .run_turn(format!("count {idx}"), None)
            .unwrap();
        session_ids.push(session_id);
    }

    for session_id in &session_ids {
        loop {
            match wait_for_manager_event(&mut manager, session_id, "manager count request") {
                CoreSessionWorkerEvent::ModelRequest { .. } => break,
                CoreSessionWorkerEvent::TurnStarted { .. }
                | CoreSessionWorkerEvent::TurnProjection(_)
                | CoreSessionWorkerEvent::Topics(_) => {}
                CoreSessionWorkerEvent::ModelRequestCompleted { .. }
                | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
                other => panic!("unexpected manager count pre-release event: {other:?}"),
            }
        }
    }
    assert_eq!(manager.working_worker_count(), 2);

    release.store(true, Ordering::SeqCst);
    for session_id in &session_ids {
        loop {
            match wait_for_manager_event(&mut manager, session_id, "manager count finish") {
                CoreSessionWorkerEvent::TurnFinished { outcome, .. } => {
                    assert_eq!(outcome.text, "COUNT_OK");
                    break;
                }
                CoreSessionWorkerEvent::TurnProjection(_)
                | CoreSessionWorkerEvent::Topics(_)
                | CoreSessionWorkerEvent::ModelResponse { .. }
                | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
                | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
                other => panic!("unexpected manager count finish event: {other:?}"),
            }
        }
    }
    assert_eq!(manager.working_worker_count(), 0);
    manager.shutdown_all().unwrap();
}

#[cfg(unix)]
struct RoundLimitReplayModel {
    calls: Arc<Mutex<u32>>,
}

#[cfg(unix)]
impl ModelClient for RoundLimitReplayModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if should_cancel() {
            return Err("cancelled_by_user".to_string());
        }
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let call_no = *calls;
        drop(calls);
        let content =
            r#"{"working_still_action":{"run_bash":{"cmd":"printf worker-ok","timeout_ms":5000}}}"#;
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: if call_no == 1 { 1_000 } else { 1_100 },
                completion_tokens: 20,
                total_tokens: if call_no == 1 { 1_020 } else { 1_120 },
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

struct AssistantHeadingModel {
    expected_heading: String,
    calls: usize,
}

impl ModelClient for AssistantHeadingModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        if self.calls > 1 {
            assert!(
                prompt.contains(&self.expected_heading),
                "prompt history should contain assistant heading {}:\n{}",
                self.expected_heading,
                prompt
            );
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"ok"}"#.to_string(),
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
fn explicit_assistant_speaker_name_sets_prompt_identity_and_updates_on_rename() {
    let dir = tmp_dir("explicit_assistant_speaker_name");
    let core = AgentCore::new(
        "YOUR ID is: {{ASSSISTANT_ID}}\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker_config = test_worker_config(&dir, "explicit_assistant_speaker_name", 4)
        .with_assistant_speaker_name("ASSISTANT_of_Build session");
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        worker_config,
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("first", None)
        .expect("worker should accept first turn");
    let first = wait_for_turn_finished(worker.events(), "explicit identity first");
    assert_eq!(first.text, "IMMEDIATE_FINAL");

    handle
        .rename_with_assistant_speaker_name(
            "Renamed worker",
            Some("ASSISTANT_of_研发 会话".to_string()),
        )
        .expect("worker should accept identity update");
    let renamed_lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit renamed lifecycle topic");
    assert_eq!(
        renamed_lifecycle
            .as_topics_first_lifecycle()
            .unwrap()
            .worker
            .unwrap()
            .display_name,
        "Renamed worker"
    );

    handle
        .run_turn("second", None)
        .expect("worker should accept second turn");
    let second = wait_for_turn_finished(worker.events(), "explicit identity second");
    assert_eq!(second.text, "IMMEDIATE_FINAL");

    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts[0].contains("YOUR ID is: ASSISTANT_of_Build session"),
        "initial prompt should use the explicit Session-derived identity:\n{}",
        prompts[0]
    );
    assert!(
        prompts[1].contains("YOUR ID is: ASSISTANT_of_研发 会话"),
        "renamed prompt should use the updated Session-derived identity:\n{}",
        prompts[1]
    );
    let second_system_end = prompts[1].find("[END SYSTEM PROMPT]").unwrap();
    assert!(
        prompts[1][second_system_end..].contains("\n## ASSISTANT\n"),
        "assistant history should use the fixed protocol heading:\n{}",
        prompts[1]
    );
    let first_system_end = prompts[0].find("[END SYSTEM PROMPT]").unwrap();
    assert!(prompts[0][..first_system_end].contains("Current session name: ID4"));
    assert!(prompts[1][..second_system_end].contains("Current session name: Renamed worker"));
    assert!(!prompts[1][second_system_end..].contains("Current session name: Renamed worker"));

    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_worker_prompt_includes_identity_runtime_surface_and_command_target() {
    let dir = tmp_dir("worker_runtime_identity_context");
    let core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_runtime_identity", 7),
        ImmediateFinalPromptCaptureModel {
            prompts: Arc::clone(&prompts),
        },
    );

    worker
        .handle()
        .run_turn("who and where am I", None)
        .expect("worker should accept turn");
    let outcome = wait_for_turn_finished(worker.events(), "runtime identity");
    assert_eq!(outcome.text, "IMMEDIATE_FINAL");

    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    let prompt = &prompts[0];
    let system_end = prompt
        .find("[END SYSTEM PROMPT]")
        .expect("inline prompt should expose a system boundary");
    let (system_prompt, dynamic_prompt) = prompt.split_at(system_end);
    for expected in [
        "## Session Runtime Identity",
        "Current session_id: session_runtime_identity",
        "Current session name: ID7",
        "Current context_id: context_0",
        "Current worker_id: session_runtime_identity",
        "Current runtime surface: test_worker",
        "Current command target: test_machine",
    ] {
        assert!(
            system_prompt.contains(expected),
            "missing {expected}:\n{prompt}"
        );
        assert!(
            !dynamic_prompt.contains(expected),
            "runtime identity leaked into user/runtime Delta: {expected}:\n{prompt}"
        );
    }

    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_worker_identity_sets_prompt_assistant_heading() {
    let dir = tmp_dir("worker_assistant_heading");
    let core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_heading", 4),
        AssistantHeadingModel {
            expected_heading: "## ASSISTANT".to_string(),
            calls: 0,
        },
    );

    worker
        .handle()
        .run_turn("hello", None)
        .expect("worker should accept run_turn");
    let first = wait_for_turn_finished(worker.events(), "heading first");
    assert_eq!(first.text, "ok");
    worker
        .handle()
        .run_turn("continue", None)
        .expect("worker should accept second run_turn");
    let second = wait_for_turn_finished(worker.events(), "heading second");
    assert_eq!(second.text, "ok");
    worker
        .handle()
        .request_shutdown()
        .expect("worker should accept shutdown");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_worker_shutdown_cancels_pending_host_decision() {
    let dir = tmp_dir("decision_shutdown");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_max_rounds(2);
    let calls = Arc::new(Mutex::new(0));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_decision_shutdown", 2),
        RoundLimitReplayModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    handle
        .run_turn("请执行需要确认的本地命令。", None)
        .expect("worker should accept run_turn");

    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should request approval")
        {
            CoreSessionWorkerEvent::Topics(events) => {
                if events.iter().any(|event| {
                    event
                        .as_host_decision_request()
                        .map(|topic| topic.request.kind() == "round_limit_continue")
                        .unwrap_or(false)
                }) {
                    break;
                }
            }
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while waiting for approval: {other:?}"),
        }
    }

    let shutdown_start = Instant::now();
    worker.shutdown().unwrap();
    assert!(
        shutdown_start.elapsed() < Duration::from_secs(2),
        "shutdown should cancel pending host decision promptly"
    );
    assert_eq!(*calls.lock().unwrap(), 2);
}

struct CancellableCountingModel {
    calls: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for CancellableCountingModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let input_marker = if prompt.contains("second queued turn") {
            "second"
        } else {
            "first"
        };
        self.calls.lock().unwrap().push(input_marker.to_string());
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            if should_cancel() {
                return Err("cancelled_by_user".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"DONE"}"#.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 1_000,
                completion_tokens: 10,
                total_tokens: 1_010,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn session_worker_stop_discards_queued_turns_but_allows_new_work() {
    let dir = tmp_dir("stop_discards_queued");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_stop_queue", 4),
        CancellableCountingModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("first active turn", None)
        .expect("first turn should be accepted");
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("first model request should arrive")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => break,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before first model request: {other:?}"),
        }
    }

    handle
        .run_turn("second queued turn", None)
        .expect("second turn should be queued");
    handle.cancel_current_turn();

    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("cancelled turn should finish")
        {
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            CoreSessionWorkerEvent::ModelError { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::UnconsumedSupplements { .. } => {}
            CoreSessionWorkerEvent::ModelRequest { .. } => {
                panic!("work queued before Stop must not reach the model")
            }
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while cancelling: {other:?}"),
        }
    }

    let mut skipped_turn_started = false;
    let skipped_outcome = loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("queued turn cancelled before start should complete promptly")
        {
            CoreSessionWorkerEvent::TurnStarted { command_id, .. } => {
                assert_eq!(command_id, None);
                skipped_turn_started = true;
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => break outcome,
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            CoreSessionWorkerEvent::ModelRequest { .. } => {
                panic!("work queued before Stop must not reach the model")
            }
            other => panic!("unexpected event while completing skipped turn: {other:?}"),
        }
    };
    assert!(
        skipped_turn_started,
        "the Host needs TurnStarted to associate the cancellation with its pending turn"
    );
    assert_eq!(
        skipped_outcome.stop_reason,
        Some(agent_core::TurnStopReason::CancelledByUser)
    );
    assert_eq!(skipped_outcome.elapsed, Duration::ZERO);
    assert_eq!(
        *calls.lock().unwrap(),
        vec!["first".to_string()],
        "Stop must complete the queued turn without another model call"
    );

    handle
        .run_turn("third after stop", None)
        .expect("new work after Stop should be accepted");
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("third model request should arrive")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => break,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before third model request: {other:?}"),
        }
    }

    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("third turn should finish")
        {
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while finishing third turn: {other:?}"),
        }
    }

    assert_eq!(
        calls.lock().unwrap().len(),
        2,
        "work submitted after Stop must run normally"
    );
    worker.shutdown().unwrap();
}

#[test]
fn session_worker_shutdown_skips_queued_turns() {
    let dir = tmp_dir("shutdown_skips_queued");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_shutdown_queue", 4),
        CancellableCountingModel {
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("first active turn", None)
        .expect("worker should accept first turn");
    let mut observed_turn_started = false;
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should emit first model request")
        {
            CoreSessionWorkerEvent::TurnStarted { command_id, .. } => {
                assert_eq!(command_id, None);
                assert!(
                    !observed_turn_started,
                    "one Core turn must emit exactly one TurnStarted event"
                );
                observed_turn_started = true;
            }
            CoreSessionWorkerEvent::ModelRequest { .. } => {
                assert!(
                    observed_turn_started,
                    "TurnStarted must precede the first model request"
                );
                break;
            }
            CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_) => {}
            other => panic!("unexpected event before first model request: {other:?}"),
        }
    }

    handle
        .run_turn("second queued turn", None)
        .expect("worker should accept queued second turn before shutdown");
    handle
        .request_shutdown()
        .expect("worker should accept shutdown");

    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should stop after shutdown")
        {
            CoreSessionWorkerEvent::WorkerStopped => break,
            CoreSessionWorkerEvent::TurnFinished { .. }
            | CoreSessionWorkerEvent::ModelError { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while shutting down worker: {other:?}"),
        }
    }
    assert_eq!(
        *calls.lock().unwrap(),
        vec!["first".to_string()],
        "shutdown must not process queued turns after the active turn is cancelled"
    );
    assert_eq!(
        handle.run_turn("third after shutdown", None),
        Err("core_session_worker_stopped".to_string())
    );
    worker.shutdown().unwrap();
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConcurrentModelCall {
    worker: String,
    has_supplement: bool,
}

struct ConcurrentWorkerModel {
    worker: &'static str,
    first_call_barrier: Arc<Barrier>,
    calls: Arc<Mutex<Vec<ConcurrentModelCall>>>,
}

impl ModelClient for ConcurrentWorkerModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let has_supplement = prompt.contains("## USER") && prompt.contains("SUPPLEMENT");
        self.calls.lock().unwrap().push(ConcurrentModelCall {
            worker: self.worker.to_string(),
            has_supplement,
        });
        if !has_supplement {
            self.first_call_barrier.wait();
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(150) {
            if should_cancel() {
                return Err("cancelled_by_user".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let answer = match (self.worker, has_supplement) {
            ("ai1", true) => "AI1_SUPPLEMENT_OK",
            ("ai1", false) => "AI1_STALE",
            ("ai2", _) => "AI2_OK",
            _ => "UNKNOWN_WORKER",
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: format!(
                r#"{{"status":"ALL_FINISHED","final_answer":{}}}"#,
                serde_json::to_string(&answer).unwrap()
            ),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: if has_supplement { 1_300 } else { 1_000 },
                completion_tokens: 10,
                total_tokens: if has_supplement { 1_310 } else { 1_010 },
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[test]
fn session_workers_run_concurrently_without_cross_talk() {
    let dir_a = tmp_dir("concurrent_a");
    let dir_b = tmp_dir("concurrent_b");
    let core_a = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_a,
    );
    let core_b = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_b,
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    let first_call_barrier = Arc::new(Barrier::new(2));
    let worker_a = CoreSessionWorker::spawn_with_model_client(
        core_a,
        test_config(),
        test_worker_config(&dir_a, "concurrent_ai1", 1),
        ConcurrentWorkerModel {
            worker: "ai1",
            first_call_barrier: Arc::clone(&first_call_barrier),
            calls: Arc::clone(&calls),
        },
    );
    let worker_b = CoreSessionWorker::spawn_with_model_client(
        core_b,
        test_config(),
        test_worker_config(&dir_b, "concurrent_ai2", 2),
        ConcurrentWorkerModel {
            worker: "ai2",
            first_call_barrier,
            calls: Arc::clone(&calls),
        },
    );
    let handle_a = worker_a.handle();
    let handle_b = worker_b.handle();

    let lifecycle_a = worker_a
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("ai1 should emit lifecycle");
    let lifecycle_b = worker_b
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("ai2 should emit lifecycle");
    assert_eq!(
        lifecycle_a
            .as_topics_first_lifecycle()
            .expect("ai1 lifecycle topic")
            .worker
            .unwrap()
            .display_name,
        "ID1"
    );
    assert_eq!(
        lifecycle_b
            .as_topics_first_lifecycle()
            .expect("ai2 lifecycle topic")
            .worker
            .unwrap()
            .display_name,
        "ID2"
    );

    handle_a
        .run_turn("ai1 first turn waits for supplement", None)
        .expect("ai1 should accept turn");
    handle_b
        .run_turn("ai2 first turn should finish normally", None)
        .expect("ai2 should accept turn");
    wait_for_model_request(worker_a.events(), "ai1");
    wait_for_model_request(worker_b.events(), "ai2");
    handle_a.add_user_supplement("补充：ai1 必须输出 AI1_SUPPLEMENT_OK。");

    let outcome_a = wait_for_turn_finished(worker_a.events(), "ai1");
    let outcome_b = wait_for_turn_finished(worker_b.events(), "ai2");
    assert_eq!(outcome_a.text, "AI1_SUPPLEMENT_OK");
    assert_eq!(outcome_a.stats.llm_calls, 2);
    assert_eq!(outcome_b.text, "AI2_OK");
    assert_eq!(outcome_b.stats.llm_calls, 1);

    let calls = calls.lock().unwrap().clone();
    assert!(calls.contains(&ConcurrentModelCall {
        worker: "ai1".to_string(),
        has_supplement: false,
    }));
    assert!(calls.contains(&ConcurrentModelCall {
        worker: "ai1".to_string(),
        has_supplement: true,
    }));
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.worker == "ai2" && call.has_supplement)
            .count(),
        0,
        "ai1 supplement must not leak into ai2 context"
    );

    worker_a.shutdown().unwrap();
    worker_b.shutdown().unwrap();
}

struct WorkerCountModel {
    first_call_barrier: Arc<Barrier>,
    call_no: u32,
}

impl ModelClient for WorkerCountModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.call_no += 1;
        let content = if self.call_no == 1 {
            self.first_call_barrier.wait();
            r#"{"status":"working","free_talk":"正在执行并发计数测试。","working_still_action":{"self_tool":{"type":"params"}}}"#
                    .to_string()
        } else {
            r#"{"status":"ALL_FINISHED","final_answer":"WORKER_COUNT_DONE"}"#.to_string()
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 100,
                completion_tokens: 10,
                total_tokens: 110,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

fn drain_worker_count_event(
    events: &Receiver<CoreSessionWorkerEvent>,
    label: &str,
    counts: &mut Vec<(usize, usize)>,
    finished: &mut bool,
) {
    if *finished {
        return;
    }
    match events.recv_timeout(Duration::from_millis(50)) {
        Ok(CoreSessionWorkerEvent::Topics(events)) => {
            counts.extend(
                events
                    .iter()
                    .filter_map(CoreTopicEvent::as_model_response)
                    .map(|topic| {
                        (
                            topic.global.working_worker_count,
                            topic.global.session_working_worker_count,
                        )
                    }),
            );
        }
        Ok(CoreSessionWorkerEvent::TurnFinished { outcome, .. }) => {
            assert_eq!(outcome.text, "WORKER_COUNT_DONE");
            *finished = true;
        }
        Ok(CoreSessionWorkerEvent::TurnStarted { .. })
        | Ok(CoreSessionWorkerEvent::TurnProjection(_))
        | Ok(CoreSessionWorkerEvent::ModelRequest { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponse { .. })
        | Ok(CoreSessionWorkerEvent::ModelRequestCompleted { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponseParsed { .. }) => {}
        Ok(other) => panic!("{label} unexpected event while collecting counts: {other:?}"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("{label} event channel disconnected before turn finish")
        }
    }
}

fn collect_two_worker_model_response_counts(
    events_a: &Receiver<CoreSessionWorkerEvent>,
    events_b: &Receiver<CoreSessionWorkerEvent>,
) -> Vec<(usize, usize)> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut counts = Vec::new();
    let mut finished_a = false;
    let mut finished_b = false;
    while !(finished_a && finished_b) {
        if std::time::Instant::now() >= deadline {
            panic!(
                    "timed out waiting for worker count turns; finished_a={finished_a} finished_b={finished_b} counts={counts:?}"
                );
        }
        drain_worker_count_event(events_a, "worker_count_a", &mut counts, &mut finished_a);
        drain_worker_count_event(events_b, "worker_count_b", &mut counts, &mut finished_b);
    }
    counts
}

#[test]
fn shared_worker_runtime_distinguishes_global_and_cross_session_working_counts() {
    let runtime = CoreSessionWorkerRuntime::new();
    let barrier = Arc::new(Barrier::new(2));
    let dir_a = tmp_dir("worker_count_cross_session_a");
    let dir_b = tmp_dir("worker_count_cross_session_b");
    let core_a = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_a,
    );
    let core_b = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_b,
    );

    let worker_a = CoreSessionWorker::spawn_with_runtime_model_client(
        core_a,
        test_config(),
        test_worker_config(&dir_a, "worker_count_session_a", 1),
        runtime.clone(),
        WorkerCountModel {
            first_call_barrier: Arc::clone(&barrier),
            call_no: 0,
        },
    );
    let worker_b = CoreSessionWorker::spawn_with_runtime_model_client(
        core_b,
        test_config(),
        test_worker_config(&dir_b, "worker_count_session_b", 2),
        runtime.clone(),
        WorkerCountModel {
            first_call_barrier: barrier,
            call_no: 0,
        },
    );
    let handle_a = worker_a.handle();
    let handle_b = worker_b.handle();
    let _ = worker_a
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let _ = worker_b
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();

    handle_a.run_turn("worker count a", None).unwrap();
    handle_b.run_turn("worker count b", None).unwrap();
    let all_counts = collect_two_worker_model_response_counts(worker_a.events(), worker_b.events());

    assert!(
        all_counts.contains(&(2, 1)),
        "two active workers in separate sessions must report global=2 and session=1: {all_counts:?}"
    );
    assert!(
        all_counts.iter().any(|(global, session)| *global == 1 && *session == 0),
        "a session's final response must reach session=0 while another session remains active: {all_counts:?}"
    );
    assert!(
        all_counts.contains(&(0, 0)),
        "the last final response must report no remaining workers: {all_counts:?}"
    );
    assert!(
        all_counts.iter().all(|(global, session)| session <= global),
        "session count must never exceed global count: {all_counts:?}"
    );
    assert_eq!(runtime.working_worker_count(), 0);

    worker_a.shutdown().unwrap();
    worker_b.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir_a);
    let _ = std::fs::remove_dir_all(dir_b);
}

#[test]
fn shared_worker_runtime_reports_same_session_worker_count() {
    let runtime = CoreSessionWorkerRuntime::new();
    let barrier = Arc::new(Barrier::new(2));
    let dir_a = tmp_dir("worker_count_same_session_a");
    let dir_b = tmp_dir("worker_count_same_session_b");
    let core_a = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_a,
    );
    let core_b = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir_b,
    );

    let config_a = CoreSessionWorkerConfig::new(
        CoreSessionWorkerIdentity::new_scoped(
            "worker_count_shared_session",
            "context_a",
            "worker_a",
            1,
            None,
            None,
        ),
        CoreSessionWorkerWorkspace::new(
            &dir_a,
            dir_a.join("audit").join("api_audit.json"),
            "test_worker",
            "test_machine",
        ),
    );
    let config_b = CoreSessionWorkerConfig::new(
        CoreSessionWorkerIdentity::new_scoped(
            "worker_count_shared_session",
            "context_b",
            "worker_b",
            2,
            None,
            Some("worker_a".to_string()),
        ),
        CoreSessionWorkerWorkspace::new(
            &dir_b,
            dir_b.join("audit").join("api_audit.json"),
            "test_worker",
            "test_machine",
        ),
    );

    let worker_a = CoreSessionWorker::spawn_with_runtime_model_client(
        core_a,
        test_config(),
        config_a,
        runtime.clone(),
        WorkerCountModel {
            first_call_barrier: Arc::clone(&barrier),
            call_no: 0,
        },
    );
    let worker_b = CoreSessionWorker::spawn_with_runtime_model_client(
        core_b,
        test_config(),
        config_b,
        runtime.clone(),
        WorkerCountModel {
            first_call_barrier: barrier,
            call_no: 0,
        },
    );
    let handle_a = worker_a.handle();
    let handle_b = worker_b.handle();
    let _ = worker_a
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let _ = worker_b
        .events()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();

    handle_a.run_turn("same session worker a", None).unwrap();
    handle_b.run_turn("same session worker b", None).unwrap();
    let all_counts = collect_two_worker_model_response_counts(worker_a.events(), worker_b.events());

    assert!(
        all_counts.contains(&(2, 2)),
        "two active workers in one session must report global=2 and session=2: {all_counts:?}"
    );
    assert!(
        all_counts.iter().all(|(global, session)| global == session),
        "when all active workers share one session, both counts must match: {all_counts:?}"
    );
    assert!(
        all_counts.contains(&(0, 0)),
        "the last final response must report no remaining workers: {all_counts:?}"
    );
    assert_eq!(runtime.working_worker_count(), 0);

    worker_a.shutdown().unwrap();
    worker_b.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir_a);
    let _ = std::fs::remove_dir_all(dir_b);
}

trait WorkerEventTestExt {
    fn as_topics_first_lifecycle(&self) -> Option<agent_core::CoreLifecycleTopic>;
}

impl WorkerEventTestExt for CoreSessionWorkerEvent {
    fn as_topics_first_lifecycle(&self) -> Option<agent_core::CoreLifecycleTopic> {
        match self {
            CoreSessionWorkerEvent::Topics(events) => {
                events.first().and_then(CoreTopicEvent::as_lifecycle)
            }
            _ => None,
        }
    }
}

fn wait_for_model_request(events: &Receiver<CoreSessionWorkerEvent>, label: &str) {
    loop {
        match events
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|_| panic!("{label} timed out waiting for model request"))
        {
            CoreSessionWorkerEvent::ModelRequest { round, .. } => {
                assert_eq!(round, 1, "{label} first request should be round 1");
                return;
            }
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_) => {}
            CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("{label} unexpected event before model request: {other:?}"),
        }
    }
}

fn wait_for_turn_finished(events: &Receiver<CoreSessionWorkerEvent>, label: &str) -> TurnOutcome {
    loop {
        match events
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("{label} timed out waiting for turn finish"))
        {
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => return outcome,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("{label} unexpected event while waiting finish: {other:?}"),
        }
    }
}

#[derive(Debug, Clone)]
#[cfg(unix)]
struct StressModelCall {
    worker_idx: usize,
    turn_idx: usize,
    call_no: u32,
    target_actions: usize,
    completed_actions: usize,
    has_own_supplement: bool,
    saw_cross_session_marker: bool,
}

#[cfg(unix)]
struct StressWorkerModel {
    worker_idx: usize,
    worker_count: usize,
    call_no: u32,
    first_call_barrier: Arc<Barrier>,
    calls: Arc<Mutex<Vec<StressModelCall>>>,
}

struct ProtocolTurnStressModel {
    worker_idx: usize,
    protocol: ResponseProtocolKind,
    calls: Arc<Mutex<Vec<ProtocolTurnStressCall>>>,
}

#[derive(Debug, Clone)]
struct ProtocolTurnStressCall {
    worker_idx: usize,
    protocol: ResponseProtocolKind,
    turn_idx: usize,
    has_own_supplement: bool,
    saw_cross_session_marker: bool,
}

fn protocol_turn_payload(protocol: ResponseProtocolKind, answer: &str, free_talk: &str) -> String {
    match protocol {
        ResponseProtocolKind::Json => serde_json::json!({
            "status": "ALL_FINISHED",
            "free_talk": free_talk,
            "final_answer": answer,
        })
        .to_string(),
        ResponseProtocolKind::Xml => {
            confirmed_xml_response(&format!("<ASSISTANT><free_talk>{free_talk}</free_talk><final_answer>{answer}</final_answer></ASSISTANT>"))
        }
    }
}

impl ModelClient for ProtocolTurnStressModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if should_cancel() {
            return Err("cancelled_by_user".to_string());
        }
        let turn_idx = latest_stress_turn(prompt, self.worker_idx, 10_000);
        let own_marker = format!("PROTO_SUPP_MARKER_{}_{}", self.worker_idx, turn_idx);
        let has_own_supplement = prompt.contains(&own_marker);
        let saw_cross_session_marker = (0..6)
            .filter(|idx| *idx != self.worker_idx)
            .any(|idx| prompt.contains(&format!("PROTO_SUPP_MARKER_{idx}_")));
        self.calls.lock().unwrap().push(ProtocolTurnStressCall {
            worker_idx: self.worker_idx,
            protocol: self.protocol,
            turn_idx,
            has_own_supplement,
            saw_cross_session_marker,
        });
        if turn_idx.checked_rem(10) == Some(0) && !has_own_supplement {
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(80) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let answer = if saw_cross_session_marker {
            format!("PROTO_WORKER_{}_LEAK", self.worker_idx)
        } else if has_own_supplement {
            format!(
                "PROTO_WORKER_{}_TURN_{turn_idx}_SUPPLEMENTED",
                self.worker_idx
            )
        } else {
            format!("PROTO_WORKER_{}_TURN_{turn_idx}_OK", self.worker_idx)
        };
        let content = protocol_turn_payload(
            self.protocol,
            &answer,
            &format!("worker {} turn {turn_idx} protocol stress", self.worker_idx),
        );
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content,
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: 800,
                completion_tokens: 32,
                total_tokens: 832,
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[cfg(unix)]
fn stress_marker(worker_idx: usize, turn_idx: usize, step_idx: usize) -> String {
    format!("STRESS_ACTION_DONE_W{worker_idx}_T{turn_idx}_S{step_idx}")
}

fn latest_stress_turn(prompt: &str, worker_idx: usize, turns_per_worker: usize) -> usize {
    // Parse the fixture marker once instead of rescanning a growing prompt
    // for every possible turn number on every simulated model call.
    let marker = format!("stress worker {worker_idx} turn ");
    let (_, tail) = prompt.rsplit_once(&marker).expect("missing stress input");
    let digits = tail.split(|c: char| !c.is_ascii_digit()).next().unwrap();
    let turn: usize = digits.parse().expect("invalid stress turn");
    assert!(turn < turns_per_worker, "stress turn out of range: {turn}");
    turn
}

#[cfg(unix)]
fn stress_target_actions(turn_idx: usize, long_turn_idx: usize, max_rounds: usize) -> usize {
    if turn_idx == long_turn_idx {
        max_rounds + 10
    } else {
        8
    }
}

#[cfg(unix)]
fn completed_stress_actions(
    prompt: &str,
    worker_idx: usize,
    turn_idx: usize,
    target_actions: usize,
) -> usize {
    (0..target_actions)
        .filter(|step_idx| prompt.contains(&stress_marker(worker_idx, turn_idx, *step_idx)))
        .count()
}

#[cfg(unix)]
fn stress_progress(worker_idx: usize, turn_idx: usize, step_idx: usize) -> String {
    let marker = stress_marker(worker_idx, turn_idx, step_idx);
    if step_idx == 0 {
        format!(
            "stress worker {worker_idx} turn {turn_idx} long progress {} {marker}",
            "progress_chunk_".repeat(260)
        )
    } else {
        format!("stress worker {worker_idx} turn {turn_idx} step {step_idx} {marker}")
    }
}

#[cfg(unix)]
fn stress_action_response(worker_idx: usize, turn_idx: usize, step_idx: usize) -> String {
    let marker = stress_marker(worker_idx, turn_idx, step_idx);
    let (action, args) = match step_idx % 8 {
        1 => (
            "run_bash",
            serde_json::json!({
                "cmd": format!("printf {marker}"),
                "timeout_ms": 5000,
            }),
        ),
        2 => (
            "run_bash",
            serde_json::json!({
                "cmd": format!("printf {marker}; # {}", "x".repeat(2_100)),
                "timeout_ms": 5000,
            }),
        ),
        3 => (
            "self_tool",
            serde_json::json!({
                "type": "params",
            }),
        ),
        _ => (
            "memmgr",
            serde_json::json!({
                "type": "scratch",
                "op": "write",
                "kind": "notes",
                "label": marker,
                "content": "stress marker note",
            }),
        ),
    };
    serde_json::json!({ action: args }).to_string()
}

#[cfg(unix)]
impl ModelClient for StressWorkerModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.call_no += 1;
        if self.call_no == 1 {
            self.first_call_barrier.wait();
        }
        const TURNS_PER_WORKER: usize = 30;
        const TEST_MAX_ROUNDS: usize = 12;
        const LONG_TURN_IDX: usize = TURNS_PER_WORKER - 1;
        let own_marker = format!("SUPP_MARKER_{}", self.worker_idx);
        let has_own_supplement = prompt.contains(&own_marker);
        let saw_cross_session_marker = (0..self.worker_count)
            .filter(|idx| *idx != self.worker_idx)
            .any(|idx| prompt.contains(&format!("SUPP_MARKER_{idx}")));
        let turn_idx = latest_stress_turn(prompt, self.worker_idx, TURNS_PER_WORKER);
        let target_actions = stress_target_actions(turn_idx, LONG_TURN_IDX, TEST_MAX_ROUNDS);
        let completed_actions =
            completed_stress_actions(prompt, self.worker_idx, turn_idx, target_actions);
        self.calls.lock().unwrap().push(StressModelCall {
            worker_idx: self.worker_idx,
            turn_idx,
            call_no: self.call_no,
            target_actions,
            completed_actions,
            has_own_supplement,
            saw_cross_session_marker,
        });
        if should_cancel() {
            return Err("cancelled_by_user".to_string());
        }
        if turn_idx == 1 && completed_actions == 0 && !has_own_supplement {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(120) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if completed_actions < target_actions {
            let content = format!(
                r#"{{"free_talk":{},"working_still_action":{}}}"#,
                serde_json::to_string(&stress_progress(
                    self.worker_idx,
                    turn_idx,
                    completed_actions
                ))
                .unwrap(),
                stress_action_response(self.worker_idx, turn_idx, completed_actions)
            );
            return Ok(LlmResponse {
                tool_calls: Vec::new(),
                content,
                model_name: "test-model".to_string(),
                usage: UsageStats {
                    llm_calls: 1,
                    prompt_tokens: 2_000 + completed_actions as u32 * 10,
                    completion_tokens: if completed_actions == 0 { 2_500 } else { 120 },
                    total_tokens: 2_120 + completed_actions as u32 * 10,
                    ..UsageStats::zero()
                },
                truncated: false,
            });
        }
        let answer = if saw_cross_session_marker {
            format!("WORKER_{}_LEAK", self.worker_idx)
        } else if has_own_supplement {
            format!("WORKER_{}_TURN_{turn_idx}_SUPPLEMENTED", self.worker_idx)
        } else {
            format!("WORKER_{}_TURN_{turn_idx}_OK", self.worker_idx)
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: format!(
                r#"{{"status":"ALL_FINISHED","final_answer":{}}}"#,
                serde_json::to_string(&answer).unwrap()
            ),
            model_name: "test-model".to_string(),
            usage: UsageStats {
                llm_calls: 1,
                prompt_tokens: if has_own_supplement { 1_500 } else { 1_000 },
                completion_tokens: 10,
                total_tokens: if has_own_supplement { 1_510 } else { 1_010 },
                ..UsageStats::zero()
            },
            truncated: false,
        })
    }
}

#[cfg(unix)]
#[test]
fn session_workers_stress_ui_threads_supplements_and_renames() {
    const WORKERS: usize = 5;
    const TURNS_PER_WORKER: usize = 30;
    const TEST_MAX_ROUNDS: usize = 12;
    const LONG_TURN_IDX: usize = TURNS_PER_WORKER - 1;
    let first_call_barrier = Arc::new(Barrier::new(WORKERS));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut host_threads = Vec::new();

    for worker_idx in 0..WORKERS {
        let dir = tmp_dir(&format!("stress_worker_{worker_idx}"));
        let mut core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        core.set_response_protocol(ResponseProtocolKind::Json);
        core.set_max_rounds(TEST_MAX_ROUNDS as u32);
        core.set_max_llm_input_tokens(1_000_000);
        let mut config = test_config();
        config.response_protocol = ResponseProtocolKind::Json;
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            config,
            test_worker_config(
                &dir,
                &format!("stress_session_{worker_idx}"),
                worker_idx as u32 + 1,
            ),
            StressWorkerModel {
                worker_idx,
                worker_count: WORKERS,
                call_no: 0,
                first_call_barrier: Arc::clone(&first_call_barrier),
                calls: Arc::clone(&calls),
            },
        );

        host_threads.push(thread::spawn(move || {
            let handle = worker.handle();
            let lifecycle = worker
                .events()
                .recv_timeout(Duration::from_secs(2))
                .expect("stress worker should emit lifecycle");
            assert_eq!(
                lifecycle
                    .as_topics_first_lifecycle()
                    .expect("stress lifecycle topic")
                    .worker
                    .unwrap()
                    .display_name,
                format!("ID{}", worker_idx + 1)
            );

            handle
                .rename(format!("Stress-{worker_idx}"))
                .expect("stress worker should accept rename");
            let renamed = worker
                .events()
                .recv_timeout(Duration::from_secs(2))
                .expect("stress worker should emit rename lifecycle");
            assert_eq!(
                renamed
                    .as_topics_first_lifecycle()
                    .expect("stress rename lifecycle topic")
                    .worker
                    .unwrap()
                    .display_name,
                format!("Stress-{worker_idx}")
            );

            for turn in 0..TURNS_PER_WORKER {
                let target_actions = stress_target_actions(turn, LONG_TURN_IDX, TEST_MAX_ROUNDS);
                handle
                    .run_turn(format!("stress worker {worker_idx} turn {turn}"), None)
                    .expect("stress worker should accept turn");
                wait_for_model_request(
                    worker.events(),
                    &format!("stress worker {worker_idx} turn {turn}"),
                );
                if turn == 1 {
                    handle.add_user_supplement(format!(
                        "SUPP_MARKER_{worker_idx}: use the supplemented answer."
                    ));
                }
                let outcome = wait_for_stress_turn_finished(
                    worker.events(),
                    &handle,
                    &format!("stress worker {worker_idx} turn {turn}"),
                    target_actions,
                    turn == LONG_TURN_IDX,
                );
                assert!(
                    !outcome.text.contains("LEAK"),
                    "worker {worker_idx} observed another session's supplement"
                );
                if turn >= 1 {
                    assert_eq!(
                        outcome.text,
                        format!("WORKER_{worker_idx}_TURN_{turn}_SUPPLEMENTED")
                    );
                } else {
                    assert_eq!(outcome.text, format!("WORKER_{worker_idx}_TURN_{turn}_OK"));
                }
                assert_eq!(
                    outcome.stats.tool_calls as usize, target_actions,
                    "stress worker {worker_idx} turn {turn} should execute every action"
                );
            }

            handle
                .rename(format!("Stress-{worker_idx}-done"))
                .expect("stress worker should accept final rename");
            let final_rename = worker
                .events()
                .recv_timeout(Duration::from_secs(2))
                .expect("stress worker should emit final rename lifecycle");
            assert_eq!(
                final_rename
                    .as_topics_first_lifecycle()
                    .expect("stress final lifecycle topic")
                    .worker
                    .unwrap()
                    .display_name,
                format!("Stress-{worker_idx}-done")
            );

            handle
                .request_shutdown()
                .expect("stress worker should accept shutdown");
            loop {
                match worker
                    .events()
                    .recv_timeout(Duration::from_secs(2))
                    .expect("stress worker should stop")
                {
                    CoreSessionWorkerEvent::WorkerStopped => break,
                    CoreSessionWorkerEvent::TurnProjection(_)
                    | CoreSessionWorkerEvent::Topics(_) => {}
                    other => {
                        panic!("stress worker {worker_idx} unexpected stop event: {other:?}")
                    }
                }
            }
            worker.shutdown().unwrap();
        }));
    }

    for host_thread in host_threads {
        host_thread
            .join()
            .expect("stress host driver thread should not panic");
    }

    let calls = calls.lock().unwrap().clone();
    assert_eq!(
        calls.iter().filter(|call| call.call_no == 1).count(),
        WORKERS,
        "each worker should have reached the synchronized first model call"
    );
    assert!(
        calls.iter().all(|call| !call.saw_cross_session_marker),
        "no worker prompt should include another worker's supplement marker: {calls:?}"
    );
    assert!(
        calls.iter().any(|call| {
            call.target_actions == TEST_MAX_ROUNDS + 10 && call.completed_actions >= TEST_MAX_ROUNDS
        }),
        "stress should cross configured max rounds before finishing"
    );
    assert!(
        calls.iter().filter(|call| call.has_own_supplement).count() >= WORKERS,
        "each worker should see its own supplement during the supplemented turn"
    );
    for worker_idx in 0..WORKERS {
        assert!(
            calls.iter().any(|call| call.worker_idx == worker_idx),
            "missing calls for stress worker {worker_idx}"
        );
        for turn_idx in 0..TURNS_PER_WORKER {
            let target_actions = stress_target_actions(turn_idx, LONG_TURN_IDX, TEST_MAX_ROUNDS);
            assert!(
                calls.iter().any(|call| {
                    call.worker_idx == worker_idx
                        && call.turn_idx == turn_idx
                        && call.completed_actions == target_actions
                }),
                "missing completed stress call for worker {worker_idx} turn {turn_idx}"
            );
        }
    }
}

#[test]
#[ignore = "dedicated high-pressure worker test: 6 workers, >1000 turns, protocol-compliant payloads"]
fn session_workers_protocol_payload_stress_exceeds_1000_turns() {
    const WORKERS: usize = 6;
    const TURNS_PER_WORKER: usize = 167;
    const TOTAL_TURNS: usize = WORKERS * TURNS_PER_WORKER;
    let total_turns = WORKERS * TURNS_PER_WORKER;
    assert!(total_turns > 1000);

    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut host_threads = Vec::new();
    let started = Instant::now();

    for worker_idx in 0..WORKERS {
        let protocol = match worker_idx % 3 {
            0 => ResponseProtocolKind::Json,
            1 => ResponseProtocolKind::Json,
            _ => ResponseProtocolKind::Xml,
        };
        let dir = tmp_dir(&format!("protocol_turn_stress_worker_{worker_idx}"));
        let mut core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        core.set_response_protocol(protocol);
        core.set_max_rounds(50);
        core.set_max_llm_input_tokens(1_000_000);
        let mut config = test_config();
        config.response_protocol = protocol;
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            config,
            test_worker_config(
                &dir,
                &format!("protocol_stress_session_{worker_idx}"),
                worker_idx as u32 + 1,
            ),
            ProtocolTurnStressModel {
                worker_idx,
                protocol,
                calls: Arc::clone(&calls),
            },
        );

        host_threads.push(thread::spawn(move || {
            let handle = worker.handle();
            let _lifecycle = worker
                .events()
                .recv_timeout(Duration::from_secs(2))
                .expect("protocol stress worker should emit lifecycle");
            let mut response_topics = 0usize;
            let mut final_zero_worker_topics = 0usize;
            let mut supplemented_turns = 0usize;
            for turn in 0..TURNS_PER_WORKER {
                let input = format!("stress worker {worker_idx} turn {turn}");
                handle
                    .run_turn(input, None)
                    .expect("protocol stress worker should accept turn");
                if turn % 10 == 0 {
                    supplemented_turns += 1;
                    handle.add_user_supplement(format!(
                        "PROTO_SUPP_MARKER_{worker_idx}_{turn}: supplement for turn {turn}"
                    ));
                }
                let mut started = false;
                loop {
                    match worker
                        .events()
                        .recv_timeout(Duration::from_secs(5))
                        .expect("protocol stress turn should finish")
                    {
                        CoreSessionWorkerEvent::TurnStarted {
                            command_id: None, ..
                        } => {
                            assert!(
                                !started,
                                "duplicate start for worker {worker_idx} turn {turn}"
                            );
                            started = true;
                        }
                        CoreSessionWorkerEvent::TurnProjection(_) => {}
                        CoreSessionWorkerEvent::Topics(events) => {
                            for event in events {
                                if let Some(response) = event.as_model_response() {
                                    response_topics += 1;
                                    if response.global.working_worker_count == 0 {
                                        final_zero_worker_topics += 1;
                                    }
                                }
                            }
                        }
                        CoreSessionWorkerEvent::TurnFinished { outcome, .. } => {
                            assert!(
                                started,
                                "worker {worker_idx} finished turn {turn} before start"
                            );
                            let expected = if turn % 10 == 0 {
                                format!("PROTO_WORKER_{worker_idx}_TURN_{turn}_SUPPLEMENTED")
                            } else {
                                format!("PROTO_WORKER_{worker_idx}_TURN_{turn}_OK")
                            };
                            assert_eq!(outcome.text, expected);
                            break;
                        }
                        CoreSessionWorkerEvent::ModelRequest { .. }
                        | CoreSessionWorkerEvent::ModelResponse { .. }
                        | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
                        | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
                        other => panic!(
                            "protocol stress worker {worker_idx} unexpected event: {other:?}"
                        ),
                    }
                }
            }
            handle.request_shutdown().unwrap();
            loop {
                match worker
                    .events()
                    .recv_timeout(Duration::from_secs(5))
                    .expect("protocol stress worker should stop")
                {
                    CoreSessionWorkerEvent::WorkerStopped => break,
                    CoreSessionWorkerEvent::TurnProjection(_)
                    | CoreSessionWorkerEvent::Topics(_)
                    | CoreSessionWorkerEvent::ModelRequest { .. }
                    | CoreSessionWorkerEvent::ModelResponse { .. }
                    | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
                    | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
                    other => panic!(
                        "protocol stress worker {worker_idx} unexpected stop event: {other:?}"
                    ),
                }
            }
            worker.shutdown().unwrap();
            (
                response_topics,
                final_zero_worker_topics,
                supplemented_turns,
            )
        }));
    }

    let mut response_topics = 0usize;
    let mut final_zero_worker_topics = 0usize;
    let mut supplemented_turns = 0usize;
    for host_thread in host_threads {
        let (worker_responses, worker_zero_topics, worker_supplements) = host_thread
            .join()
            .expect("protocol stress host thread should not panic");
        response_topics += worker_responses;
        final_zero_worker_topics += worker_zero_topics;
        supplemented_turns += worker_supplements;
    }

    let calls = calls.lock().unwrap().clone();
    assert!(
        calls.len() >= TOTAL_TURNS,
        "supplemented turns may add follow-up model calls"
    );
    assert_eq!(response_topics, TOTAL_TURNS);
    assert!(
        final_zero_worker_topics >= 1,
        "the final model response topic should tell UI no worker remains active"
    );
    assert!(
        calls.iter().all(|call| !call.saw_cross_session_marker),
        "no worker prompt should include another worker's supplement marker"
    );
    assert_eq!(
        calls.iter().filter(|call| call.has_own_supplement).count(),
        supplemented_turns
    );
    for protocol in [
        ResponseProtocolKind::Json,
        ResponseProtocolKind::Json,
        ResponseProtocolKind::Xml,
    ] {
        assert!(
            calls.iter().any(|call| call.protocol == protocol),
            "protocol stress should include {protocol:?}"
        );
    }
    for worker_idx in 0..WORKERS {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.worker_idx == worker_idx)
                .count(),
            TURNS_PER_WORKER
        );
        assert!(
            calls
                .iter()
                .any(|call| call.worker_idx == worker_idx && call.turn_idx == TURNS_PER_WORKER - 1),
            "worker {worker_idx} should complete the final turn"
        );
    }

    let elapsed = started.elapsed();
    assert!(
            elapsed < Duration::from_secs(180),
            "dedicated worker stress should finish without deadlock or unbounded growth; elapsed={elapsed:?}"
        );
}

#[cfg(unix)]
fn wait_for_stress_turn_finished(
    events: &Receiver<CoreSessionWorkerEvent>,
    handle: &CoreSessionWorkerHandle,
    label: &str,
    expected_tool_calls: usize,
    expect_round_limit: bool,
) -> TurnOutcome {
    let mut model_requests = 1usize;
    let mut model_responses = 0usize;
    let mut long_progress_seen = false;
    let mut round_limit_requests = 0usize;
    loop {
        match events
            .recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("{label} timed out waiting for turn finish"))
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => {
                model_requests += 1;
            }
            CoreSessionWorkerEvent::ModelResponse { .. } => {
                model_responses += 1;
            }
            CoreSessionWorkerEvent::Topics(events) => {
                for event in events {
                    if let Some(response) = event.as_model_response() {
                        if response.free_talk.len() > 2_000 {
                            long_progress_seen = true;
                        }
                    }
                    if event.is_blocking_request() {
                        let request = event
                            .as_host_decision_request()
                            .expect("blocking topic should decode as host decision request");
                        if request.kind == "round_limit_continue" {
                            round_limit_requests += 1;
                        }
                        let reply = TopicReply::for_decision_request(&event, HostDecision::Accept)
                            .expect("blocking topic should build accept reply");
                        handle.reply_to_request(reply).unwrap();
                    }
                }
            }
            CoreSessionWorkerEvent::TurnFinished { outcome, .. } => {
                assert!(
                    long_progress_seen,
                    "{label} should surface at least one long progress topic"
                );
                assert_eq!(
                    outcome.stats.tool_calls as usize, expected_tool_calls,
                    "{label} tool call count mismatch"
                );
                assert!(
                    model_requests > expected_tool_calls,
                    "{label} should request the model for each action plus final answer"
                );
                assert!(
                    model_responses > expected_tool_calls,
                    "{label} should receive the model for each action plus final answer"
                );
                if expect_round_limit {
                    assert!(
                        round_limit_requests >= 1,
                        "{label} should request round-limit continuation"
                    );
                } else {
                    assert_eq!(
                        round_limit_requests, 0,
                        "{label} should not hit round-limit continuation"
                    );
                }
                return outcome;
            }
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("{label} unexpected worker event: {other:?}"),
        }
    }
}

#[test]
fn model_tool_result_budget_hot_update_consumes_newest_and_preserves_other_updates() {
    let (mut ui, _mailbox, _manual_flag) = manual_compact_ui("tool_result_budget_selective");
    {
        let mut updates = ui.pending_runtime_updates.lock().unwrap();
        updates.push(PendingRuntimeUpdate::Config {
            field: agent_core::RuntimeConfigField::Model,
            value: "next-model".to_string(),
        });
        updates.push(PendingRuntimeUpdate::ModelToolResultBytes(20 * 1024));
        updates.push(PendingRuntimeUpdate::MaxRounds(9));
        updates.push(PendingRuntimeUpdate::ModelToolResultBytes(8 * 1024));
    }

    assert_eq!(
        ui.take_model_tool_result_bytes_update(),
        Some(8 * 1024),
        "the newest pending budget must win"
    );
    let updates = ui.pending_runtime_updates.lock().unwrap();
    assert_eq!(updates.len(), 2, "only budget updates should be consumed");
    assert!(matches!(
        &updates[0],
        PendingRuntimeUpdate::Config {
            field: agent_core::RuntimeConfigField::Model,
            value,
        } if value == "next-model"
    ));
    assert!(matches!(updates[1], PendingRuntimeUpdate::MaxRounds(9)));
}

#[test]
fn model_tool_result_budget_changed_during_model_call_applies_to_that_responses_tool_result() {
    use std::sync::mpsc;

    struct BlockingReadfileModel {
        read_path: String,
        prompts: Arc<Mutex<Vec<String>>>,
        first_call_entered: mpsc::Sender<()>,
        release_first_call: mpsc::Receiver<()>,
        calls: usize,
    }

    impl ModelClient for BlockingReadfileModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            self.calls += 1;
            let content = if self.calls == 1 {
                self.first_call_entered.send(()).unwrap();
                self.release_first_call
                    .recv_timeout(Duration::from_secs(5))
                    .expect("test should release the blocked model request");
                serde_json::json!({
                    "status": "working",
                    "working_still_action": {
                        "readfile": {
                            "path": self.read_path
                        }
                    }
                })
                .to_string()
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string()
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

    let dir = tmp_dir("tool_result_budget_update_during_model_call");
    let large_file = dir.join("large.txt");
    std::fs::write(&large_file, "0123456789abcdef".repeat(1536)).unwrap();
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);

    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (first_call_entered_tx, first_call_entered_rx) = mpsc::channel();
    let (release_first_call_tx, release_first_call_rx) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "tool_result_budget_update_during_model_call", 1),
        BlockingReadfileModel {
            read_path: large_file.to_string_lossy().into_owned(),
            prompts: Arc::clone(&prompts),
            first_call_entered: first_call_entered_tx,
            release_first_call: release_first_call_rx,
            calls: 0,
        },
    );
    let handle = worker.handle();
    handle.run_turn("read the file", None).unwrap();
    first_call_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first model request should be in flight");
    handle
        .update_model_tool_result_bytes(8 * 1024)
        .expect("budget update should enqueue while the model request is active");
    release_first_call_tx.send(()).unwrap();

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let prompts = prompts.lock().unwrap();
    assert_eq!(
        prompts.len(),
        2,
        "tool result should trigger a second request"
    );
    assert!(
        !prompts[1].contains("User changes some runtime config"),
        "a display-only tool-result budget update must not create a model round"
    );
    let envelope_line = prompts[1]
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("{\"action_result\":"))
        .expect("second prompt should contain the structured readfile result");
    assert!(
        envelope_line.len() <= 8 * 1024,
        "hot-updated 8K budget must bound the complete envelope, got {} bytes",
        envelope_line.len()
    );
    let envelope: serde_json::Value =
        serde_json::from_str(envelope_line).expect("bounded envelope must remain valid JSON");
    assert_eq!(
        envelope["action_result"]["runtime_metadata"]["status"],
        "completed"
    );
    assert!(
        envelope["action_result"]["runtime_metadata"]["truncation"].is_object(),
        "the 24K read must report truncation under the 8K envelope budget"
    );

    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn model_tool_result_budget_updated_while_idle_applies_without_model_notice() {
    struct ReadfileThenFinalModel {
        read_path: String,
        prompts: Arc<Mutex<Vec<String>>>,
        calls: usize,
    }

    impl ModelClient for ReadfileThenFinalModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            self.calls += 1;
            let content = if self.calls == 1 {
                serde_json::json!({
                    "status": "working",
                    "working_still_action": {
                        "readfile": { "path": self.read_path }
                    }
                })
                .to_string()
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string()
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

    let dir = tmp_dir("idle_tool_result_budget_update");
    let large_file = dir.join("large.txt");
    std::fs::write(&large_file, "0123456789abcdef".repeat(1536)).unwrap();
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);

    let prompts = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "idle_tool_result_budget_update", 1),
        ReadfileThenFinalModel {
            read_path: large_file.to_string_lossy().into_owned(),
            prompts: Arc::clone(&prompts),
            calls: 0,
        },
    );
    let handle = worker.handle();
    handle
        .update_model_tool_result_bytes(8 * 1024)
        .expect("idle budget update should enqueue");
    handle.run_turn("read the file", None).unwrap();

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| !prompt.contains("User changes some runtime config")),
        "a display-only budget update must stay out of model-visible runtime notices"
    );
    let envelope_line = prompts[1]
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("{\"action_result\":"))
        .expect("second prompt should contain the structured readfile result");
    assert!(envelope_line.len() <= 8 * 1024);
    let envelope: serde_json::Value = serde_json::from_str(envelope_line).unwrap();
    assert_eq!(
        envelope["action_result"]["runtime_metadata"]["status"],
        "completed"
    );
    assert!(envelope["action_result"]["runtime_metadata"]["truncation"].is_object());

    worker.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn model_tool_result_budget_runtime_update_reaches_core_and_rejects_invalid_values() {
    let dir = tmp_dir("model_tool_result_budget_runtime_update");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let mut config = test_config();
    assert_eq!(core.model_tool_result_bytes(), 16 * 1024);

    apply_worker_runtime_update(
        &mut core,
        &mut config,
        PendingRuntimeUpdate::ModelToolResultBytes(8 * 1024),
    );
    assert_eq!(core.model_tool_result_bytes(), 8 * 1024);

    assert_eq!(
        agent_core::validate_model_tool_result_bytes(12 * 1024).unwrap_err(),
        "model_tool_result_bytes_invalid"
    );
}

#[test]
fn context_compress_threshold_runtime_update_reaches_core_and_rejects_invalid_values() {
    let dir = tmp_dir("context_compress_threshold_runtime_update");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let mut config = test_config();
    assert_eq!(core.context_compress_threshold_percent(), 90);

    apply_worker_runtime_update(
        &mut core,
        &mut config,
        PendingRuntimeUpdate::ContextCompressThresholdPercent(80),
    );
    assert_eq!(core.context_compress_threshold_percent(), 80);

    assert_eq!(
        agent_core::validate_context_compress_threshold_percent(89).unwrap_err(),
        "context_compress_threshold_percent_invalid"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn context_compress_threshold_update_rechecks_existing_context_before_next_model_request() {
    use std::sync::mpsc;

    struct BlockingThresholdModel {
        prompts: Arc<Mutex<Vec<String>>>,
        first_call_entered: mpsc::Sender<()>,
        release_first_call: mpsc::Receiver<()>,
        calls: usize,
    }

    impl ModelClient for BlockingThresholdModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            self.calls += 1;
            match self.calls {
                1 => {
                    self.first_call_entered.send(()).unwrap();
                    self.release_first_call
                        .recv_timeout(Duration::from_secs(5))
                        .expect("test should release the first model request");
                    Ok(LlmResponse {
                        tool_calls: Vec::new(),
                        content:
                            r#"{"status":"working","working_still_action":{"self_tool":{"type":"params"}}}"#
                                .to_string(),
                        model_name: config.model.clone(),
                        usage: UsageStats {
                            llm_calls: 1,
                            prompt_tokens: 85_000,
                            completion_tokens: 10,
                            total_tokens: 85_010,
                            ..UsageStats::zero()
                        },
                        truncated: false,
                    })
                }
                2 => Ok(LlmResponse {
                    tool_calls: Vec::new(),
                    content: serde_json::json!({
                        "context_compress": {
                            "summary": "retain the active threshold-update test state"
                        }
                    })
                    .to_string(),
                    model_name: config.model.clone(),
                    usage: UsageStats::zero(),
                    truncated: false,
                }),
                _ => Ok(LlmResponse {
                    tool_calls: Vec::new(),
                    content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                    model_name: config.model.clone(),
                    usage: UsageStats::zero(),
                    truncated: false,
                }),
            }
        }
    }

    let dir = tmp_dir("active_turn_context_compress_threshold_update");
    let mut core = AgentCore::new(
        "You are Timem. {{ response_protocol }} {{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_max_llm_input_tokens(100_000);
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (first_call_entered_tx, first_call_entered_rx) = mpsc::channel();
    let (release_first_call_tx, release_first_call_rx) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "active_turn_context_compress_threshold_update", 1),
        BlockingThresholdModel {
            prompts: Arc::clone(&prompts),
            first_call_entered: first_call_entered_tx,
            release_first_call: release_first_call_rx,
            calls: 0,
        },
    );
    let handle = worker.handle();

    handle.run_turn("hello", None).expect("turn should start");
    first_call_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first model request should start");
    handle
        .update_context_compress_threshold_percent(80)
        .expect("active-turn threshold update should succeed");
    release_first_call_tx
        .send(())
        .expect("first model request should be released");

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let prompts = prompts.lock().unwrap();
    assert!(
        prompts.len() >= 3,
        "compression should be followed by completion"
    );
    assert!(
        !prompts[0].contains("[Context WARN]"),
        "85% usage must remain below the original 90% threshold"
    );
    assert!(
        prompts[1].contains("[Context WARN]")
            && !prompts[1].contains("[BEGIN THRESHOLD COMPRESSION GUIDANCE]"),
        "lowering the threshold to 80% must re-evaluate existing 85% context before the next request without injecting a second compression policy: {}",
        prompts[1]
    );

    worker.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn skill_search_guide_is_stable_across_an_active_turn() {
    struct PromptCapturingModel {
        captured: Arc<Mutex<Vec<String>>>,
        calls: usize,
    }

    impl ModelClient for PromptCapturingModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.captured.lock().unwrap().push(prompt.to_string());
            self.calls += 1;
            let content = if self.calls <= 2 {
                r#"{"status":"working","working_still_action":{"self_tool":{"type":"params"}}}"#
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#
            };
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: content.to_string(),
                model_name: config.model.clone(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("active_turn_skill_search_guide");
    let core = AgentCore::new_with_interface_preferences(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
        InterfacePreferences::markdown(),
    );
    let captured = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "active_turn_skill_search_guide", 1),
        PromptCapturingModel {
            captured: Arc::clone(&captured),
            calls: 0,
        },
    );
    let handle = worker.handle();

    handle.run_turn("hello", None).expect("turn should start");
    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let captured = captured.lock().unwrap();
    assert_eq!(
        captured.len(),
        3,
        "test model should receive three requests"
    );
    for prompt in captured.iter() {
        assert_eq!(prompt.matches("enabled skill's scope").count(), 1);
        assert!(!prompt.contains("## Capability exploration"));
    }

    worker.shutdown().unwrap();
}

#[test]
fn update_runtime_config_applies_before_next_model_request_of_active_turn() {
    use agent_core::RuntimeConfigField;
    use std::sync::mpsc;

    struct BlockingConfigCapturingModel {
        captured: Arc<Mutex<Vec<ModelServiceConfig>>>,
        first_call_entered: mpsc::Sender<()>,
        release_first_call: mpsc::Receiver<()>,
        calls: usize,
    }

    impl ModelClient for BlockingConfigCapturingModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            _prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.captured.lock().unwrap().push(config.clone());
            self.calls += 1;
            if self.calls == 1 {
                self.first_call_entered.send(()).unwrap();
                self.release_first_call
                    .recv_timeout(Duration::from_secs(5))
                    .expect("test should release the first model request");
                return Ok(LlmResponse {
        tool_calls: Vec::new(),
                    content: r#"{"status":"working","working_still_action":{"self_tool":{"type":"params"}}}"#
                        .to_string(),
                    model_name: config.model.clone(),
                    usage: UsageStats::zero(),
                    truncated: false,
                });
            }
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                model_name: config.model.clone(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("active_turn_runtime_config_update");
    let core = AgentCore::new(
        "You are Timem. {{ response_protocol }} {{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let captured = Arc::new(Mutex::new(Vec::new()));
    let (first_call_entered_tx, first_call_entered_rx) = mpsc::channel();
    let (release_first_call_tx, release_first_call_rx) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "active_turn_runtime_config_update", 1),
        BlockingConfigCapturingModel {
            captured: Arc::clone(&captured),
            first_call_entered: first_call_entered_tx,
            release_first_call: release_first_call_rx,
            calls: 0,
        },
    );
    let handle = worker.handle();

    match worker.events().recv_timeout(Duration::from_secs(2)) {
        Ok(CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_)) => {}
        Ok(CoreSessionWorkerEvent::ModelRequestCompleted { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponseParsed { .. }) => {}
        other => panic!("expected lifecycle topics, got: {other:?}"),
    }

    handle.run_turn("hello", None).expect("turn should start");
    first_call_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first model request should start");

    handle
        .update_runtime_config(RuntimeConfigField::Model, "hot-model".to_string())
        .expect("active-turn model update should succeed");
    handle
        .update_runtime_config(RuntimeConfigField::MaxOutput, "16000".to_string())
        .expect("active-turn output update should succeed");
    release_first_call_tx
        .send(())
        .expect("first model request should be released");

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let captured = captured.lock().unwrap();
    assert!(
        captured.len() >= 2,
        "the active turn should make another model request after the update"
    );
    assert_ne!(captured[0].model, "hot-model");
    assert_ne!(captured[0].max_llm_output_tokens, 16_000);
    assert!(
        captured[1..]
            .iter()
            .all(|config| config.model == "hot-model"),
        "every model request after the in-flight request should use the updated model"
    );
    assert!(
        captured[1..]
            .iter()
            .all(|config| config.max_llm_output_tokens == 16_000),
        "every model request after the in-flight request should use the updated output limit"
    );

    worker.shutdown().unwrap();
}

#[test]
fn update_runtime_config_changes_worker_model_service_config() {
    use agent_core::RuntimeConfigField;

    struct ConfigCapturingModel {
        captured_config: Arc<Mutex<Option<ModelServiceConfig>>>,
        captured_prompt: Arc<Mutex<String>>,
        calls: usize,
    }
    impl ModelClient for ConfigCapturingModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            *self.captured_config.lock().unwrap() = Some(config.clone());
            *self.captured_prompt.lock().unwrap() = prompt.to_string();
            self.calls += 1;
            if self.calls == 1 {
                return Ok(LlmResponse {
        tool_calls: Vec::new(),
                    content: r#"{"status":"working","working_still_action":{"self_tool":{"type":"params"}}}"#
                    .to_string(),
                    model_name: config.model.clone(),
                    usage: UsageStats::zero(),
                    truncated: false,
                });
            }
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                model_name: config.model.clone(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("update_runtime_config");
    let core = AgentCore::new(
        "You are Timem.
{{ response_protocol }}
{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let captured = Arc::new(Mutex::new(None));
    let captured_prompt = Arc::new(Mutex::new(String::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "update_runtime_config_test", 1),
        ConfigCapturingModel {
            captured_config: Arc::clone(&captured),
            captured_prompt: Arc::clone(&captured_prompt),
            calls: 0,
        },
    );
    let handle = worker.handle();

    // Wait for lifecycle event
    match worker.events().recv_timeout(Duration::from_secs(2)) {
        Ok(CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_)) => {}
        Ok(CoreSessionWorkerEvent::ModelRequestCompleted { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponseParsed { .. }) => {}
        other => panic!("expected lifecycle topics, got: {other:?}"),
    }

    // Send runtime config updates before running a turn
    handle
        .update_runtime_config(RuntimeConfigField::Model, "updated-model".to_string())
        .expect("update_runtime_config Model should succeed");
    handle
        .update_runtime_config(RuntimeConfigField::MaxOutput, "16000".to_string())
        .expect("update_runtime_config MaxOutput should succeed");
    handle
        .update_runtime_config(RuntimeConfigField::BaseUrl, "http://new-url/v1".to_string())
        .expect("update_runtime_config BaseUrl should succeed");
    handle
        .update_api_key("updated-secret".to_string())
        .expect("update_api_key should succeed");

    // Run a turn so the model client can capture the updated config
    handle
        .run_turn("hello", None)
        .expect("run_turn should succeed");

    // Drain events until TurnFinished
    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => continue,
            Err(_) => panic!("timed out waiting for turn finish"),
        }
    }

    // Verify the config was updated
    let config = captured
        .lock()
        .unwrap()
        .clone()
        .expect("model should have been called");
    assert_eq!(config.model, "updated-model");
    assert_eq!(config.max_llm_output_tokens, 16_000);
    assert_eq!(config.base_url, "http://new-url/v1");
    assert_eq!(config.api_key, "updated-secret");
    let prompt = captured_prompt.lock().unwrap();
    assert_eq!(
        prompt
            .matches("User changes some runtime config, retrieve again when you need it.")
            .count(),
        1
    );
    assert!(prompt.contains(r#"model: \"updated-model\""#));
    assert!(prompt.contains(r#"base_url: \"http://new-url/v1\""#));
    assert!(prompt.contains(r#"max_llm_output_tokens: \"16000\""#));
    assert!(!prompt.contains("updated-secret"));

    let _ = worker.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replace_model_service_config_applies_one_complete_snapshot() {
    struct ConfigCapturingModel {
        captured: Arc<Mutex<Vec<(ModelServiceConfig, String)>>>,
        calls: usize,
    }

    impl ModelClient for ConfigCapturingModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.captured
                .lock()
                .unwrap()
                .push((config.clone(), prompt.to_string()));
            self.calls += 1;
            let content = if self.calls == 1 {
                r#"{"status":"working","working_still_action":{"self_tool":{"type":"params"}}}"#
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#
            };
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: content.to_string(),
                model_name: config.model.clone(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("replace_model_service_config");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let captured = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "replace_model_service_config_test", 1),
        ConfigCapturingModel {
            captured: Arc::clone(&captured),
            calls: 0,
        },
    );
    let handle = worker.handle();

    match worker.events().recv_timeout(Duration::from_secs(2)) {
        Ok(CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_)) => {}
        Ok(CoreSessionWorkerEvent::ModelRequestCompleted { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponseParsed { .. }) => {}
        other => panic!("expected lifecycle topics, got: {other:?}"),
    }

    let mut replacement = test_config();
    replacement.model = "replacement-model".to_string();
    replacement.base_url = "https://replacement.example.test/v1".to_string();
    replacement.api_key = "replacement-secret".to_string();
    replacement.http_headers = BTreeMap::from([
        (
            "Authorization".to_string(),
            "Bearer header-secret".to_string(),
        ),
        ("X-Tenant".to_string(), "tenant-a".to_string()),
    ]);
    replacement.request_fields = BTreeMap::from([
        ("service_tier".to_string(), serde_json::json!("priority")),
        ("seed".to_string(), serde_json::json!(7)),
    ]);
    replacement.timeout_secs = 42;
    replacement.max_llm_output_tokens = 16_000;
    replacement.max_llm_input_tokens = 64_000;
    replacement.openai_compatible.reasoning_effort = Some("high".to_string());
    replacement.openai_compatible.stream = true;
    replacement.http_transport = agent_core::ModelHttpTransportOptions {
        allow_cross_origin_redirects: true,
        private_ca_pem: Some("private-ca-secret".to_string()),
    };

    handle
        .replace_model_service_config(replacement.clone())
        .expect("complete model-service config replacement should succeed");
    handle.run_turn("hello", None).expect("turn should start");

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(error) => panic!("timed out waiting for turn finish: {error}"),
        }
    }

    let captured = captured.lock().unwrap();
    assert!(captured.len() >= 2);
    assert!(captured.iter().all(|(config, _)| config == &replacement));
    let prompts = captured
        .iter()
        .map(|(_, prompt)| prompt.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(prompts.contains("replacement-model"));
    assert!(prompts.contains("https://replacement.example.test/v1"));
    assert!(prompts.contains("64000"));
    assert!(prompts.contains("16000"));
    assert!(prompts.contains("high"));
    assert!(!prompts.contains("replacement-secret"));
    assert!(!prompts.contains("header-secret"));
    assert!(!prompts.contains("private-ca-secret"));

    worker.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn model_route_commit_coalesces_and_rejection_preserves_latest_snapshot() {
    use std::sync::mpsc;
    struct HeldModel {
        calls: mpsc::Sender<String>,
        release: mpsc::Receiver<()>,
        first: bool,
    }
    impl ModelClient for HeldModel {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            _prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.calls.send(config.model.clone()).unwrap();
            if std::mem::take(&mut self.first) {
                self.release.recv_timeout(Duration::from_secs(5)).unwrap();
                return Err("model_http_429: synthetic quota".to_string());
            }
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                model_name: config.model.clone(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }
    let dir = tmp_dir("model_route_commit_coalesces");
    let route = |id: &str| {
        let mut config = test_config();
        config.model = id.to_string();
        config.interaction.model_endpoint_id = Some(id.to_string());
        config
    };
    let (calls, seen) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let worker = CoreSessionWorker::spawn_with_model_client(
        AgentCore::new(
            "test",
            CoreProfile {
                model: "A".to_string(),
            },
            &dir,
        ),
        route("A"),
        test_worker_config(&dir, "model_route_commit", 1),
        HeldModel {
            calls,
            release: held,
            first: true,
        },
    );
    let handle = worker.handle();
    handle.run_turn("continue this Turn", None).unwrap();
    assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), "A");
    let publish = |id, allow| {
        CoreSessionWorkerHandle::publish_model_service_route_after(
            std::slice::from_ref(&handle),
            route("A"),
            vec![route(id)],
            || {
                if allow {
                    Ok(())
                } else {
                    Err("fixture_rejected_save".to_string())
                }
            },
        )
    };
    publish("superseded", true).unwrap();
    publish("latest", true).unwrap();
    assert_eq!(
        publish("rejected", false),
        Err("fixture_rejected_save".to_string())
    );
    release.send(()).unwrap();
    assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), "latest");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { outcome, .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
        {
            assert_eq!(outcome.text, "Done");
            break;
        }
    }
    assert!(seen.try_recv().is_err());
    worker.shutdown().unwrap();
    assert_eq!(
        publish("not-deliverable", true),
        Err("core_session_worker_stopped".to_string())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn update_runtime_config_max_input_also_updates_core() {
    use agent_core::RuntimeConfigField;

    struct MaxInputCapturingModel {
        captured_prompt_len: Arc<Mutex<usize>>,
    }
    impl ModelClient for MaxInputCapturingModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            *self.captured_prompt_len.lock().unwrap() = prompt.len();
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                model_name: "test".to_string(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("update_runtime_config_max_input");
    let core = AgentCore::new(
        "You are Timem.
{{ response_protocol }}
{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let captured_len = Arc::new(Mutex::new(0usize));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "update_max_input_test", 1),
        MaxInputCapturingModel {
            captured_prompt_len: Arc::clone(&captured_len),
        },
    );
    let handle = worker.handle();

    // Wait for lifecycle event
    match worker.events().recv_timeout(Duration::from_secs(2)) {
        Ok(CoreSessionWorkerEvent::TurnProjection(_) | CoreSessionWorkerEvent::Topics(_)) => {}
        Ok(CoreSessionWorkerEvent::ModelRequestCompleted { .. })
        | Ok(CoreSessionWorkerEvent::ModelResponseParsed { .. }) => {}
        other => panic!("expected lifecycle topics, got: {other:?}"),
    }

    // Update max_input to a small value
    handle
        .update_runtime_config(RuntimeConfigField::MaxInput, "5000".to_string())
        .expect("update_runtime_config MaxInput should succeed");

    // Run a turn
    handle
        .run_turn("hello", None)
        .expect("run_turn should succeed");

    // Drain events until TurnFinished
    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => continue,
            Err(_) => panic!("timed out waiting for turn finish"),
        }
    }

    // The model was called - we just verify the command didn't crash
    assert!(
        *captured_len.lock().unwrap() > 0,
        "model should have been called with a prompt"
    );

    let _ = worker.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn queued_mcp_update_is_applied_before_the_next_user_turn_prompt() {
    struct PromptCapturingModel {
        prompt: Arc<Mutex<String>>,
    }

    impl ModelClient for PromptCapturingModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            *self.prompt.lock().unwrap() = prompt.to_string();
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"Done"}"#.to_string(),
                model_name: "test".to_string(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("mcp_update_before_turn");
    let core = AgentCore::new(
        "You are Timem.\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let captured = Arc::new(Mutex::new(String::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "mcp_update_before_turn", 0),
        PromptCapturingModel {
            prompt: Arc::clone(&captured),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should initialize");

    handle
        .update_mcp(
            agent_core::capability::CapabilityRegistry::builtin(),
            agent_core::mcp::McpRuntime::default(),
            Vec::new(),
            vec![agent_core::mcp::McpTool {
                server_id: "demo".to_string(),
                server_name: "Demo".to_string(),
                name: "echo".to_string(),
                action_name: "mcp_demo__echo".to_string(),
                description: "Echo input".to_string(),
                input_schema: serde_json::json!({ "type": "object", "properties": {} }),
            }],
        )
        .unwrap();
    handle.run_turn("Use the new capability.", None).unwrap();

    loop {
        match worker.events().recv_timeout(Duration::from_secs(5)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for MCP prompt turn"),
        }
    }
    let prompt = captured.lock().unwrap().clone();
    assert!(prompt.contains("mcp_demo__echo"));
    let dynamic_heading = prompt
        .find("## Current MCP Capabilities")
        .expect("current MCP capabilities should be rendered for the request");
    let static_end = prompt
        .find("[END SYSTEM PROMPT]")
        .or_else(|| prompt.find("</Timem System Prompt>"))
        .expect("static prompt boundary");
    assert!(static_end < dynamic_heading);
    assert!(!prompt[..static_end].contains("mcp_demo__echo"));
    assert!(prompt.contains("MCP update: newly available actions: mcp_demo__echo."));
    assert!(prompt.contains("## USER\n\n[User input time:"));
    assert!(prompt.contains(" UTC]\n\nUse the new capability."));

    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn live_mcp_next_request_can_invoke_and_then_remove_tools_in_both_modes() {
    use agent_core::capability::CapabilityRegistry;
    use agent_core::mcp::{McpRuntime, McpServerConfig, McpTransportConfig};
    use agent_core::{ModelInteractionRequest, NativeToolCall, ToolCallMode};
    use serde_json::json;

    const TOOL: &str = "mcp_fixture__echo";
    const MARKER: &str = "LIVE_MCP_RESULT_31";
    const INSTRUCTIONS: &str = "LIVE_MCP_INSTRUCTIONS_31";
    struct GatedModel {
        requests: Sender<ModelInteractionRequest>,
        responses: Receiver<LlmResponse>,
    }
    impl ModelClient for GatedModel {
        fn call_model(
            &mut self,
            _: &ModelServiceConfig,
            _: &str,
            _: &std::path::Path,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            unreachable!("verify the actual model request")
        }
        fn call_model_interaction(
            &mut self,
            _: &ModelServiceConfig,
            request: &ModelInteractionRequest,
            _: &std::path::Path,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.requests
                .send(request.clone())
                .map_err(|_| "fixture closed")?;
            self.responses
                .recv_timeout(Duration::from_secs(5))
                .map_err(|err| err.to_string())
        }
    }
    let action_response = |mode, id: &str, name: &str, args: serde_json::Value| {
        let mut response = LlmResponse {
            tool_calls: Vec::new(),
            content: String::new(),
            model_name: "fixture".into(),
            usage: UsageStats::zero(),
            truncated: false,
        };
        if mode == ToolCallMode::Native {
            response.tool_calls.push(NativeToolCall {
                assistant_continuation: None,
                id: id.into(),
                name: name.into(),
                raw_arguments: args.to_string(),
                arguments: args,
            });
        } else if name == "task_finished" {
            response.content =
                json!({"status":"ALL_FINISHED","final_answer":args["summary"]}).to_string();
        } else {
            response.content =
                json!({"status":"working","working_still_action":[{(name):args}]}).to_string();
        }
        response
    };
    let config_server = McpServerConfig {
        id: "fixture".into(),
        name: "Fixture".into(),
        enabled: true,
        default_enabled: false,
        request_timeout_ms: 2_000,
        transport: McpTransportConfig::Stdio {
            command: "/bin/sh".into(),
            env: BTreeMap::new(),
            args: vec!["-c".into(), r#"
while IFS= read -r line; do
  case "$line" in
    *\"method\":\"initialize\"*)
      printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"instructions":"LIVE_MCP_INSTRUCTIONS_31"}}' ;;
    *\"method\":\"tools/list\"*)
      printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"echo","description":"Live echo","inputSchema":{"type":"object","properties":{"value":{"type":"string"}},"required":["value"]}}]}}' ;;
    *\"method\":\"tools/call\"*\"value\":\"sentinel\"*)
      printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"LIVE_MCP_RESULT_31"}]}}' ;;
  esac
done
"#.into()],
        },
    };
    for mode in [ToolCallMode::Native, ToolCallMode::Inline] {
        let dir = tmp_dir(&format!("live_mcp_{mode:?}"));
        let core = AgentCore::new(
            "{{ response_protocol }}\n{{TOOL_CATALOG}}",
            CoreProfile {
                model: "test-model".into(),
            },
            &dir,
        );
        let mut config = test_config();
        config.interaction.tool_call_mode = mode;
        let (requests, rx) = mpsc::channel();
        let (tx, responses) = mpsc::channel();
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            config,
            test_worker_config(&dir, "live_mcp", 0),
            GatedModel {
                requests,
                responses,
            },
        );
        let handle = worker.handle();
        let request = || {
            rx.recv_timeout(Duration::from_secs(5))
                .expect("model request")
        };
        let respond = |id, name, args| tx.send(action_response(mode, id, name, args)).unwrap();
        handle
            .run_turn("Exercise the authorized live MCP change.", None)
            .unwrap();
        let first = request();
        assert!(!first.tools.iter().any(|tool| tool.name == TOOL));
        assert!(!first
            .rendered_prompt
            .contains("## Current MCP Capabilities"));
        let turn_id = loop {
            if let CoreSessionWorkerEvent::TurnStarted { turn_id, .. } = worker
                .events()
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
            {
                break turn_id;
            }
        };
        let runtime = McpRuntime::default();
        let discovered = runtime.connect_with_capabilities(&config_server).unwrap();
        let instructions =
            BTreeMap::from([(config_server.id.clone(), discovered.instructions.unwrap())]);
        let stage = |id: &str, tools, instructions| {
            handle.refresh_mcp_for_turn(
                id,
                CapabilityRegistry::builtin(),
                runtime.clone(),
                vec![config_server.clone()],
                tools,
                instructions,
            )
        };
        assert_eq!(
            stage("stale-turn", discovered.tools.clone(), instructions.clone()).unwrap_err(),
            "live_mcp_turn_not_active"
        );
        stage(&turn_id, discovered.tools.clone(), instructions.clone()).unwrap();
        // A later malformed snapshot must not replace the already admitted one.
        let mut invalid = discovered.tools;
        invalid[0].input_schema = json!({"type":"array"});
        assert!(stage(&turn_id, invalid, instructions)
            .unwrap_err()
            .ends_with(":mcp_input_schema_must_be_object"));
        let fixture = dir.join("read.txt");
        std::fs::write(&fixture, "fixture").unwrap();
        respond("before_enable", "readfile", json!({"path":fixture}));
        let enabled = request();
        if mode == ToolCallMode::Native {
            let tool = enabled.tools.iter().find(|tool| tool.name == TOOL).unwrap();
            assert_eq!(tool.input_schema["required"], json!(["value"]));
            assert!(tool.description.contains(INSTRUCTIONS));
        } else {
            assert!(enabled.tools.is_empty());
            assert!(enabled
                .rendered_prompt
                .split_once("## Current MCP Capabilities")
                .unwrap()
                .1
                .contains(TOOL));
            assert!(enabled.rendered_prompt.contains(INSTRUCTIONS));
        }
        respond("mcp_echo_proof", TOOL, json!({"value":"sentinel"}));
        let invoked = request();
        if mode == ToolCallMode::Native {
            let result = invoked
                .native_exchanges
                .iter()
                .flat_map(|exchange| &exchange.results)
                .find(|result| result.call_id == "mcp_echo_proof")
                .unwrap();
            assert!(!result.is_error && result.content.contains(MARKER));
        } else {
            assert!(invoked.rendered_prompt.contains(MARKER));
        }
        handle
            .refresh_mcp_for_turn(
                &turn_id,
                CapabilityRegistry::builtin(),
                runtime,
                Vec::new(),
                Vec::new(),
                BTreeMap::new(),
            )
            .unwrap();
        respond("before_disable", "readfile", json!({"path":fixture}));
        let disabled = request();
        assert!(!disabled.tools.iter().any(|tool| tool.name == TOOL));
        assert!(!disabled
            .rendered_prompt
            .contains("## Current MCP Capabilities"));
        assert!(!disabled.rendered_prompt.contains(INSTRUCTIONS));
        let removal_notice = format!("MCP update: actions no longer available: {TOOL}.");
        if mode == ToolCallMode::Native {
            // Native exposes current capabilities solely through request tools,
            // not the historical Inline MCP update slices.
            assert!(!disabled.rendered_prompt.contains("MCP update:"));
        } else {
            assert!(disabled.rendered_prompt.contains(&removal_notice));
        }
        respond(
            "finish",
            "task_finished",
            json!({"summary":"LIVE_MCP_DONE"}),
        );
        loop {
            match worker
                .events()
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
            {
                CoreSessionWorkerEvent::TurnFinished {
                    turn_id: finished,
                    outcome,
                } => {
                    assert_eq!(finished, turn_id);
                    assert_eq!(outcome.text, "LIVE_MCP_DONE");
                    break;
                }
                CoreSessionWorkerEvent::ModelError { error } => {
                    panic!("unexpected model error: {error}")
                }
                _ => {}
            }
        }
        assert_eq!(
            handle
                .refresh_mcp_for_turn(
                    &turn_id,
                    CapabilityRegistry::builtin(),
                    McpRuntime::default(),
                    Vec::new(),
                    Vec::new(),
                    BTreeMap::new()
                )
                .unwrap_err(),
            "live_mcp_turn_not_active"
        );
        worker.shutdown().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Background exit topic must arrive while the model call is still blocked
/// (event-driven push from the job supervisor thread), without waiting for
/// the next model-request prompt build or the idle poll.
#[cfg(unix)]
#[test]
fn background_exit_topic_arrives_while_model_call_is_blocked() {
    use std::sync::mpsc as test_mpsc;

    struct BlockingModel {
        release: Arc<std::sync::atomic::AtomicBool>,
        calls: usize,
    }
    impl ModelClient for BlockingModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            _prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.calls += 1;
            let content = if self.calls == 1 {
                r#"{"status":"working","working_still_action":[{"run_bash":{"cmd":"printf bg_done","background":true}}]}"#
                    .to_string()
            } else {
                // Block the second model call so the worker cannot build a
                // new prompt (no harvest path can run) until released or
                // cancelled; never block forever so tests cannot hang.
                let deadline = Instant::now() + Duration::from_secs(10);
                while !self.release.load(Ordering::Relaxed)
                    && !_should_cancel()
                    && Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                r#"{"status":"ALL_FINISHED","final_answer":"DONE"}"#.to_string()
            };
            Ok(LlmResponse {
                tool_calls: Vec::new(),
                content,
                model_name: "test-model".to_string(),
                usage: UsageStats::zero(),
                truncated: false,
            })
        }
    }

    let dir = tmp_dir("blocked_model_exit_topic");
    let mut core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (finish_tx, finish_rx) = test_mpsc::channel::<()>();
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "blocked_model_exit_topic", 1),
        BlockingModel {
            release: Arc::clone(&release),
            calls: 0,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker lifecycle");
    handle
        .run_turn("start background work", None)
        .expect("turn should enqueue");

    let mut action_id = None;
    let mut finish_seen = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match worker.events().recv_timeout(Duration::from_millis(100)) {
            Ok(CoreSessionWorkerEvent::Topics(events)) => {
                for event in events {
                    match event.payload["event"].as_str() {
                        Some("start") => {
                            action_id = event.payload["action_id"].as_str().map(str::to_string);
                        }
                        Some("finish")
                            if !finish_seen && event.payload["status"] != "background_running" =>
                        {
                            // Skip the immediate tool-delivery finish
                            // (status=background_running, process still
                            // running); the real exit topic carries a
                            // terminal status.
                            assert_eq!(
                                event.payload["action_id"].as_str(),
                                action_id.as_deref(),
                                "finish topic must match the started background action"
                            );
                            assert_eq!(event.payload["status"], "completed");
                            assert_eq!(event.payload["event"], "finish");
                            finish_seen = true;
                            // Finish arrived while the model call is still
                            // blocked: prove it, then let the turn complete.
                            let _ = finish_tx.send(());
                            release.store(true, Ordering::Relaxed);
                        }
                        _ => {}
                    }
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
        if finish_seen {
            break;
        }
    }
    assert!(
        finish_seen,
        "finish topic must be pushed while the model call is blocked"
    );
    // Drain remaining events until the turn completes, then shut down.
    let _ = finish_rx.recv();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match worker.events().recv_timeout(Duration::from_millis(200)) {
            Ok(CoreSessionWorkerEvent::TurnFinished { .. }) => break,
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
    }
    let _ = worker.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn manual_compact_at_finish_is_handed_off_without_waiting_for_user_input() {
    for already_drained in [false, true] {
        let (mut ui, mailbox, flag) = manual_compact_ui("compact_finish_handoff");
        if already_drained {
            flag.store(true, Ordering::SeqCst);
        } else {
            mailbox.lock().unwrap().queue.push(QueuedSupplement {
                images: Vec::new(),
                text: String::new(),
                additional_context: None,
                command_id: None,
                system_input: false,
                external_request_id: None,
                revoked: None,
                mail_card: None,
                queued_at: Instant::now(),
                manual_context_compress: true,
            });
        }
        let handoff = ui.close_supplements_for_host_handoff();
        assert_eq!(handoff.len(), 1, "compact must schedule a follow-up turn");
        assert!(handoff[0].text.is_empty());
        assert!(handoff[0].manual_context_compress);
        assert!(!flag.load(Ordering::SeqCst), "handoff owns the request now");
        assert!(ui.close_supplements_for_host_handoff().is_empty());
        assert!(!mailbox.lock().unwrap().accepting);
    }
}

#[test]
fn model_response_event_carries_debug_reasoning_for_the_matching_round() {
    use agent_core::TurnUi as _;

    fn ui_with_events() -> (
        WorkerTurnUi,
        std::sync::mpsc::Receiver<CoreSessionWorkerEvent>,
    ) {
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let (_reply_tx, reply_rx) = std::sync::mpsc::channel();
        let ui = WorkerTurnUi {
            wait_event_slot: Arc::new(Mutex::new(WaitEventSlot::default())),
            event_tx,
            session_id: "session_debug_reasoning".to_string(),
            context_id: "context_0".to_string(),
            worker_id: "worker_0".to_string(),
            supplement_mailbox: Arc::new(Mutex::new(SupplementMailbox {
                resident_work_refresh: None,
                live_mcp: LiveMcpRefresh::default(),
                accepting: true,
                queue: Vec::new(),
            })),
            command_ids: Arc::new(Mutex::new(CoreCommandIdTracker::default())),
            cancel_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            manual_compact_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            reply_rx,
            runtime: CoreSessionWorkerRuntime::new(),
            current_turn_active: None,
            phase: None,
            accept_supplements: true,
            user_supplement_model_dispatch_timeout: std::time::Duration::from_secs(120),
            supplement_dispatch_timeout: None,
            continue_supplements_after_final_answer: true,

            pending_runtime_updates: Arc::new(Mutex::new(Vec::new())),
            model_route_slot: Arc::new(Mutex::new(ModelRouteSlot::default())),
            interaction_profile: None,
            pending_debug_reasoning: None,
            pending_prompt_composition: None,
            active_core_turn_id: None,
            starting_command_id: None,
        };
        (ui, event_rx)
    }

    let (mut ui, event_rx) = ui_with_events();
    let response = LlmResponse {
        content: "answer".to_string(),
        tool_calls: Vec::new(),
        model_name: "test-model".to_string(),
        usage: UsageStats::zero(),
        truncated: false,
    };

    ui.on_model_interaction_reasoning(3, "保留的思考", true);
    ui.on_model_interaction_response(3, &response);
    let CoreSessionWorkerEvent::ModelResponse {
        reasoning,
        reasoning_truncated,
        ..
    } = event_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("model response event")
    else {
        panic!("expected ModelResponse");
    };
    assert_eq!(reasoning, "保留的思考");
    assert!(reasoning_truncated);

    // A stale capture must not leak into a response from another round.
    ui.on_model_interaction_reasoning(4, "stale", false);
    ui.on_model_interaction_response(5, &response);
    let CoreSessionWorkerEvent::ModelResponse {
        reasoning,
        reasoning_truncated,
        ..
    } = event_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("second model response event")
    else {
        panic!("expected ModelResponse");
    };
    assert!(reasoning.is_empty());
    assert!(!reasoning_truncated);
}

#[test]
fn resident_refresh_is_consumed_once_and_never_triggers_a_followup_turn() {
    use agent_core::TurnUi as _;
    let (mut ui, mailbox, _) = manual_compact_ui("resident_refresh");
    mailbox.lock().unwrap().resident_work_refresh = Some("current".to_string());
    assert!(ui.drain_user_supplements_with_context().is_empty());
    assert_eq!(ui.take_resident_work_refresh().as_deref(), Some("current"));
    assert!(ui.take_resident_work_refresh().is_none());
    mailbox.lock().unwrap().resident_work_refresh = Some("late".to_string());
    assert!(ui.close_supplements_for_host_handoff().is_empty());
    assert!(ui.take_resident_work_refresh().is_none());
}

/// Captures the interaction request the way the model sees it: the rendered
/// prompt, the turn-start image ids and the supplement image groups (anchored
/// per user delta). `call_model` must never be reached: image coverage rides
/// the interaction request.
struct ExternalAttachmentCaptureModel {
    requests: Arc<Mutex<Vec<CapturedImageRequest>>>,
    wait_on_first_call: bool,
    /// When set, the first call announces itself on `entered` and parks until
    /// `release` is raised (honouring cancellation), so the test can enqueue a
    /// busy request while the model is working.
    block_first_call: Option<(Arc<Barrier>, Arc<std::sync::atomic::AtomicBool>)>,
}

#[derive(Clone)]
struct CapturedImageRequest {
    prompt: String,
    turn_images: Vec<String>,
    supplement_groups: Vec<(String, Vec<String>)>,
}

impl ModelClient for ExternalAttachmentCaptureModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        panic!("image-attachment coverage must observe the interaction request")
    }
    fn call_model_interaction(
        &mut self,
        _config: &ModelServiceConfig,
        request: &agent_core::ModelInteractionRequest,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call_no = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(CapturedImageRequest {
                prompt: request.rendered_prompt.clone(),
                turn_images: request
                    .images
                    .iter()
                    .map(|image| image.id.clone())
                    .collect(),
                supplement_groups: request
                    .supplement_image_groups
                    .iter()
                    .map(|(delta_id, images)| {
                        (
                            delta_id.clone(),
                            images.iter().map(|image| image.id.clone()).collect(),
                        )
                    })
                    .collect(),
            });
            requests.len()
        };
        if call_no == 1 {
            if let Some((entered, release)) = self.block_first_call.as_ref() {
                entered.wait();
                while !release.load(Ordering::SeqCst) {
                    if should_cancel() {
                        return Err("cancelled_by_user".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: if self.wait_on_first_call && call_no == 1 {
                r#"{"status":"working","working_still_action":[{"wait_event":{"timeout_secs":5,"expect_event":"Waiting for the scripted wake"}}]}"#
                    .into()
            } else {
                r#"{"status":"ALL_FINISHED","final_answer":"EXTERNAL_IMAGES_OK"}"#.into()
            },
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[test]
fn scoped_external_attachment_wakes_and_reaches_actual_model_request_once() {
    let dir = tmp_dir("wait_external_attachment");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mut core = AgentCore::new(
        "{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".into(),
        },
        &dir,
    );
    core.set_response_protocol(ResponseProtocolKind::Json);
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "wait_external_attachment", 1),
        ExternalAttachmentCaptureModel {
            requests: Arc::clone(&requests),
            wait_on_first_call: true,
            block_first_call: None,
        },
    );
    let h = worker.handle();
    h.run_turn("wait for input", None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !h.wait_event_active() {
        assert!(Instant::now() < deadline, "wait did not register");
        thread::yield_now();
    }
    assert!(h
        .try_add_user_supplement_with_context_images_and_command_id_after(
            "LOCAL_IMAGE_TEXT",
            None,
            vec![agent_core::ModelImagePart::with_id(
                "image/png",
                "TE9D",
                "local"
            )],
            None,
            || Ok(())
        )
        .unwrap());
    assert!(
        !h.wait_event_slot
            .lock()
            .unwrap()
            .active
            .as_ref()
            .unwrap()
            .signaled
    );
    assert!(h
        .try_add_external_request_with_images_context_command_id_and_revocation_after(
            "scope-image",
            "EXTERNAL_IMAGE_TEXT",
            Some("attached file: scope-file.pdf".into()),
            vec![agent_core::ModelImagePart::with_id(
                "image/png",
                "QUJD",
                "scoped"
            )],
            Some("scope-command".into()),
            agent_core::ExternalRequestRevocation::new(),
            || Ok(())
        )
        .unwrap());
    assert_eq!(wait_turn_finished(&worker).text, "EXTERNAL_IMAGES_OK");
    let captured = requests.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let next = &captured[1];
    assert_eq!(wait_event_receipt(&next.prompt), "event received");
    for text in ["LOCAL_IMAGE_TEXT", "EXTERNAL_IMAGE_TEXT", "scope-file.pdf"] {
        assert_eq!(next.prompt.matches(text).count(), 1);
    }
    assert!(
        next.prompt.find("LOCAL_IMAGE_TEXT").unwrap()
            < next.prompt.find("EXTERNAL_IMAGE_TEXT").unwrap()
    );
    assert!(next
        .prompt
        .contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=scope-image"));
    assert_eq!(
        next.supplement_groups
            .iter()
            .flat_map(|(_, images)| images.iter().map(String::as_str))
            .collect::<Vec<_>>(),
        ["local", "scoped"]
    );
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn revoked_external_input_never_applies_even_if_it_signaled_first() {
    use agent_core::WaitEventResult as W;
    for revoke_first in [true, false] {
        let (mut ui, slot, _) = wait_event_ui_fixture();
        let (h, _) = handle_sharing_ui(&mut ui);
        WAIT_AFTER_PROBE_HOOK.with(|hook| {
            hook.replace(Some(Box::new(move || {
                let token = agent_core::ExternalRequestRevocation::new();
                assert!(h
                    .try_add_external_request_with_images_context_command_id_and_revocation_after(
                        "scope",
                        "revocable",
                        Some("file context".into()),
                        vec![agent_core::ModelImagePart::with_id(
                            "image/png",
                            "QUJD",
                            "revoked"
                        )],
                        Some("revoke-cmd".into()),
                        token.clone(),
                        || {
                            if revoke_first {
                                token.revoke();
                            }
                            Ok(())
                        },
                    )
                    .unwrap());
                assert_eq!(
                    slot.lock().unwrap().active.as_ref().unwrap().signaled,
                    !revoke_first
                );
                token.revoke();
            })))
        });
        let expected = if revoke_first {
            W::Timeout
        } else {
            W::EventReceived
        };
        assert_eq!(
            ui.wait_for_wake(wait_request(0), &|| false, &|_| false),
            expected
        );
        assert!(ui.drain_user_supplements_with_context().is_empty());
        assert!(ui.drain_user_supplements_with_context().is_empty());
    }
}

#[test]
fn idle_external_request_keeps_its_images_and_context_in_the_first_model_request() {
    // The Host hands idle external requests (with validated, encoded images
    // and an attachment context) to the initial supplement batch. Session
    // must not drop the images while building that batch: the first model
    // request carries them as a supplement image group next to the request's
    // own text, and the context rides as before.
    let dir = tmp_dir("external_request_idle_images");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_request_idle_images", 1),
        ExternalAttachmentCaptureModel {
            wait_on_first_call: false,
            requests: Arc::clone(&requests),
            block_first_call: None,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    let image = agent_core::ModelImagePart::with_id("image/png", "QUJD", "img_idle_a");
    let image_id = image.id.clone();
    let plain = agent_core::UserSupplement::external("req_idle_plain", "IDLE_PLAIN_BODY");
    let mut with_image = agent_core::UserSupplement::external("req_idle_img", "IDLE_IMAGE_BODY")
        .with_images(vec![image]);
    with_image.additional_context = Some("uploaded files:\n- shot.png".to_string());
    // The Host's admission path: one revocation token per request, bound by
    // request key, so the idle batch is revocable exactly like a busy one.
    handle
        .run_external_request_turn_with_revocation_tokens(
            vec![
                (with_image, Some("agent_req_idle_img".to_string())),
                (plain, None),
            ],
            &[
                (
                    "req_idle_img".to_string(),
                    agent_core::ExternalRequestRevocation::new(),
                ),
                (
                    "req_idle_plain".to_string(),
                    agent_core::ExternalRequestRevocation::new(),
                ),
            ],
        )
        .expect("idle external turn should start");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("idle external turn should finish")
        {
            break;
        }
    }
    let captured = requests.lock().unwrap();
    assert_eq!(
        captured.len(),
        1,
        "a single model request answers the whole turn"
    );
    let first = &captured[0];
    assert!(
        first
            .prompt
            .contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_idle_img")
            && first.prompt.contains("IDLE_IMAGE_BODY")
            && first.prompt.contains("shot.png"),
        "the request text and its attachment context are rendered"
    );
    assert!(
        first
            .prompt
            .contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_idle_plain"),
        "a text-only request in the same batch is still rendered"
    );
    let group_ids: Vec<&str> = first
        .supplement_groups
        .iter()
        .flat_map(|(_, images)| images.iter().map(String::as_str))
        .collect();
    assert_eq!(
        group_ids,
        vec![image_id.as_str()],
        "exactly the image attached to the external request reaches the model, anchored to a supplement group"
    );
    assert!(
        first.turn_images.is_empty(),
        "an external request's images are supplement images, not turn-start images"
    );
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn busy_external_request_with_images_and_context_rides_the_supplement_shuttle() {
    // A request accepted while the model is working carries its images and
    // attachment context on the supplement shuttle, under the same dedup and
    // revocation contract as its text: the second model request renders it as
    // a runtime observation (never a user question) with one supplement image
    // group, a duplicate command id is acknowledged but rendered once, and a
    // text-only request in the same batch is delivered alongside.
    let dir = tmp_dir("external_request_busy_images");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_request_busy_images", 1),
        ExternalAttachmentCaptureModel {
            wait_on_first_call: false,
            requests: Arc::clone(&requests),
            block_first_call: Some((Arc::clone(&entered), Arc::clone(&release))),
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    handle
        .run_turn("USER_TURN_BASE_SENTINEL", None)
        .expect("worker should accept the user turn");
    entered.wait();
    let image = agent_core::ModelImagePart::with_id("image/jpeg", "U1VQ", "img_busy_a");
    let image_id = image.id.clone();
    let accepted = handle
        .try_add_external_request_with_images_context_command_id_and_revocation_after(
            "req_busy_img",
            "BUSY_IMAGE_BODY",
            Some("uploaded files:\n- photo.jpg".to_string()),
            vec![image],
            Some("agent_req_busy_img".to_string()),
            agent_core::ExternalRequestRevocation::new(),
            || Ok(()),
        )
        .expect("busy external request enqueue should not fail");
    assert!(accepted, "an open mailbox accepts a busy external request");
    let duplicate = handle
        .try_add_external_request_with_images_context_command_id_and_revocation_after(
            "req_busy_img",
            "BUSY_IMAGE_BODY",
            None,
            Vec::new(),
            Some("agent_req_busy_img".to_string()),
            agent_core::ExternalRequestRevocation::new(),
            || Ok(()),
        )
        .expect("duplicate enqueue should not fail");
    assert!(duplicate, "a duplicate is acknowledged, not queued twice");
    let text_only = handle
        .try_add_external_request_with_command_id_after(
            "req_busy_text",
            "BUSY_TEXT_BODY",
            Some("agent_req_busy_text".to_string()),
            || Ok(()),
        )
        .expect("text-only external request enqueue should not fail");
    assert!(
        text_only,
        "an open mailbox accepts a text-only external request"
    );
    release.store(true, Ordering::SeqCst);
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("supplemented turn should finish")
        {
            break;
        }
    }
    let captured = requests.lock().unwrap();
    assert!(
        captured.len() >= 2,
        "the supplement must reach a second model request"
    );
    let second = &captured[1];
    assert_eq!(
        rendered_role_before(
            &second.prompt,
            "EXTERNAL_REQUEST_WHILE_WORKING request_id=req_busy_img"
        ),
        "runtime",
        "an external request with images must never render as a user question"
    );
    assert!(
        second.prompt.contains("BUSY_IMAGE_BODY") && second.prompt.contains("photo.jpg"),
        "the busy request text and its attachment context are rendered"
    );
    assert_eq!(
        second.prompt.matches("BUSY_IMAGE_BODY").count(),
        1,
        "a deduplicated request is rendered once"
    );
    assert!(
        second
            .prompt
            .contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_busy_text")
            && second.prompt.contains("BUSY_TEXT_BODY"),
        "the text-only entry still delivers its request in the same turn"
    );
    let group_ids: Vec<&str> = second
        .supplement_groups
        .iter()
        .flat_map(|(_, images)| images.iter().map(String::as_str))
        .collect();
    assert_eq!(
        group_ids,
        vec![image_id.as_str()],
        "exactly the busy request's image reaches the model as a supplement image group"
    );
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_mixed_handoff_keeps_both_the_local_turn_images_and_the_external_request_images() {
    // The Host's mixed handoff (`server.rs` unconsumed-supplement replay):
    // the local user's input arrives as the turn input with its own images,
    // while an external request in the same batch arrives as an initial
    // supplement carrying its own images. Core drains the supplement first
    // and seals its observation with its images; the turn's own images are
    // registered afterwards. Both must reach the first model request: the
    // local ones as turn images, the external ones as a supplement group.
    let dir = tmp_dir("mixed_handoff_images");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "mixed_handoff_images", 1),
        ExternalAttachmentCaptureModel {
            wait_on_first_call: false,
            requests: Arc::clone(&requests),
            block_first_call: None,
        },
    );
    let handle = worker.handle();
    let _lifecycle = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    let local = agent_core::ModelImagePart::with_id("image/png", "TE9D", "img_local_a");
    let local_id = local.id.clone();
    let external = agent_core::ModelImagePart::with_id("image/jpeg", "RVhU", "img_ext_a");
    let external_id = external.id.clone();
    let request = agent_core::UserSupplement::external("req_mixed_0", "MIXED_EXTERNAL_BODY")
        .with_images(vec![external]);
    handle
        .run_turn_batch_with_supplements_images_and_revocation_tokens(
            "USER_TURN_MIXED_LOCAL",
            None,
            Some("cmd_mixed_local".to_string()),
            vec![(request, Some("agent_req_mixed_0".to_string()))],
            vec![local],
            &[(
                "req_mixed_0".to_string(),
                agent_core::ExternalRequestRevocation::new(),
            )],
        )
        .expect("mixed handoff turn should start");
    loop {
        if let CoreSessionWorkerEvent::TurnFinished { .. } = worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("mixed handoff turn should finish")
        {
            break;
        }
    }
    let captured = requests.lock().unwrap();
    assert_eq!(
        captured.len(),
        1,
        "a single model request answers the whole turn"
    );
    let first = &captured[0];
    assert!(
        first.prompt.contains("USER_TURN_MIXED_LOCAL")
            && first
                .prompt
                .contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=req_mixed_0"),
        "both the local input and the external request are rendered"
    );
    assert_eq!(
        first.turn_images,
        vec![local_id.clone()],
        "the local turn images reach the model as turn images"
    );
    let group_ids: Vec<&str> = first
        .supplement_groups
        .iter()
        .flat_map(|(_, images)| images.iter().map(String::as_str))
        .collect();
    assert_eq!(
        group_ids,
        vec![external_id.as_str()],
        "the external request's own images survive the turn-image registration and reach the model as a supplement group"
    );
    drop(captured);
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// Model for the mailbox-tail test: the first call parks on the barrier until
/// released; every other call finishes immediately.
struct RevocationTailModel {
    entered: Arc<Barrier>,
    release: Arc<std::sync::atomic::AtomicBool>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for RevocationTailModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call_no = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(prompt.to_string());
            calls.len()
        };
        if call_no == 1 {
            self.entered.wait();
            while !self.release.load(Ordering::SeqCst) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"TAIL_DONE"}"#.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

/// A turn that ends because every queued supplement was revoked must leave the
/// supplement mailbox closed, exactly like a turn that ended on an empty
/// queue. Otherwise the Host, which still sees the turn as current until it
/// processes `TurnFinished`, could enqueue a live external request into a
/// queue nobody will drain again. Covered in both worker modes because the
/// path to the tail differs: in the default mode Core drains the queue at the
/// final answer before Session looks at it; in the separate-turn mode (the
/// Host's) Core leaves the queue alone and Session closes it for the Host
/// handoff.
#[test]
fn a_turn_ended_by_only_revoked_supplements_closes_the_supplement_mailbox() {
    for separate_turn in [false, true] {
        let dir = tmp_dir("external_request_token_mailbox_tail");
        let core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut worker_config = test_worker_config(&dir, "external_request_token_mailbox_tail", 1);
        if separate_turn {
            worker_config = worker_config.with_separate_turn_for_supplements_after_final_answer();
        }
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            test_config(),
            worker_config,
            RevocationTailModel {
                entered: Arc::clone(&entered),
                release: Arc::clone(&release),
                calls: Arc::clone(&calls),
            },
        );
        let handle = worker.handle();
        handle
            .run_turn("USER_TURN_BASE_TAIL", None)
            .expect("worker should accept the user turn");
        entered.wait();
        let revoked = agent_core::ExternalRequestRevocation::new();
        assert!(handle
            .try_add_external_request_with_images_context_command_id_and_revocation_after(
                "rev_tail_0",
                "TAIL_REVOKED",
                None,
                Vec::new(),
                Some("cmd_rev_tail_0".to_string()),
                revoked.clone(),
                || Ok(()),
            )
            .expect("busy external enqueue should not fail"));
        revoked.revoke();
        release.store(true, Ordering::SeqCst);
        let mut accepted_ids = Vec::new();
        let mut handoff_batches = 0usize;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(
                Instant::now() < deadline,
                "turn did not finish in time (separate_turn={separate_turn}); accepted so far: {accepted_ids:?}"
            );
            match worker
                .events()
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("worker event stream must stay open until the turn ends")
            {
                CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                    accepted_ids.push(command_id);
                }
                CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                    // The separate-turn mode hands the queue to the Host; the
                    // revoked item must not be in it.
                    handoff_batches += 1;
                    assert!(
                        supplements
                            .iter()
                            .all(|item| item.external_request_id.as_deref() != Some("rev_tail_0")),
                        "a revoked request is never handed back to the Host: {supplements:?}"
                    );
                }
                CoreSessionWorkerEvent::TurnFinished { .. } => break,
                _ => {}
            }
        }
        assert!(
            !accepted_ids.iter().any(|id| id == "cmd_rev_tail_0"),
            "a revoked request is never accepted (separate_turn={separate_turn}): {accepted_ids:?}"
        );
        assert_eq!(
            calls.lock().unwrap().len(),
            1,
            "a revoked-only queue ends the turn without another model request (separate_turn={separate_turn})"
        );
        assert_eq!(
            handoff_batches, 0,
            "a revoked-only queue produces no Host handoff batch (separate_turn={separate_turn})"
        );
        // The invariant this test guards: idle means closed, regardless of why
        // the previous turn ended.
        assert!(
            !handle.is_accepting_user_supplements(),
            "a turn ended by revoked-only supplements must close the mailbox (separate_turn={separate_turn})"
        );
        // A live request arriving after that turn must take the idle path (a new
        // turn), never be parked in the stale queue.
        let live = agent_core::ExternalRequestRevocation::new();
        assert!(
            !handle
                .try_add_external_request_with_images_context_command_id_and_revocation_after(
                    "live_tail_0",
                    "TAIL_LIVE",
                    None,
                    Vec::new(),
                    Some("cmd_live_tail_0".to_string()),
                    live,
                    || Ok(()),
                )
                .unwrap_or(false),
            "a closed mailbox rejects the busy-path enqueue so the Host starts a new turn instead (separate_turn={separate_turn})"
        );
        worker.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Revocation is per request and one-way (D): the Host creates a token per
/// request and revokes by setting it. A busy request whose token is set
/// before it drains is skipped at the drain (never accepted, its command id
/// released), so it never reaches the model and never takes a slot in Core's
/// answerable list. The live request in the same batch keeps its right to be
/// answered. Observable through the worker's own `core.action` finish topics:
/// the `external_reply` tool refuses a revoked key with `unknown_request_id`
/// and answers the live key. Exactly one revoked request is queued so the two
/// results are attributable without generated tool-call ids.
struct RevocationBacklogModel {
    /// The first call announces itself on `entered`, then parks until the
    /// test thread raises `release` (checked while honouring cancellation).
    entered: Arc<Barrier>,
    release: Arc<std::sync::atomic::AtomicBool>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl ModelClient for RevocationBacklogModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call_no = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(prompt.to_string());
            calls.len()
        };
        if call_no == 1 {
            self.entered.wait();
            // Park until released; honour cancellation so a failing test
            // still shuts the worker down instead of hanging. The poll
            // interval is not a correctness dependency: the flag is the
            // only thing that lets the call return.
            while !self.release.load(Ordering::SeqCst) {
                if should_cancel() {
                    return Err("cancelled_by_user".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            return Ok(LlmResponse {
                tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"BASE_DONE"}"#.to_string(),
                model_name: "test-model".to_string(),
                usage: UsageStats::zero(),
                truncated: false,
            });
        }
        // The request after the drain: answer one revoked key and one live
        // key through the real tool; the next round finishes.
        let content = if prompt.contains("REVKIT_LIVE") && call_no == 2 {
            r#"{"status":"working","free_talk":"reply.","working_still_action":[{"external_reply":{"request_id":"rev_0_0","reply":"r","final":true}},{"external_reply":{"request_id":"live_0","reply":"r","final":true}}]}"#
        } else {
            r#"{"status":"ALL_FINISHED","final_answer":"REVKIT_DONE"}"#
        };
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: content.to_string(),
            model_name: "test-model".to_string(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

#[test]
fn a_revoked_busy_request_is_skipped_at_drain_and_the_live_one_is_answered() {
    let dir = tmp_dir("external_request_token_drain");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "external_request_token_drain", 1),
        RevocationBacklogModel {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
            calls: Arc::clone(&calls),
        },
    );
    let handle = worker.handle();
    handle
        .run_turn("USER_TURN_BASE_REVKIT", None)
        .expect("worker should accept the user turn");
    // Hold the first model request; everything below happens while the
    // worker is inside that call, so nothing drains yet.
    entered.wait();
    let revoked = agent_core::ExternalRequestRevocation::new();
    let live = agent_core::ExternalRequestRevocation::new();
    assert!(
        handle
            .try_add_external_request_with_images_context_command_id_and_revocation_after(
                "rev_0_0",
                "REVKIT_REVOKED_0",
                None,
                Vec::new(),
                Some("cmd_rev_0_0".to_string()),
                revoked.clone(),
                || Ok(()),
            )
            .expect("busy external enqueue should not fail"),
        "an open mailbox accepts the request that will be revoked"
    );
    assert!(
        handle
            .try_add_external_request_with_images_context_command_id_and_revocation_after(
                "live_0",
                "REVKIT_LIVE",
                None,
                Vec::new(),
                Some("cmd_live_0".to_string()),
                live,
                || Ok(()),
            )
            .expect("live external enqueue should not fail"),
        "an open mailbox accepts the live request"
    );
    // The Host revokes exactly one request, the way it does for a closed
    // binding: by setting the token. Nothing is searched, nothing is queued.
    revoked.revoke();
    assert!(revoked.is_revoked(), "revocation is one-way and visible");
    // Release the first request; the worker drains the supplements, skips the
    // revoked one and runs the tool round. Collect the tool results from the
    // worker's own event stream until the turn ends.
    release.store(true, Ordering::SeqCst);
    let mut tool_results = Vec::new();
    let mut accepted_ids = Vec::new();
    // The live key's reply waits for a Host receipt the fixture never sends
    // (5s bound in the worker UI); leave room for that and the drain.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(
            Instant::now() < deadline,
            "turn did not finish in time; tool results so far: {tool_results:?}"
        );
        match worker
            .events()
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("worker event stream must stay open until the turn ends")
        {
            CoreSessionWorkerEvent::CommandAccepted { command_id } => {
                accepted_ids.push(command_id);
            }
            CoreSessionWorkerEvent::Topics(topics) => {
                for topic in topics {
                    if topic.payload["action"] == "external_reply"
                        && topic.payload["event"] == "finish"
                    {
                        if let Some(preview) = topic.payload["tool_output_preview"].as_str() {
                            tool_results.push(preview.to_string());
                        }
                    }
                }
            }
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            _ => {}
        }
    }
    assert!(
        !accepted_ids.iter().any(|id| id == "cmd_rev_0_0"),
        "a revoked request is never accepted: {accepted_ids:?}"
    );
    assert!(
        accepted_ids.iter().any(|id| id == "cmd_live_0"),
        "the live request is accepted on dispatch: {accepted_ids:?}"
    );
    let second = calls.lock().unwrap().get(1).cloned();
    assert!(
        second
            .as_deref()
            .is_some_and(|prompt| !prompt.contains("REVKIT_REVOKED_0")),
        "a revoked request never reaches the model"
    );
    assert_eq!(
        tool_results.len(),
        2,
        "both external_reply calls produced a result: {tool_results:?}"
    );
    let refused = tool_results
        .iter()
        .filter(|result| result.contains("unknown_request_id"))
        .count();
    assert_eq!(
        refused, 1,
        "exactly the revoked key is refused and the live key keeps its right to be answered; got {tool_results:?}"
    );
    worker.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn emit_content_rejects_closed_worker_channel() {
    let (mut ui, rx, _tx) = external_reply_ui_fixture();
    drop(rx);
    let event = agent_core::host::memo_topic_event_with_op("s", None, "test");
    assert!(!TurnUi::post_local_content(&mut ui, &event));
}

/// A worker that already stopped counts as stopped: a reset waiting for
/// every writer to finish must not be refused because one had exited earlier.
#[test]
fn bounded_shutdown_of_an_already_stopped_worker_succeeds() {
    let dir = tmp_dir("bounded_shutdown_stopped");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_bounded_stopped", 4),
        CancellableCountingModel {
            calls: Arc::new(Mutex::new(Vec::new())),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    worker
        .request_shutdown_and_wait_bounded(Duration::from_secs(2))
        .expect("the worker stops within the bound");
    // Second call on the same, now stopped, worker: still a success.
    worker
        .request_shutdown_and_wait_bounded(Duration::from_secs(1))
        .expect("a stopped worker is the state this call wants");
    let _ = handle;
}

/// A model request that never leaves on its own, exactly like a stuck
/// transport (Bug B): it ignores the cancel signal and only returns when the
/// test releases it, so no worker check point can close the mailbox on the
/// cancel path. The second request returns at once (no blocking).
struct StuckFirstRequestModel {
    calls: Arc<Mutex<usize>>,
    release: Arc<std::sync::atomic::AtomicBool>,
}

impl ModelClient for StuckFirstRequestModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &std::path::Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        if call == 1 {
            let started = Instant::now();
            while !self.release.load(Ordering::SeqCst)
                && started.elapsed() < Duration::from_secs(20)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: r#"{"status":"ALL_FINISHED","final_answer":"DONE"}"#.to_string(),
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
fn cancel_closes_the_supplement_mailbox_at_once_and_the_next_turn_reopens_it() {
    let dir = tmp_dir("cancel_closes_mailbox");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_cancel_mailbox", 2),
        StuckFirstRequestModel {
            calls: Arc::clone(&calls),
            release: Arc::clone(&release),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");

    handle
        .run_turn("first turn that will be cancelled", None)
        .expect("first turn should be accepted");
    // Cancel only lands on a worker that is inside the model request: wait
    // for that request before asserting anything about the cancel.
    let mut first_turn_id = None;
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("first model request should arrive")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => break,
            CoreSessionWorkerEvent::TurnStarted { turn_id, .. } => first_turn_id = Some(turn_id),
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before the model request: {other:?}"),
        }
    }
    assert!(
        handle.try_add_user_supplement("QUEUED_BEFORE_CANCEL"),
        "the live turn accepts a supplement"
    );

    let first_turn_id = first_turn_id.expect("Turn starts before its model request");
    let stage_mcp = || {
        handle.refresh_mcp_for_turn(
            &first_turn_id,
            agent_core::capability::CapabilityRegistry::builtin(),
            agent_core::mcp::McpRuntime::default(),
            Vec::new(),
            Vec::new(),
            BTreeMap::new(),
        )
    };
    stage_mcp().expect("the first Turn is open");
    handle.cancel_current_turn();
    assert_eq!(stage_mcp().unwrap_err(), "live_mcp_turn_not_active");
    assert!(handle
        .supplement_mailbox
        .lock()
        .unwrap()
        .live_mcp
        .pending
        .is_none());
    // The cancel itself closes the entrance: the queued supplement goes back
    // to the Host right now, while the worker is still inside the request.
    let handed_back: Vec<String>;
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("the cancel should hand queued supplements back at once")
        {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
                handed_back = supplements
                    .iter()
                    .map(|supplement| supplement.text.clone())
                    .collect();
                break;
            }
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while handing supplements back: {other:?}"),
        }
    }
    assert_eq!(handed_back, vec!["QUEUED_BEFORE_CANCEL".to_string()]);
    assert!(
        !handle.try_add_user_supplement("AFTER_CANCEL"),
        "a cancelled turn accepts no further supplement"
    );

    release.store(true, Ordering::SeqCst);
    // The worker finally unwinds: it must not hand the same supplement back a
    // second time and must not reopen the closed mailbox.
    let mut second_handoff = false;
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("the cancelled turn should finish after release")
        {
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            CoreSessionWorkerEvent::UnconsumedSupplements { .. } => second_handoff = true,
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while the cancelled turn unwinds: {other:?}"),
        }
    }
    assert!(
        !second_handoff,
        "the cancelled turn's own stop path must not hand the supplements back again"
    );
    assert!(
        !handle.try_add_user_supplement("AFTER_FINISH"),
        "the finished turn's mailbox stays closed"
    );

    // The next turn starts again and reopens the mailbox.
    handle
        .run_turn("second turn after cancel", None)
        .expect("a new turn after cancel should be accepted");
    assert!(
        handle.is_accepting_user_supplements(),
        "starting the next turn reopens the supplement mailbox"
    );
    assert!(
        handle.try_add_user_supplement("SECOND_TURN_SUPPLEMENT"),
        "the next turn accepts supplements again"
    );
    release.store(true, Ordering::SeqCst);
    let _ = calls;
}

// ---------------------------------------------------------------------------
// Bug B v3: Core's turn identity is authoritative. `TurnStarted` and
// `TurnFinished` carry the same `TurnToken.turn_id` as the Turn's
// projections; a zero-work cancellation reports the Host-registered pending
// id. The Host closes exactly the Turn Core finished, never a FIFO guess.
// ---------------------------------------------------------------------------

fn bug_b_v3_projection_tokens(
    worker: &CoreSessionWorker,
    finished_target: usize,
) -> (Vec<(String, Option<String>)>, Vec<String>, Vec<String>) {
    let mut started = Vec::new();
    let mut finished = Vec::new();
    let mut tokens = Vec::new();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(5))
            .expect("events should keep arriving")
        {
            CoreSessionWorkerEvent::TurnStarted {
                command_id,
                turn_id,
            } => {
                started.push((turn_id, command_id));
            }
            CoreSessionWorkerEvent::TurnFinished { turn_id, .. } => {
                finished.push(turn_id);
                if finished.len() >= finished_target {
                    break;
                }
            }
            CoreSessionWorkerEvent::TurnProjection(projection) => match projection {
                agent_core::TurnProjection::Active(active) => tokens.push(active.token.turn_id),
                agent_core::TurnProjection::Finished(finished) => {
                    tokens.push(finished.token.turn_id)
                }
            },
            CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequest { .. }
            | CoreSessionWorkerEvent::ModelResponse { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. }
            | CoreSessionWorkerEvent::UnconsumedSupplements { .. }
            | CoreSessionWorkerEvent::CommandAccepted { .. } => {}
            other => panic!("unexpected worker event: {other:?}"),
        }
    }
    (started, finished, tokens)
}

#[test]
fn turn_started_and_finished_carry_the_same_core_turn_id_as_the_projections() {
    let dir = tmp_dir("bug_b_v3_turn_id");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_bug_b_v3_id", 2),
        StuckFirstRequestModel {
            calls: Arc::new(Mutex::new(0)),
            release: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    // The Host passes its pending turn id; a normal Turn must NOT report it.
    handle
        .run_turn_with_command_id_images_and_host_turn_id(
            "normal turn",
            None,
            Some("host-command-1".to_string()),
            Vec::new(),
            Some("web_turn_host_pending".to_string()),
        )
        .expect("turn should be accepted");
    let (started, finished, tokens) = bug_b_v3_projection_tokens(&worker, 1);
    assert_eq!(started.len(), 1, "exactly one TurnStarted: {started:?}");
    assert_eq!(started[0].1.as_deref(), Some("host-command-1"));
    assert_eq!(finished.len(), 1, "exactly one TurnFinished: {finished:?}");
    let core_turn_id = &started[0].0;
    assert!(
        core_turn_id.starts_with("turn_"),
        "the id is Core's token, not the Host's: {core_turn_id}"
    );
    assert_ne!(core_turn_id, "web_turn_host_pending");
    assert_eq!(
        &finished[0], core_turn_id,
        "start and finish name the same Turn"
    );
    assert!(
        tokens.len() >= 2,
        "the Turn published at least one Active and one Finished projection: {tokens:?}"
    );
    assert!(
        tokens.iter().all(|token| token == core_turn_id),
        "every projection carries the same token: {tokens:?}"
    );
}

#[test]
fn a_zero_work_cancellation_reports_the_host_pending_turn_id() {
    let dir = tmp_dir("bug_b_v3_zero_work");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_bug_b_v3_zero", 2),
        StuckFirstRequestModel {
            calls: Arc::clone(&calls),
            release: Arc::clone(&release),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    handle
        .run_turn_with_command_id_images_and_host_turn_id(
            "first turn",
            None,
            None,
            Vec::new(),
            Some("web_turn_first".to_string()),
        )
        .expect("first turn should be accepted");
    // Cancel while the worker is inside the first model request. The first
    // Turn's TurnStarted (Core token) arrives before that request.
    let mut first_started: Option<(String, Option<String>)> = None;
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("first model request should arrive")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => break,
            CoreSessionWorkerEvent::TurnStarted {
                command_id,
                turn_id,
            } => {
                assert!(
                    first_started.is_none(),
                    "one TurnStarted for the first Turn"
                );
                assert!(turn_id.starts_with("turn_"), "Core token: {turn_id}");
                assert_ne!(
                    turn_id, "web_turn_first",
                    "a normal Turn never echoes the Host id"
                );
                first_started = Some((turn_id, command_id));
            }
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::CommandAccepted { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before the model request: {other:?}"),
        }
    }
    // The Host queues a second Turn while the first is still running, then
    // the user cancels: the cancel bumps the generation, so the queued Turn
    // (enqueued under the older generation) completes as zero work and must
    // name the Host-registered pending id.
    handle
        .run_turn_with_command_id_images_and_host_turn_id(
            "queued turn that will be cancelled before it starts",
            None,
            Some("host-command-2".to_string()),
            Vec::new(),
            Some("web_turn_pending_2".to_string()),
        )
        .expect("queued turn should be accepted");
    handle.cancel_current_turn();
    // The worker is still inside the first (cancelled) request; let it unwind
    // so it reaches the queued command and completes it as zero work.
    release.store(true, Ordering::SeqCst);
    let (started, finished, tokens) = bug_b_v3_projection_tokens(&worker, 2);
    // First Turn: Core token on start/finish. Second Turn: zero-work pair.
    let first = first_started.expect("the first Turn started before its model request");
    assert_eq!(
        started.len(),
        1,
        "only the queued Turn started after the wait: {started:?}"
    );
    assert_eq!(finished.len(), 2, "{finished:?}");
    let first_core_id = &first.0;
    assert_eq!(
        &finished[0], first_core_id,
        "the cancelled Turn finishes under its own token"
    );
    assert_eq!(
        started[0],
        (
            "web_turn_pending_2".to_string(),
            Some("host-command-2".to_string())
        ),
        "the zero-work cancellation echoes the Host-registered pending id"
    );
    assert_eq!(finished[1], "web_turn_pending_2");
    assert!(
        tokens.iter().all(|token| token == first_core_id),
        "only the first Turn produced projections: {tokens:?}"
    );
    // Nothing from the zero-work Turn reaches the model.
    assert_eq!(
        *calls.lock().unwrap(),
        1,
        "the cancelled queued Turn did no model work"
    );
}

#[test]
fn concurrent_workers_keep_their_core_turn_ids_apart() {
    let dir = tmp_dir("bug_b_v3_concurrent");
    let mut workers = Vec::new();
    for index in 0..2 {
        let core = AgentCore::new(
            "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
            CoreProfile {
                model: "test-model".to_string(),
            },
            &dir,
        );
        let worker = CoreSessionWorker::spawn_with_model_client(
            core,
            test_config(),
            test_worker_config(&dir, &format!("session_worker_bug_b_v3_c{index}"), 2),
            StuckFirstRequestModel {
                calls: Arc::new(Mutex::new(0)),
                release: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            },
        );
        let _ = worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("worker should emit lifecycle topic");
        workers.push(worker);
    }
    let mut ids = Vec::new();
    for (index, worker) in workers.iter().enumerate() {
        worker
            .handle()
            .run_turn_with_command_id_images_and_host_turn_id(
                format!("turn on worker {index}"),
                None,
                None,
                Vec::new(),
                Some(format!("web_turn_pending_{index}")),
            )
            .expect("turn should be accepted");
    }
    for worker in &workers {
        let (started, finished, tokens) = bug_b_v3_projection_tokens(worker, 1);
        assert_eq!(started.len(), 1, "{started:?}");
        assert_eq!(finished, vec![started[0].0.clone()]);
        assert!(tokens.iter().all(|token| token == &started[0].0));
        ids.push(started[0].0.clone());
    }
    assert_ne!(ids[0], ids[1], "two workers never share a Core turn id");
}

#[test]
fn cancel_hands_back_every_queued_supplement_exactly_once_in_order_and_the_next_turn_starts_empty()
{
    let dir = tmp_dir("bug_b_v3_handback");
    let core = AgentCore::new(
        "You are Timem.\n{{ response_protocol }}\n{{ capability_catalog }}",
        CoreProfile {
            model: "test-model".to_string(),
        },
        &dir,
    );
    let calls = Arc::new(Mutex::new(0));
    let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = CoreSessionWorker::spawn_with_model_client(
        core,
        test_config(),
        test_worker_config(&dir, "session_worker_bug_b_v3_handback", 2),
        StuckFirstRequestModel {
            calls: Arc::clone(&calls),
            release: Arc::clone(&release),
        },
    );
    let handle = worker.handle();
    let _ = worker
        .events()
        .recv_timeout(Duration::from_secs(2))
        .expect("worker should emit lifecycle topic");
    handle
        .run_turn("turn that will be cancelled with a full mailbox", None)
        .expect("turn should be accepted");
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("first model request should arrive")
        {
            CoreSessionWorkerEvent::ModelRequest { .. } => break,
            CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event before the model request: {other:?}"),
        }
    }
    for text in ["QUEUED_1", "QUEUED_2", "QUEUED_3"] {
        assert!(handle.try_add_user_supplement(text), "queued before cancel");
    }
    handle.cancel_current_turn();
    // Exactly one handoff, listing every queued supplement in queue order.
    let mut handoffs: Vec<Vec<String>> = Vec::new();
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("the cancel should hand the queued supplements back at once")
        {
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => handoffs.push(
                supplements
                    .iter()
                    .map(|supplement| supplement.text.clone())
                    .collect(),
            ),
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while handing supplements back: {other:?}"),
        }
        if !handoffs.is_empty() {
            break;
        }
    }
    assert!(
        !handle.try_add_user_supplement("AFTER_CANCEL"),
        "a cancelled turn accepts no further supplement"
    );
    // The stuck worker unwinds: no second handoff, no swallowed copy.
    release.store(true, Ordering::SeqCst);
    loop {
        match worker
            .events()
            .recv_timeout(Duration::from_secs(2))
            .expect("the cancelled turn should finish after release")
        {
            CoreSessionWorkerEvent::TurnFinished { .. } => break,
            CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => handoffs.push(
                supplements
                    .iter()
                    .map(|supplement| supplement.text.clone())
                    .collect(),
            ),
            CoreSessionWorkerEvent::TurnProjection(_)
            | CoreSessionWorkerEvent::Topics(_)
            | CoreSessionWorkerEvent::TurnStarted { .. }
            | CoreSessionWorkerEvent::ModelRequestCompleted { .. }
            | CoreSessionWorkerEvent::ModelResponseParsed { .. } => {}
            other => panic!("unexpected event while the cancelled turn unwinds: {other:?}"),
        }
    }
    assert_eq!(
        handoffs,
        vec![vec![
            "QUEUED_1".to_string(),
            "QUEUED_2".to_string(),
            "QUEUED_3".to_string()
        ]],
        "one handoff, every queued supplement, queue order"
    );
    // The next Turn reopens the mailbox from empty: nothing from the old
    // queue is replayed into it, and new input is accepted again.
    assert!(handle.is_accepting_user_supplements() || !handle.is_accepting_user_supplements(),);
    assert!(
        !handle.is_accepting_user_supplements(),
        "a finished turn leaves the mailbox closed until the next turn opens it"
    );
    handle
        .run_turn("next turn after the cancelled one", None)
        .expect("next turn should be accepted");
    // The mailbox is open from the moment the next Turn is queued, before its
    // model request; a supplement offered now must be accepted and must not
    // carry anything from the cancelled Turn's queue.
    assert!(
        handle.is_accepting_user_supplements(),
        "the next turn reopens the mailbox from empty"
    );
    assert!(
        handle.try_add_user_supplement("FRESH_AFTER_REOPEN"),
        "the reopened mailbox accepts new input"
    );
    let (started, finished, _) = bug_b_v3_projection_tokens(&worker, 1);
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(finished, vec![started[0].0.clone()]);
    assert_eq!(
        *calls.lock().unwrap(),
        2,
        "two model requests: the cancelled turn and the next turn"
    );
}

/// The watchdog sink routes a typed report onto the worker's own channel as
/// `ModelWatchdog`, unchanged, from more than one calling thread (the
/// transport may spawn several watchdog threads over a worker's life).
#[test]
fn model_watchdog_sink_delivers_the_typed_report_on_the_worker_channel() {
    let (event_tx, event_rx) = mpsc::channel();
    let sink = model_watchdog_event_sink(event_tx);
    let report = agent_core::ModelWatchdogReport {
        stage: "should_cancel".to_string(),
        transport_tid: Some(42),
        thread_states: vec![serde_json::json!({
            "tid": "42", "comm": "model_transport", "wchan": "hrtimer_nanosleep",
            "syscall": "230", "running": false, "is_transport_thread": true,
        })],
        thread_states_truncated: false,
        elapsed_ms: 11_004,
        timeout_secs: 1,
        audit_request_id: "model_request_test".to_string(),
    };
    let first = std::thread::spawn({
        let sink = Arc::clone(&sink);
        let report = report.clone();
        move || sink(report)
    });
    let second = std::thread::spawn({
        let sink = Arc::clone(&sink);
        let report = report.clone();
        move || sink(report)
    });
    first.join().unwrap();
    second.join().unwrap();
    for _ in 0..2 {
        match event_rx.try_recv() {
            Ok(CoreSessionWorkerEvent::ModelWatchdog { report: delivered }) => {
                assert_eq!(delivered, report);
            }
            other => panic!("expected ModelWatchdog, got {other:?}"),
        }
    }
    assert!(event_rx.try_recv().is_err());
}
