use crate::reasoning::EffectiveReasoning;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::response_protocol::KNOWN_PROMPT_BOUNDARIES;
use crate::tool_schema_renderer::{render_tool_input_schema, ToolSchemaDialect};
use crate::{
    plan_prompt_cache, redact_value, stable_text_fingerprint, CacheControl, CoreProfile,
    LlmResponse, ModelImagePart, ModelInteractionRequest, NativeToolCall, PromptBlock,
    PromptBlockRole, ResponseProtocolKind, ToolDefinition, UsageStats,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiProtocol {
    OpenAiCompatible,
    OpenAiResponses,
    Anthropic,
}

impl ApiProtocol {
    pub fn label(&self) -> &'static str {
        match self {
            ApiProtocol::OpenAiCompatible => "openai-compatible",
            ApiProtocol::OpenAiResponses => "openai-responses",
            ApiProtocol::Anthropic => "anthropic",
        }
    }
}

pub fn parse_api_protocol(value: &str) -> Result<ApiProtocol, String> {
    match value.trim().to_lowercase().as_str() {
        "openai" | "openai-compatible" | "openai_compatible" | "chat-completions"
        | "chat_completions" => Ok(ApiProtocol::OpenAiCompatible),
        "openai-responses" | "openai_responses" | "responses" => Ok(ApiProtocol::OpenAiResponses),
        "anthropic" | "claude" | "messages" => Ok(ApiProtocol::Anthropic),
        other => Err(format!(
            "invalid_api_protocol: {other}; expected openai-compatible, openai-responses, or anthropic"
        )),
    }
}

pub fn default_api_protocol() -> ApiProtocol {
    ApiProtocol::OpenAiCompatible
}

pub fn default_model() -> &'static str {
    "qwen-plus"
}

pub fn is_default_model(model: &str) -> bool {
    model.trim() == default_model()
}

pub fn default_base_url(api_protocol: &ApiProtocol) -> &'static str {
    match api_protocol {
        ApiProtocol::OpenAiCompatible => "https://dashscope.aliyuncs.com/compatible-mode/v1",
        ApiProtocol::OpenAiResponses => "https://api.openai.com/v1",
        ApiProtocol::Anthropic => "https://api.anthropic.com",
    }
}

pub fn is_default_base_url(api_protocol: &ApiProtocol, base_url: &str) -> bool {
    base_url.trim_end_matches('/') == default_base_url(api_protocol).trim_end_matches('/')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelServiceConfig {
    pub model: String,
    pub base_url: String,
    pub api_key: String,
    pub http_headers: BTreeMap<String, String>,
    pub request_fields: BTreeMap<String, Value>,
    pub timeout_secs: u64,
    pub max_llm_output_tokens: u32,
    pub max_llm_input_tokens: u32,
    pub api_protocol: ApiProtocol,
    pub response_protocol: ResponseProtocolKind,
    pub interaction: crate::InteractionConfig,
    pub openai_compatible: OpenAiCompatibleOptions,
    pub http_transport: ModelHttpTransportOptions,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelHttpTransportOptions {
    /// Follow redirects that change scheme, host, or effective port. Disabled by default.
    pub allow_cross_origin_redirects: bool,
    /// Optional PEM-encoded private CA certificate(s) trusted only by this model client.
    pub private_ca_pem: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OpenAiCompatibleCacheMode {
    #[default]
    Auto,
    Off,
    Ephemeral,
}

impl OpenAiCompatibleCacheMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::Ephemeral => "ephemeral",
        }
    }
}

pub fn parse_openai_compatible_cache_mode(
    value: &str,
) -> Result<OpenAiCompatibleCacheMode, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(OpenAiCompatibleCacheMode::Auto),
        "off" => Ok(OpenAiCompatibleCacheMode::Off),
        "ephemeral" => Ok(OpenAiCompatibleCacheMode::Ephemeral),
        _ => Err("invalid_TIMEM_OPENAI_CACHE_MODE: expected auto, off, or ephemeral".to_string()),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenAiCompatibleOptions {
    pub catalog_id: Option<String>,
    pub requirements: crate::model_requirements::EndpointRequirements,
    pub enable_thinking: Option<bool>,
    pub reasoning_effort: Option<String>,
    pub stream: bool,
    pub cache_mode: OpenAiCompatibleCacheMode,
}

impl ModelServiceConfig {
    pub fn core_profile(&self) -> CoreProfile {
        CoreProfile {
            model: self.model.clone(),
        }
    }

    pub fn endpoint(&self) -> String {
        match self.api_protocol {
            ApiProtocol::OpenAiCompatible => {
                format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
            }
            ApiProtocol::OpenAiResponses => {
                format!("{}/responses", self.base_url.trim_end_matches('/'))
            }
            ApiProtocol::Anthropic => {
                let base = self.base_url.trim_end_matches('/');
                if base.ends_with("/v1") {
                    format!("{}/messages", base)
                } else {
                    format!("{}/v1/messages", base)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPromptRole {
    System,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCacheControl {
    None,
    Ephemeral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPromptBlock {
    pub role: ModelPromptRole,
    pub text: String,
    pub cache: ModelCacheControl,
}

/// Whether the outgoing payload explicitly enables reasoning. Provider defaults
/// without an explicit request are unknown and must not be advertised as enabled.
pub fn request_uses_reasoning(body: &Value) -> bool {
    if body.get("enable_thinking").and_then(Value::as_bool) == Some(false)
        || body.pointer("/thinking/type").and_then(Value::as_str) == Some("disabled")
    {
        return false;
    }
    body.get("enable_thinking").and_then(Value::as_bool) == Some(true)
        || matches!(
            body.pointer("/thinking/type").and_then(Value::as_str),
            Some("enabled" | "adaptive")
        )
        || [
            body.get("reasoning_effort"),
            body.pointer("/reasoning/effort"),
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|effort| {
            matches!(
                effort,
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedModelRequest {
    pub critical_reasoning: bool,
    /// Model-requested offset relative to H0 that produced `body`; kept so the
    /// transport can re-validate the wire against the same demand.
    pub reasoning_adjust: i32,
    pub body: Value,
    pub prompt_cache_plan: Value,
    pub structured_output: StructuredOutputHint,
    pub cache_wire_mode: String,
    pub cache_mark_count: usize,
    pub cache_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedModelHttpRequest {
    pub endpoint: String,
    pub headers: Vec<(String, String)>,
    pub model_request: PreparedModelRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelHttpResponseInterpretation {
    pub status: u16,
    pub raw_json: Value,
    pub result: Result<LlmResponse, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredOutputHint {
    None,
    JsonObject,
}

pub const REASONING_EFFORT_DISABLED: &str = "disabled";

pub fn plan_structured_output(config: &ModelServiceConfig) -> StructuredOutputHint {
    if config.response_protocol != ResponseProtocolKind::Json {
        return StructuredOutputHint::None;
    }
    match config.api_protocol {
        ApiProtocol::OpenAiCompatible => StructuredOutputHint::JsonObject,
        _ => StructuredOutputHint::None,
    }
}

pub fn build_model_request(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
    structured_output: StructuredOutputHint,
) -> Value {
    build_model_request_with_reasoning(config, blocks, structured_output, false)
}

pub fn build_model_request_with_reasoning(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
    structured_output: StructuredOutputHint,
    critical_reasoning: bool,
) -> Value {
    build_model_request_with_reasoning_adjusted(
        config,
        blocks,
        structured_output,
        critical_reasoning,
        0,
    )
}

/// `reasoning_adjust` is the model-requested offset relative to H0; see
/// `model_requirements::resolve_reasoning`.
pub fn build_model_request_with_reasoning_adjusted(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
    structured_output: StructuredOutputHint,
    critical_reasoning: bool,
    reasoning_adjust: i32,
) -> Value {
    let reasoning =
        crate::model_requirements::resolve_reasoning(config, critical_reasoning, reasoning_adjust);
    build_model_request_with_policy(config, blocks, structured_output, &reasoning)
}

/// Semantic entry point for callers that already resolved their reasoning policy.
/// Legacy settings and scheduling flags are not interpreted by protocol adapters.
pub fn build_model_request_with_policy(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
    structured_output: StructuredOutputHint,
    reasoning: &EffectiveReasoning,
) -> Value {
    let mut body = match config.api_protocol {
        ApiProtocol::OpenAiCompatible => {
            build_openai_compatible_request(config, blocks, structured_output)
        }
        ApiProtocol::OpenAiResponses => build_openai_responses_request(config, blocks),
        ApiProtocol::Anthropic => build_anthropic_request(config, blocks),
    };
    if let Some(object) = body.as_object_mut() {
        object.extend(config.request_fields.clone());
    }
    crate::model_payload::apply_reasoning(config, &mut body, reasoning);
    body
}

pub fn prepare_model_request(
    config: &ModelServiceConfig,
    rendered_prompt: &str,
) -> PreparedModelRequest {
    prepare_model_request_with_reasoning(config, rendered_prompt, false)
}

pub fn prepare_model_request_with_reasoning(
    config: &ModelServiceConfig,
    rendered_prompt: &str,
    critical_reasoning: bool,
) -> PreparedModelRequest {
    prepare_model_request_with_reasoning_adjusted(config, rendered_prompt, critical_reasoning, 0)
}

/// The transport-level entry point for one interaction; `reasoning_adjust` is
/// the model-requested offset carried by `ModelInteractionRequest`.
pub fn prepare_model_request_with_reasoning_adjusted(
    config: &ModelServiceConfig,
    rendered_prompt: &str,
    critical_reasoning: bool,
    reasoning_adjust: i32,
) -> PreparedModelRequest {
    let prompt_blocks = plan_prompt_cache(rendered_prompt);
    let structured_output = plan_structured_output(config);
    let model_blocks = model_prompt_blocks(&prompt_blocks);
    let mut body = build_model_request_with_reasoning_adjusted(
        config,
        &model_blocks,
        structured_output,
        critical_reasoning,
        reasoning_adjust,
    );
    if config.api_protocol == ApiProtocol::Anthropic {
        enforce_anthropic_cache_control_limit(&mut body);
    }
    let cache_mark_count = count_cache_control_marks(&body);
    PreparedModelRequest {
        critical_reasoning,
        reasoning_adjust,
        body,
        prompt_cache_plan: prompt_cache_plan_audit(&prompt_blocks),
        structured_output,
        cache_wire_mode: cache_wire_mode(config).to_string(),
        cache_mark_count,
        cache_fallback: false,
    }
}

pub fn prepare_model_http_request(
    config: &ModelServiceConfig,
    rendered_prompt: &str,
) -> PreparedModelHttpRequest {
    PreparedModelHttpRequest {
        endpoint: config.endpoint(),
        headers: model_http_headers(config),
        model_request: prepare_model_request(config, rendered_prompt),
    }
}

pub fn prepare_model_interaction_http_request(
    config: &ModelServiceConfig,
    interaction: &ModelInteractionRequest,
) -> PreparedModelHttpRequest {
    let mut request = PreparedModelHttpRequest {
        endpoint: config.endpoint(),
        headers: model_http_headers(config),
        model_request: prepare_model_request_with_reasoning_adjusted(
            config,
            &interaction.rendered_prompt,
            interaction.critical_reasoning,
            interaction.reasoning_adjust,
        ),
    };
    if interaction.is_native() {
        apply_native_interaction(config, &mut request.model_request.body, interaction);
        if config.api_protocol == ApiProtocol::Anthropic {
            enforce_anthropic_cache_control_limit(&mut request.model_request.body);
        }
        request.model_request.cache_mark_count =
            count_cache_control_marks(&request.model_request.body);
        request.model_request.structured_output = StructuredOutputHint::None;
        request
            .model_request
            .body
            .as_object_mut()
            .map(|body| body.remove("response_format"));
    }
    if !interaction.images.is_empty() {
        attach_interaction_images(
            &mut request.model_request.body,
            config.api_protocol,
            interaction.is_native(),
            &interaction.images,
            interaction.images_delta_id.as_deref(),
        );
    }
    // Mid-turn supplement images ride their own user blocks. The anchor is
    // always known, so a group whose delta was compacted away is appended as
    // a trailing image message instead of silently disappearing.
    for (delta_id, images) in &interaction.supplement_image_groups {
        attach_interaction_images(
            &mut request.model_request.body,
            config.api_protocol,
            interaction.is_native(),
            images,
            Some(delta_id.as_str()),
        );
    }
    request
}

/// Place this turn's images inside the user message that carries them.
///
/// `interaction.images_delta_id` names the turn's input delta. Anchoring the
/// image parts to that exact user block keeps every round of the turn byte-
/// identical up to and including the image (stable provider cache prefix) and,
/// more importantly, stops presenting the model with a fresh trailing
/// image-only user message on every round: that read as "the user sent
/// another screenshot" and made the model re-acknowledge the screenshot in
/// each round.
///
/// When the anchor names a delta the body no longer carries (a compaction
/// discarded it), the image is re-attached at a **stable position** in native
/// mode: right after the compaction-summary delta and its exchanges, before
/// the live history. That position is identical on every later round of the
/// turn (it sits in the cached prefix) and it never reads as the newest user
/// message. Without an anchor (inline mode) the images fall back to one
/// trailing user message after text/native assembly.
const COMPACTED_IMAGE_ANCHOR_NOTE: &str = "The image part(s) in this message were attached by the user earlier in this turn; context compaction removed the block that carried them, so they are re-attached here. They are not a new upload.";

fn attach_interaction_images(
    body: &mut Value,
    protocol: ApiProtocol,
    is_native: bool,
    images: &[ModelImagePart],
    anchor: Option<&str>,
) {
    let data_urls = images
        .iter()
        .map(|image| format!("data:{};base64,{}", image.media_type, image.data))
        .collect::<Vec<_>>();
    let image_parts = match protocol {
        ApiProtocol::OpenAiCompatible => data_urls
            .into_iter()
            .map(|url| json!({"type": "image_url", "image_url": {"url": url}}))
            .collect::<Vec<_>>(),
        ApiProtocol::OpenAiResponses => data_urls
            .into_iter()
            .map(|url| json!({"type": "input_image", "image_url": url}))
            .collect::<Vec<_>>(),
        ApiProtocol::Anthropic => images
            .iter()
            .map(|image| {
                json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": image.media_type,
                        "data": image.data,
                    },
                })
            })
            .collect::<Vec<_>>(),
    };
    let anchored =
        anchor.is_some_and(|anchor| anchor_image_parts(body, protocol, anchor, &image_parts));
    if anchored {
        return;
    }
    // An anchor that names a delta the body no longer carries (compaction
    // replaced the block that held it) must not leave an unexplained
    // image-only message at the tail: the model would read it as a new
    // screenshot the user just sent. Name the re-attachment instead, and in
    // native mode place it at the stable re-attachment slot (see
    // `reattached_image_insert_index`). The anchor-less fallback (inline
    // mode) keeps the legacy trailing shape.
    let image_parts = if anchor.is_some() {
        let mut parts = vec![match protocol {
            ApiProtocol::OpenAiResponses => json!({
                "type": "input_text",
                "text": COMPACTED_IMAGE_ANCHOR_NOTE,
            }),
            _ => json!({ "type": "text", "text": COMPACTED_IMAGE_ANCHOR_NOTE }),
        }];
        parts.extend(image_parts);
        parts
    } else {
        image_parts
    };
    let image_message = json!({"role": "user", "content": image_parts});
    // Inline mode renders the whole prompt as one user text, so there is no
    // "newest message" for a trailing image to impersonate; it keeps the
    // legacy shape.
    let insert_index =
        (anchor.is_some() && is_native).then(|| reattached_image_insert_index(body, protocol));
    match protocol {
        ApiProtocol::OpenAiResponses => {
            let input = openai_responses_input_array(body);
            match insert_index {
                Some(index) if index < input.len() => input.insert(index, image_message),
                _ => input.push(image_message),
            }
        }
        ApiProtocol::OpenAiCompatible => {
            let messages = body
                .as_object_mut()
                .and_then(|body| body.get_mut("messages"))
                .and_then(Value::as_array_mut)
                .expect("chat body must keep a messages array");
            match insert_index {
                Some(index) if index < messages.len() => messages.insert(index, image_message),
                _ => messages.push(image_message),
            }
        }
        ApiProtocol::Anthropic => {
            let messages = body
                .as_object_mut()
                .and_then(|body| body.get_mut("messages"))
                .and_then(Value::as_array_mut)
                .expect("anthropic body must keep a messages array");
            if is_native {
                match insert_index {
                    Some(index) if index < messages.len() => messages.insert(index, image_message),
                    _ => {
                        // Native history already contains consecutive user
                        // messages (tool results followed by pending deltas);
                        // one more trailing user message keeps the marked
                        // cache prefix untouched.
                        messages.push(image_message)
                    }
                }
            } else {
                // Inline builds exactly one user message; Anthropic requires
                // alternating roles, so the image parts join that message.
                let last = messages
                    .last_mut()
                    .and_then(|message| message.get_mut("content"))
                    .and_then(Value::as_array_mut)
                    .expect("anthropic inline user content array");
                last.extend(
                    image_message
                        .get("content")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
        }
    }
}

/// Where a re-attached (anchor compacted away) image message goes in the
/// native item list so it is both stable across rounds and never the newest
/// user message.
///
/// Native items alternate between delta items (text opening with
/// `[BEGIN DELTA delta_id: X]`) and the exchanges that follow them. The
/// compaction summary is an assistant slice inside its own delta item, which
/// also carries the runtime notes re-injected after the compaction. The
/// stable slot is right after that delta's exchanges, i.e. in front of the
/// next delta item (the live history) — or before the response trailer /
/// at the end when nothing follows.
///
/// Without a compaction summary the anchor cannot be legitimately missing,
/// so the slot degrades to right after the first user delta item (still
/// before the live history) and, failing that, to the end of the list.
fn reattached_image_insert_index(body: &Value, protocol: ApiProtocol) -> usize {
    let empty: Vec<Value> = Vec::new();
    let items: &[Value] = match protocol {
        ApiProtocol::OpenAiResponses => body
            .get("input")
            .and_then(Value::as_array)
            .unwrap_or(&empty),
        _ => body
            .get("messages")
            .and_then(Value::as_array)
            .unwrap_or(&empty),
    };
    let item_text = |item: &Value| -> String {
        match protocol {
            ApiProtocol::OpenAiResponses => item
                .get("content")
                .and_then(Value::as_array)
                .and_then(|parts| parts.first())
                .and_then(|part| part.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            ApiProtocol::OpenAiCompatible => item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            ApiProtocol::Anthropic => item
                .get("content")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
        }
    };
    // Runtime slots are not user-history anchors, even when an instruction
    // file quotes the compaction summary syntax.
    let is_history = |text: &str| {
        prompt_delta_id(text).is_some_and(|id| {
            !id.starts_with(crate::prompt_render::RESIDENT_PREFIX) && !id.starts_with("temp_")
        })
    };
    let is_summary_delta = |item: &Value| -> bool {
        let role = item.get("role").and_then(Value::as_str);
        if role != Some("user") {
            return false;
        }
        let text = item_text(item);
        is_history(&text)
            && (text.contains("(context compression summary)")
                || text.contains("kind=\"context_compression_summary\""))
    };
    let is_user_delta = |item: &Value| -> bool {
        item.get("role").and_then(Value::as_str) == Some("user")
            && prompt_delta_id(&item_text(item)).is_some()
    };
    let is_trailer = |item: &Value| -> bool {
        item.get("role").and_then(Value::as_str) == Some("user")
            && crate::prompt_render::is_native_completion_trailer(&item_text(item))
    };
    let anchor = items.iter().rposition(is_summary_delta).or_else(|| {
        items
            .iter()
            .position(|item| is_user_delta(item) && is_history(&item_text(item)))
    });
    let Some(anchor) = anchor else {
        return items.len();
    };
    // Skip the exchanges (assistant / tool / function_call_output items, all
    // non-user or non-delta) that belong to the anchor delta, and any image
    // message already placed there by an earlier group; stop in front of the
    // next user delta item or the response trailer. Groups inserted in
    // sequence therefore keep their order instead of reversing.
    let mut index = anchor + 1;
    while index < items.len() && !is_user_delta(&items[index]) && !is_trailer(&items[index]) {
        index += 1;
    }
    index
}

/// A rendered user block starts with `[BEGIN DELTA delta_id: <id>]` (or the
/// XML `<prompt_delta id="...">` form); `prompt_delta_id` reads that id.
/// An item that carries several blocks (the inline protocols render the whole
/// prompt as one user item) also matches when the delta opens a line inside
/// the text, so a mid-turn supplement's images anchor to the item that holds
/// the supplement text instead of trailing as a new image-only message.
fn block_carries_delta(text: &str, delta_id: &str) -> bool {
    if prompt_delta_id(text).is_some_and(|block_delta| block_delta == delta_id) {
        return true;
    }
    text.lines().any(|line| {
        line.trim_start().starts_with("[BEGIN DELTA delta_id:")
            && prompt_delta_id(line) == Some(delta_id.to_string())
    })
}

/// Insert the image parts right after the text of the user item that opens
/// with the anchored delta. Returns `false` when no item matches so the
/// caller can fall back to the trailing message.
/// The `input` array of an OpenAI Responses body. The inline protocol renders
/// `input` as one string; images need per-item placement, so the string is
/// normalized into a single user item first (the native protocol already
/// renders items).
fn openai_responses_input_array(body: &mut Value) -> &mut Vec<Value> {
    let input = body
        .as_object_mut()
        .and_then(|body| body.get_mut("input"))
        .expect("responses body must keep an input field");
    if !input.is_array() {
        let text = input.take();
        *input = Value::Array(Vec::from([json!({
            "role": "user",
            "content": [{ "type": "input_text", "text": text}],
        })]));
    }
    input.as_array_mut().expect("responses input array")
}

fn anchor_image_parts(
    body: &mut Value,
    protocol: ApiProtocol,
    delta_id: &str,
    image_parts: &[Value],
) -> bool {
    match protocol {
        ApiProtocol::OpenAiCompatible => {
            let messages = body
                .as_object_mut()
                .and_then(|body| body.get_mut("messages"))
                .and_then(Value::as_array_mut)
                .expect("chat body must keep a messages array");
            // Only a user message may carry the anchored delta. The system
            // prompt quotes the delta marker as a worked example
            // ("Prompt delta example: [BEGIN DELTA delta_id: pd_1]"), and a
            // fresh session's first turn really is pd_1, so a role-blind
            // search anchored the turn's images onto the system message.
            let Some(message) = messages.iter_mut().find(|message| {
                message.get("role").and_then(Value::as_str) == Some("user")
                    && message
                        .get("content")
                        .and_then(Value::as_str)
                        .is_some_and(|text| block_carries_delta(text, delta_id))
            }) else {
                return false;
            };
            let text = message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let mut parts = vec![json!({"type": "text", "text": text})];
            parts.extend(image_parts.iter().cloned());
            message["content"] = Value::Array(parts);
            true
        }
        ApiProtocol::OpenAiResponses => {
            let input = openai_responses_input_array(body);
            let item_text = |item: &Value| {
                item.get("content")
                    .and_then(Value::as_array)
                    .and_then(|parts| parts.first())
                    .and_then(|part| part.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            // Same role restriction as the chat protocol: the instructions
            // item may quote the delta marker example.
            let Some(item) = input.iter_mut().find(|item| {
                item.get("role").and_then(Value::as_str) == Some("user")
                    && block_carries_delta(&item_text(item), delta_id)
            }) else {
                return false;
            };
            item.get_mut("content")
                .and_then(Value::as_array_mut)
                .expect("responses user item content array")
                .extend(image_parts.iter().cloned());
            true
        }
        ApiProtocol::Anthropic => {
            let messages = body
                .as_object_mut()
                .and_then(|body| body.get_mut("messages"))
                .and_then(Value::as_array_mut)
                .expect("anthropic body must keep a messages array");
            for message in messages.iter_mut() {
                if message.get("role").and_then(Value::as_str) != Some("user") {
                    continue;
                }
                let Some(content) = message.get_mut("content").and_then(Value::as_array_mut) else {
                    continue;
                };
                let anchored = content.iter().any(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|text| block_carries_delta(text, delta_id))
                });
                if anchored {
                    content.extend(image_parts.iter().cloned());
                    return true;
                }
            }
            false
        }
    }
}

/// Replace image part payloads with bounded placeholders so multimodal audit
/// events stay readable and bounded.
fn redact_image_payloads_for_audit(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let image_part = map
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "image_url" | "input_image" | "image"));
            let mut next = serde_json::Map::new();
            for (key, val) in map {
                let redacted = if image_part && matches!(key.as_str(), "image_url" | "source") {
                    match val {
                        Value::String(url) if url.starts_with("data:") => Value::String(format!(
                            "[data image redacted; {} chars]",
                            url.chars().count()
                        )),
                        Value::Object(map) => {
                            let mut map = map.clone();
                            for nested_key in ["url", "data"] {
                                if let Some(payload) = map.get(nested_key).and_then(Value::as_str) {
                                    if payload.starts_with("data:")
                                        || (nested_key == "data" && !payload.is_empty())
                                    {
                                        map.insert(
                                            nested_key.to_string(),
                                            Value::String(format!(
                                                "[image payload redacted; {} chars]",
                                                payload.chars().count()
                                            )),
                                        );
                                    }
                                }
                            }
                            Value::Object(map)
                        }
                        other => other.clone(),
                    }
                } else {
                    redact_image_payloads_for_audit(val)
                };
                next.insert(key.clone(), redacted);
            }
            Value::Object(next)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(redact_image_payloads_for_audit).collect())
        }
        other => other.clone(),
    }
}

fn apply_native_interaction(
    config: &ModelServiceConfig,
    body: &mut Value,
    interaction: &ModelInteractionRequest,
) {
    // Catalog-documented `required` rejections (Kimi coding Responses, K2 chat)
    // answer 400 on the wire field; downgrade to auto and let the textual
    // compression trailer carry the must-call-tool semantics instead.
    let tool_choice = if interaction.tool_choice == crate::NativeToolChoice::Required
        && !crate::model_catalog::supports_required_tool_choice(config)
    {
        crate::NativeToolChoice::Auto
    } else {
        interaction.tool_choice
    };
    match config.api_protocol {
        ApiProtocol::OpenAiCompatible => {
            body["tools"] = Value::Array(
                interaction
                    .tools
                    .iter()
                    .map(openai_chat_tool_definition)
                    .collect(),
            );
            body["tool_choice"] = json!(native_tool_choice_label(tool_choice));
            if interaction.send_parallel_tool_calls {
                body["parallel_tool_calls"] = json!(interaction.parallel_tool_calls);
            }
            if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
                append_openai_chat_exchanges(config, messages, interaction);
            }
        }
        ApiProtocol::OpenAiResponses => {
            body["tools"] = Value::Array(
                interaction
                    .tools
                    .iter()
                    .map(openai_responses_tool_definition)
                    .collect(),
            );
            body["tool_choice"] = json!(native_tool_choice_label(tool_choice));
            if interaction.send_parallel_tool_calls {
                body["parallel_tool_calls"] = json!(interaction.parallel_tool_calls);
            }
            let mut input = match body.get("input") {
                Some(Value::Array(items)) => items.clone(),
                Some(Value::String(text)) => vec![json!({
                    "role": "user",
                    "content": [{"type": "input_text", "text": text}],
                })],
                _ => Vec::new(),
            };
            append_openai_responses_exchanges(config, &mut input, interaction);
            body["input"] = Value::Array(input);
        }
        ApiProtocol::Anthropic => {
            let mut tools = interaction
                .tools
                .iter()
                .map(anthropic_tool_definition)
                .collect::<Vec<_>>();
            mark_anthropic_static_tool_prefix(&mut tools, interaction.static_tool_count);
            body["tools"] = Value::Array(tools);
            body["tool_choice"] = if interaction.send_parallel_tool_calls {
                json!({
                    "type": anthropic_tool_choice_label(tool_choice),
                    "disable_parallel_tool_use": !interaction.parallel_tool_calls,
                })
            } else {
                json!({
                    "type": anthropic_tool_choice_label(tool_choice),
                })
            };
            if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
                append_anthropic_exchanges(messages, interaction);
            }
        }
    }
}

/// Session Insights only. Count the replay that survived request assembly, not
/// the exchange store: an absent owner or a provider checkpoint can omit calls.
/// Like tool_schema, price the fields, not JSON framing. Never scan user text,
/// image data, opaque checkpoints or provider-only reasoning as tool history.
pub(crate) fn native_history_chars(
    protocol: ApiProtocol,
    body: &Value,
) -> crate::prompt_render::CharCounts {
    use crate::prompt_render::CharCounts;
    let mut chars = CharCounts::default();
    let mut add = |field: &Value| {
        if let Some(text) = field.as_str() {
            chars.add(CharCounts::of(text));
        }
    };
    let items = match protocol {
        ApiProtocol::OpenAiResponses => &body["input"],
        _ => &body["messages"],
    };
    for item in items.as_array().into_iter().flatten() {
        let assistant = item["role"] == "assistant";
        match protocol {
            ApiProtocol::OpenAiCompatible if assistant => {
                add(&item["content"]);
                for call in item["tool_calls"].as_array().into_iter().flatten() {
                    add(&call["id"]);
                    add(&call["function"]["name"]);
                    add(&call["function"]["arguments"]);
                }
            }
            ApiProtocol::OpenAiCompatible => {
                if item["role"] == "tool" {
                    add(&item["tool_call_id"]);
                    add(&item["content"]);
                }
            }
            ApiProtocol::OpenAiResponses => match item["type"].as_str() {
                Some("function_call") => {
                    add(&item["call_id"]);
                    add(&item["name"]);
                    add(&item["arguments"]);
                }
                Some("function_call_output") => {
                    add(&item["call_id"]);
                    add(&item["output"]);
                }
                _ if assistant => {
                    for part in item["content"].as_array().into_iter().flatten() {
                        add(&part["text"]);
                    }
                }
                _ => {}
            },
            ApiProtocol::Anthropic => {
                for part in item["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("text") if assistant => add(&part["text"]),
                        Some("tool_use") => {
                            add(&part["id"]);
                            add(&part["name"]);
                            // Anthropic sends a JSON value rather than raw_arguments.
                            add(&Value::String(part["input"].to_string()));
                        }
                        Some("tool_result") => {
                            add(&part["tool_use_id"]);
                            add(&part["content"]);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    chars
}

fn native_tool_choice_label(choice: crate::NativeToolChoice) -> &'static str {
    match choice {
        crate::NativeToolChoice::Auto => "auto",
        crate::NativeToolChoice::Required => "required",
    }
}

fn anthropic_tool_choice_label(choice: crate::NativeToolChoice) -> &'static str {
    match choice {
        crate::NativeToolChoice::Auto => "auto",
        crate::NativeToolChoice::Required => "any",
    }
}

// Native mode lists builtin tool names in the static prompt and leaves their
// descriptions to the provider tool definitions, so every tool (static or
// dynamic) must carry its description here. Dropping it for static tools left
// builtins with no model-visible documentation at all.
fn openai_chat_tool_definition(tool: &ToolDefinition) -> Value {
    let function = serde_json::Map::from_iter([
        ("name".to_string(), json!(tool.name)),
        ("description".to_string(), json!(tool.description)),
        (
            "parameters".to_string(),
            render_tool_input_schema(&tool.input_schema, ToolSchemaDialect::OpenAi),
        ),
    ]);
    json!({"type": "function", "function": function})
}

fn openai_responses_tool_definition(tool: &ToolDefinition) -> Value {
    let definition = serde_json::Map::from_iter([
        ("type".to_string(), json!("function")),
        ("name".to_string(), json!(tool.name)),
        ("description".to_string(), json!(tool.description)),
        (
            "parameters".to_string(),
            render_tool_input_schema(&tool.input_schema, ToolSchemaDialect::OpenAi),
        ),
    ]);
    Value::Object(definition)
}

fn anthropic_tool_definition(tool: &ToolDefinition) -> Value {
    let definition = serde_json::Map::from_iter([
        ("name".to_string(), json!(tool.name)),
        ("description".to_string(), json!(tool.description)),
        (
            "input_schema".to_string(),
            render_tool_input_schema(&tool.input_schema, ToolSchemaDialect::AnthropicBedrock),
        ),
    ]);
    Value::Object(definition)
}

fn mark_anthropic_static_tool_prefix(tools: &mut [Value], static_tool_count: usize) {
    let Some(last_static) = static_tool_count
        .checked_sub(1)
        .and_then(|index| tools.get_mut(index))
    else {
        return;
    };
    if let Some(tool) = last_static.as_object_mut() {
        tool.insert("cache_control".to_string(), json!({"type": "ephemeral"}));
    }
}

fn prompt_delta_id(text: &str) -> Option<String> {
    KNOWN_PROMPT_BOUNDARIES
        .iter()
        .find_map(|boundaries| boundaries.parse_delta_id(text))
}

fn exchanges_for_delta<'a>(
    interaction: &'a ModelInteractionRequest,
    delta_id: &'a str,
) -> impl Iterator<Item = &'a crate::NativeExchange> + 'a {
    interaction
        .native_exchanges
        .iter()
        .filter(move |exchange| exchange.delta_id == delta_id)
}

fn provider_safe_tool_name(name: &str) -> Cow<'_, str> {
    const MAX_LEN: usize = 64;
    if !name.is_empty()
        && name.len() <= MAX_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        Cow::Borrowed(name)
    } else {
        Cow::Borrowed("unsupported_tool")
    }
}

fn openai_chat_exchange_messages(
    config: &ModelServiceConfig,
    exchange: &crate::NativeExchange,
) -> Vec<Value> {
    let mut messages = vec![
        json!({"role":"assistant","content":optional_text(&exchange.assistant_text),"tool_calls":exchange.calls.iter().map(|call| json!({"id":call.id,"type":"function","function":{"name":provider_safe_tool_name(&call.name),"arguments":call.raw_arguments}})).collect::<Vec<_>>()}),
    ];
    if crate::model_catalog::chat_preserves_reasoning(config) {
        if let Some(metadata) = exchange
            .calls
            .first()
            .and_then(|call| call.assistant_continuation.as_ref())
        {
            if crate::endpoint_wire::continuation_identity(config).as_deref()
                == Some(metadata.catalog_id.as_str())
                && config.model == metadata.model
            {
                messages[0]["reasoning_content"] = json!(metadata.reasoning_content);
            }
        }
    }
    messages.extend(exchange.results.iter().map(
        |result| json!({"role":"tool","tool_call_id":result.call_id,"content":result.content}),
    ));
    messages
}

fn append_openai_chat_exchanges(
    config: &ModelServiceConfig,
    messages: &mut Vec<Value>,
    interaction: &ModelInteractionRequest,
) {
    let original = std::mem::take(messages);
    let mut ordered = Vec::new();
    let mut tail = Vec::new();
    for message in original {
        let text = message
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if crate::prompt_render::is_native_completion_trailer(text) {
            tail.push(message);
            continue;
        }
        let delta_id = prompt_delta_id(text);
        ordered.push(message);
        if let Some(delta_id) = delta_id {
            for exchange in exchanges_for_delta(interaction, &delta_id) {
                ordered.extend(openai_chat_exchange_messages(config, exchange));
            }
        }
    }
    ordered.extend(tail);
    *messages = ordered;
}

fn openai_responses_exchange_items(exchange: &crate::NativeExchange) -> Vec<Value> {
    let mut items = Vec::new();
    if !exchange.assistant_text.trim().is_empty() {
        items.push(json!({"role":"assistant","content":[{"type":"output_text","text":exchange.assistant_text}]}));
    }
    items.extend(exchange.calls.iter().map(|call| json!({"type":"function_call","call_id":call.id,"name":provider_safe_tool_name(&call.name),"arguments":call.raw_arguments})));
    items.extend(exchange.results.iter().map(|result| json!({"type":"function_call_output","call_id":result.call_id,"output":result.content})));
    items
}

fn append_openai_responses_exchanges(
    config: &ModelServiceConfig,
    input: &mut Vec<Value>,
    interaction: &ModelInteractionRequest,
) {
    let blocks = plan_prompt_cache(&interaction.rendered_prompt);
    // An opaque compaction item is readable only by the endpoint identity
    // that produced it; for any other identity the marker stays a message.
    let request_identity = crate::native_compaction::native_compaction_identity(config);
    let replay = interaction
        .native_compaction_replays
        .iter()
        .find(|replay| replay.identity == request_identity);
    let mut ordered = Vec::new();
    let mut tail = Vec::new();
    for block in blocks
        .into_iter()
        .filter(|block| block.role == PromptBlockRole::User)
    {
        let delta_id = prompt_delta_id(&block.text);
        if let Some(replay) = replay {
            if delta_id.as_deref() == Some(replay.record_delta_id.as_str()) {
                ordered.push(replay.item.clone());
                // Cache planning deliberately keeps resident markers quoted in
                // history inside their parent block. Only this Core-owned record
                // has a trusted suffix: replace the marker, not its residents.
                if let Some(start) = block
                    .text
                    .match_indices('\n')
                    .map(|(i, _)| i + 1)
                    .find(|&i| {
                        let line = block.text[i..].lines().next().unwrap_or_default();
                        prompt_delta_id(line)
                            .is_some_and(|id| id.starts_with(crate::prompt_render::RESIDENT_PREFIX))
                    })
                {
                    ordered.push(json!({"role":"user","content":[{"type":"input_text","text":&block.text[start..]}]}));
                }
                continue;
            }
            if delta_id
                .as_deref()
                .is_some_and(|id| replay.covered_delta_ids.contains(id))
            {
                // Covered history is folded into the item; neither its empty
                // boundary nor its native exchanges may be replayed.
                continue;
            }
        }
        let is_tail = crate::prompt_render::is_native_completion_trailer(&block.text);
        let item = json!({"role":"user","content":[{"type":"input_text","text":block.text}]});
        if is_tail {
            tail.push(item);
            continue;
        }
        ordered.push(item);
        if let Some(delta_id) = delta_id {
            for exchange in exchanges_for_delta(interaction, &delta_id) {
                ordered.extend(openai_responses_exchange_items(exchange));
            }
        }
    }
    ordered.extend(tail);
    *input = ordered;
}

fn anthropic_exchange_messages(exchange: &crate::NativeExchange) -> Vec<Value> {
    let mut assistant_content = Vec::new();
    if !exchange.assistant_text.trim().is_empty() {
        assistant_content.push(json!({"type":"text","text":exchange.assistant_text}));
    }
    assistant_content.extend(exchange.calls.iter().map(
        |call| json!({"type":"tool_use","id":call.id,"name":provider_safe_tool_name(&call.name),"input":call.arguments}),
    ));
    vec![
        json!({"role":"assistant","content":assistant_content}),
        json!({"role":"user","content":exchange.results.iter().map(|result| json!({"type":"tool_result","tool_use_id":result.call_id,"content":result.content,"is_error":result.is_error})).collect::<Vec<_>>()}),
    ]
}

fn append_anthropic_exchanges(messages: &mut Vec<Value>, interaction: &ModelInteractionRequest) {
    let Some(initial_content) = messages
        .first()
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .cloned()
    else {
        return;
    };
    let mut ordered = Vec::new();
    let mut pending = Vec::new();
    let mut tail = Vec::new();
    for block in initial_content {
        let text = block
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if crate::prompt_render::is_native_completion_trailer(text) {
            tail.push(block);
            continue;
        }
        let delta_id = prompt_delta_id(text);
        pending.push(block);
        if let Some(delta_id) = delta_id {
            ordered.push(json!({"role":"user","content":std::mem::take(&mut pending)}));
            for exchange in exchanges_for_delta(interaction, &delta_id) {
                ordered.extend(anthropic_exchange_messages(exchange));
            }
        }
    }
    pending.extend(tail);
    if !pending.is_empty() {
        ordered.push(json!({"role":"user","content":pending}));
    }
    *messages = ordered;
}

fn optional_text(text: &str) -> Value {
    if text.trim().is_empty() {
        Value::Null
    } else {
        Value::String(text.to_string())
    }
}

pub fn validate_model_http_headers(headers: &BTreeMap<String, String>) -> Result<(), String> {
    if headers.len() > 32 {
        return Err("too_many_model_http_headers".to_string());
    }
    let mut normalized_names = std::collections::BTreeSet::new();
    for (name, value) in headers {
        let valid_name = !name.is_empty()
            && name.len() <= 128
            && name.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || matches!(
                        byte,
                        b'!' | b'#'
                            | b'$'
                            | b'%'
                            | b'&'
                            | b'\''
                            | b'*'
                            | b'+'
                            | b'-'
                            | b'.'
                            | b'^'
                            | b'_'
                            | b'`'
                            | b'|'
                            | b'~'
                    )
            });
        let valid_value = value.len() <= 8 * 1024
            && !value.chars().any(|ch| {
                ch == '\r' || ch == '\n' || ch == '\0' || (ch.is_control() && ch != '\t')
            });
        if !valid_name || !valid_value || !normalized_names.insert(name.to_ascii_lowercase()) {
            return Err("invalid_model_http_header".to_string());
        }
    }
    Ok(())
}

pub fn validate_model_request_fields(fields: &BTreeMap<String, Value>) -> Result<(), String> {
    const RESERVED: &[&str] = &[
        "model",
        "messages",
        "max_tokens",
        "max_output_tokens",
        "instructions",
        "input",
        "tools",
        "tool_choice",
        "parallel_tool_calls",
        "stream",
        "stream_options",
        "response_format",
        "enable_thinking",
        "reasoning_effort",
        "reasoning",
        "thinking",
        "output_config",
        "system",
    ];
    if fields.len() > 32 {
        return Err("too_many_model_request_fields".to_string());
    }
    for name in fields.keys() {
        let valid =
            !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(|ch| ch.is_control());
        if !valid
            || RESERVED
                .iter()
                .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            return Err("invalid_or_reserved_model_request_field".to_string());
        }
    }
    let encoded = serde_json::to_vec(fields).map_err(|error| error.to_string())?;
    if encoded.len() > 64 * 1024 {
        return Err("model_request_fields_too_large".to_string());
    }
    Ok(())
}

fn model_http_headers(config: &ModelServiceConfig) -> Vec<(String, String)> {
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    match config.api_protocol {
        ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
            use crate::endpoint_wire::Auth;
            headers.push(
                match config
                    .openai_compatible
                    .requirements
                    .wire
                    .as_ref()
                    .map(|w| w.auth)
                    .unwrap_or_default()
                {
                    Auth::Bearer => ("Authorization".into(), format!("Bearer {}", config.api_key)),
                    Auth::ApiKey => ("api-key".into(), config.api_key.clone()),
                    Auth::XApiKey => ("x-api-key".into(), config.api_key.clone()),
                },
            );
        }
        ApiProtocol::Anthropic => {
            headers.push(("x-api-key".to_string(), config.api_key.clone()));
            headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        }
    }
    for (name, value) in &config.http_headers {
        if let Some((_, existing_value)) = headers
            .iter_mut()
            .find(|(existing_name, _)| existing_name.eq_ignore_ascii_case(name))
        {
            *existing_value = value.clone();
        } else {
            headers.push((name.clone(), value.clone()));
        }
    }
    headers
}

pub fn model_request_audit_event(
    config: &ModelServiceConfig,
    prepared_request: &PreparedModelRequest,
) -> Value {
    let body = redact_image_payloads_for_audit(&prepared_request.body);
    let mut event = json!({
        "type": "llm_request",
        "model": config.model,
        "api_protocol": config.api_protocol.label(),
        "endpoint": config.endpoint(),
        "prompt_cache_plan": prepared_request.prompt_cache_plan,
        "structured_output": structured_output_label(prepared_request.structured_output),
        "prompt_cache_wire": {
            "mode": prepared_request.cache_wire_mode,
            "mark_count": prepared_request.cache_mark_count,
            "fallback": prepared_request.cache_fallback,
        },
    });
    if crate::audit::audit_request_bodies_enabled() {
        event["body"] = redact_value(&body);
    } else {
        event["body_bytes"] = json!(serde_json::to_vec(&body)
            .map(|bytes| bytes.len() as u64)
            .unwrap_or(0));
    }
    event
}

pub fn model_response_audit_event(status: u16, raw_body: &Value) -> Value {
    let stream_error = raw_body.get("stream_error");
    let error_kind = if stream_error.is_some() {
        "model_stream_error"
    } else if !(200..400).contains(&status) {
        "http_error"
    } else {
        "http_success"
    };
    let response = if let Some(error) = stream_error {
        json!({ "error": redact_value(error) })
    } else if status >= 400 {
        match raw_body.get("error") {
            Some(e) => json!({ "error": redact_value(e) }),
            None => json!({}),
        }
    } else {
        json!({})
    };
    json!({
        "type": "llm_response",
        "status": status,
        "error_kind": error_kind,
        "response": response,
        "body": redact_value(raw_body),
    })
}

fn structured_output_label(value: StructuredOutputHint) -> &'static str {
    match value {
        StructuredOutputHint::None => "none",
        StructuredOutputHint::JsonObject => "json_object",
    }
}

pub fn model_prompt_blocks(blocks: &[PromptBlock]) -> Vec<ModelPromptBlock> {
    blocks
        .iter()
        .map(|block| ModelPromptBlock {
            role: match block.role {
                PromptBlockRole::System => ModelPromptRole::System,
                PromptBlockRole::User => ModelPromptRole::User,
            },
            text: block.text.clone(),
            cache: match block.cache {
                CacheControl::None => ModelCacheControl::None,
                CacheControl::Ephemeral => ModelCacheControl::Ephemeral,
            },
        })
        .collect()
}

pub fn prompt_cache_plan_audit(blocks: &[PromptBlock]) -> Value {
    Value::Array(
        blocks
            .iter()
            .map(|block| {
                json!({
                    "role": match block.role {
                        PromptBlockRole::System => "system",
                        PromptBlockRole::User => "user",
                    },
                    "cache": match block.cache {
                        CacheControl::None => "none",
                        CacheControl::Ephemeral => "ephemeral",
                    },
                    "chars": block.text.chars().count(),
                    "hash": stable_text_fingerprint(&block.text),
                })
            })
            .collect(),
    )
}

/// Validate protocol-level representability before HTTP. Model-specific support
/// remains an upstream contract; do not guess capabilities from model names.
pub fn validate_reasoning_wire(protocol: ApiProtocol, body: &Value) -> Result<(), String> {
    if protocol == ApiProtocol::Anthropic {
        if let Some(level) = body
            .pointer("/output_config/effort")
            .and_then(Value::as_str)
        {
            if !matches!(level, "low" | "medium" | "high" | "max") {
                return Err("unsupported_reasoning_intensity: anthropic adaptive thinking accepts low, medium, high, max; no implicit downgrade".into());
            }
        }
    }
    Ok(())
}

fn build_openai_compatible_request(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
    structured_output: StructuredOutputHint,
) -> Value {
    let messages = blocks
        .iter()
        .map(|block| {
            let mut message = json!({
                "role": role_label(block.role),
                "content": block.text,
            });
            if config.openai_compatible.cache_mode == OpenAiCompatibleCacheMode::Ephemeral {
                apply_cache_control(&mut message, block.cache);
            }
            message
        })
        .collect::<Vec<_>>();
    let mut body = json!({
        "model": config.model,
        "messages": messages,
        "max_tokens": config.max_llm_output_tokens
    });
    if config.openai_compatible.stream {
        body["stream"] = json!(true);
        body["stream_options"] = json!({"include_usage": true});
    }
    apply_structured_output(&mut body, structured_output);
    body
}

fn build_openai_responses_request(
    config: &ModelServiceConfig,
    blocks: &[ModelPromptBlock],
) -> Value {
    let instructions = blocks
        .iter()
        .filter(|block| block.role == ModelPromptRole::System)
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let input = blocks
        .iter()
        .filter(|block| block.role == ModelPromptRole::User)
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut body = json!({
        "model": config.model,
        "instructions": instructions,
        "input": input,
        "max_output_tokens": config.max_llm_output_tokens
    });
    if config.openai_compatible.stream {
        body["stream"] = json!(true);
    }
    body
}

fn build_anthropic_request(config: &ModelServiceConfig, blocks: &[ModelPromptBlock]) -> Value {
    let system = blocks
        .iter()
        .filter(|block| block.role == ModelPromptRole::System)
        .map(|block| {
            let mut item = json!({"type":"text", "text": block.text});
            apply_cache_control(&mut item, block.cache);
            item
        })
        .collect::<Vec<_>>();
    let content = blocks
        .iter()
        .filter(|block| block.role == ModelPromptRole::User)
        .map(|block| {
            let mut item = json!({"type":"text", "text": block.text});
            apply_cache_control(&mut item, block.cache);
            item
        })
        .collect::<Vec<_>>();
    json!({
        "model": config.model,
        "max_tokens": config.max_llm_output_tokens,
        "system": system,
        "messages": [{"role":"user", "content": content}]
    })
}

fn role_label(role: ModelPromptRole) -> &'static str {
    match role {
        ModelPromptRole::System => "system",
        ModelPromptRole::User => "user",
    }
}

fn apply_cache_control(value: &mut Value, cache: ModelCacheControl) {
    if cache == ModelCacheControl::Ephemeral {
        if let Some(map) = value.as_object_mut() {
            map.insert("cache_control".to_string(), json!({"type":"ephemeral"}));
        }
    }
}

fn cache_wire_mode(config: &ModelServiceConfig) -> &'static str {
    match config.api_protocol {
        ApiProtocol::OpenAiCompatible => config.openai_compatible.cache_mode.label(),
        ApiProtocol::Anthropic => "ephemeral",
        ApiProtocol::OpenAiResponses => "auto",
    }
}

fn count_cache_control_marks(value: &Value) -> usize {
    match value {
        Value::Array(values) => values.iter().map(count_cache_control_marks).sum(),
        Value::Object(values) => {
            usize::from(values.contains_key("cache_control"))
                + values
                    .values()
                    .map(count_cache_control_marks)
                    .sum::<usize>()
        }
        _ => 0,
    }
}

const ANTHROPIC_MAX_CACHE_CONTROL_BLOCKS: usize = 4;

fn remove_first_cache_control(value: &mut Value) -> bool {
    match value {
        Value::Array(values) => values.iter_mut().any(remove_first_cache_control),
        Value::Object(values) => {
            if values.remove("cache_control").is_some() {
                return true;
            }
            values.values_mut().any(remove_first_cache_control)
        }
        _ => false,
    }
}

fn enforce_anthropic_cache_control_limit(body: &mut Value) {
    while count_cache_control_marks(body) > ANTHROPIC_MAX_CACHE_CONTROL_BLOCKS {
        // Preserve the stable system and static-tool prefix whenever possible.
        // The oldest conversation breakpoint has the least incremental-cache value.
        let removed_from_messages = body
            .get_mut("messages")
            .is_some_and(remove_first_cache_control);
        if removed_from_messages {
            continue;
        }
        let removed_from_system = body
            .get_mut("system")
            .is_some_and(remove_first_cache_control);
        if removed_from_system {
            continue;
        }
        if !body
            .get_mut("tools")
            .is_some_and(remove_first_cache_control)
        {
            break;
        }
    }
}

pub fn without_openai_compatible_cache_control(
    request: &PreparedModelHttpRequest,
) -> PreparedModelHttpRequest {
    let mut request = request.clone();
    if let Some(messages) = request
        .model_request
        .body
        .get_mut("messages")
        .and_then(Value::as_array_mut)
    {
        for message in messages {
            if let Some(object) = message.as_object_mut() {
                object.remove("cache_control");
            }
        }
    }
    request.model_request.cache_wire_mode = "auto-fallback".to_string();
    request.model_request.cache_mark_count = count_cache_control_marks(&request.model_request.body);
    request.model_request.cache_fallback = true;
    request
}

fn apply_structured_output(value: &mut Value, structured_output: StructuredOutputHint) {
    if structured_output == StructuredOutputHint::JsonObject {
        if let Some(map) = value.as_object_mut() {
            map.insert("response_format".to_string(), json!({"type":"json_object"}));
        }
    }
}

pub fn parse_model_response(
    config: &ModelServiceConfig,
    raw: &Value,
) -> Result<LlmResponse, String> {
    // Read completion metadata before validating native tool arguments. A provider can
    // stop at its output limit in the middle of the arguments JSON; in that case the
    // partial call is model output to repair, not a transport/parser failure.
    let (mut content, usage, truncated) = match config.api_protocol {
        ApiProtocol::OpenAiCompatible => {
            let content = raw
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let finish_reason = raw
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                .unwrap_or("");
            let usage = raw.get("usage").unwrap_or(&Value::Null);
            let prompt_tokens = usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let completion_tokens = usage
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let reasoning_tokens = [
                "/completion_tokens_details/reasoning_tokens",
                "/output_tokens_details/reasoning_tokens",
                "/reasoning_tokens",
                "/thinking_tokens",
            ]
            .into_iter()
            .find_map(|path| usage.pointer(path).and_then(Value::as_u64))
            .unwrap_or(0) as u32;
            let total_tokens = usage
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(prompt_tokens as u64 + completion_tokens as u64)
                as u32;
            let cached_tokens = usage
                .pointer("/prompt_tokens_details/cached_tokens")
                .and_then(Value::as_u64)
                .or_else(|| usage.get("cache_read_input_tokens").and_then(Value::as_u64))
                .unwrap_or(0) as u32;
            let cache_created_tokens = usage
                .pointer("/prompt_tokens_details/cached_creation_tokens")
                .and_then(Value::as_u64)
                .or_else(|| {
                    usage
                        .pointer("/prompt_tokens_details/cache_creation_tokens")
                        .and_then(Value::as_u64)
                })
                .or_else(|| {
                    usage
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_u64)
                })
                .unwrap_or(0) as u32;
            (
                content,
                UsageStats {
                    llm_calls: 1,
                    prompt_tokens,
                    completion_tokens,
                    reasoning_tokens,
                    total_tokens,
                    cached_tokens,
                    cache_created_tokens,
                    ..UsageStats::zero()
                },
                finish_reason == "length" || finish_reason == "max_tokens",
            )
        }
        ApiProtocol::OpenAiResponses => {
            let content = extract_openai_response_text(raw);
            let status = raw.get("status").and_then(Value::as_str).unwrap_or("");
            let incomplete_reason = raw
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str)
                .unwrap_or("");
            let usage = raw.get("usage").unwrap_or(&Value::Null);
            let prompt_tokens = usage
                .get("input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let completion_tokens = usage
                .get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let reasoning_tokens = [
                "/output_tokens_details/reasoning_tokens",
                "/completion_tokens_details/reasoning_tokens",
                "/reasoning_tokens",
            ]
            .into_iter()
            .find_map(|path| usage.pointer(path).and_then(Value::as_u64))
            .unwrap_or(0) as u32;
            let total_tokens = usage
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(prompt_tokens as u64 + completion_tokens as u64)
                as u32;
            let cached_tokens = usage
                .pointer("/input_tokens_details/cached_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            (
                content,
                UsageStats {
                    llm_calls: 1,
                    prompt_tokens,
                    completion_tokens,
                    reasoning_tokens,
                    total_tokens,
                    cached_tokens,
                    cache_created_tokens: 0,
                    ..UsageStats::zero()
                },
                status == "incomplete" && incomplete_reason == "max_output_tokens",
            )
        }
        ApiProtocol::Anthropic => {
            let content = raw
                .get("content")
                .and_then(Value::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .find_map(|item| item.get("text").and_then(Value::as_str))
                })
                .unwrap_or("")
                .to_string();
            let stop_reason = raw.get("stop_reason").and_then(Value::as_str).unwrap_or("");
            let usage = raw.get("usage").unwrap_or(&Value::Null);
            let prompt_tokens = usage
                .get("input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let cache_read_tokens = usage
                .get("cache_read_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let cache_creation_tokens = usage
                .get("cache_creation_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let completion_tokens = usage
                .get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let reasoning_tokens = ["/reasoning_tokens", "/thinking_tokens"]
                .into_iter()
                .find_map(|path| usage.pointer(path).and_then(Value::as_u64))
                .unwrap_or(0) as u32;
            let billed_prompt_tokens = prompt_tokens + cache_read_tokens + cache_creation_tokens;
            (
                content,
                UsageStats {
                    llm_calls: 1,
                    prompt_tokens: billed_prompt_tokens,
                    completion_tokens,
                    reasoning_tokens,
                    total_tokens: billed_prompt_tokens + completion_tokens,
                    cached_tokens: cache_read_tokens,
                    cache_created_tokens: cache_creation_tokens,
                    ..UsageStats::zero()
                },
                stop_reason == "max_tokens",
            )
        }
    };
    if truncated {
        // Length stops are diagnostic, not eligible for native dispatch or
        // continuation, even when the arguments are syntactically valid.
        match parse_native_tool_calls(config.api_protocol, raw) {
            Ok(calls) if calls.is_empty() => {}
            Ok(_) => append_truncated_native_tool_context(
                &mut content,
                raw,
                config.api_protocol,
                None,
                config.interaction.max_tool_calls_per_response,
            ),
            Err(error) => append_truncated_native_tool_context(
                &mut content,
                raw,
                config.api_protocol,
                Some(&error),
                config.interaction.max_tool_calls_per_response,
            ),
        }
        return Ok(LlmResponse {
            content,
            tool_calls: Vec::new(),
            model_name: config.model.clone(),
            usage,
            truncated: true,
        });
    }
    let mut tool_calls = parse_native_tool_calls(config.api_protocol, raw)?;
    if tool_calls.len() > config.interaction.max_tool_calls_per_response {
        return Err(format!(
            "too_many_tool_calls: received {}, limit {}",
            tool_calls.len(),
            config.interaction.max_tool_calls_per_response
        ));
    }
    if crate::model_catalog::chat_preserves_reasoning(config) {
        if let (Some(call), Some(reasoning)) = (
            tool_calls.first_mut(),
            raw.pointer("/choices/0/message/reasoning_content")
                .and_then(Value::as_str),
        ) {
            if reasoning.len() > MAX_ASSISTANT_CONTINUATION_BYTES {
                return Err("model_reasoning_continuation_too_large".into());
            }
            call.assistant_continuation = Some(crate::interaction::AssistantContinuation {
                catalog_id: crate::endpoint_wire::continuation_identity(config).unwrap_or_default(),
                model: config.model.clone(),
                reasoning_content: reasoning.to_owned(),
            });
        }
    }
    Ok(LlmResponse {
        content,
        tool_calls,
        model_name: config.model.clone(),
        usage,
        truncated,
    })
}

pub fn interpret_model_http_response(
    config: &ModelServiceConfig,
    status: u16,
    body_text: &str,
    stderr_text: &str,
) -> ModelHttpResponseInterpretation {
    if (200..300).contains(&status)
        && config.api_protocol == ApiProtocol::OpenAiCompatible
        && looks_like_sse(body_text)
    {
        return interpret_openai_compatible_sse(config, status, body_text);
    }
    if (200..300).contains(&status)
        && config.api_protocol == ApiProtocol::OpenAiResponses
        && looks_like_sse(body_text)
    {
        let mut decoder = crate::model_stream::OpenAiContentStream::default();
        let mut terminal = None;
        let mut protocol_failed = false;
        let mut upstream_failure = None;
        let decoded = decoder.push_events(body_text.as_bytes(), &mut |event| match event["type"]
            .as_str()
        {
            Some("response.completed" | "response.incomplete") => {
                let response = &event["response"];
                let expected = if event["type"] == "response.completed" {
                    "completed"
                } else {
                    "incomplete"
                };
                if terminal.is_some()
                    || response["status"] != expected
                    || !response["output"].is_array()
                {
                    protocol_failed = true;
                } else {
                    terminal = Some(response.clone());
                }
            }
            Some("response.failed" | "error") if upstream_failure.is_none() => {
                upstream_failure = Some(openai_responses_stream_failure_summary(event));
            }
            _ => {}
        });
        let raw_json = match (&terminal, &upstream_failure) {
            (_, Some(failure)) => json!({"stream": true, "stream_error": failure}),
            (Some(response), None) => response.clone(),
            (None, None) => Value::Null,
        };
        let result = match (decoded, upstream_failure.as_ref()) {
            (Err(error), _) => Err(error),
            (Ok(_), Some(failure)) => Err(openai_responses_stream_failure_message(failure)),
            (Ok(_), None) if protocol_failed => Err("model_responses_stream_failed".into()),
            (Ok(_), None) if raw_json.is_null() => {
                Err("model_responses_stream_missing_terminal".into())
            }
            (Ok(_), None) => parse_model_response(config, &raw_json),
        };
        return ModelHttpResponseInterpretation {
            status,
            raw_json,
            result,
        };
    }
    let mut parsed_json = true;
    let raw_json: Value = serde_json::from_str(body_text).unwrap_or_else(|_| {
        parsed_json = false;
        json!({
            "raw_text": body_text,
            "stderr": stderr_text,
        })
    });
    let result = if !(200..300).contains(&status) {
        Err(model_http_error_message_for(
            status,
            model_error_provider(config).as_deref(),
            &raw_json,
        ))
    } else if !parsed_json {
        Ok(LlmResponse {
            tool_calls: Vec::new(),
            content: body_text.to_string(),
            model_name: config.model.clone(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    } else {
        parse_model_response(config, &raw_json)
    };
    ModelHttpResponseInterpretation {
        status,
        raw_json,
        result,
    }
}

fn openai_responses_stream_failure_summary(event: &Value) -> Value {
    let event_type = event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let error = if event_type == "response.failed" {
        event.pointer("/response/error").unwrap_or(&Value::Null)
    } else {
        event.get("error").unwrap_or(event)
    };
    let bounded = |value: Option<&str>| {
        value
            .map(str::to_string)
            .map(sanitize_model_error_reason)
            .filter(|value| !value.is_empty())
    };
    let response = event.get("response").unwrap_or(&Value::Null);
    json!({
        "event_type": event_type,
        "response_id": bounded(response.get("id").and_then(Value::as_str)),
        "response_status": bounded(response.get("status").and_then(Value::as_str)),
        "code": bounded(error.get("code").and_then(Value::as_str)),
        "type": bounded(error.get("type").and_then(Value::as_str)),
        "param": bounded(error.get("param").and_then(Value::as_str)),
        "message": bounded(error.get("message").and_then(Value::as_str)),
    })
}

fn openai_responses_stream_failure_message(failure: &Value) -> String {
    // Classify the documented stream failure code once; consumers read
    // `class=` instead of matching the upstream message text.
    let class = ["code", "type"]
        .iter()
        .find_map(|field| {
            failure
                .get(*field)
                .and_then(Value::as_str)
                .and_then(|code| crate::model_error::classify_stream_code(Some(code)))
        })
        .unwrap_or(crate::model_error::ModelErrorClass::Unknown);
    let mut details = vec![format!("class={}", class.token())];
    for field in [
        "event_type",
        "response_id",
        "response_status",
        "code",
        "type",
        "param",
    ] {
        if let Some(value) = failure.get(field).and_then(Value::as_str) {
            details.push(format!("{field}={value}"));
        }
    }
    if let Some(message) = failure.get("message").and_then(Value::as_str) {
        details.push(format!("message={message}"));
    }
    if details.is_empty() {
        "model_responses_stream_failed".into()
    } else {
        format!("model_responses_stream_failed: {}", details.join(" "))
    }
}

fn append_truncated_native_tool_context(
    content: &mut String,
    raw: &Value,
    api_protocol: ApiProtocol,
    parse_error: Option<&str>,
    max_fragments: usize,
) {
    let fragments = match api_protocol {
        ApiProtocol::OpenAiCompatible => raw
            .pointer("/choices/0/message/tool_calls")
            .and_then(Value::as_array)
            .map(|calls| {
                calls
                    .iter()
                    .take(max_fragments)
                    .enumerate()
                    .map(|(index, call)| {
                        let name = call
                            .pointer("/function/name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let arguments = call
                            .pointer("/function/arguments")
                            .map(tool_argument_fragment)
                            .unwrap_or_default();
                        format!("tool_call[{index}] name={name}\narguments_fragment={arguments}")
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        ApiProtocol::OpenAiResponses => raw
            .get("output")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        item.get("type").and_then(Value::as_str) == Some("function_call")
                    })
                    .take(max_fragments)
                    .enumerate()
                    .map(|(index, call)| {
                        let name = call
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let arguments = call
                            .get("arguments")
                            .map(tool_argument_fragment)
                            .unwrap_or_default();
                        format!("tool_call[{index}] name={name}\narguments_fragment={arguments}")
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        ApiProtocol::Anthropic => Vec::new(),
    };
    if !content.is_empty() {
        content.push_str("\n\n");
    }
    content.push_str("[TRUNCATED NATIVE TOOL CALL OUTPUT]");
    if let Some(parse_error) = parse_error {
        content.push_str("\nparse_error: ");
        content.push_str(parse_error);
    }
    for fragment in fragments {
        content.push('\n');
        content.push_str(&fragment);
    }
}

fn tool_argument_fragment(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

fn parse_native_tool_calls(
    api_protocol: ApiProtocol,
    raw: &Value,
) -> Result<Vec<NativeToolCall>, String> {
    match api_protocol {
        ApiProtocol::OpenAiCompatible => raw
            .pointer("/choices/0/message/tool_calls")
            .and_then(Value::as_array)
            .map(|calls| {
                calls
                    .iter()
                    .enumerate()
                    .map(|(index, call)| {
                        parse_string_arguments_tool_call(
                            call.get("id").and_then(Value::as_str),
                            call.pointer("/function/name").and_then(Value::as_str),
                            call.pointer("/function/arguments"),
                            index,
                        )
                    })
                    .collect()
            })
            .transpose()
            .map(Option::unwrap_or_default),
        ApiProtocol::OpenAiResponses => raw
            .get("output")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        item.get("type").and_then(Value::as_str) == Some("function_call")
                    })
                    .enumerate()
                    .map(|(index, call)| {
                        parse_string_arguments_tool_call(
                            call.get("call_id")
                                .and_then(Value::as_str)
                                .or_else(|| call.get("id").and_then(Value::as_str)),
                            call.get("name").and_then(Value::as_str),
                            call.get("arguments"),
                            index,
                        )
                    })
                    .collect()
            })
            .transpose()
            .map(Option::unwrap_or_default),
        ApiProtocol::Anthropic => raw
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| item.get("type").and_then(Value::as_str) == Some("tool_use"))
                    .enumerate()
                    .map(|(index, call)| {
                        let id = required_tool_call_field(
                            call.get("id").and_then(Value::as_str),
                            "id",
                            index,
                        )?;
                        let name = required_tool_call_field(
                            call.get("name").and_then(Value::as_str),
                            "name",
                            index,
                        )?;
                        let arguments = call.get("input").cloned().unwrap_or_else(|| json!({}));
                        if !arguments.is_object() {
                            return Err(format!("invalid_tool_call[{index}].input_must_be_object"));
                        }
                        Ok(NativeToolCall {
                            assistant_continuation: None,
                            id,
                            name,
                            raw_arguments: serde_json::to_string(&arguments)
                                .unwrap_or_else(|_| "{}".to_string()),
                            arguments,
                        })
                    })
                    .collect()
            })
            .transpose()
            .map(Option::unwrap_or_default),
    }
}

fn parse_string_arguments_tool_call(
    id: Option<&str>,
    name: Option<&str>,
    raw_arguments: Option<&Value>,
    index: usize,
) -> Result<NativeToolCall, String> {
    let id = required_tool_call_field(id, "id", index)?;
    let name = required_tool_call_field(name, "name", index)?;
    let raw_arguments = match raw_arguments {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Object(value)) => Value::Object(value.clone()).to_string(),
        None | Some(Value::Null) => "{}".to_string(),
        _ => return Err(format!("invalid_tool_call[{index}].arguments_must_be_json")),
    };
    let arguments: Value = serde_json::from_str(&raw_arguments)
        .map_err(|error| format!("invalid_tool_call[{index}].arguments_json:{error}"))?;
    if !arguments.is_object() {
        return Err(format!(
            "invalid_tool_call[{index}].arguments_must_be_object"
        ));
    }
    Ok(NativeToolCall {
        assistant_continuation: None,
        id,
        name,
        arguments,
        raw_arguments,
    })
}

fn required_tool_call_field(
    value: Option<&str>,
    field: &str,
    index: usize,
) -> Result<String, String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("invalid_tool_call[{index}].{field}_required"))
}

fn looks_like_sse(body: &str) -> bool {
    let mut saw_any_line = false;
    for line in body.lines().map(str::trim_start) {
        if line.is_empty() {
            continue;
        }
        saw_any_line = true;
        if line.starts_with(':') {
            // SSE comment lines (e.g. gateway keep-alive probes) only occur
            // inside an SSE stream. A body made purely of comments must be
            // interpreted as an empty SSE stream, never as plain response text.
            continue;
        }
        return line.starts_with("data:") || line.starts_with("event:");
    }
    saw_any_line
}

const MAX_ASSISTANT_CONTINUATION_BYTES: usize = 4 * 1024 * 1024;

fn interpret_openai_compatible_sse(
    config: &ModelServiceConfig,
    status: u16,
    body_text: &str,
) -> ModelHttpResponseInterpretation {
    let mut content = String::new();
    let mut finish_reason = String::new();
    let mut usage = Value::Null;
    let mut event_count = 0_u64;
    let mut reasoning_chunk_count = 0_u64;
    let mut reasoning_content = String::new();
    let preserve_reasoning = crate::model_catalog::chat_preserves_reasoning(config);
    let mut parse_error = None;
    let mut native_batch_error = None;
    let mut streamed_calls: Vec<(String, String, String)> = Vec::new();

    for line in body_text.lines() {
        let line = line.trim_start();
        let Some(payload) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let event: Value = match serde_json::from_str(payload) {
            Ok(event) => event,
            Err(error) => {
                parse_error = Some(format!("invalid_model_sse_event: {error}"));
                break;
            }
        };
        event_count += 1;
        if let Some(text) = event
            .pointer("/choices/0/delta/reasoning_content")
            .and_then(Value::as_str)
        {
            if !text.is_empty() {
                reasoning_chunk_count += 1;
            }
            if preserve_reasoning && native_batch_error.is_none() {
                if reasoning_content.len().saturating_add(text.len())
                    > MAX_ASSISTANT_CONTINUATION_BYTES
                {
                    native_batch_error = Some("model_reasoning_continuation_too_large");
                } else {
                    reasoning_content.push_str(text);
                }
            }
        }
        if let Some(text) = event
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        {
            content.push_str(text);
        }
        if let Some(chunks) = event
            .pointer("/choices/0/delta/tool_calls")
            .and_then(Value::as_array)
        {
            for chunk in chunks {
                let index = chunk
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|value| usize::try_from(value).ok())
                    .unwrap_or(streamed_calls.len());
                if index >= config.interaction.max_tool_calls_per_response {
                    // Do not retain or allocate the excess call. Keep reading
                    // the bounded body for terminal output-limit metadata.
                    native_batch_error
                        .get_or_insert("too_many_tool_calls: stream index exceeds limit");
                    continue;
                }
                if streamed_calls.len() <= index {
                    streamed_calls
                        .resize_with(index + 1, || (String::new(), String::new(), String::new()));
                }
                let (id, name, arguments) = &mut streamed_calls[index];
                if let Some(value) = chunk.get("id").and_then(Value::as_str) {
                    id.push_str(value);
                }
                if let Some(value) = chunk.pointer("/function/name").and_then(Value::as_str) {
                    name.push_str(value);
                }
                if let Some(value) = chunk.pointer("/function/arguments").and_then(Value::as_str) {
                    arguments.push_str(value);
                }
            }
        }
        if let Some(reason) = event
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
        {
            finish_reason = reason.to_string();
        }
        if !event.get("usage").unwrap_or(&Value::Null).is_null() {
            usage = event["usage"].clone();
        }
    }

    if !matches!(finish_reason.as_str(), "length" | "max_tokens") && parse_error.is_none() {
        parse_error = native_batch_error.map(str::to_string);
    }
    let tool_calls = streamed_calls
        .into_iter()
        .map(|(id, name, arguments)| {
            json!({
                "id": id,
                "type": "function",
                "function": {"name": name, "arguments": arguments},
            })
        })
        .collect::<Vec<_>>();
    let mut raw_json = json!({
        "stream": true,
        "stream_metadata": {
            "event_count": event_count,
            "reasoning_chunk_count": reasoning_chunk_count,
        },
        "choices": [{
            "message": {"content": content, "tool_calls": tool_calls},
            "finish_reason": finish_reason,
        }],
        "usage": usage,
    });
    if preserve_reasoning {
        raw_json["choices"][0]["message"]["reasoning_content"] = json!(reasoning_content);
    }
    let result = match parse_error {
        Some(error) => Err(error),
        None if event_count == 0 => Err("empty_model_sse_response".to_string()),
        None => parse_model_response(config, &raw_json),
    };
    ModelHttpResponseInterpretation {
        status,
        raw_json,
        result,
    }
}

pub fn model_http_error_message(status: u16, body: &Value) -> String {
    model_http_error_message_for(status, None, body)
}

/// Canonical HTTP error string: `model_http_<status>[<class>]` plus
/// `,<provider>/<code>` when the body carries a documented business code.
/// Consumers read the class token instead of matching provider message text.
pub fn model_http_error_message_for(status: u16, provider: Option<&str>, body: &Value) -> String {
    let reason = model_error_reason(body)
        .map(sanitize_model_error_reason)
        .filter(|text| !text.trim().is_empty());
    if status == 0 {
        return match reason {
            Some(reason) if reason.to_lowercase().contains("timed out") => {
                format!("model_timeout: {reason}")
            }
            Some(reason) => format!("model_network_error: {reason}"),
            None => "model_network_error".to_string(),
        };
    }
    let code = provider_error_code(body);
    let class = crate::model_error::classify_http(status, provider, code.as_deref());
    crate::model_error::format_http_error(
        status,
        class,
        provider,
        code.as_deref(),
        reason.as_deref(),
    )
}

/// Provider identity for error-code interpretation. This is exactly the
/// endpoint's model-vendor selection: the error table switches with the vendor
/// the user picked on the endpoint, never with a URL or a same-named model.
/// Legacy endpoints (requirements version 0) still resolve through the admitted
/// catalog, matching every other vendor-dependent decision.
fn model_error_provider(config: &ModelServiceConfig) -> Option<String> {
    crate::model_requirements::provider(config).map(|provider| provider.to_ascii_lowercase())
}

/// Business error code carried by the provider body (`{"error":{"code":...}}`).
/// Only short machine tokens are accepted; message-like strings are ignored so
/// a provider cannot smuggle prose into the code slot.
fn provider_error_code(body: &Value) -> Option<String> {
    for pointer in ["/error/code", "/code"] {
        let Some(value) = body.pointer(pointer) else {
            continue;
        };
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => continue,
        };
        let text = text.trim();
        if !text.is_empty() && text.len() <= 40 && !text.contains(char::is_whitespace) {
            return Some(text.to_string());
        }
    }
    None
}

fn model_error_reason(body: &Value) -> Option<String> {
    for pointer in [
        "/error/message",
        "/error/code",
        "/error/type",
        "/message",
        "/detail",
        "/code",
    ] {
        if let Some(text) = body.pointer(pointer).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return Some(text.to_string());
            }
        }
    }
    if let Some(error) = body.get("error").and_then(Value::as_str) {
        if !error.trim().is_empty() {
            return Some(error.to_string());
        }
    }
    if let Some(raw) = body.get("raw_text").and_then(Value::as_str) {
        if !raw.trim().is_empty() {
            return Some(raw.to_string());
        }
    }
    if let Some(stderr) = body.get("stderr").and_then(Value::as_str) {
        if !stderr.trim().is_empty() {
            return Some(stderr.to_string());
        }
    }
    None
}

fn sanitize_model_error_reason(reason: String) -> String {
    let single_line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = redact_secret_like_text(&single_line);
    compact_model_error_text(&redacted, 240)
}

fn redact_secret_like_text(text: &str) -> String {
    text.split_whitespace()
        .map(|part| {
            let lower = part.to_lowercase();
            if lower.starts_with("sk-")
                || lower.starts_with("bearer")
                || lower.contains("api_key")
                || lower.contains("apikey")
                || lower.contains("authorization")
            {
                "***REDACTED***".to_string()
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn compact_model_error_text(text: &str, max_chars: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in one_line.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            return out;
        }
        out.push(ch);
    }
    out
}

fn extract_openai_response_text(raw: &Value) -> String {
    if let Some(text) = raw.get("output_text").and_then(Value::as_str) {
        if !text.is_empty() {
            return text.to_string();
        }
    }

    raw.get("output")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .flat_map(|item| {
                    item.get("content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .filter_map(|part| match part.get("type").and_then(Value::as_str) {
                    Some("output_text") => part.get("text").and_then(Value::as_str),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "../tests/unit/model_api_tests.rs"]
mod tests;

/// 接入点验收矩阵：新增厂商/模板必须让这里全绿。单独成模块，避免与
/// unit 级用例混在一起时被忽略（见 docs/provider-model-descriptor.md）。
#[cfg(test)]
#[path = "../tests/unit/endpoint_acceptance_tests.rs"]
mod endpoint_acceptance_checks;
