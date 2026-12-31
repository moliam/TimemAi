use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

pub const DEFAULT_MAX_TOOL_CALLS_PER_RESPONSE: usize = 64;

/// One image attached to this turn's model input. `data` is base64 without
/// the data-URL prefix; the protocol layer wraps it per provider format.
/// `id` is a stable content-derived handle (`img_<fingerprint>`) the model
/// can name in `context_compress.keep_attachments` to keep this image live
/// across a compaction; every other image is released (see
/// `AgentCore::turn_image_attachments`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelImagePart {
    pub media_type: String,
    pub data: String,
    pub id: String,
}

impl ModelImagePart {
    pub fn new(media_type: impl Into<String>, data: impl Into<String>) -> Self {
        let data = data.into();
        let id = format!("img_{}", &crate::stable_text_fingerprint(&data)[..8]);
        Self::with_id(media_type, data, id)
    }

    /// Explicit id (restored state / tests). Empty ids are replaced by the
    /// content-derived one so a persisted record can never be id-less.
    pub fn with_id(
        media_type: impl Into<String>,
        data: impl Into<String>,
        id: impl Into<String>,
    ) -> Self {
        let data = data.into();
        let media_type = media_type.into();
        let mut id = id.into();
        if id.trim().is_empty() {
            id = format!("img_{}", &crate::stable_text_fingerprint(&data)[..8]);
        }
        Self {
            media_type,
            data,
            id,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallMode {
    #[default]
    Auto,
    Native,
    Inline,
}

impl ToolCallMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Native => "native",
            Self::Inline => "inline",
        }
    }
}

impl fmt::Display for ToolCallMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

pub fn parse_tool_call_mode(value: &str) -> Result<ToolCallMode, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(ToolCallMode::Auto),
        "native" => Ok(ToolCallMode::Native),
        "inline" => Ok(ToolCallMode::Inline),
        _ => Err("invalid_TIMEM_TOOL_CALL_MODE: expected auto, native, or inline".to_string()),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParallelToolCalls {
    #[default]
    Auto,
    Enabled,
    Disabled,
}

impl ParallelToolCalls {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}

pub fn parse_parallel_tool_calls(value: &str) -> Result<ParallelToolCalls, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(ParallelToolCalls::Auto),
        "true" | "1" | "yes" | "on" | "enabled" => Ok(ParallelToolCalls::Enabled),
        "false" | "0" | "no" | "off" | "disabled" => Ok(ParallelToolCalls::Disabled),
        _ => Err("invalid_TIMEM_PARALLEL_TOOL_CALLS: expected auto, true, or false".to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityProbeIdentity {
    /// Stable, host-owned endpoint identity. It scopes otherwise identical
    /// endpoint definitions without exposing credentials to Core or topics.
    pub endpoint_id: String,
    pub api_protocol: String,
    pub gateway: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable_thinking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedCapabilityProbe {
    pub identity: CapabilityProbeIdentity,
    pub native_supported: bool,
    pub parallel_supported: bool,
    pub observed_tool_calls: usize,
    pub reason: String,
}

/// One explicit change of first choice, shared by the Host and its latest
/// route snapshots. A configuration refresh is not a model dispatch. Copies
/// compare by identity, never by mutable state. Not persisted or sent on wire.
#[derive(Clone, Debug, Default)]
pub struct PreferredEndpointAttempt(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl PreferredEndpointAttempt {
    pub fn is_pending(&self) -> bool {
        !self.0.load(std::sync::atomic::Ordering::Acquire)
    }
}

impl PartialEq for PreferredEndpointAttempt {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PreferredEndpointAttempt {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionConfig {
    /// Stable Host-owned route identity. Unlike capability-probe metadata this
    /// is present for known native-tool endpoints too, so failover can report
    /// the actual in-flight route without guessing from mutable definitions.
    pub model_endpoint_id: Option<String>,
    /// Host generation shared by all members of a committed route. Echo it
    /// on failover so late switch notifications cannot undo a newer binding.
    /// Independent of the manual reasoning selection; never sent to a model.
    pub model_route_revision: u64,
    /// Only present on the explicitly selected first route, never a standby.
    pub preferred_attempt: Option<PreferredEndpointAttempt>,
    /// Host availability at route commit. Ordinary failover policy is
    /// unchanged; a cooled route cannot accelerate a quota retry.
    pub rate_limit_cooldown: bool,
    pub tool_call_mode: ToolCallMode,
    pub parallel_tool_calls: ParallelToolCalls,
    pub max_tool_calls_per_response: usize,
    /// Catalog/host knowledge for native function calling. `Some(true)` means
    /// supported, `Some(false)` means explicitly unsupported, and `None` means
    /// an ordinary chat endpoint whose capability must be probed.
    pub native_tools_supported: Option<bool>,
    /// Host-projected stable endpoint identity used only for strict capability
    /// cache matching. API keys and other secrets must never be placed here.
    pub capability_probe_endpoint_id: Option<String>,
    /// Host-loaded durable probe result. Core validates the complete identity
    /// before use and ignores stale or mismatched records.
    pub persisted_capability_probe: Option<PersistedCapabilityProbe>,
    /// Provider-native context compaction for this endpoint: the user's
    /// preference plus Core's durable observation of whether the endpoint
    /// accepted a compaction trigger. Off unless a Host projects it.
    pub native_compaction: crate::native_compaction::NativeCompactionConfig,
    /// The user's "allow automatic adjustment" switch for the active
    /// endpoint, projected by the Host. The Host defaults it to on; when a
    /// user opted out it is off: the `reason_effort` tool is hidden from the
    /// model and a model-issued step is rejected even if it guesses the name.
    pub reasoning_auto_adjust: bool,
    /// A new manual pick supersedes any temporary step, even when the
    /// selection is identical to the previous default.
    pub reasoning_selection_revision: u64,
}

impl InteractionConfig {
    pub fn has_pending_preference(&self) -> bool {
        self.preferred_attempt
            .as_ref()
            .is_some_and(PreferredEndpointAttempt::is_pending)
    }

    pub(crate) fn mark_preference_attempted(&self) {
        if let Some(attempt) = &self.preferred_attempt {
            attempt.0.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl Default for InteractionConfig {
    fn default() -> Self {
        Self {
            model_endpoint_id: None,
            model_route_revision: 0,
            preferred_attempt: None,
            rate_limit_cooldown: false,
            // Direct programmatic construction keeps the historical inline
            // behavior. Host configuration explicitly selects Auto so test
            // doubles and embedders never trigger unexpected network probes.
            tool_call_mode: ToolCallMode::Inline,
            parallel_tool_calls: ParallelToolCalls::Auto,
            max_tool_calls_per_response: DEFAULT_MAX_TOOL_CALLS_PER_RESPONSE,
            native_tools_supported: Some(true),
            capability_probe_endpoint_id: None,
            persisted_capability_probe: None,
            native_compaction: crate::native_compaction::NativeCompactionConfig::default(),
            reasoning_auto_adjust: false,
            reasoning_selection_revision: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Opaque assistant-message metadata carried on the first call of an exchange.
/// It is not tool input or visible assistant text. Identity prevents replay to a
/// different endpoint template after a model switch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssistantContinuation {
    pub catalog_id: String,
    pub model: String,
    pub reasoning_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeToolCall {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_continuation: Option<AssistantContinuation>,
    pub id: String,
    pub name: String,
    pub arguments: Value,
    /// The provider's exact argument representation. Retaining it makes replay
    /// lossless even when a compatible gateway accepts non-canonical JSON.
    pub raw_arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NativeToolResult {
    pub call_id: String,
    pub name: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NativeExchange {
    /// Prompt delta that was open when this provider-native exchange was created.
    /// The exchange is projected immediately after that delta in model input order.
    pub delta_id: String,
    pub assistant_text: String,
    pub calls: Vec<NativeToolCall>,
    pub results: Vec<NativeToolResult>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelInteractionRequest {
    pub rendered_prompt: String,
    /// Images attached to this turn (typically pasted/uploaded screenshots).
    /// They ride outside the rendered prompt so prompt-cache planning and the
    /// text pipeline stay unchanged; the protocol layer places them inside the
    /// user message that carries them (see `images_delta_id`).
    pub images: Vec<ModelImagePart>,
    /// Delta id of the user block the images belong to (the turn's input
    /// delta). Every round of the turn anchors the images to that same block,
    /// so the provider sees one user message that carries the images at a
    /// fixed position (stable cache prefix) instead of a fresh trailing
    /// image-only user message per round, which read as "the user sent
    /// another screenshot" to the model. `None` (inline mode or unknown
    /// anchor) falls back to appending one trailing user message.
    pub images_delta_id: Option<String>,
    /// Images the user attached to mid-turn supplements, each anchored to the
    /// user delta that supplement rendered into. Unlike the turn-start pair
    /// above there can be several groups (one per supplement); each is placed
    /// inside its own user block on every round.
    pub supplement_image_groups: Vec<(String, Vec<ModelImagePart>)>,
    /// Number of leading tool definitions that are stable built-in
    /// capabilities. Any request-scoped tools follow this cacheable prefix.
    pub static_tool_count: usize,
    pub tools: Vec<ToolDefinition>,
    pub native_exchanges: Vec<NativeExchange>,
    pub resolved_mode: ToolCallMode,
    pub parallel_tool_calls: bool,
    /// Whether the provider request should carry its parallel-tool control field.
    /// Auto fallback may omit that field for older compatible gateways while
    /// keeping native tool calling enabled.
    pub send_parallel_tool_calls: bool,
    pub tool_choice: NativeToolChoice,
    /// Core scheduling signal for an automatic threshold-triggered context
    /// compaction. Requirements v1 applies H0 normally and may boost this call;
    /// manual compaction remains at H0. v0 retains legacy behavior.
    pub critical_reasoning: bool,
    /// Model-requested offset relative to the daily level for this request
    /// (see `reasoning::resolve_daily`). Scoped to one Turn; only the
    /// `reason_effort` tool changes it. Legacy (version 0) endpoints ignore it.
    pub reasoning_adjust: i32,
    /// Visible provider-native compaction records for replay. The protocol
    /// layer replaces each record's marker block with the opaque item when
    /// the request identity matches the record; see `native_compaction`.
    pub native_compaction_replays: Vec<crate::native_compaction::NativeCompactionReplay>,
}

impl ModelInteractionRequest {
    pub fn inline(rendered_prompt: impl Into<String>) -> Self {
        Self {
            rendered_prompt: rendered_prompt.into(),
            images: Vec::new(),
            images_delta_id: None,
            supplement_image_groups: Vec::new(),
            static_tool_count: 0,
            tools: Vec::new(),
            native_exchanges: Vec::new(),
            resolved_mode: ToolCallMode::Inline,
            parallel_tool_calls: false,
            send_parallel_tool_calls: false,
            tool_choice: NativeToolChoice::Auto,
            critical_reasoning: false,
            reasoning_adjust: 0,
            native_compaction_replays: Vec::new(),
        }
    }

    pub fn is_native(&self) -> bool {
        self.resolved_mode == ToolCallMode::Native
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NativeToolChoice {
    #[default]
    Auto,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityProbeSource {
    Explicit,
    Probe,
    Cache,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractionProfile {
    pub api_protocol: String,
    pub model: String,
    pub gateway: String,
    pub requested_mode: ToolCallMode,
    pub resolved_mode: ToolCallMode,
    #[serde(default)]
    pub active_prompt_protocol: String,
    pub parallel_supported: bool,
    pub parallel_enabled: bool,
    pub source: CapabilityProbeSource,
    pub reason: String,
    pub probe_latency_ms: Option<u64>,
    pub observed_tool_calls: usize,
}
