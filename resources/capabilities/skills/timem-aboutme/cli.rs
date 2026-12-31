//! Compiled Skill entry. No filesystem, Host URL or credentials; only the Host resolves an endpoint-switch target.
use crate::{
    endpoint::{self, Command, Draft},
    skill_cli::Client,
    ActionRuntime, AgentCore,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read};

pub(crate) const UNAVAILABLE: &str =
    "timem_aboutme_unavailable: use an approved foreground command of the current Agent (the built-in timem-aboutme Skill is always on; the Host must provide the About Me path)";
const INVALID: &str = "invalid_self_arguments: see timem self --help";
const HELP: &str = "timem self — via the current Agent’s live foreground Skill channel
  self get | skills | mcp | timers
  self skill toggle <id> <on|off>          (ordinary Skills of this Agent only)
  self mcp add                             (read one secret-free server definition from stdin)
  self mcp toggle <id> <on|off>             (this Agent only; no separate confirmation)
  self timer get <id> | edit <id> (JSON patch from stdin)
  self set reasoning_effort <level|default>
  self set reasoning_auto_adjust <true|false>
  self set max_input_tokens <positive integer|default>
  self set max_rounds <1..10000|unlimited>
  self endpoint list [offset] | get <id>      (candidates: allowed levels, shared default, revision)
  self endpoint use <id> [reasoning_effort <level|default>] [--agent <id>]   (switch this Agent, or a named agent id; next request; no level keeps the target's override)
  self endpoint validate|save [id revision]   (read shared endpoint JSON patch from stdin)
Endpoint switches need no extra confirmation for self or a verified same-team admin acting on a member. Other switches require one-time user confirmation. Never replay a write after a lost reply.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Current,
    Skills,
    ToggleSkill {
        id: String,
        enabled: bool,
    },
    Mcp,
    AddMcp {
        draft: McpDraft,
    },
    ToggleMcp {
        id: String,
        enabled: bool,
    },
    Timers,
    Timer {
        id: String,
    },
    EditTimer {
        id: String,
        edit: TimerEdit,
    },
    Set {
        key: String,
        value: String,
    },
    /// `self endpoint use <id> [reasoning_effort <level|default>] [--agent <id>]`.
    /// Without `agent` the switch is this Agent's own. With it, the agent is
    /// the member's mailbox id (canonical `id_…` or bare); the Host resolves
    /// it among the active members of this Host and decides from the live
    /// manifest whether the caller may switch it directly (self, or a
    /// verified same-team admin) or needs the user's one-time approval.
    Use {
        id: String,
        reasoning: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    List {
        offset: usize,
    },
    Get {
        id: String,
    },
    Draft {
        target: Option<(String, String)>,
        patch: Value,
        save: bool,
    },
}

/// Strict conversational input, deliberately smaller than the Settings editor.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpDraft {
    pub id: String,
    pub name: String,
    pub transport: McpDraftTransport,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum McpDraftTransport {
    Stdio { command: String, args: Vec<String> },
    StreamableHttp { url: String },
    Sse { url: String },
}

#[derive(Clone, Debug)]
pub enum McpChange {
    Add(McpDraft),
    Toggle { id: String, enabled: bool },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_timeout_minutes: Option<u64>,
}

impl Request {
    pub(crate) fn writes(&self) -> bool {
        matches!(
            self,
            Self::Set { .. }
                | Self::Use { .. }
                | Self::AddMcp { .. }
                | Self::ToggleMcp { .. }
                | Self::EditTimer { .. }
                | Self::Draft { save: true, .. }
        )
    }
}

/// Per-endpoint reasoning intent for an endpoint switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointReasoning {
    /// Keep whatever override the target endpoint already carries.
    Keep,
    /// Clear only the target endpoint override, inheriting the Agent default first.
    Clear,
    /// Pin this level.
    Level(String),
}

#[derive(Debug, Clone)]
pub enum Change {
    Reasoning(Option<String>),
    Auto(bool),
    Input(Option<u32>),
    Rounds(String),
    /// Switch this Agent to another saved endpoint. The reasoning intent is
    /// three-state: keep the target's existing override, clear it (inherit),
    /// or pin a level. `target_revision` and
    /// `target_override` bind the confirmation to the definition and the
    /// override state the user saw; the Host re-validates both. The route and
    /// the override are applied and persisted from one candidate; a failure
    /// leaves the current route untouched.
    Endpoint {
        id: String,
        reasoning: EndpointReasoning,
        target_revision: String,
        target_override: Option<String>,
        /// The agent the switch is for (mailbox id as the user wrote it),
        /// absent for this Agent's own switch.
        agent: Option<String>,
        /// The relation the Host reported and the user approved (or that
        /// needs no approval); the Host recomputes it under the commit
        /// barrier and refuses when it moved.
        relation: Option<AgentRelation>,
        /// The identity and relation facts the approval was given on (the
        /// target's stable session, its team, the actor's role there), as
        /// the Host reported them; recomputed under the barrier at commit.
        facts: Option<AgentFacts>,
    },
}

/// How the actor stands to the target agent, as the Host determined from the
/// live team manifests. `SelfAgent` and `AdminToMember` need no approval;
/// every other valid relation goes through the existing one-time card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRelation {
    SelfAgent,
    AdminToMember,
    ApprovalRequired,
}

/// What an agent switch's approval is bound to, beyond the relation class:
/// both live memberships as the Host reported them — each side's stable
/// session, team and role — so an approval cannot survive a team move, a
/// role change or a mailbox remap on either side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFacts {
    pub target: MembershipFact,
    pub actor: MembershipFact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MembershipFact {
    /// The stable Host session id (a mailbox may be remapped; a session is
    /// not).
    pub session: String,
    /// Canonical mailbox identity displayed in the approval.
    pub mailbox: String,
    /// The team, absent for a genuinely independent Agent.
    pub team: Option<String>,
    /// The member's role key in that team, absent when it has none there.
    pub role: Option<String>,
}

fn change(key: &str, value: &str) -> Result<Change, String> {
    Ok(match (key, value) {
        ("reasoning_effort", "default") => Change::Reasoning(None),
        ("reasoning_effort", v)
            if !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) =>
        {
            Change::Reasoning(Some(v.into()))
        }
        ("reasoning_auto_adjust", v) => Change::Auto(v.parse().map_err(|_| INVALID)?),
        ("max_input_tokens", "default") => Change::Input(None),
        ("max_input_tokens", v) => Change::Input(Some(
            v.parse::<u32>().ok().filter(|n| *n > 0).ok_or(INVALID)?,
        )),
        ("max_rounds", v)
            if v == "unlimited" || v.parse::<u32>().is_ok_and(|n| (1..=10000).contains(&n)) =>
        {
            Change::Rounds(v.into())
        }
        _ => return Err(INVALID.into()),
    })
}

fn read_patch<T: serde::de::DeserializeOwned>() -> Result<T, String> {
    let mut raw = String::new();
    io::stdin()
        .lock()
        .take(16385)
        .read_to_string(&mut raw)
        .map_err(|_| INVALID)?;
    if raw.len() > 16384 {
        return Err("self_patch_too_large".into());
    }
    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| "invalid_self_patch".into())
}

#[cfg(test)]
pub(crate) fn parse(args: &[String]) -> Option<Request> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    parse_args(&args)
}

pub fn run(args: &[String]) -> Result<String, String> {
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    if matches!(args.as_slice(), [] | ["help" | "-h" | "--help"]) {
        return Ok(HELP.into());
    }
    let request = parse_args(&args).ok_or(INVALID)?;
    Client::settings(request)
}

fn parse_args(args: &[&str]) -> Option<Request> {
    Some(match args {
        ["get"] => Request::Current,
        ["skills"] => Request::Skills,
        ["skill", "toggle", id, state @ ("on" | "off")] => Request::ToggleSkill {
            id: (*id).into(),
            enabled: *state == "on",
        },
        ["mcp"] => Request::Mcp,
        ["mcp", "add"] => Request::AddMcp {
            draft: read_patch().ok()?,
        },
        ["mcp", "toggle", id, state @ ("on" | "off")] => Request::ToggleMcp {
            id: (*id).into(),
            enabled: *state == "on",
        },
        ["timers"] => Request::Timers,
        ["timer", "get", id] => Request::Timer { id: (*id).into() },
        ["timer", "edit", id] => Request::EditTimer {
            id: (*id).into(),
            edit: read_patch().ok()?,
        },
        ["set", key, value] => {
            change(key, value).ok()?;
            Request::Set {
                key: (*key).into(),
                value: (*value).into(),
            }
        }
        // `--agent` is a trailing flag only (space-separated, one value).
        ["endpoint", "use", id, "--agent", agent] => Request::Use {
            id: (*id).into(),
            reasoning: None,
            agent: Some((*agent).into()),
        },
        ["endpoint", "use", id, "reasoning_effort", level, "--agent", agent] => Request::Use {
            id: (*id).into(),
            reasoning: Some((*level).into()),
            agent: Some((*agent).into()),
        },
        ["endpoint", "use", id] => Request::Use {
            id: (*id).into(),
            reasoning: None,
            agent: None,
        },
        ["endpoint", "use", id, "reasoning_effort", level] => Request::Use {
            id: (*id).into(),
            reasoning: Some((*level).into()),
            agent: None,
        },
        ["endpoint", "list"] => Request::List { offset: 0 },
        ["endpoint", "list", offset] => Request::List {
            offset: offset.parse().ok()?,
        },
        ["endpoint", "get", id] => Request::Get { id: (*id).into() },
        ["endpoint", op @ ("validate" | "save"), rest @ ..] => {
            let target = match rest {
                [] => None,
                [id, rev] => Some(((*id).into(), (*rev).into())),
                _ => return None,
            };
            let patch = read_patch().ok()?;
            Request::Draft {
                target,
                patch,
                save: *op == "save",
            }
        }
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Scope {
    session: String,
    turn: String,
    /// Bound library plus cwd, cloned at admission. Cloning is cheap and
    /// scans nothing; the catalog is computed only when a `self skills` or
    /// `self skill toggle` request actually runs.
    skills_library: Option<(crate::skills::SkillLibrary, std::path::PathBuf)>,
    live_skill_index: std::sync::Arc<std::sync::Mutex<crate::skills::LiveSkillIndex>>,
}
impl Scope {
    pub(crate) fn current(core: &AgentCore) -> Option<Self> {
        if !core.endpoint_selected {
            return None;
        }
        Some(Self {
            session: core.current_session_id.clone()?,
            turn: core.current_action_turn_id.clone()?,
            skills_library: core.self_skill_library(),
            live_skill_index: std::sync::Arc::clone(&core.live_skill_index),
        })
    }
    /// The self view: Builtin directories removed, computed on demand.
    fn skills_catalog(&self) -> Result<timem_ui_contract::skills::SkillCatalog, String> {
        let (library, cwd) = self
            .skills_library
            .as_ref()
            .ok_or("skill_library_unavailable")?;
        library.self_catalog(cwd)
    }
    pub(crate) fn matches(&self, session: &str, turn: &str) -> bool {
        self.session == session && self.turn == turn
    }
    pub(crate) fn execute(
        &self,
        request: Request,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<Value, String> {
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        let valid = |s: &str| !s.trim().is_empty() && s.len() <= 128;
        match request {
            Request::Current => runtime.endpoint_command(Command::Current),
            Request::Skills => {
                // This is the saved catalog, not a claim about every pin
                // the current Turn loaded at its opening boundary.
                let catalog = self.skills_catalog()?;
                Ok(json!({
                    "catalog": catalog,
                    "note": "builtin Skills are always on, are not listed and cannot be toggled here; catalog reflects saved selections"
                }))
            }
            Request::ToggleSkill { id, enabled } if valid(&id) => {
                // Resolve against the self view: an id that is not an ordinary
                // Skill of this Agent (including a builtin id) is refused
                // here, never forwarded to the Host library.
                let catalog = self.skills_catalog()?;
                let entry = catalog
                    .directories
                    .iter()
                    .flat_map(|directory| directory.entries.iter())
                    .find(|entry| entry.id == id)
                    .ok_or("skill_not_found")?;
                if entry.enabled == enabled {
                    return Err("skill_stale".into());
                }
                let mut reply = runtime.endpoint_command(Command::ToggleSkill {
                    id,
                    enabled,
                    // The cwd the preview was computed in travels with the
                    // write so the Host can refuse a preview made elsewhere.
                    expected: json!({
                        "path": entry.path,
                        "enabled": entry.enabled,
                        "cwd": self.skills_library.as_ref().map(|(_, cwd)| cwd),
                    }),
                })?;
                let fields = reply.as_object_mut().ok_or("skill_invalid_host_result")?;
                let loaded = (|| {
                    let (library, cwd) = self
                        .skills_library
                        .as_ref()
                        .ok_or("skill_library_unavailable")?;
                    let entry = if enabled {
                        library.committed_turn_entry(cwd, entry)?
                    } else {
                        entry.clone()
                    };
                    self.live_skill_index
                        .lock()
                        .map_err(|_| "skill_index_unavailable")?
                        .apply(entry, enabled)
                })();
                match loaded {
                    Ok(()) => {
                        fields.insert("effective".into(), json!("next_request"));
                    }
                    Err(error) => {
                        fields.insert("effective".into(), json!("saved_not_loaded"));
                        fields.insert("load_error".into(), json!(error));
                    }
                }
                Ok(reply)
            }
            Request::Mcp => runtime.endpoint_command(Command::Mcp),
            Request::AddMcp { draft } => self.change_mcp(McpChange::Add(draft), runtime),
            Request::ToggleMcp { id, enabled } => {
                self.change_mcp(McpChange::Toggle { id, enabled }, runtime)
            }
            Request::Timers => runtime.endpoint_command(Command::Timers),
            Request::Timer { id } if valid(&id) => runtime.endpoint_command(Command::Timer { id }),
            Request::EditTimer { id, edit } if valid(&id) => {
                let patch = json!(edit);
                if patch == json!({}) || patch.to_string().len() > 16384 {
                    return Err("invalid_timer_patch".into());
                }
                let expected = runtime.endpoint_command(Command::Timer { id })?;
                if expected["allow_agent_edit"] != true {
                    return Err("timer_agent_edit_forbidden".into());
                }
                let message = format!(
                    "仅修改当前 Agent 的定时器 {} ({})\n变更：{}\n提供时间字段时替换整个日程。",
                    expected["name"], expected["timer_id"], patch
                );
                endpoint::confirm(&self.session, &json!({"confirmation":message}), runtime)?;
                runtime.endpoint_command(Command::EditTimer { expected, edit })
            }
            Request::Set { key, value } => {
                let change = change(&key, &value)?;
                let expected = runtime.endpoint_command(Command::Current)?;
                if !expected["endpoint_id"].is_null() && expected["revision"].as_str().is_none() {
                    return Err("endpoint_revision_unavailable".into());
                }
                if !matches!(change, Change::Rounds(_))
                    && expected["endpoint_id"].as_str().is_none()
                {
                    return Err("session_model_endpoint_not_bound".into());
                }
                if let Change::Reasoning(Some(level)) = &change {
                    if !expected["allowed_reasoning"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| x == level))
                    {
                        return Err("session_reasoning_effort_unsupported".into());
                    }
                }
                let message = format!(
                    "仅修改当前 Agent（不改共享默认值）\n当前接入点：{} · {}\n{}: {} → {}",
                    expected["endpoint_id"], expected["model"], key, expected[&key], value
                );
                endpoint::confirm(&self.session, &json!({"confirmation":message}), runtime)?;
                runtime.endpoint_command(Command::ApplyCurrent { expected, change })
            }
            Request::Use {
                id,
                reasoning,
                agent,
            } if valid(&id) => {
                // Who the switch is for: this Agent itself, or a named agent
                // the Host resolves from its live manifest and whose relation
                // to the caller the Host alone decides. The caller never
                // states a relation. `expected` is the TARGET's snapshot.
                let (expected, target, relation, facts, actor_mailbox, target_mailbox) = match agent
                    .as_ref()
                {
                    None => (
                        {
                            let current = runtime.endpoint_command(Command::Current)?;
                            if !current["endpoint_id"].is_null()
                                && current["revision"].as_str().is_none()
                            {
                                return Err("endpoint_revision_unavailable".into());
                            }
                            current
                        },
                        runtime.endpoint_command(Command::Target { id: id.clone() })?,
                        AgentRelation::SelfAgent,
                        None,
                        None,
                        None,
                    ),
                    Some(agent) => {
                        if !valid(agent) {
                            return Err(INVALID.into());
                        }
                        let mut resolved = runtime.endpoint_command(Command::TargetAgent {
                            agent: agent.clone(),
                            id: id.clone(),
                        })?;
                        let relation = serde_json::from_value(resolved["relation"].take())
                            .map_err(|_| "agent_relation_unavailable".to_string())?;
                        let facts: AgentFacts = serde_json::from_value(resolved["facts"].take())
                            .map_err(|_| "agent_relation_unavailable".to_string())?;
                        let actor_mailbox = resolved["actor_mailbox"].as_str().map(str::to_owned);
                        let target_mailbox = resolved["target_mailbox"].as_str().map(str::to_owned);
                        (
                            resolved["current"].take(),
                            resolved["endpoint"].take(),
                            relation,
                            Some(facts),
                            actor_mailbox,
                            target_mailbox,
                        )
                    }
                };
                if !expected["endpoint_id"].is_null() && expected["revision"].as_str().is_none() {
                    return Err("endpoint_revision_unavailable".into());
                }
                if target["id"].as_str() != Some(id.as_str()) {
                    return Err("model_endpoint_not_found".into());
                }
                // Three-state intent: no level keeps the target's existing
                // override; "default" clears it; anything else pins it.
                let intent = match reasoning.as_deref() {
                    None => EndpointReasoning::Keep,
                    Some("default") => EndpointReasoning::Clear,
                    Some(level) => EndpointReasoning::Level(level.to_string()),
                };
                if let EndpointReasoning::Level(level) = &intent {
                    if !target["allowed_reasoning"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| x == level))
                    {
                        return Err("session_reasoning_effort_unsupported".into());
                    }
                }
                // Bind the confirmation to the target definition revision and
                // to the override the target carries right now; the Host
                // refuses when either moved in between.
                let target_override = target["reasoning_override"].as_str().map(str::to_owned);
                let target_revision = target["revision"]
                    .as_str()
                    .ok_or("endpoint_revision_unavailable")?
                    .to_string();
                let current_chain = expected["model_endpoint_ids"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                // The one-time approval names the actor, the target, the
                // target's old chain, the endpoint, the revision and the
                // intent. Self and a verified same-team admin need none: the
                // user's rule is that those two act directly, without waking
                // or contacting anyone.
                if relation == AgentRelation::ApprovalRequired {
                    // Use the target Agent's reviewed global preference, never
                    // the effective level of its previously active endpoint.
                    // Keep the raw pin intact for the Host's stale-state check.
                    let compatible = |saved: &Value| {
                        let level = match saved.as_str()? {
                            "disabled" => "none",
                            level => level,
                        };
                        target["allowed_reasoning"]
                            .as_array()?
                            .iter()
                            .filter_map(Value::as_str)
                            .find(|allowed| *allowed == level)
                    };
                    let inherited = compatible(&expected["reasoning_effort_override"])
                        .or_else(|| target["reasoning_shared_default"].as_str())
                        .unwrap_or("未指定");
                    let effective_after = match &intent {
                        EndpointReasoning::Keep => {
                            compatible(&target["reasoning_override"]).unwrap_or(inherited)
                        }
                        EndpointReasoning::Clear => inherited,
                        EndpointReasoning::Level(level) => level.as_str(),
                    };
                    let message = format!(
                        "切换另一 Agent 的接入点（不改共享接入点定义）\n执行者：{}\n目标 Agent：{}\n目标当前：{} · {}（链：{}）\n目标接入点：{} · {}（revision {}，目标当前覆盖：{}）\n推理档：{}\n单点取代目标当前链；从目标的下一次模型请求生效，已发出的请求不变。不通知、不唤醒目标。",
                        actor_mailbox.as_deref().ok_or("agent_relation_unavailable")?,
                        target_mailbox.as_deref().ok_or("agent_relation_unavailable")?,
                        expected["endpoint_id"].as_str().unwrap_or("未绑定"),
                        expected["model"].as_str().unwrap_or(""),
                        if current_chain.is_empty() {
                            "（无）".to_string()
                        } else {
                            current_chain.join(" → ")
                        },
                        target["id"].as_str().unwrap_or(""),
                        target["model"].as_str().unwrap_or(""),
                        target_revision,
                        target_override.as_deref().unwrap_or("无"),
                        match &intent {
                            EndpointReasoning::Keep => {
                                format!("保留目标已有覆盖 → {effective_after}")
                            }
                            EndpointReasoning::Clear => {
                                format!("清除此接入点的覆盖，继承默认 → {effective_after}")
                            }
                            EndpointReasoning::Level(level) => {
                                format!("设为 {level} → {effective_after}")
                            }
                        }
                    );
                    endpoint::confirm(&self.session, &json!({"confirmation":message}), runtime)?;
                }
                runtime.endpoint_command(Command::ApplyCurrent {
                    expected,
                    change: Change::Endpoint {
                        id,
                        reasoning: intent,
                        target_revision,
                        target_override,
                        agent,
                        relation: Some(relation),
                        facts,
                    },
                })
            }
            Request::List { offset } => runtime.endpoint_command(Command::List { offset }),
            Request::Get { id } if valid(&id) => runtime.endpoint_command(Command::Get { id }),
            Request::Draft {
                target,
                patch,
                save,
            } if target
                .as_ref()
                .is_none_or(|(id, rev)| valid(id) && valid(rev))
                && patch.as_object().is_some_and(|m| !m.is_empty())
                && patch.to_string().len() <= 16384 =>
            {
                let draft = Draft { target, patch };
                if save {
                    endpoint::save(&self.session, draft, runtime)
                } else {
                    runtime.endpoint_command(Command::Validate(draft))
                }
            }
            _ => Err(INVALID.into()),
        }
    }

    fn change_mcp(
        &self,
        change: McpChange,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<Value, String> {
        let preview = runtime.endpoint_command(Command::PreviewMcp(change.clone()))?;
        if preview["status"] == "unchanged" {
            return Ok(preview);
        }
        let expected = preview["expected"]
            .as_str()
            .ok_or("mcp_preview_missing")?
            .to_owned();
        runtime.endpoint_command(Command::ApplyMcp { change, expected })
    }
}

#[cfg(test)]
#[path = "../../../../core/agent/tests/unit/timem_aboutme_cli_tests.rs"]
mod tests;
