//! Posts one question with explicit options to the user's Interface. Core
//! validates the shape, mints the `choice_id` and hands the question to the
//! Host without waiting: the pick is the user's and arrives later as a new
//! user message, never as this action's result. `posted` only means a Host
//! took the question, not that the user has seen or answered it.
use crate::host::{choice_topic_event, next_topic_request_id};
use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, ActionRuntime, AgentCore};
use serde_json::json;

pub(crate) const MAX_QUESTION_BYTES: usize = 1024;
pub(crate) const MAX_OPTION_BYTES: usize = 256;
pub(crate) const MIN_OPTIONS: usize = 2;
pub(crate) const MAX_OPTIONS: usize = 8;
pub(crate) const TIMEOUT_UNLIMITED: i64 = -1;
pub(crate) const TIMEOUT_MAX_SECS: i64 = 86_400;

/// Validated question. `options` keeps the model's order with duplicates
/// removed; `timeout_secs` is -1 or within 1..=86400.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChoiceRequest {
    pub question: String,
    pub options: Vec<String>,
    pub timeout_secs: i64,
    pub placement: ChoicePlacement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChoicePlacement {
    Working,
    Final,
}

impl ChoicePlacement {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ChoicePlacement::Working => "working",
            ChoicePlacement::Final => "final",
        }
    }
}

pub(crate) fn parse(action: &ParsedAction) -> Result<ChoiceRequest, String> {
    let question = action.input_raw_str("question");
    let question = question.trim();
    if question.is_empty() {
        return Err("choice_question_required".into());
    }
    if question.len() > MAX_QUESTION_BYTES {
        return Err("choice_question_too_large".into());
    }
    let raw_options = match action.raw_input.get("options") {
        Some(serde_json::Value::Array(items)) => items.clone(),
        Some(_) => return Err("choice_options_must_be_array".into()),
        None => return Err("choice_options_required".into()),
    };
    if raw_options.len() < MIN_OPTIONS || raw_options.len() > MAX_OPTIONS {
        return Err("choice_options_count_invalid".into());
    }
    let mut options: Vec<String> = Vec::with_capacity(raw_options.len());
    for item in raw_options {
        let Some(text) = item.as_str() else {
            return Err("choice_option_must_be_string".into());
        };
        let text = text.trim();
        if text.is_empty() {
            return Err("choice_option_empty".into());
        }
        if text.len() > MAX_OPTION_BYTES {
            return Err("choice_option_too_large".into());
        }
        if !options.iter().any(|known| known == text) {
            options.push(text.to_owned());
        }
    }
    if options.len() < MIN_OPTIONS {
        return Err("choice_options_not_distinct".into());
    }
    // -1 keeps the question open until answered; anything else must be a
    // positive number of seconds within one day. Absent means -1.
    let timeout_secs = match action.raw_input.get("timeout_secs") {
        None | Some(serde_json::Value::Null) => TIMEOUT_UNLIMITED,
        Some(serde_json::Value::Number(number)) => {
            let Some(value) = number.as_i64() else {
                return Err("choice_timeout_invalid".into());
            };
            if value == TIMEOUT_UNLIMITED || (1..=TIMEOUT_MAX_SECS).contains(&value) {
                value
            } else {
                return Err("choice_timeout_invalid".into());
            }
        }
        Some(_) => return Err("choice_timeout_invalid".into()),
    };
    let placement = match action.raw_input.get("placement") {
        None | Some(serde_json::Value::Null) => ChoicePlacement::Working,
        Some(serde_json::Value::String(value)) if value == "working" => ChoicePlacement::Working,
        Some(serde_json::Value::String(value)) if value == "final" => ChoicePlacement::Final,
        Some(_) => return Err("choice_placement_invalid".into()),
    };
    Ok(ChoiceRequest {
        question: question.to_owned(),
        options,
        timeout_secs,
        placement,
    })
}

pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    let mut run = || -> Result<serde_json::Value, String> {
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        // Fail closed: the tool exists only for Interfaces that declared
        // `choice_support`; a guessed call on any other surface never posts.
        if !core.capability_contains_tool("choice") {
            return Err("choice_unavailable".into());
        }
        let request = parse(action)?;
        // The topic counter restarts with the Host. A stale browser confirmation
        // must not select an unrelated question in the same restored Agent.
        use std::hash::BuildHasher;
        let nonce = std::collections::hash_map::RandomState::new().hash_one(());
        let choice_id = format!("{}_{nonce:016x}", next_topic_request_id("choice"));
        let event = choice_topic_event(
            core.current_session_id(),
            &choice_id,
            &request.question,
            &request.options,
            request.timeout_secs,
            request.placement.as_str(),
        );
        if !runtime.post_choice(&event) {
            return Ok(json!({ "status": "host_unavailable" }));
        }
        Ok(json!({ "status": "posted", "choice_id": choice_id }))
    };
    ActionExecution::Completed(match run() {
        Ok(report) => ActionOutcome::completed(format!(
            "Action result: choice\n{report}\n`posted` only means the question was handed to the user's Interface; the pick arrives later as a user message, never as this result."
        )),
        Err(_) if runtime.should_cancel() => ActionOutcome::cancelled(
            "Action result: choice\nstatus: cancelled".to_owned(),
        ),
        Err(reason) => ActionOutcome::failed(format!(
            "Action result: choice\nerror: {reason}"
        )),
    })
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_choice_tests.rs"]
mod tests;
