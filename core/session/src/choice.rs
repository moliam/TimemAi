//! Session-owned admission and single resolution of interactive questions.
use std::collections::VecDeque;
pub use timem_ui_contract::choice::{
    ChoiceAnswer, ChoicePlacement, ChoiceProjection, ChoiceSelection, ChoiceState,
};

const CAPACITY: usize = 128;
const PER_SESSION_PENDING: usize = 8;
const MAX_CUSTOM_BYTES: usize = 4096;

#[derive(Debug, Clone)]
pub struct ChoiceDelivery {
    pub card: ChoiceProjection,
    pub text: String,
    pub system_input: bool,
}

struct Entry {
    card: ChoiceProjection,
    delivery: Option<ChoiceDelivery>,
    in_flight: bool,
}

#[derive(Default)]
pub struct Choices(VecDeque<Entry>);

impl Choices {
    pub fn snapshot(&self) -> Vec<ChoiceProjection> {
        self.0.iter().map(|entry| entry.card.clone()).collect()
    }

    pub fn post(&mut self, card: ChoiceProjection) -> Result<(), &'static str> {
        if self.0.iter().any(|entry| entry.card.id == card.id) {
            return Err("choice_duplicate");
        }
        if self
            .0
            .iter()
            .filter(|entry| {
                entry.card.session_id == card.session_id
                    && (entry.card.state == ChoiceState::Pending
                        || entry.delivery.is_some()
                        || entry.in_flight)
            })
            .count()
            >= PER_SESSION_PENDING
        {
            return Err("choice_session_capacity");
        }
        if self.0.len() == CAPACITY {
            let index = self
                .0
                .iter()
                .position(|entry| {
                    entry.card.state != ChoiceState::Pending
                        && entry.delivery.is_none()
                        && !entry.in_flight
                })
                .ok_or("choice_capacity")?;
            self.0.remove(index);
        }
        self.0.push_back(Entry {
            card,
            delivery: None,
            in_flight: false,
        });
        Ok(())
    }

    pub fn confirm(
        &mut self,
        session_id: &str,
        id: &str,
        input: ChoiceSelection,
        now: u64,
    ) -> Result<ChoiceProjection, &'static str> {
        let entry = self
            .0
            .iter_mut()
            .find(|entry| entry.card.id == id && entry.card.session_id == session_id)
            .ok_or("choice_not_found")?;
        if entry.card.state != ChoiceState::Pending {
            return Err("choice_already_resolved");
        }
        if entry
            .card
            .deadline_ms
            .is_some_and(|deadline| now >= deadline)
        {
            return Err("choice_expired");
        }
        let answer = match (&input.option_index, &input.custom_text) {
            (Some(index), None) => {
                let option = entry
                    .card
                    .options
                    .get(*index)
                    .ok_or("choice_invalid_option")?;
                format!("用户选择了第 {} 项：{}", index + 1, option)
            }
            (None, Some(text)) if !text.trim().is_empty() && text.len() <= MAX_CUSTOM_BYTES => {
                format!("用户选择了「我想说其他的」：{}", text.trim())
            }
            _ => return Err("choice_invalid_selection"),
        };
        Ok(Self::resolve(
            entry,
            ChoiceState::Answered,
            format!("{}\n{}", entry.card.question, answer),
            Some(ChoiceAnswer {
                option_index: input.option_index,
                custom_text: input.custom_text.map(|text| text.trim().to_owned()),
            }),
        ))
    }

    pub fn expire(&mut self, now: u64) -> Vec<ChoiceProjection> {
        self.0
            .iter_mut()
            .filter(|entry| {
                entry.card.state == ChoiceState::Pending
                    && entry
                        .card
                        .deadline_ms
                        .is_some_and(|deadline| now >= deadline)
            })
            .map(|entry| {
                Self::resolve(
                    entry,
                    ChoiceState::TimedOut,
                    "用户超时没有反馈".to_string(),
                    None,
                )
            })
            .collect()
    }

    fn resolve(
        entry: &mut Entry,
        state: ChoiceState,
        text: String,
        answer: Option<ChoiceAnswer>,
    ) -> ChoiceProjection {
        entry.card.state = state;
        entry.card.answer = answer;
        entry.delivery = Some(ChoiceDelivery {
            card: entry.card.clone(),
            text,
            system_input: state == ChoiceState::TimedOut,
        });
        entry.card.clone()
    }

    pub fn deliveries(&self) -> Vec<ChoiceDelivery> {
        self.0
            .iter()
            .filter_map(|entry| entry.delivery.clone())
            .collect()
    }

    pub fn take(&mut self, id: &str) -> Option<ChoiceDelivery> {
        let entry = self.0.iter_mut().find(|entry| entry.card.id == id)?;
        let delivery = entry.delivery.take()?;
        entry.in_flight = true;
        Some(delivery)
    }

    pub fn is_in_flight(&self, id: &str) -> bool {
        self.0
            .iter()
            .any(|entry| entry.card.id == id && entry.in_flight)
    }

    pub fn settled(&mut self, delivery: ChoiceDelivery, retry: bool) {
        if let Some(entry) = self
            .0
            .iter_mut()
            .find(|entry| entry.card.id == delivery.card.id && entry.in_flight)
        {
            entry.in_flight = false;
            if retry {
                entry.delivery = Some(delivery);
            }
        }
    }

    /// The Host could not hand a resolved card to its Turn and will not retry.
    /// The card must stop claiming the pick reached the Agent: it becomes a
    /// read-only cancellation that keeps the pick, so the user can see what
    /// they chose and ask again instead of believing the answer was delivered.
    pub fn fail_delivery(&mut self, id: &str) -> Option<ChoiceProjection> {
        let entry = self.0.iter_mut().find(|entry| entry.card.id == id)?;
        entry.in_flight = false;
        entry.delivery = None;
        entry.card.state = ChoiceState::Cancelled;
        Some(entry.card.clone())
    }

    pub fn cancel_turn(&mut self, session_id: &str, turn_id: &str) -> Vec<ChoiceProjection> {
        self.0
            .iter_mut()
            .filter(|entry| {
                entry.card.session_id == session_id
                    && entry.card.turn_id == turn_id
                    && (entry.card.state == ChoiceState::Pending
                        || entry.delivery.is_some()
                        || entry.in_flight)
            })
            .map(|entry| {
                entry.in_flight = false;
                entry.delivery = None;
                entry.card.state = ChoiceState::Cancelled;
                entry.card.clone()
            })
            .collect()
    }

    pub fn remove_session(&mut self, session_id: &str) {
        self.0.retain(|entry| entry.card.session_id != session_id);
    }
}
