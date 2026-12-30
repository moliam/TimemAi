use super::*;
use crate::reasoning::{ReasoningDemand, ReasoningPreference};
use std::sync::{Mutex, OnceLock};

/// `configure_audit_storage` flips process-global atomics, so every test that
/// depends on the request-body switch must hold this lock while asserting.
fn audit_body_switch_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}
use crate::{ModelImagePart, NativeExchange, NativeToolChoice, NativeToolResult, ToolCallMode};

fn config(api_protocol: ApiProtocol) -> ModelServiceConfig {
    ModelServiceConfig {
        interaction: Default::default(),
        model: "test-model".to_string(),
        base_url: "https://example.invalid/v1".to_string(),
        api_key: "dummy".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        timeout_secs: 1,
        max_llm_output_tokens: 10_000,
        max_llm_input_tokens: 100_000,
        api_protocol,
        response_protocol: ResponseProtocolKind::Json,
        openai_compatible: crate::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

#[test]
fn model_service_defaults_are_protocol_based() {
    assert_eq!(
        parse_api_protocol("openai-compatible").unwrap(),
        ApiProtocol::OpenAiCompatible
    );
    assert_eq!(
        parse_api_protocol("responses").unwrap(),
        ApiProtocol::OpenAiResponses
    );
    assert_eq!(
        parse_api_protocol("claude").unwrap(),
        ApiProtocol::Anthropic
    );
    assert!(parse_api_protocol("unknown").is_err());

    assert_eq!(default_api_protocol(), ApiProtocol::OpenAiCompatible);
    assert_eq!(default_model(), "qwen-plus");
}

#[test]
fn custom_model_headers_override_protocol_defaults_case_insensitively() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config
        .http_headers
        .insert("authorization".to_string(), "Basic custom".to_string());
    config
        .http_headers
        .insert("X-Tenant".to_string(), "tenant-one".to_string());
    let request = prepare_model_http_request(&config, "hello");
    assert!(request
        .headers
        .iter()
        .any(|(name, value)| name == "Authorization" && value == "Basic custom"));
    assert!(request
        .headers
        .iter()
        .any(|(name, value)| name == "X-Tenant" && value == "tenant-one"));
    assert_eq!(
        request
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            .count(),
        1
    );
}

#[test]
fn model_and_base_url_defaults_do_not_require_service_identity() {
    assert!(is_default_model("qwen-plus"));
    assert!(!is_default_model("claude-sonnet-4"));
    assert!(is_default_base_url(
        &ApiProtocol::OpenAiCompatible,
        "https://dashscope.aliyuncs.com/compatible-mode/v1/"
    ));
    assert!(!is_default_base_url(
        &ApiProtocol::OpenAiResponses,
        "https://example.invalid/v1"
    ));
    assert_eq!(
        default_base_url(&ApiProtocol::OpenAiResponses),
        "https://api.openai.com/v1"
    );
    assert_eq!(
        default_base_url(&ApiProtocol::Anthropic),
        "https://api.anthropic.com"
    );
}

#[test]
fn openai_compatible_request_uses_messages_and_structured_output() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;
    config.model = "qwen-plus".to_string();
    config.max_llm_output_tokens = 2048;
    let body = build_model_request(
        &config,
        &[ModelPromptBlock {
            role: ModelPromptRole::System,
            text: "Return JSON".to_string(),
            cache: ModelCacheControl::Ephemeral,
        }],
        StructuredOutputHint::JsonObject,
    );

    assert_eq!(body["max_tokens"], 2048);
    assert_eq!(body["model"], "qwen-plus");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["response_format"]["type"], "json_object");
}

#[test]
fn custom_request_fields_are_merged_as_typed_top_level_json() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.request_fields = BTreeMap::from([
        ("service_tier".to_string(), json!("fast")),
        (
            "vendor_options".to_string(),
            json!({"priority": 2, "enabled": true}),
        ),
    ]);
    let body = build_model_request(&config, &[], StructuredOutputHint::None);
    assert_eq!(body["service_tier"], "fast");
    assert_eq!(body["vendor_options"]["priority"], 2);
    assert_eq!(body["vendor_options"]["enabled"], true);
}

#[test]
fn custom_request_fields_reject_reserved_request_keys() {
    assert!(validate_model_request_fields(&BTreeMap::from([(
        "model".to_string(),
        json!("override"),
    )]))
    .is_err());
    assert!(
        validate_model_request_fields(&BTreeMap::from([("messages".to_string(), json!([]),)]))
            .is_err()
    );
    assert_eq!(
        validate_model_request_fields(&BTreeMap::from([(
            "service_tier".to_string(),
            json!("fast"),
        )])),
        Ok(())
    );
}

#[test]
fn openai_compatible_cache_mode_auto_uses_server_side_prefix_caching_without_wire_marks() {
    let config = config(ApiProtocol::OpenAiCompatible);
    let body = build_model_request(
        &config,
        &[ModelPromptBlock {
            role: ModelPromptRole::System,
            text: "stable prefix".to_string(),
            cache: ModelCacheControl::Ephemeral,
        }],
        StructuredOutputHint::None,
    );

    assert!(body["messages"][0].get("cache_control").is_none());
    let prepared = prepare_model_request(
        &config,
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
    );
    assert_eq!(prepared.cache_wire_mode, "auto");
    assert_eq!(prepared.cache_mark_count, 0);
    assert!(!prepared.cache_fallback);
}

#[test]
fn openai_compatible_cache_mode_off_does_not_send_wire_marks() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Off;
    let body = build_model_request(
        &config,
        &[ModelPromptBlock {
            role: ModelPromptRole::System,
            text: "stable prefix".to_string(),
            cache: ModelCacheControl::Ephemeral,
        }],
        StructuredOutputHint::None,
    );

    assert!(body["messages"][0].get("cache_control").is_none());
    let prepared = prepare_model_request(
        &config,
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
    );
    assert_eq!(prepared.cache_wire_mode, "off");
    assert_eq!(prepared.cache_mark_count, 0);
}

#[test]
fn openai_compatible_cache_mode_ephemeral_sends_planned_wire_marks() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;
    let prepared = prepare_model_request(
        &config,
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
    );

    assert_eq!(
        prepared.body["messages"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(prepared.cache_wire_mode, "ephemeral");
    let actual_mark_count = prepared.body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message.get("cache_control").is_some())
        .count();
    assert!(actual_mark_count > 0);
    assert_eq!(prepared.cache_mark_count, actual_mark_count);
}

#[test]
fn openai_compatible_request_supports_official_thinking_stream_options() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.model = "ZHIPU/GLM-5.2".to_string();
    config.openai_compatible = OpenAiCompatibleOptions {
        requirements: Default::default(),
        catalog_id: None,
        enable_thinking: Some(true),
        reasoning_effort: Some("max".to_string()),
        stream: true,
        cache_mode: OpenAiCompatibleCacheMode::Auto,
    };

    let blocks = &[ModelPromptBlock {
        role: ModelPromptRole::User,
        text: "hello".to_string(),
        cache: ModelCacheControl::None,
    }];
    let body =
        build_model_request_with_reasoning(&config, blocks, StructuredOutputHint::None, true);

    assert_eq!(body["enable_thinking"], true);
    assert_eq!(body["reasoning_effort"], "max");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
}

#[test]
fn structured_output_strategy_is_response_and_api_protocol_specific() {
    let mut aliyun = config(ApiProtocol::OpenAiCompatible);
    aliyun.response_protocol = ResponseProtocolKind::Json;
    assert_eq!(
        plan_structured_output(&aliyun),
        StructuredOutputHint::JsonObject
    );

    aliyun.response_protocol = ResponseProtocolKind::Xml;
    assert_eq!(plan_structured_output(&aliyun), StructuredOutputHint::None);
    let xml_body = build_model_request(
        &aliyun,
        &[ModelPromptBlock {
            role: ModelPromptRole::System,
            text: "The top-level response is XML, not JSON or Markdown.".to_string(),
            cache: ModelCacheControl::None,
        }],
        plan_structured_output(&aliyun),
    );
    assert!(xml_body.get("response_format").is_none());

    let mut custom = config(ApiProtocol::OpenAiCompatible);
    custom.response_protocol = ResponseProtocolKind::Json;
    assert_eq!(
        plan_structured_output(&custom),
        StructuredOutputHint::JsonObject
    );
    let body = build_model_request(
        &custom,
        &[ModelPromptBlock {
            role: ModelPromptRole::System,
            text: "hello".to_string(),
            cache: ModelCacheControl::None,
        }],
        plan_structured_output(&custom),
    );
    assert_eq!(body["response_format"]["type"], "json_object");

    let anthropic = config(ApiProtocol::Anthropic);
    assert_eq!(
        plan_structured_output(&anthropic),
        StructuredOutputHint::None
    );
}

#[test]
fn anthropic_request_maps_cache_strategy_blocks_to_content_blocks() {
    let mut config = config(ApiProtocol::Anthropic);
    config.model = "claude-sonnet-4-20250514".to_string();
    config.max_llm_output_tokens = 2048;
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## ASSISTANT\ndelta1\n[END DELTA]\n[BEGIN DELTA]\ndelta_id: pd_2\n\n## USER\ndelta2\n[END DELTA]";

    let prepared = prepare_model_request(&config, prompt);
    let body = prepared.body;

    assert_eq!(body["max_tokens"], 2048);
    assert_eq!(body["system"][0]["text"], "STATIC");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert!(body["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("delta1"));
    assert_eq!(
        body["messages"][0]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert!(body["messages"][0]["content"][1]["text"]
        .as_str()
        .unwrap()
        .contains("delta2"));
    assert_eq!(
        body["messages"][0]["content"][1]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn anthropic_request_sends_the_current_response_trailer_as_an_uncached_tail() {
    let config = config(ApiProtocol::Anthropic);
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nhello\n[END DELTA]\n\nContinue the work and follow the language guidance in the system prompt. Respond as the protocol requires:";

    let prepared = prepare_model_request(&config, prompt);
    let content = prepared.body["messages"][0]["content"].as_array().unwrap();

    assert!(content.iter().any(|block| {
        block["text"]
            .as_str()
            .is_some_and(|text| text.contains("hello"))
    }));
    assert_eq!(
        content.last().unwrap()["text"],
        "Continue the work and follow the language guidance in the system prompt. Respond as the protocol requires:"
    );
    assert!(content.last().unwrap().get("cache_control").is_none());
}

#[test]
fn openai_responses_request_uses_official_shape() {
    let mut config = config(ApiProtocol::OpenAiResponses);
    config.model = "gpt-4o".to_string();
    config.max_llm_output_tokens = 2048;
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC_GLOBAL\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nhello\n[END DELTA]";

    let prepared = prepare_model_request(&config, prompt);
    let body = prepared.body;

    assert_eq!(config.endpoint(), "https://example.invalid/v1/responses");
    assert_eq!(body["model"], "gpt-4o");
    assert_eq!(body["max_output_tokens"], 2048);
    assert!(body["instructions"]
        .as_str()
        .unwrap()
        .contains("STATIC_GLOBAL"));
    assert!(body["input"].as_str().unwrap().contains("[BEGIN DELTA]"));
    assert!(body.get("messages").is_none());
    assert!(body.get("max_llm_output_tokens").is_none());
    assert!(body.get("reasoning").is_none());
}

#[test]
fn openai_compatible_reasoning_effort_disabled_turns_thinking_off() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.reasoning_effort = Some("disabled".to_string());

    let body = build_model_request(
        &config,
        &[ModelPromptBlock {
            role: ModelPromptRole::User,
            text: "hello".to_string(),
            cache: ModelCacheControl::None,
        }],
        StructuredOutputHint::None,
    );

    assert_eq!(body["reasoning_effort"], "none");
    assert!(body.get("thinking").is_none());
}

#[test]
fn openai_responses_reasoning_effort_disabled_maps_to_none() {
    let mut config = config(ApiProtocol::OpenAiResponses);
    config.openai_compatible.reasoning_effort = Some("disabled".to_string());

    let prepared = prepare_model_request(&config, "hello");

    assert_eq!(prepared.body["reasoning"]["effort"], "none");
}

#[test]
fn openai_responses_request_carries_reasoning_effort_only_for_critical_requests() {
    let mut config = config(ApiProtocol::OpenAiResponses);
    config.openai_compatible.reasoning_effort = Some("high".to_string());

    let ordinary = prepare_model_request(&config, "hello");
    assert_eq!(ordinary.body["reasoning"]["effort"], "none");

    let critical = prepare_model_request_with_reasoning(&config, "hello", true);
    assert_eq!(critical.body["reasoning"]["effort"], "high");
}

#[test]
fn ordinary_requests_disable_reasoning_by_default() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible = OpenAiCompatibleOptions {
        requirements: Default::default(),
        catalog_id: None,
        enable_thinking: Some(true),
        reasoning_effort: Some("high".to_string()),
        stream: false,
        cache_mode: OpenAiCompatibleCacheMode::Auto,
    };
    let blocks = &[ModelPromptBlock {
        role: ModelPromptRole::User,
        text: "hello".to_string(),
        cache: ModelCacheControl::None,
    }];

    let ordinary =
        build_model_request_with_reasoning(&config, blocks, StructuredOutputHint::None, false);
    assert_eq!(ordinary["enable_thinking"], false);
    assert_eq!(ordinary["reasoning_effort"], "none");
    assert!(ordinary.get("thinking").is_none());

    let critical =
        build_model_request_with_reasoning(&config, blocks, StructuredOutputHint::None, true);
    assert_eq!(critical["enable_thinking"], true);
    assert_eq!(critical["reasoning_effort"], "high");
    assert!(critical.get("thinking").is_none());
}

#[test]
fn openai_compatible_request_splits_static_and_dynamic_prompt() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC_GLOBAL\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nsecret\n[END DELTA]";

    let prepared = prepare_model_request(&config, prompt);
    let body = prepared.body;
    let system_content = body["messages"][0]["content"].as_str().unwrap();
    let user_content = body["messages"][1]["content"].as_str().unwrap();

    assert!(system_content.contains("STATIC_GLOBAL"));
    assert!(!system_content.contains("[BEGIN DELTA]"));
    assert_eq!(body["messages"][0]["cache_control"]["type"], "ephemeral");
    assert!(!system_content.contains("prompt_0"));
    assert!(user_content.contains("[BEGIN DELTA]"));
    assert!(user_content.contains("secret"));
    assert!(!user_content.contains("STATIC_GLOBAL"));
}

#[test]
fn openai_compatible_request_maps_cache_strategy_to_messages() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.model = "qwen-plus".to_string();
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;
    let mut prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
    for idx in 1..=5 {
        prompt.push_str(&format!(
            "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## ASSISTANT\ndelta {idx}\n[END DELTA]\n"
        ));
    }

    let prepared = prepare_model_request(&config, &prompt);
    let messages = prepared.body["messages"].as_array().unwrap();

    assert_eq!(messages.len(), 6);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], "STATIC");
    assert_eq!(messages[0]["cache_control"]["type"], "ephemeral");
    assert!(messages[1]["content"].as_str().unwrap().contains("delta 1"));
    assert!(messages[2]["content"].as_str().unwrap().contains("delta 2"));
    assert_eq!(messages[1].get("cache_control"), None);
    assert_eq!(messages[2].get("cache_control"), None);

    for (idx, message) in messages.iter().enumerate().take(6).skip(3) {
        assert!(message["content"]
            .as_str()
            .unwrap()
            .contains(&format!("delta {idx}")));
        assert_eq!(message["cache_control"]["type"], "ephemeral");
    }
}

#[test]
fn openai_compatible_request_sends_the_current_response_trailer_as_an_uncached_tail() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.openai_compatible.cache_mode = OpenAiCompatibleCacheMode::Ephemeral;
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\nhello\n[END DELTA]\n\nContinue the work and follow the language guidance in the system prompt. Respond as the protocol requires:";

    let prepared = prepare_model_request(&config, prompt);
    let messages = prepared.body["messages"].as_array().unwrap();

    assert!(messages.iter().any(|message| {
        message["content"]
            .as_str()
            .is_some_and(|text| text.contains("hello"))
    }));
    assert_eq!(
        messages.last().unwrap()["content"],
        "Continue the work and follow the language guidance in the system prompt. Respond as the protocol requires:"
    );
    assert!(messages.last().unwrap().get("cache_control").is_none());
}

#[test]
fn prepared_request_builds_body_and_prompt_cache_audit_without_prompt_text() {
    let config = config(ApiProtocol::Anthropic);
    let prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC SECRET\n[END SYSTEM PROMPT]\n[BEGIN DELTA]\ndelta_id: pd_1\n\n## USER\ndelta secret\n[END DELTA]";

    let prepared = prepare_model_request(&config, prompt);

    assert_eq!(prepared.structured_output, StructuredOutputHint::None);
    assert_eq!(prepared.body["system"][0]["text"], "STATIC SECRET");
    assert_eq!(
        prepared.body["system"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert!(prepared.body["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("delta secret"));

    let audit = prepared.prompt_cache_plan.to_string();
    assert!(audit.contains("\"hash\""));
    assert!(audit.contains("\"chars\""));
    assert!(!audit.contains("STATIC SECRET"));
    assert!(!audit.contains("delta secret"));
}

#[test]
fn prepared_http_request_keeps_model_api_headers_in_core() {
    let mut openai_like = config(ApiProtocol::OpenAiCompatible);
    openai_like.api_key = "test-openai-key".to_string();

    let http = prepare_model_http_request(&openai_like, "Return JSON\nhello");
    assert_eq!(
        http.endpoint,
        "https://example.invalid/v1/chat/completions".to_string()
    );
    assert!(http
        .headers
        .contains(&("Content-Type".to_string(), "application/json".to_string())));
    assert!(http.headers.contains(&(
        "Authorization".to_string(),
        "Bearer test-openai-key".to_string()
    )));
    assert_eq!(http.model_request.body["model"], openai_like.model);

    let mut anthropic = config(ApiProtocol::Anthropic);
    anthropic.api_key = "test-anthropic-key".to_string();

    let http = prepare_model_http_request(&anthropic, "hello");
    assert_eq!(http.endpoint, "https://example.invalid/v1/messages");
    assert!(http
        .headers
        .contains(&("x-api-key".to_string(), "test-anthropic-key".to_string())));
    assert!(http
        .headers
        .contains(&("anthropic-version".to_string(), "2023-06-01".to_string())));
}

#[test]
fn anthropic_endpoint_avoids_double_v1_when_base_already_ends_with_v1() {
    let mut config = config(ApiProtocol::Anthropic);
    config.base_url = "https://example.com/api/v1".to_string();
    assert_eq!(config.endpoint(), "https://example.com/api/v1/messages");

    config.base_url = "https://api.anthropic.com".to_string();
    assert_eq!(config.endpoint(), "https://api.anthropic.com/v1/messages");
}

#[test]
fn model_http_response_interpretation_is_core_owned() {
    let config = config(ApiProtocol::OpenAiCompatible);
    let interpreted = interpret_model_http_response(
        &config,
        200,
        r#"{
                "choices": [{"message": {"content": "{\"status\":\"finished\",\"final_answer\":\"ok\"}"}}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 2}
            }"#,
        "",
    );
    assert_eq!(interpreted.status, 200);
    let response = interpreted.result.unwrap();
    assert!(response.content.contains("final_answer"));
    assert_eq!(response.usage.prompt_tokens, 10);
    assert_eq!(response.usage.completion_tokens, 2);

    let interpreted = interpret_model_http_response(
        &config,
        429,
        r#"{"error":{"message":"rate limit sk-sensitive-token"}}"#,
        "",
    );
    assert_eq!(interpreted.status, 429);
    let err = interpreted.result.unwrap_err();
    assert!(err.contains("model_http_429"));
    assert!(!err.contains("sk-sensitive-token"));

    let interpreted = interpret_model_http_response(&config, 200, "not json", "curl stderr detail");
    assert_eq!(interpreted.raw_json["raw_text"], "not json");
    assert_eq!(interpreted.raw_json["stderr"], "curl stderr detail");
    assert_eq!(interpreted.result.unwrap().content, "not json");
}

#[test]
fn comment_only_sse_body_is_not_treated_as_plain_text_content() {
    let config = config(ApiProtocol::OpenAiCompatible);
    let body = ": keep-alive\n\n".repeat(30);
    let interpreted = interpret_model_http_response(&config, 200, &body, "");
    // Keep-alive comments belong to the SSE framing. They must never leak
    // into the assistant text (and from there into the chat UI).
    assert!(interpreted.raw_json.get("raw_text").is_none());
    let text = match &interpreted.result {
        Ok(response) => response.content.clone(),
        Err(error) => error.clone(),
    };
    assert!(!text.contains("keep-alive"));
}

#[test]
fn openai_compatible_sse_collects_content_and_usage_without_exposing_reasoning() {
    let config = config(ApiProtocol::OpenAiCompatible);
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"private plan\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"<ASSISTANT>\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok</ASSISTANT>\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":16,\"completion_tokens\":7,\"total_tokens\":23,\"completion_tokens_details\":{\"reasoning_tokens\":5}}}\n\n",
        "data: [DONE]\n",
    );

    let interpreted = interpret_model_http_response(&config, 200, body, "");
    let response = interpreted.result.unwrap();
    assert_eq!(response.content, "<ASSISTANT>ok</ASSISTANT>");
    assert_eq!(response.usage.prompt_tokens, 16);
    assert_eq!(response.usage.completion_tokens, 7);
    assert_eq!(interpreted.raw_json["stream_metadata"]["event_count"], 4);
    assert_eq!(
        interpreted.raw_json["stream_metadata"]["reasoning_chunk_count"],
        1
    );
    assert!(!interpreted.raw_json.to_string().contains("private plan"));
}

#[test]
fn malformed_openai_compatible_sse_is_a_transport_error_not_model_content() {
    let interpreted = interpret_model_http_response(
        &config(ApiProtocol::OpenAiCompatible),
        200,
        "data: {not-json}\n\ndata: [DONE]\n",
        "",
    );
    assert!(interpreted
        .result
        .unwrap_err()
        .starts_with("invalid_model_sse_event:"));
}

#[test]
fn model_request_audit_event_is_redacted_and_ui_neutral() {
    let _guard = audit_body_switch_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::configure_audit_storage(true);
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.api_key = "sk-sensitive-token".to_string();
    config.response_protocol = ResponseProtocolKind::Json;
    let mut prepared = prepare_model_request(&config, "Return JSON\nhello");
    prepared.body["metadata"] = json!({"api_key":"sk-sensitive-token"});

    let audit = model_request_audit_event(&config, &prepared);
    crate::configure_audit_storage(false);

    assert_eq!(audit["type"], "llm_request");
    assert_eq!(audit["model"], config.model);
    assert_eq!(audit["api_protocol"], "openai-compatible");
    assert_eq!(audit["endpoint"], config.endpoint());
    assert_eq!(audit["structured_output"], "json_object");
    assert!(audit["prompt_cache_plan"].is_array());
    assert_eq!(audit["prompt_cache_wire"]["mode"], "auto");
    assert_eq!(audit["prompt_cache_wire"]["mark_count"], 0);
    assert_eq!(audit["prompt_cache_wire"]["fallback"], false);
    let audit_text = audit.to_string();
    assert!(audit_text.contains("***REDACTED***"));
    assert!(!audit_text.contains("sk-sensitive-token"));
    assert!(audit.get("body_bytes").is_none(), "{audit}");
}

#[test]
fn model_request_audit_event_omits_body_unless_debug() {
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.api_key = "sk-sensitive-token".to_string();
    let mut prepared = prepare_model_request(&config, "Return JSON\nhello");
    prepared.body["metadata"] = json!({"api_key":"sk-sensitive-token"});

    let _guard = audit_body_switch_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::configure_audit_storage(false);
    let audit = model_request_audit_event(&config, &prepared);

    assert_eq!(audit["type"], "llm_request");
    assert!(audit.get("body").is_none(), "{audit}");
    assert!(!audit.to_string().contains("Return JSON"));
    assert!(!audit.to_string().contains("sk-sensitive-token"));
    let body_bytes = audit["body_bytes"].as_u64().unwrap();
    let expected = serde_json::to_vec(&prepared.body).unwrap().len() as u64;
    assert_eq!(body_bytes, expected, "{audit}");
}

#[test]
fn model_response_audit_event_is_redacted() {
    let audit = model_response_audit_event(
        401,
        &json!({
            "error": {"message": "bad token sk-sensitive-token"},
            "api_key": "sk-sensitive-token"
        }),
    );

    assert_eq!(audit["type"], "llm_response");
    assert_eq!(audit["status"], 401);
    assert_eq!(audit["error_kind"], "http_error");
    assert_eq!(
        audit["response"]["error"]["message"],
        json!("bad token ***REDACTED***")
    );
    let audit_text = audit.to_string();
    assert!(audit_text.contains("***REDACTED***"));
    assert!(!audit_text.contains("sk-sensitive-token"));
}

#[test]
fn openai_compatible_response_counts_cache_creation_token_variants() {
    for (details, top_level, expected) in [
        (json!({"cached_creation_tokens": 321}), json!({}), 321),
        (json!({"cache_creation_tokens": 654}), json!({}), 654),
        (json!({}), json!({"cache_creation_input_tokens": 987}), 987),
    ] {
        let mut usage = json!({
            "prompt_tokens": 1000,
            "completion_tokens": 10,
            "total_tokens": 1010,
            "prompt_tokens_details": details,
        });
        for (key, value) in top_level.as_object().unwrap() {
            usage[key] = value.clone();
        }
        let response = parse_model_response(
            &config(ApiProtocol::OpenAiCompatible),
            &json!({
                "choices": [{
                    "message": {"content": "ok"},
                    "finish_reason": "stop"
                }],
                "usage": usage,
            }),
        )
        .unwrap();
        assert_eq!(response.usage.cache_created_tokens, expected);
    }
}

#[test]
fn anthropic_response_counts_cache_tokens() {
    let response = parse_model_response(
        &config(ApiProtocol::Anthropic),
        &json!({
            "content":[{"type":"text","text":"ok"}],
            "usage":{
                "input_tokens":10,
                "cache_read_input_tokens":20,
                "cache_creation_input_tokens":30,
                "output_tokens":4
            }
        }),
    )
    .unwrap();

    assert_eq!(response.content, "ok");
    assert_eq!(response.usage.prompt_tokens, 60);
    assert_eq!(response.usage.cached_tokens, 20);
    assert_eq!(response.usage.cache_created_tokens, 30);
    assert_eq!(response.usage.completion_tokens, 4);
}

#[test]
fn openai_compatible_response_reads_cache_and_truncation() {
    let empty = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices":[{"finish_reason":"stop","message":{"content":"","role":"assistant"}}],
            "usage":{"prompt_tokens":15707,"completion_tokens":2,"total_tokens":15709}
        }),
    )
    .unwrap();
    assert_eq!(empty.content, "");
    assert_eq!(empty.usage.prompt_tokens, 15707);
    assert_eq!(empty.usage.completion_tokens, 2);
    assert!(!empty.truncated);

    let response = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices":[{"message":{"content":"{\"free_talk\":\"hi\"}"}}],
            "usage":{
                "prompt_tokens":3019,
                "completion_tokens":104,
                "total_tokens":3123,
                "prompt_tokens_details":{"cached_tokens":2048}
            }
        }),
    )
    .unwrap();
    assert_eq!(response.usage.prompt_tokens, 3019);
    assert_eq!(response.usage.completion_tokens, 104);
    assert_eq!(response.usage.cached_tokens, 2048);
    assert!(!response.truncated);

    let response = parse_model_response(
            &config(ApiProtocol::OpenAiCompatible),
            &json!({
                "choices":[{"finish_reason":"length","message":{"content":"{\"free_talk\":\"partial\"}"}}],
                "usage":{"prompt_tokens":10,"completion_tokens":10,"total_tokens":20}
            }),
        )
        .unwrap();
    assert!(response.truncated);

    let response = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices":[{"message":{"content":"{\"free_talk\":\"hi\"}"}}],
            "usage":{
                "prompt_tokens":8868,
                "cache_creation_input_tokens":0,
                "cache_read_input_tokens":4096,
                "completion_tokens":1095,
                "total_tokens":9963
            }
        }),
    )
    .unwrap();
    assert_eq!(response.usage.prompt_tokens, 8868);
    assert_eq!(response.usage.completion_tokens, 1095);
    assert_eq!(response.usage.cached_tokens, 4096);
}

#[test]
fn openai_responses_response_reads_usage_text_and_truncation() {
    let response = parse_model_response(
        &config(ApiProtocol::OpenAiResponses),
        &json!({
            "output_text":"{\"free_talk\":\"hi\"}",
            "usage":{
                "input_tokens":8438,
                "input_tokens_details":{"cached_tokens":4096},
                "output_tokens":398,
                "output_tokens_details":{"reasoning_tokens":0},
                "total_tokens":8836
            }
        }),
    )
    .unwrap();
    assert_eq!(response.content, "{\"free_talk\":\"hi\"}");
    assert_eq!(response.usage.prompt_tokens, 8438);
    assert_eq!(response.usage.completion_tokens, 398);
    assert_eq!(response.usage.total_tokens, 8836);
    assert_eq!(response.usage.cached_tokens, 4096);
    assert!(!response.truncated);

    let response = parse_model_response(
        &config(ApiProtocol::OpenAiResponses),
        &json!({
            "status":"incomplete",
            "incomplete_details":{"reason":"max_output_tokens"},
            "output_text":"{\"free_talk\":\"partial\"}",
            "usage":{"input_tokens":10,"output_tokens":10,"total_tokens":20}
        }),
    )
    .unwrap();
    assert!(response.truncated);

    let response = parse_model_response(
            &config(ApiProtocol::OpenAiResponses),
            &json!({
                "output":[{
                    "type":"message",
                    "role":"assistant",
                    "content":[{"type":"output_text","text":"{\"free_talk\":\"from output\"}","annotations":[]}]
                }],
                "usage":{
                    "input_tokens":32,
                    "input_tokens_details":{"cached_tokens":0},
                    "output_tokens":18,
                    "output_tokens_details":{"reasoning_tokens":0},
                    "total_tokens":50
                }
            }),
        )
        .unwrap();
    assert_eq!(response.content, "{\"free_talk\":\"from output\"}");
    assert_eq!(response.usage.prompt_tokens, 32);
    assert_eq!(response.usage.completion_tokens, 18);
    assert_eq!(response.usage.cached_tokens, 0);
}

#[test]
fn anthropic_response_reads_cache_creation_truncation_and_missing_cache_defaults() {
    let response = parse_model_response(
        &config(ApiProtocol::Anthropic),
        &json!({
            "content":[{"type":"text","text":"ok"}],
            "usage":{
                "input_tokens":3,
                "cache_creation_input_tokens":6155,
                "cache_read_input_tokens":0,
                "output_tokens":318
            }
        }),
    )
    .unwrap();
    assert_eq!(response.usage.prompt_tokens, 6158);
    assert_eq!(response.usage.completion_tokens, 318);
    assert_eq!(response.usage.total_tokens, 6476);
    assert_eq!(response.usage.cached_tokens, 0);
    assert_eq!(response.usage.cache_created_tokens, 6155);
    assert!(!response.truncated);

    let response = parse_model_response(
        &config(ApiProtocol::Anthropic),
        &json!({
            "stop_reason":"max_tokens",
            "content":[{"type":"text","text":"{\"free_talk\":\"partial\"}"}],
            "usage":{"input_tokens":10,"output_tokens":10}
        }),
    )
    .unwrap();
    assert!(response.truncated);

    let response = parse_model_response(
        &config(ApiProtocol::Anthropic),
        &json!({
            "content":[{"type":"text","text":"ok"}],
            "usage":{"input_tokens":10,"output_tokens":5}
        }),
    )
    .unwrap();
    assert_eq!(response.usage.prompt_tokens, 10);
    assert_eq!(response.usage.completion_tokens, 5);
    assert_eq!(response.usage.total_tokens, 15);
    assert_eq!(response.usage.cached_tokens, 0);
}

#[test]
fn output_limit_truncation_requires_protocol_specific_terminal_metadata() {
    let cases = [
        (
            ApiProtocol::OpenAiCompatible,
            json!({
                "choices":[{"finish_reason":"length","message":{"content":"partial"}}],
                "usage":{}
            }),
            true,
        ),
        (
            ApiProtocol::OpenAiCompatible,
            json!({
                "choices":[{"finish_reason":"max_tokens","message":{"content":"partial"}}],
                "usage":{}
            }),
            true,
        ),
        (
            ApiProtocol::OpenAiCompatible,
            json!({
                "choices":[{"finish_reason":"content_filter","message":{"content":"partial"}}],
                "usage":{}
            }),
            false,
        ),
        (
            ApiProtocol::OpenAiResponses,
            json!({
                "status":"incomplete",
                "incomplete_details":{"reason":"max_output_tokens"},
                "output_text":"partial",
                "usage":{}
            }),
            true,
        ),
        (
            ApiProtocol::OpenAiResponses,
            json!({
                "status":"completed",
                "incomplete_details":{"reason":"max_output_tokens"},
                "output_text":"partial",
                "usage":{}
            }),
            false,
        ),
        (
            ApiProtocol::OpenAiResponses,
            json!({
                "status":"incomplete",
                "incomplete_details":{"reason":"content_filter"},
                "output_text":"partial",
                "usage":{}
            }),
            false,
        ),
        (
            ApiProtocol::Anthropic,
            json!({
                "stop_reason":"max_tokens",
                "content":[{"type":"text","text":"partial"}],
                "usage":{}
            }),
            true,
        ),
        (
            ApiProtocol::Anthropic,
            json!({
                "stop_reason":"end_turn",
                "content":[{"type":"text","text":"partial"}],
                "usage":{}
            }),
            false,
        ),
    ];

    for (protocol, raw, expected) in cases {
        let response = parse_model_response(&config(protocol), &raw).unwrap();
        assert_eq!(
            response.truncated, expected,
            "unexpected truncation classification for {protocol:?}: {raw}"
        );
    }
}

#[test]
fn model_http_error_includes_sanitized_service_reason() {
    let openai_like = json!({
        "error": {
            "message": "The model `missing-model` does not exist or you do not have access to it.",
            "type": "invalid_request_error"
        }
    });
    assert_eq!(
        model_http_error_message(400, &openai_like),
        "model_http_400[invalid_request]: The model `missing-model` does not exist or you do not have access to it."
    );

    let anthropic_like = json!({
        "type": "error",
        "error": {
            "type": "not_found_error",
            "message": "model: claude-missing not found"
        }
    });
    assert_eq!(
        model_http_error_message(404, &anthropic_like),
        "model_http_404[model_not_found]: model: claude-missing not found"
    );

    let raw_text = json!({"raw_text":"invalid Authorization Bearer sk-secret-token"});
    let rendered = model_http_error_message(401, &raw_text);
    assert!(rendered.starts_with("model_http_401[authentication]:"));
    assert!(rendered.contains("***REDACTED***"));
    assert!(!rendered.contains("sk-secret-token"));

    let long = model_http_error_message(400, &json!({"error":{"message":"x ".repeat(400)}}));
    assert!(long.contains('…'));
    assert!(long.len() < 280);

    let timeout = model_http_error_message(
        0,
        &json!({"raw_text":"","stderr":"curl: (28) Operation timed out after 120006 milliseconds with 0 bytes received"}),
    );
    assert!(timeout.starts_with("model_timeout:"));
    assert!(timeout.contains("Operation timed out"));
}

#[test]
fn model_http_error_is_resilient_to_unusual_bodies() {
    for body in [
        Value::Null,
        json!("plain string error"),
        json!(["array", "error"]),
        json!({"error":{"message":null,"details":[{"x":1}]}}),
        json!({"detail":{"nested":"not a string"}}),
        json!({"raw_text":""}),
    ] {
        let rendered = model_http_error_message(500, &body);
        assert!(rendered.starts_with("model_http_500"));
        assert!(rendered.len() < 280);
    }
}

fn native_request() -> ModelInteractionRequest {
    ModelInteractionRequest {
        rendered_prompt: "SYSTEM PROMPT\n\n---USER---\ncount files".to_string(),
        images: Vec::new(),
        images_delta_id: None,
        supplement_image_groups: Vec::new(),
        static_tool_count: 1,
        tools: vec![ToolDefinition {
            name: "count_lines".to_string(),
            description: "Count source lines.".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {"language": {"type": "string"}},
                "required": ["language"]
            }),
        }],
        native_exchanges: Vec::new(),
        resolved_mode: ToolCallMode::Native,
        parallel_tool_calls: true,
        send_parallel_tool_calls: true,
        tool_choice: NativeToolChoice::Auto,
        critical_reasoning: false,
        reasoning_adjust: 0,
        native_compaction_replays: Vec::new(),
    }
}

fn image_interaction_request(resolved_mode: ToolCallMode) -> ModelInteractionRequest {
    ModelInteractionRequest {
        rendered_prompt: "SYSTEM PROMPT

---USER---
What is in this screenshot?"
            .to_string(),
        images: vec![ModelImagePart::new("image/png", "QUJD")],
        images_delta_id: None,
        supplement_image_groups: Vec::new(),
        static_tool_count: 0,
        tools: Vec::new(),
        native_exchanges: Vec::new(),
        resolved_mode,
        parallel_tool_calls: false,
        send_parallel_tool_calls: true,
        tool_choice: NativeToolChoice::Auto,
        critical_reasoning: false,
        reasoning_adjust: 0,
        native_compaction_replays: Vec::new(),
    }
}

#[test]
fn attached_images_reach_every_provider_wire_format() {
    // OpenAI chat: trailing user message with image_url parts.
    let body = prepare_model_interaction_http_request(
        &config(ApiProtocol::OpenAiCompatible),
        &image_interaction_request(ToolCallMode::Inline),
    )
    .model_request
    .body;
    let messages = body["messages"].as_array().unwrap();
    let last = messages.last().unwrap();
    assert_eq!(last["role"], "user");
    assert_eq!(last["content"].as_array().unwrap().len(), 1);
    assert_eq!(last["content"][0]["type"], "image_url");
    assert_eq!(
        last["content"][0]["image_url"]["url"],
        "data:image/png;base64,QUJD"
    );

    // OpenAI responses: input item with input_image; string input is promoted.
    let body = prepare_model_interaction_http_request(
        &config(ApiProtocol::OpenAiResponses),
        &image_interaction_request(ToolCallMode::Inline),
    )
    .model_request
    .body;
    let input = body["input"].as_array().unwrap();
    let last = input.last().unwrap();
    assert_eq!(last["role"], "user");
    assert_eq!(last["content"][0]["type"], "input_image");
    assert_eq!(
        last["content"][0]["image_url"],
        "data:image/png;base64,QUJD"
    );

    // Anthropic inline: parts merge into the single user message (no
    // consecutive user messages).
    let body = prepare_model_interaction_http_request(
        &config(ApiProtocol::Anthropic),
        &image_interaction_request(ToolCallMode::Inline),
    )
    .model_request
    .body;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    let content = messages[0]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["source"]["media_type"], "image/png");
    assert_eq!(content[1]["source"]["data"], "QUJD");
}

#[test]
fn attached_images_append_after_native_history_without_touching_cache_marks() {
    let mut request = image_interaction_request(ToolCallMode::Native);
    request.native_exchanges = vec![NativeExchange {
        delta_id: "pd_1".to_string(),
        assistant_text: "looking".to_string(),
        calls: vec![NativeToolCall {
            assistant_continuation: None,
            id: "call_1".to_string(),
            name: "count_lines".to_string(),
            arguments: json!({}),
            raw_arguments: "{}".to_string(),
        }],
        results: vec![NativeToolResult {
            call_id: "call_1".to_string(),
            name: "count_lines".to_string(),
            content: "42".to_string(),
            is_error: false,
        }],
    }];
    request.rendered_prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nWhat is in this screenshot?\n\n",
        "Continue the work and follow the language guidance in the system prompt. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary, or call emit_content with parts and as_final_answer: true to deliver existing content verbatim:"
    )
    .to_string();
    let body = prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request)
        .model_request
        .body;
    let messages = body["messages"].as_array().unwrap();
    let message_type = |message: &Value| -> String {
        message["content"]
            .as_array()
            .and_then(|parts| parts.first())
            .and_then(|part| part.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("text")
            .to_string()
    };
    let types = messages.iter().map(&message_type).collect::<Vec<_>>();
    let result_index = types
        .iter()
        .position(|kind| kind == "tool_result")
        .expect("projected tool result message");
    assert_eq!(types.last().unwrap(), "image", "images ride last");
    assert!(
        result_index < messages.len() - 1,
        "tool result must stay before the image message"
    );
    // The cache-marked user delta block keeps its cache_control untouched.
    let first_user = messages
        .iter()
        .find(|message| message_type(message) == "text")
        .unwrap();
    assert!(first_user["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|part| part.get("cache_control").is_some()));
}

#[test]
fn inline_protocol_images_anchor_without_panic_and_keep_supplement_groups_distinct() {
    // Regression (found while fixing mid-turn screenshots): the inline
    // (JSON/XML response) OpenAI Responses body renders `input` as one string.
    // Anchoring an image expected an array and panicked; inline-mode users
    // with a screenshot never got a request at all. Both the turn-start image
    // and a supplement image group must be placed inside their own user
    // items, the string input becoming one user item first.
    let prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nfirst screenshot\n\n",
        "[BEGIN DELTA delta_id: pd_2, time_ms: 2]\n\n## USER\nsupplement screenshot\n\n",
        "Continue the work and follow the language guidance in the system prompt. Respond as the protocol requires:"
    );
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let mut request = image_interaction_request(ToolCallMode::Inline);
        request.rendered_prompt = prompt.to_string();
        request.images_delta_id = Some("pd_1".to_string());
        request.supplement_image_groups = vec![(
            "pd_2".to_string(),
            vec![ModelImagePart::new("image/jpeg", "U1VQ")],
        )];
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        // (all text parts joined, image count) per item/message in wire order.
        let items: Vec<(String, usize)> = match protocol {
            ApiProtocol::OpenAiResponses => {
                assert!(body["input"].is_array(), "string input must be normalized");
                body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| {
                        let text = item["content"]
                            .as_array()
                            .map(|parts| {
                                parts
                                    .iter()
                                    .filter(|part| part["type"] == "input_text")
                                    .filter_map(|part| part["text"].as_str())
                                    .collect::<String>()
                            })
                            .unwrap_or_default();
                        let images = item["content"]
                            .as_array()
                            .map(|parts| {
                                parts
                                    .iter()
                                    .filter(|part| part["type"] == "input_image")
                                    .count()
                            })
                            .unwrap_or(0);
                        (text, images)
                    })
                    .collect()
            }
            _ => body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|message| {
                    let text = message["content"]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|part| part["text"].as_str())
                                .collect::<String>()
                        })
                        .unwrap_or_default();
                    let images = message["content"]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter(|part| {
                                    matches!(
                                        part["type"].as_str(),
                                        Some("image_url") | Some("image")
                                    )
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    (text, images)
                })
                .collect(),
        };
        let image_items: Vec<&(String, usize)> =
            items.iter().filter(|(_, images)| *images > 0).collect();
        match protocol {
            ApiProtocol::OpenAiResponses | ApiProtocol::Anthropic => {
                // Inline renders the whole prompt as one user item/message,
                // so both anchored groups land inside it after the text, in
                // prompt order (turn-start first, supplement second).
                assert_eq!(items.len(), 1, "{protocol:?}: {items:?}");
                assert_eq!(image_items.len(), 1);
                assert_eq!(image_items[0].1, 2, "{protocol:?}: {items:?}");
                assert!(
                    image_items[0].0.contains("first screenshot")
                        && image_items[0].0.contains("supplement screenshot"),
                    "{protocol:?}: {items:?}"
                );
            }
            ApiProtocol::OpenAiCompatible => {
                // Chat inline renders one message per delta, so each group
                // anchors to its own message.
                assert_eq!(image_items.len(), 2, "{protocol:?}: {items:?}");
                assert!(
                    image_items[0].0.contains("first screenshot"),
                    "{protocol:?}: {items:?}"
                );
                assert_eq!(image_items[0].1, 1);
                assert!(
                    image_items[1].0.contains("supplement screenshot"),
                    "{protocol:?}: {items:?}"
                );
                assert_eq!(image_items[1].1, 1);
            }
        }
        // Nothing was dropped by the normalization.
        let all_text: String = items.iter().map(|(text, _)| text.clone()).collect();
        assert!(
            all_text.contains("first screenshot") && all_text.contains("supplement screenshot")
        );
    }
}

#[test]
fn turn_images_anchor_to_the_input_delta_user_message_on_every_protocol() {
    // Regression (user feedback): every round of a long turn re-appended the
    // turn's screenshot as a fresh trailing image-only user message, so the
    // model read it as "another screenshot" and re-acknowledged it each round
    // ("现在截图看清楚了" x20 in one turn). With `images_delta_id` set, the
    // image parts must ride inside the user message that carries that delta,
    // before the tool exchanges that follow it, and no extra user message
    // may appear at the tail.
    let prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nWhat is in this screenshot?\n\n",
    );
    let exchange = NativeExchange {
        delta_id: "pd_1".to_string(),
        assistant_text: "looking".to_string(),
        calls: vec![NativeToolCall {
            assistant_continuation: None,
            id: "call_1".to_string(),
            name: "count_lines".to_string(),
            arguments: json!({}),
            raw_arguments: "{}".to_string(),
        }],
        results: vec![NativeToolResult {
            call_id: "call_1".to_string(),
            name: "count_lines".to_string(),
            content: "42".to_string(),
            is_error: false,
        }],
    };
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let mut request = image_interaction_request(ToolCallMode::Native);
        request.rendered_prompt =
            format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
        request.native_exchanges = vec![exchange.clone()];
        request.images_delta_id = Some("pd_1".to_string());
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;

        // Collect (role, text, has_image) per message/item in wire order.
        let items: Vec<(String, String, bool)> = match protocol {
            ApiProtocol::OpenAiResponses => body["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    let text = item["content"]
                        .as_array()
                        .and_then(|parts| parts.first())
                        .and_then(|part| part.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let has_image = item["content"].as_array().is_some_and(|parts| {
                        parts.iter().any(|part| part["type"] == "input_image")
                    });
                    (
                        item["role"].as_str().unwrap_or("").to_string(),
                        text,
                        has_image,
                    )
                })
                .collect(),
            _ => body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|message| {
                    let text = message["content"]
                        .as_array()
                        .and_then(|parts| parts.first())
                        .and_then(|part| part.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let has_image = message["content"].as_array().is_some_and(|parts| {
                        parts.iter().any(|part| {
                            matches!(part["type"].as_str(), Some("image_url") | Some("image"))
                        })
                    });
                    (
                        message["role"].as_str().unwrap_or("").to_string(),
                        text,
                        has_image,
                    )
                })
                .collect(),
        };
        let image_items: Vec<_> = items
            .iter()
            .filter(|(_, _, has_image)| *has_image)
            .collect();
        assert_eq!(
            image_items.len(),
            1,
            "{protocol:?}: exactly one message carries the image: {items:?}"
        );
        let (role, text, _) = image_items[0];
        assert_eq!(role, "user");
        assert!(text.contains("What is in this screenshot?"), "{protocol:?}");
        assert!(text.contains("delta_id: pd_1"), "{protocol:?}");
        // No trailing image-only user message after the tool exchange.
        assert!(
            !items.last().unwrap().2,
            "{protocol:?}: tail must not carry an image: {items:?}"
        );
        // Tool exchange stays after the anchored user message.
        let tool_position = items
            .iter()
            .position(|(r, _, _)| r == "tool" || r == "function_call_output" || r.is_empty())
            .unwrap_or(items.len());
        let user_position = items.iter().position(|(r, _, _)| r == "user").unwrap();
        assert!(user_position < tool_position, "{protocol:?}: {items:?}");
    }

    // An anchor that names a delta the body does not carry (compacted away,
    // or simply unknown) still delivers the images as a labelled message at
    // the stable re-attachment slot: right after the first user delta item
    // when there is no compaction summary, and before the response trailer.
    let mut request = image_interaction_request(ToolCallMode::Native);
    request.rendered_prompt = format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
    request.images_delta_id = Some("pd_unknown".to_string());
    let body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request
            .body;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages.len(),
        4,
        "system, delta, image, trailer: {messages:?}"
    );
    assert!(messages[1]["content"]
        .as_str()
        .unwrap()
        .contains("delta_id: pd_1"));
    let slot = &messages[2];
    assert_eq!(slot["role"], "user");
    let parts = slot["content"].as_array().unwrap();
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert!(parts[0]["text"]
        .as_str()
        .unwrap()
        .contains("not a new upload"));
    assert_eq!(parts[1]["type"], "image_url");
    assert!(messages[3]["content"]
        .as_str()
        .is_some_and(|text| text.trim() == crate::prompt_render::NATIVE_RESPONSE_TRAILER));
    request.images_delta_id = None;
    let body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request
            .body;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages.last().unwrap()["content"].as_array().unwrap()[0]["type"],
        "image_url",
        "inline anchor-less fallback stays bare"
    );
}

#[test]
fn turn_images_never_anchor_to_the_system_prompt_quoting_the_delta_example() {
    // e2e finding (isolated Host, fresh session, turn 1 = pd_1): the system
    // prompt carries a worked example line "[BEGIN DELTA delta_id: pd_1]"
    // (prompt_render "Prompt delta example"), and the chat body's system
    // message is a plain string, so the role-blind anchor search matched the
    // system message first and the turn's image rode on the system prompt
    // instead of the user input.
    let prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\n",
        "Prompt delta example:\n\n[BEGIN DELTA delta_id: pd_1]\n\nUse the delta `id`\n",
        "[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nWhat is in this screenshot?\n\n",
    );
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let mut request = image_interaction_request(ToolCallMode::Native);
        request.rendered_prompt =
            format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
        request.images_delta_id = Some("pd_1".to_string());
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let body_text = body.to_string();
        assert!(
            body_text.contains("QUJD"),
            "{protocol:?}: image must still be sent"
        );
        match protocol {
            ApiProtocol::OpenAiCompatible | ApiProtocol::Anthropic => {
                let messages = body["messages"].as_array().unwrap();
                let system = match protocol {
                    ApiProtocol::Anthropic => body["system"].to_string(),
                    _ => messages[0].to_string(),
                };
                assert!(
                    !system.contains("QUJD") && !system.contains("image"),
                    "{protocol:?}: system must not carry the image: {system}"
                );
                let carriers: Vec<&Value> = messages
                    .iter()
                    .filter(|m| m.to_string().contains("QUJD"))
                    .collect();
                assert_eq!(carriers.len(), 1, "{protocol:?}: {messages:?}");
                assert_eq!(carriers[0]["role"], "user", "{protocol:?}");
                assert!(
                    carriers[0]
                        .to_string()
                        .contains("What is in this screenshot?"),
                    "{protocol:?}: image must ride inside the user input"
                );
            }
            ApiProtocol::OpenAiResponses => {
                let input = body["input"].as_array().unwrap();
                let carriers: Vec<&Value> = input
                    .iter()
                    .filter(|item| item.to_string().contains("QUJD"))
                    .collect();
                assert_eq!(carriers.len(), 1, "{input:?}");
                assert_eq!(carriers[0]["role"], "user");
                assert!(
                    carriers[0]
                        .to_string()
                        .contains("What is in this screenshot?"),
                    "{input:?}"
                );
                assert!(
                    !body["instructions"].to_string().contains("QUJD"),
                    "instructions must not carry the image"
                );
            }
        }
    }
}

/// Wire-order view of a native body: one entry per message / input item as
/// `(role, text, image_payload_count)`. `text` concatenates every text part
/// of the item, so labelled image messages read as their label. Items
/// without a role (Responses `function_call` / `function_call_output`) keep
/// an empty role.
fn native_wire_items(protocol: ApiProtocol, body: &Value) -> Vec<(String, String, usize)> {
    let raw: Vec<&Value> = match protocol {
        ApiProtocol::OpenAiResponses => body["input"].as_array().unwrap().iter().collect(),
        _ => body["messages"].as_array().unwrap().iter().collect(),
    };
    raw.iter()
        .map(|item| {
            let text = match item.get("content") {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            let images = item
                .get("content")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|part| {
                            matches!(
                                part["type"].as_str(),
                                Some("image_url") | Some("input_image") | Some("image")
                            )
                        })
                        .count()
                })
                .unwrap_or(0);
            (
                item["role"].as_str().unwrap_or("").to_string(),
                text,
                images,
            )
        })
        .collect()
}

fn compacted_prompt(second_summary: bool) -> String {
    let mut prompt = String::from("[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n");
    prompt.push_str(
        "[BEGIN DELTA delta_id: pd_9, time_ms: 1]\n\n## ASSISTANT (context compression summary)\nSUMMARY ONE\n\n## RUNTIME\nRe-injected work instructions.\n\n",
    );
    if second_summary {
        prompt.push_str(
            "[BEGIN DELTA delta_id: pd_20, time_ms: 2]\n\n## ASSISTANT (context compression summary)\nSUMMARY TWO\n\n",
        );
    }
    prompt.push_str("[BEGIN DELTA delta_id: pd_21, time_ms: 3]\n\n## RUNTIME\nlive note\n\n");
    prompt
}

/// Indices of the items that carry an image payload, in wire order.
fn image_item_indexes(items: &[(String, String, usize)]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, (_, _, images))| *images > 0)
        .map(|(index, _)| index)
        .collect()
}

#[test]
fn images_whose_anchor_was_compacted_away_are_reattached_at_a_stable_slot() {
    // Production finding (session nkm3jo, round 86): every round after the
    // compaction appended the labelled image message after the whole live
    // history, so the model saw a user image as the newest message on every
    // round and re-acknowledged "the screenshot" again and again. The label
    // says "not a new upload"; the position said the opposite, and position
    // wins. The re-attachment must sit right after the compaction-summary
    // delta (including the runtime notes re-injected into that delta) and in
    // front of the live history, at the same index on every round.
    let prompt = compacted_prompt(false);
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let mut request = image_interaction_request(ToolCallMode::Native);
        request.rendered_prompt =
            format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
        request.images_delta_id = Some("pd_1".to_string());
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let items = native_wire_items(protocol, &body);
        let summary_index = items
            .iter()
            .position(|(_, text, _)| text.contains("SUMMARY ONE"))
            .unwrap_or_else(|| panic!("{protocol:?}: {items:?}"));
        let live_index = items
            .iter()
            .position(|(_, text, _)| text.contains("live note"))
            .unwrap_or_else(|| panic!("{protocol:?}: {items:?}"));
        assert_eq!(
            image_item_indexes(&items),
            vec![summary_index + 1],
            "{protocol:?}: exactly one image item, right after the summary delta: {items:?}"
        );
        let slot = &items[summary_index + 1];
        assert_eq!(slot.0, "user", "{protocol:?}");
        assert!(
            slot.1.contains("not a new upload"),
            "{protocol:?}: the re-attached image must be labelled: {slot:?}"
        );
        assert!(
            items[summary_index]
                .1
                .contains("Re-injected work instructions"),
            "{protocol:?}: summary delta keeps its re-injected notes: {items:?}"
        );
        assert_eq!(
            live_index,
            summary_index + 2,
            "{protocol:?}: live history follows the slot: {items:?}"
        );
        assert!(
            items.last().unwrap().2 == 0,
            "{protocol:?}: tail must not carry the image: {items:?}"
        );
        // The same index when the live history grows: the slot is stable
        // across rounds, so it stays inside the cached prefix.
        request.native_exchanges = vec![crate::NativeExchange {
            delta_id: "pd_21".to_string(),
            assistant_text: "working".to_string(),
            calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: "call_1".to_string(),
                name: "count_lines".to_string(),
                arguments: json!({}),
                raw_arguments: "{}".to_string(),
            }],
            results: vec![crate::NativeToolResult {
                call_id: "call_1".to_string(),
                name: "count_lines".to_string(),
                content: "42".to_string(),
                is_error: false,
            }],
        }];
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let items = native_wire_items(protocol, &body);
        assert_eq!(
            image_item_indexes(&items),
            vec![summary_index + 1],
            "{protocol:?}: slot must not move when the live history grows: {items:?}"
        );
    }
    // A second compaction: the slot follows the latest summary, not the first.
    let prompt = compacted_prompt(true);
    let mut request = image_interaction_request(ToolCallMode::Native);
    request.rendered_prompt = format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
    request.images_delta_id = Some("pd_1".to_string());
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let items = native_wire_items(protocol, &body);
        let first = items
            .iter()
            .position(|(_, text, _)| text.contains("SUMMARY ONE"))
            .unwrap();
        let second = items
            .iter()
            .position(|(_, text, _)| text.contains("SUMMARY TWO"))
            .unwrap();
        assert_eq!(
            image_item_indexes(&items),
            vec![second + 1],
            "{protocol:?}: second compaction moves the slot behind the latest summary: {items:?}"
        );
        assert!(first < second, "{protocol:?}");
    }
    // Anchor-less fallback (inline mode) is unchanged: bare image message.
    let mut request = image_interaction_request(ToolCallMode::Inline);
    request.rendered_prompt = format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
    request.images_delta_id = None;
    let body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request
            .body;
    let tail = body["messages"].as_array().unwrap().last().unwrap();
    let parts = tail["content"].as_array().unwrap();
    assert_eq!(parts[0]["type"], "image_url", "inline fallback stays bare");
}

#[test]
fn every_image_group_compacted_away_keeps_its_own_slot_in_group_order() {
    // Several groups can lose their anchor at once (the turn's input plus
    // mid-turn supplements). Each must be re-attached once, in group order,
    // directly after the summary delta and in front of the live history;
    // none may trail, and a group's images stay inside one message.
    let prompt = compacted_prompt(false);
    let mut request = image_interaction_request(ToolCallMode::Native);
    request.rendered_prompt = format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
    request.images_delta_id = Some("pd_1".to_string());
    request.supplement_image_groups = vec![
        (
            "pd_5".to_string(),
            vec![
                ModelImagePart::new("image/png", "QUJD"),
                ModelImagePart::new("image/webp", "V0VCUA=="),
            ],
        ),
        (
            "pd_7".to_string(),
            vec![ModelImagePart::new("image/jpeg", "REVG")],
        ),
    ];
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let items = native_wire_items(protocol, &body);
        let summary_index = items
            .iter()
            .position(|(_, text, _)| text.contains("SUMMARY ONE"))
            .unwrap();
        let live_index = items
            .iter()
            .position(|(_, text, _)| text.contains("live note"))
            .unwrap();
        assert_eq!(
            image_item_indexes(&items),
            vec![summary_index + 1, summary_index + 2, summary_index + 3],
            "{protocol:?}: {items:?}"
        );
        assert_eq!(live_index, summary_index + 4, "{protocol:?}: {items:?}");
        // turn input (1 image), pd_5 (2 images), pd_7 (1 image): group order.
        let counts: Vec<usize> = items[summary_index + 1..=summary_index + 3]
            .iter()
            .map(|(_, _, images)| *images)
            .collect();
        assert_eq!(counts, vec![1, 2, 1], "{protocol:?}: {items:?}");
        let slot_texts: Vec<&str> = items[summary_index + 1..=summary_index + 3]
            .iter()
            .map(|(_, text, _)| text.as_str())
            .collect();
        assert!(
            slot_texts
                .iter()
                .all(|text| text.contains("not a new upload")),
            "{protocol:?}: every re-attached group is labelled: {items:?}"
        );
        assert!(
            items.last().unwrap().2 == 0,
            "{protocol:?}: nothing at the tail: {items:?}"
        );
    }
}

#[test]
fn a_compacted_anchor_without_any_summary_degrades_to_after_the_first_user_delta() {
    // A lost anchor without a compaction summary is a programming error, not
    // a flow the product reaches; still fail closed: deliver the image once,
    // after the first user delta item and in front of the response trailer,
    // never as the newest message.
    let prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: resident_work]\n## RUNTIME\nQuotes: (context compression summary)\n",
        "[BEGIN DELTA delta_id: resident_skills]\n## RUNTIME\nindex\n",
        "[BEGIN DELTA delta_id: pd_30, time_ms: 1]\n\n## USER\nlater text\n\n",
    );
    let mut request = image_interaction_request(ToolCallMode::Native);
    request.rendered_prompt = format!("{prompt}{}", crate::prompt_render::NATIVE_RESPONSE_TRAILER);
    request.images_delta_id = Some("pd_1".to_string());
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let items = native_wire_items(protocol, &body);
        let delta_index = items
            .iter()
            .position(|(_, text, _)| text.contains("later text"))
            .unwrap();
        assert_eq!(
            image_item_indexes(&items),
            vec![delta_index + 1],
            "{protocol:?}: {items:?}"
        );
        assert!(
            items[delta_index + 1].1.contains("not a new upload"),
            "{protocol:?}: {items:?}"
        );
        assert!(
            items.last().unwrap().1.trim() == crate::prompt_render::NATIVE_RESPONSE_TRAILER,
            "{protocol:?}: the trailer stays the last item: {items:?}"
        );
    }
}

#[test]
fn multimodal_audit_events_redact_image_payloads() {
    let _guard = audit_body_switch_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::configure_audit_storage(true);
    let request = image_interaction_request(ToolCallMode::Inline);
    let prepared =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request;
    let audit = model_request_audit_event(&config(ApiProtocol::OpenAiCompatible), &prepared);
    crate::configure_audit_storage(false);
    let body = audit["body"].to_string();
    assert!(!body.contains("QUJD"), "base64 payload leaked into audit");
    assert!(
        !body.contains("data:image/png"),
        "data URL leaked into audit"
    );
    assert!(body.contains("[image payload redacted;"));
}

#[test]
fn native_tool_wires_are_provider_specific_and_parallel_is_explicit() {
    let mut request = native_request();
    request.tools.push(ToolDefinition {
        name: "mcp_demo__search".to_string(),
        description: "Dynamic MCP search.".to_string(),
        input_schema: json!({"type": "object"}),
    });
    let chat_body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request
            .body;
    assert_eq!(chat_body["parallel_tool_calls"], json!(true));
    assert_eq!(chat_body["tools"][0]["function"]["name"], "count_lines");
    assert_eq!(
        chat_body["tools"][0]["function"]["description"],
        "Count source lines."
    );
    assert!(chat_body["tools"][0]["function"]
        .get("parameters")
        .is_some());
    assert_eq!(
        chat_body["tools"][1]["function"]["description"],
        "Dynamic MCP search."
    );

    let responses_body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiResponses), &request)
            .model_request
            .body;
    assert_eq!(responses_body["tools"][0]["name"], "count_lines");
    assert_eq!(
        responses_body["tools"][0]["description"],
        "Count source lines."
    );
    assert!(responses_body["tools"][0].get("parameters").is_some());
    assert_eq!(
        responses_body["tools"][1]["description"],
        "Dynamic MCP search."
    );
    assert!(responses_body["input"].is_array());

    let anthropic_body =
        prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request)
            .model_request
            .body;
    assert_eq!(anthropic_body["tools"][0]["name"], "count_lines");
    assert_eq!(
        anthropic_body["tools"][0]["description"],
        "Count source lines."
    );
    assert!(anthropic_body["tools"][0].get("input_schema").is_some());
    assert_eq!(
        anthropic_body["tools"][1]["description"],
        "Dynamic MCP search."
    );
    assert_eq!(
        anthropic_body["tools"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert_eq!(
        anthropic_body["tool_choice"]["disable_parallel_tool_use"],
        json!(false)
    );
}

#[test]
fn native_parallel_control_can_be_omitted_without_disabling_tools() {
    let mut request = native_request();
    request.parallel_tool_calls = false;
    request.send_parallel_tool_calls = false;

    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::OpenAiResponses] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        assert!(
            body.get("parallel_tool_calls").is_none(),
            "{protocol:?}: {body}"
        );
        assert!(body["tools"].is_array(), "{protocol:?}: {body}");
        assert!(!body["tools"].as_array().unwrap().is_empty());
    }

    let body = prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request)
        .model_request
        .body;
    assert!(
        body["tool_choice"]
            .get("disable_parallel_tool_use")
            .is_none(),
        "{body}"
    );
    assert!(body["tools"].is_array());
    assert!(!body["tools"].as_array().unwrap().is_empty());
}

#[test]
fn builtin_tool_schemas_render_per_protocol_without_weakening_registry_validation() {
    let registry = crate::capability::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    );
    let original_tools = registry.native_builtin_tool_definitions();
    let original_run_bash = original_tools
        .iter()
        .find(|tool| tool.name == "run_bash")
        .expect("run_bash builtin");
    assert!(original_run_bash.input_schema.get("oneOf").is_none());
    assert!(original_run_bash.input_schema.get("allOf").is_some());

    let request = ModelInteractionRequest {
        rendered_prompt: "SYSTEM PROMPT\n\n---USER---\nuse tools".to_string(),
        images: Vec::new(),
        images_delta_id: None,
        supplement_image_groups: Vec::new(),
        static_tool_count: original_tools.len(),
        tools: original_tools.clone(),
        native_exchanges: Vec::new(),
        resolved_mode: ToolCallMode::Native,
        parallel_tool_calls: true,
        send_parallel_tool_calls: true,
        tool_choice: NativeToolChoice::Auto,
        critical_reasoning: false,
        reasoning_adjust: 0,
        native_compaction_replays: Vec::new(),
    };

    let anthropic =
        prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request);
    let anthropic_tools = anthropic.model_request.body["tools"].as_array().unwrap();
    assert_eq!(anthropic_tools.len(), original_tools.len());
    for tool in anthropic_tools {
        let schema = tool["input_schema"].as_object().unwrap();
        for unsupported in ["oneOf", "allOf", "anyOf"] {
            assert!(
                !schema.contains_key(unsupported),
                "{} retained unsupported root {unsupported}",
                tool["name"]
            );
        }
        assert_eq!(schema.get("type"), Some(&json!("object")));
        assert!(schema.get("properties").is_some());
    }
    let cache_marks = anthropic_tools
        .iter()
        .filter(|tool| tool.get("cache_control").is_some())
        .count();
    assert_eq!(cache_marks, 1);
    assert_eq!(
        anthropic_tools.last().unwrap()["cache_control"],
        json!({"type": "ephemeral"})
    );

    // Both OpenAI wire protocols must preserve every tool schema byte-for-value,
    // independently of the enabled assistant response protocol. Before the
    // provider renderer refactor these fields were direct input_schema clones.
    for api_protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::OpenAiResponses] {
        for response_protocol in [ResponseProtocolKind::Json, ResponseProtocolKind::Xml] {
            let mut openai_config = config(api_protocol);
            openai_config.response_protocol = response_protocol;
            let openai = prepare_model_interaction_http_request(&openai_config, &request);
            let rendered_tools = openai.model_request.body["tools"].as_array().unwrap();
            assert_eq!(rendered_tools.len(), original_tools.len());
            for (rendered, original) in rendered_tools.iter().zip(&original_tools) {
                let (name, parameters) = match api_protocol {
                    ApiProtocol::OpenAiCompatible => (
                        &rendered["function"]["name"],
                        &rendered["function"]["parameters"],
                    ),
                    ApiProtocol::OpenAiResponses => (&rendered["name"], &rendered["parameters"]),
                    ApiProtocol::Anthropic => unreachable!(),
                };
                assert_eq!(name, &json!(original.name));
                assert_eq!(parameters, &original.input_schema);
            }
        }
    }

    // Request rendering operates on copies. Executor-facing definitions retain
    // every original constraint after both provider adapters run.
    assert_eq!(registry.native_builtin_tool_definitions(), original_tools);
}

#[test]
fn anthropic_native_cache_marks_never_exceed_bedrock_limit() {
    let mut request = native_request();
    request.rendered_prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n".to_string();
    for idx in 1..=5 {
        request.rendered_prompt.push_str(&format!(
            "[BEGIN DELTA]\ndelta_id: pd_{idx}\n\n## ASSISTANT\ndelta {idx}\n[END DELTA]\n"
        ));
    }

    let prepared =
        prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request);
    let body = &prepared.model_request.body;

    assert_eq!(
        prepared.model_request.cache_mark_count,
        ANTHROPIC_MAX_CACHE_CONTROL_BLOCKS
    );
    assert_eq!(
        count_cache_control_marks(body),
        ANTHROPIC_MAX_CACHE_CONTROL_BLOCKS
    );
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");

    let marked_message_text = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|message| message["content"].as_array().unwrap())
        .filter(|block| block.get("cache_control").is_some())
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(marked_message_text.len(), 2);
    assert!(marked_message_text
        .iter()
        .any(|text| text.contains("delta 4")));
    assert!(marked_message_text
        .iter()
        .any(|text| text.contains("delta 5")));
    assert!(!marked_message_text
        .iter()
        .any(|text| text.contains("delta 3")));
}

#[test]
fn anthropic_native_cache_breakpoint_ends_at_static_builtin_tool_prefix() {
    let mut request = native_request();
    request.tools.push(ToolDefinition {
        name: "mcp_demo__search".to_string(),
        description: "Dynamic MCP search.".to_string(),
        input_schema: json!({"type": "object"}),
    });
    let prepared =
        prepare_model_interaction_http_request(&config(ApiProtocol::Anthropic), &request);
    let tools = prepared.model_request.body["tools"].as_array().unwrap();
    assert_eq!(tools[0]["name"], "count_lines");
    assert_eq!(tools[0]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(tools[1]["name"], "mcp_demo__search");
    assert_eq!(tools[1]["description"], "Dynamic MCP search.");
    assert!(tools[1].get("input_schema").is_some());
    assert!(tools[1].get("cache_control").is_none());
    assert!(prepared.model_request.cache_mark_count >= 1);
}

#[test]
fn truncated_openai_compatible_tool_arguments_become_repairable_model_output() {
    let response = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices": [{
                "message": {"content": null, "tool_calls": [{
                    "id": "call_partial",
                    "type": "function",
                    "function": {
                        "name": "run_bash",
                        "arguments": "{\"cmd\":\"python3 - <<'PY'\\nprint(\"partial"
                    }
                }]},
                "finish_reason": "length"
            }],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5206, "total_tokens": 5216}
        }),
    )
    .unwrap();

    assert!(response.truncated);
    assert!(response.tool_calls.is_empty());
    assert!(response
        .content
        .contains("[TRUNCATED NATIVE TOOL CALL OUTPUT]"));
    assert!(response
        .content
        .contains("invalid_tool_call[0].arguments_json"));
    assert!(response.content.contains("tool_call[0] name=run_bash"));
    assert!(response.content.contains("arguments_fragment={\"cmd\""));
}

#[test]
fn nontruncated_openai_compatible_invalid_tool_arguments_remain_an_error() {
    let error = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices": [{
                "message": {"content": null, "tool_calls": [{
                    "id": "call_invalid",
                    "type": "function",
                    "function": {"name": "run_bash", "arguments": "{\"cmd\":\"partial"}
                }]},
                "finish_reason": "tool_calls"
            }],
            "usage": {}
        }),
    )
    .unwrap_err();

    assert!(error.starts_with("invalid_tool_call[0].arguments_json:"));
}

#[test]
fn openai_compatible_tool_calls_do_not_depend_on_finish_reason() {
    let response = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({
            "choices": [{
                "message": {"content": null, "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "count_lines", "arguments": "{\"language\":\"Rust\"}"}
                }]},
                "finish_reason": "stop"
            }],
            "usage": {}
        }),
    )
    .unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].arguments["language"], "Rust");
}

#[test]
fn openai_compatible_sse_length_with_partial_tool_arguments_is_repairable() {
    let chunk = json!({"choices":[{
        "delta":{"tool_calls":[{
            "index":0,
            "id":"call_partial",
            "function":{"name":"run_bash","arguments":"{\"cmd\":\"very long partial"}
        }]},
        "finish_reason":"length"
    }],"usage":{"prompt_tokens":10,"completion_tokens":5206,"total_tokens":5216}});
    let body = format!("data: {chunk}\n\ndata: [DONE]\n");
    let response =
        interpret_model_http_response(&config(ApiProtocol::OpenAiCompatible), 200, &body, "")
            .result
            .unwrap();

    assert!(response.truncated);
    assert!(response.tool_calls.is_empty());
    assert!(response
        .content
        .contains("[TRUNCATED NATIVE TOOL CALL OUTPUT]"));
    assert!(response.content.contains("tool_call[0] name=run_bash"));
    assert!(response.content.contains("very long partial"));
}

#[test]
fn openai_compatible_sse_length_discards_complete_calls_but_keeps_bounded_diagnostics() {
    let calls = json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"id":"first","function":{"name":"run_bash","arguments":"{\"cmd\":\"true\"}"}},
        {"index":1,"id":"second","function":{"name":"run_bash","arguments":"{\"cmd\":\"true\"}"}}
    ]}}]});
    let mut config = config(ApiProtocol::OpenAiCompatible);
    config.interaction.max_tool_calls_per_response = 1;
    let response_for = |finish_reason| {
        let terminal = json!({"choices":[{"delta":{},"finish_reason":finish_reason}],
            "usage":{"prompt_tokens":12,"completion_tokens":23}});
        let body = format!("data: {calls}\n\ndata: {terminal}\n\ndata: [DONE]\n");
        interpret_model_http_response(&config, 200, &body, "").result
    };

    let response = response_for("length").unwrap();
    assert!(response.truncated);
    assert!(response.tool_calls.is_empty());
    assert_eq!(response.usage.completion_tokens, 23);
    assert!(response.content.contains("tool_call[0] name=run_bash"));
    assert!(!response.content.contains("tool_call[1]"));
    assert!(response_for("tool_calls")
        .unwrap_err()
        .starts_with("too_many_tool_calls:"));
}

#[test]
fn openai_compatible_sse_assembles_parallel_tool_arguments_by_index() {
    let first = json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"id":"a","function":{"name":"count_lines","arguments":"{\"lang\""}},
        {"index":1,"id":"b","function":{"name":"count_lines","arguments":"{\"lang\""}}
    ]}}]});
    let second = json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"function":{"arguments":":\"Rust\"}"}},
        {"index":1,"function":{"arguments":":\"Go\"}"}}
    ]},"finish_reason":"tool_calls"}],"usage":{}});
    let body = format!("data: {first}\n\ndata: {second}\n\ndata: [DONE]\n");
    let response =
        interpret_model_http_response(&config(ApiProtocol::OpenAiCompatible), 200, &body, "")
            .result
            .unwrap();
    assert_eq!(response.tool_calls.len(), 2);
    assert_eq!(response.tool_calls[0].arguments["lang"], "Rust");
    assert_eq!(response.tool_calls[1].arguments["lang"], "Go");
}

#[test]
fn native_exchange_can_be_owned_by_a_visible_delta_without_text_slices() {
    let rendered_prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nQ1\n",
        "[BEGIN DELTA delta_id: pd_2, time_ms: 2]\n",
        "[BEGIN DELTA delta_id: pd_3, time_ms: 3]\n\n",
        "Continue the work and follow the language guidance in the system prompt. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary, or call emit_content with parts and as_final_answer: true to deliver existing content verbatim:"
    )
    .to_string();
    let exchange = |delta_id: &str, call_id: &str, result: &str| NativeExchange {
        delta_id: delta_id.to_string(),
        assistant_text: format!("work {call_id}"),
        calls: vec![NativeToolCall {
            assistant_continuation: None,
            id: call_id.to_string(),
            name: "demo".to_string(),
            arguments: json!({"id": call_id}),
            raw_arguments: format!(r#"{{"id":"{call_id}"}}"#),
        }],
        results: vec![NativeToolResult {
            call_id: call_id.to_string(),
            name: "demo".to_string(),
            content: result.to_string(),
            is_error: false,
        }],
    };
    let request = ModelInteractionRequest {
        images: Vec::new(),
        images_delta_id: None,
        supplement_image_groups: Vec::new(),
        rendered_prompt,
        static_tool_count: 0,
        tools: Vec::new(),
        native_exchanges: vec![
            exchange("pd_2", "call_empty_delta_1", "R1"),
            exchange("pd_3", "call_empty_delta_2", "R2"),
        ],
        resolved_mode: ToolCallMode::Native,
        parallel_tool_calls: false,
        send_parallel_tool_calls: true,
        tool_choice: NativeToolChoice::Auto,
        critical_reasoning: false,
        reasoning_adjust: 0,
        native_compaction_replays: Vec::new(),
    };

    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let text = body.to_string();
        assert!(text.contains("delta_id: pd_2"), "{protocol:?}: {text}");
        assert!(text.contains("delta_id: pd_3"), "{protocol:?}: {text}");
        assert!(
            text.find("delta_id: pd_2").unwrap() < text.find("call_empty_delta_1").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("R1").unwrap() < text.find("delta_id: pd_3").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("delta_id: pd_3").unwrap() < text.find("call_empty_delta_2").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("R2").unwrap() < text.find("Continue the work").unwrap(),
            "{protocol:?}: {text}"
        );
    }
}

#[test]
fn native_exchanges_follow_owning_delta_order_for_all_providers() {
    let rendered_prompt = concat!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n",
        "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nQ1\n",
        "[BEGIN DELTA delta_id: pd_2, time_ms: 2]\n\n## USER\nQ2\n\n",
        "Continue the work and follow the language guidance in the system prompt. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary, or call emit_content with parts and as_final_answer: true to deliver existing content verbatim:"
    ).to_string();
    let exchange = |delta_id: &str, call_id: &str, result: &str| NativeExchange {
        delta_id: delta_id.to_string(),
        assistant_text: format!("work {call_id}"),
        calls: vec![NativeToolCall {
            assistant_continuation: None,
            id: call_id.to_string(),
            name: "demo".to_string(),
            arguments: json!({"id": call_id}),
            raw_arguments: format!(r#"{{"id":"{call_id}"}}"#),
        }],
        results: vec![NativeToolResult {
            call_id: call_id.to_string(),
            name: "demo".to_string(),
            content: result.to_string(),
            is_error: false,
        }],
    };
    let request = ModelInteractionRequest {
        images: Vec::new(),
        images_delta_id: None,
        supplement_image_groups: Vec::new(),
        rendered_prompt,
        static_tool_count: 0,
        tools: Vec::new(),
        native_exchanges: vec![
            exchange("pd_1", "call_1", "R1"),
            exchange("pd_2", "call_2", "R2"),
        ],
        resolved_mode: ToolCallMode::Native,
        parallel_tool_calls: false,
        send_parallel_tool_calls: true,
        tool_choice: NativeToolChoice::Auto,
        critical_reasoning: false,
        reasoning_adjust: 0,
        native_compaction_replays: Vec::new(),
    };
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let body = prepare_model_interaction_http_request(&config(protocol), &request)
            .model_request
            .body;
        let text = body.to_string();
        assert!(
            text.find("Q1").unwrap() < text.find("call_1").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("R1").unwrap() < text.find("Q2").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("Q2").unwrap() < text.find("call_2").unwrap(),
            "{protocol:?}: {text}"
        );
        assert!(
            text.find("R2").unwrap() < text.find("Continue the work").unwrap(),
            "{protocol:?}: {text}"
        );
    }
}

#[test]
fn reasoning_indicator_follows_explicit_outgoing_request_fields() {
    for body in [
        json!({}),
        json!({"enable_thinking": false}),
        json!({"reasoning": {"effort": "none"}}),
        json!({"reasoning_effort": "disabled"}),
        json!({"thinking": {"type": "disabled"}, "reasoning_effort": "high"}),
    ] {
        assert!(!request_uses_reasoning(&body), "{body}");
    }
    for body in [
        json!({"enable_thinking": true}),
        json!({"reasoning_effort": "high"}),
        json!({"reasoning_effort": "max"}),
        json!({"reasoning": {"effort": "low"}}),
        json!({"thinking": {"type": "adaptive"}}),
        json!({"thinking": {"type": "enabled"}}),
    ] {
        assert!(request_uses_reasoning(&body), "{body}");
    }
}

#[test]
fn only_threshold_compression_reasoning_reaches_http_payload() {
    let root = std::env::temp_dir().join(crate::unique_id("reasoning_payload"));
    let mut core = crate::AgentCore::new(
        "static",
        crate::CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    let mut cfg = config(ApiProtocol::OpenAiCompatible);
    cfg.openai_compatible.reasoning_effort = Some("medium".into());

    for request_number in 1..=70 {
        let base = core.render_prompt();
        let prompt = core.build_model_request_prompt(&base);
        let request = core.model_interaction_request(prompt);
        let body = crate::prepare_model_interaction_http_request(&cfg, &request)
            .model_request
            .body;
        assert_eq!(body["reasoning_effort"], "none", "request {request_number}");
        assert!(body.get("thinking").is_none());
    }

    core.append_delta(vec![(
        "user_question".to_string(),
        "small active context".to_string(),
    )]);
    core.request_manual_context_compress();
    let prompt = core.build_next_prompt();
    let request = core.model_interaction_request(prompt);
    let body = crate::prepare_model_interaction_http_request(&cfg, &request)
        .model_request
        .body;
    assert_eq!(body["reasoning_effort"], "none");

    core.clear_dynamic_context();
    core.set_max_llm_input_tokens(3_000);
    core.append_delta(vec![(
        "user_question".to_string(),
        "threshold context ".repeat(1_000),
    )]);
    core.append_in_turn_shrink_review_if_needed();
    let prompt = core.build_next_prompt();
    let request = core.model_interaction_request(prompt);
    let body = crate::prepare_model_interaction_http_request(&cfg, &request)
        .model_request
        .body;
    assert_eq!(body["reasoning_effort"], "medium");
    assert!(body.get("thinking").is_none());

    drop(core);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn chat_reasoning_wire_effort_respects_user_selection_and_disable() {
    for selected in [
        "minimal", "low", "medium", "high", "xhigh", "max", "disabled",
    ] {
        for critical in [false, true] {
            let mut config = config(ApiProtocol::OpenAiCompatible);
            config.openai_compatible.reasoning_effort = Some(selected.into());
            config.openai_compatible.enable_thinking = Some(true);
            let prepared = prepare_model_request_with_reasoning(&config, "hello", critical);
            let expected = if critical && selected != "disabled" {
                selected
            } else {
                "none"
            };
            assert_eq!(
                prepared.body["reasoning_effort"], expected,
                "selected={selected}, critical={critical}"
            );
            assert!(prepared.body.get("thinking").is_none());
            assert_eq!(prepared.body["enable_thinking"], expected != "none");
            assert_eq!(request_uses_reasoning(&prepared.body), expected != "none");
        }
    }
    let config = config(ApiProtocol::OpenAiCompatible);
    for critical in [false, true] {
        let prepared = prepare_model_request_with_reasoning(&config, "hello", critical);
        assert!(prepared.body.get("reasoning_effort").is_none());
        assert!(prepared.body.get("thinking").is_none());
    }
}

#[test]
fn semantic_reasoning_policy_maps_to_every_protocol() {
    use crate::reasoning::EffectiveReasoning;
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        for policy in [
            EffectiveReasoning::Unspecified,
            EffectiveReasoning::Disabled,
            EffectiveReasoning::Enabled {
                intensity: Some("high".into()),
            },
            EffectiveReasoning::Enabled { intensity: None },
        ] {
            let cfg = config(protocol);
            let body =
                build_model_request_with_policy(&cfg, &[], StructuredOutputHint::None, &policy);
            match (&policy, protocol) {
                (EffectiveReasoning::Unspecified, _) => {
                    for key in [
                        "thinking",
                        "reasoning",
                        "reasoning_effort",
                        "output_config",
                        "enable_thinking",
                    ] {
                        assert!(body.get(key).is_none());
                    }
                }
                (EffectiveReasoning::Disabled, ApiProtocol::OpenAiCompatible) => {
                    assert_eq!(body["reasoning_effort"], "none")
                }
                (EffectiveReasoning::Disabled, ApiProtocol::OpenAiResponses) => {
                    assert_eq!(body["reasoning"]["effort"], "none")
                }
                (EffectiveReasoning::Disabled, ApiProtocol::Anthropic) => {
                    assert_eq!(body["thinking"]["type"], "disabled");
                    assert!(body.get("output_config").is_none());
                }
                (EffectiveReasoning::Enabled { intensity }, ApiProtocol::OpenAiCompatible) => {
                    if let Some(level) = intensity {
                        assert_eq!(body["reasoning_effort"], level.as_str());
                    } else {
                        assert_eq!(body["enable_thinking"], true);
                    }
                }
                (EffectiveReasoning::Enabled { intensity }, ApiProtocol::OpenAiResponses) => {
                    if let Some(level) = intensity {
                        assert_eq!(body["reasoning"]["effort"], level.as_str());
                    } else {
                        assert_eq!(body["reasoning"], json!({}));
                    }
                }
                (EffectiveReasoning::Enabled { intensity }, ApiProtocol::Anthropic) => {
                    assert_eq!(body["thinking"]["type"], "adaptive");
                    if let Some(level) = intensity {
                        assert_eq!(body["output_config"]["effort"], level.as_str());
                    } else {
                        assert!(body.get("output_config").is_none());
                    }
                }
            }
            if protocol != ApiProtocol::OpenAiCompatible {
                assert!(body.get("reasoning_effort").is_none());
                assert!(body.get("enable_thinking").is_none());
            }
            if protocol != ApiProtocol::Anthropic {
                assert!(body.get("thinking").is_none());
                assert!(body.get("output_config").is_none());
            }
        }
    }
}

#[test]
fn legacy_preferences_resolve_before_all_protocol_adapters() {
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        for enabled in [None, Some(false), Some(true)] {
            for level in [None, Some("disabled"), Some("none"), Some("high")] {
                for critical in [false, true] {
                    let mut cfg = config(protocol);
                    cfg.openai_compatible.enable_thinking = enabled;
                    cfg.openai_compatible.reasoning_effort = level.map(str::to_owned);
                    let prepared = prepare_model_request_with_reasoning(&cfg, "hello", critical);
                    let policy =
                        ReasoningPreference::from_legacy(enabled, level).resolve(if critical {
                            ReasoningDemand::Required
                        } else {
                            ReasoningDemand::Ordinary
                        });
                    let expected = build_model_request_with_policy(
                        &cfg,
                        &model_prompt_blocks(&plan_prompt_cache("hello")),
                        plan_structured_output(&cfg),
                        &policy,
                    );
                    assert_eq!(prepared.body, expected);
                    if enabled == Some(false)
                        || matches!(level, Some("disabled" | "none"))
                        || !critical
                    {
                        assert!(!request_uses_reasoning(&prepared.body));
                    }
                }
            }
        }
    }
}

#[test]
fn custom_fields_cannot_override_reasoning_policy() {
    for field in ["reasoning", "thinking", "output_config"] {
        let fields = BTreeMap::from([(field.into(), json!({}))]);
        assert!(validate_model_request_fields(&fields).is_err());
    }
}

#[test]
fn anthropic_unsupported_intensity_is_rejected_without_downgrade() {
    for level in [
        "minimal",
        "low",
        "medium",
        "high",
        "xhigh",
        "max",
        "provider-level",
    ] {
        let body = build_model_request_with_policy(
            &config(ApiProtocol::Anthropic),
            &[],
            StructuredOutputHint::None,
            &EffectiveReasoning::Enabled {
                intensity: Some(level.into()),
            },
        );
        assert_eq!(body["output_config"]["effort"], level);
        assert_eq!(
            validate_reasoning_wire(ApiProtocol::Anthropic, &body).is_ok(),
            matches!(level, "low" | "medium" | "high" | "max")
        );
    }
}

#[test]
fn catalog_request_payload_obeys_each_enabled_protocol_and_effort() {
    for model in crate::model_catalog::models() {
        for profile in &model.protocols {
            if profile.disabled_reason.is_some() {
                continue;
            }
            for effort in &model.efforts {
                if profile
                    .fixed_effort
                    .as_ref()
                    .is_some_and(|fixed| fixed != effort)
                {
                    continue;
                }
                let mut cfg = config(parse_api_protocol(&profile.protocol).unwrap());
                cfg.model = model.model.clone();
                cfg.max_llm_output_tokens = 8000;
                cfg.openai_compatible.catalog_id = Some(model.id.clone());
                cfg.openai_compatible.reasoning_effort = Some(effort.clone());
                cfg.request_fields
                    .insert("vendor_options".into(), json!({"flag":true}));
                let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
                let output = if cfg.api_protocol == ApiProtocol::OpenAiResponses {
                    "max_output_tokens"
                } else {
                    "max_tokens"
                };
                if profile.reasoning_adapter
                    == crate::model_catalog::ReasoningAdapter::KimiK2Thinking
                {
                    // K2 Chat maps the effort onto the thinking object instead
                    // of reasoning_effort: none -> disabled, otherwise the
                    // preserved-thinking form (or omitted when it cannot be
                    // disabled at all).
                    if model.efforts.iter().any(|e| e == "none") {
                        let expected = if effort == "none" {
                            json!({"type":"disabled"})
                        } else {
                            json!({"type":"enabled","keep":"all"})
                        };
                        assert_eq!(body.pointer("/thinking"), Some(&expected), "{}", model.id);
                        assert!(body.get("reasoning_effort").is_none(), "{}", model.id);
                    } else {
                        assert!(body.get("thinking").is_none(), "{}", model.id);
                        assert!(body.get("reasoning_effort").is_none(), "{}", model.id);
                    }
                } else if profile.reasoning_adapter
                    == crate::model_catalog::ReasoningAdapter::DeepSeekChatThinking
                {
                    // DeepSeek V4 Chat maps none -> thinking disabled without
                    // an effort value; low/high/max keep the enabled switch
                    // next to the effort level.
                    let expected = if effort == "none" {
                        json!({"type":"disabled"})
                    } else {
                        json!({"type":"enabled"})
                    };
                    assert_eq!(body.pointer("/thinking"), Some(&expected), "{}", model.id);
                    if effort == "none" {
                        assert!(body.get("reasoning_effort").is_none(), "{}", model.id);
                    } else {
                        assert_eq!(
                            body.get("reasoning_effort").and_then(Value::as_str),
                            Some(effort.as_str()),
                            "{}",
                            model.id
                        );
                    }
                } else {
                    let path = if cfg.api_protocol == ApiProtocol::OpenAiResponses {
                        "/reasoning/effort"
                    } else {
                        "/reasoning_effort"
                    };
                    assert_eq!(
                        body.pointer(path).and_then(Value::as_str),
                        Some(effort.as_str()),
                        "{}",
                        model.id
                    );
                }
                assert_eq!(body[output], 8000);
                assert_eq!(body["model"], model.model);
                assert_eq!(body["vendor_options"], json!({"flag":true}));
                assert!(body.get("catalog_id").is_none());
                crate::model_catalog::validate_request(&cfg, &body).unwrap();
            }
        }
    }
}

#[test]
fn catalog_request_rejects_forbidden_wire_effort_and_budget() {
    let mut cfg = config(ApiProtocol::OpenAiCompatible);
    cfg.model = "gpt-6-sol".into();
    cfg.openai_compatible.catalog_id = Some("openai/gpt-6-sol".into());
    cfg.openai_compatible.reasoning_effort = Some("high".into());
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert!(crate::model_catalog::validate_request(&cfg, &body).is_err());
    cfg.openai_compatible.reasoning_effort = Some("none".into());
    cfg.max_llm_output_tokens = 128001;
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert!(crate::model_catalog::validate_request(&cfg, &body).is_err());
    cfg.openai_compatible.catalog_id = None;
    assert!(crate::model_catalog::validate_request(&cfg, &body).is_ok());
}

#[test]
fn catalog_final_wire_rejects_model_or_output_tampering() {
    let mut cfg = config(ApiProtocol::OpenAiResponses);
    cfg.model = "gpt-6-astra".into();
    cfg.openai_compatible.catalog_id = Some("openai/gpt-6-astra".into());
    cfg.openai_compatible.reasoning_effort = Some("high".into());
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    crate::model_catalog::validate_request(&cfg, &body).unwrap();
    let mut wrong = body.clone();
    wrong["max_output_tokens"] = json!(999999);
    assert!(crate::model_catalog::validate_request(&cfg, &wrong).is_err());
    let mut wrong = body;
    wrong["model"] = json!("other-model");
    assert!(crate::model_catalog::validate_request(&cfg, &wrong).is_err());
}

#[test]
fn responses_stream_terminal_parses_text_tools_usage_and_incomplete() {
    let mut cfg = config(ApiProtocol::OpenAiResponses);
    cfg.openai_compatible.stream = true;
    let request = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert_eq!(request["stream"], true);
    assert!(request.get("stream_options").is_none());
    let response = json!({"model":"test-model","status":"completed","output":[
        {"type":"message","content":[{"type":"output_text","text":"你好"}]},
        {"type":"function_call","call_id":"call_1","name":"readfile","arguments":"{\"path\":\"a\"}"}],
        "usage":{"input_tokens":12,"output_tokens":7,"total_tokens":19}});
    let wire = format!(
        "event: response.output_text.delta\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
        json!({"type":"response.output_text.delta","delta":"你好"}),
        json!({"type":"response.completed","response":response})
    );
    let parsed = interpret_model_http_response(&cfg, 200, &wire, "")
        .result
        .unwrap();
    assert_eq!(parsed.content, "你好");
    assert_eq!(parsed.tool_calls.len(), 1);
    assert_eq!(parsed.usage.total_tokens, 19);
    assert!(!parsed.truncated);
    let wire = format!(
        "data: {}\n\n",
        json!({"type":"response.incomplete","response":{"model":"test-model","status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"output":[]}})
    );
    assert!(
        interpret_model_http_response(&cfg, 200, &wire, "")
            .result
            .unwrap()
            .truncated
    );
    for wire in [
        "data: {bad}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n",
        "data: {\"type\":\"response.failed\"}\n\n",
    ] {
        assert!(interpret_model_http_response(&cfg, 200, wire, "")
            .result
            .is_err());
    }
}

#[test]
fn responses_stream_failure_preserves_bounded_sanitized_diagnostics() {
    let cfg = config(ApiProtocol::OpenAiResponses);
    let wire = format!(
        "data: {}\n\n",
        json!({
            "type": "response.failed",
            "response": {
                "id": "resp_123",
                "status": "failed",
                "error": {
                    "code": "server_error",
                    "type": "upstream_error",
                    "param": "input",
                    "message": format!("temporary failure sk-sensitive-token {}", "x".repeat(400)),
                },
                "metadata": {"private": "must-not-be-retained"},
            },
        })
    );

    let interpreted = interpret_model_http_response(&cfg, 200, &wire, "");
    let error = interpreted.result.unwrap_err();
    assert!(
        error.starts_with("model_responses_stream_failed:"),
        "{error}"
    );
    assert!(error.contains("event_type=response.failed"), "{error}");
    assert!(error.contains("response_id=resp_123"), "{error}");
    assert!(error.contains("response_status=failed"), "{error}");
    assert!(error.contains("code=server_error"), "{error}");
    assert!(error.contains("type=upstream_error"), "{error}");
    assert!(
        error.contains("message=temporary failure ***REDACTED***"),
        "{error}"
    );
    assert!(error.ends_with('…'), "{error}");
    assert!(!error.contains("sk-sensitive-token"));
    assert!(error.chars().count() < 600, "{error}");

    assert_eq!(interpreted.raw_json["stream"], true);
    assert_eq!(
        interpreted.raw_json["stream_error"]["event_type"],
        "response.failed"
    );
    assert_eq!(interpreted.raw_json["stream_error"]["code"], "server_error");
    let retained_message = interpreted.raw_json["stream_error"]["message"]
        .as_str()
        .unwrap();
    assert!(retained_message.starts_with("temporary failure ***REDACTED*** "));
    assert!(retained_message.ends_with('…'));
    assert_eq!(retained_message.chars().count(), 241);
    let retained = interpreted.raw_json.to_string();
    assert!(!retained.contains("must-not-be-retained"));
    assert!(!retained.contains("sk-sensitive-token"));

    let audit = model_response_audit_event(200, &interpreted.raw_json);
    assert_eq!(audit["error_kind"], "model_stream_error");
    assert_eq!(audit["response"]["error"]["code"], "server_error");
    assert!(!audit.to_string().contains("must-not-be-retained"));
}

#[test]
fn responses_stream_top_level_error_event_preserves_code_and_message() {
    let cfg = config(ApiProtocol::OpenAiResponses);
    let wire = concat!(
        "data: {\"type\":\"error\",\"code\":\"rate_limit_exceeded\",",
        "\"message\":\"try later\",\"param\":null}\n\n"
    );

    let interpreted = interpret_model_http_response(&cfg, 200, wire, "");
    let error = interpreted.result.unwrap_err();
    assert!(error.contains("event_type=error"), "{error}");
    assert!(error.contains("code=rate_limit_exceeded"), "{error}");
    assert!(error.contains("message=try later"), "{error}");
    assert_eq!(
        interpreted.raw_json["stream_error"]["code"],
        "rate_limit_exceeded"
    );
}

fn zhipu_config(suffix: &str) -> ModelServiceConfig {
    let mut cfg = config(ApiProtocol::OpenAiCompatible);
    cfg.model = format!("glm-{suffix}");
    cfg.openai_compatible.catalog_id = Some(format!("z-glm{suffix}"));
    cfg.openai_compatible.stream = true;
    cfg
}

fn kimi_config(catalog_id: &str, model_id: &str) -> ModelServiceConfig {
    let mut cfg = config(ApiProtocol::OpenAiCompatible);
    cfg.model = model_id.to_string();
    cfg.openai_compatible.catalog_id = Some(catalog_id.to_string());
    cfg.openai_compatible.stream = true;
    cfg
}

#[test]
fn kimi_code_responses_and_chat_wire() {
    // Coding-plan templates share the K3 wire: Responses uses the standard
    // enum body field; Chat uses top-level reasoning_effort with no thinking.
    // An unspecified effort stays absent on Responses (server default is the
    // documented model default) and falls back to the catalog default on Chat.
    for (catalog_id, model_id, default) in [
        ("kimicode_k3.1-pro", "k3.1-pro", "high"),
        ("kimicode_k3.1-pro-highspeed", "k3.1-pro-highspeed", "high"),
        ("kimicode_k3", "k3", "high"),
        ("kimicode_k3-256k", "k3-256k", "high"),
        ("kimicode_kimi-for-coding", "kimi-for-coding", "max"),
    ] {
        let mut responses = config(ApiProtocol::OpenAiResponses);
        responses.model = model_id.to_string();
        responses.openai_compatible.catalog_id = Some(catalog_id.to_string());
        responses.openai_compatible.stream = true;
        for effort in ["low", "high", "max"] {
            let mut cfg = responses.clone();
            cfg.openai_compatible.reasoning_effort = Some(effort.into());
            let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
            assert_eq!(
                body.pointer("/reasoning/effort").and_then(Value::as_str),
                Some(effort),
                "{model_id} responses {effort}"
            );
            crate::model_catalog::validate_request(&cfg, &body).unwrap();
        }

        let mut chat = config(ApiProtocol::OpenAiCompatible);
        chat.model = model_id.to_string();
        chat.openai_compatible.catalog_id = Some(catalog_id.to_string());
        chat.openai_compatible.stream = true;
        let body = build_model_request(&chat, &[], StructuredOutputHint::None);
        assert_eq!(body["reasoning_effort"], default, "{model_id} chat default");
        assert!(body.get("thinking").is_none(), "{model_id}");
        crate::model_catalog::validate_request(&chat, &body).unwrap();
        assert!(crate::model_catalog::uses_kimi_chat(&chat), "{model_id}");
        assert!(
            !crate::model_catalog::uses_kimi_chat(&responses),
            "{model_id}"
        );

        // Coding plan rejects turning thinking off: no none档 in the catalog.
        let mut wrong = chat.clone();
        wrong.openai_compatible.reasoning_effort = Some("none".into());
        assert!(
            crate::model_requirements::validate_config(&wrong).is_err(),
            "{model_id}"
        );
    }
}

#[test]
fn kimi_k2_thinking_wire_and_guards() {
    // kimi-k2.6: none/high档 map to the documented thinking object.
    let mut cfg = kimi_config("k-k2.6", "kimi-k2.6");
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert_eq!(body["thinking"], json!({"type": "enabled", "keep": "all"}));
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("enable_thinking").is_none());
    crate::model_catalog::validate_request(&cfg, &body).unwrap();
    assert!(crate::model_catalog::uses_kimi_k2_thinking(&cfg));
    assert!(crate::model_catalog::chat_preserves_reasoning(&cfg));

    cfg.openai_compatible.enable_thinking = Some(false);
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert_eq!(body["thinking"], json!({"type": "disabled"}));
    crate::model_catalog::validate_request(&cfg, &body).unwrap();

    cfg.openai_compatible.enable_thinking = None;
    cfg.openai_compatible.reasoning_effort = Some("low".into());
    assert!(crate::model_requirements::validate_config(&cfg).is_err());

    // kimi-k2.7-code: thinking cannot be disabled; ordinary rounds omit it.
    let mut cfg = kimi_config("k-k2.7-code", "kimi-k2.7-code");
    let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
    assert!(body.get("thinking").is_none());
    assert!(body.get("reasoning_effort").is_none());
    crate::model_catalog::validate_request(&cfg, &body).unwrap();
    cfg.openai_compatible.reasoning_effort = Some("none".into());
    assert!(crate::model_requirements::validate_config(&cfg).is_err());
}

#[test]
fn kimi_chat_reasoning_wire_and_guards() {
    for (catalog_id, model_id) in [
        ("k-k3.1-pro", "kimi-k3.1-pro"),
        ("k-k3.1-pro-highspeed", "kimi-k3.1-pro-highspeed"),
        ("k-k3", "kimi-k3"),
    ] {
        let cfg = kimi_config(catalog_id, model_id);
        let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
        assert_eq!(body["reasoning_effort"], "max", "{model_id}");
        assert!(body.get("thinking").is_none(), "{model_id}");
        assert!(body.get("enable_thinking").is_none(), "{model_id}");
        crate::model_catalog::validate_request(&cfg, &body).unwrap();
        assert!(crate::model_catalog::uses_kimi_chat(&cfg));
        assert!(crate::model_catalog::chat_preserves_reasoning(&cfg));

        // Forbidden effort levels are rejected by the catalog contract.
        let mut wrong = cfg.clone();
        wrong.openai_compatible.reasoning_effort = Some("none".into());
        assert!(crate::model_requirements::validate_config(&wrong).is_err());
    }
}

#[test]
fn kimi_chat_stream_preserves_reasoning_content_in_tool_continuation() {
    let cfg = kimi_config("k-k3.1-pro", "kimi-k3.1-pro");
    let first = json!({"choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{
        "index":0,"id":"call-1","type":"function",
        "function":{"name":"run_bash","arguments":""}}]},"finish_reason":null}]});
    let reasoning = json!({"choices":[{"index":0,"delta":{"reasoning_content":"plan the probe"},"finish_reason":null}]});
    let tail = json!({"choices":[{"index":0,"delta":{"tool_calls":[{
        "index":0,"function":{"arguments":"{\"cmd\":\"true\"}"}}]},"finish_reason":"tool_calls"}]});
    let usage = json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5}});
    let wire = format!("data: {first}\n\ndata: {reasoning}\n\ndata: {tail}\n\ndata: {usage}\n\n");
    let interpreted = interpret_model_http_response(&cfg, 200, &wire, "");
    let response = interpreted.result.unwrap();
    assert_eq!(response.tool_calls.len(), 1);
    assert!(response.tool_calls[0]
        .assistant_continuation
        .as_ref()
        .is_some_and(|c| c.reasoning_content == "plan the probe"));
    let exchange = crate::NativeExchange {
        delta_id: "pd_test".to_string(),
        assistant_text: String::new(),
        calls: response.tool_calls,
        results: Vec::new(),
    };
    let messages = openai_chat_exchange_messages(&cfg, &exchange);
    let json = serde_json::to_value(&messages).unwrap();
    assert!(json.to_string().contains("plan the probe"));
}

#[test]
fn invalid_native_tool_names_are_sanitized_for_provider_replay() {
    fn call(name: &str) -> crate::NativeToolCall {
        crate::NativeToolCall {
            assistant_continuation: None,
            id: "call_bad".to_string(),
            name: name.to_string(),
            arguments: json!({"fields": "null", "mode": "continue"}),
            raw_arguments: r#"{"fields": "null", "mode": "continue"}"#.to_string(),
        }
    }
    let exchange = crate::NativeExchange {
        delta_id: "pd_bad".to_string(),
        assistant_text: String::new(),
        calls: vec![call("bash-emulation>false\n"), call("readfile")],
        results: Vec::new(),
    };

    // OpenAI Responses replay.
    let items = openai_responses_exchange_items(&exchange);
    assert_eq!(items[0]["name"], "unsupported_tool");
    assert_eq!(items[1]["name"], "readfile");

    // OpenAI chat-completions replay.
    let cfg = config(ApiProtocol::OpenAiCompatible);
    let messages = openai_chat_exchange_messages(&cfg, &exchange);
    let tool_calls = messages[0]["tool_calls"].as_array().unwrap();
    assert_eq!(tool_calls[0]["function"]["name"], "unsupported_tool");
    assert_eq!(tool_calls[1]["function"]["name"], "readfile");

    // Anthropic replay.
    let blocks = anthropic_exchange_messages(&exchange);
    let assistant = blocks[0]["content"].as_array().unwrap();
    assert_eq!(assistant[0]["name"], "unsupported_tool");
    assert_eq!(assistant[1]["name"], "readfile");

    // Result text preserves the original invalid name for model guidance.
    let results = vec![crate::NativeToolResult {
        call_id: "call_bad".to_string(),
        name: "bash-emulation>false\n".to_string(),
        content: "Action result: bash-emulation>false\nerror: unsupported_action".to_string(),
        is_error: true,
    }];
    let response_items = {
        let mut exchange = exchange.clone();
        exchange.results = results;
        openai_responses_exchange_items(&exchange)
    };
    let output = response_items
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .expect("output item");
    assert!(output["output"]
        .as_str()
        .unwrap()
        .contains("bash-emulation>false"));
}

#[test]
fn zhipu_reasoning_defaults_disable_and_final_wire_guards() {
    for suffix in ["5.2", "5.3", "5.3-flash"] {
        let mut cfg = zhipu_config(suffix);
        let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
        assert_eq!(body["reasoning_effort"], "max");
        assert_eq!(
            body["thinking"],
            json!({"type":"enabled","clear_thinking":true})
        );
        assert!(body.get("enable_thinking").is_none());
        assert!(body.get("stream_options").is_none());
        crate::model_catalog::validate_request(&cfg, &body).unwrap();
        for patch in [
            json!({"type":"disabled","clear_thinking":true}),
            json!({"type":"enabled","clear_thinking":false}),
            json!({"type":"enabled"}),
        ] {
            let mut wrong = body.clone();
            wrong["thinking"] = patch;
            assert!(crate::model_catalog::validate_request(&cfg, &wrong).is_err());
        }
        for field in ["enable_thinking", "stream_options"] {
            let mut wrong = body.clone();
            wrong[field] = json!(true);
            assert!(crate::model_catalog::validate_request(&cfg, &wrong).is_err());
        }
        cfg.openai_compatible.enable_thinking = Some(false);
        let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
        assert_eq!(body["thinking"]["type"], "disabled");
        assert_eq!(
            crate::model_catalog::validate_request(&cfg, &body).is_ok(),
            suffix == "5.2"
        );
        cfg.openai_compatible.enable_thinking = None;
        for effort in ["none", "disabled", "minimal", "medium", "xhigh", "unknown"] {
            cfg.openai_compatible.reasoning_effort = Some(effort.into());
            let body = build_model_request(&cfg, &[], StructuredOutputHint::None);
            assert_eq!(
                crate::model_catalog::validate_request(&cfg, &body).is_ok(),
                suffix == "5.2" && matches!(effort, "none" | "disabled")
            );
        }
    }
}

#[test]
fn zhipu_native_reasoning_roundtrip_json_and_sse_stays_out_of_public_text() {
    use std::fmt::Write as _;
    for suffix in ["5.2", "5.3", "5.3-flash"] {
        let cfg = zhipu_config(suffix);
        let tool = json!({"id":"call_1","type":"function","function":{"name":"readfile","arguments":"{\"path\":\"fixture\"}"}});
        let raw = json!({"choices":[{"message":{"content":"可见正文","reasoning_content":"opaque 片段\n unchanged", "tool_calls":[tool]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":20,"completion_tokens":10,"total_tokens":30}});
        let mut chunk = tool.clone();
        chunk["index"] = json!(0);
        let sse = [
            json!({"choices":[{"delta":{"reasoning_content":"opaque 片段\n"}}]}),
            json!({"choices":[{"delta":{"reasoning_content":" unchanged", "content":"可见正文","tool_calls":[chunk]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":20,"completion_tokens":10,"total_tokens":30}}),
        ].iter().fold(String::new(), |mut stream, event| {
            write!(stream, "data: {event}\n\n").unwrap();
            stream
        }) + "data: [DONE]\n\n";
        for wire in [raw.to_string(), sse] {
            let response = interpret_model_http_response(&cfg, 200, &wire, "")
                .result
                .unwrap();
            assert_eq!(response.content, "可见正文");
            assert_eq!(response.usage.total_tokens, 30);
            assert_eq!(response.tool_calls[0].arguments, json!({"path":"fixture"}));
            let metadata = response.tool_calls[0]
                .assistant_continuation
                .as_ref()
                .unwrap();
            assert_eq!(metadata.reasoning_content, "opaque 片段\n unchanged");
            let mut request = native_request();
            request.rendered_prompt =
                "[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nfixture".into();
            let exchange = NativeExchange {
                delta_id: "pd_1".into(),
                assistant_text: response.content,
                calls: response.tool_calls,
                results: vec![NativeToolResult {
                    call_id: "call_1".into(),
                    name: "readfile".into(),
                    content: "fixture-result".into(),
                    is_error: false,
                }],
            };
            // Persistence roundtrip retains metadata, old records remain readable.
            request.native_exchanges =
                vec![serde_json::from_value(serde_json::to_value(exchange).unwrap()).unwrap()];
            let body = prepare_model_interaction_http_request(&cfg, &request)
                .model_request
                .body;
            crate::model_catalog::validate_request(&cfg, &body).unwrap();
            let messages = body["messages"].as_array().unwrap();
            let assistant = messages
                .iter()
                .position(|m| m["role"] == "assistant")
                .unwrap();
            assert_eq!(
                messages[assistant]["reasoning_content"],
                "opaque 片段\n unchanged"
            );
            assert_eq!(messages[assistant]["content"], "可见正文");
            assert_eq!(messages[assistant + 1]["role"], "tool");
            assert_eq!(messages[assistant + 1]["content"], "fixture-result");
            for other in [
                config(ApiProtocol::OpenAiCompatible),
                zhipu_config("different-model"),
                zhipu_config(if suffix == "5.2" { "5.3" } else { "5.2" }),
            ] {
                let body = prepare_model_interaction_http_request(&other, &request)
                    .model_request
                    .body;
                assert!(!body.to_string().contains("opaque 片段"));
            }
        }
    }
    let legacy: NativeToolCall = serde_json::from_value(
        json!({"id":"old","name":"readfile","arguments":{},"raw_arguments":"{}"}),
    )
    .unwrap();
    assert!(legacy.assistant_continuation.is_none());
    assert!(serde_json::to_value(legacy)
        .unwrap()
        .get("assistant_continuation")
        .is_none());
}

#[test]
fn zhipu_stream_rejects_oversized_continuation_and_tool_index() {
    let cfg = zhipu_config("5.3");
    for delta in [
        json!({"reasoning_content":"x".repeat(MAX_ASSISTANT_CONTINUATION_BYTES + 1)}),
        json!({"tool_calls":[{"index":u64::MAX}]}),
    ] {
        let wire = format!("data: {}\n\n", json!({"choices":[{"delta":delta}]}));
        assert!(interpret_model_http_response(&cfg, 200, &wire, "")
            .result
            .is_err());
    }
}

#[test]
fn demand_v1_daily_adaptive_mapping_and_final_wire_validation() {
    use crate::model_requirements::{reasoning_upgrade, validate_config, EndpointRequirements};
    for provider in ["openai", "zhipu"] {
        for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::OpenAiResponses] {
            if provider == "zhipu" && protocol == ApiProtocol::OpenAiResponses {
                continue;
            }
            let mut cfg = if provider == "zhipu" {
                zhipu_config("5.3")
            } else {
                config(protocol)
            };
            cfg.openai_compatible.catalog_id = None;
            cfg.openai_compatible.requirements = EndpointRequirements {
                version: 1,
                provider: Some(provider.into()),
                allowed_reasoning: Some(vec!["low".into(), "high".into(), "max".into()]),
                adaptive_reasoning: Some(true),
                ..Default::default()
            };
            cfg.openai_compatible.reasoning_effort = Some("low".into());
            validate_config(&cfg).unwrap();
            for (critical, expected) in [(false, "low"), (true, "high")] {
                let body = build_model_request_with_reasoning(
                    &cfg,
                    &[],
                    StructuredOutputHint::None,
                    critical,
                );
                crate::model_payload::validate_request(&cfg, &body, critical, 0).unwrap();
                let path = if protocol == ApiProtocol::OpenAiResponses {
                    "/reasoning/effort"
                } else {
                    "/reasoning_effort"
                };
                assert_eq!(body.pointer(path).and_then(Value::as_str), Some(expected));
                assert!(body.get("enable_thinking").is_none());
                if provider == "zhipu" {
                    assert_eq!(
                        body["thinking"],
                        json!({"type":"enabled", "clear_thinking":true})
                    );
                }
                let mut wrong = body.clone();
                *wrong.pointer_mut(path).unwrap() = json!("max"); // valid enum, wrong demand
                assert!(crate::model_payload::validate_request(&cfg, &wrong, critical, 0).is_err());
            }
            let upgrade = reasoning_upgrade(&cfg, true).unwrap();
            assert_eq!(
                (upgrade.from.as_str(), upgrade.to.as_str()),
                ("low", "high")
            );
            assert!(reasoning_upgrade(&cfg, false).is_none());
            cfg.openai_compatible.requirements.adaptive_reasoning = Some(false);
            assert!(reasoning_upgrade(&cfg, true).is_none());
            cfg.openai_compatible.requirements.allowed_reasoning = Some(vec!["high".into()]);
            assert!(validate_config(&cfg).is_err());
        }
    }
}

#[test]
fn demand_v1_identity_is_independent_of_template_and_url() {
    let mut cfg = zhipu_config("5.3");
    cfg.openai_compatible.requirements.version = 1;
    assert_eq!(crate::model_requirements::provider(&cfg), None);
    cfg.openai_compatible.requirements.provider = Some("zhipu".into());
    cfg.openai_compatible.catalog_id = Some("openai/gpt-6-astra".into());
    cfg.base_url = "https://proxy.invalid/custom".into();
    assert!(crate::model_catalog::uses_zhipu_chat(&cfg));
    crate::model_requirements::validate_config(&cfg).unwrap();
    cfg.model = "not-declared".into();
    assert!(crate::model_requirements::validate_config(&cfg).is_err());
    cfg.openai_compatible.requirements.provider = Some("openai".into());
    crate::model_requirements::validate_config(&cfg).unwrap();
}

#[test]
fn demand_v1_rejects_excluded_default_and_unsupported_provider_protocol() {
    let mut cfg = zhipu_config("5.3");
    cfg.openai_compatible.reasoning_effort = None;
    cfg.openai_compatible.requirements =
        serde_json::from_value(json!({"version":1,"provider":"zhipu","allowed_reasoning":["low"]}))
            .unwrap();
    assert_eq!(
        crate::model_requirements::validate_config(&cfg).unwrap_err(),
        "daily_reasoning_not_in_allowed_set"
    );
    cfg.openai_compatible.requirements.allowed_reasoning = None;
    // Zhipu Responses is admitted per-model by the catalog profiles; the
    // provider table only excludes Anthropic adapters.
    cfg.api_protocol = ApiProtocol::OpenAiResponses;
    crate::model_requirements::validate_config(&cfg).unwrap();
    cfg.api_protocol = ApiProtocol::Anthropic;
    assert_eq!(
        crate::model_requirements::validate_config(&cfg).unwrap_err(),
        "provider_protocol_adapter_not_implemented"
    );
}

#[test]
fn clearing_endpoint_preferences_removes_stale_disable_and_effort() {
    let mut options = crate::OpenAiCompatibleOptions {
        enable_thinking: Some(false),
        reasoning_effort: Some("max".into()),
        ..Default::default()
    };
    for key in ["TIMEM_ENABLE_THINKING", "TIMEM_REASONING_EFFORT"] {
        crate::model_service_config::apply_openai_compatible_env_value(&mut options, key, "")
            .unwrap();
    }
    assert_eq!(options.enable_thinking, None);
    assert_eq!(options.reasoning_effort, None);
}

#[test]
fn catalog_required_tool_choice_downgrades_to_auto_on_documented_rejections() {
    let mut request = native_request();
    request.tool_choice = NativeToolChoice::Required;

    // Coding gateway Responses answers 400 on tool_choice=required (live
    // audit 2026-10-24): downgrade to auto and keep the request admissible.
    let mut responses = config(ApiProtocol::OpenAiResponses);
    responses.model = "k3.1-pro".to_string();
    responses.openai_compatible.catalog_id = Some("kimicode_k3.1-pro".to_string());
    responses.openai_compatible.stream = true;
    assert!(!crate::model_catalog::supports_required_tool_choice(
        &responses
    ));
    let body = prepare_model_interaction_http_request(&responses, &request)
        .model_request
        .body;
    assert_eq!(body["tool_choice"], json!("auto"));
    crate::model_catalog::validate_request(&responses, &body).unwrap();
    // Fail-closed: a raw required body never leaves on a rejected wire.
    let mut raw = body.clone();
    raw["tool_choice"] = json!("required");
    assert!(crate::model_catalog::validate_request(&responses, &raw).is_err());

    // Platform K2 chat rejects required per the official parameter table.
    let k26 = kimi_config("k-k2.6", "kimi-k2.6");
    assert!(!crate::model_catalog::supports_required_tool_choice(&k26));
    let body = prepare_model_interaction_http_request(&k26, &request)
        .model_request
        .body;
    assert_eq!(body["tool_choice"], json!("auto"));

    // DeepSeek chat thinking mode answers 400 on tool_choice=required
    // (live: "Thinking mode does not support this tool_choice"): the
    // documented-rejection downgrade applies there too.
    let ds = deepseek_config("ds-flash", "deepseek-flash");
    assert!(!crate::model_catalog::supports_required_tool_choice(&ds));
    let body = prepare_model_interaction_http_request(&ds, &request)
        .model_request
        .body;
    assert_eq!(body["tool_choice"], json!("auto"));

    // Documented-supported wires keep required: platform K3 chat and any
    // non-catalog endpoint stay on the standard contract.
    let k3 = kimi_config("k-k3", "kimi-k3");
    assert!(crate::model_catalog::supports_required_tool_choice(&k3));
    let body = prepare_model_interaction_http_request(&k3, &request)
        .model_request
        .body;
    assert_eq!(body["tool_choice"], json!("required"));
    let body =
        prepare_model_interaction_http_request(&config(ApiProtocol::OpenAiCompatible), &request)
            .model_request
            .body;
    assert_eq!(body["tool_choice"], json!("required"));
}

#[test]
fn provider_usage_reasoning_tokens_are_normalized_and_missing_fields_are_safe() {
    let cases = [
        (
            ApiProtocol::OpenAiCompatible,
            json!({
                "choices": [{"message": {"content": "ok"}}],
                "usage": {"completion_tokens": 12, "completion_tokens_details": {"reasoning_tokens": 7}}
            }),
        ),
        (
            ApiProtocol::OpenAiResponses,
            json!({
                "output_text": "ok",
                "usage": {"input_tokens": 3, "output_tokens": 12, "output_tokens_details": {"reasoning_tokens": 7}}
            }),
        ),
        (
            ApiProtocol::Anthropic,
            json!({
                "content": [{"type": "text", "text": "ok"}],
                "usage": {"input_tokens": 3, "output_tokens": 12, "thinking_tokens": 7}
            }),
        ),
    ];
    for (protocol, raw) in cases {
        let response = parse_model_response(&config(protocol), &raw).unwrap();
        assert_eq!(response.usage.reasoning_tokens, 7, "{protocol:?}");
        assert_eq!(response.usage.completion_tokens, 12, "{protocol:?}");
    }
    let response = parse_model_response(
        &config(ApiProtocol::OpenAiCompatible),
        &json!({"choices": [{"message": {"content": "ok"}}], "custom_usage": {"opaque": true}}),
    )
    .unwrap();
    assert_eq!(response.usage.reasoning_tokens, 0);
}

fn deepseek_config(catalog_id: &str, model_id: &str) -> ModelServiceConfig {
    let mut cfg = config(ApiProtocol::OpenAiCompatible);
    cfg.model = model_id.to_string();
    cfg.openai_compatible.catalog_id = Some(catalog_id.to_string());
    cfg.openai_compatible.stream = true;
    cfg
}

#[test]
fn deepseek_chat_sends_thinking_switch_and_effort() {
    // DeepSeek V4 Chat: the thinking object toggles the mode and
    // reasoning_effort (low/high/max) sets the strength. The unspecified
    // state falls back to the catalog default (thinking on, high); disabled
    // sends the explicit disabled form without an effort value.
    for (catalog_id, model_id) in [
        ("ds-flash", "deepseek-flash"),
        ("ds-v4-pro", "deepseek-v4-pro"),
    ] {
        let cfg = deepseek_config(catalog_id, model_id);
        let body = build_model_request_with_reasoning(&cfg, &[], StructuredOutputHint::None, false);
        assert_eq!(body["thinking"], json!({"type": "enabled"}));
        assert_eq!(body["reasoning_effort"], json!("high"));
        crate::model_catalog::validate_request(&cfg, &body).unwrap();

        let mut low = deepseek_config(catalog_id, model_id);
        low.openai_compatible.reasoning_effort = Some("low".into());
        let body = build_model_request_with_reasoning(&low, &[], StructuredOutputHint::None, false);
        assert_eq!(body["thinking"], json!({"type": "enabled"}));
        assert_eq!(body["reasoning_effort"], json!("low"));
        crate::model_catalog::validate_request(&low, &body).unwrap();

        let mut off = deepseek_config(catalog_id, model_id);
        off.openai_compatible.enable_thinking = Some(false);
        let body = build_model_request_with_reasoning(&off, &[], StructuredOutputHint::None, false);
        assert_eq!(body["thinking"], json!({"type": "disabled"}));
        assert!(body.get("reasoning_effort").is_none());
        crate::model_catalog::validate_request(&off, &body).unwrap();
    }
}

#[test]
fn error_table_follows_the_endpoint_vendor_selection() {
    // The endpoint's model-vendor selection decides which error table answers:
    // an explicit vendor drives the business-code table, an explicit
    // "generic / undeclared" vendor keeps only the public status table even when
    // a catalog template is still bound, and legacy (version 0) endpoints keep
    // resolving the vendor through the admitted catalog.
    let _ = crate::model_catalog::ensure_loaded();
    let body = r#"{"error":{"code":"1113","message":"your balance is insufficient"}}"#;

    let mut selected = zhipu_config("5.3");
    selected.openai_compatible.requirements.version = 1;
    selected.openai_compatible.requirements.provider = Some("zhipu".to_string());
    let error = interpret_model_http_response(&selected, 429, body, "")
        .result
        .unwrap_err();
    assert_eq!(
        error,
        "model_http_429[billing,zhipu/1113]: your balance is insufficient"
    );

    let mut generic = zhipu_config("5.3");
    generic.openai_compatible.requirements.version = 1;
    let error = interpret_model_http_response(&generic, 429, body, "")
        .result
        .unwrap_err();
    assert_eq!(
        error,
        "model_http_429[rate_limited,1113]: your balance is insufficient"
    );

    let legacy = zhipu_config("5.3");
    let error = interpret_model_http_response(&legacy, 429, body, "")
        .result
        .unwrap_err();
    assert_eq!(
        error,
        "model_http_429[billing,zhipu/1113]: your balance is insufficient"
    );
}

#[test]
fn native_history_chars_follow_wire_arguments_and_parallel_results() {
    use crate::prompt_render::CharCounts;
    let mut request = native_request();
    request.rendered_prompt = "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n[BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nignored".into();
    let raw = r#"{ "key" : "汉" }"#;
    let calls = ["first", "second"].map(|id| NativeToolCall {
        id: id.into(),
        name: "demo".into(),
        assistant_continuation: None,
        raw_arguments: raw.into(),
        arguments: serde_json::from_str(raw).unwrap(),
    });
    let results = calls
        .iter()
        .map(|call| NativeToolResult {
            call_id: call.id.clone(),
            name: "not_a_wire_field".into(),
            content: "result\n🙂".into(),
            is_error: call.id == "second",
        })
        .collect();
    request.native_exchanges.push(NativeExchange {
        delta_id: "pd_1".into(),
        assistant_text: String::new(),
        calls: calls.into(),
        results,
    });
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses,
        ApiProtocol::Anthropic,
    ] {
        let args = if protocol == ApiProtocol::Anthropic {
            r#"{"key":"汉"}"#
        } else {
            raw
        };
        for narrative in ["", "checking 项目"] {
            request.native_exchanges[0].assistant_text = narrative.into();
            let body = prepare_model_interaction_http_request(&config(protocol), &request)
                .model_request
                .body;
            let expected = format!(
                "{narrative}firstdemo{args}seconddemo{args}firstresult\n🙂secondresult\n🙂"
            );
            assert_eq!(
                native_history_chars(protocol, &body),
                CharCounts::of(&expected),
                "{protocol:?}"
            );
        }
        // Inline history may contain tool-looking strings, but is measured by the delta pass.
        let inline = ModelInteractionRequest::inline(
            r#"<tool_result>{"role":"tool","content":"ignored"}</tool_result>"#,
        );
        let body = prepare_model_interaction_http_request(&config(protocol), &inline)
            .model_request
            .body;
        assert_eq!(native_history_chars(protocol, &body), CharCounts::default());
    }
}
