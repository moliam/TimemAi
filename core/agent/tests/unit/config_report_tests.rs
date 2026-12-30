use super::*;
use crate::ApiProtocol;

fn config() -> ModelServiceConfig {
    ModelServiceConfig {
        interaction: Default::default(),
        model: "qwen-plus".to_string(),
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
        api_key: "secret".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        timeout_secs: 120,
        max_llm_output_tokens: 10_000,
        max_llm_input_tokens: 100_000,
        api_protocol: ApiProtocol::OpenAiCompatible,
        response_protocol: crate::ResponseProtocolKind::Json,
        openai_compatible: crate::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

fn input() -> RuntimeConfigReportInput {
    RuntimeConfigReportInput {
        space: ".test_mem".to_string(),
        api_audit_path: "/tmp/timem/data/.test_mem/audit/api_audit.json".to_string(),
        action_audit_path: "/tmp/timem/data/.test_mem/audit/action_audit.json".to_string(),

        work_instruction_mode: WorkInstructionLoadMode::Silent,
    }
}

#[test]
fn config_report_is_ui_neutral_and_groups_effective_values() {
    let report = runtime_config_report(&config(), input());
    let debug = format!("{report:?}");
    for forbidden in ["\x1b[", "▶", "Add..."] {
        assert!(
            !debug.contains(forbidden),
            "core config report must stay UI-neutral and avoid terminal marker {forbidden:?}"
        );
    }
    use RuntimeConfigRowKind as Kind;
    use RuntimeConfigSection as Section;
    let mut sections = Vec::new();
    let mut rows = std::collections::BTreeMap::new();
    for item in &report.items {
        match item {
            RuntimeConfigReportItem::Section(section) => {
                assert!(!sections.contains(section), "duplicate section {section:?}");
                sections.push(*section);
            }
            RuntimeConfigReportItem::Row(row) => {
                let section = *sections.last().expect("row must belong to a section");
                assert!(
                    rows.insert(row.key.as_str(), (section, row)).is_none(),
                    "duplicate report key {:?}",
                    row.key
                );
            }
        }
    }
    let actual = rows
        .iter()
        .map(|(&key, &(section, row))| (key, (section, row.kind)))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        actual,
        std::collections::BTreeMap::from([
            ("TIMEM_MODEL", (Section::Model, Kind::Model)),
            ("TIMEM_API_PROTOCOL", (Section::Model, Kind::ApiProtocol)),
            (
                "TIMEM_RESPONSE_PROTOCOL",
                (Section::Model, Kind::ResponseProtocol)
            ),
            ("TIMEM_BASE_URL", (Section::Model, Kind::BaseUrl)),
            ("TIMEM_MAX_LLM_INPUT", (Section::Runtime, Kind::MaxLlmInput)),
            (
                "TIMEM_MAX_LLM_OUTPUT",
                (Section::Runtime, Kind::MaxLlmOutput)
            ),
            (
                "TIMEM_WORK_INSTRUCTIONS",
                (Section::Runtime, Kind::WorkInstructions)
            ),
            ("TIMEM_SPACE", (Section::Data, Kind::Space)),
            ("local_audit", (Section::Data, Kind::ApiAudit)),
            ("", (Section::Data, Kind::ActionAudit)),
        ])
    );
    assert_eq!(rows["TIMEM_MAX_LLM_INPUT"].1.value, "100000");
    assert_eq!(rows["TIMEM_WORK_INSTRUCTIONS"].1.value, "silent");
    assert_eq!(rows["TIMEM_RESPONSE_PROTOCOL"].1.value, "json");
}

#[test]
fn config_report_marks_model_and_base_url_overrides_as_not_default() {
    let mut known = config();
    known.model = "aws-claude-sonnet-4-6".to_string();
    known.base_url = "https://example.invalid/v1".to_string();
    let report = runtime_config_report(&known, input());
    assert!(report.items.iter().any(|item| matches!(
        item,
        RuntimeConfigReportItem::Row(row) if row.key == "TIMEM_MODEL" && row.not_default
    )));
    assert!(report.items.iter().any(|item| matches!(
        item,
        RuntimeConfigReportItem::Row(row) if row.key == "TIMEM_BASE_URL" && row.not_default
    )));
}
