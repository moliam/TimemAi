//! Private, MEM-scoped adapter for the endpoint section of the selected self-modify skill. The browser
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
            execute(&state, command)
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
