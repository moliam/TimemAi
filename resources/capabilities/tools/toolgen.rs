use crate::response_protocol::ParsedAction;
use crate::{ActionExecution, ActionOutcome, AgentCore, SessionToolRepo};
use std::path::Path;

pub(crate) fn execute_action(core: &mut AgentCore, action: &ParsedAction) -> ActionExecution {
    let op = action.input_lower("op");
    if op != "publish" {
        return ActionExecution::Completed(ActionOutcome::failed(format!(
            "Action result: toolgen\nop: {op}\nerror: No tool was published: toolgen only \
             supports op=\"publish\" with a draft_path (detail: unsupported_op)."
        )));
    }
    let draft_path = action.input_raw_str("draft_path");
    let repo = core.tool_repo();
    ActionExecution::Completed(publish_outcome(&repo, Path::new(draft_path.trim())))
}

fn publish_outcome(repo: &SessionToolRepo, draft_path: &Path) -> ActionOutcome {
    match repo.publish(draft_path) {
        Ok(result) => ActionOutcome::completed(format!(
            "Action result: toolgen\nop: publish\nstatus: ready\ntool_id: {}\nname: {}\npath: {}\nupdated_existing: {}\nvalidation_output:\n{}",
            result.summary.tool_id,
            result.summary.name,
            result.summary.path,
            result.updated_existing,
            if result.validation_output.trim().is_empty() {
                "(self-test passed without output)"
            } else {
                result.validation_output.trim()
            },
        )),
        Err(error) => ActionOutcome::failed(format!(
            "Action result: toolgen\nop: publish\nstatus: validation_failed\ndraft_path: {}\nerror: {}\nThe draft remains unpublished. Correct it before retrying.",
            draft_path.display(),
            error,
        )),
    }
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_toolgen_tests.rs"]
mod tests;
