use super::*;
use crate::prompt_render::MANUAL_CONTEXT_COMPRESS_TRAILER;
use crate::{
    ApiProtocol, CoreProfile, CoreTopicEvent, LlmResponse, ModelServiceConfig, NativeExchange,
    NativeToolCall, NativeToolResult, OpenAiCompatibleOptions, ResponseProtocolKind, ToolCallMode,
    ToolDefinition, TurnUi, UsageStats, CORE_TOPIC_CONTEXT_COMPRESS,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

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
        openai_compatible: OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

fn responses_config() -> ModelServiceConfig {
    let mut config = config(ApiProtocol::OpenAiResponses);
    config.interaction.native_compaction.enabled = true;
    config
}

fn compaction_item(encrypted_len: usize) -> Value {
    serde_json::json!({
        "type": "compaction",
        "id": "cmp_1",
        "encrypted_content": "c".repeat(encrypted_len),
    })
}

fn exchange(delta_id: &str, call_id: &str, result: &str) -> NativeExchange {
    NativeExchange {
        delta_id: delta_id.to_string(),
        assistant_text: format!("work {call_id}"),
        calls: vec![NativeToolCall {
            assistant_continuation: None,
            id: call_id.to_string(),
            name: "demo".to_string(),
            arguments: serde_json::json!({"id": call_id}),
            raw_arguments: format!(r#"{{"id":"{call_id}"}}"#),
        }],
        results: vec![NativeToolResult {
            call_id: call_id.to_string(),
            name: "demo".to_string(),
            content: result.to_string(),
            is_error: false,
        }],
    }
}

fn windowed_prompt(middle: &str) -> String {
    format!(
        "[BEGIN SYSTEM PROMPT]\nSTATIC\n[END SYSTEM PROMPT]\n\
         [BEGIN DELTA delta_id: pd_1, time_ms: 1]\n\n## USER\nQ1\n\n\
         [BEGIN DELTA delta_id: pd_2, time_ms: 2]\n\n## USER\n{middle}\n\n\
         [BEGIN DELTA delta_id: pd_3, time_ms: 3]\n\n## USER\nQ3\n\n\n\n{MANUAL_CONTEXT_COMPRESS_TRAILER}"
    )
}

#[test]
fn compaction_request_is_the_visible_window_without_tools_ending_in_the_trigger() {
    let responses = responses_config();
    let mut request = ModelInteractionRequest::inline(windowed_prompt("Q2"));
    request.resolved_mode = ToolCallMode::Native;
    request.static_tool_count = 1;
    request.tools = vec![ToolDefinition {
        name: "demo".to_string(),
        description: "demo".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
    }];
    request.send_parallel_tool_calls = true;
    request.native_exchanges = vec![exchange("pd_1", "call_1", "R1")];
    let http = prepare_native_compaction_http_request(&responses, &request).unwrap();
    let body = http.model_request.body;
    let input = body["input"].as_array().expect("input array");
    assert_eq!(
        input.last(),
        Some(&serde_json::json!({"type": "compaction_trigger"}))
    );
    for key in ["tools", "tool_choice", "parallel_tool_calls"] {
        assert!(body.get(key).is_none(), "{key} must not ride a compaction");
    }
    assert_eq!(body["stream"], serde_json::Value::Bool(false));
    assert_eq!(body["store"], serde_json::Value::Bool(false));
    let text = body.to_string();
    assert!(text.contains("Q1") && text.contains("Q2"), "{text}");
    assert!(text.contains("call_1") && text.contains("R1"), "{text}");
    assert!(
        !text.contains("manually requests context compression"),
        "{text}"
    );

    let mut inline = ModelInteractionRequest::inline("plain window");
    inline.resolved_mode = ToolCallMode::Inline;
    let body = prepare_native_compaction_http_request(&responses, &inline)
        .unwrap()
        .model_request
        .body;
    assert_eq!(body["input"][0]["role"], "user");
    assert_eq!(
        body["input"].as_array().unwrap().last(),
        Some(&serde_json::json!({"type": "compaction_trigger"}))
    );

    let error =
        prepare_native_compaction_http_request(&config(ApiProtocol::OpenAiCompatible), &inline)
            .unwrap_err();
    assert_eq!(error, "native_compaction_requires_openai_responses");
}

#[test]
fn capability_probe_is_a_capped_minimal_request() {
    let body = prepare_native_compaction_probe_request(&responses_config())
        .unwrap()
        .model_request
        .body;
    let input = body["input"].as_array().expect("input array");
    assert_eq!(input.len(), 3);
    assert_eq!(
        input.last(),
        Some(&serde_json::json!({"type": "compaction_trigger"}))
    );
    assert_eq!(
        body["max_output_tokens"],
        NATIVE_COMPACTION_PROBE_MAX_OUTPUT_TOKENS
    );
    assert_eq!(body["stream"], serde_json::Value::Bool(false));
    assert_eq!(body["store"], serde_json::Value::Bool(false));
    for key in [
        "tools",
        "tool_choice",
        "parallel_tool_calls",
        "instructions",
    ] {
        assert!(body.get(key).is_none(), "{key}");
    }
    assert_eq!(
        prepare_native_compaction_probe_request(&config(ApiProtocol::Anthropic)).unwrap_err(),
        "native_compaction_requires_openai_responses"
    );
}

#[test]
fn only_a_real_compaction_item_counts_as_support() {
    let item = compaction_item(10);
    let ok = serde_json::json!({
        "status": "completed",
        "output": [{"type": "message", "content": []}, item.clone()],
        "usage": {"output_tokens": 77}
    });
    assert_eq!(
        interpret_native_compaction_response(200, &ok),
        Ok((item.clone(), 77))
    );
    // A gateway that ignores the trigger answers normally; that is not support.
    let answered = serde_json::json!({
        "status": "completed",
        "output": [{"type": "message", "content": [{"type": "output_text", "text": "Sure."}]}]
    });
    assert_eq!(
        interpret_native_compaction_response(200, &answered),
        Err(NativeCompactionFailure::Unsupported(
            "response_without_compaction_item".to_string()
        ))
    );
    let empty = serde_json::json!({"output": [{"type": "compaction", "encrypted_content": ""}]});
    assert_eq!(
        interpret_native_compaction_response(200, &empty),
        Err(NativeCompactionFailure::Unsupported(
            "response_without_compaction_item".to_string()
        ))
    );
    let incomplete = serde_json::json!({
        "status": "incomplete",
        "incomplete_details": {"reason": "max_output_tokens"},
        "output": [item]
    });
    assert_eq!(
        interpret_native_compaction_response(200, &incomplete),
        Err(NativeCompactionFailure::Unsupported(
            "response_incomplete:max_output_tokens".to_string()
        ))
    );
    for status in [400, 404, 405, 422] {
        let failure = interpret_native_compaction_response(
            status,
            &serde_json::json!({"error": {"message": "no such route"}}),
        )
        .unwrap_err();
        assert!(
            matches!(&failure, NativeCompactionFailure::Unsupported(reason) if reason.starts_with(&format!("http_{status}:no such route"))),
            "{failure:?}"
        );
    }
    for status in [429, 500, 503] {
        let failure =
            interpret_native_compaction_response(status, &serde_json::Value::Null).unwrap_err();
        assert!(
            matches!(&failure, NativeCompactionFailure::Transient(reason) if reason == &format!("http_{status}")),
            "{failure:?}"
        );
    }
}

#[test]
fn identity_follows_protocol_gateway_and_model() {
    let a = native_compaction_identity_parts(
        "openai-responses",
        "https://Api.Example.com/v1/",
        "gpt-x",
    );
    let b =
        native_compaction_identity_parts("openai-responses", "https://api.example.com/v1", "gpt-x");
    assert_eq!(a, b, "gateway normalization must not split identities");
    assert_ne!(
        a,
        native_compaction_identity_parts("openai-responses", "https://api.example.com/v1", "gpt-y")
    );
    assert_ne!(
        a,
        native_compaction_identity_parts(
            "openai-compatible",
            "https://api.example.com/v1",
            "gpt-x"
        )
    );
    let mut config = responses_config();
    config.base_url = "https://api.example.com/v1".to_string();
    config.model = "gpt-x".to_string();
    assert_eq!(native_compaction_identity(&config), a);
}

fn core_with_history(
    label: &str,
    covered_chars: usize,
) -> (crate::AgentCore, PathBuf, Vec<String>) {
    let root = std::env::temp_dir().join(crate::unique_id(label));
    let mut core = crate::AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    core.append_delta(vec![(
        "user_question".to_string(),
        format!("COVERED_QUESTION {}", "q".repeat(covered_chars)),
    )]);
    core.append_delta(vec![(
        "assistant_answer".to_string(),
        "COVERED_ANSWER".to_string(),
    )]);
    let delta_ids = core
        .deltas
        .iter()
        .map(|delta| delta.delta_id.clone())
        .collect();
    (core, root, delta_ids)
}

#[test]
fn native_compaction_folds_tool_only_deltas_but_keeps_residents_and_new_work() {
    let (mut core, root, _) = core_with_history("native_tool_only", 10);
    let config = responses_config();
    let identity = native_compaction_identity(&config);
    core.resolved_tool_call_mode = ToolCallMode::Native;
    core.refresh_resident_work("Session work file: /demo/Timem.md. You SHOULD update.");
    let wire = |core: &mut crate::AgentCore| {
        let prompt = core.build_model_request_prompt(&core.render_prompt());
        let request = core.model_interaction_request(prompt);
        prepare_model_interaction_http_request(&config, &request)
            .model_request
            .body["input"]
            .to_string()
    };
    core.update_session_mailbox_name(Some("id_test".into()));
    core.set_active_memo("RESIDENT_MEMO".into());
    core.last_tool_repo_hint_context = Some("RESIDENT_REPO".into());
    core.restart_notice_restate = Some("RESIDENT_RESTART".into());
    let old = core.append_native_interaction_delta(vec![]);
    core.native_exchanges
        .push(exchange(&old, "call_old", "OLD_OUTPUT"));
    assert!(wire(&mut core).contains("OLD_OUTPUT"));
    let report = core.record_native_compaction(&identity, compaction_item(100), 20);
    let new = core.append_native_interaction_delta(vec![]);
    core.native_exchanges
        .push(exchange(&new, "call_new", "NEW_OUTPUT"));
    let input = wire(&mut core);
    assert!(!input.contains("call_old") && !input.contains("OLD_OUTPUT"));
    assert!(!input.contains(&format!("id=\\\"{old}\\\"")));
    let prompt = core.render_prompt();
    let dynamic = crate::prompt_cache::split_prompt(&prompt).1;
    assert!(dynamic.contains("<RUNTIME>\n\nprompt context compressed"));
    assert!(!dynamic.contains("context_compression_summary"));
    assert!(!input.contains("prompt context compressed"));
    for marker in [
        "RESIDENT DELTA: runtime state",
        "RESIDENT_REPO",
        "RESIDENT_RESTART",
        "RESIDENT_MEMO",
        "id_test",
    ] {
        assert_eq!(input.matches(marker).count(), 1, "{marker}");
        assert!(!core
            .deltas
            .iter()
            .flat_map(|d| &d.slices)
            .any(|s| s.text.contains(marker)));
    }
    assert!(
        input.find("encrypted_content").unwrap()
            < input.find("RESIDENT DELTA: runtime state").unwrap()
    );
    assert!(input.find("RESIDENT DELTA: runtime state").unwrap() < input.find("call_new").unwrap());
    assert_eq!(report.estimated_native_after_tokens, 0);
    assert!(input.contains("NEW_OUTPUT") && input.contains("call_new"));
    assert_eq!(input.matches("encrypted_content").count(), 1);
    assert_eq!(input.matches("/demo/Timem.md").count(), 1);
    core.response_protocol = ResponseProtocolKind::Json;
    core.refresh_rendered_static_prompt();
    let dynamic = crate::prompt_cache::split_prompt(&core.render_prompt()).1;
    assert!(dynamic.contains("## RUNTIME\n\nprompt context compressed"));
    assert!(!dynamic.contains("## ASSISTANT (context compression summary)"));
    core.record_native_compaction(&identity, compaction_item(100), 20);
    let input = wire(&mut core);
    assert!(!input.contains("OLD_OUTPUT") && !input.contains("NEW_OUTPUT"));
    assert_eq!(input.matches("RESIDENT DELTA: runtime state").count(), 1);
    assert_eq!(input.matches("RESIDENT_MEMO").count(), 1);
    assert!(!input.contains("prompt context compressed"));
    assert!(core.sync_native_compaction_view("other"));
    let input = wire(&mut core);
    assert!(input.contains("OLD_OUTPUT") && input.contains("NEW_OUTPUT"));
    assert!(!input.contains("encrypted_content"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn long_native_coverage_remains_readable_across_snapshot_restore() {
    let (mut core, root, _) = core_with_history("native_long_coverage", 10);
    core.resolved_tool_call_mode = ToolCallMode::Native;
    let mut last = String::new();
    for _ in 0..1100 {
        last = core.append_native_interaction_delta(vec![]);
    }
    core.native_exchanges
        .push(exchange(&last, "last_call", "last_result"));
    core.record_native_compaction("endpoint", compaction_item(100), 20);
    core.import_dynamic_context(core.export_dynamic_context());
    let replay = core
        .native_compaction_replay()
        .expect("complete record header");
    assert!(replay.covered_delta_ids.contains(&last));
    assert_eq!(
        core.render_prompt()
            .matches("prompt context compressed")
            .count(),
        1
    );
    assert!(!core
        .render_prompt()
        .contains("RESIDENT DELTA: runtime state"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn stored_item_hides_covered_history_and_replays_only_for_its_identity() {
    let (mut core, root, delta_ids) = core_with_history("native_record", 20_000);
    // Larger than one prompt slice: the item must be reassembled for replay.
    let item = compaction_item(20_000);
    let report = core.record_native_compaction("ident-a", item.clone(), 321);
    assert!(
        report.estimated_after_tokens < report.estimated_before_tokens,
        "{} {}",
        report.estimated_before_tokens,
        report.estimated_after_tokens
    );
    assert!(core
        .native_compaction_covered_in_view()
        .into_iter()
        .eq(delta_ids.iter().cloned()));
    let replay = core
        .native_compaction_replay()
        .expect("visible record replays");
    assert_eq!(replay.identity, "ident-a");
    assert_eq!(replay.item, item);
    assert_eq!(
        replay.covered_delta_ids.into_iter().collect::<Vec<_>>(),
        delta_ids
    );

    let prompt = core.build_model_request_prompt(&core.render_prompt());
    assert!(prompt.contains(NATIVE_COMPACTION_MARKER), "{prompt}");
    assert!(!prompt.contains("COVERED_QUESTION") && !prompt.contains("COVERED_ANSWER"));
    assert!(!prompt.contains(&"c".repeat(64)), "item text never renders");

    // Another endpoint cannot read the item: history comes back, record hides.
    assert!(core.sync_native_compaction_view("ident-b"));
    assert!(core.native_compaction_covered_in_view().is_empty());
    assert!(core.native_compaction_replay().is_none());
    let prompt = core.build_model_request_prompt(&core.render_prompt());
    assert!(prompt.contains("COVERED_QUESTION") && prompt.contains("COVERED_ANSWER"));
    assert!(!prompt.contains(NATIVE_COMPACTION_MARKER));
    assert!(!core.sync_native_compaction_view("ident-b"), "idempotent");

    assert!(core.sync_native_compaction_view("ident-a"));
    assert!(core.native_compaction_replay().is_some());
    assert!(!core.sync_native_compaction_view("ident-a"));

    // A second compaction retires the first record: it must cover both the
    // new window and the history the first record hid, so a later identity
    // switch still restores everything.
    core.append_delta(vec![(
        "user_question".to_string(),
        "AFTER_FIRST_COMPACTION".to_string(),
    )]);
    core.record_native_compaction("ident-a", compaction_item(10), 50);
    let covered = core.native_compaction_covered_in_view();
    assert_eq!(covered.len(), 3, "{covered:?}");
    let prompt = core.build_model_request_prompt(&core.render_prompt());
    assert!(
        !prompt.contains("AFTER_FIRST_COMPACTION") && !prompt.contains("COVERED_QUESTION"),
        "{prompt}"
    );
    assert!(core.sync_native_compaction_view("ident-b"));
    let prompt = core.build_model_request_prompt(&core.render_prompt());
    assert!(
        prompt.contains("AFTER_FIRST_COMPACTION")
            && prompt.contains("COVERED_QUESTION")
            && prompt.contains("COVERED_ANSWER")
            && !prompt.contains(NATIVE_COMPACTION_MARKER),
        "{prompt}"
    );
    assert!(core.sync_native_compaction_view("ident-a"));
    assert!(!core
        .build_model_request_prompt(&core.render_prompt())
        .contains("COVERED_ANSWER"));
    let record_deltas = core
        .deltas
        .iter()
        .filter(|delta| {
            delta
                .slices
                .iter()
                .any(|slice| slice.prompt_type == NATIVE_COMPACTION_RECORD_PROMPT_TYPE)
        })
        .count();
    assert_eq!(record_deltas, 1, "exactly one live record");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn dropping_the_record_restores_the_history_it_covered() {
    let (mut core, root, delta_ids) = core_with_history("native_restore", 2_000);
    core.record_native_compaction("ident-a", compaction_item(10), 321);
    let record_delta_id = core
        .native_compaction_record()
        .map(|(delta, _)| delta.delta_id.clone())
        .expect("record");
    // The model-driven path may discard the record wholesale; the history
    // it hid must come back in the same shrink.
    core.apply_prompt_shrink(&[record_delta_id], &[]);
    assert!(core.native_compaction_covered_in_view().is_empty());
    assert!(core.native_compaction_replay().is_none());
    let prompt = core.render_prompt();
    assert!(
        prompt.contains("COVERED_QUESTION") && prompt.contains("COVERED_ANSWER"),
        "{prompt}"
    );
    assert!(!prompt.contains(NATIVE_COMPACTION_MARKER));
    assert_eq!(
        core.deltas.len(),
        delta_ids.len(),
        "only the record delta goes"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn responses_input_replays_the_item_in_place_and_skips_covered_exchanges() {
    let config = responses_config();
    let replay = NativeCompactionReplay {
        record_delta_id: "pd_2".to_string(),
        identity: native_compaction_identity(&config),
        covered_delta_ids: BTreeSet::from(["pd_1".to_string()]),
        item: compaction_item(10),
    };
    let mut request = ModelInteractionRequest::inline(windowed_prompt("RECORD"));
    request.resolved_mode = ToolCallMode::Native;
    request.native_exchanges = vec![
        exchange("pd_1", "call_covered", "RESULT_COVERED"),
        exchange("pd_3", "call_live", "RESULT_LIVE"),
    ];
    request.native_compaction_replays = vec![replay.clone()];
    let body = prepare_model_interaction_http_request(&config, &request)
        .model_request
        .body;
    let text = body.to_string();
    assert!(
        text.contains("\"type\":\"compaction\"") && text.contains("encrypted_content"),
        "{text}"
    );
    assert!(
        !text.contains("delta_id: pd_1") && !text.contains("call_covered"),
        "{text}"
    );
    assert!(!text.contains("Q1") && !text.contains("RECORD"), "{text}");
    assert!(
        text.contains("Q3") && text.contains("call_live") && text.contains("RESULT_LIVE"),
        "{text}"
    );
    // Only the live exchange contributes to Session Insights, never the
    // checkpoint bytes or the covered exchange still present in the store.
    assert_eq!(
        crate::model_api::native_history_chars(config.api_protocol, &body),
        crate::prompt_render::CharCounts::of(
            r#"work call_livecall_livedemo{"id":"call_live"}call_liveRESULT_LIVE"#,
        ),
    );
    let item_at = text.find("encrypted_content").unwrap();
    let live_at = text.find("call_live").unwrap();
    assert!(item_at < live_at, "item keeps the record's position");

    // A foreign identity (protocol guard of its own) must not see the item.
    request.native_compaction_replays = vec![NativeCompactionReplay {
        identity: "other".to_string(),
        ..replay
    }];
    let text = prepare_model_interaction_http_request(&config, &request)
        .model_request
        .body
        .to_string();
    assert!(!text.contains("encrypted_content"), "{text}");
    assert!(
        text.contains("Q1") && text.contains("RECORD") && text.contains("call_covered"),
        "{text}"
    );
}

// --- Turn runtime: strategy selection, fallback and remembered endpoints ---

struct NativeClient {
    responses: VecDeque<Result<LlmResponse, String>>,
    prompts: Vec<String>,
    native_results: VecDeque<Result<(Value, u32), NativeCompactionFailure>>,
    native_calls: usize,
    native_bodies: Vec<Value>,
    /// When set, native_compact raises the shared user-cancel flag before
    /// the transport gets to poll its predicate, modelling a stop that
    /// lands while the compaction request is in flight.
    raise_cancel_in_native: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    cancel_poll_results: Vec<bool>,
}

impl crate::ModelClient for NativeClient {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.push(prompt.to_string());
        self.responses
            .pop_front()
            .unwrap_or_else(|| Err("unexpected_extra_model_call".to_string()))
    }

    fn native_compact(
        &mut self,
        _config: &ModelServiceConfig,
        http_request: &crate::PreparedModelHttpRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<(Value, u32), NativeCompactionFailure> {
        self.native_calls += 1;
        self.native_bodies
            .push(http_request.model_request.body.clone());
        if let Some(flag) = &self.raise_cancel_in_native {
            // The real transport checks should_cancel on an interval while
            // waiting for the body. Raise the flag first so the very next
            // poll observes it, as it would for a user pressing stop now.
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let observed = _should_cancel();
        self.cancel_poll_results.push(observed);
        self.native_results
            .pop_front()
            .unwrap_or_else(|| Err(NativeCompactionFailure::Transient("no_result".to_string())))
    }
}

#[derive(Default)]
struct ManualCompactUi {
    requested: bool,
    /// Shared with a test client so a cancel can be raised from inside an
    /// in-flight compaction request, exactly like the Host's
    /// `cancel_requested` flag set by the user's stop.
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    topics: Vec<CoreTopicEvent>,
    observations: Vec<(String, Option<NativeCompactionObservation>)>,
}

impl TurnUi for ManualCompactUi {
    fn is_cancel_requested(&mut self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn take_cancel_request(&mut self) -> bool {
        self.cancel.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    fn take_manual_context_compress_request(&mut self) -> bool {
        std::mem::take(&mut self.requested)
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.topics.extend_from_slice(events);
    }
    fn on_persisted_native_compaction_observation(
        &mut self,
        endpoint_id: &str,
        observation: Option<&NativeCompactionObservation>,
    ) {
        self.observations
            .push((endpoint_id.to_string(), observation.cloned()));
    }
}

fn llm(content: &str, prompt_tokens: u32) -> LlmResponse {
    LlmResponse {
        tool_calls: Vec::new(),
        content: content.to_string(),
        model_name: "test-model".to_string(),
        usage: UsageStats {
            llm_calls: 1,
            prompt_tokens,
            completion_tokens: 10,
            total_tokens: prompt_tokens + 10,
            ..UsageStats::zero()
        },
        truncated: false,
    }
}

const COMPACT: &str = r#"{"working_still_action":{"context_compress":{"summary":"compact summary","keywords":"keywords"}}}"#;
const FINAL: &str = r#"{"status":"ALL_FINISHED","final_answer":"done after compaction"}"#;

fn compaction_topics(ui: &ManualCompactUi) -> Vec<&CoreTopicEvent> {
    ui.topics
        .iter()
        .filter(|event| event.topic.name == CORE_TOPIC_CONTEXT_COMPRESS)
        .collect()
}

fn run_manual_compact_turn(
    native_results: Vec<Result<(Value, u32), NativeCompactionFailure>>,
    responses: Vec<&str>,
) -> (
    crate::TurnOutcome,
    ModelServiceConfig,
    NativeClient,
    ManualCompactUi,
    PathBuf,
) {
    let root = std::env::temp_dir().join(crate::unique_id("native_turn"));
    let audit = root.join("audit.json");
    std::fs::create_dir_all(&root).unwrap();
    let mut core = crate::AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.append_delta(vec![(
        "user_question".to_string(),
        format!("COVERED_QUESTION {}", "q".repeat(20_000)),
    )]);
    let mut config = responses_config();
    config.interaction.model_endpoint_id = Some("endpoint-1".to_string());
    let mut client = NativeClient {
        responses: responses
            .iter()
            .map(|content| Ok(llm(content, 1_000)))
            .collect(),
        prompts: Vec::new(),
        native_results: native_results.into(),
        native_calls: 0,
        native_bodies: Vec::new(),
        raise_cancel_in_native: None,
        cancel_poll_results: Vec::new(),
    };
    let mut ui = ManualCompactUi {
        requested: true,
        ..Default::default()
    };
    let outcome = crate::run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        crate::TurnInput {
            input: "",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut client,
    );
    (outcome, config, client, ui, root)
}

#[test]
fn provider_compaction_replaces_the_model_driven_request() {
    let (outcome, config, client, ui, root) =
        run_manual_compact_turn(vec![Ok((compaction_item(10), 321))], vec![FINAL]);
    assert_eq!(outcome.text, "done after compaction");
    assert_eq!(client.native_calls, 1);
    assert_eq!(client.prompts.len(), 1, "no model-driven compress request");
    let prompt = &client.prompts[0];
    assert!(prompt.contains(NATIVE_COMPACTION_MARKER), "{prompt}");
    assert!(!prompt.contains("COVERED_QUESTION"), "{prompt}");
    assert!(
        !prompt.contains("manually requests context compression"),
        "{prompt}"
    );
    // The compaction request saw the window the model would have seen.
    let native_text = client.native_bodies[0].to_string();
    assert!(native_text.contains("COVERED_QUESTION"), "{native_text}");
    let topics = compaction_topics(&ui);
    assert!(
        topics
            .iter()
            .any(|event| event.payload["phase"] == "completed"),
        "{topics:?}"
    );
    assert!(
        !topics
            .iter()
            .any(|event| event.payload["phase"] == "provider_fallback"),
        "{topics:?}"
    );
    assert!(config.interaction.native_compaction.observation.is_none());
    assert!(ui.observations.is_empty(), "{:?}", ui.observations);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unavailable_provider_falls_back_once_and_is_remembered() {
    let (outcome, config, client, ui, root) = run_manual_compact_turn(
        vec![Err(NativeCompactionFailure::Unsupported(
            "http_404".to_string(),
        ))],
        vec![COMPACT, FINAL],
    );
    assert_eq!(outcome.text, "done after compaction");
    assert_eq!(client.native_calls, 1);
    assert_eq!(client.prompts.len(), 2, "fallback in the same round");
    assert!(client.prompts[0].contains("manually requests context compression"));
    assert!(client.prompts[1].contains("compact summary"));
    let topics = compaction_topics(&ui);
    let fallback = topics
        .iter()
        .find(|event| event.payload["phase"] == "provider_fallback")
        .expect("fallback notice");
    assert_eq!(fallback.payload["reason"], "http_404");
    let observation = config
        .interaction
        .native_compaction
        .observation
        .as_ref()
        .expect("remembered");
    assert!(!observation.supported);
    assert_eq!(observation.reason, "http_404");
    assert_eq!(observation.identity, native_compaction_identity(&config));
    assert_eq!(ui.observations.len(), 1);
    assert_eq!(ui.observations[0].0, "endpoint-1");
    assert_eq!(ui.observations[0].1.as_ref(), Some(observation));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_during_provider_compaction_ends_the_turn_instead_of_falling_back() {
    // The transport polls the cancel predicate while the compaction request is
    // in flight. The user presses stop mid-request: the next poll observes it
    // and the transport aborts. Before the fix that single poll consumed the
    // flag, the abort looked like a compaction failure, the turn fell back to
    // the model-driven path and kept running for the rest of the session.
    let root = std::env::temp_dir().join(crate::unique_id("native_turn_cancel"));
    let audit = root.join("audit.json");
    std::fs::create_dir_all(&root).unwrap();
    let mut core = crate::AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    core.append_delta(vec![(
        "user_question".to_string(),
        format!("COVERED_QUESTION {}", "q".repeat(20_000)),
    )]);
    let mut config = responses_config();
    config.interaction.model_endpoint_id = Some("endpoint-1".to_string());
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut client = NativeClient {
        responses: VecDeque::from([Ok(llm(FINAL, 1_000))]),
        prompts: Vec::new(),
        native_results: VecDeque::from([Err(NativeCompactionFailure::Transient(
            "cancelled_by_user".to_string(),
        ))]),
        native_calls: 0,
        native_bodies: Vec::new(),
        raise_cancel_in_native: Some(std::sync::Arc::clone(&cancel)),
        cancel_poll_results: Vec::new(),
    };
    let mut ui = ManualCompactUi {
        requested: true,
        cancel: std::sync::Arc::clone(&cancel),
        ..Default::default()
    };
    let outcome = crate::run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        crate::TurnInput {
            input: "",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut client,
    );
    assert_eq!(
        client.native_calls, 1,
        "compaction must have been attempted"
    );
    assert_eq!(
        client.cancel_poll_results,
        vec![true],
        "the transport poll must observe the cancel without consuming it"
    );
    assert_eq!(
        outcome.stop_reason,
        Some(crate::TurnStopReason::CancelledByUser),
        "a cancel during provider compaction must end the turn: {outcome:?}"
    );
    assert!(outcome.text.is_empty());
    assert!(
        client.prompts.is_empty(),
        "no model request may follow a cancelled compaction: {} prompts",
        client.prompts.len()
    );
    assert!(
        !compaction_topics(&ui)
            .iter()
            .any(|event| event.payload["phase"] == "provider_fallback"),
        "a user cancel is not a compaction failure"
    );
    assert!(
        !cancel.load(std::sync::atomic::Ordering::SeqCst),
        "the loop boundary consumed the cancel; no stale flag leaks into the next turn"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn transient_failure_falls_back_without_remembering() {
    let (outcome, config, client, ui, root) = run_manual_compact_turn(
        vec![Err(NativeCompactionFailure::Transient(
            "http_503".to_string(),
        ))],
        vec![COMPACT, FINAL],
    );
    assert_eq!(outcome.text, "done after compaction");
    assert_eq!(client.prompts.len(), 2);
    let topics = compaction_topics(&ui);
    assert!(
        topics
            .iter()
            .any(|event| event.payload["phase"] == "provider_fallback"
                && event.payload["reason"] == "http_503"),
        "{topics:?}"
    );
    assert!(config.interaction.native_compaction.observation.is_none());
    assert!(ui.observations.is_empty(), "{:?}", ui.observations);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn remembered_unsupported_endpoint_or_disabled_preference_skips_the_attempt() {
    for (observation, enabled) in [
        (
            Some(NativeCompactionObservation {
                identity: native_compaction_identity(&responses_config()),
                supported: false,
                reason: "http_404".to_string(),
            }),
            true,
        ),
        (None, false),
    ] {
        let (outcome, _config, client, ui, root) =
            run_manual_compact_turn_with(observation, enabled, vec![COMPACT, FINAL]);
        assert_eq!(outcome.text, "done after compaction");
        assert_eq!(client.native_calls, 0, "must not ask the endpoint again");
        assert_eq!(client.prompts.len(), 2);
        assert!(client.prompts[0].contains("manually requests context compression"));
        assert!(compaction_topics(&ui)
            .iter()
            .all(|event| event.payload["phase"] != "provider_fallback"));
        let _ = std::fs::remove_dir_all(root);
    }
    // An observation for another identity does not suppress the attempt.
    let (outcome, config, client, ui, root) = run_manual_compact_turn_with(
        Some(NativeCompactionObservation {
            identity: "openai-responses|other.example|gpt-x".to_string(),
            supported: false,
            reason: "http_404".to_string(),
        }),
        true,
        vec![FINAL],
    );
    assert_eq!(outcome.text, "done after compaction");
    assert_eq!(client.native_calls, 1);
    assert_eq!(client.prompts.len(), 1);
    assert!(client.prompts[0].contains(NATIVE_COMPACTION_MARKER));
    // A success proves the endpoint compacts; the stale negative note goes
    // so the UI offers the option without waiting for another probe.
    assert!(config.interaction.native_compaction.observation.is_none());
    assert_eq!(ui.observations.len(), 1);
    assert_eq!(ui.observations[0], ("endpoint-1".to_string(), None));
    let _ = std::fs::remove_dir_all(root);
}

fn run_manual_compact_turn_with(
    observation: Option<NativeCompactionObservation>,
    enabled: bool,
    responses: Vec<&str>,
) -> (
    crate::TurnOutcome,
    ModelServiceConfig,
    NativeClient,
    ManualCompactUi,
    PathBuf,
) {
    let root = std::env::temp_dir().join(crate::unique_id("native_turn_gated"));
    let audit = root.join("audit.json");
    std::fs::create_dir_all(&root).unwrap();
    let mut core = crate::AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    core.set_capability_registry(crate::CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core.append_delta(vec![(
        "user_question".to_string(),
        "COVERED_QUESTION".to_string(),
    )]);
    let mut config = responses_config();
    config.interaction.model_endpoint_id = Some("endpoint-1".to_string());
    config.interaction.native_compaction.enabled = enabled;
    config.interaction.native_compaction.observation = observation;
    let mut client = NativeClient {
        responses: responses
            .iter()
            .map(|content| Ok(llm(content, 1_000)))
            .collect(),
        prompts: Vec::new(),
        native_results: VecDeque::from([Ok((compaction_item(10), 321))]),
        native_calls: 0,
        native_bodies: Vec::new(),
        raise_cancel_in_native: None,
        cancel_poll_results: Vec::new(),
    };
    let mut ui = ManualCompactUi {
        requested: true,
        ..Default::default()
    };
    let outcome = crate::run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        crate::TurnInput {
            input: "",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut client,
    );
    (outcome, config, client, ui, root)
}
