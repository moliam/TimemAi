use serde::{Deserialize, Serialize};

/// User-visible response format supported by the active Interface.
///
/// Interfaces select this at Core startup. Core owns the safe translation into
/// model instructions and never accepts arbitrary prompt text through this contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssistantResponseFormat {
    /// Compatibility value for hosts that have not declared a presentation format.
    #[default]
    Unspecified,
    Markdown,
    PlainText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InterfacePreferences {
    pub assistant_response_format: AssistantResponseFormat,
    /// Whether the active Interface can present a `choice` question and return
    /// the user's pick. Undeclared Interfaces never see the tool.
    /// Omitted while `false` so existing consumers keep their exact wire shape.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub choice_support: bool,
}

impl InterfacePreferences {
    pub const fn markdown() -> Self {
        Self {
            assistant_response_format: AssistantResponseFormat::Markdown,
            choice_support: false,
        }
    }

    pub const fn with_choice_support(mut self, enabled: bool) -> Self {
        self.choice_support = enabled;
        self
    }

    pub const fn plain_text() -> Self {
        Self {
            assistant_response_format: AssistantResponseFormat::PlainText,
            choice_support: false,
        }
    }
}
