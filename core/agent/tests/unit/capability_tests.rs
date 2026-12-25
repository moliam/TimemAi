use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn complete_test_registry_loads_manifest_tools() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    assert!(registry.contains_tool("memmgr"));
    assert!(registry.contains_tool("capmgr"));
    assert!(registry.contains_tool("readfile"));
    assert!(registry.contains_tool("run_bash"));
    assert!(!registry.contains_tool("shell_job_status"));
    assert!(registry.contains_tool("self_tool"));
    assert!(!registry.contains_tool("tool_job_status"));
    assert!(!registry.contains_tool("query_memory"));
}

#[test]
fn platform_profiles_select_only_the_matching_local_command_tool() {
    let unix = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::unix_with_local_command_execution(),
    );
    assert!(unix.contains_tool("run_bash"));
    assert!(!unix.contains_tool("run_powershell"));
    assert_eq!(unix.binding_name("run_bash"), Some("run_bash"));

    let windows = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::windows_with_local_command_execution(),
    );
    assert!(!windows.contains_tool("run_bash"));
    assert!(windows.contains_tool("run_powershell"));
    assert_eq!(
        windows.binding_name("run_powershell"),
        Some("run_powershell")
    );
}

#[test]
fn windows_local_command_catalog_is_powershell_specific() {
    let registry = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::windows_with_local_command_execution(),
    );
    let rendered = registry.render_tool_catalog_markdown();
    let section = rendered
        .split("#### `run_powershell`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("run_powershell catalog section");

    assert!(section.contains("PowerShell"), "{section}");
    assert!(!section.contains("\"repeat\":"), "{section}");
    assert!(!section.contains("\"until\":"), "{section}");
    for unix_only_text in [
        "run_bash",
        "Bash",
        "set -euo pipefail",
        "test -f",
        "/bin/bash",
    ] {
        assert!(
            !rendered.contains(unix_only_text),
            "{unix_only_text}: {rendered}"
        );
    }
    assert!(!section.contains(RUN_POWERSHELL_HOST_ENVIRONMENT_PLACEHOLDER));
    assert!(!rendered.contains("#### `run_bash`"), "{rendered}");
}

#[test]
fn host_profile_filters_local_command_capabilities() {
    let registry = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::without_local_command_execution(),
    );

    assert!(registry.contains_tool("memmgr"));
    assert!(registry.contains_tool("capmgr"));
    assert!(registry.contains_tool("readfile"));
    assert!(registry.contains_tool("self_tool"));
    assert!(!registry.contains_tool("run_bash"));
    assert!(!registry.contains_tool("shell_job_status"));
    assert!(!registry.contains_tool("tool_job_status"));
    assert_eq!(registry.binding_name("run_bash"), None);
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([("cmd", Value::String("pwd".to_string()))])
        )
        .unwrap_err()
        .contains("unsupported_action:run_bash"));

    let rendered = registry.render_tool_catalog_markdown();
    assert!(!rendered.contains("#### `run_bash`"));
    assert!(!rendered.contains("#### `shell_job_status`"));
    assert!(!rendered.contains("#### `tool_job_status`"));
}

#[test]
fn host_profile_can_enable_local_command_capabilities_without_shell_ui() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    assert!(registry.contains_tool("run_bash"));
    assert!(registry.contains_tool("readfile"));
    assert!(!registry.contains_tool("shell_job_status"));
    assert!(!registry.contains_tool("tool_job_status"));
    assert_eq!(registry.binding_name("run_bash"), Some("run_bash"));
}

#[test]
fn host_profile_without_bash_keeps_native_commands_but_filters_run_bash() {
    let profile = CapabilityHostProfile::with_local_command_execution_without_bash();
    let registry = CapabilityRegistry::builtin_for_host(profile);

    assert!(profile.local_command_execution);
    assert!(!profile.bash_execution);
    assert!(!registry.contains_tool("run_bash"));
    assert!(registry.contains_tool("readfile"));
}

#[test]
fn run_bash_host_environment_placeholder_is_replaced() {
    let description =
        "`run_bash` runs locally ({{RUN_BASH_HOST_ENVIRONMENT}}) and returns evidence.";

    let rendered =
        replace_run_bash_host_environment(description, "OS: ExampleOS 1.2; Bash: 5.2.0-release");

    assert_eq!(
        rendered,
        "`run_bash` runs locally (OS: ExampleOS 1.2; Bash: 5.2.0-release) and returns evidence."
    );
    assert!(!rendered.contains(RUN_BASH_HOST_ENVIRONMENT_PLACEHOLDER));
}

#[cfg(unix)]
#[test]
fn builtin_run_bash_description_includes_dynamic_os_and_bash_versions() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let rendered = registry.render_tool_catalog_markdown();
    let run_bash = rendered
        .split("#### `run_bash`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("run_bash catalog section");

    let os_version = crate::os::version().expect("local OS version should be detectable");
    let bash_version = crate::os::bash_version().expect("/bin/bash version should be detectable");
    let expected_environment = format!("(OS: {os_version}; Bash: {bash_version})");

    assert!(run_bash.contains(&expected_environment), "{run_bash}");
    assert!(!run_bash.contains("(OS: unknown"), "{run_bash}");
    assert!(!run_bash.contains("; Bash: unknown"), "{run_bash}");
    assert!(
        !run_bash.contains(RUN_BASH_HOST_ENVIRONMENT_PLACEHOLDER),
        "{run_bash}"
    );
}

#[test]
fn toolgen_absolute_path_examples_render_for_each_platform_without_schema_lock_in() {
    let unix = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::unix_with_local_command_execution(),
    );
    let unix_catalog = unix.render_tool_catalog_markdown();
    let unix_toolgen = unix_catalog
        .split("#### `toolgen`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("Unix toolgen section");
    assert!(unix_toolgen.contains("/tmp/timem/session/toolrepo/.drafts/draft_123"));
    assert!(!unix_toolgen.contains("C:\\Timem"));
    assert!(!unix_toolgen.contains("{{PLATFORM_"));

    let windows = CapabilityRegistry::builtin_for_host(
        CapabilityHostProfile::windows_with_local_command_execution(),
    );
    let windows_catalog = windows.render_tool_catalog_markdown();
    let windows_toolgen = windows_catalog
        .split("#### `toolgen`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("Windows toolgen section");
    assert!(
        windows_toolgen.contains(r"C:\\Timem\\session\\toolrepo\\.drafts\\draft_123"),
        "{windows_toolgen}"
    );
    assert!(!windows_toolgen.contains("/tmp/timem"));
    assert!(!windows_toolgen.contains("{{PLATFORM_"));

    let schema = windows
        .tool_input_property_schema("toolgen", "draft_path")
        .expect("draft_path schema");
    assert!(schema.get("pattern").is_none(), "{schema}");
}

#[test]
fn registry_renders_prompt_tool_catalog_from_manifests() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let rendered = registry.render_tool_catalog_markdown();

    assert!(rendered.contains("#### `memmgr`"));
    assert!(!rendered.contains("#### `capmgr`"));
    assert!(rendered.contains("#### `readfile`"));
    assert!(rendered.contains("#### `run_bash`"));
    assert!(!rendered.contains("#### `shell_job_status`"));
    assert!(!rendered.contains("#### `tool_job_status`"));
    assert!(rendered.contains("#### `self_tool`"));
    let run_bash_section = rendered
        .split("#### `run_bash`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("run_bash catalog section");
    assert!(
        run_bash_section.contains("`timeout_ms`:"),
        "{run_bash_section}"
    );
    assert!(
        !run_bash_section.contains("\"repeat\":"),
        "{run_bash_section}"
    );
    assert!(
        !run_bash_section.contains("\"until\":"),
        "{run_bash_section}"
    );
    assert!(
        !run_bash_section.contains("`repeat`:"),
        "{run_bash_section}"
    );
    assert!(
        !run_bash_section.contains("interval_ms"),
        "{run_bash_section}"
    );
    assert!(!rendered.contains("loop_cmd"));
    assert!(!rendered.contains("loop_timeout_ms"));
    assert!(!rendered.contains("once_timeout_ms"));
    assert!(run_bash_section.contains("Use loops, waits and sleeps smartly"));
    assert!(rendered.contains("**Synopsis**"));
    assert!(rendered.contains("**Options**"));
    assert!(rendered.contains("Search and save durable user facts"));
    assert!(rendered.contains("Read a bounded range from a normal text file"));
    assert!(!rendered.contains("Byte numbers address the original"));
    assert!(!rendered.contains("macOS and Linux"));
    assert!(rendered.contains("Prefer it over inferring runtime identity"));
    assert!(rendered.contains("space_dir, memory_dir, sessions_dir"));
    assert!(rendered.contains("type=params reports pid, model"));
    assert!(rendered.contains("Use cwd without new_path"));
    assert!(rendered.contains("Allowed: `path`, `cwd`, `params`"));
    assert!(rendered.contains("`new_path`:"));
    assert!(rendered.contains("type=cwd"));
    assert!(!rendered.contains("reminder_tips_file"));
    assert!(!rendered.contains("max_llm_input_tokens"));
    assert!(rendered.contains("Conditional:"));
    assert!(rendered.contains("Use sql for durable reads"));
    assert!(!rendered.contains("durable: query|schema"));
    assert!(!rendered.contains("empty is allowed for durable/raw_chat/scratch recent listing"));
    assert!(!rendered.contains("type=context"));
    assert!(!rendered.contains("context_offload"));
    assert!(!rendered.contains("when `` is"));
    assert!(!rendered.contains("**Result**"));
    assert!(rendered.contains("If args do not match this tool spec"));
    assert!(!rendered.contains("```"));
    assert!(!rendered.contains("**Example action**"));
    assert!(!rendered.contains("read_back_command"));
    assert!(!rendered.contains("large_readback"));
    assert!(!rendered.contains("check_timeout_ms"));
    assert!(rendered.contains("`background`:"));
    assert!(rendered.contains("standard structured result with lifecycle"));
    assert!(rendered.contains("`status`, `exit_code`, and stdout/stderr"));
    assert!(rendered.contains("Background returns"));
    assert!(rendered.contains("Timeout command won't be killed automatically"));
    assert!(rendered.contains("`timeout_ms` is only how long Timem waits"));
    assert!(rendered.contains("It is not a kill deadline"));
    assert!(rendered.contains("provide cmd (or its alias `command`); timeout_ms,"));
    assert!(rendered.contains("`op`:"));
    assert!(rendered.contains("`kind`:"));
    assert!(rendered.contains("`id`:"));
    assert!(!rendered.contains("`inspect`"));
    assert!(rendered.contains("memory_conflict"));
    assert!(!rendered.contains("\"output\": {"));
    assert!(!rendered.contains("\"description\""));
    assert!(!rendered.contains("Background job id when background=true."));
}

#[test]
fn description_only_contract_preserves_result_semantics_and_fails_closed() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let rendered = registry.render_tool_catalog_markdown();
    // Migrated result semantics live in description now.
    assert!(rendered.contains("does not reinsert a verbose action result"));
    assert!(rendered.contains("scratch_id for later memmgr scratch read"));
    assert!(rendered.contains("memory_conflict means the durable row version changed"));
    assert!(rendered.contains("read the row again with durable sql"));
    assert!(rendered.contains("won't be killed automatically"));
    // No tool catalog Usage/Result sections under the new contract.
    assert!(!rendered.contains("**Usage**"));
    assert!(!rendered.contains("**Result**"));
    // Removed manifest prompt fields fail closed instead of being ignored.
    let err = super::parse_tool_manifest(
        "kind: tool\nid: legacy_field\nbinding_type: builtin\nbinding_name: readfile\nsummary: s\ndescription: |\n  d\nprompt_synopsis: |\n  {\"legacy_field\":{}}\ninput_properties:\n  path: string\nrequired:\n  - path\nexample_json: |\n  {\"legacy_field\":{\"path\":\"x\"}}\n",
    )
    .unwrap_err();
    assert!(err.contains("removed_prompt_field"), "{err}");
}

#[test]
fn readfile_advertises_session_artifact_access_without_a_drawing_skill() {
    let registry = CapabilityRegistry::builtin();
    let readfile = registry
        .native_tool_definitions()
        .into_iter()
        .find(|tool| tool.name == "readfile")
        .unwrap();
    let check = |description: &str| {
        assert!(description.contains("timem://artifacts/"));
        assert!(description.contains("runtime_metadata.artifact"));
    };
    check(&readfile.description);
    for protocol in ["JSON", "XML", "Markdown"] {
        let catalog = registry.render_tool_catalog_markdown_for_protocol(protocol);
        let (_, section) = catalog.split_once("#### `readfile`").unwrap();
        check(section.split("\n#### `").next().unwrap());
    }
}

#[test]
fn readfile_synopsis_is_rendered_in_the_active_response_protocol() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    let json = registry.render_tool_catalog_markdown_for_protocol("JSON");
    let markdown = registry.render_tool_catalog_markdown_for_protocol("Markdown");
    let xml = registry.render_tool_catalog_markdown_for_protocol("XML");

    let json_action =
        r#"{"readfile":{"path":"src/main.rs","starter":{"line_nr":20},"ender":{"line_nr":80}}}"#;
    assert!(json.contains(json_action), "{json}");
    assert!(markdown.contains(json_action), "{markdown}");
    assert!(xml.contains("<readfile><path>src/main.rs</path><starter><line_nr>20</line_nr></starter><ender><line_nr>80</line_nr></ender></readfile>"), "{xml}");
    assert!(
        !json.contains("It is supported on macOS and Linux."),
        "{json}"
    );
    assert!(
        !json.contains("`path` is required. `encoding` defaults to UTF-8"),
        "{json}"
    );
    let readfile_catalog = json
        .split("#### `readfile`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("readfile catalog section");
    assert!(
        !readfile_catalog.contains("**Result**"),
        "{readfile_catalog}"
    );
    assert!(
        readfile_catalog.contains("If args do not match this tool spec"),
        "{readfile_catalog}"
    );
    assert!(
        readfile_catalog.contains("If args do not match this tool spec"),
        "{readfile_catalog}"
    );
    assert!(
        !readfile_catalog.contains("max_bytes"),
        "{readfile_catalog}"
    );
    assert!(
        xml.contains(
            "<run_bash><cmd>sed -i 's/3.0/3.1/' /tmp/demo/version.txt &amp;&amp; rm /tmp/demo/config.old</cmd><edit><item>/tmp/demo/version.txt</item><item>/tmp/demo/config.old</item></edit><background>true</background></run_bash>"
        ),
        "{xml}"
    );
    assert!(!xml.contains("<repeat>"), "{xml}");
    assert!(!xml.contains("<until>"), "{xml}");
    assert!(
        xml.contains("<self_tool><type>path</type></self_tool>"),
        "{xml}"
    );
    assert!(!xml.contains(json_action), "{xml}");
    assert!(!xml.contains("run_bash cmd=<shell_command>"), "{xml}");
}

#[test]
fn tool_catalog_is_injected_for_the_active_protocol() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    let tools_only = registry.enrich_static_prompt_for_protocol("{{TOOL_CATALOG}}", "XML");

    assert!(tools_only.contains("#### `readfile`"), "{tools_only}");
    assert!(
        tools_only.contains("`<readfile><path>src/main.rs</path>"),
        "{tools_only}"
    );
    assert!(!tools_only.contains("{{TOOL_CATALOG}}"));
}

#[test]
fn registry_exposes_executor_binding_names() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    assert_eq!(registry.binding_name("memmgr"), Some("memmgr"));
    assert_eq!(registry.binding_name("capmgr"), Some("capmgr"));
    assert_eq!(registry.binding_name("readfile"), Some("readfile"));
    assert_eq!(registry.binding_name("run_bash"), Some("run_bash"));
    assert_eq!(registry.binding_name("shell_job_status"), None);
    assert_eq!(registry.binding_name("tool_job_status"), None);
    assert_eq!(registry.binding_name("self_tool"), Some("self_tool"));
    assert_eq!(registry.binding_name("future_tool"), None);
}

#[test]
fn registry_validates_required_input_fields_from_manifest() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    assert!(registry
        .validate_action_input("capmgr", &json_object([]))
        .unwrap_err()
        .contains("input.op_required"));
    assert!(registry
        .validate_action_input("readfile", &json_object([]))
        .unwrap_err()
        .contains("input.path_required"));
    assert!(registry
        .validate_action_input(
            "readfile",
            &json_object([
                ("path", Value::String("notes.txt".to_string())),
                ("max_bytes", Value::Number(1.into())),
            ])
        )
        .unwrap_err()
        .contains("input.max_bytes_unsupported"));
    for field in ["discard", "throw", "remove"] {
        let error = registry
            .validate_action_input(
                "context_compress",
                &json_object([
                    ("summary", Value::String("state".to_string())),
                    (field, Value::Array(Vec::new())),
                ]),
            )
            .unwrap_err();
        assert!(error.starts_with(&format!("input.{field}_unsupported")));
        assert!(error.contains("allowed keys"));
    }
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([("type", Value::String("cwd".to_string()))]),
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([
                ("type", Value::String("cwd".to_string())),
                ("new_path", Value::String(".".to_string())),
            ]),
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([("type", Value::String("durable".to_string()))])
        )
        .unwrap_err()
        .contains("input.op_required"));
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([
                ("type", Value::String("durable".to_string())),
                ("op", Value::String("sql".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.sql_required_when_op=sql,type=durable"));
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([
                ("type", Value::String("scratch".to_string())),
                ("op", Value::String("write".to_string())),
                ("kind", Value::String("notes".to_string())),
                ("content", Value::String("checkpoint".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.label_required_when_op=write,type=scratch"));
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([
                ("type", Value::String("scratch".to_string())),
                ("op", Value::String("write".to_string())),
                ("kind", Value::String("notes".to_string())),
                ("label", Value::String("checkpoint".to_string())),
                ("content", Value::String("checkpoint".to_string())),
            ])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([
                ("type", Value::String("scratch".to_string())),
                ("op", Value::String("write".to_string())),
                ("kind", Value::String("context_offload".to_string())),
                ("label", Value::String("large context".to_string())),
            ])
        )
        .is_err());
    assert!(registry
        .validate_action_input(
            "memmgr",
            &json_object([
                ("type", Value::String("context".to_string())),
                ("op", Value::String("discard".to_string())),
            ])
        )
        .is_err());
    assert!(registry
        .validate_action_input(
            "shell_job_status",
            &json_object([("job_id", Value::String("job_1".to_string()))])
        )
        .unwrap_err()
        .contains("unsupported_action:shell_job_status"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([
                ("op", Value::String("job_cancel".to_string())),
                ("job_id", Value::String("tool_job_1".to_string())),
            ])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "shell_job_status",
            &json_object([
                ("job_id", Value::String("job_1".to_string())),
                ("op", Value::String("cancel".to_string())),
            ])
        )
        .unwrap_err()
        .contains("unsupported_action:shell_job_status"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([
                ("op", Value::String("job_status".to_string())),
                ("job_id", Value::String("tool_job_1".to_string())),
            ])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "tool_job_status",
            &json_object([("job_id", Value::String("tool_job_1".to_string()))])
        )
        .unwrap_err()
        .contains("unsupported_action:tool_job_status"));
    assert!(registry
        .validate_action_input("run_bash", &json_object([]))
        .unwrap_err()
        .contains("input.any_required:cmd|command"));
    assert!(registry
        .validate_action_input("self_tool", &json_object([]))
        .unwrap_err()
        .contains("input.type_required"));
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([("type", Value::String("unknown".to_string()))])
        )
        .unwrap_err()
        .contains("input.type_unsupported:unknown"));
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([
                ("type", Value::String("path".to_string())),
                ("unexpected", Value::Bool(true)),
            ])
        )
        .unwrap_err()
        .contains("input.unexpected_unsupported"));
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([("type", Value::String("path".to_string()))])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([("type", Value::String("params".to_string()))])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([
                ("type", Value::String("params".to_string())),
                ("unexpected", Value::String("value".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.unexpected_unsupported"));
    assert!(registry
        .validate_action_input(
            "self_tool",
            &json_object([("type", Value::String("runtime".to_string()))])
        )
        .unwrap_err()
        .contains("input.type_unsupported:runtime"));
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([("read_back_command", Value::String("pwd".to_string()))])
        )
        .unwrap_err()
        .contains("input.read_back_command_unsupported"));
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([("command", Value::String("pwd".to_string()))]),
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([
                ("cmd", Value::String("pwd".to_string())),
                ("command", Value::String("pwd".to_string())),
            ]),
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([
                ("cmd", Value::String("pwd".to_string())),
                (
                    "large_readback_opt_in",
                    Value::String("need full output".to_string())
                ),
            ])
        )
        .unwrap_err()
        .contains("input.large_readback_opt_in_unsupported"));
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([
                ("cmd", Value::String("test -s output.txt".to_string())),
                ("timeout_ms", Value::Number(5000.into())),
            ])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([("op", Value::String("load".to_string()))])
        )
        .unwrap_err()
        .contains("input.kind_required_when_op=load"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([
                ("op", Value::String("load".to_string())),
                ("kind", Value::String("skill".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.id_required_when_op=load"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([("op", Value::String("list".to_string()))])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([("op", Value::String("remove".to_string()))])
        )
        .unwrap_err()
        .contains("input.op_unsupported:remove"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([
                ("op", Value::String("list".to_string())),
                ("kind", Value::String("resource".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.kind_unsupported:resource"));
}

#[test]
fn registry_derives_validation_rules_from_json_schema_idl() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let catalog = registry.tool_catalog_value();
    let readfile = catalog
        .get("readfile")
        .and_then(Value::as_object)
        .expect("readfile catalog entry");
    assert!(
        readfile["input_schema"]["properties"]
            .as_object()
            .is_some_and(|properties| !properties.contains_key("max_bytes")),
        "{readfile:?}"
    );

    let capmgr = catalog
        .get("capmgr")
        .and_then(Value::as_object)
        .expect("capmgr catalog entry");

    let op_enum = capmgr
        .get("input_schema")
        .and_then(Value::as_object)
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object)
        .and_then(|properties| properties.get("op"))
        .and_then(Value::as_object)
        .and_then(|op| op.get("enum"))
        .and_then(Value::as_array)
        .expect("capmgr op enum");
    assert!(op_enum.contains(&Value::String("list".to_string())));
    assert!(op_enum.contains(&Value::String("load".to_string())));
    assert!(!op_enum.contains(&Value::String("inspect".to_string())));
    assert!(capmgr
        .get("required_when")
        .and_then(Value::as_array)
        .is_some_and(|rules| !rules.is_empty()));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([("op", Value::String("load".to_string()))])
        )
        .unwrap_err()
        .contains("input.kind_required_when_op=load"));
    assert!(registry
        .validate_action_input(
            "capmgr",
            &json_object([("op", Value::String("unknown".to_string()))])
        )
        .unwrap_err()
        .contains("input.op_unsupported:unknown"));
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([
                ("cmd", Value::String("pwd".to_string())),
                ("background", Value::Bool(false)),
            ])
        )
        .is_ok());
    assert!(registry
        .validate_action_input(
            "run_bash",
            &json_object([
                ("cmd", Value::String("pwd".to_string())),
                ("unexpected", Value::String("foreground".to_string())),
            ])
        )
        .unwrap_err()
        .contains("input.unexpected_unsupported"));
}

#[test]
fn registry_enriches_static_prompt_tool_catalog() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let enriched = registry.enrich_static_prompt("## Tools\n{{TOOL_CATALOG}}");

    assert!(enriched.contains("#### `memmgr`"));
    assert!(!enriched.contains("\"release_quality_gate\""));
    assert!(enriched.contains("#### `run_bash`"));
    assert!(!enriched.contains("No optional skills are currently loaded."));
    assert!(!enriched.contains("{{TOOL_CATALOG}}"));
}

#[test]
fn run_bash_idl_uses_only_cmd_background_timeout_without_removed_fields() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let catalog = registry.tool_catalog_value();
    let run_bash = catalog
        .get("run_bash")
        .and_then(Value::as_object)
        .expect("run_bash catalog entry");
    let input_schema = run_bash
        .get("input_schema")
        .and_then(Value::as_object)
        .expect("run_bash input schema");
    let input_properties = input_schema
        .get("properties")
        .and_then(Value::as_object)
        .expect("run_bash input schema properties");

    assert!(input_properties.contains_key("cmd"));
    assert!(input_properties.contains_key("timeout_ms"));
    assert!(input_properties.contains_key("background"));
    assert!(input_properties.contains_key("tail_out"));
    assert_eq!(
        input_properties.keys().collect::<Vec<_>>(),
        [
            "background",
            "cmd",
            "command",
            "edit",
            "tail_out",
            "timeout_ms"
        ],
        "run_bash exposes exactly the normal/background contract"
    );
    assert!(!input_properties.contains_key("repeat"));
    assert!(!input_properties.contains_key("interval_ms"));
    assert!(!input_properties.contains_key("until"));
    assert!(!input_properties.contains_key("loop_cmd"));
    assert!(!input_properties.contains_key("loop_timeout_ms"));
    assert!(!input_properties.contains_key("once_timeout_ms"));
    assert!(input_properties.contains_key("command"));
    assert!(!input_properties.contains_key("read_back_command"));
    assert!(!input_properties.contains_key("large_readback_opt_in"));
    assert!(!input_properties.contains_key("check_timeout_ms"));
    assert!(!input_properties.contains_key("expect"));
    assert!(!input_properties.contains_key("expect_timeout_ms"));

    let required_any = input_schema
        .get("required_any")
        .and_then(Value::as_array)
        .expect("run_bash required_any");
    assert!(required_any.iter().any(|group| {
        group
            .as_array()
            .map(|fields| fields.iter().any(|field| field == "cmd"))
            .unwrap_or(false)
    }));

    let prompt = registry.render_tool_catalog_markdown();
    let run_bash_section = prompt
        .split("#### `run_bash`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("run_bash catalog section");
    assert!(run_bash_section.contains("`timeout_ms`:"));
    assert!(run_bash_section.contains("`background`:"));
    assert!(!run_bash_section.contains("`repeat`:"));
    assert!(!run_bash_section.contains("interval_ms"));
    assert!(!prompt.contains("loop_cmd"));
    assert!(!prompt.contains("check_timeout_ms"));
    assert!(!prompt.contains("`expect`:"));
    assert!(!prompt.contains("expect_timeout_ms"));
}

#[test]
fn run_bash_manifest_renders_every_example_array_element() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());

    let markdown = registry.render_tool_catalog_markdown();
    let section = markdown
        .split("#### `run_bash`")
        .nth(1)
        .and_then(|tail| tail.split("\n#### `").next())
        .expect("run_bash catalog section");
    let synopsis_lines = section
        .lines()
        .filter(|line| line.starts_with("`{\"run_bash\":"))
        .count();
    assert_eq!(
        synopsis_lines, 2,
        "run_bash must render exactly one synopsis line per example: {section}"
    );
    let sed_at = section
        .find(r#"{"run_bash":{"cmd":"sed -i"#)
        .expect("sed example line");
    let python_at = section
        .find(r#"{"run_bash":{"cmd":"cd /tmp/demo && python3 -c"#)
        .expect("python example line");
    assert!(
        sed_at < python_at,
        "synopsis lines must keep the manifest's example order"
    );

    assert!(markdown.contains(r#"{"run_bash":{"cmd":"sed -i 's/3.0/3.1/' /tmp/demo/version.txt && rm /tmp/demo/config.old","edit":["/tmp/demo/version.txt","/tmp/demo/config.old"],"background":true}}"#));
    assert!(markdown.contains(r#"{"run_bash":{"cmd":"cd /tmp/demo && python3 -c \"import pathlib; p = pathlib.Path('config.ini'); p.write_text(p.read_text().replace('timeout=30', 'timeout=60'))\" && sed -i 's/log_level=info/log_level=debug/' app.conf && awk '{ gsub(/8080/, \"9090\"); print }' endpoints.list > endpoints.list.tmp && mv endpoints.list.tmp endpoints.list","edit":["/tmp/demo/config.ini","/tmp/demo/app.conf","/tmp/demo/endpoints.list","/tmp/demo/endpoints.list.tmp"]}}"#));

    let xml = registry.render_tool_catalog_markdown_for_protocol("XML");
    assert!(xml.contains(
        "<run_bash><cmd>sed -i 's/3.0/3.1/' /tmp/demo/version.txt &amp;&amp; rm /tmp/demo/config.old</cmd><edit><item>/tmp/demo/version.txt</item><item>/tmp/demo/config.old</item></edit><background>true</background></run_bash>"
    ));
    assert!(xml.contains(
        r#"<run_bash><cmd>cd /tmp/demo &amp;&amp; python3 -c "import pathlib; p = pathlib.Path('config.ini'); p.write_text(p.read_text().replace('timeout=30', 'timeout=60'))" &amp;&amp; sed -i 's/log_level=info/log_level=debug/' app.conf &amp;&amp; awk '{ gsub(/8080/, "9090"); print }' endpoints.list &gt; endpoints.list.tmp &amp;&amp; mv endpoints.list.tmp endpoints.list</cmd><edit><item>/tmp/demo/config.ini</item><item>/tmp/demo/app.conf</item><item>/tmp/demo/endpoints.list</item><item>/tmp/demo/endpoints.list.tmp</item></edit></run_bash>"#
    ));

    let tools = registry.native_tool_definitions();
    let run_bash = tools.iter().find(|tool| tool.name == "run_bash").unwrap();
    assert!(!run_bash.description.contains("interval_ms"));
    assert!(!run_bash.description.contains("\"until\":"));
    assert!(run_bash.description.contains(
        r#""cmd":"sed -i 's/3.0/3.1/' /tmp/demo/version.txt && rm /tmp/demo/config.old""#
    ));
    assert!(run_bash
        .description
        .contains(r#""edit":["/tmp/demo/version.txt","/tmp/demo/config.old"]"#));
    assert!(run_bash
        .description
        .contains(r#""cmd":"cd /tmp/demo && python3 -c"#));
    assert!(run_bash
        .description
        .contains(r#""edit":["/tmp/demo/config.ini","/tmp/demo/app.conf","/tmp/demo/endpoints.list","/tmp/demo/endpoints.list.tmp"]"#));
    assert!(!run_bash.description.contains(r#"{"run_bash":"#));
}

#[test]
fn timer_tools_render_individual_examples_in_every_protocol() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    let catalog = registry.tool_catalog_value();
    let tools = ["timer_after", "timer_every", "timer_on", "timer_cancel"];
    for tool in tools {
        assert!(registry.contains_tool(tool), "missing {tool}");
        let example = &catalog[tool]["example"];
        assert_eq!(example.as_object().unwrap().len(), 1, "{tool}");
        let arguments = &example[tool];
        registry.validate_action_input(tool, arguments).unwrap();
        assert!(
            !arguments
                .as_object()
                .unwrap()
                .values()
                .any(|value| value.as_str() == Some("")),
            "{tool} example must not carry empty-string placeholders"
        );
    }
    assert!(
        !registry.contains_tool("timer"),
        "old combined tool must disappear"
    );

    assert!(catalog["timer_after"]["required_any"].as_array().is_some());
    assert!(catalog["timer_after"]["example"]["timer_after"]
        .get("delay_ms")
        .is_some());
    for field in ["op", "mode", "trigger", "after_ms"] {
        assert!(
            catalog["timer_after"]["input_schema"]["properties"]
                .get(field)
                .is_none(),
            "timer_after must not expose {field}"
        );
    }
    for field in ["op", "mode", "after_ms", "at", "trigger"] {
        assert!(
            catalog["timer_every"]["input_schema"]["properties"]
                .get(field)
                .is_none(),
            "timer_every must not expose {field}"
        );
    }
    for field in ["op", "mode", "after_ms", "at", "interval_ms"] {
        assert!(
            catalog["timer_on"]["input_schema"]["properties"]
                .get(field)
                .is_none(),
            "timer_on must not expose {field}"
        );
    }

    for tool in tools {
        let markdown = registry.render_tool_catalog_markdown();
        let section = markdown
            .split(&format!("#### `{tool}`"))
            .nth(1)
            .unwrap()
            .split("\n#### `")
            .next()
            .unwrap();
        let rendered: Vec<Value> = section
            .lines()
            .filter(|line| line.starts_with(&format!("`{{\"{tool}\":")))
            .map(|line| serde_json::from_str(line.trim_matches('`')).unwrap())
            .collect();
        assert_eq!(rendered.len(), 1, "{tool}: {section}");
        assert_eq!(&rendered[0], &catalog[tool]["example"]);

        let xml = registry.render_tool_catalog_markdown_for_protocol("XML");
        let section = xml
            .split(&format!("#### `{tool}`"))
            .nth(1)
            .unwrap()
            .split("\n#### `")
            .next()
            .unwrap();
        assert!(
            section.contains(&format!("`<{tool}>")),
            "{tool} XML synopsis: {section}"
        );

        let definitions = registry.native_tool_definitions();
        let definition = definitions
            .iter()
            .find(|definition| definition.name == tool)
            .unwrap();
        let example: Value = definition
            .description
            .split("Valid argument examples:\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            example.get(tool).is_none(),
            "{tool} native example must omit the tool-name wrapper"
        );
        assert_eq!(&example, &catalog[tool]["example"][tool]);
    }
}

#[cfg(unix)]
#[test]
fn capmgr_can_list_and_load_skill_content() {
    let dir = temp_release_quality_skill_overlay("capmgr_skill_load");
    let registry = CapabilityRegistry::builtin_with_overlay_dir(&dir).unwrap();

    let list = registry.list_text("skill");
    assert!(list.contains("Action result: capmgr"));
    assert!(list.contains("release_quality_gate"));
    assert!(list.contains("Release quality gate"));

    let loaded = registry.load_text("skill", "release_quality_gate");
    assert!(loaded.contains("op: load"));
    assert!(loaded.contains("# Release Quality Gate"));
    assert!(loaded.contains("Run the relevant local tests"));

    let loaded_readfile = registry.load_text("tool", "readfile");
    assert!(loaded_readfile.contains("kind: tool"));
    assert!(loaded_readfile.contains("#### `readfile`"));
    assert!(!loaded_readfile.contains("max_bytes"), "{loaded_readfile}");

    let loaded_tool = registry.load_text("tool", "run_bash");
    assert!(loaded_tool.contains("kind: tool"));
    assert!(loaded_tool.contains("manual:"));
    assert!(loaded_tool.contains("#### `run_bash`"));
    assert!(loaded_tool.contains("**Options**"));
    assert!(!loaded_tool.contains("interval_ms"));
    assert!(!loaded_tool.contains("read_back_command"));
    assert!(!loaded_tool.contains("large_readback"));
    assert!(!loaded_tool.contains("expect_timeout_ms"));
    assert!(!loaded_tool.contains("**Example action**"));
}

#[test]
fn registry_loads_runtime_overlay_tools_and_skills_from_files() {
    let dir = temp_capability_dir("runtime_overlay");
    let tools_dir = dir.join("tools");
    let skill_dir = dir.join("skills").join("log_review");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
        tools_dir.join("local_echo.yaml"),
        r#"kind: tool
id: local_echo
binding_type: builtin
binding_name: readfile
summary: Load a bounded local file through a built-in binding.
description: |
  Use this runtime overlay tool only when a bounded echo command is enough.
input_properties:
  command: string
required:
  - command
example_json: |
  {
    "action": "local_echo",
    "args": {
      "command": "printf hello"
    }
  }
"#,
    )
    .unwrap();
    fs::write(
        skill_dir.join("skill.yaml"),
        r#"kind: skill
id: log_review
title: Log review
summary: Runtime-loaded log review checklist.
entry: instructions.md
when_to_use: |
  Use for structured log review.
"#,
    )
    .unwrap();
    fs::write(
        skill_dir.join("instructions.md"),
        "# Runtime Log Review\n\nCheck timestamps.",
    )
    .unwrap();

    let registry = CapabilityRegistry::builtin_with_overlay_dir(&dir).unwrap();

    assert_eq!(registry.binding_name("local_echo"), Some("readfile"));
    assert!(registry
        .tool_catalog_value()
        .get("local_echo")
        .and_then(|tool| tool.get("output"))
        .is_none());
    assert!(registry
        .render_tool_catalog_markdown()
        .contains("#### `local_echo`"));
    assert!(registry
        .load_text("skill", "log_review")
        .contains("# Runtime Log Review"));
    assert!(registry
        .render_skill_headers_markdown()
        .contains("Runtime-loaded log review checklist"));
}

#[test]
fn no_local_command_profile_filters_overlay_command_tools() {
    let dir = temp_capability_dir("no_local_command_overlay");
    let tools_dir = dir.join("tools");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(
        tools_dir.join("local_echo.yaml"),
        r#"kind: tool
id: local_echo
binding_type: command
binding_name: echo.sh
summary: Echo through a local command.
description: |
  Uses a host command process.
input_properties:
  text: string
required:
  - text
example_json: |
  {
    "action": "local_echo",
    "args": {
      "text": "hello"
    }
  }
"#,
    )
    .unwrap();
    fs::write(
        tools_dir.join("local_echo_builtin.yaml"),
        r#"kind: tool
id: local_echo_builtin
binding_type: builtin
binding_name: run_bash
requires_host: local_command_execution
summary: Echo through the built-in local command executor.
description: |
  Uses the built-in local command executor through an overlay alias.
input_properties:
  command: string
required:
  - command
example_json: |
  {
    "action": "local_echo_builtin",
    "args": {
      "command": "printf hello"
    }
  }
"#,
    )
    .unwrap();
    fs::write(dir.join("echo.sh"), "#!/bin/sh\nprintf '%s\\n' \"$1\"\n").unwrap();

    let registry = CapabilityRegistry::builtin_with_overlay_dir_for_host(
        &dir,
        CapabilityHostProfile::without_local_command_execution(),
    )
    .unwrap();

    assert!(!registry.contains_tool("local_echo"));
    assert!(!registry.contains_tool("local_echo_builtin"));
    assert!(!registry.contains_tool("run_bash"));
    assert!(!registry.contains_tool("shell_job_status"));
    assert!(!registry
        .render_tool_catalog_markdown()
        .contains("local_echo"));
}

#[test]
fn no_local_command_profile_filters_run_bash_builtin_alias_even_without_requires_host() {
    let dir = temp_capability_dir("no_local_command_builtin_alias_overlay");
    let tools_dir = dir.join("tools");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(
        tools_dir.join("local_shell_alias.yaml"),
        r#"kind: tool
id: local_shell_alias
binding_type: builtin
binding_name: run_bash
summary: Alias for local shell execution.
description: |
  This intentionally omits requires_host to prove the target binding is filtered.
input_properties:
  cmd: string
required:
  - cmd
example_json: |
  {
    "action": "local_shell_alias",
    "args": {
      "cmd": "pwd"
    }
  }
"#,
    )
    .unwrap();

    let registry = CapabilityRegistry::builtin_with_overlay_dir_for_host(
        &dir,
        CapabilityHostProfile::without_local_command_execution(),
    )
    .unwrap();

    assert!(!registry.contains_tool("run_bash"));
    assert!(!registry.contains_tool("local_shell_alias"));
    assert!(!registry
        .render_tool_catalog_markdown()
        .contains("local_shell_alias"));
    assert!(registry
        .validate_action_input(
            "local_shell_alias",
            &json_object([("cmd", Value::String("pwd".to_string()))])
        )
        .unwrap_err()
        .contains("unsupported_action:local_shell_alias"));
}

#[test]
fn registry_stress_loads_many_overlay_tools_and_skills_and_filters_removals() {
    let dir = temp_capability_dir("many_runtime_overlay");
    let tools_dir = dir.join("tools");
    let skills_dir = dir.join("skills");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::create_dir_all(&skills_dir).unwrap();
    for i in 0..80 {
        fs::write(
            tools_dir.join(format!("overlay_tool_{i:03}.yaml")),
            format!(
                r#"kind: tool
id: overlay_tool_{i:03}
binding_type: builtin
binding_name: self_tool
summary: Runtime overlay self inspection tool {i}.
description: |
  Runtime-added test tool {i} for capability registry stress coverage.
input_properties:
  type: string
required:
  - type
example_json: |
  {{
    "action": "overlay_tool_{i:03}",
    "args": {{
      "type": "path"
    }}
  }}
"#
            ),
        )
        .unwrap();
    }
    for i in 0..25 {
        let skill_dir = skills_dir.join(format!("skill_{i:03}"));
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("skill.yaml"),
            format!(
                r#"kind: skill
id: skill_{i:03}
title: Overlay Skill {i}
summary: Runtime overlay skill {i}.
entry: instructions.md
when_to_use: |
  Use this synthetic skill {i} during capability stress tests.
"#
            ),
        )
        .unwrap();
        fs::write(
            skill_dir.join("instructions.md"),
            format!("# Overlay Skill {i}\n\nStress body {i}.\n"),
        )
        .unwrap();
    }

    let registry = CapabilityRegistry::builtin_with_overlay_dir_for_host(
        &dir,
        CapabilityHostProfile::with_local_command_execution(),
    )
    .unwrap();
    assert!(registry.tool_count() >= 84);
    assert_eq!(registry.skill_count(), 25);
    assert!(registry.contains_tool("overlay_tool_000"));
    assert!(registry.contains_tool("overlay_tool_079"));
    assert!(registry
        .validate_action_input(
            "overlay_tool_079",
            &json_object([("type", Value::String("path".to_string()))])
        )
        .is_ok());
    let rendered = registry.render_tool_catalog_markdown();
    assert!(rendered.contains("#### `overlay_tool_000`"));
    assert!(rendered.contains("#### `overlay_tool_079`"));
    assert!(registry
        .load_text("skill", "skill_024")
        .contains("# Overlay Skill 24"));

    let filtered = CapabilityRegistry::builtin_with_overlay_dir_for_host(
        &dir,
        CapabilityHostProfile::without_local_command_execution(),
    )
    .unwrap();
    assert!(filtered.contains_tool("overlay_tool_000"));
    assert!(!filtered.contains_tool("run_bash"));
    assert_eq!(filtered.skill_count(), 25);
}

#[test]
fn registry_rejects_overlay_tool_without_executor_binding() {
    let dir = temp_capability_dir("bad_runtime_overlay");
    let tools_dir = dir.join("tools");
    fs::create_dir_all(&tools_dir).unwrap();
    fs::write(
        tools_dir.join("ghost.yaml"),
        r#"kind: tool
id: ghost
binding_type: builtin
binding_name: missing_executor
summary: This tool has no executor.
description: |
  Should not load.
input_properties:
  query: string
example_json: |
  {
    "action": "ghost",
    "args": {
      "query": "x"
    }
  }
"#,
    )
    .unwrap();

    let err = CapabilityRegistry::builtin_with_overlay_dir(&dir).unwrap_err();
    assert!(err.contains("ghost:unsupported_builtin_binding"));
}

#[test]
fn overlay_manifest_rejects_malformed_example_arrays() {
    for (label, example) in [
        (
            "non_object_element",
            r#"[{"badexample": {"path": "x"}}, "not-an-object"]"#,
        ),
        ("empty_array", "[]"),
        ("scalar_payload", r#""just-a-string""#),
    ] {
        let dir = temp_capability_dir(&format!("bad_example_{label}"));
        let tools_dir = dir.join("tools");
        fs::create_dir_all(&tools_dir).unwrap();
        fs::write(
            tools_dir.join("badexample.yaml"),
            format!(
                r#"kind: tool
id: badexample
binding_type: builtin
binding_name: readfile
summary: Example payloads must stay machine-checkable.
description: |
  Should not load.
input_properties:
  path: string
example_json: |
  {example}
"#
            ),
        )
        .unwrap();

        let err = CapabilityRegistry::builtin_with_overlay_dir(&dir).unwrap_err();
        assert!(
            err.contains("badexample:example_must_be_object"),
            "{label}: {err}"
        );
    }
}

#[test]
fn native_tool_schemas_use_gateway_compatible_single_value_enums() {
    let registry =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution());
    assert!(registry.contains_tool("context_compress"));
    assert!(!registry.contains_tool("context_compact"));
    let tools = registry.native_tool_definitions();
    assert!(tools.iter().any(|tool| tool.name == "context_compress"));
    assert!(!tools.iter().any(|tool| tool.name == "context_compact"));
    for tool in &tools {
        let schema = serde_json::to_string(&tool.input_schema).unwrap();
        assert!(
            !schema.contains("\"const\":"),
            "native schema for {} contains unsupported const: {schema}",
            tool.name
        );
        assert!(
            tool.description.contains("Valid argument examples:"),
            "{} native description must carry self-contained examples",
            tool.name
        );
        assert!(
            !tool.description.contains(&format!("{{\"{}\":", tool.name)),
            "{} native examples must contain arguments, not the inline tool wrapper",
            tool.name
        );
    }
    let memmgr = tools.iter().find(|tool| tool.name == "memmgr").unwrap();
    let condition = memmgr.input_schema["allOf"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|rule| rule.get("if"))
        .find(|condition| condition["required"] == serde_json::json!(["op", "type"]))
        .expect("combined memmgr type/op condition");
    assert!(condition.get("properties").is_some());
    assert_eq!(condition["required"], serde_json::json!(["op", "type"]));
}

#[test]
fn context_compress_guidance_is_action_oriented_without_runtime_implementation_detail() {
    let tools =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution())
            .native_tool_definitions();
    let compact = tools
        .iter()
        .find(|tool| tool.name == "context_compress")
        .unwrap();

    for guidance in [
        "Read the whole live context",
        "Resolve superseded or contradictory history",
        "Use `keep` only when",
        "Use `offload` only for",
        "Before calling, check",
        "continue from the checkpoint you created",
    ] {
        assert!(
            compact.description.contains(guidance),
            "{guidance}: {}",
            compact.description
        );
    }
    for internal_detail in [
        "apply_prompt_shrink",
        "telemetry",
        "post-shrink live-ref diagnostics",
        "re-injects one bounded",
        "every other live delta is removed",
        "full removed/offloaded id lists",
    ] {
        assert!(
            !compact.description.contains(internal_detail),
            "model-facing guidance leaked runtime implementation detail {internal_detail}: {}",
            compact.description
        );
    }
}

#[test]
fn native_schema_generation_synthesizes_required_any_without_decoration() {
    let tools =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution())
            .native_tool_definitions();
    let run_bash = tools.iter().find(|tool| tool.name == "run_bash").unwrap();

    assert!(
        run_bash.input_schema.get("oneOf").is_none(),
        "manifest decoration layer must not leak into native schemas"
    );
    assert_eq!(
        run_bash.input_schema["allOf"],
        serde_json::json!([
            {"anyOf": [
                {"required": ["cmd"]},
                {"required": ["command"]}
            ]}
        ]),
        "cmd/command exclusivity must survive via the synthesized x-required-any rule"
    );
    assert!(
        !run_bash.input_schema.to_string().contains("interval_ms"),
        "{}",
        run_bash.input_schema
    );
    assert!(
        run_bash.input_schema["properties"].get("command").is_some(),
        "the command alias must be visible in the native schema"
    );

    let compact = tools
        .iter()
        .find(|tool| tool.name == "context_compress")
        .unwrap();
    assert!(compact.input_schema.get("allOf").is_none());
    // The keyword index is a standalone required argument: the runtime
    // validates it separately and echoes it back as the next prompt section.
    assert_eq!(
        compact.input_schema["required"],
        serde_json::json!(["summary", "keywords"])
    );
    assert!(compact.input_schema["properties"].get("discard").is_none());
    assert_eq!(compact.input_schema["properties"]["keep"]["minItems"], 1);
}

#[test]
fn mailbox_native_examples_pass_runtime_input_validation() {
    let registry = CapabilityRegistry::builtin();
    let mailbox = registry
        .native_tool_definitions()
        .into_iter()
        .find(|tool| tool.name == "mailbox")
        .unwrap();
    let (_, examples) = mailbox
        .description
        .split_once("Valid argument examples:\n")
        .unwrap();
    assert!(!examples.trim().is_empty());
    for line in examples.lines() {
        let args: Value = serde_json::from_str(line).unwrap();
        assert!(args.is_object());
        registry.validate_action_input("mailbox", &args).unwrap();
    }
}

#[test]
fn builtin_native_schemas_preserve_runtime_constraints_and_argument_examples() {
    let tools =
        CapabilityRegistry::builtin_for_host(CapabilityHostProfile::with_local_command_execution())
            .native_tool_definitions();
    for tool in &tools {
        assert_eq!(
            tool.input_schema["additionalProperties"],
            Value::Bool(false),
            "{} must reject undeclared fields like the builtin runtime",
            tool.name
        );
    }

    let readfile = tools.iter().find(|tool| tool.name == "readfile").unwrap();
    let starter = &readfile.input_schema["properties"]["starter"];
    assert_eq!(starter["minProperties"], 1);
    assert_eq!(starter["maxProperties"], 1);
    assert_eq!(starter["additionalProperties"], false);
    assert_eq!(starter["oneOf"].as_array().unwrap().len(), 3);
    assert_eq!(starter["properties"]["line_nr"]["minimum"], 1);
    assert_eq!(starter["properties"]["byte_nr"]["minimum"], 0);
    assert!(
        readfile.input_schema["properties"]
            .get("max_bytes")
            .is_none(),
        "model-visible readfile schema must not expose the internal output budget: {}",
        readfile.input_schema
    );
    assert!(
        !readfile.description.contains("max_bytes"),
        "{}",
        readfile.description
    );
    assert!(readfile.description.contains("Valid argument examples:"));
    assert!(readfile.description.contains(r#""path":"src/main.rs""#));
    assert!(!readfile.description.contains(r#"{"readfile":{"#));

    let run_bash = tools.iter().find(|tool| tool.name == "run_bash").unwrap();
    assert!(run_bash.input_schema.get("oneOf").is_none());
    assert!(run_bash.input_schema.get("allOf").is_some());
    assert_eq!(
        run_bash.input_schema["properties"]["timeout_ms"]["minimum"],
        1
    );
    assert!(run_bash.input_schema["properties"].get("repeat").is_none());
    assert!(run_bash.input_schema["properties"].get("until").is_none());

    let compact = tools
        .iter()
        .find(|tool| tool.name == "context_compress")
        .unwrap();
    assert_eq!(compact.input_schema["properties"]["keep"]["minItems"], 1);
    assert!(compact.input_schema["properties"].get("discard").is_none());

    let memmgr = tools.iter().find(|tool| tool.name == "memmgr").unwrap();
    assert!(memmgr.input_schema["properties"]["op"]["enum"]
        .as_array()
        .unwrap()
        .contains(&Value::String("schema".to_string())));
    assert_eq!(memmgr.input_schema["properties"]["limit"]["maximum"], 200);
}

fn temp_capability_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("timem_capability_test_{name}_{nanos}"))
}

#[cfg(unix)]
fn temp_release_quality_skill_overlay(name: &str) -> PathBuf {
    let dir = temp_capability_dir(name);
    let skill_dir = dir.join("skills").join("release_quality_gate");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
            skill_dir.join("skill.yaml"),
            r#"kind: skill
id: release_quality_gate
title: Release quality gate
summary: Verify tests, CI, release notes, sensitive information, and version state before publishing a release.
entry: instructions.md
when_to_use: |
  Use when preparing, auditing, or deciding whether to publish a Timem release.
"#,
        )
        .unwrap();
    fs::write(
        skill_dir.join("instructions.md"),
        "# Release Quality Gate\n\nRun the relevant local tests.\n",
    )
    .unwrap();
    dir
}
