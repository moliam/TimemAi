//! Keep the process-wide Linux subreaper in its own test binary: it must not
//! collect child statuses from unrelated tests running in parallel.
#![cfg(target_os = "linux")]

use agent_core::capability::{CapabilityHostProfile, CapabilityRegistry};
use agent_core::{
    os, AgentCore, BashApprovalMode, CoreProfile, CoreStep, LlmResponse, ResponseProtocolKind,
    UsageStats,
};
use std::{fs, path::Path, thread, time::Duration};

fn session(dir: &Path, id: &str) -> AgentCore {
    let mut core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        dir,
    );
    core.set_capability_registry(CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::with_local_command_execution(),
    ));
    core.set_response_protocol(ResponseProtocolKind::Json);
    core.set_bash_approval_mode(BashApprovalMode::Approve);
    core.change_prompt_cwd(dir.to_str().unwrap()).unwrap();
    core.record_turn_start_audit(&dir.join("audit.json"), id, "turn", "work");
    core.begin_turn("work", None);
    core
}

#[test]
fn model_requests_isolate_runtime_adoptions_from_session_jobs() {
    assert!(os::install_process_subreaper());
    let dir = std::env::temp_dir().join(format!("timem-adoption-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut owner = session(&dir, "owner");
    let mut other = session(&dir, "other");
    // The helper loses its direct parent, but remains inside the Job. Keep
    // the launcher alive even on a machine without delegated cgroup v2.
    let wait = "for ((i=0; i<200; ++i)); do test -e release && break; sleep 0.05; done";
    let cmd = format!("setsid --fork bash -c 'echo $$ > helper.pid; {wait}'; {wait}");
    let step = owner.apply_model_response(LlmResponse {
        tool_calls: Vec::new(),
        content: serde_json::json!({"working_still_action": [{"run_bash": {
            "cmd": cmd, "background": true
        }}]})
        .to_string(),
        model_name: "test".into(),
        usage: UsageStats::zero(),
        truncated: false,
    });
    assert!(matches!(step, CoreStep::NeedModel { .. }));
    let mut reaper = os::FallbackProcessReaper::for_runtime();
    let mut helper = None;
    for _ in 0..100 {
        reaper.reap_adopted_zombies();
        if let Some(pid) = fs::read_to_string(dir.join("helper.pid"))
            .ok()
            .and_then(|pid| pid.trim().parse::<u32>().ok())
        {
            if os::fallback_process_snapshots()
                .iter()
                .any(|p| p.pid == pid && !p.zombie)
            {
                helper = Some(pid);
                break;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    let pid = helper.expect("platform must observe the exact live helper");
    let jobs = owner.query_running_shell_jobs_for_session("owner");
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    if let Some(scope) = job.notes.strip_prefix("cgroup: ") {
        let members = fs::read_to_string(Path::new(scope).join("cgroup.procs")).unwrap();
        assert!(members.lines().any(|member| member.parse() == Ok(pid)));
    }
    let foreign = other.build_model_request_prompt("base");
    let own = owner.build_model_request_prompt("base");
    let repeated = other.build_model_request_prompt("base");
    fs::write(dir.join("release"), "").unwrap();
    for _ in 0..100 {
        reaper.reap_adopted_zombies();
        if !os::fallback_process_snapshots()
            .iter()
            .any(|p| p.pid == pid)
            && owner
                .query_running_shell_jobs_for_session("owner")
                .is_empty()
        {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let exit = owner.build_model_request_prompt("base");
    fs::remove_dir_all(dir).unwrap();
    for prompt in [&foreign, &repeated, &own] {
        assert!(!prompt.contains(&format!("| {pid} |")), "{prompt}");
        assert!(!prompt.contains(&format!("/proc/{pid}")), "{prompt}");
        assert!(!prompt.contains("unowned child processes"), "{prompt}");
    }
    assert!(own.contains(&job.command), "{own}");
    for prompt in [&foreign, &repeated] {
        assert!(!prompt.contains(&job.command), "{prompt}");
        assert!(!prompt.contains(&format!("| {} |", job.pid)), "{prompt}");
        if !job.notes.is_empty() {
            assert!(!prompt.contains(&job.notes), "{prompt}");
        }
    }
    assert!(
        exit.contains(&format!("RUNNING_JOB_UPDATE: pid={},", job.pid)),
        "{exit}"
    );
    assert!(!os::fallback_process_snapshots()
        .iter()
        .any(|p| p.pid == pid));
    let events = os::take_orphan_process_events();
    for state in ["adopted", "reaped"] {
        assert!(
            events.iter().any(|e| e.pid == pid && e.state == state),
            "{events:?}"
        );
    }
}
