mod codex_guide;
pub use codex_guide::print as print_codex_guide;
mod debug_session;
mod feishu_cli;
pub use feishu_cli::run as run_feishu;
mod lifecycle_diagnostics;
mod mailbox;
mod os;
mod resource_caps_prompt;
mod runtime_log;
mod scope_isolation;
mod semantic_delivery;
mod server;
mod session_groups;
mod session_teams;
mod web_instance;
mod worker_roles;

use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchMode {
    CodexGuide,
    Web(Vec<String>),
    Shell(Vec<String>),
    Attach(Vec<String>),
    Diagram(Vec<String>),
    TimemAboutme(Vec<String>),
    Feishu(Vec<String>),
}

pub fn dispatch_mode(args: Vec<String>) -> Result<LaunchMode, String> {
    match args.first().map(String::as_str) {
        Some("--codex-guide") => {
            return if args.len() == 1 {
                Ok(LaunchMode::CodexGuide)
            } else {
                Err("unexpected_argument:--codex-guide".into())
            };
        }
        Some("attach") => return Ok(LaunchMode::Attach(args.into_iter().skip(1).collect())),
        Some("feishu") => return Ok(LaunchMode::Feishu(args.into_iter().skip(1).collect())),
        Some("self") => return Ok(LaunchMode::TimemAboutme(args.into_iter().skip(1).collect())),
        Some("diagram") => return Ok(LaunchMode::Diagram(args.into_iter().skip(1).collect())),
        _ => (),
    }
    let shell_count = args.iter().filter(|arg| arg.as_str() == "--shell").count();
    if shell_count > 1 {
        return Err("duplicate_option:--shell".to_string());
    }
    if shell_count == 0 {
        return Ok(LaunchMode::Web(args));
    }
    Ok(LaunchMode::Shell(
        args.into_iter().filter(|arg| arg != "--shell").collect(),
    ))
}

const WORKSPACE_HANDOFF_TIMEOUT: Duration = Duration::from_secs(3);
const WORKSPACE_HANDOFF_POLL_INTERVAL: Duration = Duration::from_millis(50);

fn acquire_workspace_instance_lock(
    memory_root: &std::path::Path,
) -> Result<agent_core::WorkspaceInstanceLock, String> {
    let deadline = Instant::now() + WORKSPACE_HANDOFF_TIMEOUT;
    loop {
        match agent_core::WorkspaceInstanceLock::acquire(memory_root, "timem-web") {
            Ok(lock) => return Ok(lock),
            Err(error) if error == "workspace_already_in_use" && Instant::now() < deadline => {
                std::thread::sleep(
                    WORKSPACE_HANDOFF_POLL_INTERVAL
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            Err(error) => return Err(error),
        }
    }
}

/// The user-facing banner for an error returned by `server::run`. The server
/// only returns after it has served when it did start; an error tagged with
/// the shutdown-phase prefix therefore belongs to Ctrl+C/restart teardown and
/// must not be reported as "could not start", which sends the operator down
/// the wrong diagnostic path.
fn web_failure_banner(error: &str) -> String {
    if error.starts_with(server::SHUTDOWN_PHASE_ERROR_PREFIX) {
        format!("\nTimem Web shut down with errors.\n\n{error}\n")
    } else {
        format!("\nTimem Web could not start.\n\n{error}\n")
    }
}

fn exit_with_process_cleanup(code: i32) -> ! {
    agent_core::os::cleanup_process_safety_net();
    std::process::exit(code);
}

pub fn run_web(args: Vec<String>) {
    // Validate CLI syntax before any process-wide or filesystem side effect.
    // Otherwise a typo is masked by the workspace lock and can create an
    // otherwise unused MEM/diagnostics directory before failing.
    let preflight = match server::preflight_web_args(&args) {
        Ok(preflight) => preflight,
        Err(error) => {
            eprintln!("[config_error] {error}");
            exit_with_process_cleanup(2);
        }
    };
    // `--help` and `--version` are pure reads: they print and return before
    // any MEM directory, diagnostics recorder, workspace lock, or process-wide
    // state is touched, so neither flag leaves anything on disk. They must not
    // take the process-exit cleanup path either: that path removes this
    // Runtime's managed process scopes from the real cgroup tree, which a
    // flag that only prints has no business touching. `main` returns `()`, so
    // returning here exits with status 0.
    match preflight {
        server::WebPreflight::Version => {
            server::print_version();
            return;
        }
        server::WebPreflight::Help => {
            server::print_help();
            return;
        }
        server::WebPreflight::Run => {}
    }
    // Consume inherited credentials before any threads or subprocesses exist.
    let restarted = std::env::var_os("TIMEM_WEB_RESTARTED").is_some();
    let inherited = std::env::var("TIMEM_WEB_RESTART_TOKEN").ok();
    std::env::remove_var("TIMEM_WEB_RESTART_TOKEN");
    std::env::remove_var("TIMEM_WEB_RESTARTED");
    let ready = std::env::var_os("TIMEM_UPGRADE_READY_FILE");
    std::env::remove_var("TIMEM_UPGRADE_READY_FILE");
    let restart = match server::prepare_restart(&args, restarted, inherited, ready.as_deref()) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("[timem_upgrade_restart] {error}");
            std::process::exit(2);
        }
    };
    // A login session cgroup is shared with unrelated processes, which makes
    // memory controllers structurally unusable. Relaunch into a private user
    // scope before any process-wide state is touched; a failed relaunch falls
    // back to the current scope with a visible warning.
    if !restarted {
        scope_isolation::relaunch_if_needed(&args);
    }
    // Best-effort orphan safety net. Exact ownership still requires a writable,
    // delegated resource-control subtree (cgroup v2 on Linux); unsupported
    // environments use process groups.
    // A scope relocation, an inherited terminal, or a previously crashed
    // instance can leave the terminal's foreground group owned by a dead
    // process group; terminal Ctrl+C would never reach this process. Reclaim
    // it once at startup so the advertised "Stop with Ctrl+C" contract holds.
    match agent_core::os::restore_terminal_foreground_to_current_group() {
        agent_core::os::TerminalForegroundRestore::Restored { from_pgid } => eprintln!(
            "[timem] reclaimed the terminal foreground group from process group {from_pgid}; Ctrl+C reaches this process again"
        ),
        agent_core::os::TerminalForegroundRestore::Failed { error } => eprintln!(
            "[timem] could not restore the terminal foreground group: {error}"
        ),
        agent_core::os::TerminalForegroundRestore::NotApplicable => {}
    }
    let _process_safety_net = agent_core::os::ensure_process_safety_net();
    let memory_root = match lifecycle_diagnostics::memory_root_from_args(&args) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("\nTimem Web could not start.\n\n{error}\n");
            exit_with_process_cleanup(2);
        }
    };
    if let Err(error) = agent_core::create_memory_dir(&memory_root) {
        eprintln!("[timem_web_diagnostics_unavailable] {error}");
        eprintln!("\nTimem Web could not start.\n\n{error}\n");
        exit_with_process_cleanup(2);
    }
    let workspace_lock = match acquire_workspace_instance_lock(&memory_root) {
        Ok(lock) => lock,
        Err(error) => {
            let message = server::friendly_workspace_instance_error(
                error,
                memory_root.to_string_lossy().as_ref(),
            );
            eprintln!("\nTimem Web could not start.\n\n{message}\n");
            exit_with_process_cleanup(2);
        }
    };
    let diagnostics = lifecycle_diagnostics::LifecycleDiagnostics::install_for(&memory_root, &args)
        .unwrap_or_else(|error| {
            eprintln!("[timem_web_diagnostics_unavailable] {error}");
            lifecycle_diagnostics::LifecycleDiagnostics::disabled()
        });
    if let Some(root) = diagnostics.root() {
        println!("Timem Web lifecycle diagnostics: {}", root.display());
    }

    // Debug-build-only process fault injection for deterministic diagnostics tests.
    // Release binaries do not compile this branch.
    #[cfg(debug_assertions)]
    if std::env::var("TIMEM_WEB_TEST_FAULT").as_deref() == Ok("panic_after_diagnostics_install") {
        diagnostics.event("test_fault_injected", serde_json::json!({"kind": "panic"}));
        panic!("injected panic with Bearer test-private-token");
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let message = format!("tokio_runtime_create_failed:{error}");
            diagnostics.finish("runtime_initialization_error", false, Some(&message));
            eprintln!("\nTimem Web could not start.\n\n{message}\n");
            exit_with_process_cleanup(2);
        }
    };

    match runtime.block_on(server::run(&args, &diagnostics, restart)) {
        Ok((reason, successor)) => {
            diagnostics.finish(reason.label(), true, None);
            if let Some(mut child) = successor {
                // Drop every task holding an AppState/instance lease before the
                // outer workspace lock. Slow teardown cannot consume the child's
                // short workspace acquisition budget.
                drop(runtime);
                drop(workspace_lock);
                use std::io::Write;
                if child
                    .stdin
                    .take()
                    .is_none_or(|mut pipe| pipe.write_all(&[1]).is_err())
                {
                    eprintln!(
                        "[timem_upgrade_restart] handoff failed after shutdown; restart manually"
                    );
                    exit_with_process_cleanup(2);
                }
            }
        }
        Err(error) => {
            diagnostics.finish("startup_or_runtime_error", false, Some(&error));
            eprintln!("{}", web_failure_banner(&error));
            exit_with_process_cleanup(2);
        }
    }
}

#[cfg(test)]
mod launch_mode_tests {
    use super::*;

    #[test]
    fn defaults_to_web_and_reserves_only_the_top_level_shell_flag() {
        assert_eq!(
            dispatch_mode(vec!["--public".to_string()]).unwrap(),
            LaunchMode::Web(vec!["--public".to_string()])
        );
        assert_eq!(
            dispatch_mode(vec![
                "--shell".to_string(),
                "--once-json".to_string(),
                "hello".to_string(),
            ])
            .unwrap(),
            LaunchMode::Shell(vec!["--once-json".to_string(), "hello".to_string()])
        );
    }

    #[test]
    fn shutdown_phase_errors_are_not_reported_as_startup_failures() {
        // Production regression: a busy session's context export timed out
        // during Ctrl+C teardown and the operator saw "could not start".
        let shutdown = format!(
            "{}prompt_context_export_failed:s:prompt_context_export_timeout",
            server::SHUTDOWN_PHASE_ERROR_PREFIX
        );
        let banner = web_failure_banner(&shutdown);
        assert!(banner.contains("shut down with errors"), "{banner}");
        assert!(!banner.contains("could not start"), "{banner}");
        assert!(
            banner.contains(&shutdown),
            "the underlying error must stay visible"
        );

        let startup = web_failure_banner("workspace_instance_lock_failed:/x");
        assert!(startup.contains("could not start"), "{startup}");
        assert!(
            startup.contains("workspace_instance_lock_failed"),
            "{startup}"
        );
    }

    #[test]
    fn help_and_version_print_and_return_without_process_cleanup() {
        // Help and version must not reach `exit_with_process_cleanup`: that
        // path removes managed process scopes from the real cgroup tree, and
        // a print-only flag must never touch it. Returning in-process proves
        // the path: `std::process::exit` (or any cleanup+exit) would take the
        // whole test binary down instead of coming back to this assertion.
        let root = std::env::temp_dir().join(format!("timem-cli-pure-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for flag in ["--help", "-h", "--version", "-V"] {
            let space = root.join(format!("mem{}", flag.trim_start_matches('-')));
            run_web(vec![
                flag.to_string(),
                "--space".to_string(),
                space.display().to_string(),
            ]);
            assert!(
                !space.exists(),
                "{flag} must not create its MEM: {}",
                space.display()
            );
        }
        assert!(
            !root.exists(),
            "print-only flags must not create anything under {}",
            root.display()
        );
    }

    #[test]
    fn duplicate_shell_selector_is_rejected() {
        assert_eq!(
            dispatch_mode(vec!["--shell".to_string(), "--shell".to_string()]),
            Err("duplicate_option:--shell".to_string())
        );
    }
}
