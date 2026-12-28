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

/// Secret-free candidate row. `allowed_reasoning` and `reasoning_shared_default`
/// are what the Agent needs to pick a legal level for a switch; `revision`
/// binds the confirmation to the exact definition the user saw. Projection
/// and revision failures are reported, never turned into empty fields.
fn summary(base: &ModelServiceConfig, ep: &ModelEndpointConfig) -> Result<Value, String> {
    let mut projected = base.clone();
    project_endpoint_onto_config(&mut projected, ep)?;
    Ok(json!({
        "id":ep.id,
        "name":ep.name.chars().take(128).collect::<String>(),
        "model":ep.model.chars().take(128).collect::<String>(),
        "api_protocol":ep.api_protocol,
        "api_key_configured":!ep.api_key.is_empty(),
        "revision":revision(ep)?,
        "allowed_reasoning":supported_reasoning_levels(&projected),
        "reasoning_shared_default":shared_default_reasoning(&projected)?,
    }))
}

/// The endpoint's own saved level, else the catalog default. `None` when the
/// model has neither (reported as "follow the model"); a catalog lookup
/// failure is an error, not a hidden empty value.
fn shared_default_reasoning(config: &ModelServiceConfig) -> Result<Option<String>, String> {
    if let Some(saved) = config.openai_compatible.reasoning_effort.as_deref() {
        return Ok(Some(saved.to_string()));
    }
    // `capabilities` is an Option, not a Result: an unknown model simply has
    // no catalog default, which the Agent reports as "follow the model".
    Ok(agent_core::model_requirements::capabilities(config)
        .map(|model| model.default_effort.to_string()))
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
        | Command::Target { .. }
        | Command::ApplyCurrent { .. }
        | Command::ToggleSkill { .. } => return Err("active_agent_required".into()),
        // Candidate summaries are projected against the calling Agent's real
        // config base; without an active Agent there is no honest base.
        Command::List { .. } => return Err("active_agent_required".into()),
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
            // Holding the barrier is not ownership: verify the MEM lease after
            // the barrier and before the endpoint store is written.
            super::mem_ownership_refusal(&state)?;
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
    // Deletion and binding cleanup are separate. Read one definition snapshot
    // for both fields; a missing definition does not erase the live route.
    let shared = id.map(|id| mem_endpoint(state, id)).transpose()?.flatten();
    let revision = shared.as_ref().map(revision).transpose()?;
    let override_level = id.and_then(|i| runtime.endpoint_reasoning_efforts.get(i).cloned());
    // The effective level is what the next request will send: this Agent's
    // override, else the route's real bound config (the endpoint's saved
    // level was projected into it when the route was bound), else the catalog
    // default for that same config. A re-projected endpoint definition is NOT
    // used here: it could differ from the route that is actually live.
    // Catalog default comes from the catalog alone (provider + model); the
    // bound config's reasoning_effort may already carry an override and must
    // never be mistaken for the catalog default.
    let catalog_default = agent_core::model_requirements::capabilities(config)
        .map(|model| model.default_effort.to_string());
    // Effective = this Agent's override, else the level in the live bound
    // config (the route's own value, projected when it was bound; an
    // endpoint definition edited since then is NOT consulted), else the
    // catalog default. With no endpoint bound the live config is the
    // Session's base config and is honored the same way.
    let bound_level = config.openai_compatible.reasoning_effort.clone();
    let effective = override_level
        .clone()
        .or_else(|| bound_level.clone())
        .or_else(|| catalog_default.clone());
    // The shared default (what a fresh binding of this endpoint would use) is
    // reported separately so the Agent can tell an override from a default.
    let shared_default = if let Some(ep) = shared {
        let mut projected = config.clone();
        project_endpoint_onto_config(&mut projected, &ep)?;
        shared_default_reasoning(&projected)?
    } else {
        None
    };
    Ok(json!({
        "endpoint_id":id,"revision":revision,"model":config.model,
        "model_endpoint_ids":runtime.model_endpoint_ids,
        "reasoning_effort":effective,
        "reasoning_override":override_level,
        "reasoning_shared_default":shared_default,
        "reasoning_catalog_default":catalog_default,
        "allowed_reasoning":supported_reasoning_levels(config),
        "reasoning_auto_adjust":id.map(|i|endpoint_reasoning_auto_adjust_enabled(&runtime.endpoint_reasoning_auto_adjust,i)),
        "max_input_tokens":config.max_llm_input_tokens,
        "input_override":id.and_then(|i|runtime.endpoint_max_input_tokens.get(i)),
        "max_rounds":round_budget_value(runtime.settings.max_rounds),
    }))
}

/// The session's real bound config: the honest projection base for candidate
/// summaries and level validation (catalog id, requirements, transport).
fn session_config(state: &AppState, session: &str) -> Result<ModelServiceConfig, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    Ok(sessions
        .get(session)
        .ok_or("session_not_found")?
        .runtime
        .settings
        .config
        .clone())
}

fn mem_endpoint(state: &AppState, id: &str) -> Result<Option<ModelEndpointConfig>, String> {
    let mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
    Ok(mem.model_endpoints.iter().find(|ep| ep.id == id).cloned())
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
        Command::Target { id } => {
            let base = session_config(state, session)?;
            let ep = mem_endpoint(state, &id)?.ok_or("model_endpoint_not_found")?;
            let mut row = summary(&base, &ep)?;
            let override_level = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                sessions
                    .get(session)
                    .ok_or("session_not_found")?
                    .runtime
                    .endpoint_reasoning_efforts
                    .get(&id)
                    .cloned()
            };
            row["reasoning_override"] = json!(override_level);
            return Ok(row);
        }
        Command::List { offset } => {
            let base = session_config(state, session)?;
            let mem = state.mem.lock().map_err(|_| "mem_state_poisoned")?;
            let page = mem.model_endpoints.get(offset..).ok_or("invalid_offset")?;
            let rows = page
                .iter()
                .take(PAGE)
                .map(|ep| summary(&base, ep))
                .collect::<Result<Vec<_>, String>>()?;
            let next = (page.len() > PAGE).then(|| offset + PAGE);
            return Ok(json!({"endpoints":rows,"next_offset":next}));
        }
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
    if !expected["endpoint_id"].is_null() && expected["revision"].as_str().is_none() {
        return Err("endpoint_revision_unavailable".into());
    }
    if let Change::Endpoint {
        id,
        reasoning,
        target_revision,
        target_override,
    } = change
    {
        return use_endpoint(
            state,
            session,
            id,
            reasoning,
            target_revision,
            target_override,
        );
    }
    let session_id = session.to_string();
    let event = match change {
        Change::Endpoint { .. } => unreachable!("endpoint switch returned above"),
        Change::Rounds(rounds) => {
            let key = "TIMEM_MAX_ROUNDS".to_string();
            let (value, runtime_profile) =
                update_session_runtime_setting(state, session, &key, &rounds)?;
            WireEvent::SessionRuntimeConfigUpdated {
                session_id,
                key,
                value,
                runtime_profile,
            }
        }
        Change::Reasoning(level) => {
            let id = expected["endpoint_id"]
                .as_str()
                .ok_or("session_model_endpoint_not_bound")?;
            let runtime_profile = update_session_endpoint_reasoning_effort(
                state,
                session,
                id,
                level.as_deref().unwrap_or_default(),
            )?;
            WireEvent::SessionRuntimeUpdated {
                session_id,
                runtime_profile,
            }
        }
        Change::Auto(enabled) => {
            let id = expected["endpoint_id"]
                .as_str()
                .ok_or("session_model_endpoint_not_bound")?;
            let runtime_profile =
                update_session_endpoint_reasoning_auto_adjust(state, session, id, enabled)?;
            WireEvent::SessionRuntimeUpdated {
                session_id,
                runtime_profile,
            }
        }
        Change::Input(tokens) => {
            let id = expected["endpoint_id"]
                .as_str()
                .ok_or("session_model_endpoint_not_bound")?;
            let runtime_profile =
                update_session_endpoint_max_input_tokens(state, session, id, tokens)?;
            WireEvent::SessionRuntimeUpdated {
                session_id,
                runtime_profile,
            }
        }
    };
    publish_semantic(state, event);
    current(state, session).map_err(|_| "timem_aboutme_saved_check_before_retry".into())
}

/// `self endpoint use`: the user approved switching this Agent to `id` with a
/// three-state reasoning intent. Everything the preview was bound to — the
/// current snapshot (checked by the caller), the target definition revision
/// and the override the target carried — is re-validated here; then the route
/// and the override are applied and persisted from one candidate. Any
/// failure (unknown id, moved revision, moved override, illegal level, pruned
/// chain) leaves the current route untouched; the shared endpoint definition
/// is never modified.
fn use_endpoint(
    state: &AppState,
    session: &str,
    id: String,
    reasoning: agent_core::timem_aboutme_cli::EndpointReasoning,
    target_revision: String,
    target_override: Option<String>,
) -> Result<Value, String> {
    use agent_core::timem_aboutme_cli::EndpointReasoning;
    if !valid_id(&id) {
        return Err("invalid_self_arguments".into());
    }
    let endpoint = mem_endpoint(state, &id)?.ok_or("model_endpoint_not_found")?;
    if revision(&endpoint)? != target_revision {
        return Err("endpoint_revision_conflict".into());
    }
    let live_override = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        sessions
            .get(session)
            .ok_or("session_not_found")?
            .runtime
            .endpoint_reasoning_efforts
            .get(&id)
            .cloned()
    };
    if live_override.as_deref() != target_override.as_deref() {
        return Err("timem_aboutme_state_changed".into());
    }
    let mut projected = session_config(state, session)?;
    project_endpoint_onto_config(&mut projected, &endpoint)?;
    if let EndpointReasoning::Level(level) = &reasoning {
        if !supported_reasoning_levels(&projected)
            .iter()
            .any(|l| l == level)
        {
            return Err("session_reasoning_effort_unsupported".into());
        }
    }
    let intent = reasoning.clone();
    let target_id = id.clone();
    // Single-point switch: the new chain is exactly `[id]`, replacing any
    // previous failover chain (the confirmation text says so).
    let chain = vec![id.clone()];
    let runtime_profile =
        apply_model_endpoint_candidate(state, session, &chain, move |candidate| {
            match &intent {
                EndpointReasoning::Keep => {}
                EndpointReasoning::Clear => {
                    candidate
                        .runtime
                        .endpoint_reasoning_efforts
                        .remove(&target_id);
                }
                EndpointReasoning::Level(level) => {
                    candidate
                        .runtime
                        .endpoint_reasoning_efforts
                        .insert(target_id.clone(), level.clone());
                }
            }
            Ok(())
        })?;
    // Same broadcast the browser's ModelEndpointApply produces; the commit
    // path only persists.
    publish_semantic(
        state,
        WireEvent::SessionRuntimeUpdated {
            session_id: session.to_string(),
            runtime_profile,
        },
    );
    let mut result = current(state, session)?;
    result["switched"] = json!(true);
    result["model_endpoint_ids"] = json!(chain);
    Ok(result)
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 128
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
    // The session cwd is canonical (verbatim prefix, resolved links and long
    // names on Windows, `/private/var` on macOS); a client may spell the same
    // directory differently, so compare both in canonical form. A preview cwd
    // that no longer resolves cannot be the live cwd either.
    let preview_cwd = expected["cwd"].as_str().ok_or("skill_stale")?;
    let preview_cwd = std::fs::canonicalize(preview_cwd).map_err(|_| "skill_stale".to_string())?;
    if preview_cwd != cwd.as_path() {
        return Err("skill_stale".into());
    }
    let library = store.skill_library(session, locations.clone())?;
    let live = library.self_catalog(&cwd)?;
    let entry = live
        .directories
        .iter()
        .flat_map(|directory| directory.entries.iter())
        .find(|entry| entry.id == id)
        .ok_or("skill_stale")?;
    // `cwd` was checked against the session above; the entry itself must
    // still be the same file in the same state the user approved.
    // Compare the file as a path (separator- and verbatim-prefix-agnostic on
    // Windows) and the rest of the approved state exactly; a JSON string
    // comparison would reject the same file purely because of its spelling.
    let approved_path = expected["path"].as_str().ok_or("skill_stale")?;
    if Path::new(approved_path) != Path::new(&entry.path) {
        return Err("skill_stale".into());
    }
    let mut approved = expected.clone();
    if let Some(object) = approved.as_object_mut() {
        object.remove("cwd");
        object.remove("path");
    }
    if serde_json::json!({"enabled": entry.enabled}) != approved {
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
