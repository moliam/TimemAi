//! Opt-in external Agent API (`--agent-api`).
//!
//! This is a thin Host adapter, not a second runtime: admission reuses the
//! browser command path (lane, barrier, MEM epoch, Core acceptance), Core keeps
//! Session/Turn ownership, and no arbitrary command, raw tool output or path
//! is exposed. Authentication is exactly the WebUI's: same bind mode, same
//! `--public` token (header, query or cookie), same loopback exemption.

use super::websocket_delivery::execute_browser_command;
use super::{
    authorized_api_request, nonempty_text, AppState, BrowserCommand, ClientCommand,
    CommandAckStatus, WebSession, WebTurn, WireEvent,
};
use agent_core::{TurnActivity, TurnProjection, TurnProjectionOutcome};
use axum::{
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use ring::rand::SecureRandom;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

pub(super) const COMMAND_PREFIX: &str = "agent_api:";
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_CONCURRENT_SUBMITS: u64 = 32;
const MAX_CONCURRENT_WAITS: u64 = 64;
const MAX_WAIT: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const OUTPUT_CAP: usize = 8_000;
const REQUEST_ID_MAX_BYTES: usize = 64;

#[derive(Debug, Default)]
pub(super) struct AgentApi {
    /// When disabled, handlers hide the API from callers.
    enabled: bool,
    submitting: AtomicU64,
    waiting: AtomicU64,
}

impl AgentApi {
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
    command_id.strip_prefix(COMMAND_PREFIX)
}

/// Same rules as every WebUI HTTP route: `--public` token or cookie for
/// remote callers, tokenless on loopback, plus the Origin check. When the
/// flag is off the whole surface is absent rather than unauthorized.
fn authorize(
    state: &AppState,
    query_token: Option<&str>,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<(), Response> {
    if !state.agent_api.enabled {
        return Err(not_found());
    }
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
    if let Err(response) = authorize(&state, query.token.as_deref(), &headers, peer) {
        return response;
    }
    let Some(session) = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&session_id).map(session_status))
    else {
        return not_found();
    };
    axum::Json(session).into_response()
}

#[derive(Deserialize, Default)]
pub(super) struct SubmitRequest {
    #[serde(default)]
    request_id: Option<String>,
    text: Option<String>,
}

pub(super) async fn submit(
    State((state, port)): State<(AppState, u16)>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(session_id): Path<String>,
    Query(query): Query<AuthedQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = authorize(&state, query.token.as_deref(), &headers, peer) {
        return response;
    }
    let request: SubmitRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => return api_error(StatusCode::BAD_REQUEST, "body_invalid", None),
    };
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
    let command_id = command_id_for(&request_id);

    // Idempotent retry: the same request_id never starts a second Turn. The
    // window is the Host's retained Turn history, not a new ledger.
    let existing = state.sessions.lock().ok().and_then(|sessions| {
        sessions.get(&session_id).and_then(|session| {
            find_turn(session, &command_id)
                .map(|turn| (turn.turn_id.clone(), TurnView::read(turn).terminal))
        })
    });
    match existing {
        Some((turn_id, terminal)) => {
            return (
                StatusCode::OK,
                axum::Json(json!({
                    "request_id": request_id,
                    "turn_id": turn_id,
                    "duplicate": true,
                    "terminal": terminal,
                })),
            )
                .into_response()
        }
        None => {
            if state
                .sessions
                .lock()
                .ok()
                .is_none_or(|sessions| !sessions.contains_key(&session_id))
            {
                return not_found();
            }
        }
    }

    let permit =
        state
            .agent_api
            .submitting
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_CONCURRENT_SUBMITS).then_some(n + 1)
            });
    if permit.is_err() {
        return api_error(StatusCode::TOO_MANY_REQUESTS, "api_busy", None);
    }
    struct SubmitGuard(std::sync::Arc<AgentApi>);
    impl Drop for SubmitGuard {
        fn drop(&mut self) {
            self.0.submitting.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let guard = SubmitGuard(state.agent_api.clone());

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
            )
        }
    };
    let mem_epoch = state
        .mem_epoch
        .read()
        .map(|epoch| *epoch)
        .unwrap_or(u64::MAX);
    let browser_command = BrowserCommand {
        command_id: Some(command_id.clone()),
        accepted_mem_epoch: mem_epoch,
        accepted_lane,
        accepted_at_ms: now_ms(),
        performance_sent_at_ms: None,
        command,
    };
    let worker_state = state.clone();
    let completion = match tokio::task::spawn_blocking(move || {
        // Client disconnect can drop the HTTP future, but not this admission job.
        let _guard = guard;
        execute_browser_command(&worker_state, port, browser_command)
    })
    .await
    {
        Ok(completion) => completion,
        Err(_) => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "submit_worker_failed",
                None,
            )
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
    let Some(turn_id) = state.sessions.lock().ok().and_then(|sessions| {
        sessions
            .get(&session_id)
            .and_then(|session| find_turn(session, &command_id))
            .map(|turn| turn.turn_id.clone())
    }) else {
        return api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "turn_not_materialized",
            None,
        );
    };
    (
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "request_id": request_id,
            "turn_id": turn_id,
            "duplicate": false,
            "terminal": false,
        })),
    )
        .into_response()
}

fn command_error(error: &str) -> Response {
    let (status, code) = match error {
        "session_not_found" => (StatusCode::NOT_FOUND, "session_not_found"),
        "session_busy" | "turn_already_active_use_supplement" | "turn_already_active" => {
            (StatusCode::CONFLICT, "session_busy")
        }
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
    if let Err(response) = authorize(&state, query.token.as_deref(), &headers, peer) {
        return response;
    }
    if let Err(response) = validate_request_id(&request_id) {
        return response;
    }
    let command_id = command_id_for(&request_id);
    let deadline = Instant::now() + wait_ms(&query);
    if state
        .agent_api
        .waiting
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < MAX_CONCURRENT_WAITS).then_some(n + 1)
        })
        .is_err()
    {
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
        let snapshot = state.sessions.lock().ok().and_then(|sessions| {
            sessions.get(&session_id).map(|session| {
                find_turn(session, &command_id)
                    .map(TurnView::read)
                    .map(|view| (view, session_busy(session)))
            })
        });
        let Some(Some((view, busy))) = snapshot else {
            return not_found();
        };
        if view.terminal || Instant::now() >= deadline {
            return axum::Json(json!({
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
            .into_response();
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
    if let Err(response) = authorize(&state, query.token.as_deref(), &headers, peer) {
        return response;
    }
    let Some(session) = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&session_id).map(recent_outputs))
    else {
        return not_found();
    };
    axum::Json(session).into_response()
}

// ---------------------------------------------------------------------------
// Projections (narrow DTOs; no paths, tools, config or raw topics)
// ---------------------------------------------------------------------------

fn find_turn<'a>(session: &'a WebSession, command_id: &str) -> Option<&'a WebTurn> {
    session.turns.iter().rev().find(|turn| {
        turn.user_entries
            .iter()
            .any(|entry| entry.command_id.as_deref() == Some(command_id))
    })
}

fn session_busy(session: &WebSession) -> bool {
    session.active_turn_id.is_some()
        || session.pending_turn_id.is_some()
        || !session.message_queue.is_empty()
}

fn activity_of(projection: Option<TurnProjection>) -> Value {
    match projection {
        Some(TurnProjection::Active(active)) => match active.activity {
            TurnActivity::Running => json!("running"),
            TurnActivity::WaitingModel { round } => json!({ "waiting_model": round }),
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
    terminal: bool,
}

impl TurnView {
    fn read(turn: &WebTurn) -> Self {
        let stop_reason = turn
            .completion
            .as_ref()
            .and_then(|completion| completion.get("stop_reason"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let terminal = matches!(
            turn.state.as_str(),
            "finished" | "completed" | "interrupted"
        );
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
            terminal,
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
    let request_id = turn
        .user_entries
        .iter()
        .find_map(|entry| entry.command_id.as_deref())
        .and_then(request_id_for);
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
    let view = current.map(TurnView::read);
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
    fn disabled_flag_hides_the_surface() {
        let headers = HeaderMap::new();
        let peer = SocketAddr::from(([127, 0, 0, 1], 4000));
        let mut state = crate::server::tests::routing_test_state();
        assert_eq!(
            authorize(&state, None, &headers, peer)
                .unwrap_err()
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
        };
        let view = TurnView::read(&turn);
        assert!(!view.terminal);
        assert_eq!(view.outcome, None);
        assert_eq!(view.final_answer.as_deref(), Some("early"));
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
        let (capped, truncated) = cap("你好".repeat(OUTPUT_CAP));
        assert!(truncated);
        assert!(capped.unwrap().len() <= OUTPUT_CAP);
    }
}
