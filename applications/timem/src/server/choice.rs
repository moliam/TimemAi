//! Web Host adapter for the Core Session choice lifecycle.
use super::*;
use timem_session::choice::ChoiceDelivery;
use timem_session::choice::{ChoicePlacement, ChoiceProjection, ChoiceSelection, ChoiceState};

#[derive(Deserialize)]
struct PostedChoice {
    choice_id: String,
    question: String,
    options: Vec<String>,
    timeout_secs: i64,
}

fn clock_ms() -> u64 {
    u64::try_from(now_ms()).unwrap_or(u64::MAX)
}

pub(super) fn snapshot(state: &AppState) -> Vec<ChoiceProjection> {
    state
        .choices
        .lock()
        .map(|choices| choices.snapshot())
        .unwrap_or_default()
}

pub(super) fn post_topic(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
    event: agent_core::host::CoreTopicEvent,
) {
    let posted = || -> Result<(), String> {
        if event.session_id != session_id
            || event.context_id.as_deref() != Some(context_id)
            || event.worker_id.as_deref() != Some(worker_id)
            || primary_worker_scope(state, session_id)?
                != (context_id.to_owned(), worker_id.to_owned())
        {
            return Err("choice_invalid_worker_scope".into());
        }
        let payload: PostedChoice =
            serde_json::from_value(event.payload).map_err(|_| "choice_invalid_payload")?;
        let deadline_ms = match payload.timeout_secs {
            -1 => None,
            secs @ 1..=86400 => Some(clock_ms().saturating_add(secs as u64 * 1000)),
            _ => return Err("choice_invalid_timeout".into()),
        };
        if payload.choice_id.is_empty()
            || payload.choice_id.len() > 128
            || payload.question.trim().is_empty()
            || payload.question.len() > 1024
            || !(2..=8).contains(&payload.options.len())
            || payload
                .options
                .iter()
                .any(|option| option.trim().is_empty() || option.len() > 256)
        {
            return Err("choice_invalid_payload".into());
        }
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        let turn_id = current_turn_id(session).ok_or("choice_requires_active_turn")?;
        if session.primary_worker_id != worker_id || session.cancelling_turn_id.is_some() {
            return Err("choice_turn_closed".into());
        }
        let card = ChoiceProjection {
            id: payload.choice_id,
            session_id: session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            question: payload.question,
            options: payload.options,
            // The model no longer names a placement; the projection keeps the
            // field for published clients and the Interface decides by turn
            // state. A fresh card always starts beside the running work.
            placement: ChoicePlacement::Working,
            deadline_ms,
            state: ChoiceState::Pending,
            answer: None,
        };
        let mut choices = state.choices.lock().map_err(|_| "choice_store_poisoned")?;
        choices.post(card.clone())?;
        publish_semantic(state, WireEvent::ChoiceUpdated { choice: card });
        Ok(())
    };
    if let Err(error) = posted() {
        publish_semantic(state, WireEvent::HostError { message: error });
    }
}

pub(super) fn confirm(
    state: &AppState,
    session_id: &str,
    id: &str,
    selection: ChoiceSelection,
) -> Result<(), String> {
    let mut choices = state.choices.lock().map_err(|_| "choice_store_poisoned")?;
    let card = choices.confirm(session_id, id, selection, clock_ms())?;
    // ChoiceConfirm already owns the session command lane. Claim the pick before
    // releasing the store, but never hold the store across worker admission.
    let delivery = choices.take(id).ok_or("choice_delivery_missing")?;
    publish_semantic(state, WireEvent::ChoiceUpdated { choice: card });
    drop(choices);
    dispatch(state, delivery);
    Ok(())
}

pub(super) fn cancel_turn(state: &AppState, session_id: &str, turn_id: &str) {
    if let Ok(mut choices) = state.choices.lock() {
        for choice in choices.cancel_turn(session_id, turn_id) {
            publish_semantic(state, WireEvent::ChoiceUpdated { choice });
        }
    }
}

pub(super) fn remove_session(state: &AppState, session_id: &str) {
    if let Ok(mut choices) = state.choices.lock() {
        choices.remove_session(session_id);
    }
}

pub(super) fn clear(state: &AppState) {
    if let Ok(mut choices) = state.choices.lock() {
        *choices = Default::default();
    }
}

pub(super) fn spawn_scheduler(state: AppState) {
    tokio::spawn(async move {
        loop {
            let job = state.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || tick(&job)).await {
                eprintln!("[timem_web_warning] choice_dispatch_stopped reason={error}");
                break;
            }
            sleep(Duration::from_millis(200)).await;
        }
    });
}

pub(super) fn tick(state: &AppState) {
    let Ok(_barrier) = state.command_global_barrier.read() else {
        return;
    };
    // Holding the barrier is not ownership: a delivery that waited behind a
    // reset can wake up after this Host lost its MEM lease. Refuse, do not
    // write a card result into a directory that is no longer ours.
    if super::mem_ownership_refusal(state).is_err() {
        return;
    }
    let pending = {
        let Ok(mut choices) = state.choices.lock() else {
            return;
        };
        for choice in choices.expire(clock_ms()) {
            publish_semantic(state, WireEvent::ChoiceUpdated { choice });
        }
        choices.deliveries()
    };
    for delivery in pending {
        let session_id = &delivery.card.session_id;
        let key = format!("session:{session_id}");
        let accepted = (|| -> Result<Option<AcceptedCommandLane>, String> {
            let mut lanes = state
                .command_lanes
                .lock()
                .map_err(|_| "command_lane_store_poisoned")?;
            let lane = lanes.entry(key.clone()).or_default();
            Ok(lane.try_issue_idle()?.map(|ticket| AcceptedCommandLane {
                key,
                lane: Arc::clone(lane),
                lanes: Arc::clone(&state.command_lanes),
                ticket,
            }))
        })();
        let accepted = match accepted {
            Ok(Some(accepted)) => accepted,
            Ok(None) => continue,
            Err(error) => {
                publish_semantic(state, WireEvent::HostError { message: error });
                continue;
            }
        };
        // Our ticket was reserved only on an idle lane; it cannot wait behind a client.
        let Ok(_lane) = accepted.lane.enter(accepted.ticket) else {
            continue;
        };
        let Some(delivery) = state
            .choices
            .lock()
            .ok()
            .and_then(|mut choices| choices.take(&delivery.card.id))
        else {
            continue;
        };
        dispatch(state, delivery);
    }
}

fn dispatch(state: &AppState, delivery: ChoiceDelivery) {
    match deliver(state, &delivery) {
        Ok(accepted) => {
            if let Ok(mut choices) = state.choices.lock() {
                choices.settled(delivery, !accepted);
            }
        }
        Err(error) => {
            publish_semantic(
                state,
                WireEvent::HostError {
                    message: format!("choice_delivery_failed:{error}"),
                },
            );
            let card = state
                .choices
                .lock()
                .ok()
                .and_then(|mut choices| choices.fail_delivery(&delivery.card.id));
            if let Some(card) = card {
                publish_semantic(state, WireEvent::ChoiceUpdated { choice: card });
            }
        }
    }
}

fn deliver(state: &AppState, delivery: &ChoiceDelivery) -> Result<bool, String> {
    let ChoiceDelivery {
        card,
        text,
        system_input,
    } = delivery;
    let session_id = &card.session_id;
    let active = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        // A stopped Turn can revoke a claim between take() and this session lock.
        if !state
            .choices
            .lock()
            .map_err(|_| "choice_store_poisoned")?
            .is_in_flight(&card.id)
        {
            return Ok(true);
        }
        current_turn_id(session).map(str::to_owned)
    };
    let command_id = format!("choice:{}:{}", card.turn_id, card.id);
    if turn_for_command_id(state, session_id, &command_id)?.is_some() {
        return Ok(true);
    }
    let turn = match active {
        Some(active) if active == card.turn_id => try_append_scoped_turn_supplement(
            state,
            session_id,
            text.clone(),
            Some(&[]),
            Some(&command_id),
            Vec::new(),
            if *system_input {
                "choice_timeout"
            } else {
                "supplement"
            },
            Some(&card.turn_id),
            // A choice reply carries no mail identity; only a proven delivery
            // gets a card.
            None,
        )?,
        Some(_) => return Ok(false),
        None => Some(submit_turn_with_selected_attachments_and_kind(
            state,
            session_id,
            text.clone(),
            Some(&[]),
            Some(&command_id),
            Vec::new(),
            if *system_input {
                "choice_timeout"
            } else {
                "task"
            },
        )?),
    };
    if let Some(turn) = turn {
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.clone(),
                turn,
            },
        );
        Ok(true)
    } else {
        Ok(false)
    }
}
