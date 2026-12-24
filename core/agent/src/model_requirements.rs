//! Protocol-neutral endpoint contract and per-call requirements.
//! No provider payload field names or URL heuristics belong in this layer.
use crate::model_catalog::CatalogModel;
use crate::reasoning::{EffectiveReasoning, ReasoningDemand, ReasoningPreference};
use crate::ModelServiceConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointRequirements {
    /// Zero denotes legacy policy, one denotes explicit daily/adaptive policy.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub provider: Option<String>,
    /// None means unknown; an empty declared set is invalid.
    #[serde(default)]
    pub allowed_reasoning: Option<Vec<String>>,
    #[serde(default)]
    pub adaptive_reasoning: Option<bool>,
    /// Optional non-secret protocol mapping for a custom endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<crate::endpoint_wire::EndpointWire>,
    /// Template suggestions vs explicit user edits. Never contains credentials.
    #[serde(default)]
    pub field_sources: BTreeMap<String, FieldSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldSource {
    Template,
    User,
}

pub fn provider(config: &ModelServiceConfig) -> Option<&str> {
    config
        .openai_compatible
        .requirements
        .provider
        .as_deref()
        .or_else(|| {
            if config.openai_compatible.requirements.version > 0 {
                return None;
            }
            config
                .openai_compatible
                .catalog_id
                .as_deref()
                .and_then(|id| crate::model_catalog::models().iter().find(|m| m.id == id))
                .map(|m| m.provider.as_str())
        })
}

pub fn capabilities(config: &ModelServiceConfig) -> Option<&'static CatalogModel> {
    let provider = provider(config)?;
    crate::model_catalog::models()
        .iter()
        .find(|m| m.provider == provider && m.model == config.model)
}

impl EndpointRequirements {
    pub fn validate(&self) -> Result<(), String> {
        if self.version > 1 {
            return Err("unsupported_model_requirements_version".into());
        }
        if let Some(provider) = &self.provider {
            if crate::model_catalog::provider_spec(provider).is_none() {
                return Err("model_provider_adapter_not_implemented".into());
            }
        }
        if let Some(levels) = &self.allowed_reasoning {
            if levels.is_empty()
                || levels.len() > 16
                || levels.iter().enumerate().any(|(i, v)| {
                    v.is_empty()
                        || v.len() > 32
                        || !v
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                        || levels[..i].contains(v)
                })
            {
                return Err("invalid_allowed_reasoning".into());
            }
        }
        if let Some(wire) = &self.wire {
            if self.version != 1 || self.provider.is_some() {
                return Err("endpoint_wire_requires_custom_chat".into());
            }
            if serde_json::to_vec(self).map_or(true, |s| s.len() > 8192) {
                return Err("model_requirements_too_large".into());
            }
            wire.validate(self.allowed_reasoning.as_deref())?;
        }
        const FIELDS: &[&str] = &[
            "name",
            "model",
            "provider",
            "api_protocol",
            "base_url",
            "function_calling",
            "stream",
            "reasoning_effort",
            "allowed_reasoning",
            "adaptive_reasoning",
            "max_llm_input_tokens",
            "max_llm_output_tokens",
        ];
        if self
            .field_sources
            .keys()
            .any(|k| !FIELDS.contains(&k.as_str()))
        {
            return Err("invalid_endpoint_field_source".into());
        }
        Ok(())
    }
}

pub fn validate_config(config: &ModelServiceConfig) -> Result<(), String> {
    let settings = &config.openai_compatible.requirements;
    settings.validate()?;
    if let Some(wire) = &settings.wire {
        wire.validate_config(config)?;
    }
    if let Some(p) = provider(config) {
        // Provider-level admission is table-driven (model_catalog::PROVIDERS);
        // per-model protocol admission stays closed by the catalog profiles.
        if let Some(spec) = crate::model_catalog::provider_spec(p) {
            if !spec
                .allowed_protocols
                .contains(&config.api_protocol.label())
            {
                return Err("provider_protocol_adapter_not_implemented".into());
            }
        }
    }
    let selected = if config.openai_compatible.enable_thinking == Some(false) {
        Some("none")
    } else {
        config
            .openai_compatible
            .reasoning_effort
            .as_deref()
            .map(|e| if e == "disabled" { "none" } else { e })
    };
    let selected = selected.or_else(|| {
        if settings.version > 0 {
            capabilities(config).map(|m| m.default_effort.as_str())
        } else {
            None
        }
    });
    if let Some(allowed) = &settings.allowed_reasoning {
        if selected.is_some_and(|e| !allowed.iter().any(|v| v == e)) {
            return Err("daily_reasoning_not_in_allowed_set".into());
        }
    }
    if let Some(model) = capabilities(config) {
        if let Some(allowed) = &settings.allowed_reasoning {
            if allowed.iter().any(|e| !model.efforts.contains(e)) {
                return Err("allowed_reasoning_exceeds_model_capability".into());
            }
        }
        crate::model_catalog::validate(
            &model.id,
            &config.model,
            config.api_protocol.label(),
            selected,
            config.max_llm_input_tokens,
            config.max_llm_output_tokens,
        )?;
    } else if provider(config)
        .and_then(crate::model_catalog::provider_spec)
        .is_some_and(|spec| spec.requires_catalog)
    {
        // Model-dependent disable semantics require a catalog descriptor.
        return Err("model_capabilities_not_declared".into());
    }
    Ok(())
}

/// Resolve the effective policy for one request. `critical` is the H1
/// scheduling flag; `adjust` is the model-requested offset relative to H0
/// (see `reasoning::resolve_daily`). The offset only applies to the daily
/// policy with a declared ordered subset and never to a protocol-fixed effort.
pub fn resolve_reasoning(
    config: &ModelServiceConfig,
    critical: bool,
    adjust: i32,
) -> EffectiveReasoning {
    let settings = &config.openai_compatible.requirements;
    let model = capabilities(config);
    let preference = ReasoningPreference::from_legacy(
        config.openai_compatible.enable_thinking,
        config.openai_compatible.reasoning_effort.as_deref(),
    );
    if settings.version == 0 {
        return preference.resolve(
            if critical || config.openai_compatible.catalog_id.is_some() {
                ReasoningDemand::Required
            } else {
                ReasoningDemand::Ordinary
            },
        );
    }
    let daily = match preference {
        ReasoningPreference::Unspecified => model.map(|m| m.default_effort.as_str()),
        ReasoningPreference::Disabled => Some("none"),
        ReasoningPreference::Enabled { .. } => config
            .openai_compatible
            .reasoning_effort
            .as_deref()
            .or_else(|| model.map(|m| m.default_effort.as_str())),
    };
    // An unset daily value still has to respect the declared capability subset.
    // Validation rejects an excluded default rather than silently selecting one.
    // Ordering is model-declared, not UI checkbox order. Without a descriptor,
    // a declared list is the user's ordered capability statement.
    let levels: Vec<String> = match model {
        Some(m) => m
            .efforts
            .iter()
            .filter(|e| {
                settings
                    .allowed_reasoning
                    .as_ref()
                    .is_none_or(|a| a.contains(e))
            })
            .cloned()
            .collect(),
        None => settings.allowed_reasoning.clone().unwrap_or_default(),
    };
    let fixed = model
        .and_then(|m| {
            m.protocols
                .iter()
                .find(|p| p.protocol == config.api_protocol.label())
        })
        .and_then(|p| p.fixed_effort.as_deref());
    crate::reasoning::resolve_daily(
        daily,
        config.openai_compatible.enable_thinking == Some(true),
        settings.adaptive_reasoning,
        &levels,
        critical && fixed.is_none(),
        if fixed.is_none() { adjust } else { 0 },
    )
}

/// The model-facing `reason_effort` tool can only move within a declared
/// ordered subset. Legacy (version 0) endpoints, unknown orderings, disabled
/// reasoning and protocol-fixed efforts fail closed: the tool is neither
/// exposed nor accepted.
pub fn reasoning_adjust_available(config: &ModelServiceConfig) -> bool {
    let settings = &config.openai_compatible.requirements;
    if settings.version == 0 || config.openai_compatible.enable_thinking == Some(false) {
        return false;
    }
    let Some(model) = capabilities(config) else {
        return settings.allowed_reasoning.is_some();
    };
    if model
        .protocols
        .iter()
        .find(|p| p.protocol == config.api_protocol.label())
        .and_then(|p| p.fixed_effort.as_deref())
        .is_some()
    {
        return false;
    }
    match (
        &config.openai_compatible.reasoning_effort,
        settings.allowed_reasoning.as_ref(),
    ) {
        (Some(_), _) | (None, Some(_)) => true,
        (None, None) => !model.efforts.is_empty(),
    }
}

/// Host projection for the `reason_effort` tool: whether it may be offered
/// for this endpoint, the ordered non-disabled levels it moves within, and
/// the index of the daily level inside that list. Both come from the same
/// resolution `resolve_reasoning` uses, so `at_limit` matches the wire.
pub fn reasoning_adjust_projection(
    config: &ModelServiceConfig,
) -> (bool, Option<(Vec<String>, usize)>) {
    if !reasoning_adjust_available(config) {
        return (false, None);
    }
    let settings = &config.openai_compatible.requirements;
    let levels: Vec<String> = match capabilities(config) {
        Some(m) => m
            .efforts
            .iter()
            .filter(|e| {
                settings
                    .allowed_reasoning
                    .as_ref()
                    .is_none_or(|a| a.contains(e))
            })
            .filter(|e| !matches!(e.as_str(), "none" | "disabled"))
            .cloned()
            .collect(),
        None => settings
            .allowed_reasoning
            .iter()
            .flatten()
            .filter(|e| !matches!(e.as_str(), "none" | "disabled"))
            .cloned()
            .collect(),
    };
    let daily = resolve_reasoning(config, false, 0)
        .intensity_label()
        .to_owned();
    let Some(anchor) = levels.iter().position(|v| v == &daily) else {
        return (false, None);
    };
    if levels.len() < 2 {
        return (false, None);
    }
    (true, Some((levels, anchor)))
}

/// Whether one more `reason_effort` step in `direction` would change the
/// effective wire level. `None` when the tool is unavailable for this config.
pub fn reasoning_adjust_outcome(
    config: &ModelServiceConfig,
    current: i32,
    direction: i32,
) -> Option<bool> {
    if !reasoning_adjust_available(config) {
        return None;
    }
    let from = resolve_reasoning(config, false, current);
    let to = resolve_reasoning(config, false, current + direction);
    Some(label(&from) != label(&to))
}

fn label(reasoning: &EffectiveReasoning) -> String {
    match reasoning {
        EffectiveReasoning::Disabled => "none".to_owned(),
        EffectiveReasoning::Enabled { intensity } => intensity.clone().unwrap_or_default(),
        EffectiveReasoning::Unspecified => String::new(),
    }
}

/// True when the policy is above the normal H0 baseline in the declared
/// ordering. Used for the model-facing trailer, which is only for increases.
pub fn is_above_daily(config: &ModelServiceConfig, reasoning: &EffectiveReasoning) -> bool {
    let settings = &config.openai_compatible.requirements;
    if settings.version == 0 {
        return false;
    }
    let steps: Vec<&String> = match capabilities(config) {
        Some(m) => m
            .efforts
            .iter()
            .filter(|e| {
                settings
                    .allowed_reasoning
                    .as_ref()
                    .is_none_or(|a| a.contains(e))
            })
            .collect(),
        None => settings.allowed_reasoning.iter().flatten().collect(),
    };
    let position = |r: &EffectiveReasoning| match r {
        EffectiveReasoning::Enabled { intensity } => intensity
            .as_deref()
            .and_then(|level| steps.iter().position(|v| v.as_str() == level)),
        _ => None,
    };
    match (
        position(&resolve_reasoning(config, false, 0)),
        position(reasoning),
    ) {
        (Some(a), Some(b)) => b > a,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReasoningUpgrade {
    pub from: String,
    pub to: String,
}

/// UI-neutral projection: only a real, known change of the wire level between
/// two consecutive requests is a notice. `previous` is the level the last
/// request of this turn used (None before the first request, which compares
/// against H0). The projection is direction-agnostic; the UI decides how to
/// phrase it.
pub fn reasoning_change(
    config: &ModelServiceConfig,
    previous: Option<&str>,
    critical: bool,
    adjust: i32,
) -> Option<ReasoningUpgrade> {
    if config.openai_compatible.requirements.version == 0 {
        return None;
    }
    let baseline = label(&resolve_reasoning(config, false, 0));
    if baseline.is_empty() {
        return None;
    }
    let from = previous
        .filter(|p| !p.is_empty())
        .unwrap_or(&baseline)
        .to_owned();
    let to = label(&resolve_reasoning(config, critical, adjust));
    (from != to).then_some(ReasoningUpgrade { from, to })
}

/// Backward-compatible H0 → H1 projection used by tests and callers that do
/// not track the previous request.
pub fn reasoning_upgrade(config: &ModelServiceConfig, critical: bool) -> Option<ReasoningUpgrade> {
    if !critical {
        return None;
    }
    reasoning_change(config, None, critical, 0)
}
