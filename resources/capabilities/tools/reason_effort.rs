//! The model asks for one step of reasoning depth; it never learns the level
//! names or the size of the range. Core owns the offset, the wire level is
//! always re-resolved from the endpoint config, and the tool is hidden when
//! the endpoint declares no ordered subset.
use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, ActionRuntime, AgentCore, ReasoningAdjustDirection};
use serde_json::json;

pub(crate) const MAX_REASON_CHARS: usize = 200;

fn parse(action: &ParsedAction) -> Result<(ReasoningAdjustDirection, String), String> {
    let direction = match action.input_str("op").as_str() {
        "boost" => ReasoningAdjustDirection::Boost,
        "decrease" => ReasoningAdjustDirection::Decrease,
        _ => return Err("reason_effort_action_invalid".into()),
    };
    let reason = action.input_raw_str("reason").trim().to_string();
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err("reason_effort_reason_too_long".into());
    }
    Ok((direction, reason))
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
        let (direction, _reason) = parse(action)?;
        let before = core.reasoning_adjust();
        let (outcome, level) = core
            .adjust_reasoning(direction)
            .map_err(|reason| reason.to_owned())?;
        if let Some(level) = level {
            // The stored session selection is the authority the picker shows
            // and the next request uses. If the Host cannot store it, the
            // step is rolled back and reported as failed rather than leaving
            // a pending offset the Host never learned about.
            if let Err(error) = runtime.apply_reasoning_level(&level) {
                core.restore_reasoning_adjust(before);
                return Err(error);
            }
            core.reasoning_level_stored(&level);
        }
        Ok(json!({ "status": outcome.status_text() }))
    };
    ActionExecution::Completed(match run() {
        Ok(report) => ActionOutcome::completed(format!(
            "Action result: reason_effort\n{report}\nThe change applies to your next request in this turn."
        )),
        Err(_) if runtime.should_cancel() => ActionOutcome::cancelled(
            "Action result: reason_effort\nstatus: cancelled".to_owned(),
        ),
        Err(reason) => ActionOutcome::failed(format!(
            "Action result: reason_effort\nerror: {reason}"
        )),
    })
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_reason_effort_tests.rs"]
mod tests;
