use crate::response_protocol::{ParsedAction, ParsedEnvelope};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreMemoryActivity {
    None,
    Read,
    Write,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoreActionKind {
    Bash {
        command: String,
        mode: String,
        /// Present in repeat mode: maximum attempts, interval, and the
        /// structured stop condition (`None` = run exactly N times).
        repeat: Option<CoreRepeatSpec>,
        timeout_ms: Option<i64>,
    },
    ShellJob {
        job_id: String,
    },
    Memory {
        surface: String,
        operation: String,
    },
    Capability {
        op: String,
        #[serde(rename = "capability_kind")]
        kind: String,
        id: String,
    },
    SelfTool {
        self_type: String,
    },
    ChatHistory {
        operation: String,
    },
    Timer {
        op: String,
        name: String,
    },
    Other {
        action: String,
    },
}

/// UI-facing projection of a run_bash repeat configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRepeatSpec {
    pub max_attempts: u64,
    pub interval_ms: u64,
    /// `until` condition as the single-key object the model provided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Value>,
}

fn repeat_kind_from_action(action: &ParsedAction) -> Option<CoreRepeatSpec> {
    let repeat = crate::shell_exec::RepeatSpec::from_action(action).ok()??;
    Some(CoreRepeatSpec {
        max_attempts: repeat.max_attempts,
        interval_ms: repeat.interval_ms,
        until: repeat.until.as_ref().map(|until| match until {
            crate::shell_exec::UntilCondition::ExitCode(code) => {
                serde_json::json!({"exit_code": code})
            }
            crate::shell_exec::UntilCondition::FileExists(path) => {
                serde_json::json!({"file_exists": path})
            }
            crate::shell_exec::UntilCondition::FileAbsent(path) => {
                serde_json::json!({"file_absent": path})
            }
            crate::shell_exec::UntilCondition::ProcessExited(pid) => {
                serde_json::json!({"process_exited": pid})
            }
            crate::shell_exec::UntilCondition::OutputContains(text) => {
                serde_json::json!({"output_contains": text})
            }
            crate::shell_exec::UntilCondition::Command(command) => {
                serde_json::json!({"command": command})
            }
        }),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreNotification {
    ModelResponse {
        status: String,
        free_talk: String,
        final_answer: String,
        continue_work: bool,
    },
    Action {
        action: String,
        action_id: String,
        input: Value,
        kind: CoreActionKind,
        active: bool,
        memory_activity: CoreMemoryActivity,
    },
}

fn action_memory_activity(action: &ParsedAction) -> CoreMemoryActivity {
    match action.action.as_str() {
        "memmgr" => memmgr_memory_activity(action),
        _ => CoreMemoryActivity::None,
    }
}

fn action_active(action: &ParsedAction) -> bool {
    crate::shell_exec::is_local_shell_action(&action.action)
        || (action.action == "capmgr" && action.input_lower("op") == "job_status")
}

fn memmgr_memory_activity(action: &ParsedAction) -> CoreMemoryActivity {
    let mem_type = action.input_str("type");
    let op = action.input_str("op");
    match (mem_type.as_str(), op.as_str()) {
        ("durable", "schema" | "sql") => CoreMemoryActivity::Read,
        ("durable", _) => CoreMemoryActivity::Write,
        _ => CoreMemoryActivity::None,
    }
}

pub fn notifications_from_envelope(envelope: &ParsedEnvelope) -> Vec<CoreNotification> {
    let mut events = Vec::new();
    events.push(CoreNotification::ModelResponse {
        status: if envelope.continue_work {
            "working".to_string()
        } else {
            "finished".to_string()
        },
        free_talk: envelope.thought.trim().to_string(),
        final_answer: envelope.final_answer.trim().to_string(),
        continue_work: envelope.continue_work,
    });
    events.extend(envelope.next_actions.iter().map(notification_from_action));
    events
}

pub fn notification_from_action(action: &ParsedAction) -> CoreNotification {
    CoreNotification::Action {
        action: action.action.clone(),
        action_id: action.call_id.clone(),
        input: action.raw_input.clone(),
        kind: action_kind(action),
        active: action_active(action),
        memory_activity: action_memory_activity(action),
    }
}

fn action_kind(action: &ParsedAction) -> CoreActionKind {
    match action.action.as_str() {
        "run_bash" | "run_powershell" => {
            // Repeat-mode input is valid when `repeat` is present; a malformed
            // combination still projects as repeat so the UI shows what was
            // attempted while the executor reports the validation error.
            let repeat_requested =
                action.raw_input.get("repeat").is_some() || action.raw_input.get("until").is_some();
            let repeat = if repeat_requested {
                Some(repeat_kind_from_action(action).unwrap_or_else(|| {
                    CoreRepeatSpec {
                        max_attempts: action.input_u64("repeat").unwrap_or(0),
                        interval_ms: action.input_u64("interval_ms").unwrap_or(0),
                        until: action
                            .raw_input
                            .get("until")
                            .and_then(|until| until.as_object())
                            .map(|_| serde_json::json!({"invalid": true})),
                    }
                }))
            } else {
                None
            };
            let is_repeat = repeat.is_some();
            CoreActionKind::Bash {
                command: crate::shell_exec::display_regular_command(action),
                mode: if is_repeat {
                    "repeat".to_string()
                } else if action.background() {
                    "background".to_string()
                } else {
                    "normal".to_string()
                },
                repeat,
                timeout_ms: if is_repeat || action.background() {
                    None
                } else {
                    Some(action.timeout_ms_i64(5000))
                },
            }
        }
        "memmgr" => CoreActionKind::Memory {
            surface: action.input_str("type"),
            operation: action.input_str("op"),
        },
        "capmgr" => CoreActionKind::Capability {
            op: action.input_str("op"),
            kind: action.input_str("kind"),
            id: if matches!(
                action.input_lower("op").as_str(),
                "job_status" | "job_cancel"
            ) {
                action.input_str("job_id")
            } else {
                action.input_str("id")
            },
        },
        "self_tool" => CoreActionKind::SelfTool {
            self_type: action.input_str("type"),
        },
        "chat_history_query" => CoreActionKind::ChatHistory {
            operation: "query".to_string(),
        },
        "timer_after" | "timer_every" | "timer_on" => {
            let name = action.input_str("name");
            CoreActionKind::Timer {
                op: "new".to_string(),
                name: if name.is_empty() {
                    action.input_str("prompt")
                } else {
                    name
                },
            }
        }
        "timer_cancel" => CoreActionKind::Timer {
            op: "del".to_string(),
            name: action.input_str("name"),
        },
        other => CoreActionKind::Other {
            action: other.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "../tests/unit/notification_tests.rs"]
mod tests;
