use std::sync::atomic::{AtomicU64, Ordering};

pub use timem_ui_contract::projections::{
    ActiveTurnProjection, FinishedTurnProjection, TurnActivity, TurnInputAdmission, TurnProjection,
    TurnProjectionOutcome, TurnToken,
};

static NEXT_TURN_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(crate) fn allocate_turn_token(session_id: &str, wall_clock_millis: u128) -> TurnToken {
    let epoch = NEXT_TURN_EPOCH.fetch_add(1, Ordering::Relaxed);
    TurnToken {
        session_id: session_id.to_string(),
        turn_id: format!("turn_{wall_clock_millis}_{epoch}"),
        epoch,
    }
}

/// Agent-owned reducer for one accepted turn. It prevents activity updates from
/// reviving a finished turn and makes terminal publication idempotent.
pub(crate) struct TurnProjectionState {
    active: Option<ActiveTurnProjection>,
}

impl TurnProjectionState {
    pub(crate) fn start(token: TurnToken) -> (Self, TurnProjection) {
        let active = ActiveTurnProjection {
            reasoning: None,
            token,
            stop_requested: false,
            input_admission: TurnInputAdmission::Open,
            activity: TurnActivity::Running,
        };
        (
            Self {
                active: Some(active.clone()),
            },
            TurnProjection::Active(active),
        )
    }

    pub(crate) fn waiting_model(
        &mut self,
        round: u32,
        reasoning: Option<timem_ui_contract::projections::TurnReasoning>,
    ) -> Option<TurnProjection> {
        let active = self.active.as_mut()?;
        let activity = TurnActivity::WaitingModel {
            round,
            rate_limited: false,
        };
        if active.activity == activity && active.reasoning == reasoning {
            return None;
        }
        active.activity = activity;
        active.reasoning = reasoning;
        Some(TurnProjection::Active(active.clone()))
    }

    pub(crate) fn set_model_rate_limited(&mut self, rate_limited: bool) -> Option<TurnProjection> {
        let active = self.active.as_mut()?;
        if active.stop_requested {
            return None;
        }
        let TurnActivity::WaitingModel {
            rate_limited: current,
            ..
        } = &mut active.activity
        else {
            return None;
        };
        if *current == rate_limited {
            return None;
        }
        *current = rate_limited;
        Some(TurnProjection::Active(active.clone()))
    }

    pub(crate) fn set_activity(&mut self, activity: TurnActivity) -> Option<TurnProjection> {
        let active = self.active.as_mut()?;
        if active.activity == activity {
            return None;
        }
        active.activity = activity;
        Some(TurnProjection::Active(active.clone()))
    }

    pub(crate) fn request_stop(&mut self) -> Option<TurnProjection> {
        let active = self.active.as_mut()?;
        if active.stop_requested {
            return None;
        }
        active.stop_requested = true;
        if let TurnActivity::WaitingModel { rate_limited, .. } = &mut active.activity {
            *rate_limited = false;
        }
        Some(TurnProjection::Active(active.clone()))
    }

    pub(crate) fn close_input(&mut self) -> Option<TurnProjection> {
        let active = self.active.as_mut()?;
        if active.input_admission == TurnInputAdmission::Closed {
            return None;
        }
        active.input_admission = TurnInputAdmission::Closed;
        Some(TurnProjection::Active(active.clone()))
    }

    pub(crate) fn finish(&mut self, outcome: TurnProjectionOutcome) -> Option<TurnProjection> {
        let active = self.active.take()?;
        Some(TurnProjection::Finished(FinishedTurnProjection {
            token: active.token,
            outcome,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_projection_is_once_and_cannot_be_revived_by_activity() {
        let token = allocate_turn_token("session", 1);
        let (mut state, started) = TurnProjectionState::start(token);
        assert!(matches!(started, TurnProjection::Active(_)));
        assert!(state.finish(TurnProjectionOutcome::Cancelled).is_some());
        assert!(state
            .set_activity(TurnActivity::WaitingModel {
                round: 2,
                rate_limited: false
            })
            .is_none());
        assert!(state.request_stop().is_none());
        assert!(state.finish(TurnProjectionOutcome::Completed).is_none());
    }

    #[test]
    fn stopped_or_finished_turn_cannot_accept_a_late_rate_limit() {
        let token = allocate_turn_token("session", 1);
        let (mut state, _) = TurnProjectionState::start(token.clone());
        assert!(state.set_model_rate_limited(true).is_none());
        state.waiting_model(1, None).unwrap();
        assert!(state.set_model_rate_limited(true).is_some());
        assert!(state.set_model_rate_limited(true).is_none());
        let Some(TurnProjection::Active(stopped)) = state.request_stop() else {
            panic!("expected a stop projection");
        };
        assert_eq!(stopped.token, token);
        assert!(stopped.stop_requested);
        assert_eq!(
            stopped.activity,
            TurnActivity::WaitingModel {
                round: 1,
                rate_limited: false
            }
        );
        assert!(state.set_model_rate_limited(true).is_none());
        state.finish(TurnProjectionOutcome::Cancelled).unwrap();
        assert!(state.set_model_rate_limited(true).is_none());
    }

    #[test]
    fn allocated_epochs_and_ids_are_monotonic_and_unique() {
        let first = allocate_turn_token("session", 42);
        let second = allocate_turn_token("session", 42);
        assert!(second.epoch > first.epoch);
        assert_ne!(first.turn_id, second.turn_id);
    }
}
