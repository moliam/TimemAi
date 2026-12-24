//! Private, MEM-scoped adapter for the endpoint section of the selected timem-aboutme skill. The browser
//! and this adapter commit through the same store and publish the same events.
use super::*;
use agent_core::endpoint::{Command, Draft};
use std::sync::atomic::AtomicBool;

const PAGE: usize = 20;
const MAX_ENDPOINTS: usize = 512;

// A keyed, process-local version detects edits to hidden fields too, without
// exposing a digest that could be used to guess a low-entropy secret offline.
fn revision(endpoint: &ModelEndpointConfig) -> Result<String, String> {
    use ring::{hmac, rand::SystemRandom};
    static KEY: std::sync::OnceLock<Option<hmac::Key>> = std::sync::OnceLock::new();
    let key = KEY
        .get_or_init(|| hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).ok())
        .as_ref()
        .ok_or("endpoint_revision_unavailable")?;
    let bytes = serde_json::to_vec(endpoint).map_err(|_| "endpoint_revision_unavailable")?;
    Ok(hmac::sign(key, &bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn safe_url(text: &str) -> bool {
    text.len() <= 2048
        && !text.contains(['?', '#', '@', '\\'])
        && !text.chars().any(|c| c.is_control() || c.is_whitespace())
        && reqwest::Url::parse(text).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn summary(ep: &ModelEndpointConfig) -> Value {
    json!({"id":ep.id,"name":ep.name.chars().take(128).collect::<String>(),"model":ep.model.chars().take(128).collect::<String>(),"api_protocol":ep.api_protocol,"api_key_configured":!ep.api_key.is_empty()})
}

fn inspect(ep: &ModelEndpointConfig) -> Result<Value, String> {
    let mut result = serde_json::to_value(ModelEndpointReport::from(ep))
        .map_err(|_| "endpoint_report_failed")?;
    if !safe_url(&ep.base_url) {
        result["base_url"] = Value::Null;
    }
    if let Some(report) = result.as_object_mut() {
        report.remove("native_compaction_observation");
        report.remove("capability_probe");
    }
    result["revision"] = json!(revision(ep)?);
    Ok(result)
}

fn private_field(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace('-', "_");
    [
        "authorization",
        "api_key",
        "apikey",
        "access_token",
        "password",
        "secret",
        "credential",
        "cookie",
    ]
    .iter()
    .any(|part| key.contains(part))
        || matches!(key.as_str(), "token" | "command" | "script" | "exec")
}

fn private_value(value: &Value) -> bool {
    match value {
        Value::String(s) => s == "****" || s.to_ascii_lowercase().starts_with("bearer "),
        Value::Array(items) => items.iter().any(private_value),
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| private_field(k) || private_value(v)),
        _ => false,
    }
}

fn merge_map(target: &mut Value, patch: &Value, headers: bool) -> Result<(), String> {
    let values = patch.as_object().ok_or("endpoint_map_required")?;
    let target = target.as_object_mut().ok_or("endpoint_map_required")?;
    let mut header_names = std::collections::BTreeSet::new();
    for (key, value) in values {
        let lower = key.to_ascii_lowercase();
        if private_field(key)
            || private_value(value)
            || (headers
                && [
                    "host",
                    "content-length",
                    "transfer-encoding",
                    "connection",
                    "content-type",
                    "upgrade",
                    "proxy-connection",
                    "te",
                    "trailer",
                    "expect",
                ]
                .contains(&lower.as_str()))
        {
            return Err("endpoint_private_or_managed_field".into());
        }
        if headers {
            if !header_names.insert(lower) {
                return Err("endpoint_duplicate_header".into());
            }
            target.retain(|name, _| !name.eq_ignore_ascii_case(key));
        }
        if value.is_null() {
            target.remove(key);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

fn prepare(
    existing: Option<&ModelEndpointConfig>,
    draft: &Draft,
) -> Result<ModelEndpointConfig, String> {
    let patch = draft
        .patch
        .as_object()
        .filter(|map| !map.is_empty())
        .ok_or("endpoint_object_required")?;
    let mut data = if let Some(ep) = existing {
        let mut data = serde_json::to_value(ep).map_err(|_| "endpoint_unavailable")?;
        for key in [
            "api_key",
            "private_ca_pem",
            "capability_probe",
            "native_compaction_observation",
        ] {
            data.as_object_mut().unwrap().remove(key);
        }
        data
    } else {
        json!({"requirements":{"version":1},"response_protocol":"json","http_headers":{},"request_fields":{}})
    };
    for (key, value) in patch {
        match key.as_str() {
            "http_headers" | "request_fields" => {
                merge_map(&mut data[key], value, key == "http_headers")?
            }
            "name"
            | "model"
            | "base_url"
            | "api_protocol"
            | "response_protocol"
            | "max_llm_input_tokens"
            | "max_llm_output_tokens"
            | "stream"
            | "function_calling"
            | "native_compaction"
            | "reasoning_effort"
            | "requirements" => data[key] = value.clone(),
            _ => return Err("endpoint_unsupported_or_private_field".into()),
        }
    }
    for key in [
        "name",
        "model",
        "api_protocol",
        "base_url",
        "max_llm_input_tokens",
        "max_llm_output_tokens",
    ] {
        if data.get(key).is_none() {
            return Err(format!("endpoint_missing:{key}"));
        }
    }
    let input: ModelEndpointInput =
        serde_json::from_value(data).map_err(|_| "endpoint_invalid_field_or_type")?;
    if !safe_url(&input.base_url)
        || !matches!(
            input.api_protocol.as_str(),
            "openai-compatible" | "openai-responses" | "anthropic"
        )
        || !matches!(input.response_protocol.as_str(), "json" | "xml")
        || input.max_llm_input_tokens < 3000
        || [&input.name, &input.model]
            .iter()
            .any(|v| v.len() > 256 || v.chars().any(char::is_control))
    {
        return Err("endpoint_invalid_address_protocol_name_or_budget".into());
    }
    if let Some(ep) = existing {
        if (ep.base_url != input.base_url || ep.api_protocol != input.api_protocol)
            && (!ep.api_key.is_empty()
                || !ep.http_headers.is_empty()
                || !ep.private_ca_pem.is_empty()
                || !ep.request_fields.is_empty()
                || ep.allow_cross_origin_redirects)
        {
            return Err("endpoint_create_separately_for_new_destination".into());
        }
    }
    normalize_model_endpoint_input(existing, input).map_err(|error| {
        // Do not put arbitrary service errors, file paths or private values
        // in the model-visible result.
        let code = error.split(':').next().unwrap_or_default();
        if code.len() <= 96 && code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            code.to_owned()
        } else {
            "endpoint_invalid_configuration".into()
        }
    })
}

pub(super) fn execute(state: &AppState, command: Command) -> Result<Value, String> {
    let save = matches!(command, Command::Save(_));
    let mut mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
    let endpoints = &mem.model_endpoints;
    let find = |id: &str| {
        endpoints
            .iter()
            .position(|ep| ep.id == id)
            .ok_or("model_endpoint_not_found")
    };
    let draft = match command {
        Command::Mcp
        | Command::Timers
        | Command::Timer { .. }
        | Command::EditTimer { .. }
        | Command::Current
        | Command::ApplyCurrent { .. }
        | Command::ToggleSkill { .. } => return Err("active_agent_required".into()),
        Command::List { offset } => {
            let page = endpoints.get(offset..).ok_or("invalid_offset")?;
            return Ok(
                json!({"endpoints":page.iter().take(PAGE).map(summary).collect::<Vec<_>>(),"next_offset":(page.len()>PAGE).then(||offset+PAGE)}),
            );
        }
        Command::Get { id } => return inspect(&endpoints[find(&id)?]),
        Command::Validate(draft) | Command::Save(draft) => draft,
    };
    let index = if let Some((id, expected)) = &draft.target {
        let index = find(id)?;
        if revision(&endpoints[index])? != *expected {
            return Err("endpoint_revision_conflict".into());
        }
        Some(index)
    } else {
        if endpoints.len() >= MAX_ENDPOINTS {
            return Err("endpoint_capacity_exhausted".into());
        }
        None
    };
    let previous = index.map(|idx| endpoints[idx].clone());
    let updated = prepare(previous.as_ref(), &draft)?;
    if endpoints
        .iter()
        .enumerate()
        .any(|(i, e)| Some(i) != index && e.name == updated.name)
    {
        return Err("model_endpoint_name_conflict".into());
    }
    if !save {
        let action = if let Some(old) = &previous {
            format!("修改接入点 {:?} ({})", old.name, old.id)
        } else {
            "创建接入点".to_string()
        };
        let message = format!(
            "{action} → {:?}\n{} · {:?} · {}\n变更（影响绑定此接入点的会话）：\n{}",
            updated.name,
            updated.api_protocol,
            updated.model,
            updated.base_url,
            serde_json::to_string_pretty(&draft.patch).map_err(|_| "invalid_endpoint_json")?
        );
        return Ok(json!({"valid":true,"confirmation":message}));
    }
    let result = json!({"saved":true,"id":updated.id,"revision":revision(&updated)?,"api_key_configured":!updated.api_key.is_empty()});
    store_normalized_endpoint(&mut mem, index, updated.clone())
        .map_err(|_| "endpoint_persistence_failed")?;
    drop(mem);
    publish_endpoint_change(state, previous.as_ref(), &updated)
        .map_err(|_| "endpoint_saved_refresh_failed_check_before_retry")?;
    Ok(result)
}

pub(super) fn dispatch(
    state: &AppState,
    session: &str,
    worker: &str,
    command: Command,
    reply: std::sync::mpsc::SyncSender<Result<Value, String>>,
    expires: std::time::Instant,
    cancelled: Arc<AtomicBool>,
) {
    let state = state.clone();
    let session = session.to_owned();
    let worker = worker.to_owned();
    let run = move || {
        let result = (|| {
            let _barrier = state
                .command_global_barrier
                .write()
                .map_err(|_| "endpoint_barrier_unavailable")?;
            if cancelled.load(Ordering::SeqCst)
                || std::time::Instant::now() >= expires
                || state.session_restore_in_progress.load(Ordering::SeqCst)
                || !is_primary_worker(&state, &session, &worker)
                || !session_has_active_turn(&state, &session)?
            {
                return Err("endpoint_session_unavailable".into());
            }
            execute_scoped(&state, &session, command)
        })();
        if reply.try_send(result).is_err() {
            eprintln!("[timem_web_warning] endpoint_requester_unavailable");
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(run);
    } else {
        run();
    }
}

// Never serialize the whole profile: it also contains network configuration.
fn current(state: &AppState, session: &str) -> Result<Value, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let runtime = &sessions.get(session).ok_or("session_not_found")?.runtime;
    let id = runtime
        .active_model_endpoint_id
        .as_ref()
        .or(runtime.model_endpoint_id.as_ref());
    let config = &runtime.settings.config;
    let revision = id
        .map(|id| {
            let mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
            revision(
                mem.model_endpoints
                    .iter()
                    .find(|ep| ep.id == *id)
                    .ok_or("model_endpoint_not_found")?,
            )
        })
        .transpose()?;
    Ok(json!({
        "endpoint_id":id,"revision":revision,"model":config.model,
        "reasoning_effort":config.openai_compatible.reasoning_effort,
        "allowed_reasoning":supported_reasoning_levels(config),
        "reasoning_override":id.and_then(|i|runtime.endpoint_reasoning_efforts.get(i)),
        "reasoning_auto_adjust":id.map(|i|endpoint_reasoning_auto_adjust_enabled(&runtime.endpoint_reasoning_auto_adjust,i)),
        "max_input_tokens":config.max_llm_input_tokens,
        "input_override":id.and_then(|i|runtime.endpoint_max_input_tokens.get(i)),
        "max_rounds":round_budget_value(runtime.settings.max_rounds),
    }))
}

// Called under the same command barrier as endpoint edits. Never hold the
// barrier while the user is deciding; reject a changed route or stale preview.
pub(super) fn execute_scoped(
    state: &AppState,
    session: &str,
    command: Command,
) -> Result<Value, String> {
    use agent_core::timem_aboutme_cli::Change;
    let (expected, change) = match command {
        Command::Current => return current(state, session),
        Command::Mcp => {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?;
            let s = sessions.get(session).ok_or("session_not_found")?;
            let mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
            let mut selected = Vec::new();
            for id in &s.mcp_server_ids {
                let config = mem.mcp_configs.iter().find(|c| &c.id == id);
                let report = mem
                    .mcp_reports
                    .get(id)
                    .filter(|r| config.is_some_and(|c| c.enabled && r.config.same_connection(c)));
                selected.push(json!({"id":id,"name":config.map(|c|&c.name),"enabled":config.is_some_and(|c|c.enabled),
                    "state":report.map(|r|&r.state),"connected_tools":report.filter(|r|r.state=="connected").map(|r|r.tools.len()).unwrap_or(0)}));
            }
            return Ok(
                json!({"selected":selected,"pending_sync":s.applied_mcp_config_revision!=s.mcp_config_revision}),
            );
        }
        Command::Timers | Command::Timer { .. } => {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?;
            let timers = &sessions.get(session).ok_or("session_not_found")?.timers;
            if let Command::Timer { id } = command {
                let timer = timers
                    .iter()
                    .find(|t| t.spec.timer_id == id)
                    .ok_or("timer_not_found")?;
                return Ok(json!(timer));
            }
            let rows = timers
                .iter()
                .map(|t| {
                    let mut row = json!(t);
                    row.as_object_mut().expect("timer object").remove("prompt");
                    row
                })
                .collect::<Vec<_>>();
            return Ok(json!({"timers":rows}));
        }
        Command::EditTimer { expected, mut edit } => {
            let id = expected["timer_id"].as_str().ok_or("timer_not_found")?;
            if edit.prompt.is_none() {
                edit.prompt = expected["prompt"].as_str().map(str::to_owned);
            }
            if edit
                .name
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
                || edit.interval_ms.is_some_and(|v| v > i64::MAX as u64)
            {
                return Err("invalid_timer_patch".into());
            }
            edit_session_timer(state, session, id, Some(&expected), edit)?;
            return Ok(json!({"updated":true,"timer_id":id}));
        }
        Command::ApplyCurrent { expected, change } => (expected, change),
        Command::ToggleSkill {
            id,
            enabled,
            expected,
        } => return toggle_skill(state, session, id, enabled, expected),
        other => return execute(state, other),
    };
    if current(state, session)? != expected {
        return Err("timem_aboutme_state_changed".into());
    }
    let session_id = session.to_string();
    let event = if let Change::Rounds(rounds) = change {
        let key = "TIMEM_MAX_ROUNDS".to_string();
        let (value, runtime_profile) =
            update_session_runtime_setting(state, session, &key, &rounds)?;
        WireEvent::SessionRuntimeConfigUpdated {
            session_id,
            key,
            value,
            runtime_profile,
        }
    } else {
        let id = expected["endpoint_id"]
            .as_str()
            .ok_or("session_model_endpoint_not_bound")?;
        let runtime_profile = match change {
            Change::Reasoning(level) => update_session_endpoint_reasoning_effort(
                state,
                session,
                id,
                level.as_deref().unwrap_or_default(),
            ),
            Change::Auto(enabled) => {
                update_session_endpoint_reasoning_auto_adjust(state, session, id, enabled)
            }
            Change::Input(tokens) => {
                update_session_endpoint_max_input_tokens(state, session, id, tokens)
            }
            Change::Rounds(_) => unreachable!(),
        }?;
        WireEvent::SessionRuntimeUpdated {
            session_id,
            runtime_profile,
        }
    };
    publish_semantic(state, event);
    current(state, session).map_err(|_| "timem_aboutme_saved_check_before_retry".into())
}

/// Self-path Skill toggle: the user approved a preview of one ordinary
/// Skill; the Host re-reads the library and refuses when that entry moved
/// (another client toggled it meanwhile), then runs the same authoritative
/// `SkillAction::Toggle` the UI uses, so builtin ids fail closed with
/// `skill_builtin_managed`. The change applies from the next Turn; the
/// running prompt is not rebuilt here.
fn toggle_skill(
    state: &AppState,
    session: &str,
    id: String,
    enabled: bool,
    expected: Value,
) -> Result<Value, String> {
    let store = current_session_store(state)?;
    let locations = SkillLocations::from_env();
    let cwd_for = |id: &str| {
        state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?
            .get(id)
            .map(|s| PathBuf::from(&s.current_dir))
            .ok_or_else(|| "skill_target_invalid".to_string())
    };
    let cwd = cwd_for(session)?;
    // The preview is only valid for the cwd it was computed in: the Host owns
    // the session's cwd, so a preview from any other directory is stale.
    let preview_cwd = expected["cwd"].as_str().ok_or("skill_stale")?;
    if Path::new(preview_cwd) != cwd.as_path() {
        if std::env::var_os("TIMEM_DIAG_SKILL_STALE").is_some() {
            eprintln!(
                "DIAG skill_stale cwd approved={preview_cwd:?} live={cwd:?} session={session:?}"
            );
        }
        return Err("skill_stale".into());
    }
    let library = store.skill_library(session, locations.clone())?;
    let live = library.self_catalog(&cwd)?;
    let entry = live
        .directories
        .iter()
        .flat_map(|directory| directory.entries.iter())
        .find(|entry| entry.id == id)
        .ok_or_else(|| {
            if std::env::var_os("TIMEM_DIAG_SKILL_STALE").is_some() {
                let ids: Vec<&str> = live
                    .directories
                    .iter()
                    .flat_map(|directory| directory.entries.iter())
                    .map(|entry| entry.id.as_str())
                    .collect();
                eprintln!(
                    "DIAG skill_stale id approved={id:?} live_ids={ids:?} live_paths={:?}",
                    live.directories
                        .iter()
                        .flat_map(|directory| directory.entries.iter())
                        .map(|entry| &entry.path)
                        .collect::<Vec<_>>()
                );
            }
            "skill_stale".to_string()
        })?;
    // `cwd` was checked against the session above; the entry itself must
    // still be the same file in the same state the user approved.
    // Compare the file as a path (separator- and verbatim-prefix-agnostic on
    // Windows) and the rest of the approved state exactly; a JSON string
    // comparison would reject the same file purely because of its spelling.
    let approved_path = expected["path"].as_str().ok_or("skill_stale")?;
    if Path::new(approved_path) != Path::new(&entry.path) {
        if std::env::var_os("TIMEM_DIAG_SKILL_STALE").is_some() {
            eprintln!(
                "DIAG skill_stale path approved={approved_path:?} live={:?}",
                entry.path
            );
        }
        return Err("skill_stale".into());
    }
    let mut approved = expected.clone();
    if let Some(object) = approved.as_object_mut() {
        object.remove("cwd");
        object.remove("path");
    }
    if serde_json::json!({"enabled": entry.enabled}) != approved {
        if std::env::var_os("TIMEM_DIAG_SKILL_STALE").is_some() {
            eprintln!(
                "DIAG skill_stale state approved={approved:?} live_enabled={:?}",
                entry.enabled
            );
        }
        return Err("skill_stale".into());
    }
    let result = skills::execute(
        &store,
        locations,
        session,
        SkillAction::Toggle { id, enabled },
        cwd_for,
        |_| Err("skill_target_invalid".to_string()),
        || Err("skill_target_invalid".to_string()),
    )?;
    publish_semantic(
        state,
        WireEvent::SkillsChanged {
            session_id: session.to_string(),
        },
    );
    Ok(json!({"result": result, "effective": "next_turn"}))
}
