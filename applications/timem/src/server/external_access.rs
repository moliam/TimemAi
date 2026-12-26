//! Host-owned external access settings and managed Feishu bindings.
use super::{
    authorized_api_request, current_session_store, feishu_process, host_is_loopback,
    stored_session_from_web_session_with_store, AppState, AuthQuery,
};
use agent_core::session_store::{ExternalAccessSettings, FeishuBinding};
use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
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

/// Key of one managed gateway: the Agent and the local profile it serves.
/// Several bindings of one Agent coexist; one profile serves one Agent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    session: String,
    profile: String,
}

impl Key {
    fn new(session: &str, profile: &str) -> Self {
        Self {
            session: session.to_owned(),
            profile: profile.to_owned(),
        }
    }
}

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
    /// Authoritative: asks the child whether it is still alive.
    fn running(&mut self) -> bool {
        self.gateway
            .as_mut()
            .is_some_and(feishu_process::Gateway::is_running)
    }

    /// Whether this binding currently holds its App ID: a running child, or a
    /// child that exited and is being restarted. A binding that only records
    /// why it could not start holds nothing, so the same App ID may be bound
    /// elsewhere (or re-saved here).
    fn claims_app_id(&self) -> bool {
        self.listening() || self.retry_at.is_some()
    }

    /// Whether this binding owns a child. The Host tick reaps exited children,
    /// so a `true` here may lag an exit by at most one tick; admission and
    /// authorization use `running()` instead.
    fn listening(&self) -> bool {
        self.gateway.is_some()
    }

    /// Plan the next restart attempt. Returns `false` when the budget is
    /// spent: the caller then moves the binding out of the hot table into the
    /// bounded failure record.
    fn schedule_retry(&mut self, now: Instant, reason: &'static str) -> bool {
        self.retry_at = RESTART_DELAYS
            .get(self.restart_attempts)
            .map(|delay| now + *delay);
        self.failure = Some(reason);
        self.retry_at.is_some()
    }
}

/// Why a saved binding has no listener. Kept apart from the hot table: the
/// tick and authorization never scan it, and it holds no token authority.
#[derive(Debug, Clone)]
struct FailureRecord {
    epoch: u64,
    reason: &'static str,
    recorded_at: Instant,
}

/// Bound on recorded failures Host-wide, the same order as the recovery plan.
/// When full, the oldest record is dropped for the new one so the map never
/// grows; the projection then shows that binding as not running without a
/// specific reason.
const MAX_RECORDED_FAILURES: usize = 4096;

#[derive(Default)]
pub(super) struct Runtime {
    /// Live bindings only: a child or a scheduled retry. Authorization, the
    /// tick and admission read this table and nothing else.
    bindings: Mutex<HashMap<Key, Binding>>,
    /// Saved bindings without a listener and without retry budget.
    failures: Mutex<HashMap<Key, FailureRecord>>,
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
        if let Ok(mut failures) = self.failures.lock() {
            failures.clear();
        }
    }

    pub(super) fn remove(&self, id: &str) {
        if let Ok(mut recovery) = self.recovery.lock() {
            if let Some(plan) = recovery.as_mut() {
                plan.pending.retain(|key, _| key.session != id);
            }
        }
        if let Ok(mut bindings) = self.bindings.lock() {
            bindings.retain(|key, _| key.session != id);
        }
        if let Ok(mut failures) = self.failures.lock() {
            failures.retain(|key, _| key.session != id);
        }
    }

    /// Record why `key` has no listener. Never grants anything; bounded.
    fn record_failure(&self, key: Key, record: FailureRecord) {
        let Ok(mut failures) = self.failures.lock() else {
            return;
        };
        if !failures.contains_key(&key) && failures.len() >= MAX_RECORDED_FAILURES {
            // Keep the map bounded: the oldest record makes room.
            if let Some(oldest) = failures
                .iter()
                .min_by_key(|(_, r)| r.recorded_at)
                .map(|(k, _)| k.clone())
            {
                failures.remove(&oldest);
            }
        }
        failures.insert(key, record);
    }

    fn forget_failure(&self, key: &Key) {
        if let Ok(mut failures) = self.failures.lock() {
            failures.remove(key);
        }
    }

    fn failure_reason(&self, key: &Key, epoch: u64) -> Option<&'static str> {
        self.failures
            .lock()
            .ok()
            .and_then(|map| map.get(key).filter(|r| r.epoch == epoch).map(|r| r.reason))
    }

    /// Whether this binding is live (child or retry) or has a recorded
    /// failure, i.e. the recovery list must not offer it again.
    fn known(&self, key: &Key) -> bool {
        let live = self
            .bindings
            .lock()
            .ok()
            .is_some_and(|map| map.contains_key(key));
        live || self
            .failures
            .lock()
            .ok()
            .is_some_and(|map| map.contains_key(key))
    }

    /// Move a binding whose retry budget is spent out of the hot table.
    fn retire(&self, key: &Key, reason: &'static str) {
        let Ok(mut bindings) = self.bindings.lock() else {
            return;
        };
        let Some(mut binding) = bindings.remove(key) else {
            return;
        };
        // A child that is still alive is not retired; it keeps its entry.
        if binding.running() {
            bindings.insert(key.clone(), binding);
            return;
        }
        drop(bindings);
        self.record_failure(
            key.clone(),
            FailureRecord {
                epoch: binding.epoch,
                reason,
                recorded_at: Instant::now(),
            },
        );
    }

    /// The gateway of one binding of an Agent, when it is running under this
    /// MEM epoch.
    pub(super) fn running_binding(&self, id: &str, profile: &str, epoch: u64) -> bool {
        self.bindings.lock().ok().is_some_and(|mut map| {
            map.get_mut(&Key::new(id, profile))
                .is_some_and(|b| b.epoch == epoch && b.running())
        })
    }

    /// The failure code of one binding of an Agent under this epoch: a
    /// pending retry from the hot table, else the recorded failure.
    pub(super) fn binding_failure(
        &self,
        id: &str,
        profile: &str,
        epoch: u64,
    ) -> Option<&'static str> {
        let key = Key::new(id, profile);
        let live = self.bindings.lock().ok().and_then(|map| {
            map.get(&key).filter(|b| b.epoch == epoch).and_then(|b| {
                b.retry_at
                    .is_some()
                    .then_some("feishu_gateway_reconnecting")
            })
        });
        live.or_else(|| self.failure_reason(&key, epoch))
    }

    // A gateway token names exactly one binding: the caller passes the Agent
    // from the URL, so a token issued for another Agent never matches.
    fn with_token<T>(
        &self,
        id: &str,
        token: &str,
        epoch: u64,
        f: impl FnOnce(&Binding) -> T,
    ) -> Option<T> {
        let mut map = self.bindings.lock().ok()?;
        let (_, binding) = map.iter_mut().find(|(key, binding)| {
            key.session == id && binding.epoch == epoch && binding.token == token
        })?;
        binding.running().then(|| f(binding))
    }

    pub(super) fn allows(&self, id: &str, token: &str, epoch: u64) -> bool {
        self.with_token(id, token, epoch, |_| ()).is_some()
    }

    pub(super) fn result_scope(&self, id: &str, token: &str, epoch: u64) -> Option<String> {
        self.with_token(id, token, epoch, |b| b.result_scope.clone())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    mem_epoch: u64,
    /// Three states: absent (keep the saved flag), `null` (inherit the
    /// Host default, written as `None`), or `true`/`false` (explicit).
    #[serde(default, deserialize_with = "present_option_bool")]
    general_enabled: Option<Option<bool>>,
    /// Legacy single-binding field: present (possibly `null`) when a legacy
    /// client describes the whole binding list with it. A multi-binding
    /// client omits the field entirely.
    #[serde(default, deserialize_with = "present_option")]
    feishu_profile: Option<Option<String>>,
    /// Multi-binding field: the complete list, order preserved. A client that
    /// sends it must not send `feishu_profile`.
    #[serde(default)]
    feishu_profiles: Option<Vec<String>>,
    previous: Previous,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    general_enabled: Option<bool>,
    feishu_profile: Option<String>,
    /// Present when the client knows the multi-binding shape; its absence
    /// marks a legacy client whose picture of the settings is incomplete.
    #[serde(default)]
    feishu_profiles: Option<Vec<String>>,
}

/// Deserialize `null` and a missing field differently: `Some(None)` when the
/// key is present with a null value, `None` when the key is absent.
fn present_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Same three states for `general_enabled`: absent, `null`, or a bool.
fn present_option_bool<'de, D>(deserializer: D) -> Result<Option<Option<bool>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<bool>::deserialize(deserializer).map(Some)
}

impl Previous {
    fn legacy(&self) -> bool {
        self.feishu_profiles.is_none()
    }

    /// The binding list the client believes is saved.
    fn profiles(&self) -> Vec<String> {
        match &self.feishu_profiles {
            Some(list) => list.clone(),
            None => self.feishu_profile.iter().cloned().collect(),
        }
    }
}

/// The binding list an update asks to save, or `None` when it changes only
/// `general_enabled` and leaves the bindings alone.
enum Requested {
    Unchanged,
    List(Vec<String>),
}

impl Update {
    fn requested(&self) -> Result<Requested, Failure> {
        match (&self.feishu_profiles, &self.feishu_profile) {
            (Some(_), Some(_)) => {
                Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_bindings_invalid"))
            }
            (Some(list), None) => Ok(Requested::List(list.clone())),
            (None, Some(_)) if !self.previous.legacy() => {
                // A client that saw several bindings must send the list, not
                // the legacy single field that would drop the others.
                Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_bindings_invalid"))
            }
            // Legacy shape: the single field is the whole list (null = none).
            (None, Some(Some(single))) => Ok(Requested::List(vec![single.clone()])),
            (None, Some(None)) => Ok(Requested::List(Vec::new())),
            (None, None) => Ok(Requested::Unchanged),
        }
    }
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
    discovery_error: Option<&'static str>,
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
    let general = general_enabled(&session.external_access, state.agent_api.enabled());
    // Per-binding status comes from the Host's own binding table under this
    // epoch; the gateway child is the only proof of "running". A binding the
    // table knows nothing about (restored, not yet activated) has no error
    // unless the CLI could not even be asked.
    let bindings: Vec<Value> = session
        .external_access
        .feishu_bindings()
        .iter()
        .map(|binding| {
            let running = state
                .external_access
                .running_binding(id, &binding.profile, *epoch);
            let failure = state
                .external_access
                .binding_failure(id, &binding.profile, *epoch)
                .or(if running { None } else { discovery_error });
            json!({
                "profile": binding.profile,
                "app_id": binding.app_id,
                "running": running,
                "error": failure,
            })
        })
        .collect();
    // Legacy single-value fields describe the first binding (the one named by
    // `feishu_profile`) so an older client still shows a truthful status for
    // the binding it knows about; multi-binding clients read `feishu_bindings`.
    let primary = bindings.first().cloned();
    Json(json!({
        "api_path": general.then_some("/api/agent/v1"),
        "agent_id": general.then_some(id),
        "auth_mode": general.then_some(if state.public_access { "webui_token" } else { "loopback" }),
        "scoped": general.then_some(session.external_access.general_enabled == Some(true)),
        "mem_epoch": *epoch,
        "api_available": state.agent_api.enabled(),
        "general_enabled": session.external_access.general_enabled,
        "feishu_profile": session.external_access.feishu_profile,
        "feishu_running": primary.as_ref().is_some_and(|b| b["running"] == Value::Bool(true)),
        "feishu_bindings": bindings,
        "profiles": profiles,
        "feishu_error": primary.as_ref().and_then(|b| b["error"].as_str()),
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
    let mut changed: Vec<String> = Vec::new();
    let mut retired: Vec<(Key, &'static str)> = Vec::new();
    for (key, binding) in bindings.iter_mut() {
        if binding.gateway.is_some() && !binding.running() {
            binding.gateway.take();
            if now.duration_since(binding.started_at) >= STABLE_UPTIME {
                binding.restart_attempts = 0;
            }
            if !binding.schedule_retry(now, "feishu_gateway_exited") {
                retired.push((key.clone(), "feishu_gateway_exited"));
            }
            changed.push(key.session.clone());
        }
    }
    for (key, reason) in retired {
        state.external_access.retire(&key, reason);
    }
    // Recompute per Agent from what is still listening: another binding of the
    // same Agent, or its General API, keeps it accepting external input.
    let epoch = match state.mem_epoch.read() {
        Ok(epoch) => *epoch,
        Err(_) => return,
    };
    for id in changed {
        if let Some(session) = sessions.get_mut(&id) {
            // Only this Agent's own children under the live epoch count.
            let listening = bindings
                .iter()
                .any(|(key, b)| key.session == id && b.epoch == epoch && b.listening());
            project_input(state, session, listening);
        }
    }
    let Some((key, binding)) = bindings
        .iter_mut()
        .filter(|(_, binding)| binding.retry_at.is_some_and(|at| at <= now))
        .min_by_key(|(_, binding)| binding.retry_at)
        .map(|(key, binding)| (key.clone(), binding))
    else {
        return;
    };
    let Ok(update) = Arc::clone(&state.external_access.update).try_lock_owned() else {
        return;
    };
    let (epoch, profile, app_id, token, scope) = (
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
        let result =
            restart_gateway(&state, &key, port, epoch, &profile, &app_id, &token, &scope).await;
        // A started child that cannot be adopted is dropped (which kills its
        // process group), never left running under a stale binding.
        match result {
            Ok((key, gateway)) => {
                let _ = adopt_restarted_gateway(&state, &key, epoch, &token, gateway);
            }
            Err(reason) => record_restart_failure(&state, &key, epoch, &token, reason),
        }
    });
}

/// Put a freshly started gateway back under its binding. When the binding no
/// longer exists under this epoch with this token the gateway is dropped on
/// return, which kills its process group. Returns whether it was adopted.
fn adopt_restarted_gateway(
    state: &AppState,
    key: &Key,
    epoch: u64,
    token: &str,
    gateway: feishu_process::Gateway,
) -> bool {
    let Ok(live_epoch) = state.mem_epoch.read() else {
        return false;
    };
    if *live_epoch != epoch {
        return false;
    }
    let Ok(mut sessions) = state.sessions.lock() else {
        return false;
    };
    let Some(session) = sessions.get_mut(&key.session) else {
        return false;
    };
    let Ok(mut bindings) = state.external_access.bindings.lock() else {
        return false;
    };
    let Some(binding) = bindings
        .get_mut(key)
        .filter(|binding| binding.epoch == epoch && binding.token == token)
    else {
        return false;
    };
    binding.gateway = Some(gateway);
    binding.started_at = Instant::now();
    binding.retry_at = None;
    binding.failure = None;
    project_input(state, session, true);
    true
}

fn record_restart_failure(
    state: &AppState,
    key: &Key,
    epoch: u64,
    token: &str,
    reason: &'static str,
) {
    let Ok(mut bindings) = state.external_access.bindings.lock() else {
        return;
    };
    let Some(binding) = bindings
        .get_mut(key)
        .filter(|binding| binding.epoch == epoch && binding.token == token)
    else {
        return;
    };
    let now = Instant::now();
    if !binding.schedule_retry(now, reason) {
        drop(bindings);
        state.external_access.retire(key, reason);
        // The Agent may still have another listener or its General API;
        // recompute from its own bindings under the live epoch.
        let Ok(epoch) = state.mem_epoch.read() else {
            return;
        };
        let listening = state
            .external_access
            .bindings
            .lock()
            .ok()
            .is_some_and(|map| {
                map.iter()
                    .any(|(k, b)| k.session == key.session && b.epoch == *epoch && b.listening())
            });
        if let Ok(mut sessions) = state.sessions.lock() {
            if let Some(session) = sessions.get_mut(&key.session) {
                project_input(state, session, listening);
            }
        }
    }
}

/// Resolve the profile again and start one gateway for `key`. Every binding
/// invariant is re-checked after the await: the identity must still match the
/// saved App ID and scope, the App ID must be free (or ours), the Host must
/// still have capacity, the epoch must be live and the saved settings must
/// still name this profile. A failure returns the reason; the caller owns any
/// partially started child through the returned `Gateway`.
#[allow(clippy::too_many_arguments)]
async fn restart_gateway(
    state: &AppState,
    key: &Key,
    port: u16,
    epoch: u64,
    profile: &str,
    app_id: &str,
    token: &str,
    scope: &str,
) -> Result<(Key, feishu_process::Gateway), &'static str> {
    let identity = feishu_process::resolve(profile).await?;
    if identity.app_id != app_id || result_scope(app_id, &identity.user_open_id) != scope {
        return Err("feishu_profile_mismatch");
    }
    // Capacity and uniqueness are decided again now, not when the retry was
    // scheduled: other Agents may have started in the meantime.
    {
        let bindings = state
            .external_access
            .bindings
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        if let Some(reason) = admission_failure(&bindings, key, app_id) {
            return Err(reason);
        }
    }
    let gateway = feishu_process::start(&identity, port, &key.session, token).await?;
    // Same lock order as every other binding update: sessions, then bindings.
    let live_epoch = state
        .mem_epoch
        .read()
        .map_err(|_| "external_access_unavailable")?;
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let bindings = state
        .external_access
        .bindings
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let failure = if *live_epoch != epoch {
        Some("external_access_conflict")
    } else {
        sessions
            .get(&key.session)
            .filter(|session| {
                session
                    .external_access
                    .feishu_binding(&key.profile)
                    .and_then(|b| b.app_id)
                    .as_deref()
                    == Some(app_id)
            })
            .map_or(Some("external_access_conflict"), |_| {
                admission_failure(&bindings, key, app_id)
            })
    };
    match failure {
        Some(reason) => {
            drop(gateway);
            Err(reason)
        }
        None => Ok((key.clone(), gateway)),
    }
}

pub(super) fn guidance(
    settings: &ExternalAccessSettings,
    inherited_enabled: bool,
) -> agent_core::ExternalReplyGuidance {
    agent_core::ExternalReplyGuidance {
        external: general_enabled(settings, inherited_enabled),
        feishu: settings.feishu_binding_count() > 0,
    }
}

/// Compare the saved bindings with what the client saw. Returns the saved
/// App ID of the first binding when the client's picture matches, so the
/// caller can pass it to `activate`.
/// The General API flag a PUT asks for: `None` keeps the saved one, `Some(x)`
/// writes `x` (and `Some(None)` means inherit the Host default).
fn requested_general_flag(
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> Option<bool> {
    general_enabled.unwrap_or(saved.general_enabled)
}

/// Settings for a PUT that leaves the binding list alone: only the General
/// API flag may change, and it must change even though nothing else does.
fn unchanged_settings(
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: requested_general_flag(saved, general_enabled),
        ..saved.clone()
    }
}

/// Settings for a PUT that names the whole list with resolved App IDs.
fn list_settings(
    resolved: Vec<(String, String)>,
    saved: &ExternalAccessSettings,
    general_enabled: Option<Option<bool>>,
) -> Result<ExternalAccessSettings, Failure> {
    match ExternalAccessSettings::from_feishu_bindings(resolved.into_iter().map(
        |(profile, app_id)| FeishuBinding {
            profile,
            app_id: Some(app_id),
        },
    )) {
        Ok(bindings) => Ok(ExternalAccessSettings {
            // Same rule as the list-untouched path: an omitted flag keeps
            // the saved one; an explicit value, including `null`, is written.
            general_enabled: requested_general_flag(saved, general_enabled),
            ..bindings
        }),
        Err("feishu_bindings_limit") => {
            Err((StatusCode::PAYLOAD_TOO_LARGE, "feishu_bindings_limit"))
        }
        Err(_) => Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_invalid")),
    }
}

fn saved_matches(session: &super::WebSession, previous: &Previous) -> Result<(), Failure> {
    let saved = &session.external_access;
    if saved.general_enabled != previous.general_enabled {
        return Err(CONFLICT);
    }
    // A legacy client saw one binding; it may still save when exactly that
    // one is saved and nothing else. More than one saved binding means a
    // legacy client's picture is incomplete: it must not overwrite them.
    if previous.legacy() {
        return if previous.feishu_profile == saved.feishu_profile
            && saved.feishu_bindings.is_empty()
        {
            Ok(())
        } else {
            Err(CONFLICT)
        };
    }
    let seen = previous.profiles();
    let actual: Vec<String> = saved
        .feishu_bindings()
        .into_iter()
        .map(|b| b.profile)
        .collect();
    if seen == actual {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

/// Bindings whose gateway must be revoked: every profile the update removed,
/// and every kept profile whose App ID changed (a different bot behind the
/// same local profile name). A kept binding whose App ID is unchanged keeps
/// its running gateway and its token.
fn revoked_profiles(saved: &ExternalAccessSettings, next: &ExternalAccessSettings) -> Vec<String> {
    saved
        .feishu_bindings()
        .into_iter()
        .filter(|old| next.feishu_binding(&old.profile).as_ref() != Some(old))
        .map(|old| old.profile)
        .collect()
}

/// Persist `next` under the Web command lock order. Every binding the update
/// removes or re-identifies is revoked; the others keep running. Returns the
/// revoked gateways so the caller can stop them outside the lock.
/// Persist `next` and revoke what it removes. Returns the gateways to stop
/// and the request keys the worker must forget; the caller does both after
/// every lock here is released.
fn persist(
    state: &AppState,
    id: &str,
    epoch: u64,
    previous: &Previous,
    next: &ExternalAccessSettings,
) -> Result<(Vec<Binding>, Vec<(String, String)>), Failure> {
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
    saved_matches(session, previous)?;
    let revoke_all_feishu = next.feishu_binding_count() == 0;
    let revoke_general =
        previous.general_enabled == Some(true) && next.general_enabled != Some(true);
    let mut bindings = state
        .external_access
        .bindings
        .lock()
        .map_err(|_| UNAVAILABLE)?;
    let saved_before = session.external_access.clone();
    let mut released = Vec::new();
    if &session.external_access != next {
        let mut stored = stored_session_from_web_session_with_store(&store, session);
        stored.external_access.clone_from(next);
        store.upsert_session(&stored).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "external_access_save_failed",
            )
        })?;
        // Scoped requests of a revoked binding lose their permit with the
        // binding itself; the general API and every other binding are
        // untouched unless they are the ones being changed.
        released.extend(
            state
                .agent_api
                .revoke(id, revoke_general, revoke_all_feishu),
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
    // Compare against the saved settings captured before the clone above.
    let revoked: Vec<Binding> = revoked_profiles(&saved_before, next)
        .into_iter()
        .filter_map(|profile| {
            let key = Key::new(id, &profile);
            state.external_access.forget_failure(&key);
            bindings.remove(&key)
        })
        .collect();
    if !revoked.is_empty() {
        // Only requests of the revoked bindings go; `revoke` above is
        // all-or-nothing per channel, so drop the per-binding ones precisely.
        released.extend(state.agent_api.revoke_bindings(
            id,
            &revoked.iter().map(|b| b.token.as_str()).collect::<Vec<_>>(),
        ));
    }
    // Only this Agent's own children count; another Agent's listener never
    // makes this one accept external input.
    let listening = bindings
        .iter()
        .any(|(key, b)| key.session == id && b.epoch == epoch && b.listening());
    project_input(state, session, listening);
    released.sort();
    released.dedup();
    Ok((revoked, released))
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

/// Why `binding` (under `other`) blocks a new gateway for `key` with the same
/// App ID: `None` when it does not. The same key replaces itself; a binding
/// that only records a start failure holds nothing; a binding with the same
/// App ID under another profile of the same Agent is a duplicate identity, and
/// under another Agent the App ID is in use.
fn identity_conflict(
    other: &Key,
    binding: &Binding,
    key: &Key,
    app_id: &str,
) -> Option<&'static str> {
    if other == key || !binding.claims_app_id() || binding.app_id != app_id {
        return None;
    }
    Some(if other.session == key.session {
        "feishu_duplicate_binding"
    } else {
        "feishu_app_in_use"
    })
}

/// Decide whether a gateway for `key` with App ID `app_id` may start now.
/// Another binding of the same Agent with the same App ID is a duplicate
/// identity; a binding of another Agent with the same App ID is in use; a
/// full Host is out of capacity. A stopped binding under the same key is
/// reusable and does not count.
fn admission_failure(
    bindings: &HashMap<Key, Binding>,
    key: &Key,
    app_id: &str,
) -> Option<&'static str> {
    for (other, binding) in bindings {
        if let Some(reason) = identity_conflict(other, binding, key, app_id) {
            return Some(reason);
        }
    }
    gateway_capacity_exhausted(bindings.values().filter(|b| b.listening()).count())
        .then_some("feishu_gateway_limit")
}

/// Start (or restart) one binding's gateway and adopt it. Everything that
/// can change while the CLI answers is checked again afterwards: epoch, the
/// saved settings still naming this profile with this App ID, Host capacity
/// and App ID uniqueness. A child that fails adoption is dropped, which
/// kills its process group.
async fn activate(
    state: &AppState,
    id: &str,
    port: u16,
    epoch: u64,
    profile: &str,
    app_id: &str,
) -> Result<(), &'static str> {
    let key = Key::new(id, profile);
    {
        let mut bindings = state
            .external_access
            .bindings
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        if bindings
            .get(&key)
            .is_some_and(|b| b.epoch == epoch && b.listening())
        {
            return Ok(());
        }
        // A stale binding under this key (old epoch, stopped child) is replaced.
        bindings.remove(&key);
        if let Some(reason) = admission_failure(&bindings, &key, app_id) {
            return Err(reason);
        }
    }
    let identity = feishu_process::resolve(profile).await?;
    if identity.app_id != app_id {
        return Err("feishu_profile_mismatch");
    }
    let scope = result_scope(app_id, &identity.user_open_id);
    {
        let bindings = state
            .external_access
            .bindings
            .lock()
            .map_err(|_| "external_access_unavailable")?;
        if let Some(reason) = admission_failure(&bindings, &key, app_id) {
            return Err(reason);
        }
    }
    let token = token(TOKEN_PREFIX)?;
    let gateway = feishu_process::start(&identity, port, id, &token).await?;
    // Post-start verification under the same locks as adoption so nothing
    // between the check and the insert can change the answer.
    let live_epoch = state
        .mem_epoch
        .read()
        .map_err(|_| "external_access_unavailable")?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let mut bindings = state
        .external_access
        .bindings
        .lock()
        .map_err(|_| "external_access_unavailable")?;
    let session = sessions.get_mut(id).ok_or("external_access_conflict")?;
    // A stale epoch or a changed saved binding both mean the binding the
    // child was started for no longer exists; neither may adopt it.
    let still_saved = *live_epoch == epoch
        && session
            .external_access
            .feishu_binding(profile)
            .and_then(|b| b.app_id)
            .as_deref()
            == Some(app_id);
    let failure = if still_saved {
        admission_failure(&bindings, &key, app_id)
    } else {
        Some("external_access_conflict")
    };
    if let Some(reason) = failure {
        drop(gateway);
        return Err(reason);
    }
    bindings.insert(
        key.clone(),
        Binding {
            token,
            app_id: identity.app_id,
            epoch,
            result_scope: scope,
            profile: profile.to_owned(),
            gateway: Some(gateway),
            started_at: Instant::now(),
            restart_attempts: 0,
            retry_at: None,
            failure: None,
        },
    );
    state.external_access.forget_failure(&key);
    project_input(state, session, true);
    Ok(())
}

/// Validate every requested profile name and resolve each to the local
/// profile it names (by name, or by `cli_…` App ID when exactly one local
/// profile has it). Returns the resolved `(profile, app_id)` pairs in request
/// order, or the machine code that stopped it.
async fn resolve_requested(
    requested: &[String],
    previous: &Previous,
    saved_app_ids: &HashMap<String, String>,
) -> Result<Vec<(String, String)>, Failure> {
    for name in requested {
        if name.is_empty()
            || name.len() > 128
            || name.trim() != name
            || name.chars().any(char::is_control)
        {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_invalid"));
        }
    }
    // A kept binding keeps the App ID the Host verified for it: the client
    // saw it in `previous` and the saved settings still carry it. Discovery is
    // not consulted for it, so removing another binding works while the CLI is
    // down, and a local profile that was re-bound to a different application
    // does not silently change identity here; re-binding needs an explicit
    // re-add (uncheck, then check and save) or a probe.
    let seen = previous.profiles();
    let needs_discovery = requested
        .iter()
        .any(|name| !(seen.contains(name) && saved_app_ids.contains_key(name)));
    let (profiles, discovery_error) = if needs_discovery {
        match feishu_process::profiles().await {
            Ok(profiles) => (profiles, None),
            Err(failure) => (Vec::new(), Some(failure)),
        }
    } else {
        (Vec::new(), None)
    };
    let mut resolved = Vec::with_capacity(requested.len());
    for name in requested {
        if seen.contains(name) {
            if let Some(app_id) = saved_app_ids.get(name) {
                resolved.push((name.clone(), app_id.clone()));
                continue;
            }
            // The client kept it, but the Host has no verified App ID for it
            // (a saved row without one). Keeping a binding is not consent to
            // a newly discovered bot: it must be re-added explicitly.
            return Err((StatusCode::CONFLICT, "feishu_profile_unverified"));
        }
        if let Some(failure) = discovery_error {
            return Err((StatusCode::SERVICE_UNAVAILABLE, failure));
        }
        let mut matches = profiles.iter().filter(|p| p.name == *name);
        let mut by_app = profiles.iter().filter(|p| p.app_id == *name);
        let first = if let Some(matched) = matches.next() {
            if matches.next().is_some() {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_ambiguous"));
            }
            Some(matched)
        } else {
            let first = by_app.next();
            if first.is_some() && by_app.next().is_some() {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_ambiguous"));
            }
            first
        };
        let Some(profile) = first else {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "feishu_profile_not_found"));
        };
        // A saved profile that now resolves to another application changed
        // identity under its name: refuse rather than accept the new bot.
        if let Some(saved) = saved_app_ids.get(&profile.name) {
            if saved != &profile.app_id {
                return Err((StatusCode::CONFLICT, "feishu_profile_mismatch"));
            }
        }
        resolved.push((profile.name.clone(), profile.app_id.clone()));
    }
    Ok(resolved)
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
    let requested = match update.requested() {
        Ok(requested) => requested,
        Err(failure) => return error(failure),
    };
    let Ok(_update) = state.external_access.update.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let epoch = update.mem_epoch;
    let saved = match state.sessions.lock() {
        Ok(sessions) => match sessions.get(&id) {
            Some(session) => session.external_access.clone(),
            None => return error(NOT_FOUND),
        },
        Err(_) => return error(UNAVAILABLE),
    };
    let saved_app_ids: HashMap<String, String> = saved
        .feishu_bindings()
        .into_iter()
        .filter_map(|b| b.app_id.map(|app_id| (b.profile, app_id)))
        .collect();
    let next = match requested {
        // The Feishu list is untouched, but the General API flag in the same
        // PUT is still a change and must take effect.
        Requested::Unchanged => unchanged_settings(&saved, update.general_enabled),
        Requested::List(list) => {
            let resolved = match resolve_requested(&list, &update.previous, &saved_app_ids).await {
                Ok(resolved) => resolved,
                Err(failure) => return error(failure),
            };
            match list_settings(resolved, &saved, update.general_enabled) {
                Ok(next) => next,
                Err(failure) => return error(failure),
            }
        }
    };
    let worker = state.clone();
    let key = id.clone();
    let candidate = next.clone();
    let previous = update.previous;
    let (revoked, released) = match tokio::task::spawn_blocking(move || {
        persist(&worker, &key, epoch, &previous, &candidate)
    })
    .await
    {
        Ok(Ok(result)) => result,
        Ok(Err(failure)) => return error(failure),
        Err(_) => return error(UNAVAILABLE),
    };
    for mut binding in revoked {
        if let Some(gateway) = binding.gateway.as_mut() {
            gateway.stop().await;
        }
    }
    // Now that no lock is held: the owning worker forgets the closed keys so
    // they stop occupying the answerable list, and refuses to register the
    // same key again if its supplement was still queued for this turn (the
    // Host refuses any reply to it either way).
    release_external_reply_keys(&state, &id, &released);
    // Start every binding that is not running yet (new ones, and ones the
    // user re-saved to reconnect). A binding that cannot start records its
    // own failure code in the binding table; it never starts a child.
    for binding in next.feishu_bindings() {
        let Some(app_id) = binding.app_id else {
            continue;
        };
        if let Err(reason) = activate(&state, &id, port, epoch, &binding.profile, &app_id).await {
            record_activation_failure(&state, &id, epoch, &binding.profile, reason);
        }
    }
    let profiles = match feishu_process::profiles().await {
        Ok(profiles) => (profiles, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    projection(&state, &id, epoch, profiles.0, profiles.1)
}

/// Tell the worker that owns each closed request to forget its key. Only the
/// owner is told: another worker never holds this key, and a broadcast would
/// grow every worker's pending queue for nothing. Outside all locks; a
/// stopped worker has nothing to forget. Bounded per worker by the Core's
/// own key bound.
fn release_external_reply_keys(state: &AppState, id: &str, keys: &[(String, String)]) {
    if keys.is_empty() {
        return;
    }
    let live: Vec<String> = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(id)
                .map(|s| s.workers.iter().map(|w| w.worker_id.clone()).collect())
        })
        .unwrap_or_default();
    let mut per_worker: HashMap<String, Vec<String>> = HashMap::new();
    for (key, worker) in keys {
        if live.contains(worker) {
            per_worker
                .entry(worker.clone())
                .or_default()
                .push(key.clone());
        }
    }
    let Ok(manager) = state.manager.lock() else {
        return;
    };
    for (worker, keys) in per_worker {
        if let Some(handle) = manager.handle(&worker) {
            if let Err(error) = handle.release_external_reply_keys(keys) {
                state.runtime_log.record(
                    "external_reply_key_release_failed",
                    json!({"reason": error}),
                );
            }
        }
    }
}

/// Keep the reason a binding did not start so the projection can show it per
/// binding. The record lives outside the hot table: no child, no token, not
/// scanned by the tick or authorization, and it claims no App ID.
fn record_activation_failure(
    state: &AppState,
    id: &str,
    epoch: u64,
    profile: &str,
    reason: &'static str,
) {
    state.external_access.record_failure(
        Key::new(id, profile),
        FailureRecord {
            epoch,
            reason,
            recorded_at: Instant::now(),
        },
    );
}

// The initial restored MEM only. Refreshes, other tabs and later MEM switches
// must not produce another prompt or authorize a different saved binding.
struct Recovery {
    overflow: bool,
    pending: HashMap<Key, (String, Option<String>)>,
    ticket: Option<String>,
}

pub(super) fn prepare_recovery(state: &AppState) {
    let Ok(sessions) = state.sessions.lock() else {
        return;
    };
    let mut overflow = false;
    let mut pending = HashMap::new();
    for (id, session) in sessions.iter() {
        for binding in session.external_access.feishu_bindings() {
            if binding.app_id.is_none() {
                continue;
            }
            if pending.len() >= 4096 {
                overflow = true;
                break;
            }
            pending.insert(
                Key::new(id, &binding.profile),
                (binding.profile, binding.app_id),
            );
        }
        if overflow {
            break;
        }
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
        profile: String,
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
    // `known()` reads the binding and failure tables under their own locks;
    // this function must not hold either across the retain below.
    let mut items = Vec::new();
    let ticket = token("recovery-").map_err(|_| UNAVAILABLE)?;
    // Every Agent that has a Feishu row; General-only rows skip these.
    let mut agents_with_feishu: HashSet<String> = HashSet::new();
    plan.pending.retain(|key, (profile, app_id)| {
        let Some(session) = sessions.get(&key.session).filter(|s| {
            s.external_access
                .feishu_binding(profile)
                .as_ref()
                .and_then(|b| b.app_id.as_ref())
                == app_id.as_ref()
        }) else {
            return false;
        };
        // A binding that is running, retrying or has reported a start failure
        // is not offered again; one the Host knows nothing about is.
        if state.external_access.known(key) {
            return false;
        }
        // The row carries this Agent's General API state truthfully, so an
        // Agent with both a bot and the API shows both flags on its bot row.
        items.push(json!({
            "session_id": key.session, "display_name": session.display_name,
            "profile": profile, "feishu": true,
            "general": general_enabled(&session.external_access, state.agent_api.enabled()),
        }));
        agents_with_feishu.insert(key.session.clone());
        true
    });
    // Agents whose General API is already on and that have no Feishu row need
    // no action; they are listed read-only so the user sees why the dialog
    // appeared. Bounded like the plan: the response never grows past the
    // recovery cap however many Agents exist.
    for (id, session) in sessions.iter() {
        if items.len() >= 4096 {
            break;
        }
        if !agents_with_feishu.contains(id)
            && general_enabled(&session.external_access, state.agent_api.enabled())
        {
            items.push(json!({
                "session_id": id, "display_name": session.display_name,
                "profile": null, "feishu": false, "general": true,
            }));
        }
    }
    drop(sessions);
    items.sort_by(|a, b| {
        a["display_name"]
            .as_str()
            .cmp(&b["display_name"].as_str())
            .then_with(|| a["profile"].as_str().cmp(&b["profile"].as_str()))
    });
    plan.ticket = Some(ticket.clone());
    Ok(json!({"items":items,"ticket":ticket,"mem_epoch":*epoch,"limit":MAX_GATEWAYS}))
}

fn take_recovery(
    state: &AppState,
    id: &str,
    profile: &str,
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
    let plan = recovery.as_mut().ok_or(CONFLICT)?;
    if plan.ticket.as_deref() != Some(ticket) {
        return Err(CONFLICT);
    }
    let key = Key::new(id, profile);
    let Some((_, app_id)) = plan.pending.get(&key) else {
        return Err(CONFLICT);
    };
    let app_id = app_id.clone().ok_or(CONFLICT)?;
    if session
        .external_access
        .feishu_binding(profile)
        .and_then(|b| b.app_id)
        .as_deref()
        != Some(app_id.as_str())
    {
        return Err(CONFLICT);
    }
    plan.pending.remove(&key);
    Ok((profile.to_owned(), app_id))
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
        profile,
    } = request
    else {
        return match claim_recovery(&state) {
            Ok(body) => ([(("cache-control"), "no-store")], Json(body)).into_response(),
            Err(e) => error(e),
        };
    };
    let Ok(_update) = state.external_access.update.try_lock() else {
        return error((StatusCode::TOO_MANY_REQUESTS, "external_access_busy"));
    };
    let (profile, app_id) = match take_recovery(&state, &session_id, &profile, mem_epoch, &ticket) {
        Ok(pair) => pair,
        Err(e) => return error(e),
    };
    match activate(&state, &session_id, port, mem_epoch, &profile, &app_id).await {
        Ok(()) => Json(json!({"feishu_running":true})).into_response(),
        Err(reason) => {
            record_activation_failure(&state, &session_id, mem_epoch, &profile, reason);
            error((StatusCode::SERVICE_UNAVAILABLE, reason))
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/external_access_tests.rs"]
mod tests;
