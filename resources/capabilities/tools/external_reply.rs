//! Structured reply to one external request the model has actually seen.
//! Core validates the opaque key against the keys drained into this turn and
//! submits the draft to the Host, which owns correlation and delivery policy.
//! `recorded` only means the draft is bound to that request, never delivered.
use crate::host::{external_reply_topic_event, CoreTopicEvent, EXTERNAL_REPLY_MAX_BYTES};
use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, ActionRuntime, AgentCore};
use serde_json::json;

const MAX_KEY_CHARS: usize = 128;

pub(crate) fn parse(action: &ParsedAction) -> Result<(String, String, bool), String> {
    let key = action.input_str("request_id").trim().to_string();
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS {
        return Err("external_reply_request_id_invalid".into());
    }
    let reply = action.input_raw_str("reply").trim().to_string();
    if reply.is_empty() {
        return Err("external_reply_reply_required".into());
    }
    if reply.len() > EXTERNAL_REPLY_MAX_BYTES {
        return Err("external_reply_reply_too_large".into());
    }
    // `final` defaults to true: one answer closes the request. `false` marks an
    // optional progress note or acknowledgement; the model decides, the Host
    // bounds how many non-final messages a request accepts.
    let is_final = match action.raw_input.get("final") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Bool(value)) => *value,
        Some(serde_json::Value::String(text)) if text == "true" => true,
        Some(serde_json::Value::String(text)) if text == "false" => false,
        Some(_) => return Err("external_reply_final_invalid".into()),
    };
    Ok((key, reply, is_final))
}

fn topic_event(core: &AgentCore, key: &str, reply: &str, is_final: bool) -> CoreTopicEvent {
    external_reply_topic_event(core.current_session_id(), key, reply, is_final)
}

pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    execute_reply(core, runtime, parse(action), false)
}

pub(crate) fn execute_reply(
    core: &mut AgentCore,
    runtime: &mut dyn ActionRuntime,
    draft: Result<(String, String, bool), String>,
    require_recorded: bool,
) -> ActionExecution {
    let run = || -> Result<serde_json::Value, String> {
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        let (key, reply, is_final) = draft?;
        if !core.external_reply_key_is_pending(&key) {
            return Ok(json!({ "status": "unknown_request_id" }));
        }
        let Some(receipt) =
            runtime.request_external_reply(&topic_event(core, &key, &reply, is_final))
        else {
            return Ok(json!({ "status": "host_unavailable" }));
        };
        // Only a recorded final answer (or a Host that closed the request)
        // makes the key unanswerable; a recorded progress note keeps it open.
        let closed =
            receipt.closed || (is_final && receipt.accepted && receipt.status == "recorded");
        if closed {
            core.record_external_reply(&key);
        }
        if require_recorded && (!receipt.accepted || receipt.status != "recorded") {
            return Err("Host did not confirm recording; do not automatically resend".into());
        }
        Ok(json!({ "status": receipt.status, "closed": closed }))
    };
    ActionExecution::Completed(match run() {
        Ok(report) if require_recorded && report["status"]!="recorded" => ActionOutcome::failed("Host did not confirm recording; do not automatically resend".to_string()),
        Ok(report) => ActionOutcome::completed(format!(
            "Action result: external_reply\n{report}\n`recorded` only means the Host bound this message to that request; whether it is sent is the Host's decision."
        )),
        Err(_) if runtime.should_cancel() => ActionOutcome::cancelled(
            "Action result: external_reply\nstatus: cancelled".to_owned(),
        ),
        Err(reason) => ActionOutcome::failed(format!(
            "Action result: external_reply\nerror: {reason}"
        )),
    })
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_external_reply_tests.rs"]
mod tests;
