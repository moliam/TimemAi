use crate::host::validated_expect_event;
use crate::response_protocol::ParsedAction;
use crate::timer_shared::failed;
use crate::{
    ActionExecution, ActionOutcome, ActionRuntime, AgentCore, WaitEventRequest, WaitEventResult,
};
use std::time::Duration;

/// Largest wait a single call may ask for; the manifest documents the same bound.
const WAIT_EVENT_MAX_TIMEOUT_SECS: u64 = 1800;
pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    let timeout_secs = match action.input_u64("timeout_secs") {
        Some(secs) if (1..=WAIT_EVENT_MAX_TIMEOUT_SECS).contains(&secs) => secs,
        Some(_) => {
            return failed(
                "wait_event",
                format!("timeout_secs must be between 1 and {WAIT_EVENT_MAX_TIMEOUT_SECS}."),
            )
        }
        None => {
            return failed(
                "wait_event",
                "Provide timeout_secs (1..1800): how long to wait for the next event.",
            )
        }
    };
    // What is awaited, validated by the runtime before any wait: the model
    // states it in the user's language and the interface shows it as is.
    let expect_event = match validated_expect_event(
        action
            .raw_input
            .get("expect_event")
            .and_then(serde_json::Value::as_str),
    ) {
        Ok(expect_event) => expect_event,
        Err(reason) => return failed("wait_event", reason),
    };
    let session_id = core.current_session_id();
    let pending_job = || {
        core.shell_jobs
            .has_pending_completion_for_session(&session_id)
    };
    match runtime.wait_for_wake(
        WaitEventRequest {
            timeout: Duration::from_secs(timeout_secs),
            expect_event,
        },
        &pending_job,
        &|pending| core.wait_context_changes_prompt(pending),
    ) {
        WaitEventResult::EventReceived => {
            ActionExecution::Completed(ActionOutcome::completed("event received"))
        }
        WaitEventResult::Timeout => ActionExecution::Completed(ActionOutcome::timeout("timeout")),
        WaitEventResult::Cancelled => {
            ActionExecution::Completed(ActionOutcome::cancelled("cancelled"))
        }
        WaitEventResult::Unavailable => failed(
            "wait_event",
            "capability_unavailable: this runtime does not support waiting inside the turn.",
        ),
        WaitEventResult::Concurrent => failed(
            "wait_event",
            "invalid_state: another wait_event is already active on this Agent; wait for it to return first.",
        ),
    }
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_wait_event_tests.rs"]
mod tests;
