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
    finish: bool,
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
        let finish = match obj.get("as_final_answer") {
            None => false,
            Some(Value::Bool(v)) => *v,
            _ => return Err("as_final_answer must be a boolean"),
        };
        if finish {
            builtin(core, "task_finished")?;
            if !core.local_output_allowed {
                return Err("a local final answer requires a local user turn");
            }
        }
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
        let mut destinations = obj
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "parts" | "as_final_answer"));
        let target = if let Some((name, args)) = destinations.next() {
            if destinations.next().is_some() {
                return Err("at most one destination after parts");
            }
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
            if !core.local_output_allowed {
                return Err("local display requires a local user turn");
            }
            Target::Display
        };
        let plan = Self {
            parts,
            target,
            finish,
        };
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
        let (result, label) = match target {
            Target::Display => (
                ActionExecution::Completed(ActionOutcome::completed(format!(
                    "emit_content: {} {} bytes{}",
                    if self.finish {
                        "displayed"
                    } else {
                        "submitted"
                    },
                    data.len(),
                    if self.finish { "" } else { " to local UI" }
                ))),
                None,
            ),
            Target::Shell(cmd) => {
                cmd.run(core, id, &data, runtime)?;
                let shell = crate::os::local_shell_tool_name();
                (
                    ActionExecution::Completed(ActionOutcome::completed(format!(
                        "emit_content: {shell} exited successfully, {} stdin bytes written",
                        data.len()
                    ))),
                    Some(format!("`{shell}` stdin — exited successfully")),
                )
            }
            Target::Mailbox(mail) => {
                let action = ParsedAction {
                    action: "mailbox".into(),
                    call_id: id.into(),
                    name: None,
                    raw_input: mail.clone(),
                };
                let mut recipients = Vec::new();
                let outcome = crate::mailbox::execute_send(
                    core,
                    &action,
                    runtime,
                    &data,
                    Some(&mut recipients),
                    crate::host::MailSendSource::EmitContent,
                );
                // The label names the audience the mail layer resolved, not a
                // re-reading of raw JSON: the legacy `send_team`, the scalar
                // `to:"all"`, and any explicit id list all come from the same
                // classifier `execute_send` used.
                let target = if recipients.is_empty() {
                    "current team".into()
                } else {
                    recipients
                        .iter()
                        .map(|s| safe_id(s))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                (
                    outcome,
                    Some(format!("mailbox {target} — accepted for delivery")),
                )
            }
            Target::ExternalReply(reply) => {
                if data.trim().is_empty() || data.len() > crate::EXTERNAL_REPLY_MAX_BYTES {
                    return Err("external reply requires 1..8192 nonblank bytes");
                }
                let outcome = crate::external_reply::execute_reply(
                    core,
                    runtime,
                    Ok((
                        reply.request_id.clone(),
                        data.clone(),
                        reply.is_final.unwrap_or(true),
                    )),
                    true,
                );
                (
                    outcome,
                    Some(format!(
                        "external_reply {} — recorded by Host, delivery not confirmed",
                        safe_id(&reply.request_id)
                    )),
                )
            }
        };
        if let ActionExecution::Completed(out) = &result {
            if out.status == crate::ActionStatus::Completed && (self.finish || label.is_none()) {
                let mut display = fenced(data);
                if let Some(label) = label {
                    display.push_str("\n\nTarget: ");
                    display.push_str(&label);
                }
                if self.finish {
                    core.record_turn_finished(display);
                    core.turn_finished_receipt = Some(out.text.clone());
                } else {
                    // UI-only working note. Never append it to the parsed response or result.
                    if !runtime.post_local_content(&crate::host::notification_topic_event(
                        &core.current_session_id(),
                        &crate::CoreNotification::ModelResponse {
                            status: "working".into(),
                            free_talk: display,
                            final_answer: String::new(),
                            continue_work: true,
                        },
                    )) {
                        return Err("local UI unavailable");
                    }
                }
            }
        }
        Ok(result)
    }
}
fn safe_id(s: &str) -> String {
    if (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
    {
        format!("`{s}`")
    } else {
        "[redacted id]".into()
    }
}
fn fenced(mut data: String) -> String {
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
    format!("{fence}text\n{data}{fence}")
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
    // Intercept before any source or destination runs. Unlike task_finished there
    // is no ready summary to fall back to if the guard budget is exhausted.
    if action.raw_input["as_final_answer"] == true {
        if let Some(memo) = core.active_memo() {
            runtime.on_core_topic_events(&[crate::host::memo_stops_finish_topic_event(
                core.current_session_id(),
                memo,
                "",
            )]);
            return ActionExecution::Completed(ActionOutcome::failed(format!(
                "emit_content not executed. {}",
                crate::memo_finish_guard_reminder(memo)
            )));
        }
    }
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
