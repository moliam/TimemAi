use super::*;
use crate::LongRunningCommandDecision;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

struct NeverCancelRuntime;

impl ActionRuntime for NeverCancelRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }
}

struct ToggleCancelRuntime<'a> {
    cancelled: &'a AtomicBool,
}

impl ActionRuntime for ToggleCancelRuntime<'_> {
    fn should_cancel(&mut self) -> bool {
        self.cancelled.swap(true, Ordering::Relaxed)
    }
}

#[cfg(unix)]
struct CancelAfterFileRuntime {
    path: PathBuf,
}

#[cfg(unix)]
impl ActionRuntime for CancelAfterFileRuntime {
    fn should_cancel(&mut self) -> bool {
        self.path
            .metadata()
            .map(|metadata| metadata.len() > 0)
            .unwrap_or(false)
    }
}

#[derive(Default)]
struct CaptureLongRunningStatusRuntime {
    statuses: Vec<LongRunningCommandStatus>,
}

impl ActionRuntime for CaptureLongRunningStatusRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }

    fn on_long_running_command(
        &mut self,
        status: &LongRunningCommandStatus,
    ) -> LongRunningCommandDecision {
        self.statuses.push(status.clone());
        LongRunningCommandDecision::Continue
    }
}

fn tmp_memory_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "timem_shell_exec_test_{}_{}",
        name,
        unique_shell_id("case")
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn tmp_cwd(name: &str) -> PathBuf {
    tmp_memory_dir(&format!("cwd_{name}"))
}

#[test]
fn shell_job_manager_creates_no_live_job_disk_artifacts_and_cleans_legacy_directory() {
    let dir = tmp_memory_dir("no_disk_artifacts");
    let legacy = dir.join("shell_jobs");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("jobs.jsonl"), "historical pid must not be read").unwrap();
    let store = ShellJobManager::new(&dir);
    assert!(
        !legacy.exists(),
        "known legacy directory should be removed safely"
    );
    let _ = store.spawn_background("printf clean", &dir, "diskless", "turn");
    assert!(!dir.join("shell_jobs").exists());
    let _ = store.terminate_owned_running();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn separately_constructed_manager_does_not_adopt_or_cancel_existing_jobs() {
    let dir = tmp_memory_dir("manager_isolation");
    let owner = ShellJobManager::new(&dir);
    let started = owner.spawn_background("sleep 30", &dir, "owner", "turn");
    let pid = started
        .lines()
        .find_map(|line| line.strip_prefix("pid="))
        .and_then(|value| value.split(',').next())
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap();
    let isolated = ShellJobManager::new(&dir);
    assert!(isolated.query_running_for_session("owner").is_empty());
    assert_eq!(isolated.terminate_owned_running(), 0);
    assert!(crate::os::process_group_running(pid));
    assert_eq!(owner.terminate_owned_running(), 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn foreground_large_stdout_and_stderr_are_drained_without_deadlock_and_bounded() {
    let mut runtime = NeverCancelRuntime;
    let command = format!(
        "head -c {0} /dev/zero | tr '\\0' o; head -c {0} /dev/zero | tr '\\0' e >&2",
        SHELL_OUTPUT_LIMIT_BYTES + 65536
    );
    let result = execute_one_bash_structured(&command, Path::new("."), 10_000, &mut runtime);
    assert_eq!(result.status, Some(0));
    assert_eq!(result.stdout.len(), SHELL_OUTPUT_LIMIT_BYTES);
    assert_eq!(result.stderr.len(), SHELL_OUTPUT_LIMIT_BYTES);
    assert!(result.stdout.bytes().all(|byte| byte == b'o'));
    assert!(result.stderr.bytes().all(|byte| byte == b'e'));
    assert!(!result.stdout.contains("truncated"));
    assert!(!result.stderr.contains("truncated"));
    assert_eq!(
        result.stdout_truncation,
        Some(StreamCaptureTruncation {
            original_bytes: SHELL_OUTPUT_LIMIT_BYTES + 65536,
            retained_bytes: SHELL_OUTPUT_LIMIT_BYTES,
            retained: "head",
        })
    );
    assert_eq!(
        result.stderr_truncation,
        Some(StreamCaptureTruncation {
            original_bytes: SHELL_OUTPUT_LIMIT_BYTES + 65536,
            retained_bytes: SHELL_OUTPUT_LIMIT_BYTES,
            retained: "head",
        })
    );
}

#[test]
fn unavailable_exact_process_backend_always_degrades_without_blocking() {
    for kind in [
        std::io::ErrorKind::Unsupported,
        std::io::ErrorKind::PermissionDenied,
        std::io::ErrorKind::NotFound,
        std::io::ErrorKind::Other,
    ] {
        let result = ShellJobManager::select_process_job(Err(std::io::Error::new(
            kind,
            "optional exact backend unavailable",
        )));
        assert!(result.is_none(), "{kind:?} must use process-group fallback");
    }
}

#[cfg(unix)]
#[test]
fn forced_process_group_fallback_supports_foreground_background_timeout_and_cancel() {
    let dir = tmp_memory_dir("forced_process_group_fallback");
    let mut store = ShellJobManager::new(&dir);
    store.force_process_group_fallback_for_tests();

    let foreground = store.run_with_timeout(
        "printf fallback_foreground",
        &dir,
        5000,
        "fallback-session",
        "foreground-turn",
        &mut NeverCancelRuntime,
    );
    assert!(foreground.contains("fallback_foreground"), "{foreground}");
    assert!(!foreground.contains("cgroup"), "{foreground}");
    assert!(!foreground.contains("containment"), "{foreground}");

    let background = store.spawn_background(
        "sleep 1; printf fallback_background",
        &dir,
        "fallback-session",
        "background-turn",
    );
    assert!(
        background.contains("now keeps running in background"),
        "{background}"
    );
    assert!(!background.contains("cgroup"), "{background}");
    assert!(!background.contains("containment"), "{background}");

    let timeout = store.run_with_timeout(
        "sleep 1; printf fallback_timeout",
        &dir,
        50,
        "fallback-session",
        "timeout-turn",
        &mut NeverCancelRuntime,
    );
    assert!(timeout.contains("still running"), "{timeout}");
    assert!(!timeout.contains("cgroup"), "{timeout}");
    assert!(!timeout.contains("containment"), "{timeout}");

    let child_pid_file = dir.join("fallback-child.pid");
    let command = format!(
        "bash -c 'trap \"\" TERM; tail -f /dev/null' & echo $! > {}; wait",
        shell_quote_path(&child_pid_file)
    );
    let cancelled = store.run_with_timeout(
        &command,
        &dir,
        60_000,
        "fallback-cancel-session",
        "cancel-turn",
        &mut CancelAfterFileRuntime {
            path: child_pid_file.clone(),
        },
    );
    assert!(cancelled.contains("cancelled"), "{cancelled}");
    let child_pid = fs::read_to_string(&child_pid_file)
        .expect("fallback child pid")
        .trim()
        .parse::<u32>()
        .expect("numeric fallback child pid");
    let deadline = Instant::now() + Duration::from_secs(3);
    while process_running(child_pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !process_running(child_pid),
        "fallback descendant survived cancellation"
    );

    store.terminate_owned_running();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn manager_drop_terminates_unfinished_process_group() {
    let dir = tmp_memory_dir("drop_cleanup");
    let pid = {
        let mut store = ShellJobManager::new(&dir);
        store.force_process_group_fallback_for_tests();
        let started = store.spawn_background("sleep 30", &dir, "drop", "turn");
        started
            .lines()
            .find_map(|line| line.strip_prefix("pid="))
            .and_then(|value| value.split(',').next())
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while crate::os::process_group_running(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!crate::os::process_group_running(pid));
    let _ = fs::remove_dir_all(dir);
}

fn synthetic_managed_job(delivery: ShellJobDelivery) -> ManagedShellJob {
    ManagedShellJob {
        pid: u32::MAX,
        tool_call_id: "synthetic-call".to_string(),
        kind: "timeout".to_string(),
        command: "synthetic".to_string(),
        cwd: ".".to_string(),
        session_id: "synthetic-session".to_string(),
        turn_id: "synthetic-turn".to_string(),
        created_at_ms: now_ms(),
        stdout: Arc::new(Mutex::new(BoundedShellOutput::new(false))),
        stderr: Arc::new(Mutex::new(BoundedShellOutput::new(false))),
        state: Mutex::new(ShellJobState {
            delivery,
            lifecycle: ShellJobLifecycle::Running,
            exit_published: false,
        }),
        changed: Condvar::new(),
        supervisor: Mutex::new(None),
        completion_publication: Arc::new(Mutex::new(0)),
        exit_hooks: Arc::new(Mutex::new(
            crate::shell_exec::ShellJobManagerExitHooks::default(),
        )),
        process_job: None,
        edits: None,
    }
}

#[test]
fn completion_and_timeout_handoff_have_one_state_lock_winner() {
    let promoted = synthetic_managed_job(ShellJobDelivery::Direct);
    assert!(matches!(
        promote_or_take_direct_result(&promoted),
        DirectJobDecision::Promoted
    ));
    assert_eq!(
        promoted.state.lock().unwrap().delivery,
        ShellJobDelivery::Background
    );

    let finished = synthetic_managed_job(ShellJobDelivery::Direct);
    finished.state.lock().unwrap().lifecycle = ShellJobLifecycle::Finished(FinishedShellJob {
        completion_sequence: 1,
        finished_at_ms: now_ms(),
        status: "0".to_string(),
        capture_error: None,
        stdout: "done".to_string(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "done".to_string(),
    });
    let DirectJobDecision::Finished(result) = promote_or_take_direct_result(&finished) else {
        panic!("a published result must win over timeout handoff");
    };
    assert_eq!(result.status, "0");
    assert_eq!(result.output, "done");
    assert_eq!(
        finished.state.lock().unwrap().delivery,
        ShellJobDelivery::Direct
    );
}

#[test]
fn cancellation_claim_prevents_a_second_cancellation_selection() {
    let job = synthetic_managed_job(ShellJobDelivery::Direct);
    assert!(matches!(
        cancel_or_take_direct_result(&job),
        CancelJobDecision::Cancel
    ));
    assert_eq!(
        job.state.lock().unwrap().delivery,
        ShellJobDelivery::Delivered
    );
    assert!(!job_is_cancellable(&job));
}

#[test]
fn direct_completion_is_removed_from_the_manager_index() {
    let dir = tmp_memory_dir("direct_result_removed");
    let store = ShellJobManager::new(&dir);
    let result = store.run_with_timeout_structured(
        "printf direct_done",
        &dir,
        5000,
        "direct-session",
        "direct-turn",
        "direct-call",
        false,
        &mut NeverCancelRuntime,
        None,
    );

    assert_eq!(result.status, Some(0));
    assert_eq!(result.stdout, "direct_done");
    assert_eq!(store.tracked_job_count_for_tests(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn consumed_background_completion_is_removed_from_the_manager_index() {
    let dir = tmp_memory_dir("background_result_removed");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background("printf background_done", &dir, "bg-session", "bg-turn");

    let deadline = Instant::now() + Duration::from_secs(3);
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("bg-session");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(Instant::now() < deadline, "background job did not finish");
        thread::sleep(Duration::from_millis(10));
    };

    assert_eq!(update.stdout, "background_done");
    assert_eq!(store.tracked_job_count_for_tests(), 0);
    assert!(store
        .consume_completed_for_session("bg-session")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn background_exit_elapsed_reflects_finish_time_not_delivery_time() {
    let dir = tmp_memory_dir("elapsed_finish_time");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background("sleep 0.2", &dir, "elapsed-session", "elapsed-turn");

    // Let the command finish, then deliberately delay the delivery/consume
    // step far beyond the command's real runtime. The reported elapsed_ms
    // must be measured against the supervisor's observed finish timestamp,
    // not the moment this consume call happens.
    thread::sleep(Duration::from_millis(900));
    let deadline = Instant::now() + Duration::from_secs(3);
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("elapsed-session");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(Instant::now() < deadline, "background job did not finish");
        thread::sleep(Duration::from_millis(10));
    };

    assert_eq!(update.status, "0");
    // Real runtime is ~200ms; delivery happens >=900ms after spawn. The old
    // bug computed elapsed at delivery time, so anything >=900ms proves it.
    assert!(
        update.elapsed_ms < 900,
        "elapsed_ms={} includes delivery delay; it must reflect actual finish time",
        update.elapsed_ms
    );
    assert!(
        update.elapsed_ms >= 150,
        "elapsed_ms={} below real runtime",
        update.elapsed_ms
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn one_refresh_orders_multiple_exits_by_completion_publication() {
    let dir = tmp_memory_dir("ordered_background_results");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background(
        "sleep 0.05; printf first-finished",
        &dir,
        "ordered-session",
        "ordered-turn",
    );
    let _ = store.spawn_background(
        "sleep 0.2; printf second-finished",
        &dir,
        "ordered-session",
        "ordered-turn",
    );

    // Delay observation until both terminal states can be collected together.
    thread::sleep(Duration::from_millis(500));
    let (running, updates) = store.consume_completed_for_session("ordered-session");

    assert!(running.is_empty());
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].stdout, "first-finished");
    assert_eq!(updates[1].stdout, "second-finished");
    assert!(store
        .consume_completed_for_session("ordered-session")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn read_only_running_query_never_consumes_a_terminal_update() {
    let dir = tmp_memory_dir("running_query_preserves_exit");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background("printf query-safe", &dir, "query-session", "query-turn");

    let deadline = Instant::now() + Duration::from_secs(3);
    while !store.query_running_for_session("query-session").is_empty() {
        assert!(Instant::now() < deadline, "job did not finish");
        thread::sleep(Duration::from_millis(10));
    }
    let (_, updates) = store.consume_completed_for_session("query-session");

    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].stdout, "query-safe");
    assert!(store
        .consume_completed_for_session("query-session")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn concurrent_refresh_delivers_each_terminal_update_exactly_once() {
    let dir = tmp_memory_dir("concurrent_refresh_exactly_once");
    let store = ShellJobManager::new(&dir);
    let job_count = 12;
    for index in 0..job_count {
        let _ = store.spawn_background(
            &format!("sleep 0.05; printf concurrent-{index}"),
            &dir,
            "race-session",
            "race-turn",
        );
    }

    thread::sleep(Duration::from_millis(300));
    let barrier = Arc::new(std::sync::Barrier::new(9));
    let mut readers = Vec::new();
    for _ in 0..8 {
        let store = store.clone();
        let barrier = Arc::clone(&barrier);
        readers.push(thread::spawn(move || {
            barrier.wait();
            store.consume_completed_for_session("race-session").1
        }));
    }
    barrier.wait();
    let updates = readers
        .into_iter()
        .flat_map(|reader| reader.join().expect("refresh thread"))
        .collect::<Vec<_>>();

    assert_eq!(updates.len(), job_count);
    let mut pids = updates.iter().map(|update| update.pid).collect::<Vec<_>>();
    pids.sort_unstable();
    pids.dedup();
    assert_eq!(pids.len(), job_count);
    assert!(store
        .consume_completed_for_session("race-session")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn concurrent_session_refreshes_never_cross_deliver_updates() {
    let dir = tmp_memory_dir("concurrent_session_isolation");
    let store = ShellJobManager::new(&dir);
    for index in 0..6 {
        let _ = store.spawn_background(
            &format!("sleep 0.05; printf alpha-{index}"),
            &dir,
            "session-alpha",
            "turn-alpha",
        );
        let _ = store.spawn_background(
            &format!("sleep 0.05; printf beta-{index}"),
            &dir,
            "session-beta",
            "turn-beta",
        );
    }

    thread::sleep(Duration::from_millis(300));
    let alpha_store = store.clone();
    let beta_store = store.clone();
    let alpha = thread::spawn(move || alpha_store.consume_completed_for_session("session-alpha").1)
        .join()
        .expect("alpha refresh");
    let beta = thread::spawn(move || beta_store.consume_completed_for_session("session-beta").1)
        .join()
        .expect("beta refresh");

    assert_eq!(alpha.len(), 6);
    assert_eq!(beta.len(), 6);
    assert!(alpha
        .iter()
        .all(|update| update.session_id == "session-alpha"));
    assert!(beta
        .iter()
        .all(|update| update.session_id == "session-beta"));
    assert!(store
        .consume_completed_for_session("session-alpha")
        .1
        .is_empty());
    assert!(store
        .consume_completed_for_session("session-beta")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn repeated_refresh_across_completion_windows_loses_no_jobs() {
    let dir = tmp_memory_dir("refresh_completion_windows");
    let store = ShellJobManager::new(&dir);
    let job_count = 20;
    for index in 0..job_count {
        let delay = 10 + (index % 5) * 10;
        let _ = store.spawn_background(
            &format!("sleep 0.{delay:02}; printf window-{index}"),
            &dir,
            "window-session",
            "window-turn",
        );
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut delivered = Vec::new();
    loop {
        let (running, updates) = store.consume_completed_for_session("window-session");
        delivered.extend(updates);
        if running.is_empty() && delivered.len() == job_count {
            break;
        }
        assert!(Instant::now() < deadline, "jobs did not converge");
        thread::yield_now();
    }

    assert_eq!(delivered.len(), job_count);
    let mut pids = delivered
        .iter()
        .map(|update| update.pid)
        .collect::<Vec<_>>();
    pids.sort_unstable();
    pids.dedup();
    assert_eq!(pids.len(), job_count);
    assert!(store
        .consume_completed_for_session("window-session")
        .1
        .is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn many_consumed_background_jobs_leave_no_index_growth() {
    let dir = tmp_memory_dir("many_background_results_removed");
    let store = ShellJobManager::new(&dir);
    let job_count = 32;
    for index in 0..job_count {
        let _ = store.spawn_background(
            &format!("printf job-{index}"),
            &dir,
            "many-session",
            "many-turn",
        );
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completed = 0;
    while completed < job_count {
        let (_, updates) = store.consume_completed_for_session("many-session");
        completed += updates.len();
        assert!(
            Instant::now() < deadline,
            "short background jobs did not drain"
        );
        if completed < job_count {
            thread::sleep(Duration::from_millis(10));
        }
    }

    assert_eq!(store.tracked_job_count_for_tests(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn repeated_session_cancellation_selects_a_running_job_only_once() {
    let dir = tmp_memory_dir("cancel_idempotent");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background("sleep 30", &dir, "cancel-session", "cancel-turn");

    assert_eq!(
        store.cancel_unfinished_for_session("cancel-session").len(),
        1
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while !store.query_running_for_session("cancel-session").is_empty() && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(store
        .cancel_unfinished_for_session("cancel-session")
        .is_empty());
    let _ = store.consume_completed_for_session("cancel-session");
    assert_eq!(store.tracked_job_count_for_tests(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn normal_bash_sets_noninteractive_pager_environment() {
    let mut runtime = NeverCancelRuntime;
    let result = execute_one_bash(
        "printf 'GIT_PAGER=%s\\nPAGER=%s\\nTERM=%s\\n' \"$GIT_PAGER\" \"$PAGER\" \"$TERM\"",
        1000,
        &mut runtime,
    );

    assert!(result.contains("GIT_PAGER=cat"), "{result}");
    assert!(result.contains("PAGER=cat"), "{result}");
    assert!(result.contains("TERM=dumb"), "{result}");
}

#[test]
fn normal_bash_reports_status_and_output() {
    let mut runtime = NeverCancelRuntime;
    let result = execute_one_bash("printf shell_ok", 1000, &mut runtime);
    assert!(result.contains("Action result: run_bash"));
    assert!(result.contains("Exit code: 0"));
    assert!(result.contains("shell_ok"));
}

#[test]
fn foreground_bash_preserves_stdout_and_stderr_independently() {
    let mut runtime = NeverCancelRuntime;
    let result = execute_one_bash_structured(
        "printf 'stdout-value'; printf 'stderr-value' >&2; exit 7",
        Path::new("."),
        1000,
        &mut runtime,
    );

    assert_eq!(result.status, Some(7));
    assert_eq!(result.stdout, "stdout-value");
    assert_eq!(result.stderr, "stderr-value");
    assert!(result.output.contains("stdout-value"), "{}", result.output);
    assert!(
        result.output.contains("stderr: stderr-value"),
        "{}",
        result.output
    );

    let outcome = result.to_action_outcome("run_bash");
    let evidence = outcome.bash_result.expect("structured Bash evidence");
    assert_eq!(evidence.stdout, "stdout-value");
    assert_eq!(evidence.stderr, "stderr-value");
    assert_eq!(evidence.exit_code, Some(7));
    assert_eq!(evidence.signal, None);
    assert_eq!(evidence.pid, None);
    assert_eq!(evidence.error_type, None);
}

#[test]
fn bash_command_outcomes_keep_lifecycle_separate_from_result_metadata() {
    let nonzero = BashCommandOutput {
        command: "exit 7".to_string(),
        status: Some(7),
        signal: None,
        stdout: String::new(),
        stderr: "diagnostic".to_string(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "stderr: diagnostic".to_string(),
        error: None,
        job_management: None,
        tail_out: false,
    }
    .to_action_outcome("run_bash");
    assert_eq!(nonzero.status, ActionStatus::Failed);
    let evidence = nonzero.bash_result.expect("nonzero Bash evidence");
    assert_eq!(evidence.exit_code, Some(7));
    assert_eq!(evidence.signal, None);
    assert_eq!(evidence.error_type, None);

    let signalled = BashCommandOutput {
        command: "kill -SEGV $$".to_string(),
        status: None,
        signal: Some(11),
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "<no output>".to_string(),
        error: None,
        job_management: None,
        tail_out: false,
    }
    .to_action_outcome("run_bash");
    assert_eq!(signalled.status, ActionStatus::Failed);
    let evidence = signalled.bash_result.expect("signal Bash evidence");
    assert_eq!(evidence.exit_code, None);
    assert_eq!(evidence.signal, Some(11));
    assert_eq!(evidence.error_type, None);

    let cancelled = bash_error("cancel", "cancelled").to_action_outcome("run_bash");
    assert_eq!(cancelled.status, ActionStatus::Cancelled);
    let evidence = cancelled.bash_result.expect("cancelled Bash evidence");
    assert_eq!(evidence.error_type.as_deref(), Some("Cancelled"));
    assert_eq!(evidence.pid, None);

    let invalid = bash_error("true", "invalid_timeout").to_action_outcome("run_bash");
    assert_eq!(invalid.status, ActionStatus::Failed);
    let evidence = invalid.bash_result.expect("invalid input Bash evidence");
    assert_eq!(evidence.error_type.as_deref(), Some("InvalidInput"));

    let spawn_failed = bash_error("true", "command_failed").to_action_outcome("run_bash");
    assert_eq!(spawn_failed.status, ActionStatus::Failed);
    let evidence = spawn_failed
        .bash_result
        .expect("spawn failure Bash evidence");
    assert_eq!(evidence.error_type.as_deref(), Some("SpawnFailed"));

    let timeout = BashCommandOutput {
        command: "sleep 10".to_string(),
        status: None,
        signal: None,
        stdout: "partial".to_string(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "partial".to_string(),
        error: Some("timeout_still_running:4321".to_string()),
        job_management: Some("exact".to_string()),
        tail_out: false,
    }
    .to_action_outcome("run_bash");
    assert_eq!(timeout.status, ActionStatus::BackgroundRunning);
    let evidence = timeout.bash_result.expect("timeout Bash evidence");
    assert_eq!(evidence.pid, Some(4321));
    assert!(evidence.timed_out);
    assert_eq!(evidence.pid_kind.as_deref(), Some(runtime_child_pid_kind()));
    assert_eq!(evidence.error_type, None);

    let ended_timeout = bash_error("sleep 10", "timeout").to_action_outcome("run_bash");
    assert_eq!(ended_timeout.status, ActionStatus::Timeout);
    let evidence = ended_timeout
        .bash_result
        .expect("ended timeout Bash evidence");
    assert_eq!(evidence.pid, None);
    assert!(!evidence.timed_out);
    assert_eq!(evidence.pid_kind, None);

    let running = BashCommandOutput {
        command: "build".to_string(),
        status: None,
        signal: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: String::new(),
        error: Some("long_running_still_running:9876:5000".to_string()),
        job_management: Some("exact".to_string()),
        tail_out: false,
    }
    .to_action_outcome("run_bash");
    assert_eq!(running.status, ActionStatus::BackgroundRunning);
    assert!(
        running.text.contains(LONG_RUNNING_ACTION_GUIDANCE),
        "{}",
        running.text
    );
    assert!(
        !running.text.contains("Continue the task by deciding"),
        "{}",
        running.text
    );
    let evidence = running.bash_result.expect("running Bash evidence");
    assert_eq!(evidence.pid, Some(9876));
    assert!(!evidence.timed_out);
    assert_eq!(evidence.pid_kind.as_deref(), Some(runtime_child_pid_kind()));
    assert_eq!(evidence.error_type, None);
}

#[test]
fn foreground_bash_preserves_stderr_only_and_empty_streams() {
    let mut runtime = NeverCancelRuntime;
    let stderr_only = execute_one_bash_structured(
        "printf 'stderr-only' >&2; exit 9",
        Path::new("."),
        1000,
        &mut runtime,
    );
    assert_eq!(stderr_only.status, Some(9));
    assert_eq!(stderr_only.stdout, "");
    assert_eq!(stderr_only.stderr, "stderr-only");
    assert_eq!(stderr_only.output, "stderr: stderr-only");

    let empty = execute_one_bash_structured("exit 0", Path::new("."), 1000, &mut runtime);
    assert_eq!(empty.status, Some(0));
    assert_eq!(empty.stdout, "");
    assert_eq!(empty.stderr, "");
    assert_eq!(empty.output, "<no output>");
}

#[test]
fn polling_bash_preserves_last_stdout_and_stderr_evidence() {
    let cwd = tmp_cwd("polling_split_streams");
    let mut runtime = NeverCancelRuntime;
    let outcome = execute_repeat_bash_outcome(
        "printf poll-out; printf poll-err >&2; exit 0",
        &cwd,
        &RepeatSpec {
            max_attempts: 100,
            interval_ms: 10,
            until: Some(UntilCondition::ExitCode(0)),
        },
        1000,
        false,
        &mut runtime,
    );

    assert_eq!(outcome.status, ActionStatus::Completed);
    let evidence = outcome.bash_result.expect("polling Bash evidence");
    assert_eq!(evidence.stdout, "poll-out");
    assert_eq!(evidence.stderr, "poll-err");
    assert_eq!(evidence.exit_code, Some(0));
    assert_eq!(evidence.signal, None);
}

#[test]
fn run_bash_action_results_do_not_repeat_command_text() {
    let command = "printf unique_command_marker";
    let completed = BashCommandOutput {
        command: command.to_string(),
        status: Some(0),
        signal: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "unique_command_marker".to_string(),
        error: None,
        job_management: None,
        tail_out: false,
    }
    .to_action_result("run_bash");

    assert!(!completed.contains("Command:"), "{completed}");
    assert_eq!(completed.matches(command).count(), 0, "{completed}");
    assert!(completed.contains("unique_command_marker"), "{completed}");

    let failed = BashCommandOutput {
        command: "false unique_failure_command".to_string(),
        status: Some(1),
        signal: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "<no output>".to_string(),
        error: None,
        job_management: None,
        tail_out: false,
    }
    .to_action_result("run_bash");
    assert!(!failed.contains("Command:"), "{failed}");
    assert!(!failed.contains("false unique_failure_command"), "{failed}");

    let timed_out = BashCommandOutput {
        command: "sleep 123 unique_timeout_command".to_string(),
        status: None,
        signal: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: String::new(),
        error: Some("timeout_still_running:12345".to_string()),
        job_management: Some("exact".to_string()),
        tail_out: false,
    }
    .to_action_result("run_bash");
    assert!(!timed_out.contains("Command:"), "{timed_out}");
    assert!(
        !timed_out.contains("sleep 123 unique_timeout_command"),
        "{timed_out}"
    );
}

#[test]
fn bash_result_builder_preserves_raw_output_for_the_model_result_gate() {
    let output = format!("{} alpha beta gamma", "x".repeat(33_000));
    let result = BashCommandOutput {
        command: "printf long-output".to_string(),
        status: Some(0),
        signal: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output,
        error: None,
        job_management: None,
        tail_out: false,
    }
    .to_action_result("run_bash");

    let rendered_output = result.split_once("Return:\n").unwrap().1;
    assert_eq!(
        rendered_output,
        format!("{} alpha beta gamma", "x".repeat(33_000))
    );
    assert!(!rendered_output.contains("!!!Too long,"));
}

#[cfg(unix)]
#[test]
fn normal_bash_contains_child_sigsegv_and_accepts_follow_up_command() {
    let mut runtime = NeverCancelRuntime;
    // Linux may synchronously hand a crashing process to its core-dump
    // collector before wait(2) reports the signal. Keep this test focused on
    // signal containment instead of relying on a macOS-sized timeout.
    let crashed = execute_one_bash("kill -SEGV $$", 10_000, &mut runtime);
    assert!(crashed.contains("process signal"), "{crashed}");
    assert!(crashed.contains("Signal: 11"), "{crashed}");

    let follow_up = execute_one_bash("printf still_alive", 1000, &mut runtime);
    assert!(follow_up.contains("Exit code: 0"), "{follow_up}");
    assert!(follow_up.contains("still_alive"), "{follow_up}");
}

#[test]
fn normal_bash_timeout_is_bounded() {
    let mut runtime = NeverCancelRuntime;
    let result = execute_one_bash("sleep 2", 1000, &mut runtime);
    assert!(result.contains("Timem stopped waiting"), "{result}");
    assert!(
        result.contains("does not by itself mean the process was killed"),
        "{result}"
    );
}

#[test]
fn normal_bash_rejects_non_positive_timeout() {
    let mut runtime = NeverCancelRuntime;
    let marker = tmp_memory_dir("invalid_timeout").join("marker.txt");
    let command = format!("printf should_not_run > {}", marker.display());
    let result = execute_one_bash(&command, -1, &mut runtime);
    assert!(
        result.contains("timeout_ms must be a positive integer"),
        "{result}"
    );
    assert!(!result.contains("Exit code: 0"), "{result}");
    assert!(!marker.exists(), "{result}");
}

#[test]
fn normal_bash_positive_timeout_reports_long_running_status_to_runtime() {
    let mut runtime = CaptureLongRunningStatusRuntime::default();
    let result = execute_one_bash_structured_with_prompt_after(
        "sleep 1; printf finished",
        Path::new("."),
        5000,
        &mut runtime,
        Duration::from_millis(50),
    )
    .to_action_result("run_bash");

    assert!(result.contains("Exit code: 0"), "{result}");
    assert!(result.contains("finished"), "{result}");
    assert!(!runtime.statuses.is_empty());
    let status = &runtime.statuses[0];
    assert_eq!(status.action, "run_bash");
    assert_eq!(status.command, "sleep 1; printf finished");
    assert_ne!(status.pid, 0);
    assert_eq!(status.timeout_ms, Some(5000));
    assert!(status.elapsed >= Duration::from_millis(50));
}

#[cfg(unix)]
#[test]
fn normal_bash_cancel_terminates_the_entire_process_group() {
    let cwd = tmp_cwd("cancel_process_group");
    let child_pid_file = cwd.join("child.pid");
    let command = format!(
        "bash -c 'trap \"\" TERM; tail -f /dev/null' & echo $! > {}; wait",
        shell_quote_path(&child_pid_file)
    );
    let mut runtime = CancelAfterFileRuntime {
        path: child_pid_file.clone(),
    };

    let started = Instant::now();
    let result = execute_one_bash_structured(&command, &cwd, 60_000, &mut runtime)
        .to_action_result("run_bash");

    assert!(result.contains("cancelled before it completed"), "{result}");
    assert!(started.elapsed() < Duration::from_secs(3));
    let child_pid = fs::read_to_string(&child_pid_file)
        .expect("child pid should be recorded before cancellation")
        .trim()
        .parse::<u32>()
        .expect("child pid should be numeric");
    thread::sleep(Duration::from_millis(100));
    assert!(
        !process_running(child_pid),
        "descendant process {child_pid} survived run_bash cancellation"
    );
}

#[test]
fn successful_run_bash_status_is_independent_of_output_words() {
    let store = ShellJobManager::new(&tmp_memory_dir("status_words"));
    let cwd = tmp_cwd("status_words");
    let result = execute_run_bash(
        "printf 'timeout documentation\\nerror: example\\ncancelled text\\n'",
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );

    let ActionExecution::Completed(outcome) = result else {
        panic!("approve mode should execute directly");
    };
    assert_eq!(outcome.status, ActionStatus::Completed);
    assert!(
        outcome.text.contains("timeout documentation"),
        "{}",
        outcome.text
    );
    assert!(outcome.text.contains("error: example"), "{}", outcome.text);
    assert!(outcome.text.contains("cancelled text"), "{}", outcome.text);
}

#[test]
fn normal_run_bash_rejects_long_sleep_commands() {
    let store = ShellJobManager::new(&tmp_memory_dir("long_sleep_guard"));
    let cwd = tmp_cwd("long_sleep_guard");
    let result = execute_run_bash(
        "sleep 90 && printf done",
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Failed);
            assert!(
                outcome.text.contains("long sleep in normal mode"),
                "{}",
                outcome.text
            );
            assert!(outcome.text.contains("interval_ms"));
            let evidence = outcome
                .bash_result
                .expect("rejected run_bash must retain structured evidence");
            assert_eq!(evidence.error_type.as_deref(), Some("InvalidInput"));
            assert_eq!(evidence.exit_code, None);
            assert_eq!(evidence.signal, None);
            assert_eq!(evidence.pid, None);
        }
        ActionExecution::NeedsApproval(_) => {
            panic!("long sleep should be rejected before approval")
        }
    }
}

#[test]
fn sleep_scan_treats_heredoc_and_quoted_text_as_data() {
    // Sample command text embedded in a quoted heredoc body must not trip
    // the long-sleep scan; a real executable long sleep still must.
    let store = ShellJobManager::new(&tmp_memory_dir("sleep_scan_data"));
    let cwd = tmp_cwd("sleep_scan_data");
    let fixture = "cat > /tmp/t.rs <<'EOF'\nassert!(validate(\"sleep 30 &\").is_err());\nEOF";
    let result = execute_run_bash(
        fixture,
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_ne!(outcome.status, ActionStatus::Failed, "{}", outcome.text);
        }
        ActionExecution::NeedsApproval(_) => panic!("fixture write should pass the sleep scan"),
    }
    // A real long sleep in executable position is still rejected.
    let rejected = execute_run_bash(
        "echo start; sleep 45",
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match rejected {
        ActionExecution::Completed(outcome) => {
            assert!(
                outcome.text.contains("long sleep in normal mode"),
                "{}",
                outcome.text
            );
        }
        ActionExecution::NeedsApproval(_) => panic!("long sleep should be rejected"),
    }
}

#[test]
fn normal_run_bash_allows_short_sleep_commands() {
    let store = ShellJobManager::new(&tmp_memory_dir("short_sleep_guard"));
    let cwd = tmp_cwd("short_sleep_guard");
    let result = execute_run_bash(
        "sleep 1; printf done",
        &cwd,
        false,
        3000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Completed);
            assert!(outcome.text.contains("Exit code: 0"));
            assert!(outcome.text.contains("done"));
        }
        ActionExecution::NeedsApproval(_) => panic!("approve mode should not request approval"),
    }
}

#[test]
fn run_bash_poll_mode_finishes_when_command_exits_zero() {
    let dir = tmp_memory_dir("poll_success");
    let marker = dir.join("ready.flag");
    let command = format!(
        "test -f {} || (touch {}; exit 1)",
        shell_quote_path(&marker),
        shell_quote_path(&marker)
    );
    let mut runtime = NeverCancelRuntime;
    let outcome = execute_repeat_bash_outcome(
        &command,
        &dir,
        &RepeatSpec {
            max_attempts: 5,
            interval_ms: 1000,
            until: Some(UntilCondition::ExitCode(0)),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(outcome.status, ActionStatus::Completed);
    assert!(
        outcome.text.contains("Action result: run_bash"),
        "{}",
        outcome.text
    );
    assert!(
        outcome.text.contains("Repeat state: satisfied"),
        "{}",
        outcome.text
    );
    assert!(outcome.text.contains("Attempts: 2"), "{}", outcome.text);
    assert!(
        outcome.text.contains("Observed: exit_code = exit 0"),
        "{}",
        outcome.text
    );
    assert_eq!(
        outcome
            .runtime_metadata
            .get("repeat_state")
            .and_then(|v| v.as_str()),
        Some("satisfied")
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn run_bash_repeat_mode_exhausts_when_until_never_holds() {
    let mut runtime = NeverCancelRuntime;
    let cwd = tmp_cwd("repeat_exhausted");
    let outcome = execute_repeat_bash_outcome(
        "printf waiting; exit 7",
        &cwd,
        &RepeatSpec {
            max_attempts: 3,
            interval_ms: 10,
            until: Some(UntilCondition::ExitCode(0)),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(outcome.status, ActionStatus::Timeout);
    assert!(
        outcome.text.contains("Repeat state: exhausted"),
        "{}",
        outcome.text
    );
    assert!(
        outcome.text.contains("Stop condition: exit_code 0"),
        "{}",
        outcome.text
    );
    assert!(
        outcome.text.contains("Observed: exit_code = exit 7"),
        "{}",
        outcome.text
    );
    assert!(
        outcome.text.contains("Last attempt exit code: 7"),
        "{}",
        outcome.text
    );
    assert!(outcome.text.contains("waiting"), "{}", outcome.text);
    assert!(
        outcome.text.contains(
            "exit_code is from the last cmd attempt; repeat does not know the waited task's own exit code"
        ),
        "{}",
        outcome.text
    );
    assert_eq!(
        outcome
            .runtime_metadata
            .get("repeat_attempts")
            .and_then(|v| v.as_u64()),
        Some(3)
    );
    assert_eq!(
        outcome
            .runtime_metadata
            .get("observed_value")
            .and_then(|v| v.as_str()),
        Some("exit 7")
    );
    let evidence = outcome
        .bash_result
        .expect("exhausted repeat must retain structured evidence");
    assert_eq!(evidence.exit_code, Some(7));
}

#[test]
fn run_bash_repeat_without_until_runs_exactly_n_attempts() {
    let mut runtime = NeverCancelRuntime;
    let cwd = tmp_cwd("repeat_exact");
    let marker = cwd.join("count.flag");
    let marker_path = shell_quote_path(&marker);
    let outcome = execute_repeat_bash_outcome(
        &format!("printf x >> {marker_path}; exit 1"),
        &cwd,
        &RepeatSpec {
            max_attempts: 3,
            interval_ms: 10,
            until: None,
        },
        1000,
        false,
        &mut runtime,
    );
    // Every attempt exited non-zero, but no until condition was given: the
    // loop ran exactly `repeat` times and reports Completed, not Timeout.
    assert_eq!(outcome.status, ActionStatus::Completed);
    assert_eq!(
        outcome
            .runtime_metadata
            .get("repeat_attempts")
            .and_then(|v| v.as_u64()),
        Some(3)
    );
    assert_eq!(
        outcome
            .runtime_metadata
            .get("repeat_state")
            .and_then(|v| v.as_str()),
        Some("completed")
    );
    assert!(
        outcome.text.contains("ran every requested attempt"),
        "{}",
        outcome.text
    );
    assert_eq!(fs::read_to_string(&marker).unwrap(), "xxx");
}

#[test]
fn run_bash_repeat_until_command_and_file_conditions_evaluate_after_attempt() {
    let mut runtime = NeverCancelRuntime;
    let cwd = tmp_cwd("repeat_conditions");
    let present = cwd.join("present.flag");
    let absent = cwd.join("absent.flag");
    fs::write(&present, "ready").unwrap();

    let file_exists = execute_repeat_bash_outcome(
        "true",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::FileExists(present.display().to_string())),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(file_exists.status, ActionStatus::Completed);
    assert!(
        file_exists
            .text
            .contains("Observed: file_exists = exists=true"),
        "{}",
        file_exists.text
    );

    let file_absent = execute_repeat_bash_outcome(
        "true",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::FileAbsent(absent.display().to_string())),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(file_absent.status, ActionStatus::Completed);
    assert!(
        file_absent
            .text
            .contains("Observed: file_absent = exists=false"),
        "{}",
        file_absent.text
    );

    let never_absent = execute_repeat_bash_outcome(
        "true",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::FileAbsent(present.display().to_string())),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(never_absent.status, ActionStatus::Timeout);
    assert!(
        never_absent
            .text
            .contains("Observed: file_absent = exists=true"),
        "{}",
        never_absent.text
    );

    let check = execute_repeat_bash_outcome(
        "true",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::Command(format!(
                "test -f {}",
                shell_quote_path(&present)
            ))),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(check.status, ActionStatus::Completed);
    assert!(
        check.text.contains("Observed: command = exit 0"),
        "{}",
        check.text
    );

    let output = execute_repeat_bash_outcome(
        "printf 'ready-marker'",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::OutputContains("ready-marker".to_string())),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(output.status, ActionStatus::Completed);
    assert!(
        output
            .text
            .contains("Observed: output_contains = contains=true"),
        "{}",
        output.text
    );

    // A background child that exits is observable through process_exited.
    let mut child = Command::new(crate::os::BASH_EXECUTABLE)
        .arg("-lc")
        .arg("exit 0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn short-lived child");
    let pid = child.id();
    let _ = child.wait();
    let exited = execute_repeat_bash_outcome(
        "true",
        &cwd,
        &RepeatSpec {
            max_attempts: 2,
            interval_ms: 10,
            until: Some(UntilCondition::ProcessExited(pid)),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(exited.status, ActionStatus::Completed);
    assert!(
        exited.text.contains("Observed: process_exited = exited"),
        "{}",
        exited.text
    );
}

#[test]
fn run_bash_poll_mode_can_be_cancelled_during_wait() {
    let cancelled = AtomicBool::new(false);
    let mut runtime = ToggleCancelRuntime {
        cancelled: &cancelled,
    };
    let cwd = tmp_cwd("poll_cancel");
    let outcome = execute_repeat_bash_outcome(
        "exit 1",
        &cwd,
        &RepeatSpec {
            max_attempts: 10,
            interval_ms: 1000,
            until: Some(UntilCondition::ExitCode(0)),
        },
        1000,
        false,
        &mut runtime,
    );
    assert_eq!(outcome.status, ActionStatus::Cancelled);
    assert!(
        outcome.text.contains("Repeat state: cancelled"),
        "{}",
        outcome.text
    );
    let evidence = outcome
        .bash_result
        .expect("cancelled repeat must retain structured evidence");
    assert_eq!(evidence.error_type.as_deref(), Some("Cancelled"));
    assert_eq!(evidence.pid, None);
}

#[test]
fn run_bash_repeat_mode_requests_user_approval_in_ask_mode() {
    let store = ShellJobManager::new(&tmp_memory_dir("poll_approval"));
    let cwd = tmp_cwd("poll_approval");
    let result = execute_run_bash(
        "test -f /tmp/timem_poll_marker",
        &cwd,
        false,
        5000,
        Some(RepeatSpec {
            max_attempts: 5,
            interval_ms: 10,
            until: Some(UntilCondition::ExitCode(0)),
        }),
        BashApprovalMode::Ask,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::NeedsApproval(pending) => {
            assert_eq!(pending.request.action, "run_bash");
            assert_eq!(pending.request.risk, "local_command_execution");
        }
        other => panic!("expected run_bash approval request, got {other:?}"),
    }
}

fn repeat_action(input: serde_json::Value) -> ActionExecution {
    let memory_dir = tmp_memory_dir("repeat_action_input");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        &memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: "repeat-input".to_string(),
        raw_input: input,
    };
    let result = execute_run_bash_action(&mut core, &action, &mut NeverCancelRuntime);
    let _ = fs::remove_dir_all(memory_dir);
    result
}

fn rejected_reason(result: ActionExecution) -> String {
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Failed, "{}", outcome.text);
            assert_eq!(
                outcome.bash_result.and_then(|e| e.error_type).as_deref(),
                Some("InvalidInput"),
                "{}",
                outcome.text
            );
            outcome.text
        }
        other => panic!("expected a rejected repeat action, got {other:?}"),
    }
}

#[test]
fn run_bash_repeat_input_requires_repeat_interval_and_single_until() {
    // interval_ms without repeat.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "interval_ms": 10
    })));
    assert!(
        text.contains("interval_ms and until are only valid with repeat"),
        "{text}"
    );

    // until without repeat.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "until": {"exit_code": 0}
    })));
    assert!(
        text.contains("interval_ms and until are only valid with repeat"),
        "{text}"
    );

    // repeat without interval_ms.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3
    })));
    assert!(text.contains("repeat needs interval_ms"), "{text}");

    // repeat above the bound.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 1001, "interval_ms": 10
    })));
    assert!(text.contains("repeat must be at most 1000"), "{text}");

    // More than one until condition.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10,
        "until": {"exit_code": 0, "file_exists": "/tmp/x"}
    })));
    assert!(
        text.contains(
            "until must contain exactly one condition, but received exit_code, file_exists"
        ),
        "{text}"
    );

    // Empty until object.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10, "until": {}
    })));
    assert!(
        text.contains("until must contain exactly one condition"),
        "{text}"
    );

    // Unknown until key.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10, "until": {"regex": "x"}
    })));
    assert!(text.contains("until.regex_unsupported"), "{text}");

    // Wrong value type.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10, "until": {"exit_code": "zero"}
    })));
    assert!(
        text.contains("until.exit_code must be an integer exit code"),
        "{text}"
    );

    // repeat together with background.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10, "until": {"exit_code": 0}, "background": true
    })));
    assert!(
        text.contains("Repeat mode and background mode cannot be combined"),
        "{text}"
    );

    // A mutating until.command is rejected before execution.
    let text = rejected_reason(repeat_action(serde_json::json!({
        "cmd": "true", "repeat": 3, "interval_ms": 10,
        "until": {"command": "rm -rf /"}
    })));
    assert!(text.contains("until.command was rejected"), "{text}");
}

#[test]
fn run_bash_rejects_removed_loop_cmd_input_as_undefined_parameter() {
    let registry = crate::CapabilityRegistry::builtin_for_host(
        crate::CapabilityHostProfile::with_local_command_execution(),
    );
    let error = registry
        .validate_action_input(
            "run_bash",
            &serde_json::json!({"loop_cmd": "test -f done", "interval_ms": 10}),
        )
        .unwrap_err();
    assert_eq!(error, "input.loop_cmd_unsupported; allowed keys: background, cmd, command, edit, interval_ms, repeat, tail_out, timeout_ms, until");
}

#[test]
fn polling_bash_waits_until_async_file_appears() {
    let dir = tmp_memory_dir("poll_async_file");
    let flag = dir.join("done.flag");
    let flag_path = shell_quote_path(&flag);
    let mut runtime = NeverCancelRuntime;
    let _ = fs::remove_file(&flag);
    let mut child = Command::new(crate::os::BASH_EXECUTABLE)
        .arg("-lc")
        .arg(format!("sleep 0.3; touch {flag_path}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn delayed flag creator");

    let started = Instant::now();
    let outcome = execute_repeat_bash_outcome(
        &format!("test -f {flag_path}"),
        &dir,
        &RepeatSpec {
            max_attempts: 20,
            interval_ms: 100,
            until: Some(UntilCondition::ExitCode(0)),
        },
        1000,
        false,
        &mut runtime,
    );
    let elapsed = started.elapsed();

    assert_eq!(outcome.status, ActionStatus::Completed);
    assert!(
        outcome.text.contains("Repeat state: satisfied"),
        "{}",
        outcome.text
    );
    assert!(
        outcome.text.contains("Stop condition: exit_code 0"),
        "{}",
        outcome.text
    );
    assert!(
        elapsed >= Duration::from_millis(200),
        "poll should wait for asynchronous file creation, elapsed={elapsed:?}\n{}",
        outcome.text
    );
    assert!(
        elapsed < Duration::from_millis(1500),
        "poll should return soon after condition succeeds, elapsed={elapsed:?}\n{}",
        outcome.text
    );
    let _ = child.wait();
}
#[test]
fn background_job_reports_pid_and_running_list_until_exit() {
    let dir = tmp_memory_dir("background_job");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background(
        "sleep 1; printf background_ok; printf background_err >&2",
        &dir,
        "session_a",
        "turn_a",
    );
    assert!(
        started.contains("now keeps running in background"),
        "{started}"
    );
    assert!(!started.contains("Process containment:"), "{started}");
    assert!(!started.contains("cgroup v2"), "{started}");
    let pid = started
        .lines()
        .find_map(|line| line.strip_prefix("pid="))
        .and_then(|rest| rest.split(',').next())
        .and_then(|pid| pid.parse::<u32>().ok())
        .unwrap();
    let running = store.query_running_for_session("session_a");
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].pid, pid);
    assert_eq!(running[0].kind, "background");
    #[cfg(target_os = "linux")]
    {
        let notes = &running[0].notes;
        assert!(
            notes.starts_with("cgroup: ") || notes.contains(&format!("/proc/{pid}/cgroup")),
            "{notes}"
        );
        if let Some(path) = notes.strip_prefix("cgroup: ") {
            assert!(
                std::path::Path::new(path).join("cgroup.procs").is_file(),
                "{notes}"
            );
        }
    }

    let mut running = Vec::new();
    let mut updates = Vec::new();
    let wait_started = Instant::now();
    while wait_started.elapsed() < Duration::from_secs(5) {
        (running, updates) = store.consume_completed_for_session("session_a");
        if running.is_empty() && !updates.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(running.is_empty(), "background job should have exited");
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].pid, pid);
    assert_eq!(updates[0].description(), "background job");
    assert_eq!(updates[0].status, "0");
    assert_eq!(updates[0].stdout, "background_ok");
    assert_eq!(updates[0].stderr, "background_err");
    assert_eq!(updates[0].output, "background_ok\nstderr: background_err");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn timeout_job_reports_pid_and_later_exit_update() {
    let dir = tmp_memory_dir("timeout_job");
    let store = ShellJobManager::new(&dir);
    let mut runtime = NeverCancelRuntime;
    let result = store.run_with_timeout(
        "printf started; sleep 1; printf done",
        &dir,
        100,
        "session_a",
        "turn_a",
        &mut runtime,
    );
    assert!(result.contains("timeout, but is still running"), "{result}");
    assert!(result.contains("process was not killed"), "{result}");
    assert!(result.contains("no final exit code yet"), "{result}");
    assert!(!result.contains("Process containment:"), "{result}");
    assert!(!result.contains("cgroup v2"), "{result}");
    let pid = result
        .lines()
        .find_map(|line| line.strip_prefix("pid="))
        .and_then(|rest| rest.split(',').next())
        .and_then(|pid| pid.parse::<u32>().ok())
        .expect("pid");

    let running = store.query_running_for_session("session_a");
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].pid, pid);
    assert_eq!(running[0].kind, "timeout");

    let mut running = Vec::new();
    let mut updates = Vec::new();
    let wait_started = Instant::now();
    while wait_started.elapsed() < Duration::from_secs(3) {
        (running, updates) = store.consume_completed_for_session("session_a");
        if running.is_empty() && !updates.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(running.is_empty(), "timed-out job should eventually exit");
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].pid, pid);
    assert_eq!(updates[0].description(), "old timeout job");
    assert_eq!(updates[0].status, "0");
    assert_eq!(updates[0].stdout, "starteddone");
    assert_eq!(updates[0].stderr, "");
    assert_eq!(updates[0].output, "starteddone");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn timed_out_job_keeps_owned_setsid_descendant_until_explicit_cancellation() {
    let dir = tmp_memory_dir("timeout_cgroup_cancel_after_launcher");
    let store = ShellJobManager::new(&dir);
    let descendant_pid_file = dir.join("descendant.pid");
    let command = format!(
        r#"setsid --fork sh -c 'printf %s $$ > {}; sleep 60'; exit 0"#,
        shell_quote_path(&descendant_pid_file)
    );
    let mut runtime = NeverCancelRuntime;
    let result = store.run_with_timeout(
        &command,
        &dir,
        100,
        "timeout-cgroup-session",
        "timeout-cgroup-turn",
        &mut runtime,
    );
    assert!(result.contains("timeout, but is still running"), "{result}");
    let descendant_pid = fs::read_to_string(&descendant_pid_file)
        .expect("setsid descendant pid file")
        .trim()
        .parse::<u32>()
        .expect("numeric descendant pid");
    let still_executing = |pid: u32| {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| stat.rsplit_once(") ").map(|(_, tail)| tail.to_string()))
            .and_then(|tail| tail.split_whitespace().next().map(str::to_string))
            .is_some_and(|state| state != "Z" && state != "X")
    };

    assert!(
        still_executing(descendant_pid),
        "timeout must hand off, not kill owned setsid descendant {descendant_pid}"
    );
    assert_eq!(
        store
            .cancel_unfinished_for_session("timeout-cgroup-session")
            .len(),
        1
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    while still_executing(descendant_pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !still_executing(descendant_pid),
        "owned setsid descendant {descendant_pid} survived explicit cancellation"
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while !store
        .query_running_for_session("timeout-cgroup-session")
        .is_empty()
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(store
        .query_running_for_session("timeout-cgroup-session")
        .is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn timeout_job_supports_heredoc_with_backticks() {
    let dir = tmp_memory_dir("timeout_heredoc_backticks");
    let store = ShellJobManager::new(&dir);
    let mut runtime = NeverCancelRuntime;
    let result = store.run_with_timeout(
        "cat <<'EOF'\nline with `shell supervisor` backticks\nEOF",
        &dir,
        5000,
        "session_a",
        "turn_a",
        &mut runtime,
    );
    assert!(result.contains("Exit code: 0"), "{result}");
    assert!(
        result.contains("line with `shell supervisor` backticks"),
        "{result}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn background_job_supports_heredoc_with_backticks() {
    let dir = tmp_memory_dir("background_heredoc_backticks");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background(
        "cat <<'EOF'\nbackground `shell supervisor` output\nEOF",
        &dir,
        "session_a",
        "turn_a",
    );
    assert!(
        started.contains("now keeps running in background"),
        "{started}"
    );

    let mut updates = Vec::new();
    let wait_started = Instant::now();
    while wait_started.elapsed() < Duration::from_secs(3) {
        let (running_now, updates_now) = store.consume_completed_for_session("session_a");
        updates = updates_now;
        if running_now.is_empty() && !updates.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].status, "0");
    assert_eq!(updates[0].output, "background `shell supervisor` output");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn supervisor_reaps_sigsegv_background_job_and_reports_signal_transition() {
    let dir = tmp_memory_dir("background_sigsegv");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background("kill -SEGV $$", &dir, "session_signal", "turn_signal");
    assert!(
        started.contains("now keeps running in background"),
        "{started}"
    );

    let mut updates = Vec::new();
    let wait_started = Instant::now();
    while wait_started.elapsed() < Duration::from_secs(3) {
        let (running, current_updates) = store.consume_completed_for_session("session_signal");
        updates = current_updates;
        if running.is_empty() && !updates.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(updates.len(), 1, "signal exit must produce one update");
    assert_eq!(updates[0].status, "signal:11");
    assert!(store.query_running_for_session("session_signal").is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tracked_job_preserves_complex_shell_syntax_without_runtime_wrapper() {
    let dir = tmp_memory_dir("tracked_complex_shell_syntax");
    let store = ShellJobManager::new(&dir);
    let mut runtime = NeverCancelRuntime;
    let result = store.run_with_timeout(
            "x='brace ok'; (printf '%s\\n' \"$x\"); { printf '%s\\n' group; }; cat <<'EOF'\nliteral `backticks` and $(not expanded)\nEOF",
            &dir,
            5000,
            "session_a",
            "turn_a",
            &mut runtime,
        );
    assert!(result.contains("Exit code: 0"), "{result}");
    assert!(result.contains("brace ok"), "{result}");
    assert!(result.contains("group"), "{result}");
    assert!(
        result.contains("literal `backticks` and $(not expanded)"),
        "{result}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tracked_job_runs_real_bash_syntax() {
    let dir = tmp_memory_dir("tracked_real_bash_syntax");
    let store = ShellJobManager::new(&dir);
    let mut runtime = NeverCancelRuntime;
    let result = store.run_with_timeout(
        "arr=(alpha beta); [[ ${arr[1]} == beta ]] && printf '%s\\n' \"${arr[1]}\"",
        &dir,
        5000,
        "session_a",
        "turn_a",
        &mut runtime,
    );
    assert!(result.contains("Exit code: 0"), "{result}");
    assert!(result.contains("beta"), "{result}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn background_bash_sets_noninteractive_pager_environment() {
    let dir = tmp_memory_dir("background_pager_environment");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background(
        "printf 'GIT_PAGER=%s\\nPAGER=%s\\nTERM=%s\\n' \"$GIT_PAGER\" \"$PAGER\" \"$TERM\"",
        &dir,
        "session_env",
        "turn_env",
    );
    assert!(
        started.contains("now keeps running in background"),
        "{started}"
    );

    let started_wait = Instant::now();
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("session_env");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(
            started_wait.elapsed() < Duration::from_secs(3),
            "background environment command did not finish"
        );
        thread::sleep(Duration::from_millis(20));
    };

    assert_eq!(update.status, "0");
    assert!(update.output.contains("GIT_PAGER=cat"), "{}", update.output);
    assert!(update.output.contains("PAGER=cat"), "{}", update.output);
    assert!(update.output.contains("TERM=dumb"), "{}", update.output);
    let _ = fs::remove_dir_all(dir);
}
#[test]
fn process_running_treats_zombie_as_not_running() {
    let mut child = Command::new(crate::os::BASH_EXECUTABLE)
        .arg("-lc")
        .arg("exit 0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn short child");
    let pid = child.id();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) && process_running(pid) {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !process_running(pid),
        "exited child pid {pid} should not be reported as running"
    );
    let _ = child.wait();
}
#[test]
fn shutdown_terminates_shell_jobs_owned_by_this_manager() {
    let dir = tmp_memory_dir("owned_shutdown");
    let store = ShellJobManager::new(&dir);
    let _ = store.spawn_background("sleep 30", &dir, "session_owned", "turn_a");

    assert_eq!(store.terminate_owned_running(), 1);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !store.query_running_for_session("session_owned").is_empty() && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(store.query_running_for_session("session_owned").is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn managed_shell_job_pid_is_a_distinct_runtime_child_process_group() {
    let dir = tmp_memory_dir("managed_child_group");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background_outcome(
        "sleep 30",
        &dir,
        "managed-session",
        "managed-turn",
        "test_call",
        false,
        crate::file_edits::EditContext::default(),
    );
    let evidence = started.bash_result.expect("managed child evidence");
    let pid = evidence.pid.expect("managed child pid");

    assert_ne!(pid, std::process::id());
    assert!(is_runtime_child_pid(pid));
    assert_eq!(
        evidence.pid_kind.as_deref(),
        Some("runtime_child_process_group")
    );

    assert_eq!(
        store.cancel_unfinished_for_session("managed-session").len(),
        1
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn terminate_process_ignores_missing_pid_without_signalling_broadly() {
    let missing_pid = i32::MAX as u32;
    terminate_process(missing_pid);
    assert_eq!(unsafe { libc::kill(libc::getpid(), 0) }, 0);
}

#[test]
fn running_job_list_context_uses_pid_kind_and_command() {
    let dir = tmp_memory_dir("running_context");
    let store = ShellJobManager::new(&dir);

    let _ = store.spawn_background("sleep 10", &dir, "session_owned", "turn_a");
    let _ = store.spawn_background("sleep 10", &dir, "session_other", "turn_a");
    let context = store
        .running_job_list_context("session_owned")
        .expect("running context");

    assert!(context.starts_with("RUNNING JOB LIST:"), "{context}");
    assert!(context.contains("background job"), "{context}");
    assert!(context.contains("cmd=sleep 10"), "{context}");
    assert!(context.contains(LONG_RUNNING_ACTION_GUIDANCE), "{context}");
    assert!(
        !context.contains("Continue the task by deciding"),
        "{context}"
    );
    assert!(!context.contains("session_other"), "{context}");
    for job in store.query_running_for_session("session_owned") {
        terminate_process(job.pid);
    }
    for job in store.query_running_for_session("session_other") {
        terminate_process(job.pid);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bash_validation_rejects_empty_and_allows_long_commands() {
    assert_eq!(
        validate_bash_request(""),
        Err("command_required".to_string())
    );
    let huge = "x".repeat(2001);
    assert!(validate_bash_request(&huge).is_ok());
    assert!(validate_bash_request("printf ok").is_ok());
}

#[test]
fn shell_lifecycle_validation_ignores_heredoc_body_content() {
    // Heredoc bodies are data, not shell syntax: ampersands, quotes, and
    // detach keywords inside the body must not trip the scanners.
    assert!(validate_bash_lifecycle(
        "cat > /tmp/t.py <<'EOF'\ns = &format!(\"{stamp}\")\nsetsid & sleep 30\nEOF\necho done",
        false
    )
    .is_ok());
    assert!(
        validate_bash_request("cat > /tmp/t.py <<'EOF'\ns = &format!(\"{stamp}\")\nEOF").is_ok()
    );
    // <<- variant with tab-indented terminator.
    assert!(validate_bash_lifecycle(
        "cat <<-EOF\n\tdata with & and setsid text\n\tEOF\necho ok",
        false
    )
    .is_ok());
    // POSIX allows blanks between `<<`/`<<-` and the delimiter word; the
    // body stays data and its `&` must not reach the background detector.
    assert!(validate_bash_lifecycle(
        "cat > /tmp/t.py << 'EOF'\ns = &format!(\"{stamp}\")\nsetsid & sleep 30\nEOF\necho done",
        false
    )
    .is_ok());
    assert!(validate_bash_lifecycle(
        "cat <<- 'EOF'\n\tdata with & and setsid\n\tEOF\necho ok",
        false
    )
    .is_ok());
    // A real background launch after a heredoc is still rejected.
    assert_eq!(
        validate_bash_lifecycle("cat <<'EOF'\nbody\nEOF\nsleep 30 &", false),
        Err("unmanaged_background_process".to_string())
    );
    // Detach keywords are no longer rejected: OS-level containment
    // (subreaper/job object) covers escapees; semantic scanning is guidance.
    assert!(validate_bash_lifecycle(
        "cat <<'EOF'\nmentions setsid in body\nEOF\nsetsid sleep 30",
        true
    )
    .is_ok());

    // Here-strings (`<<<`) feed one word; they must not be mistaken for
    // heredocs, which previously swallowed the rest of the command.
    assert!(validate_bash_lifecycle("cat <<< \"x\"; echo ok", false).is_ok());
    assert!(validate_bash_lifecycle("cat <<< x; setsid true", false).is_ok());
    assert!(validate_bash_lifecycle("grep a <<< \"b\" && disown", false).is_ok());

    // Backtick substitution, brace groups, and `eval` parse correctly:
    // unmanaged background inside them is still rejected, while detach
    // keywords themselves are guidance, not rejections.
    assert!(validate_bash_lifecycle("echo `setsid true`; echo after", false).is_ok());
    assert!(validate_bash_lifecycle("echo `date`", false).is_ok());
    assert!(validate_bash_lifecycle("{ setsid true; }; echo after", false).is_ok());
    assert_eq!(
        validate_bash_lifecycle("{ sleep 30 & }; echo after", false),
        Err("unmanaged_background_process".to_string())
    );
    assert!(validate_bash_lifecycle("{ echo grouped; }", false).is_ok());
    assert!(validate_bash_lifecycle("eval 'setsid true'; echo after", false).is_ok());
    assert_eq!(
        validate_bash_lifecycle("eval \"sleep 30 &\"; echo after", false),
        Err("unmanaged_background_process".to_string())
    );
    assert!(validate_bash_lifecycle("eval 'echo safe'", false).is_ok());
}

#[test]
fn shell_lifecycle_validation_allows_detach_keywords_under_os_containment() {
    // Detach keywords are no longer semantically blocked: escaped processes
    // are contained by OS mechanisms (per-Job cgroup v2 on Linux and the
    // platform job mechanism on Windows), not by keyword rejection.
    for command in [
        "setsid sleep 30",
        "command setsid sleep 30",
        "nohup setsid sleep 30",
        "env FOO=bar setsid sleep 30",
        "sudo -n -- setsid sleep 30",
        "disown",
        "daemon server",
        "/usr/bin/setsid sleep 30",
        "bash -c 'setsid sleep 30'",
        "/bin/sh -c '/usr/bin/setsid sleep 30'",
        "env FOO=bar bash -lc 'nohup setsid sleep 30'",
    ] {
        assert!(validate_bash_lifecycle(command, true).is_ok(), "{command}");
    }
    // But an unmanaged `&` background launch still fails lifecycle checks.
    assert_eq!(
        validate_bash_lifecycle("setsid sleep 30 &", false),
        Err("unmanaged_background_process".to_string())
    );
}

#[cfg(target_os = "linux")]
#[test]
fn completed_job_waits_for_its_owned_setsid_descendant() {
    let store = ShellJobManager::new(&tmp_memory_dir("setsid_completion_ownership"));
    let cwd = tmp_cwd("setsid_completion_ownership");
    let marker = cwd.join("descendant.pid");
    let command = format!(
        "setsid --fork sh -c 'echo $$ > {m}; sleep 0.3' >/dev/null 2>&1",
        m = marker.display()
    );
    let started = Instant::now();
    let result = execute_run_bash(
        &command,
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    let ActionExecution::Completed(outcome) = result else {
        panic!("setsid command must complete under per-job containment");
    };
    assert_ne!(outcome.status, ActionStatus::Failed, "{}", outcome.text);
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "job completed before its owned setsid descendant"
    );
    let descendant_pid: u32 = std::fs::read_to_string(&marker)
        .expect("descendant marker")
        .trim()
        .parse()
        .expect("descendant pid");
    let executing = std::fs::read_to_string(format!("/proc/{descendant_pid}/stat"))
        .ok()
        .and_then(|stat| stat.rsplit_once(") ").map(|(_, tail)| tail.to_string()))
        .and_then(|tail| tail.split_whitespace().next().map(str::to_string))
        .is_some_and(|state| state != "Z" && state != "X");
    assert!(!executing, "terminal result preceded owned descendant exit");
    let _ = std::fs::remove_file(&marker);
}

#[test]
fn shell_lifecycle_validation_rejects_unmanaged_background_without_wait() {
    for command in [
        "sleep 30 &",
        "nohup sleep 30 >/tmp/timem-nohup.log 2>&1 &",
        "sleep 30 & echo started",
    ] {
        assert_eq!(
            validate_bash_lifecycle(command, false),
            Err("unmanaged_background_process".to_string()),
            "{command}"
        );
        assert!(validate_bash_lifecycle(command, true).is_ok(), "{command}");
    }
    assert!(
        validate_bash_lifecycle(r#"tail -f /dev/null & child=$!; wait "$child""#, false).is_ok()
    );
    assert_eq!(
        validate_bash_lifecycle("bash -c 'sleep 30 &'", false),
        Err("unmanaged_background_process".to_string())
    );
    assert!(
        validate_bash_lifecycle(r#"bash -c 'sleep 0.1 & child=$!; wait "$child"'"#, false).is_ok()
    );
}

#[test]
fn shell_lifecycle_validation_allows_managed_background_and_ampersand_syntax() {
    for command in [
        "sleep 30 &",
        "nohup sleep 30 >/tmp/timem-nohup.log 2>&1 &",
        "printf 'literal & text'",
        "printf ok && printf done",
        "printf err >&2",
        "printf both &>/tmp/timem-output",
        "printf ok |& cat",
        r#"tail -f /dev/null & child=$!; printf '%s' "$child"; wait "$child""#,
    ] {
        assert!(validate_bash_lifecycle(command, true).is_ok(), "{command}");
    }
    for command in [
        "printf 'literal & text'",
        "printf ok && printf done",
        "printf err >&2",
        "printf both &>/tmp/timem-output",
        "printf ok |& cat",
    ] {
        assert!(validate_bash_lifecycle(command, false).is_ok(), "{command}");
    }
}

#[cfg(unix)]
#[test]
fn supervisor_waits_for_managed_process_group_after_launcher_exits() {
    let dir = tmp_memory_dir("managed_process_group_lifecycle");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background_outcome(
        "sleep 0.8 &",
        &dir,
        "group-session",
        "group-turn",
        "group-call",
        false,
        crate::file_edits::EditContext::default(),
    );
    let pid = started
        .bash_result
        .and_then(|evidence| evidence.pid)
        .expect("managed launcher pid");

    thread::sleep(Duration::from_millis(200));
    assert!(
        crate::os::process_identity(pid).is_none(),
        "launcher should exit before its background child"
    );
    assert!(crate::os::process_group_running(pid));
    let (running, updates) = store.consume_completed_for_session("group-session");
    assert_eq!(running.len(), 1, "the process group must remain tracked");
    assert!(updates.is_empty());

    let group_deadline = Instant::now() + Duration::from_secs(3);
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("group-session");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(
            Instant::now() < group_deadline,
            "managed process group did not finish"
        );
        thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(update.status, "0");
    assert!(!crate::os::process_group_running(pid));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bash_validation_blocks_recursive_force_root_delete_variants() {
    for command in [
        "rm -rf /",
        "rm -fr -- /",
        "rm -rf /*",
        "echo ok; rm -rf /; echo done",
        "EMPTY=; rm -rf \"$EMPTY\"/",
        "EMPTY=; rm -rf ${EMPTY}/*",
        "rm -rf $(printf '')/",
        "rm -rf $(printf '')/*",
        "if true; then rm -rf /; fi",
        "sudo rm -rf /",
        "sudo -n -- rm -rf /",
        "command rm -rf /",
        "builtin rm -rf /",
        "exec rm -rf /",
        "nohup rm -rf /",
        "env EMPTY= rm -rf \"$EMPTY\"/",
        "env -u EMPTY rm -rf ${EMPTY}/*",
    ] {
        assert_eq!(
            validate_bash_request(command),
            Err("dangerous_recursive_root_delete".to_string()),
            "{command}"
        );
    }
}

#[test]
fn bash_validation_allows_non_root_delete_variants() {
    for command in [
        "rm -rf ./target",
        "rm -rf target",
        "rm -rf /tmp/timem-test-dir",
        "rm -r /",
        "rm -f /",
        "printf 'rm -rf / is only text'",
    ] {
        assert!(validate_bash_request(command).is_ok(), "{command}");
    }
}

#[test]
fn run_bash_blocks_dangerous_delete_before_spawning_or_approval() {
    let store = ShellJobManager::new(&tmp_memory_dir("dangerous_delete_guard"));
    let cwd = tmp_cwd("dangerous_delete_guard");
    let marker = cwd.join("marker.txt");
    let command = format!("rm -rf /; printf should_not_run > {}", marker.display());
    let result = execute_run_bash(
        &command,
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Ask,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Failed);
            assert!(
                outcome.text.contains("blocked by Timem safety policy"),
                "{}",
                outcome.text
            );
            assert!(
                !marker.exists(),
                "blocked command must not execute follow-up"
            );
        }
        ActionExecution::NeedsApproval(_) => {
            panic!("dangerous command should be blocked before approval")
        }
    }
}

#[test]
fn run_bash_blocks_dangerous_polling_loop_command() {
    let store = ShellJobManager::new(&tmp_memory_dir("dangerous_poll_guard"));
    let cwd = tmp_cwd("dangerous_poll_guard");
    let result = execute_run_bash(
        "rm -rf $(printf '')/*",
        &cwd,
        false,
        5000,
        Some(RepeatSpec {
            max_attempts: 1000,
            interval_ms: 1000,
            until: Some(UntilCondition::ExitCode(0)),
        }),
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Failed);
            assert!(
                outcome.text.contains("blocked by Timem safety policy"),
                "{}",
                outcome.text
            );
        }
        other => panic!("expected safety block, got {other:?}"),
    }
}

#[test]
fn approved_bash_rechecks_safety_before_execution() {
    let store = ShellJobManager::new(&tmp_memory_dir("approved_dangerous_guard"));
    let cwd = tmp_cwd("approved_dangerous_guard");
    let marker = cwd.join("marker.txt");
    let request = ApprovalRequest {
        approval_id: "approval_test".to_string(),
        action: "run_bash".to_string(),
        command: "rm -rf /".to_string(),
        reason: "test".to_string(),
        risk: "local_command_execution".to_string(),
    };
    let command = format!("rm -rf /; printf should_not_run > {}", marker.display());
    let result = execute_approved_bash(
        &command,
        &cwd,
        false,
        5000,
        None,
        "session_a",
        "turn_a",
        &request,
        &store,
        &mut NeverCancelRuntime,
    );
    assert_eq!(result.status, ActionStatus::Failed);
    assert!(
        result.text.contains("blocked by Timem safety policy"),
        "{}",
        result.text
    );
    assert_eq!(
        result.runtime_metadata.get("approval_status"),
        Some(&serde_json::json!("approved_by_user"))
    );
    assert!(
        !marker.exists(),
        "blocked approved command must not execute"
    );
}

#[test]
fn run_bash_allows_safe_tmp_delete() {
    let store = ShellJobManager::new(&tmp_memory_dir("safe_tmp_delete"));
    let cwd = tmp_cwd("safe_tmp_delete");
    let target = cwd.join("safe-delete");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("file.txt"), "ok").unwrap();
    let result = execute_run_bash(
        &format!("rm -rf {}", shell_quote_path(&target)),
        &cwd,
        false,
        5000,
        None,
        BashApprovalMode::Approve,
        &store,
        "session_a",
        "turn_a",
        &mut NeverCancelRuntime,
    );
    match result {
        ActionExecution::Completed(outcome) => {
            assert_eq!(outcome.status, ActionStatus::Completed);
            assert!(outcome.text.contains("Exit code: 0"), "{}", outcome.text);
            assert!(!target.exists(), "safe temp dir should be removable");
        }
        other => panic!("expected safe command to run, got {other:?}"),
    }
}

#[test]
fn run_bash_action_defaults_capture_to_tail_and_false_overrides_to_head() {
    let command = format!(
        "printf BEGIN_MARKER; head -c {} /dev/zero | tr '\\0' x; printf END_MARKER",
        SHELL_OUTPUT_LIMIT_BYTES + 4096
    );
    for (tail_out, expected_retained, expected_marker, absent_marker) in [
        (None, "tail", "END_MARKER", "BEGIN_MARKER"),
        (Some(false), "head", "BEGIN_MARKER", "END_MARKER"),
    ] {
        let memory_dir = tmp_memory_dir("run_bash_capture_default");
        let mut core = AgentCore::new(
            "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
            crate::CoreProfile {
                model: "test".to_string(),
            },
            memory_dir,
        );
        core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
            crate::capability::CapabilityHostProfile::with_local_command_execution(),
        ));
        core.set_bash_approval_mode(BashApprovalMode::Approve);
        let mut raw_input = serde_json::json!({"cmd": command, "timeout_ms": 10_000});
        if let Some(tail_out) = tail_out {
            raw_input["tail_out"] = serde_json::json!(tail_out);
        }
        let action = ParsedAction {
            action: "run_bash".to_string(),
            name: None,
            call_id: "capture_default".to_string(),
            raw_input,
        };
        let ActionExecution::Completed(outcome) =
            execute_run_bash_action(&mut core, &action, &mut NeverCancelRuntime)
        else {
            panic!("approve mode should execute directly");
        };
        let evidence = outcome.bash_result.expect("structured shell evidence");
        assert!(evidence.stdout.contains(expected_marker));
        assert!(!evidence.stdout.contains(absent_marker));
        assert!(!evidence.stdout.contains("truncated"));
        assert_eq!(
            evidence
                .stdout_truncation
                .as_ref()
                .map(|value| value.retained),
            Some(expected_retained)
        );
    }
}

#[test]
fn foreground_run_bash_preserves_raw_output_and_tail_policy_for_the_gate() {
    let store = ShellJobManager::new(&tmp_memory_dir("foreground_tail_out"));
    let cwd = tmp_cwd("foreground_tail_out");
    let command =
        "printf BEGIN_MARKER; i=0; while [ $i -lt 33000 ]; do printf x; i=$((i+1)); done; printf END_MARKER"
            .to_string();

    let result = execute_run_bash_with_tail(
        &command,
        &cwd,
        false,
        5000,
        None,
        Vec::new(),
        BashApprovalMode::Approve,
        &store,
        "session_tail",
        "turn_tail",
        "test_call",
        true,
        &mut NeverCancelRuntime,
    );
    let ActionExecution::Completed(outcome) = result else {
        panic!("approve mode should execute directly");
    };

    assert_eq!(outcome.status, ActionStatus::Completed);
    let rendered_output = outcome
        .text
        .split_once("Return:\n")
        .expect("finished result should contain a return section")
        .1;
    assert!(!rendered_output.contains("truncated"), "{rendered_output}");
    assert!(rendered_output.contains("END_MARKER"), "{rendered_output}");
    assert!(
        rendered_output.contains("BEGIN_MARKER"),
        "{rendered_output}"
    );
}

#[test]
fn polling_result_preserves_raw_output_for_the_gate() {
    let cwd = tmp_cwd("polling_tail_out");
    let command =
        "printf BEGIN_MARKER; i=0; while [ $i -lt 33000 ]; do printf x; i=$((i+1)); done; printf END_MARKER; exit 0"
            .to_string();
    let outcome = execute_repeat_bash_outcome(
        &command,
        &cwd,
        &RepeatSpec {
            max_attempts: 500,
            interval_ms: 10,
            until: Some(UntilCondition::ExitCode(0)),
        },
        5000,
        true,
        &mut NeverCancelRuntime,
    );

    assert_eq!(outcome.status, ActionStatus::Completed);
    let last_output = outcome
        .text
        .split_once("Last output:\n")
        .expect("polling result should contain a last-output section")
        .1;
    assert!(!last_output.contains("truncated"), "{last_output}");
    assert!(last_output.contains("END_MARKER"), "{last_output}");
    assert!(last_output.contains("BEGIN_MARKER"), "{last_output}");
}

#[test]
fn background_tail_out_retains_bounded_tail_until_exit_refresh() {
    let dir = tmp_memory_dir("background_tail_out");
    let store = ShellJobManager::new(&dir);
    let command = format!(
        "printf BEGIN_MARKER; head -c {} /dev/zero | tr '\\0' x; printf END_MARKER",
        SHELL_OUTPUT_LIMIT_BYTES + 4096
    );
    let started = store.spawn_background_outcome(
        &command,
        &dir,
        "session_tail_background",
        "turn_tail_background",
        "test_call",
        true,
        crate::file_edits::EditContext::default(),
    );
    assert_eq!(started.status, ActionStatus::BackgroundRunning);

    let wait_started = Instant::now();
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("session_tail_background");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(wait_started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(update.stdout.len(), SHELL_OUTPUT_LIMIT_BYTES);
    assert!(!update.stdout.contains("truncated"), "{}", update.stdout);
    assert!(update.stdout.contains("END_MARKER"), "{}", update.stdout);
    assert!(!update.stdout.contains("BEGIN_MARKER"), "{}", update.stdout);
    assert_eq!(
        update.stdout_truncation,
        Some(StreamCaptureTruncation {
            original_bytes: "BEGIN_MARKER".len()
                + SHELL_OUTPUT_LIMIT_BYTES
                + 4096
                + "END_MARKER".len(),
            retained_bytes: SHELL_OUTPUT_LIMIT_BYTES,
            retained: "tail",
        })
    );
    assert!(update.stderr_truncation.is_none());
    let (_, repeated) = store.consume_completed_for_session("session_tail_background");
    assert!(repeated.is_empty(), "exit notification must be one-shot");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn approval_pending_action_preserves_tail_out() {
    let store = ShellJobManager::new(&tmp_memory_dir("approval_tail_out"));
    let cwd = tmp_cwd("approval_tail_out");
    let result = execute_run_bash_with_tail(
        "printf approved",
        &cwd,
        false,
        5000,
        None,
        Vec::new(),
        BashApprovalMode::Ask,
        &store,
        "session_approval_tail",
        "turn_approval_tail",
        "test_call",
        true,
        &mut NeverCancelRuntime,
    );

    let ActionExecution::NeedsApproval(pending) = result else {
        panic!("ask mode should return an approval request");
    };
    match pending.approved_action {
        PendingApprovedAction::RunBash { tail_out, .. } => assert!(tail_out),
        other => panic!("unexpected pending action: {other:?}"),
    }
}

#[test]
fn edited_files_declaration_reaches_outcome_and_pending_approval() {
    let store = ShellJobManager::new(&tmp_memory_dir("edited_files"));
    let cwd = tmp_cwd("edited_files");
    let edited = vec!["/tmp/edited_files/target.txt".to_string()];

    let result = execute_run_bash_with_tail(
        "printf hi > target.txt",
        &cwd,
        false,
        5000,
        None,
        edited.clone(),
        BashApprovalMode::Approve,
        &store,
        "session_edited",
        "turn_edited",
        "test_call",
        false,
        &mut NeverCancelRuntime,
    );
    let ActionExecution::Completed(outcome) = result else {
        panic!("approve mode should execute directly");
    };
    assert!(outcome
        .text
        .contains("edited_files: /tmp/edited_files/target.txt"));

    let pending_result = execute_run_bash_with_tail(
        "printf hi > target.txt",
        &cwd,
        false,
        5000,
        None,
        edited,
        BashApprovalMode::Ask,
        &store,
        "session_edited",
        "turn_edited",
        "test_call",
        false,
        &mut NeverCancelRuntime,
    );
    let ActionExecution::NeedsApproval(pending) = pending_result else {
        panic!("ask mode should return an approval request");
    };
    match &pending.approved_action {
        PendingApprovedAction::RunBash { edited_files, .. } => {
            assert_eq!(
                edited_files,
                &vec!["/tmp/edited_files/target.txt".to_string()]
            );
        }
        other => panic!("unexpected pending action: {other:?}"),
    }
    assert!(pending
        .approved_action
        .audit_input("approval_x", "risk", "reason")["edit"]
        .is_array());
    let _ = std::fs::remove_dir_all(cwd);
}

#[test]
fn exit_listener_fires_once_with_terminal_update_for_background_jobs() {
    let dir = tmp_memory_dir("exit_listener_once");
    let store = ShellJobManager::new(&dir);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<ShellJobExitUpdate>::new()));
    let hook_seen = std::sync::Arc::clone(&seen);
    store.set_exit_listener(move |update| hook_seen.lock().unwrap().push(update.clone()));
    store.spawn_background("printf hi", &dir, "listener_sess", "turn_l");
    let (running, updates) = store.consume_completed_for_session("listener_sess");
    // Race: consume may run before or after exit; retry until finished.
    // Throttled CI runners can delay the exit bookkeeping well past 10s.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut updates = updates;
    let mut running = running;
    while updates.is_empty() && deadline > std::time::Instant::now() {
        let (r, u) = store.consume_completed_for_session("listener_sess");
        running = r;
        updates = u;
        if updates.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    assert!(!running.is_empty() || !updates.is_empty());
    let fired = seen.lock().unwrap();
    assert_eq!(
        fired.len(),
        1,
        "listener must fire exactly once per background job"
    );
    assert_eq!(fired[0].status, "0");
    assert!(fired[0].elapsed_ms >= 0);
    assert!(
        fired[0].topic_published,
        "listener update must be marked published"
    );
    // Consumed update must be flagged so topic emission can skip duplicates.
    if let Some(update) = updates.first() {
        assert!(update.topic_published);
    }
    let _ = store.terminate_owned_running();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn exit_listener_not_fired_for_direct_jobs() {
    let dir = tmp_memory_dir("exit_listener_direct");
    let store = ShellJobManager::new(&dir);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(0usize));
    let hook_seen = std::sync::Arc::clone(&seen);
    store.set_exit_listener(move |_update| {
        *hook_seen.lock().unwrap() += 1;
    });
    let _ = store.run_with_timeout(
        "printf direct",
        &dir,
        5_000,
        "listener_sess",
        "turn_d",
        &mut NeverCancelRuntime,
    );
    let fired = *seen.lock().unwrap();
    assert_eq!(
        fired, 0,
        "direct (non-background) jobs must not publish through the exit listener"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_cancel_older_term_resistant_job_publishes_one_killed_update() {
    struct Children(Vec<std::process::Child>);
    impl Drop for Children {
        fn drop(&mut self) {
            for child in &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    let dir = tmp_memory_dir("macos_older_cancel");
    let store = ShellJobManager::new(&dir);
    let started = store.spawn_background(
        "trap '' TERM; printf ready > ready; exec /bin/sleep 20",
        &dir,
        "older-session",
        "turn",
    );
    assert!(
        started.contains("now keeps running in background"),
        "{started}"
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while fs::read_to_string(dir.join("ready")).ok().as_deref() != Some("ready") {
        assert!(
            Instant::now() < deadline,
            "child did not install TERM disposition"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let pid = store.query_running_for_session("older-session")[0].pid;
    let mut newer = Children(Vec::new());
    for _ in 0..100 {
        newer
            .0
            .push(Command::new("/bin/sleep").arg("20").spawn().unwrap());
    }
    assert_eq!(
        store.cancel_unfinished_for_session("older-session").len(),
        1
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    let updates = loop {
        let (_, updates) = store.consume_completed_for_session("older-session");
        if !updates.is_empty() {
            break updates;
        }
        assert!(Instant::now() < deadline, "cancel failed to converge");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].status, "signal:9");
    assert!(!crate::os::process_running(pid));
    assert!(store.query_running_for_session("older-session").is_empty());
    assert!(store
        .consume_completed_for_session("older-session")
        .1
        .is_empty());
    // Unrelated newer children must not be collateral cancellation targets.
    assert!(newer
        .0
        .iter_mut()
        .all(|child| child.try_wait().unwrap().is_none()));
    drop(newer);
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "macos")]
struct EscapedPipeFixture(
    PathBuf,
    crate::escaped_pipe_fixture::NativeEscapedPipeFixture,
);

#[cfg(target_os = "macos")]
impl EscapedPipeFixture {
    fn new(name: &str) -> Self {
        let dir = tmp_memory_dir(name);
        let native = crate::escaped_pipe_fixture::NativeEscapedPipeFixture::new(&dir);
        Self(dir, native)
    }

    fn command(&self, keep_launcher: bool) -> String {
        self.1.command(keep_launcher)
    }

    fn wait_ready(&self, store: &ShellJobManager) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.1.path().join("ready").exists() {
            if Instant::now() >= deadline {
                let jobs = store.state.jobs.lock().unwrap();
                let diagnostics = jobs
                    .values()
                    .map(|job| {
                        format!(
                            "pid={} state={:?} stdout={:?} stderr={:?}",
                            job.pid,
                            job.state.lock().unwrap(),
                            shell_output_snapshot(&job.stdout).text,
                            shell_output_snapshot(&job.stderr).text
                        )
                    })
                    .collect::<Vec<_>>();
                panic!(
                    "fixture did not escape: phase={:?}; jobs={diagnostics:?}",
                    fs::read_to_string(self.1.path().join("phase"))
                );
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for EscapedPipeFixture {
    fn drop(&mut self) {
        self.1.release();
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_escaped_pipe_holder_does_not_block_job_completion() {
    let fixture = EscapedPipeFixture::new("escaped_pipe_completion");
    let store = ShellJobManager::new(&fixture.0);
    let started = Instant::now();
    let result = store.run_with_timeout(
        &fixture.command(false),
        &fixture.0,
        3000,
        "escaped",
        "turn",
        &mut NeverCancelRuntime,
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "pipe holder delayed completion: {result}"
    );
    assert!(
        result.contains("output_capture_incomplete"),
        "missing explicit capture failure: {result}"
    );
    assert!(result.contains("captured"), "lost partial output: {result}");
    assert!(store.query_running_for_session("escaped").is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_escaped_pipe_holder_does_not_block_cancel_or_duplicate_update() {
    let fixture = EscapedPipeFixture::new("escaped_pipe_cancel");
    let store = ShellJobManager::new(&fixture.0);
    let started = store.spawn_background(&fixture.command(true), &fixture.0, "escaped", "turn");
    assert!(started.contains("now keeps running"), "{started}");
    fixture.wait_ready(&store);
    let started = Instant::now();
    assert_eq!(store.cancel_unfinished_for_session("escaped").len(), 1);
    let update = loop {
        let (_, updates) = store.consume_completed_for_session("escaped");
        if let Some(update) = updates.into_iter().next() {
            break update;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel blocked by escaped pipe"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        update.capture_error.as_deref(),
        Some("output_capture_incomplete")
    );
    assert!(update.status.starts_with("signal:"), "{}", update.status);
    assert!(store.consume_completed_for_session("escaped").1.is_empty());
    // Capture failure must not be presented as a successful background action.
    let event = crate::running_shell_job_exit_topic_event(&update);
    assert_eq!(event.payload["status"], "failed");
    assert_eq!(event.payload["capture_error"], "output_capture_incomplete");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_escaped_pipe_holder_does_not_block_manager_drop() {
    let fixture = EscapedPipeFixture::new("escaped_pipe_drop");
    let store = ShellJobManager::new(&fixture.0);
    let started = store.spawn_background(&fixture.command(true), &fixture.0, "escaped", "turn");
    assert!(started.contains("now keeps running"), "{started}");
    fixture.wait_ready(&store);
    let started = Instant::now();
    drop(store);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "shutdown blocked by escaped pipe"
    );
}

#[test]
fn incomplete_capture_preserves_launcher_exit_without_reporting_success() {
    let finished = FinishedShellJob {
        completion_sequence: 1,
        finished_at_ms: now_ms(),
        status: "0".to_string(),
        capture_error: Some("output_capture_incomplete".to_string()),
        stdout: "partial stdout".to_string(),
        stderr: "partial stderr".to_string(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: "partial stdout\nstderr: partial stderr".to_string(),
    };
    let output = finished_output("echo", false, &finished);
    assert_eq!(output.status, Some(0));
    assert_eq!(output.error.as_deref(), Some("output_capture_incomplete"));
    let outcome = output.to_action_outcome("run_bash");
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert_eq!(
        bash_error_type("output_capture_incomplete"),
        Some("OutputCaptureIncomplete")
    );
    assert!(outcome.text.contains("partial stdout"));
    let job = synthetic_managed_job(ShellJobDelivery::Background);
    let update = job.exit_update(&finished);
    assert_eq!(update.stdout, "partial stdout");
    assert_eq!(update.stderr, "partial stderr");
    assert_eq!(update.status, "0");
    let event = crate::running_shell_job_exit_topic_event(&update);
    assert_eq!(event.payload["status"], "failed");
    assert_eq!(event.payload["exit_status"], "0");
    assert_eq!(event.payload["capture_error"], "output_capture_incomplete");
}

#[test]
fn background_exit_topic_carries_file_edit_evidence() {
    // A default context serializes as an empty edits array. It still proves
    // the background exit path computes evidence and forwards it to topic
    // payloads; populated contexts are covered by the direct execution test.
    let finished = FinishedShellJob {
        completion_sequence: 1,
        finished_at_ms: now_ms(),
        status: "0".to_string(),
        capture_error: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncation: None,
        stderr_truncation: None,
        output: String::new(),
    };
    let mut job = synthetic_managed_job(ShellJobDelivery::Background);
    job.edits = Some(crate::file_edits::EditContext::default());
    let update = job.exit_update(&finished);
    assert!(
        update.edits.is_some(),
        "background update must retain edits"
    );
    let event = crate::running_shell_job_exit_topic_event(&update);
    assert_eq!(event.payload["edits"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn background_spawn_rejects_when_job_cap_is_reached() {
    let memory_dir = std::env::temp_dir().join(format!(
        "timem-shell-job-cap-{}-{}",
        std::process::id(),
        now_ms()
    ));
    fs::create_dir_all(&memory_dir).unwrap();
    let mut manager = ShellJobManager::new(&memory_dir);
    manager.set_max_jobs_for_tests(2);
    let cwd = std::env::temp_dir();
    let first = manager.spawn_background("sleep 30", &cwd, "cap-session", "turn-cap-1");
    assert!(first.contains("pid="), "{first}");
    let second = manager.spawn_background("sleep 30", &cwd, "cap-session", "turn-cap-2");
    assert!(second.contains("pid="), "{second}");
    let third = manager.spawn_background("sleep 30", &cwd, "cap-session", "turn-cap-3");
    assert!(
        third.contains("too many background shell jobs"),
        "third: {third}"
    );
    drop(manager);
    let _ = fs::remove_dir_all(&memory_dir);
}

#[test]
fn command_alias_resolution_prefers_the_only_value() {
    assert_eq!(resolve_regular_command("", "pwd").unwrap(), "pwd");
    assert_eq!(resolve_regular_command("pwd", "").unwrap(), "pwd");
    assert_eq!(resolve_regular_command("pwd", "pwd").unwrap(), "pwd");
    assert!(resolve_regular_command("", "").unwrap().is_empty());
}

#[test]
fn command_alias_rejects_different_values() {
    let error = resolve_regular_command("pwd", "ls").unwrap_err();
    assert!(error.contains("both cmd and command"), "{error}");
}

#[test]
fn run_bash_accepts_command_as_cmd_alias() {
    let memory_dir = tmp_memory_dir("run_bash_command_alias");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: "command_alias".to_string(),
        raw_input: serde_json::json!({"command": "printf command_alias_ok"}),
    };
    let ActionExecution::Completed(outcome) =
        execute_run_bash_action(&mut core, &action, &mut NeverCancelRuntime)
    else {
        panic!("approve mode should execute directly");
    };
    let evidence = outcome.bash_result.expect("structured shell evidence");
    assert!(
        evidence.stdout.contains("command_alias_ok"),
        "{}",
        evidence.stdout
    );
}

#[test]
fn run_bash_rejects_conflicting_cmd_and_command() {
    let memory_dir = tmp_memory_dir("run_bash_command_alias_conflict");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: "command_alias_conflict".to_string(),
        raw_input: serde_json::json!({"cmd": "printf one", "command": "printf two"}),
    };
    let ActionExecution::Completed(outcome) =
        execute_run_bash_action(&mut core, &action, &mut NeverCancelRuntime)
    else {
        panic!("approve mode should return an invalid-input outcome, not approval");
    };
    assert_eq!(outcome.status, ActionStatus::Failed);
    assert!(
        outcome.text.contains("both cmd and command"),
        "{}",
        outcome.text
    );
}

#[cfg(unix)]
#[test]
fn run_bash_attaches_file_edit_evidence_for_declared_paths() {
    let store = ShellJobManager::new(&tmp_memory_dir("edit_evidence"));
    let cwd = tmp_cwd("edit_evidence");
    let existing = cwd.join("modified.txt");
    fs::write(&existing, "one\ntwo\n").expect("seed file");
    let outcome = match execute_run_bash_with_tail(
        "printf 'one\\nCHANGED\\n' > modified.txt; printf 'new\\n' > created.txt",
        &cwd,
        false,
        5000,
        None,
        vec!["modified.txt".to_string(), "created.txt".to_string()],
        BashApprovalMode::Approve,
        &store,
        "session_edits",
        "turn_edits",
        "call_edits",
        true,
        &mut NeverCancelRuntime,
    ) {
        ActionExecution::Completed(outcome) => outcome,
        other => panic!("approve mode should execute directly, got {other:?}"),
    };
    let evidence = outcome.edits.expect("edit evidence");
    assert_eq!(evidence.edits.len(), 2);
    let modified = &evidence.edits[0];
    assert_eq!(modified.path, "modified.txt");
    assert_eq!(modified.op, crate::file_edits::FileEditOp::Modified);
    assert_eq!((modified.added_lines, modified.removed_lines), (1, 1));
    let diff = modified.diff.as_deref().expect("modified diff");
    assert!(diff.contains("--- a/modified.txt\n+++ b/modified.txt\n"));
    assert!(diff.contains("+CHANGED\n"));
    let created = &evidence.edits[1];
    assert_eq!(created.op, crate::file_edits::FileEditOp::Created);
    assert_eq!((created.added_lines, created.removed_lines), (1, 0));
    assert!(created
        .diff
        .as_deref()
        .expect("created diff")
        .contains("--- /dev/null\n+++ b/created.txt\n"));
    assert!(outcome
        .text
        .contains("edited_files: modified.txt, created.txt"));
}

#[cfg(unix)]
#[test]
fn run_bash_validation_failure_does_not_attach_edit_evidence() {
    let store = ShellJobManager::new(&tmp_memory_dir("edit_evidence_invalid"));
    let cwd = tmp_cwd("edit_evidence_invalid");
    let outcome = match execute_run_bash_with_tail(
        "",
        &cwd,
        false,
        5000,
        None,
        vec!["whatever.txt".to_string()],
        BashApprovalMode::Approve,
        &store,
        "session_edits_invalid",
        "turn_edits_invalid",
        "call_edits_invalid",
        true,
        &mut NeverCancelRuntime,
    ) {
        ActionExecution::Completed(outcome) => outcome,
        other => panic!("expected completed outcome, got {other:?}"),
    };
    assert!(outcome.edits.is_none());
}

#[cfg(unix)]
#[test]
fn run_bash_empty_stringified_edit_array_is_not_a_path() {
    // edit: "[]" means "no edits". The e2e wiring must not turn the
    // stringified empty array into a path named "[]": no edited_files
    // line, no edit evidence, no ledger registration.
    let memory_dir = tmp_memory_dir("run_bash_empty_edit_array");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: "empty_edit_array".to_string(),
        raw_input: serde_json::json!({"command": "printf empty_edit_guard", "edit": "[]"}),
    };
    let ActionExecution::Completed(outcome) =
        execute_run_bash_action(&mut core, &action, &mut NeverCancelRuntime)
    else {
        panic!("approve mode should execute directly");
    };
    assert_eq!(outcome.status, ActionStatus::Completed);
    assert!(outcome.edits.is_none());
    assert!(!outcome.text.contains("edited_files"), "{}", outcome.text);
    assert!(!outcome.text.contains("[]"), "{}", outcome.text);
}

// ---------- 结果预览（仅观察瞬时窗口）：预算与发射契约 ----------

#[derive(Default)]
struct PreviewCaptureRuntime {
    previews: Vec<String>,
    events: Vec<crate::host::CoreTopicEvent>,
}

impl ActionRuntime for PreviewCaptureRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }

    fn on_core_topic_events(&mut self, events: &[crate::host::CoreTopicEvent]) {
        self.events.extend(events.iter().cloned());
    }

    fn report_running_output(&mut self, preview: &str) -> bool {
        self.previews.push(preview.to_string());
        true
    }
}

#[test]
fn tail_preview_bounds_lines_and_bytes_with_ellipsis_marker() {
    // 短输出：原样保留，无省略标记。
    let short = crate::retain_tail_preview("alpha\nbeta", 16, 4096);
    assert_eq!(short, "alpha\nbeta");
    // 空输入：空串（不产生预览事件）。
    assert_eq!(crate::retain_tail_preview("   \n", 16, 4096), "");
    // 超过 16 行：省略行 + 最后 16 行。
    let long = (1..=30)
        .map(|index| format!("row-{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let bounded = crate::retain_tail_preview(&long, 16, 4096);
    let lines: Vec<&str> = bounded.lines().collect();
    assert_eq!(lines.len(), 17);
    assert_eq!(lines[0], "\u{2026}");
    assert_eq!(lines[1], "row-15");
    assert_eq!(lines[16], "row-30");
    // 单行超长：按字节截断（UTF-8 安全），保留尾部。
    let huge = "x".repeat(9_000);
    let capped = crate::retain_tail_preview(&huge, 16, 4_096);
    assert!(capped.len() <= 4_096 + 4);
    assert!(capped.starts_with('\u{2026}'));
    assert!(capped.ends_with(&huge[huge.len() - 4_096..]));
}

#[test]
fn tool_output_preview_text_combines_payload_fields() {
    // stdout+stderr 依序合并。
    let combined = serde_json::json!({
        "stdout": "out-1",
        "stderr": "err-1",
    });
    assert_eq!(
        crate::tool_output_preview_text(&combined).as_deref(),
        Some("out-1\nerr-1")
    );
    // content 回退。
    let content = serde_json::json!({ "content": "file body" });
    assert_eq!(
        crate::tool_output_preview_text(&content).as_deref(),
        Some("file body")
    );
    // 空结果：None。
    assert!(crate::tool_output_preview_text(&serde_json::json!({})).is_none());
    assert!(crate::tool_output_preview_text(&serde_json::json!({
        "stdout": "   ",
    }))
    .is_none());
}

#[derive(Default, Clone)]
struct BridgeCaptureRuntime {
    events: std::rc::Rc<std::cell::RefCell<Vec<crate::host::CoreTopicEvent>>>,
}

impl ActionRuntime for BridgeCaptureRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }

    fn on_core_topic_events(&mut self, events: &[crate::host::CoreTopicEvent]) {
        self.events.borrow_mut().extend(events.iter().cloned());
    }
}

fn captured_events(
    runtime: &BridgeCaptureRuntime,
) -> std::cell::Ref<'_, Vec<crate::host::CoreTopicEvent>> {
    runtime.events.borrow()
}

#[test]
fn running_output_bridge_projects_throttled_authoritative_events() {
    let inner = BridgeCaptureRuntime::default();
    let mut target = inner.clone();
    let mut bridge = crate::RunningOutputBridge::new(&mut target, "sess-1", "run_bash", "call-7")
        .with_min_interval(Duration::ZERO);
    // 首个快照立即投影，事件形状：core.action / event=output / action_id / tail。
    // 注意：捕获 Ref 必须在下次投影前释放（同一 Rc 的 borrow_mut 会冲突）。
    assert!(bridge.report_running_output("tail-1"));
    {
        let events = captured_events(&inner);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.topic.name, "core.action");
        assert_eq!(event.topic.attributes["event"], "output");
        assert_eq!(event.payload["action_id"], "call-7");
        assert_eq!(event.payload["tool_output_preview"], "tail-1");
    }
    // 相同 tail：抑制（保持流式状态）。
    assert!(bridge.report_running_output("tail-1"));
    {
        assert_eq!(captured_events(&inner).len(), 1);
    }
    // 空 tail：忽略但不断流。
    assert!(bridge.report_running_output(""));
    {
        assert_eq!(captured_events(&inner).len(), 1);
    }
    // 硬上限 240：超出后返回 false（executor 停止快照）。
    for index in 2..=240 {
        assert!(bridge.report_running_output(&format!("tail-{index}")));
    }
    {
        assert_eq!(captured_events(&inner).len(), 240);
    }
    assert!(!bridge.report_running_output("tail-241"));
    {
        assert_eq!(captured_events(&inner).len(), 240);
    }
}

#[test]
fn running_output_bridge_suppresses_changed_text_inside_window() {
    let inner = BridgeCaptureRuntime::default();
    let mut target = inner.clone();
    let mut bridge = crate::RunningOutputBridge::new(&mut target, "s", "run_bash", "c")
        .with_min_interval(Duration::from_secs(3600));
    assert!(bridge.report_running_output("first"));
    assert_eq!(captured_events(&inner).len(), 1);
    // 窗口内变化文本：仍被抑制。
    assert!(bridge.report_running_output("second"));
    assert_eq!(captured_events(&inner).len(), 1);
}

#[cfg(unix)]
fn run_bash_with_preview_runtime(
    command: &str,
    extra: serde_json::Value,
    call_id: &str,
) -> (crate::ActionOutcome, PreviewCaptureRuntime) {
    let memory_dir = tmp_memory_dir("result_preview");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        &memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let mut raw_input = serde_json::json!({ "cmd": command, "timeout_ms": 12_000 });
    if let serde_json::Value::Object(map) = extra {
        for (key, value) in map {
            raw_input[key.as_str()] = value;
        }
    }
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: call_id.to_string(),
        raw_input,
    };
    let mut runtime = PreviewCaptureRuntime::default();
    let ActionExecution::Completed(outcome) =
        execute_run_bash_action(&mut core, &action, &mut runtime)
    else {
        panic!("approve mode should execute directly");
    };
    let _ = fs::remove_dir_all(memory_dir);
    (outcome, runtime)
}

#[test]
#[cfg(unix)]
fn quick_command_projects_no_live_preview_but_finish_tail() {
    // 快速结束（<3s 暖机）：无运行中预览事件。
    let (outcome, runtime) =
        run_bash_with_preview_runtime("echo quick-marker", serde_json::json!({}), "quick-1");
    assert!(runtime.previews.is_empty());
    let evidence = outcome.bash_result.expect("shell evidence");
    assert!(evidence.stdout.contains("quick-marker"));
    // finish 预览可由 tool_output_preview_text 从结构化证据导出。
    let tool_output = serde_json::json!({
        "stdout": evidence.stdout.trim_end(),
    });
    assert_eq!(
        crate::tool_output_preview_text(&tool_output).as_deref(),
        Some("quick-marker")
    );
}

#[test]
#[cfg(unix)]
fn long_running_command_streams_bounded_live_previews() {
    // 长前台命令：暖机后出现运行中预览，且有界（≤16 行 / ≤4KiB）。
    let (outcome, runtime) = run_bash_with_preview_runtime(
        "echo early-tail; sleep 4; echo late-tail",
        serde_json::json!({}),
        "long-1",
    );
    assert!(!runtime.previews.is_empty());
    for preview in &runtime.previews {
        assert!(preview.lines().count() <= 17); // 可能带省略行
        assert!(preview.len() <= 4_096 + 4);
    }
    assert!(runtime
        .previews
        .iter()
        .any(|text| text.contains("early-tail")));
    let evidence = outcome.bash_result.expect("shell evidence");
    assert!(evidence.stdout.contains("late-tail"));
}

#[test]
#[cfg(unix)]
fn long_output_finish_preview_keeps_tail_with_ellipsis() {
    // 很长的输出（30 行）：finish 预览 = 省略行 + 最后 16 行。
    let script = "for i in $(seq 1 30); do echo row-$i; done; sleep 4";
    let (outcome, runtime) = run_bash_with_preview_runtime(script, serde_json::json!({}), "long-2");
    let evidence = outcome.bash_result.expect("shell evidence");
    let tool_output = serde_json::json!({
        "stdout": evidence.stdout.trim_end(),
    });
    let preview = crate::tool_output_preview_text(&tool_output).expect("tail preview");
    let lines: Vec<&str> = preview.lines().collect();
    assert_eq!(lines.len(), 17);
    assert_eq!(lines[0], "\u{2026}");
    assert_eq!(lines[1], "row-15");
    assert_eq!(lines[16], "row-30");
    // 运行中预览同样出现（sleep 4 > 暖机 3s）。
    assert!(!runtime.previews.is_empty());
}

#[test]
#[cfg(unix)]
fn stderr_only_command_projects_stderr_tail() {
    // 仅 stderr：预览来自 stderr。
    let (outcome, runtime) = run_bash_with_preview_runtime(
        "echo error-marker >&2; sleep 4",
        serde_json::json!({}),
        "err-1",
    );
    assert!(runtime
        .previews
        .iter()
        .any(|text| text.contains("error-marker")));
    let evidence = outcome.bash_result.expect("shell evidence");
    assert!(evidence.stderr.contains("error-marker"));
}

#[test]
#[cfg(unix)]
fn polling_command_streams_previews_after_warmup_and_quick_polls_stay_silent() {
    // 快速轮询（<3s）：零运行中预览事件。
    let memory_dir = tmp_memory_dir("result_preview_poll_quick");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        &memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    let action = ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: "repeat-quick".to_string(),
        raw_input: serde_json::json!({
            "cmd": "true",
            "repeat": 3,
            "interval_ms": 50,
            "until": {"exit_code": 1}
        }),
    };
    let mut runtime = PreviewCaptureRuntime::default();
    let ActionExecution::Completed(outcome) =
        execute_run_bash_action(&mut core, &action, &mut runtime)
    else {
        panic!("approve mode should execute directly");
    };
    assert!(runtime.previews.is_empty());
    assert_eq!(
        outcome
            .runtime_metadata
            .get("repeat_attempts")
            .and_then(|v| v.as_u64()),
        Some(3)
    );
    let _ = fs::remove_dir_all(memory_dir);

    // 长轮询（>3s 暖机）：出现带 loop 输出的运行中预览。
    let (_, long_runtime) = {
        let memory_dir = tmp_memory_dir("result_preview_poll_long");
        let mut core = AgentCore::new(
            "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
            crate::CoreProfile {
                model: "test".to_string(),
            },
            &memory_dir,
        );
        core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
            crate::capability::CapabilityHostProfile::with_local_command_execution(),
        ));
        core.set_bash_approval_mode(BashApprovalMode::Approve);
        let action = ParsedAction {
            action: "run_bash".to_string(),
            name: None,
            call_id: "repeat-long".to_string(),
            raw_input: serde_json::json!({
                "cmd": "echo tick; exit 1",
                "repeat": 20,
                "interval_ms": 200,
                "until": {"exit_code": 0}
            }),
        };
        let mut runtime = PreviewCaptureRuntime::default();
        let ActionExecution::Completed(outcome) =
            execute_run_bash_action(&mut core, &action, &mut runtime)
        else {
            panic!("approve mode should execute directly");
        };
        let _ = fs::remove_dir_all(memory_dir);
        (outcome, runtime)
    };
    assert!(long_runtime
        .previews
        .iter()
        .any(|text| text.contains("tick")));
}

fn last_turn_edits(runtime: &PreviewCaptureRuntime) -> Vec<serde_json::Value> {
    runtime
        .events
        .iter()
        .filter_map(|event| event.payload.get("turn_edits").cloned())
        .next_back()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_else(|| panic!("no turn_edits payload captured"))
}

#[cfg(unix)]
#[test]
fn run_bash_ships_ledger_turn_edits_alongside_per_call_edits() {
    // 端到端：run_bash 的 edit 声明登记进轮级维护表，完成的 finish 事件同时
    // 携带 per-call `edits` 与基线→终态的 `turn_edits`；文件轮内新建又删除时，
    // 净结果为空数组（权威地清空总结）而不是误导性的「新建」。
    let memory_dir = tmp_memory_dir("turn_edits_e2e");
    let cwd = tmp_cwd("turn_edits_e2e");
    let mut core = AgentCore::new(
        "static prompt\n{{RESPONSE_PROTOCOL_SECTION}}\n{{TOOL_CATALOG}}\n",
        crate::CoreProfile {
            model: "test".to_string(),
        },
        &memory_dir,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    core.change_prompt_cwd(cwd.to_string_lossy().as_ref())
        .expect("set cwd");
    // 轮循环在执行动作前设置当前 turn id；维护表按它判重与重置。
    core.current_action_turn_id = Some("turn-e2e".to_string());

    let action = |cmd: &str, edits: &[&str], call: &str| ParsedAction {
        action: "run_bash".to_string(),
        name: None,
        call_id: call.to_string(),
        raw_input: serde_json::json!({
            "cmd": cmd,
            "timeout_ms": 12_000,
            "edit": edits,
        }),
    };
    let mut runtime = PreviewCaptureRuntime::default();

    let ActionExecution::Completed(outcome) = core.execute_action(
        action("printf 'a\\nb\\n' > gen.txt", &["gen.txt"], "call-1"),
        &mut runtime,
    ) else {
        panic!("call-1 should complete directly in approve mode");
    };
    assert!(outcome.edits.is_some(), "per-call evidence stays");
    let rows = last_turn_edits(&runtime);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["path"], "gen.txt");
    assert_eq!(rows[0]["op"], "created");
    assert_eq!(rows[0]["added_lines"], 2);

    // 轮内删除：净结果清空。
    let ActionExecution::Completed(_) =
        core.execute_action(action("rm gen.txt", &["gen.txt"], "call-2"), &mut runtime)
    else {
        panic!("call-2 should complete directly in approve mode");
    };
    let rows = last_turn_edits(&runtime);
    assert!(
        rows.is_empty(),
        "created-then-deleted must net out to no row: {rows:?}"
    );

    // 轮次推进后维护表重置：下一轮重新按首触登记。
    core.current_action_turn_id = Some("turn-2".to_string());
    let ActionExecution::Completed(outcome) = core.execute_action(
        action("printf 'fresh\\n' > gen.txt", &["gen.txt"], "call-3"),
        &mut runtime,
    ) else {
        panic!("call-3 should complete directly in approve mode");
    };
    assert!(outcome.edits.is_some());
    let rows = last_turn_edits(&runtime);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["op"], "created");
    // 新一轮的基线是「命令执行前」的状态（文件已被删除）：重建后整文件 1 行。
    assert_eq!(rows[0]["added_lines"], 1);

    let _ = fs::remove_dir_all(memory_dir);
    let _ = fs::remove_dir_all(cwd);
}
