//! Opt-in external Agent API (`--agent-api`).
//!
//! This is a thin Host adapter, not a second runtime: admission reuses the
//! browser command path (lane, barrier, MEM epoch, Core acceptance), Core keeps
//! Session/Turn ownership, and no arbitrary command, raw tool output or path
//! is exposed. Authentication is exactly the WebUI's: same bind mode, same
//! `--public` token (header, query or cookie), same loopback exemption.

use super::websocket_delivery::execute_browser_command_checked;
use super::{
    authorized_api_request, nonempty_text, AppState, BrowserCommand, ClientCommand,
    CommandAckStatus, WebSession, WebTurn, WireEvent,
};
use super::{external_access, host_is_loopback};
use agent_core::{TurnActivity, TurnProjection, TurnProjectionOutcome};
use axum::{
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

pub(super) const COMMAND_PREFIX: &str = "agent_api:";
pub(super) const EXTERNAL_SUPPLEMENT_KIND: &str = "external_request";
const MAX_TEXT_BYTES: usize = 16 * 1024;
/// Reserves one slot in a bounded counter, leaving it untouched once the cap
/// is reached. `fetch_update` is deprecated on current stable and `try_update`
/// is still unstable at the MSRV, so the reserve uses the portable
/// increment-then-roll-back shape with the same acquire/release ordering.
fn try_acquire_slot(counter: &AtomicU64, cap: u64) -> bool {
    let previous = counter.fetch_add(1, Ordering::AcqRel);
    if previous < cap {
        return true;
    }
    counter.fetch_sub(1, Ordering::AcqRel);
    false
}

const MAX_CONCURRENT_SUBMITS: u64 = 32;
const MAX_CONCURRENT_WAITS: u64 = 64;
const MAX_WAIT: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const OUTPUT_CAP: usize = 8_000;
const REQUEST_ID_MAX_BYTES: usize = 64;

#[derive(Debug, Default)]
pub(super) struct AgentApi {
    /// (fields)
    /// When disabled, handlers hide the API from callers.
    enabled: bool,
    submitting: AtomicU64,
    waiting: AtomicU64,
    scoped: Mutex<HashMap<String, ScopedRequest>>,
}

/// Host-wide retained scoped requests. Same bound as Core's answerable-key
/// list, so every admitted request keeps its right to be answered; there is
/// no per-turn, per-source or per-message quota on top of it.
const MAX_SCOPED_REQUESTS: usize = agent_core::MAX_PENDING_EXTERNAL_REPLY_KEYS;
const MAX_REPLIES: usize = 4;
const RESULT_RETENTION: Duration = Duration::from_secs(600);

// Content is deliberately excluded from Debug and never published as a topic.
struct ScopedRequest {
    revoked: agent_core::ExternalRequestRevocation,
    permit: Access,
    files: NativeFiles,
    session: String,
    context: String,
    worker: String,
    turn: String,
    command: String,
    replies: Vec<ScopedReply>,
    closed_at: Option<Instant>,
}

// All ways of losing the authoritative request (including MEM switch,
// explicit revocation and admission failure) invalidate undrained copies.
impl Drop for ScopedRequest {
    fn drop(&mut self) {
        self.revoked.revoke();
    }
}
impl std::fmt::Debug for ScopedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScopedRequest").finish_non_exhaustive()
    }
}

#[derive(Serialize)]
struct ScopedReply {
    seq: usize,
    text: String,
    #[serde(rename = "final")]
    final_reply: bool,
}

impl ScopedRequest {
    fn retained(&self) -> bool {
        self.closed_at
            .is_none_or(|ts| ts.elapsed() < RESULT_RETENTION)
    }

    fn done(&self) -> bool {
        self.replies.last().is_some_and(|r| r.final_reply)
    }

    fn record(&mut self, text: &str, final_reply: bool) -> &'static str {
        if self.done() || self.closed_at.is_some() {
            return "request_closed";
        }
        if self.replies.len() >= MAX_REPLIES - usize::from(!final_reply) {
            return "reply_capacity";
        }
        self.replies.push(ScopedReply {
            seq: self.replies.len() + 1,
            text: text.to_owned(),
            final_reply,
        });
        if final_reply {
            self.revoked.revoke();
            self.closed_at = Some(Instant::now());
        }
        "recorded"
    }
}

impl AgentApi {
    /// One read for the managed connection that follows the request whose
    /// command id is `command` (the same lookup the HTTP wait route makes by
    /// request id): the replies after `cursor`, in seq order, and whether the
    /// request is finished (final reply recorded, or closed by the Host).
    /// `None` when the request is gone: pruned, closed past retention, or
    /// admitted under another MEM epoch.
    pub(super) fn follow(
        &self,
        command: &str,
        cursor: usize,
        link_id: u64,
    ) -> Option<(Vec<(usize, String)>, bool)> {
        let scoped = self.scoped.lock().ok()?;
        let request = scoped
            .values()
            .find(|r| r.command == command && r.permit.link_id == Some(link_id))?;
        let fresh = request
            .replies
            .iter()
            .filter(|r| r.seq > cursor && !r.text.trim().is_empty())
            .map(|r| (r.seq, r.text.clone()))
            .collect();
        Some((fresh, request.done() || request.closed_at.is_some()))
    }
}

pub(super) fn close_turn(state: &AppState, session: &str, turn: Option<&str>) {
    let mut released = Vec::new();
    if let Ok(mut scoped) = state.agent_api.scoped.lock() {
        for request in scoped
            .values_mut()
            .filter(|r| r.session == session && turn.is_none_or(|t| r.turn == t))
        {
            request.revoked.revoke();
            request.closed_at.get_or_insert_with(Instant::now);
            if !request.files.0.is_empty() {
                released.push(std::mem::take(&mut request.files));
            }
        }
    }
}

fn prune(scoped: &mut HashMap<String, ScopedRequest>, epoch: u64) {
    scoped.retain(|_, r| r.permit.epoch == epoch && r.retained());
}

pub(super) fn record_topic(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
    event: agent_core::CoreTopicEvent,
) {
    let Some(key) = event.payload["request_id"].as_str() else {
        return;
    };
    let mut recorded = None;
    let status = (|| {
        let text = event.payload["reply"].as_str()?;
        if text.trim().is_empty() || text.len() > agent_core::EXTERNAL_REPLY_MAX_BYTES {
            return Some("invalid_reply");
        }
        let epoch = state.mem_epoch.try_read().ok()?;
        let sessions = state.sessions.lock().ok()?;
        let session = sessions.get(session_id)?;
        let mut scoped = state.agent_api.scoped.lock().ok()?;
        let Some(request) = scoped.get_mut(key) else {
            return Some("unknown_request_id");
        };
        if request.permit.epoch != *epoch
            || request.session != session_id
            || request.context != context_id
            || request.worker != worker_id
            || session.primary_worker_id != worker_id
            || super::current_turn_id(session) != Some(&request.turn)
            || session.cancelling_turn_id.as_deref() == Some(&request.turn)
            // Replies of a request already admitted: the row it came
            // through still stands (a connection down for a restore keeps
            // answering what it took); everything else here is unchanged.
            || !request.permit.allows_in_flight(state, session_id, session)
        {
            return Some("request_closed");
        }
        let is_final = event.payload["final"].as_bool().unwrap_or(true);
        let status = request.record(text, is_final);
        if status == "recorded" {
            let channel = if request.permit.key.is_some() {
                "feishu"
            } else {
                "http"
            };
            let phase = if is_final { "final" } else { "progress" };
            recorded = Some((request.turn.clone(), channel, phase));
        }
        Some(status)
    })()
    .unwrap_or("request_closed");
    // Never broadcast the private request topic or reuse its payload. Only the
    // fact of successful registration, channel and phase go on the timeline.
    if let Some((turn_id, channel, phase)) = recorded {
        let wire_payload = agent_core::CoreTopicEvent {
            topic: agent_core::host::CoreTopic::new("core.external.reply.recorded", json!({})),
            payload: json!({ "channel": channel, "phase": phase }),
            ..event
        }
        .wire_payload();
        if let Some(turn_event) = super::append_turn_event(
            state,
            session_id,
            Some(&turn_id),
            "core_topic",
            wire_payload.clone(),
        ) {
            super::publish_core_semantic(
                state,
                session_id,
                WireEvent::CoreTopic {
                    session_id: session_id.to_string(),
                    turn_id: Some(turn_event.turn_id),
                    timeline_seq: Some(turn_event.timeline_seq),
                    created_at_ms: Some(turn_event.created_at_ms),
                    turn_event_id: Some(turn_event.event_id),
                    event: wire_payload,
                },
            );
        }
    }
    let reply = agent_core::TopicReply::new(
        session_id,
        agent_core::CORE_TOPIC_EXTERNAL_REPLY,
        if status == "recorded" {
            agent_core::HostDecision::Accept
        } else {
            agent_core::HostDecision::Decline
        },
        json!({"request_id": key, "accepted": status == "recorded", "status": status, "closed": status == "request_closed"}),
    );
    if let Err(error) =
        super::relay_topic_reply_to_requesting_worker(state, session_id, Some(worker_id), reply)
    {
        state
            .runtime_log
            .record("external_reply_receipt_failed", json!({"reason": error}));
    }
}

impl AgentApi {
    pub(super) fn clear_scoped(&self) {
        if let Ok(mut requests) = self.scoped.lock() {
            requests.clear();
        }
    }

    /// Drop only the authorizations that changed. Dropping a scoped request
    /// invalidates every outstanding copy, including undrained supplements.
    pub(super) fn revoke_removed(
        &self,
        session: &str,
        next: &agent_core::session_store::ExternalAccessSettings,
    ) {
        let bindings = next.feishu_bindings();
        self.scoped
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, r| {
                r.session != session
                    || (match &r.permit.binding {
                        Some(binding) => bindings.iter().any(|saved| saved.same_authority(binding)),
                        None => next.general_enabled == Some(true),
                    } && (!r.permit.requires_files || r.permit.files_allowed_by(next)))
            });
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }
}

fn not_found() -> Response {
    api_error(StatusCode::NOT_FOUND, "not_found", None)
}

fn api_error(status: StatusCode, code: &str, detail: Option<String>) -> Response {
    let mut body = json!({ "error": code });
    if let Some(detail) = detail {
        body["detail"] = Value::String(detail);
    }
    (status, axum::Json(body)).into_response()
}

fn validate_request_id(request_id: &str) -> Result<(), Response> {
    let valid = !request_id.is_empty()
        && request_id.len() <= REQUEST_ID_MAX_BYTES
        && request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "request_id_invalid",
            None,
        ))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn fresh_request_id() -> Result<String, Response> {
    let rng = ring::rand::SystemRandom::new();
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes)
        .map_err(|_| api_error(StatusCode::SERVICE_UNAVAILABLE, "entropy_unavailable", None))?;
    Ok(format!("req_{}", hex(&bytes)))
}

fn command_id_for(request_id: &str) -> String {
    format!("{COMMAND_PREFIX}{request_id}")
}

fn request_id_for(command_id: &str) -> Option<&str> {
    command_id
        .strip_prefix(COMMAND_PREFIX)
        .map(|id| id.rsplit(':').next().unwrap_or(id))
}

// Managed traffic stays in the same API, but cannot retrieve another
// transport's retained result with a colliding request ID.
#[derive(Clone)]
pub(super) struct Access {
    epoch: u64,
    /// The managed binding this request comes through, when it does: the
    /// Host-internal connection (never a wire token) names it by its key,
    /// and admission checks the key against the live binding table.
    key: Option<external_access::Key>,
    link_id: Option<u64>,
    binding: Option<agent_core::session_store::FeishuBinding>,
    result_scope: Option<String>,
    incoming: Option<std::sync::Arc<Vec<Incoming>>>,
    requires_files: bool,
    file_generation: std::sync::Arc<()>,
}

impl Access {
    /// The permit of one message the managed connection admits on behalf of
    /// its binding. Built in-process by `feishu_link`; nothing on the wire
    /// can produce it.
    pub(super) fn for_binding(
        key: external_access::Key,
        binding: agent_core::session_store::FeishuBinding,
        link_id: u64,
        result_scope: String,
        epoch: u64,
        file_generation: std::sync::Arc<()>,
        incoming: Vec<Incoming>,
    ) -> Self {
        Self {
            key: Some(key),
            link_id: Some(link_id),
            binding: Some(binding),
            result_scope: Some(result_scope),
            epoch,
            incoming: (!incoming.is_empty()).then(|| std::sync::Arc::new(incoming)),
            requires_files: false,
            file_generation,
        }
    }

    /// Whether this request may carry files under `settings`.
    ///
    /// A managed binding has no attachment switch of its own: a connection
    /// the user approved carries text and supported files alike, so the
    /// files follow the binding's text authorization. The General HTTP API
    /// keeps its explicit flag, which the user must turn on.
    fn files_allowed_by(
        &self,
        settings: &agent_core::session_store::ExternalAccessSettings,
    ) -> bool {
        match self.binding.as_ref().filter(|_| self.key.is_some()) {
            // Managed: the saved binding under the same App is the authority
            // for its files, exactly as for its text.
            Some(binding) => settings
                .feishu_binding(&binding.profile)
                .is_some_and(|saved| saved.same_authority(binding)),
            // General API: the explicit attachment flag, nothing else.
            None => settings.general_enabled == Some(true) && settings.general_attachments_enabled,
        }
    }

    fn files_allowed(&self, session: &WebSession) -> bool {
        let allowed = self.files_allowed_by(&session.external_access);
        // General files are retracted by a new generation (the flag was turned
        // off and on, or General was switched); managed files follow the
        // binding, which has no generation.
        allowed
            && (self.key.is_some()
                || std::sync::Arc::ptr_eq(&self.file_generation, &session.file_generation))
    }

    /// Whether a request already admitted through this permit may still
    /// record its replies. Every constraint `allows` applies to a managed
    /// or a General API request stays (the files generation, the General
    /// API flag); only the binding check differs — the row the request
    /// came through still stands, which holds while the connection is down
    /// for an in-place restore (the work the Agent took is not dropped for
    /// a transient loss) and ends the moment the row is taken away. It
    /// admits nothing new.
    fn allows_in_flight(&self, state: &AppState, id: &str, session: &WebSession) -> bool {
        match (&self.key, self.link_id) {
            (Some(key), Some(link_id)) => {
                (!self.requires_files || self.files_allowed(session))
                    && state.external_access.holds_link(key, self.epoch, link_id)
            }
            (None, None) => self.allows(state, id, session),
            _ => false,
        }
    }

    fn allows(&self, state: &AppState, _id: &str, session: &WebSession) -> bool {
        if self.requires_files && !self.files_allowed(session) {
            return false;
        }
        match (&self.key, self.link_id) {
            (Some(key), Some(link_id)) => {
                state.external_access.allows_link(key, self.epoch, link_id)
            }
            (None, None) => external_access::general_enabled(
                &session.external_access,
                state.agent_api.enabled(),
            ),
            _ => false,
        }
    }

    fn command_id(&self, request_id: &str) -> String {
        if let Some(scope) = &self.result_scope {
            managed_command_id(scope, request_id)
        } else {
            command_id_for(request_id)
        }
    }
}

/// The command id of a managed request: scoped by the connection's result
/// scope, so no other transport's retained result can be read under it.
pub(super) fn managed_command_id(scope: &str, request_id: &str) -> String {
    format!("{COMMAND_PREFIX}managed:{scope}:{request_id}")
}

pub(super) fn submit_scoped(
    state: &AppState,
    session_id: &str,
    command: &str,
    text: String,
    permit: &Access,
) -> Result<Option<WebTurn>, String> {
    submit_scoped_after_stage(state, session_id, command, text, permit, |_| {})
}

fn submit_scoped_after_stage(
    state: &AppState,
    session_id: &str,
    command: &str,
    text: String,
    permit: &Access,
    after_stage: impl FnOnce(&str),
) -> Result<Option<WebTurn>, String> {
    let (current, context, worker) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        if !permit.allows(state, session_id, session) {
            return Err("external_access_disabled".into());
        }
        if permit.key.is_none() && session.external_access.general_enabled != Some(true) {
            return Ok(None); // CLI compatibility does not authorize the scoped role.
        }
        let current = super::current_turn_id(session).map(str::to_owned);
        if let Some(id) = current.as_deref() {
            let turn = session
                .turns
                .iter()
                .find(|turn| turn.turn_id == id)
                .ok_or("session_busy")?;
            // A legacy request still observes whole-Turn output; never mix it.
            if turn.user_entries.first().is_some_and(|entry| {
                entry.kind != EXTERNAL_SUPPLEMENT_KIND
                    && entry
                        .command_id
                        .as_deref()
                        .is_some_and(|id| id.starts_with(COMMAND_PREFIX))
            }) || session.cancelling_turn_id.as_deref() == Some(id)
                || session.pending_work_instruction_turn.is_some()
            {
                return Err("session_busy".into());
            }
        } else if !session.message_queue.is_empty() {
            return Err("session_busy".into());
        }
        let worker = session
            .workers
            .iter()
            .find(|w| w.worker_id == session.primary_worker_id);
        (
            current,
            worker.map(|w| w.context_id.clone()).unwrap_or_default(),
            session.primary_worker_id.clone(),
        )
    };
    let key = fresh_request_id().map_err(|_| "entropy_unavailable")?;
    let revoked = agent_core::ExternalRequestRevocation::new();
    {
        let mut scoped = state
            .agent_api
            .scoped
            .lock()
            .map_err(|_| "external_requests_unavailable")?;
        prune(&mut scoped, permit.epoch);
        if scoped
            .values()
            .any(|r| r.session == session_id && r.command == command)
        {
            return Err("external_request_already_admitted".into());
        }
        if scoped.len() >= MAX_SCOPED_REQUESTS {
            return Err("external_request_capacity".into());
        }
        if scoped.contains_key(&key) {
            return Err("entropy_unavailable".into());
        }
        pre_bind_row(
            &mut scoped,
            key.clone(),
            command.to_owned(),
            session_id,
            context,
            worker,
            &revoked,
            permit,
        );
    }
    let result = (|| {
        let files = stage(
            state,
            session_id,
            permit.key.is_some(),
            permit
                .incoming
                .as_deref()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        )?;
        let attachments = files.0.clone();
        install_staged_files(state, session_id, &key, files)?;
        after_stage(&key);
        if let Some(expected_turn) = current.as_deref() {
            let worker = super::refresh_worker_residents(state, session_id)?;
            let mut turn = None;
            let spec = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions.get(session_id).ok_or("session_not_found")?;
                if !permit.allows(state, session_id, session) {
                    return Err("external_access_disabled".into());
                }
                session
                    .runtime
                    .settings
                    .config
                    .response_protocol
                    .suite()
                    .prompt_boundaries()
            };
            let queued = worker
                .try_add_external_request_with_images_context_command_id_and_revocation_after(
                    &key,
                    &text,
                    super::external_files_context(&attachments, spec),
                    super::turn_image_parts_for(state, session_id, &attachments)?,
                    Some(command.into()),
                    revoked,
                    || {
                        // The mailbox has accepted the supplement but cannot
                        // expose it until this callback succeeds. A closed
                        // mailbox never binds the row to the previous turn.
                        bind_turn(state, session_id, expected_turn, &key)?;
                        turn = Some(super::append_turn_user_entry_with_attachments_scoped(
                            state,
                            session_id,
                            super::TurnUserEntryInput {
                                kind: EXTERNAL_SUPPLEMENT_KIND,
                                text: text.clone(),
                                attachments: attachments.clone(),
                                attachment_ids: Some(&[]),
                                command_id: Some(command),
                                worker_roles: Vec::new(),
                                mail_card: None,
                            },
                            Some(expected_turn),
                        )?);
                        Ok(())
                    },
                )?;
            if queued {
                let turn = turn.ok_or("external_request_already_admitted")?;
                super::publish_semantic(
                    state,
                    WireEvent::TurnUpdated {
                        session_id: session_id.into(),
                        turn: turn.clone(),
                    },
                );
                return Ok(turn);
            }
            super::settle_closed_primary_turn(state, session_id)?;
        }
        super::submit_turn_with_external_key(state, session_id, text, command, &key, attachments)
    })();
    if result.is_err() {
        if let Ok(mut scoped) = state.agent_api.scoped.lock() {
            scoped.remove(&key);
        }
    }
    result.map(Some)
}

fn install_staged_files(
    state: &AppState,
    session: &str,
    key: &str,
    files: NativeFiles,
) -> Result<(), String> {
    state
        .agent_api
        .scoped
        .lock()
        .map_err(|_| "external_requests_unavailable")?
        .get_mut(key)
        .filter(|r| r.session == session && r.closed_at.is_none() && !r.revoked.is_revoked())
        .ok_or("external_request_closed")?
        .files = files;
    Ok(())
}

pub(super) fn bind_turn(
    state: &AppState,
    session: &str,
    turn: &str,
    key: &str,
) -> Result<(), String> {
    let (context, worker) = super::primary_worker_scope(state, session)?;
    let mut scoped = state
        .agent_api
        .scoped
        .lock()
        .map_err(|_| "external_requests_unavailable")?;
    let request = scoped
        .get_mut(key)
        .filter(|r| r.session == session && r.closed_at.is_none())
        .ok_or("external_request_closed")?;
    request.turn = turn.into();
    request.context = context;
    request.worker = worker;

    Ok(())
}

pub(super) fn revocation_token(
    state: &AppState,
    session: &str,
    key: &str,
) -> Result<(String, agent_core::ExternalRequestRevocation), String> {
    state
        .agent_api
        .scoped
        .lock()
        .map_err(|_| "external_requests_unavailable")?
        .get(key)
        .filter(|r| r.session == session && r.closed_at.is_none())
        .map(|r| (key.to_owned(), r.revoked.clone()))
        .ok_or_else(|| "external_request_closed".into())
}

pub(super) fn can_handoff(state: &AppState, session_id: &str, key: &str) -> bool {
    is_live(state, session_id, key, false)
}

pub(super) fn can_start(state: &AppState, session_id: &str, key: &str) -> bool {
    is_live(state, session_id, key, true)
}

fn is_live(state: &AppState, session_id: &str, key: &str, require_current: bool) -> bool {
    let Ok(epoch) = state.mem_epoch.try_read() else {
        return false;
    };
    let Ok(sessions) = state.sessions.lock() else {
        return false;
    };
    let Some(session) = sessions.get(session_id) else {
        return false;
    };
    let Ok(scoped) = state.agent_api.scoped.lock() else {
        return false;
    };
    scoped.get(key).is_some_and(|r| {
        r.permit.epoch == *epoch
            && r.session == session_id
            && r.closed_at.is_none()
            && (!require_current || super::current_turn_id(session) == Some(r.turn.as_str()))
            && r.permit.allows(state, session_id, session)
    })
}

fn access(
    state: &AppState,
    id: &str,
    query_token: Option<&str>,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<Access, Response> {
    if !state.public_access && (!peer.ip().is_loopback() || !host_is_loopback(headers)) {
        return Err(not_found());
    }
    authorize(state, query_token, headers, peer)?;
    let epoch = state.mem_epoch.read().map_err(|_| not_found())?;
    let sessions = state.sessions.lock().map_err(|_| not_found())?;
    let session = sessions.get(id).ok_or_else(not_found)?;
    let permit = Access {
        file_generation: session.file_generation.clone(),
        binding: None,
        epoch: *epoch,
        incoming: None,
        requires_files: false,
        result_scope: None,
        key: None,
        link_id: None,
    };
    if !permit.allows(state, id, session) {
        return Err(not_found());
    }
    Ok(permit)
}

// Hold the MEM epoch through lookup, including after a long wait.
fn read_session<T>(
    state: &AppState,
    id: &str,
    permit: &Access,
    read: impl FnOnce(&WebSession) -> T,
) -> Option<T> {
    let epoch = state.mem_epoch.read().ok()?;
    if *epoch != permit.epoch {
        return None;
    }
    let sessions = state.sessions.lock().ok()?;
    let session = sessions.get(id)?;
    permit.allows(state, id, session).then(|| read(session))
}

/// Same rules as every WebUI HTTP route: `--public` token or cookie for
/// remote callers, tokenless on loopback, plus the Origin check.
fn authorize(
    state: &AppState,
    query_token: Option<&str>,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<(), Response> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);
    let token = query_token.or(bearer);
    if authorized_api_request(state, token, headers, peer) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            axum::Json(json!({"error": "unauthorized"})),
        )
            .into_response())
    }
}

#[derive(Deserialize, Default)]
pub(super) struct AuthedQuery {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    wait_ms: Option<u64>,
    #[serde(default)]
    after_reply_seq: usize,
}

fn wait_ms(query: &AuthedQuery) -> Duration {
    query
        .wait_ms
        .map(Duration::from_millis)
        .unwrap_or_default()
        .min(MAX_WAIT)
}

pub(super) async fn status(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(session_id): Path<String>,
    Query(query): Query<AuthedQuery>,
    headers: HeaderMap,
) -> Response {
    let permit = match access(&state, &session_id, query.token.as_deref(), &headers, peer) {
        Ok(permit) => permit,
        Err(response) => return response,
    };
    let Some(session) = read_session(&state, &session_id, &permit, session_status) else {
        return not_found();
    };
    axum::Json(session).into_response()
}

#[derive(Deserialize, Default)]
pub(super) struct SubmitRequest {
    #[serde(default)]
    request_id: Option<String>,
    text: Option<String>,
    #[serde(default)]
    attachments: Vec<Incoming>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Incoming {
    pub(super) name: String,
    pub(super) media_type: String,
    pub(super) data_base64: String,
}

/// The content rule of `stage` for one decoded attachment: what `stage`
/// would refuse is refused before it is offered, with the text it came
/// with still admitted (the Feishu link) rather than the whole request.
///
/// Two rule sets, by who is asking. The General HTTP API (anyone holding
/// the token) keeps the standing narrow rule: a decodable PNG or a TXT
/// file. A managed Feishu binding, whose user approved the connection as a
/// whole and whose link already checked the bytes against the message's
/// budget, may bring what the Web UI accepts locally: an image (PNG, JPEG,
/// GIF, WebP) whose magic number and header size hold up, or any file by
/// its bytes. Which set applies is decided by the caller from the
/// `Access` it holds (a binding key is issued only in-process), never from
/// anything the request says about itself.
pub(super) fn staging_accepts(managed: bool, media_type: &str, name: &str, data: &[u8]) -> bool {
    if data.is_empty() || data.len() > super::MAX_UPLOAD_BYTES {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let image = match media_type {
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        _ => None,
    };
    if let Some(extension) = image {
        if !lower.ends_with(extension) {
            return false;
        }
        // PNG is the standing rule for everyone; the other image formats
        // are a managed binding's, checked by the link's own header rule.
        return match media_type {
            "image/png" => valid_png(data),
            _ => managed && visual_accepts(name, data),
        };
    }
    if !managed {
        return media_type == "text/plain"
            && lower.ends_with(".txt")
            && !data.contains(&0)
            && std::str::from_utf8(data).is_ok();
    }
    // A managed binding may bring any file by its bytes; a name that
    // claims an image format the bytes are not (so the link kept it as a
    // plain file, or the name was trimmed into one) is not staged as a file
    // the visual channel would pick up by its extension.
    super::image_media_type(name).is_none()
}

/// The pixel size of a PNG, JPEG, GIF or WebP from its header, without
/// decoding the pixels; the visual channel is offered only within the
/// Host's standing image limits (4096 px a side, 4 M pixels).
fn visual_size(data: &[u8]) -> Option<(u32, u32)> {
    match data {
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, ..] => {
            // IHDR: length (4) + "IHDR" (4) + width (4) + height (4).
            if data.get(12..16) != Some(b"IHDR") {
                return None;
            }
            let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
            let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
            Some((width, height))
        }
        [0xFF, 0xD8, 0xFF, ..] => jpeg_size(data),
        [b'G', b'I', b'F', b'8', ..] => {
            let width = u16::from_le_bytes(data.get(6..8)?.try_into().ok()?) as u32;
            let height = u16::from_le_bytes(data.get(8..10)?.try_into().ok()?) as u32;
            Some((width, height))
        }
        [b'R', b'I', b'F', b'F', ..] if data.get(8..12) == Some(b"WEBP") => webp_size(data),
        _ => None,
    }
}

/// JPEG: walk the marker segments to SOF0..SOF15 (but not DHT/JPG/DAC) and
/// read the frame's height and width.
fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2usize;
    while at + 4 <= data.len() {
        if data[at] != 0xFF {
            return None;
        }
        let marker = data[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
            at += 2;
            continue;
        }
        // The frame header comes before the scan; past SOS (0xDA) only
        // entropy-coded data follows, and a frame found there would not be one.
        if marker == 0xDA {
            return None;
        }
        let length = u16::from_be_bytes(data.get(at + 2..at + 4)?.try_into().ok()?) as usize;
        if length < 2 {
            return None;
        }
        let end = at + 2 + length;
        if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
            // The whole declared segment must be in the bytes, and a frame
            // segment is at least 8 bytes (length, precision, height, width).
            if end > data.len() || length < 8 {
                return None;
            }
            let height = u16::from_be_bytes(data.get(at + 5..at + 7)?.try_into().ok()?) as u32;
            let width = u16::from_be_bytes(data.get(at + 7..at + 9)?.try_into().ok()?) as u32;
            return Some((width, height));
        }
        if end > data.len() {
            return None;
        }
        at = end;
    }
    None
}

/// WebP: the VP8 (simple), VP8L (lossless) or VP8X (extended) header.
/// The first chunk must be whole: its declared size (bytes 16..20) must fit
/// in the bytes, so a file cut short of its header is not an image.
fn webp_size(data: &[u8]) -> Option<(u32, u32)> {
    let chunk = data.get(12..16)?;
    let chunk_len = u32::from_le_bytes(data.get(16..20)?.try_into().ok()?) as usize;
    if 20 + chunk_len > data.len() {
        return None;
    }
    match chunk {
        b"VP8 " => {
            let at = 20 + 6;
            let width = u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as u32 & 0x3FFF;
            let height =
                u16::from_le_bytes(data.get(at + 2..at + 4)?.try_into().ok()?) as u32 & 0x3FFF;
            Some((width, height))
        }
        b"VP8L" => {
            let bits = u32::from_le_bytes(data.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        b"VP8X" => {
            // The canvas size is 24 bits each at bytes 24..30 of the file;
            // a file cut short of it is not an image the channel can take.
            let canvas = data.get(24..30)?;
            let width = 1 + u32::from_le_bytes([canvas[0], canvas[1], canvas[2], 0]);
            let height = 1 + u32::from_le_bytes([canvas[3], canvas[4], canvas[5], 0]);
            Some((width, height))
        }
        _ => None,
    }
}

/// Whether the bytes may enter the visual channel as this image type: a
/// decodable PNG within the Host's limits (the standing rule), or a JPEG,
/// GIF or WebP whose header size is within the same limits and whose magic
/// number agrees with the display name's extension. This is the one image
/// rule the Host applies to bytes it did not take itself from the Web UI.
pub(super) fn visual_accepts(name: &str, data: &[u8]) -> bool {
    let Some((width, height)) = visual_size(data) else {
        return false;
    };
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || u64::from(width) * u64::from(height) > 4_000_000
    {
        return false;
    }
    let extension = name.rsplit('.').next().unwrap_or("");
    match extension {
        "png" => data.starts_with(&[0x89, b'P', b'N', b'G']) && valid_png(data),
        "jpg" | "jpeg" => data.starts_with(&[0xFF, 0xD8, 0xFF]),
        "gif" => data.starts_with(b"GIF8"),
        "webp" => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

pub(super) fn valid_png(bytes: &[u8]) -> bool {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_limits(png::Limits {
        bytes: 16 * 1024 * 1024,
    });
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    let info = reader.info();
    if info.animation_control.is_some()
        || info.width > 4096
        || info.height > 4096
        || info.width * info.height > 4_000_000
    {
        return false;
    }
    while let Ok(row) = reader.next_row() {
        if row.is_none() {
            return reader.finish().is_ok();
        }
    }
    false
}

/// The row of a request before its files are staged: bound to no turn, so
/// the finishing of the turn that was active when the request arrived
/// (`close_turn(Some(turn))`) neither closes it nor, once its files are in,
/// takes them. The turn it lands in is bound by `bind_turn` after the
/// worker takes it.
#[allow(clippy::too_many_arguments)]
fn pre_bind_row(
    scoped: &mut HashMap<String, ScopedRequest>,
    key: String,
    command: String,
    session_id: &str,
    context: String,
    worker: String,
    revoked: &agent_core::ExternalRequestRevocation,
    permit: &Access,
) {
    scoped.insert(
        key,
        ScopedRequest {
            revoked: revoked.clone(),
            permit: Access {
                incoming: None,
                ..permit.clone()
            },
            files: NativeFiles::default(),
            session: session_id.to_owned(),
            context,
            worker,
            turn: String::new(),
            command,
            replies: Vec::new(),
            closed_at: None,
        },
    );
}

#[derive(Default)]
struct NativeFiles(Vec<super::WebAttachment>);
impl Drop for NativeFiles {
    fn drop(&mut self) {
        for file in &self.0 {
            super::remove_native_upload(std::path::Path::new(&file.path));
        }
    }
}
fn stage(
    state: &AppState,
    id: &str,
    managed: bool,
    inputs: &[Incoming],
) -> Result<NativeFiles, String> {
    use base64::Engine as _;
    let mut files = NativeFiles::default();
    // The General API's standing per-request total; a managed binding's
    // total was already counted by its link while downloading.
    let mut remaining = if managed {
        super::MAX_UPLOAD_BYTES
    } else {
        2 * 1024 * 1024usize
    };
    for item in inputs {
        let bad = "attachment_invalid";
        let name = super::sanitize_upload_name(&item.name).map_err(|_| bad)?;
        if item.name.contains(['/', '\\'])
            || item.name.chars().any(char::is_control)
            || item.name.chars().count() > 160
        {
            return Err(bad.into());
        }
        let data = base64::engine::general_purpose::STANDARD
            .decode(&item.data_base64)
            .map_err(|_| bad)?;
        remaining = remaining.checked_sub(data.len()).ok_or(bad)?;
        if !staging_accepts(managed, &item.media_type, &name, &data) {
            return Err(bad.into());
        }
        files
            .0
            .push(super::write_native_upload(state, id, name, &data)?);
    }
    Ok(files)
}

fn request_summary(
    state: &AppState,
    session: &WebSession,
    command: &str,
) -> Option<(String, bool, bool)> {
    let scoped = state.agent_api.scoped.lock().ok()?;
    if let Some(r) = scoped
        .values()
        .find(|r| r.session == session.session_id && r.command == command && !r.turn.is_empty())
    {
        return Some((r.turn.clone(), r.closed_at.is_some(), true));
    }
    find_turn(session, command)
        .map(|(turn, scoped)| (turn.turn_id.clone(), turn_is_terminal(turn), scoped))
}

pub(super) async fn submit(
    State((state, port)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(session_id): Path<String>,
    Query(query): Query<AuthedQuery>,
    headers: HeaderMap,
    request: axum::extract::Request,
) -> Response {
    let mut permit = match access(&state, &session_id, query.token.as_deref(), &headers, peer) {
        Ok(permit) => permit,
        Err(response) => return response,
    };
    if !try_acquire_slot(&state.agent_api.submitting, MAX_CONCURRENT_SUBMITS) {
        return api_error(StatusCode::TOO_MANY_REQUESTS, "api_busy", None);
    }
    struct SubmitGuard(std::sync::Arc<AgentApi>);
    impl Drop for SubmitGuard {
        fn drop(&mut self) {
            self.0.submitting.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let guard = SubmitGuard(state.agent_api.clone());

    // Authenticate and reserve capacity before buffering a multi-MiB upload.
    use axum::extract::FromRequest;
    let body = match tokio::time::timeout(
        Duration::from_secs(20),
        Bytes::from_request(request, &()),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return error.into_response(),
        Err(_) => return api_error(StatusCode::REQUEST_TIMEOUT, "body_timeout", None),
    };
    let request: SubmitRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => return api_error(StatusCode::BAD_REQUEST, "body_invalid", None),
    };
    if !request.attachments.is_empty() {
        permit.requires_files = true;
        if read_session(&state, &session_id, &permit, |session| {
            permit.files_allowed(session)
        }) != Some(true)
        {
            return api_error(StatusCode::FORBIDDEN, "attachments_disabled", None);
        }
        if request.attachments.len() > 4 {
            return api_error(StatusCode::BAD_REQUEST, "attachment_invalid", None);
        }
        permit.incoming = Some(std::sync::Arc::new(request.attachments));
    } else if body.len() > 64 * 1024 {
        return api_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", None);
    }
    drop(body);
    let request_id = match request.request_id {
        Some(id) => {
            if let Err(response) = validate_request_id(&id) {
                return response;
            }
            id
        }
        None => match fresh_request_id() {
            Ok(id) => id,
            Err(response) => return response,
        },
    };
    let Some(text) = request.text else {
        return api_error(StatusCode::UNPROCESSABLE_ENTITY, "text_required", None);
    };
    if text.len() > MAX_TEXT_BYTES {
        return api_error(StatusCode::PAYLOAD_TOO_LARGE, "text_too_large", None);
    }
    let text = match nonempty_text(text, "text") {
        Ok(text) => text,
        Err(_) => return api_error(StatusCode::UNPROCESSABLE_ENTITY, "text_required", None),
    };
    let command_id = permit.command_id(&request_id);

    // Idempotent retry: the same request_id never starts a second Turn. The
    // window is the Host's retained Turn history, not a new ledger.
    let Some(existing) = read_session(&state, &session_id, &permit, |session| {
        request_summary(&state, session, &command_id)
    }) else {
        return not_found();
    };
    if let Some((turn_id, terminal, scoped)) = existing {
        return (StatusCode::OK, axum::Json(json!({
            "request_id": request_id, "turn_id": turn_id, "duplicate": true, "terminal": terminal, "scoped": scoped, "parallel_waits": scoped,
        }))).into_response();
    }

    let command = ClientCommand::TurnSubmit {
        session_id: session_id.clone(),
        text,
        attachment_ids: Some(Vec::new()),
        input_kind: None,
        source_turn_id: None,
        role_id: None,
        role_ids: Vec::new(),
    };
    let accepted_lane = match super::websocket_delivery::issue_command_lane(&state, &command) {
        Ok(lane) => lane,
        Err(_) => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "command_lane_unavailable",
                None,
            );
        }
    };
    let browser_command = BrowserCommand {
        command_id: Some(command_id.clone()),
        accepted_mem_epoch: permit.epoch,
        accepted_lane,
        accepted_at_ms: now_ms(),
        performance_sent_at_ms: None,
        command,
    };
    let worker_state = state.clone();
    let worker_id = session_id.clone();
    let worker_permit = permit.clone();
    let completion = match tokio::task::spawn_blocking(move || {
        // Client disconnect can drop the HTTP future, but not this admission job.
        let _guard = guard;
        execute_browser_command_checked(
            &worker_state,
            port,
            browser_command,
            Some(&worker_permit),
            || {
                // The command path already holds the MEM epoch and global read barrier.
                worker_state
                    .sessions
                    .lock()
                    .ok()
                    .and_then(|sessions| {
                        sessions
                            .get(&worker_id)
                            .map(|session| worker_permit.allows(&worker_state, &worker_id, session))
                    })
                    .unwrap_or(false)
            },
        )
    })
    .await
    {
        Ok(completion) => completion,
        Err(_) => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "submit_worker_failed",
                None,
            );
        }
    };
    if let Some(error) = completion.legacy_error.as_deref() {
        return command_error(error);
    }
    if let Some(WireEvent::CommandAck {
        status: CommandAckStatus::Rejected,
        error,
        ..
    }) = completion.ack.as_ref()
    {
        return command_error(error.as_deref().unwrap_or("command_rejected"));
    }
    let Some((turn_id, terminal, scoped)) = read_session(&state, &session_id, &permit, |session| {
        request_summary(&state, session, &command_id)
    })
    .flatten() else {
        return not_found();
    };
    (
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "request_id": request_id,
            "turn_id": turn_id,
            "duplicate": false,
            "terminal": terminal, "scoped": scoped, "parallel_waits": scoped,
        })),
    )
        .into_response()
}

fn command_error(error: &str) -> Response {
    let (status, code) = match error {
        "attachment_invalid" => (StatusCode::BAD_REQUEST, "attachment_invalid"),
        "external_access_disabled" => return not_found(),
        "session_not_found" => (StatusCode::NOT_FOUND, "session_not_found"),
        "session_busy" | "turn_already_active_use_supplement" | "turn_already_active" => {
            (StatusCode::CONFLICT, "session_busy")
        }
        "external_request_capacity" => (StatusCode::TOO_MANY_REQUESTS, "external_request_capacity"),
        "command_mem_epoch_stale" => (StatusCode::CONFLICT, "mem_switching"),
        e if e.starts_with("session_model_") => (StatusCode::CONFLICT, "session_model_unavailable"),
        _ => (StatusCode::UNPROCESSABLE_ENTITY, "command_rejected"),
    };
    api_error(status, code, Some(error.to_string()))
}

pub(super) async fn result(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((session_id, request_id)): Path<(String, String)>,
    Query(query): Query<AuthedQuery>,
    headers: HeaderMap,
) -> Response {
    let permit = match access(&state, &session_id, query.token.as_deref(), &headers, peer) {
        Ok(permit) => permit,
        Err(response) => return response,
    };
    if let Err(response) = validate_request_id(&request_id) {
        return response;
    }
    let command_id = permit.command_id(&request_id);
    let deadline = Instant::now() + wait_ms(&query);
    if !try_acquire_slot(&state.agent_api.waiting, MAX_CONCURRENT_WAITS) {
        return api_error(StatusCode::TOO_MANY_REQUESTS, "api_busy", None);
    }
    struct Guard<'a>(&'a AtomicU64);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let _guard = Guard(&state.agent_api.waiting);
    loop {
        let snapshot = read_session(&state, &session_id, &permit, |session| {
            let store = state.agent_api.scoped.lock().ok()?;
            if let Some(r) = store.values().find(|r| {
                r.session == session_id
                    && r.command == command_id
                    && r.permit.epoch == permit.epoch
                    && r.retained()
                    && !r.turn.is_empty()
            }) {
                let replies: Vec<_> = r
                    .replies
                    .iter()
                    .filter(|r| r.seq > query.after_reply_seq)
                    .collect();
                if r.closed_at.is_none() && replies.is_empty() && Instant::now() < deadline {
                    return Some(None);
                }
                let outcome = if r.done() {
                    Some("completed")
                } else if r.closed_at.is_some() {
                    Some("unanswered")
                } else {
                    None
                };
                return Some(Some(
                    json!({"session_id": session_id, "request_id": request_id, "turn_id": r.turn,
                    "state": outcome.unwrap_or("pending"), "outcome": outcome, "replies": replies, "session_busy": session_busy(session)}),
                ));
            }
            find_turn(session, &command_id).map(|(turn, scoped)| {
                if !turn_is_terminal(turn) && Instant::now() < deadline {
                    return None;
                }
                let busy = session_busy(session);
                if scoped {
                    return Some(scoped_result(&session_id, &request_id, turn, busy));
                }
                let view = TurnView::read(turn);
                Some(json!({
                "request_id": request_id,
                "session_id": session_id,
                "turn_id": view.turn_id,
                "state": view.state,
                "outcome": view.outcome,
                "stop_reason": view.stop_reason,
                "final_answer": view.final_answer,
                "partial_output": view.partial_output,
                "partial_output_truncated": view.truncated,
                "created_at_ms": view.created_at_ms,
                "session_busy": busy,
                }))
            })
        });
        match snapshot {
            None | Some(None) => return not_found(),
            Some(Some(Some(result))) => return axum::Json(result).into_response(),
            Some(Some(None)) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            continue;
        }
        tokio::time::sleep(remaining.min(POLL_INTERVAL)).await;
    }
}

pub(super) async fn recent(
    State((state, _)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(session_id): Path<String>,
    Query(query): Query<AuthedQuery>,
    headers: HeaderMap,
) -> Response {
    let permit = match access(&state, &session_id, query.token.as_deref(), &headers, peer) {
        Ok(permit) => permit,
        Err(response) => return response,
    };
    let Some(session) = read_session(&state, &session_id, &permit, recent_outputs) else {
        return not_found();
    };
    axum::Json(session).into_response()
}

// ---------------------------------------------------------------------------
// Projections (narrow DTOs; no paths, tools, config or raw topics)
// ---------------------------------------------------------------------------

fn find_turn<'a>(session: &'a WebSession, command_id: &str) -> Option<(&'a WebTurn, bool)> {
    session.turns.iter().rev().find_map(|turn| {
        turn.user_entries
            .iter()
            .find(|entry| entry.command_id.as_deref() == Some(command_id))
            .map(|entry| {
                (
                    turn,
                    entry.kind == EXTERNAL_SUPPLEMENT_KIND || has_external_supplements(turn),
                )
            })
    })
}

fn has_external_supplements(turn: &WebTurn) -> bool {
    turn.user_entries
        .iter()
        .any(|entry| entry.kind == EXTERNAL_SUPPLEMENT_KIND)
}

// After reply retention expires or the Host restarts, a scoped request
// never inherits the owning Turn's unrelated output.
fn scoped_result(session_id: &str, request_id: &str, turn: &WebTurn, busy: bool) -> Value {
    let terminal = turn_is_terminal(turn);
    json!({
        "session_id": session_id,
        "request_id": request_id,
        "turn_id": turn.turn_id,
        "state": if terminal { "unanswered" } else { "pending" },
        "outcome": terminal.then_some("unanswered"),
        "replies": [],
        "session_busy": busy,
    })
}

pub(super) fn session_busy(session: &WebSession) -> bool {
    session.active_turn_id.is_some()
        || session.pending_turn_id.is_some()
        || !session.message_queue.is_empty()
}

fn activity_of(projection: Option<TurnProjection>) -> Value {
    match projection {
        Some(TurnProjection::Active(active)) => match active.activity {
            TurnActivity::Running => json!("running"),
            TurnActivity::WaitingModel { round, .. } => json!({ "waiting_model": round }),
            TurnActivity::WaitingUser => json!("waiting_user"),
            TurnActivity::RunningTools => json!("running_tools"),
        },
        Some(TurnProjection::Finished(finished)) => match finished.outcome {
            TurnProjectionOutcome::Completed => json!("finished"),
            TurnProjectionOutcome::Cancelled => json!("cancelled"),
            TurnProjectionOutcome::Failed { .. } => json!("failed"),
            TurnProjectionOutcome::Interrupted { .. } => json!("interrupted"),
        },
        None => Value::Null,
    }
}

fn preview_text(turn: &WebTurn) -> Option<&str> {
    turn.preview
        .as_ref()
        .and_then(|preview| preview.get("response"))
        .and_then(|response| response.get("text"))
        .and_then(Value::as_str)
}

struct TurnView {
    turn_id: String,
    state: String,
    outcome: Option<&'static str>,
    stop_reason: Option<String>,
    final_answer: Option<String>,
    partial_output: Option<String>,
    truncated: bool,
    created_at_ms: u128,
}

fn turn_is_terminal(turn: &WebTurn) -> bool {
    matches!(
        turn.state.as_str(),
        "finished" | "completed" | "interrupted"
    )
}

impl TurnView {
    fn read(turn: &WebTurn) -> Self {
        let stop_reason = turn
            .completion
            .as_ref()
            .and_then(|completion| completion.get("stop_reason"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let outcome = match (turn.state.as_str(), stop_reason.as_deref()) {
            ("interrupted", _) => Some("interrupted"),
            (_, Some("TurnFinished")) => Some("completed"),
            (_, Some("CancelledByUser")) => Some("cancelled"),
            (_, Some("ModelError")) | (_, Some("ProtocolRepairFailed")) => Some("error"),
            (_, Some("OutputLimitStoppedByUser")) => Some("stopped"),
            (_, Some("RoundLimitReached")) => Some("round_limit"),
            ("finished" | "completed", None) => Some("completed"),
            _ => None,
        };
        let final_answer = turn.final_answer.clone();
        let partial = if final_answer.is_some() {
            None
        } else {
            preview_text(turn).map(str::to_string)
        };
        let (partial_output, truncated) = match partial {
            Some(text) => cap(text),
            None => (None, false),
        };
        Self {
            turn_id: turn.turn_id.clone(),
            state: turn.state.clone(),
            outcome,
            stop_reason,
            final_answer,
            partial_output,
            truncated,
            created_at_ms: turn.created_at_ms,
        }
    }
}

fn cap(text: String) -> (Option<String>, bool) {
    if text.len() <= OUTPUT_CAP {
        (Some(text), false)
    } else {
        let mut end = OUTPUT_CAP;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        (Some(text[..end].to_string()), true)
    }
}

fn session_status(session: &WebSession) -> Value {
    let current = session
        .active_turn_id
        .as_deref()
        .or(session.pending_turn_id.as_deref())
        .and_then(|id| session.turns.iter().find(|turn| turn.turn_id == id));
    json!({
        "session_id": session.session_id,
        "state": session.state,
        "busy": session_busy(session),
        "queue_len": session.message_queue.projection().items.len(),
        "active_turn": current.map(turn_summary),
        "activity": activity_of(session.turn_projection.current().map(|p| p.projection)),
    })
}

fn turn_summary(turn: &WebTurn) -> Value {
    let request_id = turn.user_entries.first().and_then(|entry| {
        (entry.kind != EXTERNAL_SUPPLEMENT_KIND)
            .then_some(entry.command_id.as_deref())
            .flatten()
            .and_then(request_id_for)
    });
    let view = TurnView::read(turn);
    json!({
        "turn_id": view.turn_id,
        "request_id": request_id,
        "state": view.state,
        "outcome": view.outcome,
        "created_at_ms": view.created_at_ms,
    })
}

/// Latest visible model text of the current (or most recent) Turn. Never
/// exposes tool payloads, topics, thinking or filesystem paths.
fn recent_outputs(session: &WebSession) -> Value {
    let current = session
        .active_turn_id
        .as_deref()
        .or(session.pending_turn_id.as_deref())
        .and_then(|id| session.turns.iter().find(|turn| turn.turn_id == id))
        .or_else(|| session.turns.last());
    let view = current
        .filter(|turn| !has_external_supplements(turn))
        .map(TurnView::read);
    json!({
        "session_id": session.session_id,
        "state": session.state,
        "busy": session_busy(session),
        "activity": activity_of(session.turn_projection.current().map(|p| p.projection)),
        "turn": current.map(turn_summary),
        "final_answer": view.as_ref().and_then(|view| view.final_answer.clone()),
        "partial_output": view.as_ref().and_then(|view| view.partial_output.clone()),
        "partial_output_truncated": view.as_ref().map(|view| view.truncated).unwrap_or(false),
    })
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_progress_preserves_capacity_for_final_reply() {
        let mut request = ScopedRequest {
            revoked: agent_core::ExternalRequestRevocation::new(),
            permit: Access {
                epoch: 1,
                key: None,
                link_id: None,
                binding: None,
                result_scope: None,
                incoming: None,
                requires_files: false,
                file_generation: Default::default(),
            },
            files: NativeFiles::default(),
            session: "a".into(),
            context: "c".into(),
            worker: "w".into(),
            turn: "t".into(),
            command: "id".into(),
            replies: Vec::new(),
            closed_at: None,
        };
        for n in 1..MAX_REPLIES {
            assert_eq!(request.record("progress", false), "recorded");
            assert_eq!(request.replies.last().unwrap().seq, n);
        }
        assert_eq!(request.record("overflow", false), "reply_capacity");
        assert!(!request.done());
        assert!(!request.revoked.is_revoked());
        assert_eq!(request.record("final", true), "recorded");
        assert!(request.done() && request.retained());
        assert!(request.revoked.is_revoked());
        assert_eq!(request.replies.last().unwrap().seq, MAX_REPLIES);
        assert_eq!(request.record("duplicate", true), "request_closed");
        request.closed_at = Instant::now().checked_sub(RESULT_RETENTION);
        assert!(!request.retained());
    }

    #[test]
    fn disabled_flag_hides_the_surface() {
        let headers = HeaderMap::new();
        let peer = SocketAddr::from(([127, 0, 0, 1], 4000));
        let mut state = crate::server::tests::routing_test_state();
        assert_eq!(
            access(&state, "missing", None, &headers, peer)
                .err()
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        state.agent_api = std::sync::Arc::new(AgentApi::new(true));
        assert!(authorize(&state, None, &headers, peer).is_ok());
        state.public_access = true;
        assert_eq!(
            authorize(
                &state,
                None,
                &headers,
                SocketAddr::from(([192, 168, 1, 9], 4000))
            )
            .unwrap_err()
            .status(),
            StatusCode::UNAUTHORIZED
        );
        let token = state.token.clone();
        assert!(authorize(
            &state,
            Some(&token),
            &headers,
            SocketAddr::from(([192, 168, 1, 9], 4000))
        )
        .is_ok());
    }

    #[test]
    fn request_ids_and_hex_are_strict() {
        assert!(validate_request_id("req_abc-123").is_ok());
        assert!(validate_request_id("").is_err());
        assert!(validate_request_id("a b").is_err());
        assert!(validate_request_id("../x").is_err());
        assert!(validate_request_id(&"a".repeat(65)).is_err());
        assert_eq!(hex(&[0, 255]), "00ff");
        let minted = fresh_request_id().unwrap();
        assert!(minted.starts_with("req_") && validate_request_id(&minted).is_ok());
    }

    #[test]
    fn turn_outcomes_follow_authoritative_completion_not_timing() {
        let turn = WebTurn {
            preview: None,
            turn_id: "t".into(),
            state: "working".into(),
            created_at_ms: 1,
            interrupted_at_ms: None,
            user_entries: Vec::new(),
            events: Vec::new(),
            final_answer: Some("early".into()),
            completion: None,
            events_slimmed: false,
            history_event_count: 0,
            file_changes: None,
            work_diagrams: Default::default(),
            file_change_state: Default::default(),
            core_turn_id: None,
        };
        let view = TurnView::read(&turn);
        assert!(!turn_is_terminal(&turn));
        assert_eq!(view.outcome, None);
        assert_eq!(view.final_answer.as_deref(), Some("early"));
        let scoped = scoped_result("agent", "req", &turn, true);
        assert_eq!(scoped["state"], "pending");
        assert!(scoped.get("final_answer").is_none());
        // Local working notes are timeline events, never API replies or previews.
        let mut working = turn.clone();
        working.final_answer = None;
        working.events.push(super::super::WebTurnEvent {
            event_id: "local-note".into(), source: "core_topic".into(),
            payload: json!({"topic":{"name":"core.model.response"},"payload":{"free_talk":"local-only-marker","continue_work":true}}),
            created_at_ms: 2, timeline_seq: Some(1),
        });
        let view = TurnView::read(&working);
        assert!(view.final_answer.is_none() && view.partial_output.is_none());
        assert!(!scoped_result("agent", "req", &working, true)
            .to_string()
            .contains("local-only-marker"));
        let mut cancelled = turn.clone();
        cancelled.state = "finished".into();
        cancelled.completion = Some(json!({"stop_reason": "CancelledByUser"}));
        assert_eq!(TurnView::read(&cancelled).outcome, Some("cancelled"));
        let mut exhausted = turn.clone();
        exhausted.state = "finished".into();
        exhausted.final_answer = None;
        exhausted.preview = Some(json!({"response": {"text": "partial"}}));
        let view = TurnView::read(&exhausted);
        assert_eq!(view.outcome, Some("completed"));
        assert_eq!(view.partial_output.as_deref(), Some("partial"));
        let scoped = scoped_result("agent", "req", &exhausted, false);
        assert_eq!(scoped["outcome"], "unanswered");
        assert!(scoped.get("partial_output").is_none());
        let (capped, truncated) = cap("你好".repeat(OUTPUT_CAP));
        assert!(truncated);
        assert!(capped.unwrap().len() <= OUTPUT_CAP);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/external_attachment_tests.rs"]
mod external_attachment_tests;

/// What the managed connection's tests read of the retained requests.
#[cfg(test)]
pub(super) mod test_api {
    use super::*;

    /// The requests admitted for `session`: (request key, Turn entry text,
    /// attachment paths). Empty when nothing was admitted.
    pub(in crate::server) fn admitted(
        state: &AppState,
        session: &str,
    ) -> Vec<(String, String, Vec<String>)> {
        let scoped = state.agent_api.scoped.lock().unwrap();
        let sessions = state.sessions.lock().unwrap();
        scoped
            .iter()
            .filter(|(_, r)| r.session == session)
            .filter_map(|(key, r)| {
                let entry = sessions.get(session)?.turns.iter().rev().find_map(|t| {
                    t.user_entries
                        .iter()
                        .find(|e| e.command_id.as_deref() == Some(r.command.as_str()))
                })?;
                Some((
                    key.clone(),
                    entry.text.clone(),
                    entry.attachments.iter().map(|a| a.path.clone()).collect(),
                ))
            })
            .collect()
    }

    /// The (context, worker) a reply topic event for request `key` must
    /// carry.
    pub(in crate::server) fn request_scope(state: &AppState, key: &str) -> (String, String) {
        let scoped = state.agent_api.scoped.lock().unwrap();
        let request = scoped.get(key).expect("the request is retained");
        (request.context.clone(), request.worker.clone())
    }

    /// Whether request `key` still holds a staged file.
    pub(in crate::server) fn staged_files(state: &AppState, key: &str) -> usize {
        state
            .agent_api
            .scoped
            .lock()
            .unwrap()
            .get(key)
            .map_or(0, |r| r.files.0.len())
    }

    /// The topic event the Core emits when the model answers request `key`
    /// through `external_reply`, bound to the request's own worker.
    pub(in crate::server) fn reply_event(
        state: &AppState,
        session: &str,
        key: &str,
        text: &str,
        final_reply: bool,
    ) -> agent_core::CoreTopicEvent {
        let scoped = state.agent_api.scoped.lock().unwrap();
        let request = scoped.get(key).expect("the request is retained");
        let (context, worker) = (request.context.clone(), request.worker.clone());
        drop(scoped);
        agent_core::CoreTopicEvent::new(
            session,
            agent_core::CoreTopic::new(agent_core::CORE_TOPIC_MODEL_RESPONSE, json!({})),
            agent_core::CoreSessionState::Finished,
            json!({"request_id": key, "reply": text, "final": final_reply}),
        )
        .with_worker_scope(context, worker)
    }
}
