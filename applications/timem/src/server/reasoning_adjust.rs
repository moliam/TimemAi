//! Host side of the model-initiated `reason_effort` step. Core decides the
//! step inside the declared ordered subset; this module only stores the
//! resulting level as the session's own per-endpoint selection so the
//! picker, the persisted session and the next model request agree.
use super::*;
use std::sync::atomic::AtomicBool;

/// Runs on the Host thread when a worker asks to store a model-requested
/// level. Mirrors `endpoint_authoring::dispatch`: a private request/reply
/// that never enters the public event stream, bounded by the worker's
/// cancellation flag and the caller's deadline.
pub(super) fn dispatch_apply(
    state: &AppState,
    session: &str,
    worker: &str,
    level: String,
    reply: std::sync::mpsc::SyncSender<Result<(), String>>,
    expires: std::time::Instant,
    cancelled: Arc<AtomicBool>,
) {
    let state = state.clone();
    let session = session.to_owned();
    let worker = worker.to_owned();
    std::thread::spawn(move || {
        let result = (|| {
            let _barrier = state
                .command_global_barrier
                .write()
                .map_err(|_| "reasoning_level_barrier_unavailable")?;
            if cancelled.load(Ordering::SeqCst)
                || std::time::Instant::now() >= expires
                || state.session_restore_in_progress.load(Ordering::SeqCst)
                || !is_primary_worker(&state, &session, &worker)
            {
                return Err("reasoning_level_session_unavailable".into());
            }
            apply(&state, &session, &level)
        })();
        if reply.try_send(result).is_err() {
            eprintln!("[timem_web_warning] reasoning_level_requester_unavailable");
        }
    });
}

fn apply(state: &AppState, session_id: &str, level: &str) -> Result<(), String> {
    let active_endpoint = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        session
            .runtime
            .active_model_endpoint_id
            .clone()
            .or(session.runtime.model_endpoint_id.clone())
            .ok_or("session_model_endpoint_not_bound")?
    };
    // The switch must still be on: a user who turned it off mid-turn keeps
    // the authority, so a late model step is not honoured.
    {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        if !endpoint_reasoning_auto_adjust_enabled(
            &session.runtime.endpoint_reasoning_auto_adjust,
            &active_endpoint,
        ) {
            return Err("reasoning_auto_adjust_disabled".into());
        }
    }
    // Same validation, persistence, re-projection and broadcast as a user
    // pick: the stored level is the only authority the next request uses.
    update_session_endpoint_reasoning_effort(state, session_id, &active_endpoint, level).map(
        |runtime_profile| {
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id: session_id.to_owned(),
                    runtime_profile,
                },
            );
        },
    )
}
