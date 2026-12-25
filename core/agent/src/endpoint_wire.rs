//! Declarative, non-secret Chat wire settings for one custom endpoint. The
//! ordered policy lives in model_requirements; this table never selects a level.
use crate::{reasoning::EffectiveReasoning, ModelServiceConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

type Fields = BTreeMap<String, Value>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EndpointWire {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reasoning_by_effort: BTreeMap<String, Fields>,
    pub omit_stream_options: bool,
    pub required_tool_choice: bool,
    pub replay_reasoning_content: bool,
    pub auth: Auth,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    #[default]
    Bearer,
    ApiKey,
    XApiKey,
}

const KEYS: &[&str] = &[
    "reasoning_effort",
    "reasoning",
    "thinking",
    "enable_thinking",
    "thinking_budget",
    "reasoning_budget",
    "chat_template_kwargs",
];

// Only literal bounded JSON can be projected from the declarative table. A
// custom identifier may name a gateway field, but not core routing, message,
// transport, or credential fields. Known reasoning fields retain type checks.
fn identifier(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.as_bytes()[0].is_ascii_alphabetic()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn private_or_executable(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "password",
        "authorization",
        "credential",
        "api_key",
        "apikey",
        "secret",
        "access_token",
    ]
    .iter()
    .any(|word| key.contains(word))
        || matches!(
            key.as_str(),
            "token" | "command" | "script" | "exec" | "headers" | "url" | "base_url" | "cookie"
        )
}

fn valid_value(value: &Value, depth: usize) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::Number(n) => n.as_u64().is_some_and(|v| v <= u32::MAX as u64),
        Value::String(v) => {
            !v.is_empty()
                && v.len() <= 32
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }
        Value::Object(map) if depth < 3 && map.len() <= 16 => map
            .iter()
            .all(|(k, v)| identifier(k) && !private_or_executable(k) && valid_value(v, depth + 1)),
        _ => false,
    }
}

impl EndpointWire {
    pub(crate) fn validate(&self, allowed: Option<&[String]>) -> Result<(), String> {
        if self.reasoning_by_effort.is_empty() {
            return Ok(());
        }
        let levels = allowed.ok_or("endpoint_wire_levels_required")?;
        if levels.len() != self.reasoning_by_effort.len()
            || levels
                .iter()
                .any(|l| l == "disabled" || !self.reasoning_by_effort.contains_key(l))
        {
            return Err("endpoint_wire_level_mismatch".into());
        }
        for fields in self.reasoning_by_effort.values() {
            if fields.len() > 16 {
                return Err("endpoint_wire_too_many_fields".into());
            }
            let mut extensions = Fields::new();
            for (key, value) in fields {
                let valid = match key.as_str() {
                    "reasoning_effort" => value.is_string(),
                    "enable_thinking" => value.is_boolean(),
                    "thinking_budget" | "reasoning_budget" => value.is_u64(),
                    "thinking" | "reasoning" | "chat_template_kwargs" => value.is_object(),
                    _ => {
                        extensions.insert(key.clone(), Value::Null);
                        identifier(key)
                            && !private_or_executable(key)
                            && !KEYS
                                .iter()
                                .chain(&[
                                    "max_completion_tokens",
                                    "functions",
                                    "function_call",
                                    "n",
                                    "store",
                                    "previous_response_id",
                                    "prompt_cache_key",
                                    "prompt_cache_retention",
                                    "cache_control",
                                ])
                                .any(|managed| key.eq_ignore_ascii_case(managed))
                    }
                };
                if !valid || !valid_value(value, 0) {
                    return Err("endpoint_wire_invalid_field".into());
                }
            }
            crate::validate_model_request_fields(&extensions)
                .map_err(|_| "endpoint_wire_invalid_field")?;
        }
        Ok(())
    }

    fn managed_keys(&self) -> impl Iterator<Item = &str> {
        KEYS.iter().copied().chain(
            self.reasoning_by_effort
                .values()
                .flat_map(|row| row.keys().map(String::as_str)),
        )
    }

    pub(crate) fn validate_config(&self, config: &ModelServiceConfig) -> Result<(), String> {
        if config.api_protocol != crate::ApiProtocol::OpenAiCompatible
            || config.openai_compatible.catalog_id.is_some()
        {
            return Err("endpoint_wire_requires_custom_chat".into());
        }
        if self.auth != Auth::Bearer
            && config.http_headers.keys().any(|name| {
                ["authorization", "x-api-key", "api-key"]
                    .iter()
                    .any(|key| name.eq_ignore_ascii_case(key))
            })
        {
            return Err("endpoint_wire_conflicting_auth".into());
        }
        if !self.reasoning_by_effort.is_empty() {
            if config.openai_compatible.reasoning_effort.is_none() {
                return Err("endpoint_wire_daily_required".into());
            }
            if config
                .request_fields
                .keys()
                .any(|k| self.managed_keys().any(|f| k.eq_ignore_ascii_case(f)))
            {
                return Err("endpoint_wire_conflicting_request_field".into());
            }
        }
        Ok(())
    }

    pub(crate) fn apply(&self, body: &mut Value, level: &EffectiveReasoning) -> bool {
        let object = body.as_object_mut().expect("request object");
        if self.omit_stream_options {
            object.remove("stream_options");
        }
        let key = match level {
            EffectiveReasoning::Disabled => "none",
            EffectiveReasoning::Enabled { intensity: Some(s) } => s.as_str(),
            _ => return false,
        };
        let Some(fields) = self.reasoning_by_effort.get(key) else {
            return false;
        };
        for name in self.managed_keys() {
            object.remove(name);
        }
        object.extend(fields.clone());
        true
    }

    pub(crate) fn check_payload(&self, body: &Value, expected: &Value) -> Result<(), String> {
        if self.omit_stream_options && body.get("stream_options").is_some() {
            return Err("endpoint_wire_stream_options_mismatch".into());
        }
        if !self.reasoning_by_effort.is_empty()
            && self
                .managed_keys()
                .any(|name| body.get(name) != expected.get(name))
        {
            return Err("endpoint_wire_reasoning_mismatch".into());
        }
        Ok(())
    }

    pub(crate) fn fingerprint(&self) -> String {
        crate::stable_text_fingerprint(&serde_json::to_string(self).expect("serializable wire"))
    }
}

pub(crate) fn continuation_identity(config: &ModelServiceConfig) -> Option<String> {
    if let Some(wire) = &config.openai_compatible.requirements.wire {
        let id = config
            .interaction
            .model_endpoint_id
            .as_deref()
            .filter(|s| !s.is_empty())?;
        return Some(format!(
            "endpoint:{}",
            crate::stable_text_fingerprint(&format!(
                "{id}\0{}\0{}",
                config.base_url,
                wire.fingerprint()
            ))
        ));
    }
    crate::model_requirements::capabilities(config).map(|m| m.id.clone())
}
