use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceState {
    Pending,
    Answered,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoicePlacement {
    Working,
    Final,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChoiceProjection {
    pub id: String,
    pub session_id: String,
    pub turn_id: String,
    pub question: String,
    pub options: Vec<String>,
    pub placement: ChoicePlacement,
    pub deadline_ms: Option<u64>,
    pub state: ChoiceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<ChoiceAnswer>,
}

/// What the user picked, published with the answered card so every client can
/// show the outcome without reconstructing it from the model-visible text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceAnswer {
    pub option_index: Option<usize>,
    pub custom_text: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChoiceSelection {
    pub option_index: Option<usize>,
    pub custom_text: Option<String>,
}
