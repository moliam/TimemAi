use super::*;
use crate::ApiProtocol;

fn test_config() -> ModelServiceConfig {
    ModelServiceConfig {
        interaction: Default::default(),
        api_protocol: ApiProtocol::OpenAiCompatible,
        api_key: "secret".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        model: "qwen-plus".to_string(),
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
        timeout_secs: 120,
        max_llm_output_tokens: 10_000,
        max_llm_input_tokens: 100_000,
        response_protocol: crate::ResponseProtocolKind::Json,
        openai_compatible: crate::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

#[test]
fn token_count_parser_accepts_suffixes_and_rejects_invalid_values() {
    assert_eq!(parse_token_count("10K"), Some(10_000));
    assert_eq!(parse_token_count("1.5M"), Some(1_500_000));
    assert_eq!(parse_token_count("512"), Some(512));
    assert_eq!(parse_token_count("0"), None);
    assert_eq!(parse_token_count("nan"), None);
}

#[test]
fn runtime_option_sources_follow_option_env_default_precedence() {
    let mut env = HashMap::new();
    env.insert(
        "TIMEM_CAPABILITIES_DIR".to_string(),
        "/env/capabilities".to_string(),
    );

    assert_eq!(
        capabilities_dir_from_sources(Some("/cli/capabilities"), &env).as_deref(),
        Some(std::path::Path::new("/cli/capabilities"))
    );
    assert_eq!(
        capabilities_dir_from_sources(None, &env).as_deref(),
        Some(std::path::Path::new("/env/capabilities"))
    );
}

#[test]
fn applies_model_token_and_work_instruction_updates() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Silent;
    let mut include_reasoning = false;

    assert_eq!(
        runtime_config_field_value(&config, work, false, RuntimeConfigField::MaxInput),
        "100000"
    );
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::MaxOutput,
            "20K"
        )
        .unwrap(),
        RuntimeConfigEffect::None
    );
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::MaxInput,
            "120K"
        )
        .unwrap(),
        RuntimeConfigEffect::MaxInputChanged(120_000)
    );
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::WorkInstructions,
            "off",
        )
        .unwrap(),
        RuntimeConfigEffect::WorkInstructionsChanged(WorkInstructionLoadMode::Off)
    );

    assert_eq!(config.max_llm_output_tokens, 20_000);
    assert_eq!(config.max_llm_input_tokens, 120_000);
    assert_eq!(work, WorkInstructionLoadMode::Off);
}

#[test]
fn config_menu_report_is_ui_neutral_command_data() {
    let config = test_config();
    let report = runtime_config_menu_report(&config, WorkInstructionLoadMode::Off, false);
    let debug = format!("{report:?}");
    for forbidden in ["\x1b[", "▶", "Add..."] {
        assert!(
            !debug.contains(forbidden),
            "core config menu report must stay UI-neutral and avoid terminal marker {forbidden:?}"
        );
    }
    let mut by_key = std::collections::BTreeMap::new();
    for item in &report.items {
        assert!(
            by_key.insert(item.key, item).is_none(),
            "duplicate menu key {}",
            item.key
        );
    }
    let actual = by_key
        .iter()
        .map(|(&key, item)| (key, item.field))
        .collect::<std::collections::BTreeMap<_, _>>();
    let expected = RUNTIME_CONFIG_FIELDS
        .into_iter()
        .map(|field| (field.label(), field))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(actual, expected);
    assert!(!by_key.contains_key("TIMEM_BASH_APPROVAL"));
    assert_eq!(by_key["TIMEM_MODEL"].value, "qwen-plus");
    assert_eq!(by_key["TIMEM_MAX_LLM_INPUT"].value, "100000");
    assert_eq!(by_key["TIMEM_WORK_INSTRUCTIONS"].value, "off");
}

#[test]
fn config_apply_report_is_ui_neutral_command_data() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Silent;
    let mut include_reasoning = false;
    let effect = apply_runtime_config_value(
        &mut config,
        &mut work,
        &mut include_reasoning,
        RuntimeConfigField::MaxInput,
        "120K",
    )
    .unwrap();
    let report =
        runtime_config_apply_report(&config, work, false, RuntimeConfigField::MaxInput, effect);

    assert_eq!(report.field, RuntimeConfigField::MaxInput);
    assert_eq!(report.key, "TIMEM_MAX_LLM_INPUT");
    assert_eq!(report.value, "120000");
    assert_eq!(report.effect, RuntimeConfigEffect::MaxInputChanged(120_000));
    assert_eq!(
        report.message(),
        RuntimeConfigApplyMessage {
            kind: RuntimeConfigApplyMessageKind::Updated,
            level: HostStatusLevel::Info,
            key: "TIMEM_MAX_LLM_INPUT",
            value: "120000".to_string(),
        }
    );

    let debug = format!("{report:?}");
    for forbidden in ["已更新", "配置无效", "\x1b[", "▶"] {
        assert!(
            !debug.contains(forbidden),
            "core config apply report must stay UI-neutral and avoid terminal marker {forbidden:?}"
        );
    }
}

#[test]
fn config_apply_errors_are_structured_and_ui_neutral() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Silent;
    let mut include_reasoning = false;

    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::ApiProtocol,
            "bad-protocol",
        ),
        Err(RuntimeConfigApplyError::InvalidApiProtocol)
    );
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::MaxInput,
            "not-a-number",
        ),
        Err(RuntimeConfigApplyError::InvalidTokenCount {
            field: RuntimeConfigField::MaxInput
        })
    );
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::WorkInstructions,
            "maybe",
        ),
        Err(RuntimeConfigApplyError::InvalidWorkInstructions)
    );

    let debug = format!(
        "{:?}",
        [
            RuntimeConfigApplyError::InvalidApiProtocol,
            RuntimeConfigApplyError::InvalidTokenCount {
                field: RuntimeConfigField::MaxOutput,
            },
            RuntimeConfigApplyError::InvalidWorkInstructions,
        ]
    );
    for forbidden in ["配置无效", "请输入", "只能", "不能为空", "\x1b["] {
        assert!(
            !debug.contains(forbidden),
            "core config errors must stay structured and UI-neutral: {debug}"
        );
    }
}

#[test]
fn api_protocol_update_changes_only_a_default_base_url() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Silent;
    let mut include_reasoning = false;

    apply_runtime_config_value(
        &mut config,
        &mut work,
        &mut include_reasoning,
        RuntimeConfigField::ApiProtocol,
        "anthropic",
    )
    .unwrap();
    assert_eq!(config.api_protocol, ApiProtocol::Anthropic);
    assert_eq!(config.base_url, "https://api.anthropic.com");

    apply_runtime_config_value(
        &mut config,
        &mut work,
        &mut include_reasoning,
        RuntimeConfigField::BaseUrl,
        "https://private.example/v1",
    )
    .unwrap();

    apply_runtime_config_value(
        &mut config,
        &mut work,
        &mut include_reasoning,
        RuntimeConfigField::ApiProtocol,
        "openai-responses",
    )
    .unwrap();
    assert_eq!(config.api_protocol, ApiProtocol::OpenAiResponses);
    assert_eq!(config.base_url, "https://private.example/v1");
}

#[test]
fn response_protocol_is_a_runtime_config_field() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Off;
    let mut include_reasoning = false;
    let effect = apply_runtime_config_value(
        &mut config,
        &mut work,
        &mut include_reasoning,
        RuntimeConfigField::ResponseProtocol,
        "json",
    )
    .unwrap();
    assert_eq!(effect, RuntimeConfigEffect::None);
    assert_eq!(config.response_protocol, crate::ResponseProtocolKind::Json);
    assert_eq!(
        RuntimeConfigField::ResponseProtocol.label(),
        "TIMEM_RESPONSE_PROTOCOL"
    );
}

#[test]
fn include_reasoning_field_parses_on_off_and_reports_labels() {
    let mut config = test_config();
    let mut work = WorkInstructionLoadMode::Silent;
    let mut include_reasoning = false;

    assert_eq!(
        RuntimeConfigField::IncludeReasoningInContext.label(),
        "TIMEM_INCLUDE_REASONING_IN_CONTEXT"
    );
    assert_eq!(
        runtime_config_field_value(
            &config,
            work,
            include_reasoning,
            RuntimeConfigField::IncludeReasoningInContext,
        ),
        "off"
    );

    for value in ["on", "true", "1", "enabled", " ON "] {
        let effect = apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::IncludeReasoningInContext,
            value,
        )
        .unwrap();
        assert_eq!(
            effect,
            RuntimeConfigEffect::IncludeReasoningInContextChanged(true),
            "value {value:?} must enable reasoning replay"
        );
        assert!(include_reasoning);
    }
    for value in ["off", "false", "0", "disabled", " OFF "] {
        let effect = apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::IncludeReasoningInContext,
            value,
        )
        .unwrap();
        assert_eq!(
            effect,
            RuntimeConfigEffect::IncludeReasoningInContextChanged(false),
            "value {value:?} must disable reasoning replay"
        );
        assert!(!include_reasoning);
    }
    assert_eq!(
        apply_runtime_config_value(
            &mut config,
            &mut work,
            &mut include_reasoning,
            RuntimeConfigField::IncludeReasoningInContext,
            "maybe",
        )
        .unwrap_err(),
        RuntimeConfigApplyError::InvalidIncludeReasoningInContext
    );
    assert_eq!(
        runtime_config_field_value(
            &config,
            work,
            include_reasoning,
            RuntimeConfigField::IncludeReasoningInContext,
        ),
        "off"
    );
}

#[test]
fn config_menu_report_exposes_the_include_reasoning_option() {
    let config = test_config();
    let report = runtime_config_menu_report(&config, WorkInstructionLoadMode::Silent, true);
    let item = report
        .items
        .iter()
        .find(|item| item.field == RuntimeConfigField::IncludeReasoningInContext)
        .expect("include reasoning option in menu");
    assert_eq!(item.key, "TIMEM_INCLUDE_REASONING_IN_CONTEXT");
    assert_eq!(item.value, "on");
}
