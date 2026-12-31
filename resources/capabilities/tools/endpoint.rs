//! Endpoint drafts never select a MEM, read credentials or execute commands.
use crate::{
    response_protocol::ParsedAction, ActionExecution, ActionOutcome, ActionRuntime, AgentCore,
    CoreSessionState, CoreTopic, CoreTopicEvent, HostDecision,
};
use serde_json::{json, Value};

pub const CONFIRM: &str = "core.user.endpoint.request";
pub const RESOLVED: &str = "core.user.endpoint.resolved";
pub const CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Clone)]
pub enum Command {
    List {
        offset: usize,
    },
    Get {
        id: String,
    },
    /// Secret-free candidate row with the calling Agent's override.
    Target {
        id: String,
    },
    /// Named switch preview: resolve an exact mailbox ID, then return the
    /// target's route and candidate row plus the Host's relation facts and
    /// the canonical actor and target mailbox IDs for confirmation.
    TargetAgent {
        agent: String,
        id: String,
    },
    Validate(Draft),
    Save(Draft),
    Current,
    Mcp,
    PreviewMcp(crate::timem_aboutme_cli::McpChange),
    ApplyMcp {
        change: crate::timem_aboutme_cli::McpChange,
        expected: String,
    },
    Timers,
    Timer {
        id: String,
    },
    EditTimer {
        expected: Value,
        edit: crate::timem_aboutme_cli::TimerEdit,
    },
    ApplyCurrent {
        expected: Value,
        change: crate::timem_aboutme_cli::Change,
    },
    /// Toggle one ordinary (non-builtin) Skill of the calling Agent. The
    /// Host owns the library and repeats the builtin refusal
    /// (`skill_builtin_managed`) fail closed; the change applies from the
    /// next Turn.
    ToggleSkill {
        id: String,
        enabled: bool,
        /// The state the user approved: path, previous flag and the cwd of the
        /// entry as previewed. The Host re-reads the library in that same cwd
        /// and refuses (`skill_stale`) when any of it moved in between.
        expected: Value,
    },
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub target: Option<(String, String)>,
    pub patch: Value,
}

fn parse(action: &ParsedAction) -> Result<Command, String> {
    let op = action.input_str("op");
    let id = action.input_str("id");
    let revision = action.input_str("revision");
    let has = |k: &str| action.raw_input.get(k).is_some();
    if id.len() > 128
        || revision.len() > 128
        || (has("id") && id.is_empty())
        || (has("revision") && revision.is_empty())
    {
        return Err("invalid_endpoint_reference".into());
    }
    match op.as_str() {
        "list" if !has("id") && !has("revision") && !has("json") => {
            let offset = if has("offset") {
                action
                    .input_u64("offset")
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("invalid_offset")?
            } else {
                0
            };
            Ok(Command::List { offset })
        }
        "get" if has("id") && !has("revision") && !has("json") && !has("offset") => {
            Ok(Command::Get { id })
        }
        "save" | "validate" if !has("offset") && has("id") == has("revision") => {
            let raw = action.input_raw_str("json");
            if raw.len() > 16384 {
                return Err("endpoint_draft_too_large".into());
            }
            let patch: Value = serde_json::from_str(&raw).map_err(|_| "invalid_endpoint_json")?;
            if patch.as_object().is_none_or(|m| m.is_empty()) {
                return Err("endpoint_object_required".into());
            }
            // Save also starts with read-only preparation. Only the exact
            // prepared patch can be passed to the Host after confirmation.
            Ok(Command::Validate(Draft {
                target: has("id").then_some((id, revision)),
                patch,
            }))
        }
        _ => Err("invalid_endpoint_arguments".into()),
    }
}

pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    let run = |runtime: &mut dyn ActionRuntime| -> Result<Value, String> {
        if !core.endpoint_selected || runtime.should_cancel() {
            return Err("endpoint_unavailable".into());
        }
        let command = parse(action)?;
        if action.input_str("op") != "save" {
            return runtime.endpoint_command(command);
        }
        let Command::Validate(draft) = command else {
            return Err("invalid_endpoint_operation".into());
        };
        save(&core.current_session_id(), draft, runtime)
    };
    let result = run(runtime);
    ActionExecution::Completed(match result {
        Ok(report) => ActionOutcome::completed(format!("Action result: endpoint\n{report}")),
        Err(_) if runtime.should_cancel() => {
            ActionOutcome::cancelled("Action result: endpoint\nstatus: cancelled")
        }
        Err(reason) => ActionOutcome::failed(format!("Action result: endpoint\nerror: {reason}")),
    })
}

pub(crate) fn save(
    session: &str,
    draft: Draft,
    runtime: &mut dyn ActionRuntime,
) -> Result<Value, String> {
    let preview = runtime.endpoint_command(Command::Validate(draft.clone()))?;
    confirm(session, &preview, runtime)?;
    runtime.endpoint_command(Command::Save(draft))
}

pub(crate) fn confirm(
    session: &str,
    preview: &Value,
    runtime: &mut dyn ActionRuntime,
) -> Result<(), String> {
    let message = preview
        .get("confirmation")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("endpoint_preview_missing")?;
    let event = CoreTopicEvent::new(
        session,
        CoreTopic::new(
            CONFIRM,
            json!({"expects_reply":true,"kind":"endpoint_write"}),
        ),
        CoreSessionState::WaitingUserWithTimeout {
            timeout: CONFIRM_TIMEOUT,
        },
        json!({"kind":"endpoint_write","safe_default":"decline","request_id":crate::host::next_topic_request_id("endpoint"),"request":{"message":message}}),
    );
    let accepted = !runtime.should_cancel()
        && runtime.confirm_endpoint(&event) == HostDecision::Accept
        && !runtime.should_cancel();
    runtime.on_core_topic_events(&[CoreTopicEvent::new(
        session,
        CoreTopic::new(RESOLVED, json!({})),
        CoreSessionState::Running,
        json!({"request_id":event.request_id(),"accepted":accepted}),
    )]);
    if !accepted {
        return Err("endpoint_not_approved".into());
    }
    Ok(())
}
