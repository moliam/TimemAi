//! One bounded data path. Routing fields are fixed before reading any data.
use crate::response_protocol::{ParsedAction, ParsedActionGroup};
use crate::{
    executor, readfile, shell_exec, ActionExecution, ActionOutcome, ActionRuntime, AgentCore,
};
use serde::Deserialize;
use serde_json::Value;
const LIMIT: usize = 64 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

// Project only explicitly supported fields; new capabilities never become routes implicitly.
pub(crate) fn project_schema(
    tools: &mut std::collections::BTreeMap<String, crate::capability::ToolManifest>,
) {
    let Some(manifest) = tools.get("emit_content") else {
        return;
    };
    if manifest.binding.binding_type != "builtin" || manifest.binding.name != "emit_content" {
        return;
    }
    let mut schema = manifest.input_schema.provider_schema.clone();
    let props = &mut schema["properties"];
    if let Some(read) = tools.get("readfile") {
        props["parts"]["items"]["properties"]["readfile"] =
            read.input_schema.provider_schema.clone();
    }
    if let Some(mail) = tools.get("mailbox") {
        for key in [
            "to",
            "mail_id",
            "resp_timeout",
            "max_wait",
            "queue_timeout",
            "wakeup",
        ] {
            if let Some(field) = mail.input_schema.properties.get(key) {
                props["mailbox"]["properties"][key] = field.clone();
            }
        }
    }
    for name in ["run_bash", "run_powershell"] {
        if tools.contains_key(name) {
            let cmd = serde_json::json!({"type":"object","additionalProperties":false,"anyOf":[{"required":["cmd"]},{"required":["command"]}],"properties":{"cmd":{"type":"string"},"command":{"type":"string"},"edit":{"type":"array","items":{"type":"string"}}}});
            props["parts"]["items"]["properties"][name] = cmd.clone();
            props[name] = cmd;
        }
    }
    if tools.contains_key("external_reply") {
        props["external_reply"] = serde_json::json!({"type":"object","required":["request_id"],"additionalProperties":false,"properties":{"request_id":{"type":"string"},"final":{"type":"boolean"}}});
    } else if let Some(m) = props.as_object_mut() {
        m.remove("external_reply");
    }
    if let Some(m) = tools.get_mut("emit_content") {
        if let Some(fields) = props.as_object() {
            m.input_schema.properties = fields.clone().into_iter().collect();
        }
        m.input_schema.provider_schema = schema;
    }
}
struct Plan {
    parts: Vec<Source>,
    target: Target,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    request_id: String,
    #[serde(rename = "final")]
    is_final: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    Readfile(Value),
    Text(String),
    Mailbox(ReadMail),
    #[cfg_attr(windows, serde(rename = "run_powershell"))]
    #[cfg_attr(not(windows), serde(rename = "run_bash"))]
    Shell(Command),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadMail {
    action: String,
    mail_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    #[serde(alias = "command")]
    cmd: String,
    #[serde(default)]
    edit: Vec<String>,
}
enum Target {
    Display,
    Mailbox(Value),
    ExternalReply(Reply),
    Shell(Command),
}

pub(crate) fn batch_error(groups: &[ParsedActionGroup]) -> Option<&'static str> {
    let actions = groups.iter().flat_map(|g| &g.actions);
    (actions.clone().any(|a| a.action == "emit_content") && actions.count() != 1).then_some(
        "emit_content must be the only call; combine inputs in parts. No calls executed.",
    )
}
fn builtin(core: &AgentCore, name: &str) -> Result<()> {
    if matches!(executor::resolve_action(&core.capabilities,name),Ok(executor::ExecutorTarget::Builtin{binding_name}) if binding_name==name)
    {
        Ok(())
    } else {
        Err("required builtin unavailable")
    }
}
impl Command {
    fn validate(&self, core: &AgentCore) -> Result<()> {
        builtin(core, crate::os::local_shell_tool_name())?;
        if self.edit.len() > 32
            || self
                .edit
                .iter()
                .any(|p| !std::path::Path::new(p).is_absolute())
        {
            return Err("edit must list absolute paths (max 32)");
        }
        shell_exec::check_pipe_command(core, &self.cmd)
    }
    fn run(
        &self,
        core: &mut AgentCore,
        id: &str,
        input: &str,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<String> {
        if !self.edit.is_empty() {
            let cwd = core.current_prompt_cwd().to_owned();
            let turn = core.current_action_turn_id();
            core.file_edits_ledger.register(&cwd, &turn, &self.edit);
        }
        shell_exec::pipe_stdout(core, id, &self.cmd, input, runtime)
    }
}
impl Plan {
    fn parse(core: &AgentCore, input: &Value) -> Result<Self> {
        let obj = input.as_object().ok_or("expected object")?;
        let parts = obj
            .get("parts")
            .and_then(Value::as_array)
            .filter(|v| (1..=8).contains(&v.len()))
            .ok_or("expected 1..8 parts")?;
        let parts = parts
            .iter()
            .map(|v| {
                if v.as_object().is_none_or(|m| m.len() != 1) {
                    return Err("each part requires exactly one source");
                }
                Source::deserialize(v).map_err(|_| {
                    "invalid source; use readfile, text, mailbox read or the local shell"
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let target = if obj.len() == 1 {
            if !core.local_output_allowed {
                return Err("local display requires a local user turn");
            }
            builtin(core, "task_finished")?;
            if core.active_memo().is_some() {
                return Err("display finishes the task: clear the memo when done");
            }
            Target::Display
        } else if obj.len() == 2 {
            let (name, args) = obj
                .iter()
                .find(|(k, _)| *k != "parts")
                .ok_or("missing destination")?;
            builtin(core, name)?;
            let fields = args.as_object().ok_or("destination must be an object")?;
            if fields.values().any(Value::is_null) {
                return Err("omit null destination fields");
            }
            match name.as_str() {
                "mailbox" => {
                    crate::mailbox::check_output_target(core, args)?;
                    Target::Mailbox(args.clone())
                }
                "external_reply" => {
                    let reply = Reply::deserialize(args)
                        .map_err(|_| "expected request_id and optional final, omit reply")?;
                    if !core.external_reply_key_is_pending(&reply.request_id) {
                        return Err("external_reply requires an active request_id");
                    }
                    Target::ExternalReply(reply)
                }
                name if name == crate::os::local_shell_tool_name() => {
                    let cmd = Command::deserialize(args)
                        .map_err(|_| "expected cmd and optional edit; omit stdin")?;
                    cmd.validate(core)?;
                    Target::Shell(cmd)
                }
                _ => return Err("unsupported destination"),
            }
        } else {
            return Err("at most one destination after parts");
        };
        let plan = Self { parts, target };
        plan.validate(core)?;
        Ok(plan)
    }
    fn validate(&self, core: &AgentCore) -> Result<()> {
        for part in &self.parts {
            match part {
                Source::Readfile(input) => {
                    builtin(core, "readfile")?;
                    core.capabilities
                        .validate_action_input("readfile", input)
                        .map_err(|_| "invalid readfile fields")?;
                    readfile::check_pipe_input(input)?;
                }
                Source::Text(s) => check_text(s)?,
                Source::Mailbox(m) => {
                    builtin(core, "mailbox")?;
                    if m.action != "read" || m.mail_id.trim().is_empty() {
                        return Err("expected mailbox read and mail_id");
                    }
                }
                Source::Shell(cmd) => cmd.validate(core)?,
            }
        }
        Ok(())
    }
    fn run(
        &self,
        core: &mut AgentCore,
        id: &str,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<ActionExecution> {
        let target = &self.target;
        let mut data = String::new();
        for part in &self.parts {
            check_cancel(runtime)?;
            let text = match part {
                Source::Text(s) => s.clone(),
                Source::Mailbox(m) => crate::mailbox::output_body(core, &m.mail_id)?,
                Source::Shell(cmd) => cmd.run(core, id, "", runtime)?,
                Source::Readfile(input) => {
                    let out = readfile::execute_scoped(
                        readfile::resource_scope(core, input),
                        core.current_prompt_cwd(),
                        input,
                        readfile::DEFAULT_TIMEOUT,
                        crate::MAX_MODEL_TOOL_RESULT_BYTES,
                    );
                    let result = out.readfile_result.ok_or("readfile unavailable")?;
                    if result.error_type.is_some() {
                        return Err("readfile failed: check file, encoding and selectors");
                    }
                    if result.limited != Some(false) {
                        return Err("readfile truncated: select a smaller range");
                    }
                    result.content
                }
            };
            check_text(&text)?;
            if data.len() + text.len() > LIMIT {
                return Err("joined parts exceed 64 KiB");
            }
            data.push_str(&text);
        }
        check_cancel(runtime)?;
        match target {
            Target::Display => {
                let receipt = format!("emit_content: displayed {} bytes", data.len());
                let longest = data
                    .as_bytes()
                    .split(|&b| b != b'`')
                    .map(<[u8]>::len)
                    .max()
                    .unwrap_or(0);
                let fence = "`".repeat((longest + 1).max(3));
                if !data.ends_with('\n') {
                    data.push('\n');
                }
                core.record_turn_finished(format!("{fence}text\n{data}{fence}"));
                core.turn_finished_receipt = Some(receipt.clone());
                Ok(ActionExecution::Completed(ActionOutcome::completed(
                    receipt,
                )))
            }
            Target::Shell(cmd) => {
                cmd.run(core, id, &data, runtime)?;
                Ok(ActionExecution::Completed(ActionOutcome::completed(
                    format!(
                        "emit_content: shell exited successfully, {} stdin bytes written",
                        data.len()
                    ),
                )))
            }
            Target::Mailbox(mail) => {
                let action = ParsedAction {
                    action: "mailbox".into(),
                    call_id: id.into(),
                    name: None,
                    raw_input: mail.clone(),
                };
                Ok(crate::mailbox::execute_send(core, &action, runtime, &data))
            }
            Target::ExternalReply(reply) => {
                if data.trim().is_empty() || data.len() > crate::EXTERNAL_REPLY_MAX_BYTES {
                    return Err("external reply requires 1..8192 nonblank bytes");
                }
                Ok(crate::external_reply::execute_reply(
                    core,
                    runtime,
                    Ok((
                        reply.request_id.clone(),
                        data,
                        reply.is_final.unwrap_or(true),
                    )),
                ))
            }
        }
    }
}
fn check_text(text: &str) -> Result<()> {
    if text.len() > LIMIT || text.contains('\0') {
        return Err("expected text without NUL, at most 64 KiB");
    }
    Ok(())
}
fn check_cancel(runtime: &mut dyn ActionRuntime) -> Result<()> {
    if runtime.should_cancel() || runtime.should_force_handoff() {
        return Err("cancelled");
    }
    Ok(())
}
pub(crate) fn execute_action(
    core: &mut AgentCore,
    action: &ParsedAction,
    runtime: &mut dyn ActionRuntime,
) -> ActionExecution {
    let plan = Plan::parse(core, &action.raw_input);
    match plan.and_then(|p| p.run(core, &action.call_id, runtime)) {
        Ok(result) => result,
        Err("cancelled") => {
            ActionExecution::Completed(ActionOutcome::cancelled("emit_content: cancelled"))
        }
        Err(reason) => ActionExecution::Completed(ActionOutcome::failed(format!(
            "emit_content: {reason}; check side effects before retrying"
        ))),
    }
}

#[cfg(test)]
#[path = "../../../core/agent/tests/unit/capability_tool_emit_content_tests.rs"]
mod tests;
