//! Current Agent MCP settings. The ordinary Settings path retains its idle sync;
//! only this scoped commit can stage a snapshot for the current model Turn.
use super::*;
use agent_core::{
    endpoint::Command,
    mcp::{mcp_action_name, McpTransportConfig},
    session_store::SessionMetadataCommit,
    timem_aboutme_cli::{McpChange, McpDraft, McpDraftTransport},
};
use std::sync::atomic::AtomicBool;

const MAX_SERVERS: usize = 512;
const DISCOVERY_WAIT: Duration = Duration::from_secs(6);

pub(super) fn local_turn(
    state: &AppState,
    session: &str,
    worker: &str,
    core_turn: Option<&str>,
) -> Result<String, String> {
    let core_turn = core_turn.ok_or("capability_local_turn_required")?;
    teams::admission(state, session)?;
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let agent = sessions.get(session).ok_or("session_not_found")?;
    let turn = agent
        .active_turn_id
        .as_ref()
        .filter(|_| agent.primary_worker_id == worker && agent.cancelling_turn_id.is_none())
        .and_then(|id| agent.turns.iter().find(|turn| &turn.turn_id == id))
        .filter(|turn| {
            turn.core_turn_id.as_deref() == Some(core_turn) && !turn_is_host_terminal(turn)
        })
        .filter(|turn| {
            turn.user_entries.first().is_some_and(|e| {
                e.timeline_seq == Some(0) && matches!(e.kind.as_str(), "task" | "supplement")
            })
        })
        .filter(|turn| {
            turn.user_entries.iter().all(|entry| {
                entry.kind != agent_api::EXTERNAL_SUPPLEMENT_KIND
                    && !entry
                        .command_id
                        .as_deref()
                        .is_some_and(|id| id.starts_with(agent_api::COMMAND_PREFIX))
            })
        })
        .ok_or("capability_local_turn_required")?;
    Ok(turn.turn_id.clone())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && !id.starts_with('_')
        && !id.ends_with('_')
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

fn literal(value: &str) -> bool {
    !value.contains("${")
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn safe_arg(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    literal(value)
        && value.len() <= 1024
        && !lower.starts_with("bearer ")
        && !lower.starts_with("basic ")
        && !value.contains("://")
        && ![
            "password",
            "secret",
            "token",
            "api-key",
            "api_key",
            "apikey",
            "credential",
            "authorization",
            "cookie",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn safe_http(url: &str) -> bool {
    // Reject curl URL globbing and match the transport's exact schemes.
    (url.starts_with("https://") || url.starts_with("http://"))
        && endpoint_authoring::safe_url(url)
        && literal(url)
        && !url.contains(['{', '}', '[', ']'])
}

fn safe_executable(command: &str) -> bool {
    let path = Path::new(command);
    path.is_absolute()
        && safe_arg(command)
        && !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

fn safe_display_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.trim() == name
        && literal(name)
        && mcp_action_name(name, "probe") != "mcp___probe"
}

fn review_transport(transport: &McpTransportConfig) -> Result<(), String> {
    match transport {
        McpTransportConfig::StreamableHttp { url, headers }
            if headers.is_empty() && safe_http(url) =>
        {
            Ok(())
        }
        McpTransportConfig::StreamableHttp { .. } => {
            Err("mcp_secret_or_unsupported_url_use_settings".into())
        }
        McpTransportConfig::Sse { .. } => Err("mcp_use_settings_for_sse".into()),
        McpTransportConfig::Stdio { command, args, env }
            if env.is_empty()
                && safe_executable(command)
                && args.len() <= 32
                && args.iter().all(|arg| safe_arg(arg))
                && command.len() + args.iter().map(String::len).sum::<usize>() <= 4096 =>
        {
            Ok(())
        }
        McpTransportConfig::Stdio { .. } => Err(
            "mcp_stdio_requires_literal_absolute_executable_and_secret_free_args_use_settings"
                .into(),
        ),
    }
}

fn definition(draft: McpDraft) -> Result<McpServerConfig, String> {
    if !valid_id(&draft.id) || !safe_display_name(&draft.name) {
        return Err("mcp_invalid_id_or_name".into());
    }
    let transport = match draft.transport {
        McpDraftTransport::StreamableHttp { url } => McpTransportConfig::StreamableHttp {
            url,
            headers: BTreeMap::new(),
        },
        McpDraftTransport::Sse { .. } => return Err("mcp_use_settings_for_sse".into()),
        McpDraftTransport::Stdio { command, args } => McpTransportConfig::Stdio {
            command,
            args,
            env: BTreeMap::new(),
        },
    };
    review_transport(&transport)?;
    Ok(McpServerConfig {
        id: draft.id,
        name: draft.name,
        transport,
        enabled: true,
        default_enabled: false,
        request_timeout_ms: 30_000,
    })
}

struct Planned {
    config: McpServerConfig,
    enable: bool,
    add: bool,
    selected: bool,
}

impl Planned {
    fn expected(
        &self,
        epoch: u64,
        session: &str,
        turn: &str,
        agent: &WebSession,
    ) -> Result<String, String> {
        endpoint_authoring::private_revision(&(
            "self_mcp",
            epoch,
            session,
            turn,
            &self.config,
            self.enable,
            self.add,
            &agent.mcp_server_ids,
            agent.mcp_selection_customized,
        ))
        .map_err(|_| "mcp_preview_unavailable".into())
    }
}

fn plan(change: McpChange, mem: &WebMemState, agent: &WebSession) -> Result<Planned, String> {
    let (config, enable, add) = match change {
        McpChange::Add(draft) => {
            let config = definition(draft)?;
            if mem.mcp_configs.len() >= MAX_SERVERS {
                return Err("mcp_server_capacity_exhausted".into());
            }
            if mem
                .mcp_configs
                .iter()
                .any(|old| old.id.eq_ignore_ascii_case(&config.id))
            {
                return Err("mcp_server_id_exists_choose_new_id".into());
            }
            let action_prefix = mcp_action_name(&config.name, "probe");
            if mem.mcp_configs.iter().any(|old| {
                old.name.to_lowercase() == config.name.to_lowercase()
                    || mcp_action_name(&old.name, "probe") == action_prefix
            }) {
                return Err("mcp_server_name_exists_choose_distinct_name".into());
            }
            (config, true, true)
        }
        McpChange::Toggle { id, enabled } => {
            if !valid_id(&id) {
                return Err("mcp_invalid_server_id".into());
            }
            let config = mem
                .mcp_configs
                .iter()
                .find(|c| c.id == id)
                .cloned()
                .ok_or("mcp_server_not_found_run_self_mcp")?;
            if !safe_display_name(&config.name) {
                return Err("mcp_server_name_unreviewable_use_settings".into());
            }
            if enabled && !agent.mcp_server_ids.contains(&id) {
                if !config.enabled {
                    return Err("mcp_server_disabled_in_settings".into());
                }
                review_transport(&config.transport)?;
            }
            (config, enabled, false)
        }
    };
    let selected = agent.mcp_server_ids.contains(&config.id);
    Ok(Planned {
        config,
        enable,
        add,
        selected,
    })
}

fn persist(
    agent: &mut WebSession,
    mem: &mut WebMemState,
    plan: &Planned,
) -> Result<SessionMetadataCommit, String> {
    let mut selected = agent.mcp_server_ids.clone();
    if plan.enable {
        selected.push(plan.config.id.clone());
        selected.sort();
        selected.dedup();
    } else {
        selected.retain(|id| id != &plan.config.id);
    }
    let mut row = stored_session_from_web_session_with_store(&mem.session_store, agent);
    row.mcp_server_ids.clone_from(&selected);
    row.mcp_selection_customized = true;
    let next_configs = if plan.add {
        let mut next = mem.mcp_configs.clone();
        next.push(plan.config.clone());
        next.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        mem.mcp_store
            .save(&next)
            .map_err(|_| "mcp_definition_save_failed")?;
        Some(next)
    } else {
        None
    };
    let commit = match mem.session_store.replace_session_metadata(&row) {
        Ok(commit) => commit,
        Err(_) => {
            if let Some(next) = next_configs {
                if mem.mcp_store.save(&mem.mcp_configs).is_err() {
                    mem.mcp_configs = next;
                    return Err("mcp_definition_saved_selection_failed_check_settings".into());
                }
            }
            return Err("mcp_selection_save_failed".into());
        }
    };
    if let Some(next) = next_configs {
        mem.mcp_configs = next;
    }
    agent.mcp_server_ids = selected;
    agent.mcp_selection_customized = true;
    agent.mcp_config_revision = agent.mcp_config_revision.saturating_add(1);
    Ok(commit)
}

pub(super) fn execute(
    state: &AppState,
    session: &str,
    worker: &str,
    core_turn: Option<&str>,
    command: Command,
    expires: std::time::Instant,
    cancelled: &AtomicBool,
) -> Result<Value, String> {
    let core_turn = core_turn.ok_or("capability_local_turn_required")?;
    let (change, expected) = match command {
        Command::PreviewMcp(change) => (change, None),
        Command::ApplyMcp { change, expected } => (change, Some(expected)),
        _ => return Err("mcp_invalid_command".into()),
    };
    let scope = || -> Result<String, String> {
        mem_ownership_refusal(state)?;
        if cancelled.load(Ordering::SeqCst)
            || std::time::Instant::now() >= expires
            || state.session_restore_in_progress.load(Ordering::SeqCst)
        {
            return Err("capability_local_turn_required".into());
        }
        local_turn(state, session, worker, Some(core_turn))
    };
    let (turn, epoch, config, enable, durability) = {
        let _barrier = state
            .command_global_barrier
            .write()
            .map_err(|_| "mcp_barrier_unavailable")?;
        let turn = scope()?;
        let epoch = *state.mem_epoch.read().map_err(|_| "mcp_mem_unavailable")?;
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let agent = sessions.get_mut(session).ok_or("session_not_found")?;
        let mut mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
        let plan = plan(change, &mem, agent)?;
        let revision = plan.expected(epoch, session, &turn, agent)?;
        if expected
            .as_ref()
            .is_some_and(|expected| *expected != revision)
        {
            return Err("mcp_preview_stale_run_self_mcp_again".into());
        }
        if plan.selected == plan.enable && !plan.add {
            return Ok(json!({"status":"unchanged","id":plan.config.id,"selected":plan.selected}));
        }
        if expected.is_none() {
            return Ok(json!({"expected": revision}));
        }
        let commit = persist(agent, &mut mem, &plan);
        drop(mem);
        drop(sessions);
        if commit
            .as_ref()
            .is_err_and(|error| error == "mcp_definition_saved_selection_failed_check_settings")
        {
            if let Ok(event) = mcp_updated_event(state, Some(session.to_string())) {
                publish_semantic(state, event);
            }
        }
        let durability = commit?;
        publish_capability_change(
            state,
            session,
            core_turn,
            CapabilityChange::mcp(&plan.config.name, plan.enable, plan.add),
        );
        if let Ok(event) = mcp_updated_event(state, Some(session.to_string())) {
            publish_semantic(state, event);
        }
        (turn, epoch, plan.config, plan.enable, durability)
    };
    let result = stage_after_commit(
        state, session, worker, core_turn, &turn, epoch, &config, enable, expires, cancelled, scope,
    );
    let (status, reason, tool_count) = match result {
        Ok(count) => ("staged_for_next_request", None, Some(count)),
        Err(reason) => ("saved_not_ready", Some(reason), None),
    };
    Ok(
        json!({"status":status,"saved":true,"id":config.id,"selected":enable,"reason":reason,
        "connected_tools":tool_count,"durable":durability==SessionMetadataCommit::Durable}),
    )
}

#[allow(clippy::too_many_arguments)]
fn stage_after_commit(
    state: &AppState,
    session: &str,
    worker: &str,
    core_turn: &str,
    turn: &str,
    epoch: u64,
    config: &McpServerConfig,
    enable: bool,
    expires: std::time::Instant,
    cancelled: &AtomicBool,
    scope: impl Fn() -> Result<String, String>,
) -> Result<usize, &'static str> {
    let check = || {
        if scope().ok().as_deref() != Some(turn)
            || state.mem_epoch.read().ok().is_none_or(|e| *e != epoch)
        {
            return Err("mcp_saved_turn_ended_check_self_mcp");
        }
        Ok(())
    };
    if enable {
        {
            let _barrier = state
                .command_global_barrier
                .write()
                .map_err(|_| "mcp_saved_refresh_unavailable")?;
            check()?;
            let mem = state
                .mem
                .lock()
                .map_err(|_| "mcp_saved_refresh_unavailable")?;
            if !mem
                .mcp_configs
                .iter()
                .any(|live| live.same_connection(config))
            {
                return Err("mcp_saved_definition_changed_check_self_mcp");
            }
            let connected = mem
                .mcp_reports
                .get(&config.id)
                .is_some_and(|r| r.config.same_connection(config) && r.state == "connected");
            drop(mem);
            if !connected {
                schedule_mcp_server_refresh(state, &config.id)
                    .map_err(|_| "mcp_saved_discovery_unavailable_check_settings")?;
            }
        }
        let deadline = (std::time::Instant::now() + DISCOVERY_WAIT).min(
            expires
                .checked_sub(Duration::from_millis(150))
                .unwrap_or(expires),
        );
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err("mcp_saved_turn_ended_check_self_mcp");
            }
            let status = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mcp_saved_refresh_unavailable")?;
                if !mem
                    .mcp_configs
                    .iter()
                    .any(|live| live.same_connection(config))
                {
                    return Err("mcp_saved_definition_changed_check_self_mcp");
                }
                mem.mcp_reports
                    .get(&config.id)
                    .filter(|r| r.config.same_connection(config))
                    .map(|r| r.state.clone())
            };
            match status.as_deref() {
                Some("connected") => break,
                Some("error") => return Err("mcp_saved_discovery_failed_check_settings"),
                _ if std::time::Instant::now() >= deadline => {
                    return Err("mcp_saved_discovery_pending_check_self_mcp")
                }
                _ => std::thread::sleep(Duration::from_millis(25)),
            }
        }
    }
    let _barrier = state
        .command_global_barrier
        .write()
        .map_err(|_| "mcp_saved_refresh_unavailable")?;
    check()?;
    let (runtime, configs, tools, instructions, tool_count) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "mcp_saved_refresh_unavailable")?;
        let agent = sessions
            .get(session)
            .ok_or("mcp_saved_turn_ended_check_self_mcp")?;
        if agent.mcp_server_ids.contains(&config.id) != enable {
            return Err("mcp_saved_selection_changed_check_self_mcp");
        }
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mcp_saved_refresh_unavailable")?;
        let mut configs = Vec::new();
        let mut tools = Vec::new();
        let mut instructions = BTreeMap::new();
        let mut tool_count = 0;
        for candidate in mem
            .mcp_configs
            .iter()
            .filter(|c| c.enabled && agent.mcp_server_ids.contains(&c.id))
        {
            if let Some(report) = mem
                .mcp_reports
                .get(&candidate.id)
                .filter(|r| r.config.same_connection(candidate) && r.state == "connected")
            {
                tools.extend(report.tools.iter().cloned());
                if let Some(text) = &report.instructions {
                    instructions.insert(candidate.id.clone(), text.clone());
                }
                if candidate.id == config.id {
                    tool_count = report.tools.len();
                }
            } else if candidate.id == config.id {
                return Err("mcp_saved_discovery_pending_check_self_mcp");
            }
            configs.push(candidate.clone());
        }
        if enable && !configs.iter().any(|live| live.same_connection(config)) {
            return Err("mcp_saved_definition_changed_check_self_mcp");
        }
        (
            mem.mcp_runtime.clone(),
            configs,
            tools,
            instructions,
            tool_count,
        )
    };
    let base =
        CapabilityRegistry::builtin_with_overlay_dir(state.template.data_dir.join("capabilities"))
            .unwrap_or_else(|_| CapabilityRegistry::builtin());
    let handle = session_worker_handle(state, session, Some(worker))
        .map_err(|_| "mcp_saved_turn_ended_check_self_mcp")?;
    handle
        .refresh_mcp_for_turn(core_turn, base, runtime, configs, tools, instructions)
        .map_err(|_| "mcp_saved_catalog_refresh_failed_check_self_mcp")?;
    // Staging isn't delivery. Leave the revision pending for ordinary idle/new-Turn sync.
    Ok(tool_count)
}
