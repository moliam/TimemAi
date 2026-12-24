//! Provider-native context compaction (OpenAI Responses `compaction_trigger`).
//!
//! The trigger state machine (threshold crossing, hard over-budget, manual
//! request) and the post-compaction provider-usage verification are shared
//! with the model-driven `context_compress` path. This module is only the
//! execution strategy: it asks the provider to fold the current window into an
//! opaque `compaction` item, stores that item as prompt slices so it persists
//! with the dynamic context, and replays it for the same endpoint identity
//! only. Any other identity (protocol, gateway, or model change) restores the
//! covered history instead of replaying an item the new endpoint cannot read.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::*;

/// Slice holding the record header (identity, covered slice ids). It renders
/// as a marker; the protocol layer replaces the marker block with the item.
pub(crate) const NATIVE_COMPACTION_RECORD_PROMPT_TYPE: &str = "native_compaction_record";
/// Slice holding the opaque item. Never rendered as model-visible text.
pub(crate) const NATIVE_COMPACTION_ITEM_PROMPT_TYPE: &str = "native_compaction_item";
/// Rendered in place of the opaque item whenever a request cannot carry it.
pub(crate) const NATIVE_COMPACTION_MARKER: &str =
    "[Earlier context was compacted by the provider into an opaque item.]";

fn is_record_prompt_type(prompt_type: &str) -> bool {
    matches!(
        prompt_type,
        NATIVE_COMPACTION_RECORD_PROMPT_TYPE | NATIVE_COMPACTION_ITEM_PROMPT_TYPE
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeCompactionConfig {
    /// The user's per-endpoint preference: try the provider's compaction first
    /// and fall back to the model-driven path when it is unavailable.
    pub enabled: bool,
    /// Durable observation for the current endpoint identity.
    pub observation: Option<NativeCompactionObservation>,
}

/// Durable per-endpoint fact observed by Core: whether the endpoint accepted a
/// compaction trigger. Hosts persist it next to the endpoint definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeCompactionObservation {
    pub identity: String,
    pub supported: bool,
    pub reason: String,
}

/// Header of a stored compaction. The opaque item rides in a sibling slice of
/// the same delta so cheap lookups never parse the encrypted payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NativeCompactionRecord {
    pub identity: String,
    /// delta id -> slice ids hidden by this compaction.
    pub covered: BTreeMap<String, Vec<String>>,
    /// Provider-reported output tokens of the compaction request; the only
    /// available estimate of the item's prompt cost.
    #[serde(default)]
    pub item_tokens: u32,
}

/// Request-scoped view of a visible record for the protocol layer.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeCompactionReplay {
    pub record_delta_id: String,
    pub identity: String,
    pub covered_delta_ids: BTreeSet<String>,
    pub item: Value,
}

/// Output cap for the capability probe. A real compaction of the tiny probe
/// window costs a few dozen output tokens; the cap bounds gateways that
/// ignore the trigger and answer the window instead.
pub const NATIVE_COMPACTION_PROBE_MAX_OUTPUT_TOKENS: u32 = 512;

/// Protocol, gateway and model decide whether an opaque item can be replayed.
pub fn native_compaction_identity_parts(api_protocol: &str, base_url: &str, model: &str) -> String {
    format!(
        "{api_protocol}|{}|{model}",
        negotiation::normalized_gateway(base_url)
    )
}

pub fn native_compaction_identity(config: &ModelServiceConfig) -> String {
    native_compaction_identity_parts(config.api_protocol.label(), &config.base_url, &config.model)
}

/// Minimal capability probe: two short facts plus the trigger. Hosts run it
/// when an endpoint is saved so the UI only offers native compaction for
/// endpoints that demonstrated the capability.
pub fn prepare_native_compaction_probe_request(
    config: &ModelServiceConfig,
) -> Result<PreparedModelHttpRequest, String> {
    if config.api_protocol != ApiProtocol::OpenAiResponses {
        return Err("native_compaction_requires_openai_responses".to_string());
    }
    let mut http_request =
        prepare_model_interaction_http_request(config, &ModelInteractionRequest::inline(""));
    let Some(body) = http_request.model_request.body.as_object_mut() else {
        return Err("native_compaction_request_body_invalid".to_string());
    };
    for key in [
        "instructions",
        "tools",
        "tool_choice",
        "parallel_tool_calls",
    ] {
        body.remove(key);
    }
    body.insert(
        "input".to_string(),
        serde_json::json!([
            {"role": "user", "content": [{"type": "input_text", "text": "Note: the launch code is ORBIT-7731. Keep it."}]},
            {"role": "user", "content": [{"type": "input_text", "text": "Note: the backup server is backup-04.example."}]},
            {"type": "compaction_trigger"}
        ]),
    );
    body.insert("stream".to_string(), Value::Bool(false));
    body.insert("store".to_string(), Value::Bool(false));
    body.insert(
        "max_output_tokens".to_string(),
        Value::from(NATIVE_COMPACTION_PROBE_MAX_OUTPUT_TOKENS),
    );
    Ok(http_request)
}

pub fn native_compaction_enabled(config: &ModelServiceConfig) -> bool {
    config.api_protocol == ApiProtocol::OpenAiResponses
        && config.interaction.native_compaction.enabled
}

/// A durable negative observation for this exact identity suppresses further
/// attempts; clearing or re-saving the endpoint preference clears it.
pub fn native_compaction_attempt_allowed(config: &ModelServiceConfig) -> bool {
    if !native_compaction_enabled(config) {
        return false;
    }
    let identity = native_compaction_identity(config);
    !config
        .interaction
        .native_compaction
        .observation
        .as_ref()
        .is_some_and(|observation| observation.identity == identity && !observation.supported)
}

/// Builds the compaction request from the exact window the model would have
/// seen: the rendered prompt without the forced-compression trailer, without
/// tools and images, with the `compaction_trigger` as the last input item.
pub fn prepare_native_compaction_http_request(
    config: &ModelServiceConfig,
    interaction: &ModelInteractionRequest,
) -> Result<PreparedModelHttpRequest, String> {
    if config.api_protocol != ApiProtocol::OpenAiResponses {
        return Err("native_compaction_requires_openai_responses".to_string());
    }
    let (window, _) = prompt_render::split_formatted_response_trailer(&interaction.rendered_prompt);
    let mut compaction = interaction.clone();
    compaction.rendered_prompt = window.to_string();
    compaction.images.clear();
    compaction.images_delta_id = None;
    compaction.supplement_image_groups.clear();
    let mut http_request = prepare_model_interaction_http_request(config, &compaction);
    let Some(body) = http_request.model_request.body.as_object_mut() else {
        return Err("native_compaction_request_body_invalid".to_string());
    };
    match body.get("input") {
        Some(Value::Array(_)) => {}
        Some(Value::String(text)) => {
            let text = text.clone();
            body.insert(
                "input".to_string(),
                Value::Array(vec![serde_json::json!({
                    "role": "user",
                    "content": [{"type": "input_text", "text": text}],
                })]),
            );
        }
        _ => return Err("native_compaction_request_input_missing".to_string()),
    }
    for key in ["tools", "tool_choice", "parallel_tool_calls"] {
        body.remove(key);
    }
    body.insert("stream".to_string(), Value::Bool(false));
    body.insert("store".to_string(), Value::Bool(false));
    let input = body
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "native_compaction_request_input_missing".to_string())?;
    input.push(serde_json::json!({"type": "compaction_trigger"}));
    model_catalog::validate_request(config, &http_request.model_request.body)?;
    Ok(http_request)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeCompactionFailure {
    /// The endpoint cannot serve native compaction. The observation is
    /// remembered for this identity so later compactions skip the attempt.
    Unsupported(String),
    /// Transport or server trouble: fall back for this compaction only.
    Transient(String),
}

impl NativeCompactionFailure {
    pub fn reason(&self) -> &str {
        match self {
            Self::Unsupported(reason) | Self::Transient(reason) => reason,
        }
    }
}

/// Strict success check: status 200 alone is not evidence. A gateway that
/// ignores the trigger answers the window as an ordinary request, so only a
/// `compaction` item with non-empty encrypted content counts.
pub fn interpret_native_compaction_response(
    status: u16,
    raw_json: &Value,
) -> Result<(Value, u32), NativeCompactionFailure> {
    let detail = error_detail(raw_json);
    if matches!(status, 400 | 404 | 405 | 422) {
        return Err(NativeCompactionFailure::Unsupported(format!(
            "http_{status}{detail}"
        )));
    }
    if !(200..300).contains(&status) {
        return Err(NativeCompactionFailure::Transient(format!(
            "http_{status}{detail}"
        )));
    }
    // An incomplete response never carries the item: the gateway spent the
    // output budget on something else, and a retry would spend it again.
    if raw_json.get("status").and_then(Value::as_str) == Some("incomplete") {
        let reason = raw_json
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        return Err(NativeCompactionFailure::Unsupported(format!(
            "response_incomplete:{reason}"
        )));
    }
    let item = raw_json
        .get("output")
        .and_then(Value::as_array)
        .and_then(|output| {
            output.iter().find(|item| {
                item.get("type").and_then(Value::as_str) == Some("compaction")
                    && item
                        .get("encrypted_content")
                        .and_then(Value::as_str)
                        .is_some_and(|content| !content.is_empty())
            })
        })
        .ok_or_else(|| {
            NativeCompactionFailure::Unsupported("response_without_compaction_item".to_string())
        })?;
    let item_tokens = raw_json
        .pointer("/usage/output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32;
    Ok((item.clone(), item_tokens))
}

fn error_detail(raw_json: &Value) -> String {
    let message = raw_json
        .get("error")
        .and_then(|error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
        })
        .or_else(|| raw_json.get("detail").and_then(Value::as_str))
        .unwrap_or("");
    let detail: String = message.chars().take(160).collect();
    if detail.is_empty() {
        String::new()
    } else {
        format!(":{detail}")
    }
}

impl AgentCore {
    /// The shared trigger state machine asked for a compaction.
    pub(crate) fn native_compaction_required(&self) -> bool {
        self.context_compress_required
    }

    fn native_compaction_record_slice(delta: &PromptDelta) -> Option<&PromptSlice> {
        delta
            .slices
            .iter()
            .find(|slice| slice.prompt_type == NATIVE_COMPACTION_RECORD_PROMPT_TYPE)
    }

    /// The stored record with its owning delta, regardless of view.
    fn native_compaction_record(&self) -> Option<(&PromptDelta, NativeCompactionRecord)> {
        self.deltas.iter().find_map(|delta| {
            let slice = Self::native_compaction_record_slice(delta)?;
            serde_json::from_str::<NativeCompactionRecord>(&slice.text)
                .ok()
                .map(|record| (delta, record))
        })
    }

    fn native_compaction_record_visible(delta: &PromptDelta) -> bool {
        Self::native_compaction_record_slice(delta)
            .is_some_and(|slice| !delta.hidden_slice_ids.contains(&slice.slice_id))
    }

    /// Delta ids whose slices the visible record covers; empty in full view.
    pub(crate) fn native_compaction_covered_in_view(&self) -> BTreeSet<String> {
        self.native_compaction_record()
            .filter(|(delta, _)| Self::native_compaction_record_visible(delta))
            .map(|(_, record)| record.covered.into_keys().collect())
            .unwrap_or_default()
    }

    /// Token cost of a record header slice: the item's provider-reported size
    /// stands in for the opaque content; the header itself is metadata.
    pub(crate) fn native_compaction_record_tokens(slice: &PromptSlice) -> Option<u32> {
        if slice.prompt_type != NATIVE_COMPACTION_RECORD_PROMPT_TYPE {
            return None;
        }
        serde_json::from_str::<NativeCompactionRecord>(&slice.text)
            .ok()
            .map(|record| record.item_tokens)
    }

    /// Replay view of the visible record, if any.
    pub(crate) fn native_compaction_replay(&self) -> Option<NativeCompactionReplay> {
        let (delta, record) = self.native_compaction_record()?;
        if !Self::native_compaction_record_visible(delta) {
            return None;
        }
        let mut item_text = String::new();
        for slice in &delta.slices {
            if slice.prompt_type == NATIVE_COMPACTION_ITEM_PROMPT_TYPE
                && !delta.hidden_slice_ids.contains(&slice.slice_id)
            {
                item_text.push_str(&slice.text);
            }
        }
        let item = serde_json::from_str(&item_text).ok()?;
        Some(NativeCompactionReplay {
            record_delta_id: delta.delta_id.clone(),
            identity: record.identity,
            covered_delta_ids: record.covered.into_keys().collect(),
            item,
        })
    }

    /// Aligns the stored record with the endpoint about to serve the request.
    /// The same identity hides the covered history and exposes the record for
    /// replay; any other identity restores the covered history and hides the
    /// record, so switching endpoints never loses pre-compaction context.
    pub(crate) fn sync_native_compaction_view(&mut self, identity: &str) -> bool {
        let Some((record_delta_id, record)) = self
            .native_compaction_record()
            .map(|(delta, record)| (delta.delta_id.clone(), record))
        else {
            return false;
        };
        let native_view = record.identity == identity;
        let mut changed = false;
        for delta in &mut self.deltas {
            let covered = record.covered.get(&delta.delta_id);
            if covered.is_none() && delta.delta_id != record_delta_id {
                continue;
            }
            for slice in &delta.slices {
                let target_hidden = if delta.delta_id == record_delta_id
                    && is_record_prompt_type(&slice.prompt_type)
                {
                    !native_view
                } else if covered.is_some_and(|ids| ids.contains(&slice.slice_id)) {
                    native_view
                } else {
                    continue;
                };
                let hidden = delta.hidden_slice_ids.contains(&slice.slice_id);
                if hidden == target_hidden {
                    continue;
                }
                if target_hidden {
                    delta.hidden_slice_ids.push(slice.slice_id.clone());
                } else {
                    delta.hidden_slice_ids.retain(|id| id != &slice.slice_id);
                }
                changed = true;
            }
        }
        if changed {
            // The view swap rewrites what the model sees; provider usage and
            // resource observations belong to the previous view.
            self.observed_resource_caps = None;
            self.touched_paths.clear();
            self.last_observed_prompt_tokens = 0;
        }
        changed
    }

    /// Restores the history covered by a record whose delta is about to be
    /// discarded wholesale: without the item the native view cannot return,
    /// so the covered slices must become visible again.
    pub(crate) fn restore_native_compaction_covered(&mut self, removed: &HashSet<String>) {
        let mut covered = Vec::new();
        for delta in &self.deltas {
            if !removed.contains(&delta.delta_id) {
                continue;
            }
            if let Some(slice) = Self::native_compaction_record_slice(delta) {
                if let Ok(record) = serde_json::from_str::<NativeCompactionRecord>(&slice.text) {
                    covered.extend(record.covered);
                }
            }
        }
        if covered.is_empty() {
            return;
        }
        for delta in &mut self.deltas {
            if let Some(ids) = covered
                .iter()
                .find_map(|(delta_id, ids)| (delta_id == &delta.delta_id).then_some(ids))
            {
                delta.hidden_slice_ids.retain(|id| !ids.contains(id));
            }
        }
    }

    /// Stores a provider compaction item as the replacement of the visible
    /// history and completes the bookkeeping shared with the model-driven
    /// `context_compress` path. Returns the reduction report for the UI.
    pub(crate) fn record_native_compaction(
        &mut self,
        identity: &str,
        item: Value,
        item_tokens: u32,
    ) -> CoreContextCompressTopic {
        let estimated_before = self.dynamic_context_token_estimate();
        let threshold_compaction_requested = self.threshold_compaction_reasoning_required;
        let verification = threshold_compaction_requested.then_some(
            if self.threshold_compaction_followup_state
                == ThresholdCompactionFollowupState::FollowupPending
            {
                PostCompactionVerification::Followup
            } else {
                PostCompactionVerification::Initial
            },
        );
        // Every visible slice is folded into the item. A previous record,
        // if any, is retired by this one and must hand over the history it
        // hid, otherwise that history would stay hidden with nothing able to
        // restore it. Only record-hidden slices are inherited: slices hidden
        // by other means were never part of the model's window.
        let previous_record = self
            .native_compaction_record()
            .filter(|(delta, _)| Self::native_compaction_record_visible(delta))
            .map(|(delta, record)| (delta.delta_id.clone(), record.covered));
        let mut covered = previous_record
            .as_ref()
            .map(|(_, covered)| covered.clone())
            .unwrap_or_default();
        for delta in &self.deltas {
            let ids: Vec<String> = prompt_render::render_delta_slices(delta)
                .iter()
                .filter(|slice| !is_record_prompt_type(&slice.prompt_type))
                .map(|slice| slice.slice_id.clone())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let entry = covered.entry(delta.delta_id.clone()).or_default();
            for id in ids {
                if !entry.contains(&id) {
                    entry.push(id);
                }
            }
        }
        // The retired record's own delta (header, item, anchor notes) leaves
        // with it; nothing of it remains to restore.
        if let Some((previous_delta_id, _)) = &previous_record {
            covered.remove(previous_delta_id);
        }
        let covered_slice_ids: Vec<String> = covered.values().flatten().cloned().collect();
        let record = NativeCompactionRecord {
            identity: identity.to_string(),
            covered,
            item_tokens,
        };
        let _shrink_report = self.apply_prompt_shrink(&[], &covered_slice_ids);
        self.deltas
            .retain(|delta| Self::native_compaction_record_slice(delta).is_none());
        // Images are not part of the opaque item; release them all.
        let _released_attachments = self.apply_attachment_keep_decision(&[]);
        self.forced_compaction_refusals = 0;
        self.invalid_compact_attempts = 0;
        self.context_compress_required = false;
        self.threshold_compaction_reasoning_required = false;
        self.manual_compact_trailer_pending = false;
        self.pending_compact_request_notice = None;
        self.process_scope_prompted_session = None;
        self.rendered_native_mcp_section = None;
        let mut slices = vec![
            (
                NATIVE_COMPACTION_RECORD_PROMPT_TYPE.to_string(),
                serde_json::to_string(&record).unwrap_or_else(|_| "{}".to_string()),
            ),
            (
                NATIVE_COMPACTION_ITEM_PROMPT_TYPE.to_string(),
                item.to_string(),
            ),
        ];
        slices.extend(self.compaction_anchor_notes());
        slices.push((
            "context_compressed".to_string(),
            self.context_compressed_note(),
        ));
        self.append_delta(slices);
        self.pending_runtime_state_reminder = false;
        self.post_compaction_verification = verification;
        let estimated_after = self.dynamic_context_token_estimate();
        CoreContextCompressTopic {
            estimated_before_tokens: estimated_before.total_tokens(),
            estimated_after_tokens: estimated_after.total_tokens(),
            estimated_text_before_tokens: estimated_before.text_tokens,
            estimated_text_after_tokens: estimated_after.text_tokens,
            estimated_native_before_tokens: estimated_before.native_tokens,
            estimated_native_after_tokens: estimated_after.native_tokens,
            discarded_delta_ids: Vec::new(),
            offloaded_delta_ids: Vec::new(),
            scratch_id: None,
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/native_compaction_tests.rs"]
mod tests;
