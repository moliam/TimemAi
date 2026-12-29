use crate::response_protocol::ParsedAction;
use crate::{
    capmgr, mailbox, memmgr, memo, readfile, self_tool, shell_exec, task_finished, timer_after,
    timer_cancel, timer_every, timer_on, toolgen, wait_event,
};
use crate::{ActionExecution, ActionRuntime, AgentCore};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(crate) const BUILTIN_TOOL_BINDINGS: &[&str] = &[
    "memmgr",
    "capmgr",
    "memo",
    "timer_after",
    "timer_every",
    "timer_on",
    "timer_cancel",
    "wait_event",
    "mailbox",
    "endpoint",
    "reason_effort",
    "external_reply",
    "choice",
    "context_compress",
    "emit_content",
    "readfile",
    "run_bash",
    "run_powershell",
    "self_tool",
    "task_finished",
    "toolgen",
];

type BuiltinToolCallback =
    fn(&mut AgentCore, &ParsedAction, &mut dyn ActionRuntime) -> ActionExecution;

pub(crate) fn execute_builtin_tool(
    core: &mut AgentCore,
    binding_name: &str,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> Result<Option<ActionExecution>, BuiltinToolFailure> {
    let Some(callback) = builtin_tool_callback(binding_name) else {
        return Ok(None);
    };
    catch_builtin_execution(|| callback(core, action, runtime)).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BuiltinToolFailure;

fn catch_builtin_execution<F>(execute: F) -> Result<ActionExecution, BuiltinToolFailure>
where
    F: FnOnce() -> ActionExecution,
{
    catch_unwind(AssertUnwindSafe(execute)).map_err(|_| BuiltinToolFailure)
}

fn builtin_tool_callback(binding_name: &str) -> Option<BuiltinToolCallback> {
    match binding_name {
        "capmgr" => Some(execute_capmgr),
        "memo" => Some(execute_memo),
        "mailbox" => Some(execute_mailbox),
        "endpoint" => Some(crate::endpoint::execute_action),
        "reason_effort" => Some(crate::reason_effort::execute_action),
        "external_reply" => Some(crate::external_reply::execute_action),
        "choice" => Some(crate::choice::execute_action),
        "timer_after" => Some(execute_timer_after),
        "timer_every" => Some(execute_timer_every),
        "timer_on" => Some(execute_timer_on),
        "timer_cancel" => Some(execute_timer_cancel),
        "wait_event" => Some(execute_wait_event),
        "context_compress" => Some(execute_context_compress),
        "memmgr" => Some(execute_memmgr),
        "emit_content" => Some(crate::emit_content::execute_action),
        "readfile" => Some(execute_readfile),
        "self_tool" => Some(execute_self_tool),
        "task_finished" => Some(execute_task_finished),
        // Pre-rename alias so in-flight contexts keep working.
        "turn_finished" => Some(execute_task_finished),
        "run_bash" | "run_powershell" => Some(execute_local_shell),
        "toolgen" => Some(execute_toolgen),
        _ => None,
    }
}

fn execute_context_compress(
    _core: &mut AgentCore,
    _action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    // AgentCore promotes this intrinsic action before ordinary dispatch so it
    // can atomically rewrite prompt state. This callback is a defensive guard
    // that also keeps manifest and compiled binding registries paired.
    ActionExecution::Completed(crate::ActionOutcome::failed(
        "Action result: context_compress\nerror: This context_compress call reached the \
         ordinary dispatch path and was not executed; the runtime promotes \
         context_compress before dispatch (detail: intrinsic_dispatch_required). \
         Retry the compression normally.",
    ))
}

fn execute_toolgen(
    core: &mut AgentCore,
    action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    toolgen::execute_action(core, action)
}

fn execute_capmgr(
    core: &mut AgentCore,
    action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    ActionExecution::Completed(capmgr::execute_action_outcome(core, action))
}

fn execute_memmgr(
    core: &mut AgentCore,
    action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    ActionExecution::Completed(memmgr::execute_outcome(core, action))
}

fn execute_self_tool(
    core: &mut AgentCore,
    action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    ActionExecution::Completed(self_tool::execute_action_outcome(core, action))
}

fn execute_memo(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    memo::execute_action(core, action, runtime)
}

fn execute_timer_after(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    timer_after::execute_action(core, action, runtime)
}

fn execute_wait_event(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    wait_event::execute_action(core, action, runtime)
}

fn execute_timer_every(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    timer_every::execute_action(core, action, runtime)
}

fn execute_timer_on(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    timer_on::execute_action(core, action, runtime)
}

fn execute_timer_cancel(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    timer_cancel::execute_action(core, action, runtime)
}

fn execute_mailbox(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    mailbox::execute_action(core, action, runtime)
}

fn execute_task_finished(
    core: &mut crate::AgentCore,
    action: &crate::response_protocol::ParsedAction,
    runtime: &mut dyn crate::ActionRuntime,
) -> crate::ActionExecution {
    task_finished::execute_action(core, action, runtime)
}

fn execute_readfile(
    core: &mut AgentCore,
    action: &ParsedAction,
    _runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    ActionExecution::Completed(readfile::execute_action_outcome(core, action))
}

fn execute_local_shell(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    // Live output snapshots project through a bridge that owns the action
    // identity and throttle; the executor only sees the ActionRuntime trait.
    let session_id = core.current_session_id();
    let mut runtime =
        crate::RunningOutputBridge::new(runtime, session_id, &action.action, &action.call_id);
    shell_exec::execute_run_bash_action(core, action, &mut runtime)
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_registry_tests.rs"]
mod tests;
