#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const WAIT_TIMEOUT: Duration = Duration::from_secs(15);

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn temporary_root(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "timem-web-process-diagnostics-{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    ))
}
fn wait_until(timeout: Duration, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("condition did not become ready within {timeout:?}");
}
fn try_read_json(path: &Path) -> Option<serde_json::Value> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}
fn read_json(path: &Path) -> serde_json::Value {
    try_read_json(path).unwrap_or_else(|| panic!("missing or invalid JSON: {}", path.display()))
}
fn diagnostics_root(mem: &Path) -> PathBuf {
    mem.join("diagnostics/timem-web")
}
fn current_markers(diagnostics: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(diagnostics.join("current-runs"))
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}
fn current_marker_for_pid(diagnostics: &Path, pid: u32) -> Option<PathBuf> {
    current_markers(diagnostics).into_iter().find(|path| {
        try_read_json(path).is_some_and(|record| record["pid"].as_u64() == Some(u64::from(pid)))
    })
}
fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}
fn spawn_running_web(root: &Path) -> (ChildGuard, PathBuf, PathBuf) {
    let mem = root.join("mem");
    fs::create_dir_all(&mem).unwrap();
    let output = fs::File::create(root.join("output.log")).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--no-open", "--space", mem.to_str().unwrap()])
        .stdout(Stdio::from(output.try_clone().unwrap()))
        .stderr(Stdio::from(output))
        .spawn()
        .unwrap();
    let child = ChildGuard(child);
    let diagnostics = diagnostics_root(&mem);
    let pid = child.0.id();
    let mut current = None;
    wait_until(WAIT_TIMEOUT, || {
        current = current_marker_for_pid(&diagnostics, pid);
        current.as_ref().is_some_and(|path| {
            try_read_json(path)
                .and_then(|value| value["recent_lifecycle_events"].as_array().cloned())
                .is_some_and(|events| events.iter().any(|event| event["name"] == "listener_bound"))
        })
    });
    (child, diagnostics, current.unwrap())
}
fn assert_signal_exit(signal: i32, expected_reason: &str) {
    let root = temporary_root(expected_reason);
    let (mut child, diagnostics, current) = spawn_running_web(&root);
    assert_eq!(unsafe { libc::kill(child.0.id() as i32, signal) }, 0);
    wait_until(WAIT_TIMEOUT, || child.0.try_wait().ok().flatten().is_some());
    let exit = read_json(&diagnostics.join("last-exit.json"));
    assert_eq!(exit["exit_reason"], expected_reason);
    assert_eq!(exit["graceful"], true);
    assert!(!current.exists());
    let events = exit["recent_lifecycle_events"].as_array().unwrap();
    assert!(events
        .iter()
        .any(|event| event["name"] == "shutdown_trigger_received"
            && event["details"]["reason"] == expected_reason));
    assert_eq!(
        events.last().unwrap()["name"],
        "graceful_shutdown_completed"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn real_process_records_sigterm_sighup_and_sigint_exit_reasons() {
    assert_signal_exit(libc::SIGTERM, "sigterm");
    assert_signal_exit(libc::SIGHUP, "sighup");
    assert_signal_exit(libc::SIGINT, "ctrl_c");
}

#[test]
fn injected_rust_panic_writes_redacted_report_and_preserves_running_marker() {
    let root = temporary_root("panic");
    let mem = root.join("mem");
    fs::create_dir_all(&mem).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--space", mem.to_str().unwrap()])
        .env("TIMEM_WEB_TEST_FAULT", "panic_after_diagnostics_install")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let diagnostics = diagnostics_root(&mem);
    let report = fs::read_to_string(diagnostics.join("last-panic.txt")).unwrap();
    assert!(report.contains("TIMEM WEB PANIC REPORT"));
    assert!(report.contains("test_fault_injected"));
    assert!(report.contains("BACKTRACE"));
    assert!(report.contains("[REDACTED]"));
    assert!(!report.contains("test-private-token"));
    assert_eq!(current_markers(&diagnostics).len(), 1);
    assert!(!diagnostics.join("last-exit.json").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sigkill_residue_is_promoted_by_the_next_start_without_guessing_cause() {
    let root = temporary_root("sigkill");
    let (mut child, diagnostics, current) = spawn_running_web(&root);
    let killed_pid = child.0.id();
    assert_eq!(unsafe { libc::kill(killed_pid as i32, libc::SIGKILL) }, 0);
    wait_until(WAIT_TIMEOUT, || child.0.try_wait().ok().flatten().is_some());
    assert!(current.is_file());
    assert!(!diagnostics.join("last-exit.json").exists());
    // The promoting start is a real Web run: only a process that installs the
    // lifecycle recorder may judge and archive a predecessor's residue.
    let (mut successor, successor_diagnostics, successor_marker) = spawn_running_web(&root);
    assert_eq!(successor_diagnostics, diagnostics);
    let previous = read_json(&diagnostics.join("previous-abnormal-exit.json"));
    assert_eq!(previous["status"], "abnormal_exit_detected_on_next_start");
    assert_eq!(previous["exact_cause"], "unknown");
    assert_eq!(previous["pid"], killed_pid);
    assert!(
        !current.exists(),
        "the killed run's marker is promoted, not kept"
    );
    assert_eq!(current_markers(&diagnostics), vec![successor_marker]);
    assert_eq!(
        unsafe { libc::kill(successor.0.id() as i32, libc::SIGTERM) },
        0
    );
    wait_until(WAIT_TIMEOUT, || {
        successor.0.try_wait().ok().flatten().is_some()
    });
    assert!(current_markers(&diagnostics).is_empty());
    assert_eq!(
        read_json(&diagnostics.join("last-exit.json"))["exit_reason"],
        "sigterm"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn second_web_process_cannot_open_the_same_mem_workspace() {
    let root = temporary_root("same-mem-exclusive");
    let (mut first, diagnostics, first_marker) = spawn_running_web(&root);
    let mem = root.join("mem");
    let second = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--no-open", "--space", mem.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(2));
    assert!(output_text(&second).contains("already open"));
    assert!(first_marker.is_file());
    assert_eq!(current_markers(&diagnostics), vec![first_marker.clone()]);

    assert_eq!(unsafe { libc::kill(first.0.id() as i32, libc::SIGTERM) }, 0);
    wait_until(WAIT_TIMEOUT, || first.0.try_wait().ok().flatten().is_some());
    assert!(!first_marker.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn version_and_usage_errors_bypass_a_running_workspace_lock() {
    let root = temporary_root("preflight-before-lock");
    let (mut first, diagnostics, _) = spawn_running_web(&root);
    let mem = root.join("mem");

    let version = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--version", "--space", mem.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(version.status.success(), "{}", output_text(&version));
    assert!(output_text(&version).contains(env!("CARGO_PKG_VERSION")));

    let clean_version_root = root.join("version-mem");
    let clean_version = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--version", "--space", clean_version_root.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        clean_version.status.success(),
        "{}",
        output_text(&clean_version)
    );
    assert!(!clean_version_root.exists());

    // Help is as pure as version: no MEM directory, no lifecycle diagnostics,
    // and no interaction with a workspace another host already holds.
    let clean_help_root = root.join("help-mem");
    let clean_help = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--help", "--space", clean_help_root.to_str().unwrap()])
        .output()
        .unwrap();
    let clean_help_text = output_text(&clean_help);
    assert!(clean_help.status.success(), "{clean_help_text}");
    assert!(
        clean_help_text.contains("Usage: timem [options]"),
        "{clean_help_text}"
    );
    assert!(
        !clean_help_text.contains("lifecycle diagnostics"),
        "{clean_help_text}"
    );
    assert!(
        !clean_help_root.exists(),
        "help must not create the MEM directory: {}",
        clean_help_root.display()
    );

    let held_markers = current_markers(&diagnostics);
    let held_help = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--help", "--space", mem.to_str().unwrap()])
        .output()
        .unwrap();
    let held_help_text = output_text(&held_help);
    assert!(held_help.status.success(), "{held_help_text}");
    assert!(
        held_help_text.contains("Usage: timem [options]"),
        "{held_help_text}"
    );
    assert!(
        !held_help_text.contains("already open"),
        "help must bypass the running workspace lock: {held_help_text}"
    );
    assert_eq!(
        current_markers(&diagnostics),
        held_markers,
        "help must not add or remove lifecycle diagnostics files"
    );

    let invalid = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args([
            "--space",
            mem.to_str().unwrap(),
            "--definitely-not-an-option",
        ])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    let text = output_text(&invalid);
    assert!(
        text.contains("unknown_option:--definitely-not-an-option"),
        "{text}"
    );
    assert!(!text.contains("already open"), "{text}");

    assert_eq!(unsafe { libc::kill(first.0.id() as i32, libc::SIGTERM) }, 0);
    wait_until(WAIT_TIMEOUT, || first.0.try_wait().ok().flatten().is_some());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn web_processes_can_open_different_mem_workspaces() {
    let root_a = temporary_root("different-mem-a");
    let root_b = temporary_root("different-mem-b");
    let (mut first, diagnostics_a, marker_a) = spawn_running_web(&root_a);
    let (mut second, diagnostics_b, marker_b) = spawn_running_web(&root_b);
    assert!(marker_a.is_file());
    assert!(marker_b.is_file());

    for child in [&mut first, &mut second] {
        assert_eq!(unsafe { libc::kill(child.0.id() as i32, libc::SIGTERM) }, 0);
    }
    wait_until(WAIT_TIMEOUT, || first.0.try_wait().ok().flatten().is_some());
    wait_until(WAIT_TIMEOUT, || {
        second.0.try_wait().ok().flatten().is_some()
    });
    assert!(current_markers(&diagnostics_a).is_empty());
    assert!(current_markers(&diagnostics_b).is_empty());
    fs::remove_dir_all(root_a).unwrap();
    fs::remove_dir_all(root_b).unwrap();
}

#[test]
fn startup_configuration_failure_records_bounded_error_without_secret_values() {
    let root = temporary_root("startup-error");
    let mem = root.join("mem");
    fs::create_dir_all(&mem).unwrap();
    let secret = "process-test-private-credential";
    let output = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args([
            "--space",
            mem.to_str().unwrap(),
            "--api-key",
            secret,
            "--port",
            "1",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let diagnostics = diagnostics_root(&mem);
    let exit_text = fs::read_to_string(diagnostics.join("last-exit.json")).unwrap();
    let exit: serde_json::Value = serde_json::from_str(&exit_text).unwrap();
    assert_eq!(exit["exit_reason"], "startup_or_runtime_error");
    assert_eq!(exit["graceful"], false);
    assert!(exit["error"]
        .as_str()
        .unwrap()
        .contains("port_out_of_range"));
    assert!(!exit_text.contains(secret));
    assert!(!output_text(&output).contains(secret));
    assert!(current_markers(&diagnostics).is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn removed_data_dir_option_is_rejected_explicitly() {
    let root = temporary_root("removed-data-dir");
    let output = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--data-dir", root.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output_text(&output).contains("unsupported_option:--data-dir"));
    assert!(!root.exists());
}

#[test]
fn unavailable_mem_diagnostics_degrades_without_hiding_configuration_error() {
    let root = temporary_root("diagnostics-unavailable");
    fs::create_dir_all(&root).unwrap();
    let unusable_mem = root.join("mem-is-a-file");
    fs::write(&unusable_mem, b"not a directory").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_timem"))
        .args(["--space", unusable_mem.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("[timem_web_diagnostics_unavailable]"));
    assert!(output_text(&output).contains("mem_directory_create_failed"));
    assert!(unusable_mem.is_file());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn upgrade_successor_waits_out_slow_workspace_release_before_binding() {
    use std::io::Write;
    let root = temporary_root("upgrade-handoff");
    let mem = root.join("mem");
    fs::create_dir_all(&mem).unwrap();
    let lock = agent_core::WorkspaceInstanceLock::acquire(&mem, "timem-web").unwrap();
    let ready = root.join("ready");
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_timem"))
            .args(["--no-open", "--space", mem.to_str().unwrap()])
            .env("TIMEM_UPGRADE_BASE_URL", "http://127.0.0.1:0")
            .env("TIMEM_UPGRADE_READY_FILE", &ready)
            .env("TIMEM_WEB_RESTARTED", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = child.0.id();
    let expected = format!("{pid} {}\n", env!("CARGO_PKG_VERSION"));
    wait_until(WAIT_TIMEOUT, || {
        fs::read_to_string(&ready).is_ok_and(|line| line == expected)
    });
    // Exceed the normal three-second workspace lock acquisition deadline.
    thread::sleep(Duration::from_millis(3300));
    assert!(child.0.try_wait().unwrap().is_none());
    assert!(!mem.join("web_instance.json").exists());
    drop(lock);
    child.0.stdin.take().unwrap().write_all(&[1]).unwrap();
    wait_until(WAIT_TIMEOUT, || {
        try_read_json(&mem.join("web_instance.json")).is_some_and(|info| info["pid"] == pid)
    });
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    wait_until(WAIT_TIMEOUT, || child.0.try_wait().unwrap().is_some());
    fs::remove_dir_all(root).unwrap();
}
