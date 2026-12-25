//! Host-owned external access settings and managed Feishu bindings.
use super::{
    authorized_api_request, current_session_store, feishu_process, host_is_loopback,
    stored_session_from_web_session_with_store, AppState, AuthQuery,
};
use agent_core::session_store::ExternalAccessSettings;
use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_GATEWAYS: usize = 16;
const RESTART_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(10),
];
const STABLE_UPTIME: Duration = Duration::from_secs(60);
pub(super) const TOKEN_PREFIX: &str = "timem-feishu-";

struct Binding {
    token: String,
    app_id: String,
    epoch: u64,
    result_scope: String,
    profile: String,
    gateway: Option<feishu_process::Gateway>,
    started_at: Instant,
    restart_attempts: usize,
    retry_at: Option<Instant>,
    failure: Option<&'static str>,
}

impl Binding {
    fn running(&mut self) -> bool {
        self.gateway
            .as_mut()
            .is_some_and(feishu_process::Gateway::is_running)
    }

    fn schedule_retry(&mut self, now: Instant, reason: &'static str) {
        self.retry_at = RESTART_DELAYS
            .get(self.restart_attempts)
            .map(|delay| now + *delay);
        self.failure = Some(reason);
    }
}

#[derive(Default)]
pub(super) struct Runtime {
    bindings: Mutex<HashMap<String, Binding>>,
    recovery: Mutex<Option<Recovery>>,
    update: Arc<tokio::sync::Mutex<()>>,
    discovery: tokio::sync::Mutex<()>,
}

impl Runtime {
    pub(super) fn clear(&self) {
        if let Ok(mut recovery) = self.recovery.lock() {
            *recovery = None;
        }
        if let Ok(mut bindings) = self.bindings.lock() {
            bindings.clear();
        }
    }

    pub(super) fn remove(&self, id: &str) {
        if let Ok(mut recovery) = self.recovery.lock() {
            if let Some(plan) = recovery.as_mut() {
                plan.pending.remove(id);
            }
        }
        if let Ok(mut bindings) = self.bindings.lock() {
            bindings.remove(id);
        }
    }

    pub(super) fn allows(&self, id: &str, token: &str, epoch: u64) -> bool {
        self.bindings.lock().ok().is_some_and(|mut map| {
            map.get_mut(id).is_some_and(|binding| {
                binding.epoch == epoch && binding.token == token && binding.running()
            })
        })
    }
    pub(super) fn result_scope(&self, id: &str, token: &str, epoch: u64) -> Option<String> {
        let mut map = self.bindings.lock().ok()?;
        let binding = map.get_mut(id)?;
        (binding.epoch == epoch && binding.token == token && binding.running())
            .then(|| binding.result_scope.clone())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    mem_epoch: u64,
    general_enabled: Option<bool>,
    feishu_profile: Option<String>,
    previous: Previous,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    general_enabled: Option<bool>,
    feishu_profile: Option<String>,
}

type Failure = (StatusCode, &'static str);
const UNAVAILABLE: Failure = (
    StatusCode::SERVICE_UNAVAILABLE,
    "external_access_unavailable",
);
const CONFLICT: Failure = (StatusCode::CONFLICT, "external_access_conflict");
const NOT_FOUND: Failure = (StatusCode::NOT_FOUND, "session_not_found");

fn error((status, code): Failure) -> Response {
    (status, Json(json!({"error": code}))).into_response()
}

fn authorized(state: &AppState, auth: &AuthQuery, headers: &HeaderMap, peer: SocketAddr) -> bool {
    (state.public_access || (peer.ip().is_loopback() && host_is_loopback(headers)))
        && authorized_api_request(state, auth.token.as_deref(), headers, peer)
}

fn projection(
    state: &AppState,
    id: &str,
    expected_epoch: u64,
    profiles: Vec<feishu_process::Profile>,
    activation_error: Option<&'static str>,
) -> Response {
    let profiles: Vec<_> = profiles
        .into_iter()
        .map(|p| json!({"name":p.name,"app_id":p.app_id,"ready":p.ready,"token_status":p.token_status}))
        .collect();
    let Ok(epoch) = state.mem_epoch.read() else {
        return error(UNAVAILABLE);
    };
    if *epoch != expected_epoch {
        return error(CONFLICT);
    }
    let Ok(sessions) = state.sessions.lock() else {
        return error(UNAVAILABLE);
    };
    let Some(session) = sessions.get(id) else {
        return error(NOT_FOUND);
    };
    let Ok(mut bindings) = state.external_access.bindings.lock() else {
        return error(UNAVAILABLE);
    };
    let running = bindings
        .get_mut(id)
        .is_some_and(|b| b.epoch == *epoch && b.running());
    let failure = bindings
        .get(id)
        .filter(|binding| binding.epoch == *epoch)
        .and_then(|binding| {
            if binding.retry_at.is_some() {
                Some("feishu_gateway_reconnecting")
            } else {
                binding.failure
            }
        });
    let general = general_enabled(&session.external_access, state.agent_api.enabled());
    Json(json!({
        "api_path": general.then_some("/api/agent/v1"),
        "agent_id": general.then_some(id),
        "auth_mode": general.then_some(if state.public_access { "webui_token" } else { "loopback" }),
        "scoped": general.then_some(session.external_access.general_enabled == Some(true)),
        "mem_epoch": *epoch,
        "api_available": state.agent_api.enabled(),
        "general_enabled": session.external_access.general_enabled,
        "feishu_profile": session.external_access.feishu_profile,
        "feishu_running": running,
        "profiles": profiles,
        "feishu_error": failure.or(activation_error),
    }))
    .into_response()
}

// The regular projection never carries credentials. Export only on an
// explicitly requested, authenticated same-origin POST.
pub(super) async fn export_connection(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !headers.contains_key(axum::http::header::ORIGIN)
        || !super::request_origin_allowed(&headers)
        || !authorized(&state, &AuthQuery { token: None }, &headers, peer)
    {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let Ok(sessions) = state.sessions.lock() else {
        return error(UNAVAILABLE);
    };
    let Some(session) = sessions.get(&id) else {
        return error(NOT_FOUND);
    };
    if !state.public_access
        || state.token.is_empty()
        || !general_enabled(&session.external_access, state.agent_api.enabled())
    {
        return error(NOT_FOUND);
    }
    // The stored launch URL includes a query credential; project only its origin.
    let advertised_origin = state.web_instance.lock().ok().and_then(|lease| {
        let raw = lease.info().browser_url.as_deref()?;
        let uri: axum::http::Uri = raw.parse().ok()?;
        let authority = uri.authority()?.as_str();
        let scheme = uri.scheme_str()?;
        (matches!(scheme, "http" | "https") && !authority.contains('@'))
            .then(|| format!("{scheme}://{authority}"))
    });
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(json!({"token": state.token, "advertised_origin": advertised_origin})),
    )
        .into_response()
}

pub(super) async fn get(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&state, &auth, &headers, peer) {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let epoch = match state.mem_epoch.read() {
        Ok(value) => *value,
        Err(_) => return error(UNAVAILABLE),
    };
    let Ok(_probe) = state.external_access.discovery.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let (profiles, failure) = match feishu_process::profiles().await {
        Ok(profiles) => (profiles, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    projection(&state, &id, epoch, profiles, failure)
}

/// Check whether one Feishu bot App ID can be reached through the local lark-cli
/// without changing any setting. The answer is a stable machine code the Web
/// interface translates; the Host never decides for the user nor starts a gateway.
#[derive(Deserialize)]
pub(super) struct Probe {
    app_id: String,
}

fn probe_error((status, code): Failure) -> Response {
    (
        status,
        Json(json!({ "status": "failed", "reason": code, "hint": "none" })),
    )
        .into_response()
}

pub(super) async fn feishu_probe(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(_id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    Json(probe): Json<Probe>,
) -> Response {
    if !authorized(&state, &auth, &headers, peer) {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let app_id = probe.app_id.trim();
    if app_id.is_empty() || app_id.len() > 64 || !feishu_process::app_id_shape(app_id) {
        return probe_error((StatusCode::UNPROCESSABLE_ENTITY, "feishu_app_id_invalid"));
    }
    let Ok(_probe) = state.external_access.discovery.try_lock() else {
        return probe_error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let profiles = match feishu_process::profiles().await {
        Ok(profiles) => profiles,
        Err(failure) => return probe_error((StatusCode::SERVICE_UNAVAILABLE, failure)),
    };
    let mut matches = profiles.iter().filter(|p| p.app_id == app_id);
    let Some(profile) = matches.next() else {
        // Not configured locally: the CLI is present, this bot simply has no profile yet.
        return (
            StatusCode::OK,
            Json(json!({ "status": "not_found", "reason": "feishu_profile_not_found", "hint": "create_profile" })),
        )
            .into_response();
    };
    if matches.next().is_some() {
        return (
            StatusCode::OK,
            Json(json!({ "status": "ambiguous", "reason": "feishu_profile_ambiguous", "hint": "choose_profile" })),
        )
            .into_response();
    }
    let name = profile.name.clone();
    match feishu_process::resolve(&name).await {
        Ok(identity) => (
            StatusCode::OK,
            Json(json!({
                "status": "ready",
                "reason": "ok",
                "hint": "none",
                "profile": { "name": identity.profile, "app_id": identity.app_id, "ready": true },
            })),
        )
            .into_response(),
        Err("feishu_profile_not_authenticated") => (
            StatusCode::OK,
            Json(json!({ "status": "unauthenticated", "reason": "feishu_profile_not_authenticated", "hint": "login",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        Err("feishu_subscription_unavailable") => (
            StatusCode::OK,
            Json(json!({ "status": "unavailable", "reason": "feishu_subscription_unavailable", "hint": "bot_event_subscription",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        Err("feishu_profile_mismatch") => (
            StatusCode::OK,
            Json(json!({ "status": "unavailable", "reason": "feishu_profile_mismatch", "hint": "recreate_profile",
                "profile": { "name": name, "app_id": app_id, "ready": false } })),
        )
            .into_response(),
        // resolve() already told us the CLI is there; any remaining code is a CLI-level failure.
        Err(failure) => probe_error((StatusCode::SERVICE_UNAVAILABLE, failure)),
    }
}

pub(super) fn general_enabled(settings: &ExternalAccessSettings, inherited: bool) -> bool {
    settings.general_enabled.unwrap_or(inherited)
}

// Publish only the effective bit, never profiles or process credentials. Call
// under the sessions lock so edits and gateway exits are ordered with snapshots.
fn project_input(state: &AppState, session: &mut super::WebSession, listening: bool) {
    let enabled = listening || general_enabled(&session.external_access, state.agent_api.enabled());
    if session.accepts_external_input != enabled {
        session.accepts_external_input = enabled;
        super::publish_semantic(
            state,
            super::WireEvent::SessionExternalInputChanged {
                session_id: session.session_id.clone(),
                accepts_external_input: enabled,
            },
        );
    }
}

// The existing Host tick polls only owned children. A single activation may
// run asynchronously, serialized with user updates and never under a sync lock.
pub(super) fn supervise_gateways(state: &AppState) {
    if state
        .external_access
        .bindings
        .lock()
        .is_ok_and(|map| map.is_empty())
    {
        return;
    }
    let Ok(mut sessions) = state.sessions.lock() else {
        return;
    };
    let Ok(mut bindings) = state.external_access.bindings.lock() else {
        return;
    };
    let now = Instant::now();
    for (id, binding) in bindings.iter_mut() {
        if binding.gateway.is_some() && !binding.running() {
            binding.gateway.take();
            if now.duration_since(binding.started_at) >= STABLE_UPTIME {
                binding.restart_attempts = 0;
            }
            binding.schedule_retry(now, "feishu_gateway_exited");
            if let Some(session) = sessions.get_mut(id) {
                project_input(state, session, false);
            }
        }
    }
    let Some((id, binding)) = bindings
        .iter_mut()
        .filter(|(_, binding)| binding.retry_at.is_some_and(|at| at <= now))
        .min_by_key(|(_, binding)| binding.retry_at)
    else {
        return;
    };
    let Ok(update) = Arc::clone(&state.external_access.update).try_lock_owned() else {
        return;
    };
    let (id, epoch, profile, app_id, token, scope) = (
        id.clone(),
        binding.epoch,
        binding.profile.clone(),
        binding.app_id.clone(),
        binding.token.clone(),
        binding.result_scope.clone(),
    );
    binding.restart_attempts += 1;
    let port = state.listen_port.load(std::sync::atomic::Ordering::SeqCst);
    let state = state.clone();
    tokio::spawn(async move {
        let _update = update;
        let result = async {
            let identity = feishu_process::resolve(&profile).await?;
            if identity.app_id != app_id || result_scope(&app_id, &identity.user_open_id) != scope {
                return Err("feishu_profile_mismatch");
            }
            feishu_process::start(&identity, port, &id, &token).await
        }
        .await;
        let Ok(live_epoch) = state.mem_epoch.read() else {
            return;
        };
        if *live_epoch != epoch {
            return;
        }
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get_mut(&id) else {
            return;
        };
        let Ok(mut bindings) = state.external_access.bindings.lock() else {
            return;
        };
        let Some(binding) = bindings
            .get_mut(&id)
            .filter(|binding| binding.token == token)
        else {
            return;
        };
        match result {
            Ok(gateway) => {
                binding.gateway = Some(gateway);
                binding.started_at = Instant::now();
                binding.retry_at = None;
                binding.failure = None;
                project_input(&state, session, true);
            }
            Err(reason) => {
                binding.schedule_retry(Instant::now(), reason);
            }
        }
    });
}

pub(super) fn guidance(
    settings: &ExternalAccessSettings,
    inherited_enabled: bool,
) -> agent_core::ExternalReplyGuidance {
    agent_core::ExternalReplyGuidance {
        external: general_enabled(settings, inherited_enabled),
        feishu: settings.feishu_profile.is_some(),
    }
}

fn persist(
    state: &AppState,
    id: &str,
    epoch: u64,
    previous: &Previous,
    expected_app_id: Option<&str>,
    next: &ExternalAccessSettings,
) -> Result<Option<Binding>, Failure> {
    // Same lock order as Web commands; write barrier serializes with Agent API admission.
    let _barrier = state
        .command_global_barrier
        .write()
        .map_err(|_| UNAVAILABLE)?;
    let live_epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    if *live_epoch != epoch
        || state
            .session_restore_in_progress
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err(CONFLICT);
    }
    let store = current_session_store(state).map_err(|_| UNAVAILABLE)?;
    let mut sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let session = sessions.get_mut(id).ok_or(NOT_FOUND)?;
    if session.external_access.general_enabled != previous.general_enabled
        || session.external_access.feishu_profile != previous.feishu_profile
        || session.external_access.feishu_app_id.as_deref() != expected_app_id
    {
        return Err(CONFLICT);
    }
    let mut bindings = state
        .external_access
        .bindings
        .lock()
        .map_err(|_| UNAVAILABLE)?;
    let revoke = previous.feishu_profile != next.feishu_profile || next.feishu_profile.is_none();
    if &session.external_access != next {
        let mut stored = stored_session_from_web_session_with_store(&store, session);
        stored.external_access.clone_from(next);
        store.upsert_session(&stored).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "external_access_save_failed",
            )
        })?;
        state.agent_api.revoke(
            id,
            previous.general_enabled == Some(true) && next.general_enabled != Some(true),
            revoke,
        );
        session.external_access.clone_from(next);
        if let Ok(manager) = state.manager.lock() {
            for worker in &session.workers {
                if let Some(handle) = manager.handle(&worker.worker_id) {
                    if let Err(error) = handle
                        .update_external_reply_guidance(guidance(next, state.agent_api.enabled()))
                    {
                        state
                            .runtime_log
                            .record("external_guidance_update_failed", json!({"reason": error}));
                    }
                }
            }
        } else {
            state.runtime_log.record(
                "external_guidance_update_failed",
                json!({"reason": "worker_manager_poisoned"}),
            );
        }
    }
    let old = if revoke { bindings.remove(id) } else { None };
    let listening = bindings
        .get_mut(id)
        .is_some_and(|b| b.epoch == epoch && b.running());
    project_input(state, session, listening);
    Ok(old)
}

fn token(prefix: &str) -> Result<String, &'static str> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "feishu_token_unavailable")?;
    let mut token = prefix.to_string();
    for byte in bytes {
        write!(token, "{byte:02x}").expect("write to String");
    }
    Ok(token)
}

fn result_scope(app_id: &str, user_open_id: &str) -> String {
    use ring::digest::{digest, SHA256};
    digest(&SHA256, format!("{}:{}", app_id, user_open_id).as_bytes())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `running` counts every other managed gateway. The limit applies to
/// concurrent child processes, not to saved bindings.
fn gateway_capacity_exhausted(running: usize) -> bool {
    running >= MAX_GATEWAYS
}

async fn activate(
    state: &AppState,
    id: &str,
    port: u16,
    epoch: u64,
    profile: &str,
    app_id: &str,
) -> Result<(), &'static str> {
    {
        let mut bindings = state
            .external_access
            .bindings
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        if bindings.get_mut(id).is_some_and(Binding::running) {
            return Ok(());
        }
        // This Agent's own slot is reusable; every other binding counts.
        bindings.remove(id);
        if gateway_capacity_exhausted(bindings.len()) {
            return Err("feishu_gateway_limit");
        }
    }
    let identity = feishu_process::resolve(profile).await?;
    if identity.app_id != app_id {
        return Err("feishu_profile_mismatch");
    }
    let result_scope = result_scope(app_id, &identity.user_open_id);
    if state
        .external_access
        .bindings
        .lock()
        .map_err(|_| "external_access_unavailable")?
        .values()
        .any(|b| b.app_id == identity.app_id)
    {
        return Err("feishu_app_in_use");
    }
    let token = token(TOKEN_PREFIX)?;
    let gateway = feishu_process::start(&identity, port, id, &token).await?;
    let live_epoch = state
        .mem_epoch
        .read()
        .map_err(|_| "external_access_unavailable")?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let session = sessions.get_mut(id).ok_or("external_access_conflict")?;
    if *live_epoch != epoch
        || session.external_access.feishu_profile.as_deref() != Some(profile)
        || session.external_access.feishu_app_id.as_deref() != Some(app_id)
    {
        return Err("external_access_conflict");
    }
    state
        .external_access
        .bindings
        .lock()
        .map_err(|_| "external_access_unavailable")?
        .insert(
            id.to_owned(),
            Binding {
                token,
                app_id: identity.app_id,
                epoch,
                result_scope,
                profile: profile.to_owned(),
                gateway: Some(gateway),
                started_at: Instant::now(),
                restart_attempts: 0,
                retry_at: None,
                failure: None,
            },
        );
    project_input(state, session, true);
    Ok(())
}

pub(super) async fn put(
    State((state, port)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    Json(update): Json<Update>,
) -> Response {
    if !authorized(&state, &auth, &headers, peer) {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    if update.feishu_profile.as_ref().is_some_and(|p| {
        p.is_empty() || p.len() > 128 || p.trim() != p || p.chars().any(char::is_control)
    }) {
        return error((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_invalid"));
    }
    let Ok(_update) = state.external_access.update.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let epoch = update.mem_epoch;
    let (profiles, discovery_error) = match feishu_process::profiles().await {
        Ok(profiles) => (profiles, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    let old_app = match state.sessions.lock() {
        Ok(sessions) => match sessions.get(&id) {
            Some(session) => session.external_access.feishu_app_id.clone(),
            None => return error(NOT_FOUND),
        },
        Err(_) => return error(UNAVAILABLE),
    };
    let (feishu_profile, feishu_app_id) = match update.feishu_profile {
        None => (None, None),
        Some(name)
            if update.previous.feishu_profile.as_ref() == Some(&name) && old_app.is_some() =>
        {
            (Some(name), old_app.clone())
        }
        Some(name) => {
            if let Some(failure) = discovery_error {
                return error((StatusCode::SERVICE_UNAVAILABLE, failure));
            }
            let mut matches = profiles.iter().filter(|p| p.name == name).peekable();
            let mut by_app = profiles.iter().filter(|p| p.app_id == name);
            let (first, ambiguous) = if matches.peek().is_some() {
                (matches.next(), matches.next().is_some())
            } else {
                (by_app.next(), by_app.next().is_some())
            };
            if ambiguous {
                return error((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_ambiguous"));
            }
            let Some(profile) = first else {
                return error((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_not_found"));
            };
            (Some(profile.name.clone()), Some(profile.app_id.clone()))
        }
    };
    let next = ExternalAccessSettings {
        general_enabled: update.general_enabled,
        feishu_profile,
        feishu_app_id,
    };
    let worker = state.clone();
    let key = id.clone();
    let candidate = next.clone();
    match tokio::task::spawn_blocking(move || {
        persist(
            &worker,
            &key,
            epoch,
            &update.previous,
            old_app.as_deref(),
            &candidate,
        )
    })
    .await
    {
        Ok(Ok(Some(mut old))) => {
            if let Some(gateway) = &mut old.gateway {
                gateway.stop().await;
            }
        }
        Ok(Ok(None)) => {}
        Ok(Err(failure)) => return error(failure),
        Err(_) => return error(UNAVAILABLE),
    }
    let activation_error =
        if let (Some(profile), Some(app_id)) = (next.feishu_profile, next.feishu_app_id) {
            activate(&state, &id, port, epoch, &profile, &app_id)
                .await
                .err()
        } else {
            None
        };
    projection(
        &state,
        &id,
        epoch,
        profiles,
        activation_error.or(discovery_error),
    )
}

// The initial restored MEM only. Refreshes, other tabs and later MEM switches
// must not produce another prompt or authorize a different saved binding.
struct Recovery {
    overflow: bool,
    pending: HashMap<String, ExternalAccessSettings>,
    ticket: Option<String>,
}

pub(super) fn prepare_recovery(state: &AppState) {
    let Ok(sessions) = state.sessions.lock() else {
        return;
    };
    let mut overflow = false;
    let mut pending = HashMap::new();
    for (id, session) in sessions.iter() {
        let settings = &session.external_access;
        if settings.feishu_profile.is_none()
            && !general_enabled(settings, state.agent_api.enabled())
        {
            continue;
        }
        if pending.len() >= 4096 {
            overflow = true;
            break;
        }
        pending.insert(id.clone(), settings.clone());
    }
    if let Ok(mut recovery) = state.external_access.recovery.lock() {
        *recovery = Some(Recovery {
            overflow,
            pending,
            ticket: None,
        });
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum RecoveryRequest {
    Claim {},
    Start {
        ticket: String,
        mem_epoch: u64,
        session_id: String,
    },
}

fn claim_recovery(state: &AppState) -> Result<serde_json::Value, Failure> {
    let epoch = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let mut recovery = state
        .external_access
        .recovery
        .lock()
        .map_err(|_| UNAVAILABLE)?;
    let Some(plan) = recovery.as_mut().filter(|p| p.ticket.is_none()) else {
        return Ok(json!({"items":[]}));
    };
    if plan.overflow {
        *recovery = None;
        return Ok(json!({"items":[], "overflow":true}));
    }
    let bindings = state
        .external_access
        .bindings
        .lock()
        .map_err(|_| UNAVAILABLE)?;
    let mut items = Vec::new();
    let ticket = token("recovery-").map_err(|_| UNAVAILABLE)?;
    plan.pending.retain(|id, settings| {
        let Some(session) = sessions.get(id).filter(|s| &s.external_access == settings) else {
            return false;
        };
        let general = general_enabled(settings, state.agent_api.enabled());
        let feishu = settings.feishu_profile.is_some()
            && settings.feishu_app_id.is_some()
            && !bindings.contains_key(id);
        if feishu || general {
            items.push(json!({
                "session_id": id, "display_name": session.display_name,
                "general": general, "feishu": feishu,
            }));
        }
        feishu
    });
    drop(bindings);
    drop(sessions);
    items.sort_by(|a, b| a["display_name"].as_str().cmp(&b["display_name"].as_str()));
    plan.ticket = Some(ticket.clone());
    Ok(json!({"items":items,"ticket":ticket,"mem_epoch":*epoch,"limit":MAX_GATEWAYS}))
}

fn take_recovery(
    state: &AppState,
    id: &str,
    epoch: u64,
    ticket: &str,
) -> Result<(String, String), Failure> {
    let live = state.mem_epoch.read().map_err(|_| UNAVAILABLE)?;
    if *live != epoch {
        return Err(CONFLICT);
    }
    let sessions = state.sessions.lock().map_err(|_| UNAVAILABLE)?;
    let session = sessions.get(id).ok_or(NOT_FOUND)?;
    let mut recovery = state
        .external_access
        .recovery
        .lock()
        .map_err(|_| UNAVAILABLE)?;
    let settings = recovery
        .as_mut()
        .filter(|p| p.ticket.as_deref() == Some(ticket))
        .and_then(|p| p.pending.remove(id))
        .ok_or(CONFLICT)?;
    if session.external_access != settings {
        return Err(CONFLICT);
    }
    settings
        .feishu_profile
        .zip(settings.feishu_app_id)
        .ok_or(CONFLICT)
}

pub(super) async fn recover(
    State((state, port)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(request): Json<RecoveryRequest>,
) -> Response {
    if !headers.contains_key(axum::http::header::ORIGIN)
        || !authorized(&state, &AuthQuery { token: None }, &headers, peer)
    {
        return error((StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return error(CONFLICT);
    }
    let RecoveryRequest::Start {
        ticket,
        mem_epoch,
        session_id,
    } = request
    else {
        return match claim_recovery(&state) {
            Ok(body) => ([("cache-control", "no-store")], Json(body)).into_response(),
            Err(e) => error(e),
        };
    };
    let Ok(_update) = state.external_access.update.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let (profile, app_id) = match take_recovery(&state, &session_id, mem_epoch, &ticket) {
        Ok(pair) => pair,
        Err(e) => return error(e),
    };
    match activate(&state, &session_id, port, mem_epoch, &profile, &app_id).await {
        Ok(()) => Json(json!({"feishu_running":true})).into_response(),
        Err(reason) => error((StatusCode::SERVICE_UNAVAILABLE, reason)),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/external_access_tests.rs"]
mod tests;
