use super::*;
use crate::{ActionStatus, CoreProfile};
use serde_json::json;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn publish_action_returns_ready_only_after_runtime_self_test() {
    let root = std::env::temp_dir().join(format!(
        "timem_toolgen_action_{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut core = AgentCore::new(
        "prompt",
        CoreProfile {
            model: "test".to_string(),
        },
        &root,
    );
    core.set_tool_repo_session_id("session-action");
    let draft = core.tool_repo().create_draft().unwrap();
    fs::write(
        draft.join("README.md"),
        "# inspect-log\n\n`inspect-log --self-test`\n",
    )
    .unwrap();
    #[cfg(unix)]
    let (language, entrypoint, script) = ("bash", "tool.sh", "#!/bin/bash\necho verified\n");
    #[cfg(windows)]
    let (language, entrypoint, script) = ("powershell", "tool.ps1", "Write-Output 'verified'\n");
    fs::write(draft.join(entrypoint), script).unwrap();
    fs::write(
        draft.join(".timem-tool.json"),
        serde_json::to_string_pretty(&json!({
            "name": "inspect-log",
            "type": "debug",
            "language": language,
            "entrypoint": entrypoint,
            "synopsis": "inspect-log <file>",
            "self_test": {"args": ["--self-test"], "timeout_ms": 2000}
        }))
        .unwrap(),
    )
    .unwrap();
    let action = ParsedAction {
        action: "toolgen".to_string(),
        name: None,
        call_id: "test_call".to_string(),
        raw_input: json!({"op":"publish", "draft_path":draft}),
    };
    let ActionExecution::Completed(outcome) = execute_action(&mut core, &action);
    assert_eq!(outcome.status, ActionStatus::Completed);
    assert!(outcome.text.contains("status: ready"));
    assert!(outcome.text.contains("validation_output:\nverified"));
    let _ = fs::remove_dir_all(root);
}
