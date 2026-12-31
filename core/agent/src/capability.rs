use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::mcp::McpTool;
use crate::prompt_spec::replace_markdown_placeholder_with_text;
use crate::schema_optimizer::optimize_provider_schema;
use crate::ToolDefinition;

const MEMMGR_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/memmgr.yaml");
const CAPMGR_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/capmgr.yaml");
const CONTEXT_COMPRESS_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/context_compress.yaml");
const EMIT_CONTENT_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/emit_content.yaml");
const READFILE_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/readfile.yaml");
const RUN_BASH_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/platform/unix/run_bash.yaml");
const RUN_POWERSHELL_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/platform/windows/run_powershell.yaml");
const SELF_TOOL_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/self_tool.yaml");
const MEMO_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/memo.yaml");
const TIMER_AFTER_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/timer_after.yaml");
const WAIT_EVENT_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/wait_event.yaml");
const TIMER_EVERY_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/timer_every.yaml");
const TIMER_ON_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/timer_on.yaml");
const TIMER_CANCEL_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/timer_cancel.yaml");
const MAILBOX_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/mailbox.yaml");
const TOOLGEN_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/toolgen.yaml");
const TURN_FINISHED_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/task_finished.yaml");
/// Compiled but not registered by `builtin()`: the Host exposes it only when
/// the active endpoint declares an ordered reasoning subset.
const REASON_EFFORT_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/reason_effort.yaml");
/// Compiled but not registered by `builtin()`: Core exposes it only while the
/// model has seen at least one external request it may still answer.
const EXTERNAL_REPLY_MANIFEST: &str =
    include_str!("../../../resources/capabilities/tools/external_reply.yaml");
/// Compiled but not registered by `builtin()`: only an Interface that declared
/// `choice_support` gets the tool, so the model never asks into a surface that
/// cannot show or answer the question.
const CHOICE_MANIFEST: &str = include_str!("../../../resources/capabilities/tools/choice.yaml");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityBinding {
    pub binding_type: String,
    pub name: String,
    pub command_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityInputSchema {
    pub schema_type: String,
    pub required: Vec<String>,
    pub required_any: Vec<Vec<String>>,
    pub required_when: Vec<CapabilityRequiredWhen>,
    pub required_any_when: Vec<CapabilityRequiredWhen>,
    pub enum_fields: BTreeMap<String, Vec<String>>,
    pub properties: BTreeMap<String, Value>,
    /// Complete standard JSON Schema supplied by the manifest or MCP server.
    /// Runtime-specific `x-*` requirement extensions are translated before
    /// this schema is sent to a model provider.
    pub provider_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityRequiredWhen {
    pub field: String,
    pub values: Vec<String>,
    pub required: Vec<String>,
    pub conditions: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolManifest {
    pub kind: String,
    pub id: String,
    pub binding: CapabilityBinding,
    pub requires_host: Option<String>,
    pub summary: String,
    pub description: String,
    pub input_schema: CapabilityInputSchema,
    pub example: Value,
    pub example_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillManifest {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub summary: String,
    pub when_to_use: String,
    pub entry: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityRegistry {
    tools: BTreeMap<String, ToolManifest>,
    skills: BTreeMap<String, SkillManifest>,
    host_profile: CapabilityHostProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityPlatform {
    Unix,
    Windows,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilityHostProfile {
    pub platform: CapabilityPlatform,
    pub local_command_execution: bool,
    pub bash_execution: bool,
    pub powershell_execution: bool,
}

impl CapabilityHostProfile {
    pub fn detect() -> Self {
        Self {
            platform: if cfg!(windows) {
                CapabilityPlatform::Windows
            } else if cfg!(unix) {
                CapabilityPlatform::Unix
            } else {
                CapabilityPlatform::Other
            },
            local_command_execution: local_command_execution_available(),
            bash_execution: bash_execution_available(),
            powershell_execution: powershell_execution_available(),
        }
    }

    /// Test/helper profile matching the historical Unix local-command host.
    pub fn with_local_command_execution() -> Self {
        Self::unix_with_local_command_execution()
    }

    pub fn unix_with_local_command_execution() -> Self {
        Self {
            platform: CapabilityPlatform::Unix,
            local_command_execution: true,
            bash_execution: true,
            powershell_execution: false,
        }
    }

    pub fn windows_with_local_command_execution() -> Self {
        Self {
            platform: CapabilityPlatform::Windows,
            local_command_execution: true,
            bash_execution: false,
            powershell_execution: true,
        }
    }

    pub fn with_local_command_execution_without_bash() -> Self {
        Self {
            platform: CapabilityPlatform::Unix,
            local_command_execution: true,
            bash_execution: false,
            powershell_execution: false,
        }
    }

    pub fn without_local_command_execution() -> Self {
        Self {
            platform: if cfg!(windows) {
                CapabilityPlatform::Windows
            } else if cfg!(unix) {
                CapabilityPlatform::Unix
            } else {
                CapabilityPlatform::Other
            },
            local_command_execution: false,
            bash_execution: false,
            powershell_execution: false,
        }
    }

    fn supports(self, requirement: Option<&str>) -> bool {
        match requirement.map(str::trim).filter(|value| !value.is_empty()) {
            None => true,
            Some("local_command_execution") => self.local_command_execution,
            Some("bash_execution") => {
                self.platform == CapabilityPlatform::Unix && self.bash_execution
            }
            Some("powershell_execution") => {
                self.platform == CapabilityPlatform::Windows && self.powershell_execution
            }
            Some(_) => false,
        }
    }

    fn supports_tool(self, manifest: &ToolManifest) -> bool {
        if !self.supports(manifest.requires_host.as_deref()) {
            return false;
        }
        if manifest.binding.binding_type == "command" {
            return self.local_command_execution;
        }
        if manifest.binding.binding_type == "builtin"
            && matches!(
                manifest.binding.name.as_str(),
                "run_bash" | "run_powershell"
            )
        {
            return match manifest.binding.name.as_str() {
                "run_bash" => self.platform == CapabilityPlatform::Unix && self.bash_execution,
                "run_powershell" => {
                    self.platform == CapabilityPlatform::Windows && self.powershell_execution
                }
                _ => false,
            };
        }
        true
    }
}

fn local_command_execution_available() -> bool {
    crate::os::local_command_execution_available()
}

fn bash_execution_available() -> bool {
    crate::os::bash_execution_available()
}

fn powershell_execution_available() -> bool {
    crate::os::powershell_execution_available()
}

const RUN_BASH_HOST_ENVIRONMENT_PLACEHOLDER: &str = "{{RUN_BASH_HOST_ENVIRONMENT}}";
const RUN_POWERSHELL_HOST_ENVIRONMENT_PLACEHOLDER: &str = "{{RUN_POWERSHELL_HOST_ENVIRONMENT}}";

fn inject_platform_prompt_values(manifest: &mut ToolManifest, profile: CapabilityHostProfile) {
    match (manifest.id.as_str(), manifest.binding.name.as_str()) {
        ("run_bash", "run_bash") => {
            let environment = if profile.platform == CapabilityPlatform::Unix && cfg!(unix) {
                crate::os::host_environment()
            } else {
                "Unix host with Bash"
            };
            manifest.description =
                replace_run_bash_host_environment(&manifest.description, environment);
        }
        ("run_powershell", "run_powershell") => {
            let environment = if profile.platform == CapabilityPlatform::Windows && cfg!(windows) {
                crate::os::powershell_host_environment()
            } else {
                "Windows host with PowerShell"
            };
            manifest.description = manifest
                .description
                .replace(RUN_POWERSHELL_HOST_ENVIRONMENT_PLACEHOLDER, environment);
        }
        _ => {}
    }

    let (path, json_path) = match profile.platform {
        CapabilityPlatform::Windows => (
            r"C:\Timem\session\toolrepo\.drafts\draft_123",
            r"C:\\Timem\\session\\toolrepo\\.drafts\\draft_123",
        ),
        CapabilityPlatform::Unix => (
            "/tmp/timem/session/toolrepo/.drafts/draft_123",
            "/tmp/timem/session/toolrepo/.drafts/draft_123",
        ),
        CapabilityPlatform::Other => (
            "absolute/path/to/session/toolrepo/.drafts/draft_123",
            "absolute/path/to/session/toolrepo/.drafts/draft_123",
        ),
    };
    manifest.description = manifest
        .description
        .replace("{{PLATFORM_ABSOLUTE_DRAFT_PATH_JSON}}", json_path)
        .replace("{{PLATFORM_ABSOLUTE_DRAFT_PATH}}", path);
    replace_value_string_placeholder(
        &mut manifest.example,
        "{{PLATFORM_ABSOLUTE_DRAFT_PATH}}",
        path,
    );
    manifest.example_text = manifest
        .example_text
        .replace("{{PLATFORM_ABSOLUTE_DRAFT_PATH_JSON}}", json_path)
        .replace("{{PLATFORM_ABSOLUTE_DRAFT_PATH}}", path);
}

fn replace_value_string_placeholder(value: &mut Value, placeholder: &str, replacement: &str) {
    match value {
        Value::String(text) => *text = text.replace(placeholder, replacement),
        Value::Array(items) => {
            for item in items {
                replace_value_string_placeholder(item, placeholder, replacement);
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                replace_value_string_placeholder(item, placeholder, replacement);
            }
        }
        _ => {}
    }
}

fn replace_run_bash_host_environment(description: &str, environment: &str) -> String {
    description.replace(RUN_BASH_HOST_ENVIRONMENT_PLACEHOLDER, environment)
}

/// The per-example argument-object JSON strings for the native tool
/// description; None falls back to the schema shape synopsis. One malformed
/// array element invalidates the whole payload, mirroring the single-object
/// wrapper fallback.
fn manifest_argument_examples(manifest: &ToolManifest) -> Option<Vec<String>> {
    let arguments_json = |item: &Value| {
        item.get(&manifest.id)
            .filter(|arguments| arguments.is_object())
            .and_then(|arguments| serde_json::to_string(arguments).ok())
    };
    if let Some(items) = manifest.example.as_array() {
        let examples = items.iter().filter_map(arguments_json).collect::<Vec<_>>();
        if examples.len() == items.len() && !examples.is_empty() {
            return Some(examples);
        }
        return None;
    }
    arguments_json(&manifest.example).map(|example| vec![example])
}

fn native_tool_definition(manifest: &ToolManifest) -> ToolDefinition {
    // The machine-checked example_json is the argument-object source in the
    // author's order; the schema shape line is the fallback when the wrapper
    // key is absent.
    let example = manifest_argument_examples(manifest)
        .map(|examples| examples.join("\n"))
        .unwrap_or_else(|| synopsis_from_schema(manifest));
    ToolDefinition {
        name: manifest.id.clone(),
        description: format!(
            "{}\n\nValid argument examples:\n{example}",
            manifest.description.trim()
        ),
        input_schema: provider_input_schema_value(&manifest.input_schema),
    }
}

impl CapabilityRegistry {
    pub fn from_manifests(
        tool_manifests: &[&str],
        skill_manifests: &[(&str, &str)],
    ) -> Result<Self, String> {
        Self::from_manifests_for_host(
            tool_manifests,
            skill_manifests,
            CapabilityHostProfile::detect(),
        )
    }

    pub fn from_manifests_for_host(
        tool_manifests: &[&str],
        skill_manifests: &[(&str, &str)],
        profile: CapabilityHostProfile,
    ) -> Result<Self, String> {
        let mut tools = BTreeMap::new();
        for raw in tool_manifests {
            let mut manifest = parse_tool_manifest(raw)?;
            inject_platform_prompt_values(&mut manifest, profile);
            validate_manifest(&manifest)?;
            if !profile.supports_tool(&manifest) {
                continue;
            }
            if tools.insert(manifest.id.clone(), manifest).is_some() {
                return Err("duplicate_tool_manifest_id".to_string());
            }
        }
        crate::emit_content::project_schema(&mut tools);
        let mut skills = BTreeMap::new();
        for (raw, body) in skill_manifests {
            let manifest = parse_skill_manifest(raw, body)?;
            validate_skill_manifest(&manifest)?;
            if skills.insert(manifest.id.clone(), manifest).is_some() {
                return Err("duplicate_skill_manifest_id".to_string());
            }
        }
        Ok(Self {
            tools,
            skills,
            host_profile: profile,
        })
    }

    pub fn builtin() -> Self {
        Self::builtin_for_host(CapabilityHostProfile::detect())
    }

    pub fn builtin_for_host(profile: CapabilityHostProfile) -> Self {
        Self::from_manifests_for_host(
            &[
                MEMMGR_MANIFEST,
                CAPMGR_MANIFEST,
                CONTEXT_COMPRESS_MANIFEST,
                READFILE_MANIFEST,
                EMIT_CONTENT_MANIFEST,
                RUN_BASH_MANIFEST,
                RUN_POWERSHELL_MANIFEST,
                SELF_TOOL_MANIFEST,
                MEMO_MANIFEST,
                TIMER_AFTER_MANIFEST,
                TIMER_EVERY_MANIFEST,
                TIMER_ON_MANIFEST,
                TIMER_CANCEL_MANIFEST,
                MAILBOX_MANIFEST,
                TOOLGEN_MANIFEST,
                TURN_FINISHED_MANIFEST,
            ],
            &[],
            profile,
        )
        .expect("builtin capability manifests must be valid")
    }

    pub fn without_tool(mut self, tool_id: &str) -> Self {
        self.tools.remove(tool_id);
        self
    }

    pub fn with_mcp_tools(mut self, tools: &[McpTool]) -> Result<Self, String> {
        self.tools
            .retain(|_, tool| tool.binding.binding_type != "mcp");
        for tool in tools {
            let schema = tool
                .input_schema
                .as_object()
                .ok_or_else(|| format!("{}:mcp_input_schema_must_be_object", tool.action_name))?;
            let schema_type = schema
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("object")
                .to_string();
            if schema_type != "object" {
                return Err(format!(
                    "{}:mcp_input_schema_must_be_object",
                    tool.action_name
                ));
            }
            let properties = schema
                .get("properties")
                .and_then(Value::as_object)
                .map(|items| {
                    items
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let required = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if self.tools.contains_key(&tool.action_name) {
                return Err(format!("duplicate_tool_manifest_id:{}", tool.action_name));
            }
            self.tools.insert(
                tool.action_name.clone(),
                ToolManifest {
                    kind: "tool".to_string(),
                    id: tool.action_name.clone(),
                    binding: CapabilityBinding {
                        binding_type: "mcp".to_string(),
                        name: format!("{}::{}", tool.server_id, tool.name),
                        command_path: None,
                    },
                    requires_host: None,
                    // MCP carries no separate summary field, so the catalog
                    // entry is the first sentence of the advertised
                    // description. The full text still travels with the API
                    // tool definition.
                    summary: mcp_tool_summary(&tool.description),
                    description: tool.description.clone(),
                    input_schema: CapabilityInputSchema {
                        schema_type,
                        required,
                        required_any: Vec::new(),
                        required_when: Vec::new(),
                        required_any_when: Vec::new(),
                        enum_fields: BTreeMap::new(),
                        properties,
                        provider_schema: tool.input_schema.clone(),
                    },
                    example: Value::Object(Map::new()),
                    example_text: "{}".to_string(),
                },
            );
        }
        Ok(self)
    }

    /// Preserve all current non-MCP tools and their scoped enablement.
    pub(crate) fn replace_mcp_tools_from(&mut self, prepared: Self) -> Result<(), String> {
        if prepared.tools.iter().any(|(id, replacement)| {
            replacement.binding.binding_type == "mcp"
                && self
                    .tools
                    .get(id)
                    .is_some_and(|tool| tool.binding.binding_type != "mcp")
        }) {
            return Err("live_mcp_tool_name_conflict".into());
        }
        self.tools
            .retain(|_, tool| tool.binding.binding_type != "mcp");
        self.tools.extend(
            prepared
                .tools
                .into_iter()
                .filter(|(_, tool)| tool.binding.binding_type == "mcp"),
        );
        Ok(())
    }

    pub(crate) fn set_endpoint_tool(&mut self, enabled: bool) {
        if enabled {
            let manifest = parse_tool_manifest(include_str!(
                "../../../resources/capabilities/tools/endpoint.yaml"
            ))
            .expect("built-in endpoint manifest");
            validate_manifest(&manifest).expect("valid endpoint tool");
            self.tools.insert(manifest.id.clone(), manifest);
        } else {
            self.tools.remove("endpoint");
        }
    }

    pub(crate) fn enable_toolgen(&mut self) -> Result<(), String> {
        let mut manifest = parse_tool_manifest(TOOLGEN_MANIFEST)?;
        inject_platform_prompt_values(&mut manifest, self.host_profile);
        validate_manifest(&manifest)?;
        if !self.host_profile.supports_tool(&manifest) {
            return Err("toolgen_requires_local_command_execution".to_string());
        }
        self.tools.insert(manifest.id.clone(), manifest);
        Ok(())
    }

    /// The `reason_effort` tool is only meaningful when the model may move
    /// within a declared ordered reasoning subset; the Host projects that per
    /// turn and hides the tool otherwise.
    pub(crate) fn set_reason_effort_tool(&mut self, enabled: bool) {
        if enabled {
            let manifest = parse_tool_manifest(REASON_EFFORT_MANIFEST)
                .expect("built-in reason_effort manifest");
            validate_manifest(&manifest).expect("valid reason_effort tool");
            self.tools.insert(manifest.id.clone(), manifest);
        } else {
            self.tools.remove("reason_effort");
        }
    }

    /// The `external_reply` tool exists only while the model holds at least
    /// one answerable external request key; otherwise it is hidden so ordinary
    /// chat never pays for it.
    pub(crate) fn set_external_reply_tool(&mut self, enabled: bool) {
        if enabled {
            let manifest = parse_tool_manifest(EXTERNAL_REPLY_MANIFEST)
                .expect("built-in external_reply manifest");
            validate_manifest(&manifest).expect("valid external_reply tool");
            self.tools.insert(manifest.id.clone(), manifest);
        } else {
            self.tools.remove("external_reply");
        }
        crate::emit_content::project_schema(&mut self.tools);
    }

    /// A real wait runtime is required to expose this tool.
    pub(crate) fn set_wait_event_tool(&mut self, enabled: bool) {
        if enabled {
            let manifest =
                parse_tool_manifest(WAIT_EVENT_MANIFEST).expect("built-in wait_event manifest");
            validate_manifest(&manifest).expect("valid wait_event tool");
            self.tools.insert(manifest.id.clone(), manifest);
        } else {
            self.tools.remove("wait_event");
        }
    }

    /// The `choice` tool exists only for Interfaces that declared
    /// `choice_support`; otherwise it is hidden and execution fails closed.
    pub(crate) fn set_choice_tool(&mut self, enabled: bool) {
        if enabled {
            let manifest = parse_tool_manifest(CHOICE_MANIFEST).expect("built-in choice manifest");
            validate_manifest(&manifest).expect("valid choice tool");
            self.tools.insert(manifest.id.clone(), manifest);
        } else {
            self.tools.remove("choice");
        }
    }

    pub(crate) fn disable_toolgen(&mut self) {
        self.tools.remove("toolgen");
    }

    pub fn builtin_with_overlay_dir(dir: impl AsRef<Path>) -> Result<Self, String> {
        Self::builtin_with_overlay_dir_for_host(dir, CapabilityHostProfile::detect())
    }

    pub fn builtin_with_overlay_dir_for_host(
        dir: impl AsRef<Path>,
        profile: CapabilityHostProfile,
    ) -> Result<Self, String> {
        let mut registry = Self::builtin_for_host(profile);
        registry.load_overlay_dir(dir.as_ref())?;
        Ok(registry)
    }

    pub fn load_overlay_dir(&mut self, dir: &Path) -> Result<(), String> {
        if !dir.exists() {
            return Err(format!("capability_dir_not_found:{}", dir.display()));
        }
        if !dir.is_dir() {
            return Err(format!("capability_dir_not_directory:{}", dir.display()));
        }
        for path in sorted_files_with_extension(&dir.join("tools"), "yaml")? {
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("read_tool_manifest_failed:{}:{err}", path.display()))?;
            let mut manifest = parse_tool_manifest(&raw)
                .map_err(|err| format!("parse_tool_manifest_failed:{}:{err}", path.display()))?;
            inject_platform_prompt_values(&mut manifest, self.host_profile);
            validate_overlay_manifest(&mut manifest, dir)?;
            if !self.host_profile.supports_tool(&manifest) {
                continue;
            }
            self.tools.insert(manifest.id.clone(), manifest);
        }
        for skill_dir in sorted_dirs(&dir.join("skills"))? {
            let manifest_path = skill_dir.join("skill.yaml");
            if !manifest_path.exists() {
                continue;
            }
            let raw = fs::read_to_string(&manifest_path).map_err(|err| {
                format!(
                    "read_skill_manifest_failed:{}:{err}",
                    manifest_path.display()
                )
            })?;
            let entry = skill_entry_from_manifest(&raw).map_err(|err| {
                format!(
                    "parse_skill_manifest_failed:{}:{err}",
                    manifest_path.display()
                )
            })?;
            let body_path = normalize_child_path(&skill_dir, &entry)?;
            let body = fs::read_to_string(&body_path)
                .map_err(|err| format!("read_skill_body_failed:{}:{err}", body_path.display()))?;
            let manifest = parse_skill_manifest(&raw, &body).map_err(|err| {
                format!(
                    "parse_skill_manifest_failed:{}:{err}",
                    manifest_path.display()
                )
            })?;
            validate_skill_manifest(&manifest)?;
            self.skills.insert(manifest.id.clone(), manifest);
        }
        Ok(())
    }

    pub fn contains_tool(&self, action: &str) -> bool {
        self.tools.contains_key(action)
    }

    pub fn contains_skill(&self, id: &str) -> bool {
        self.skills.contains_key(id)
    }

    pub(crate) fn tool_input_property_schema(
        &self,
        action: &str,
        property: &str,
    ) -> Option<&Value> {
        self.tools
            .get(action)?
            .input_schema
            .properties
            .get(property)
    }

    pub(crate) fn tool_input_property_declared(&self, action: &str, property: &str) -> bool {
        self.tools.get(action).is_some_and(|manifest| {
            input_property_declared(&manifest.input_schema.properties, property)
        })
    }

    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    pub fn skill_count(&self) -> usize {
        self.skills.len()
    }

    pub fn binding_name(&self, action: &str) -> Option<&str> {
        self.tools
            .get(action)
            .map(|manifest| manifest.binding.name.as_str())
    }

    pub fn binding(&self, action: &str) -> Option<&CapabilityBinding> {
        self.tools.get(action).map(|manifest| &manifest.binding)
    }

    pub fn validates_input_during_protocol_parse(&self, action: &str) -> bool {
        self.binding(action)
            .map(|binding| binding.binding_type != "mcp")
            .unwrap_or(true)
    }

    pub fn validate_action_input(&self, action: &str, input: &Value) -> Result<(), String> {
        let Some(manifest) = self.tools.get(action) else {
            return Err(format!("unsupported_action:{action}"));
        };
        // MCP inputSchema is full JSON Schema. The manifest projection is used
        // for prompt rendering only; the MCP server remains authoritative for
        // nested types, additionalProperties, and conditional validation.
        if manifest.binding.binding_type == "mcp" {
            return Ok(());
        }
        if let Some(object) = input.as_object() {
            for key in object.keys() {
                if !input_property_declared(&manifest.input_schema.properties, key) {
                    let mut allowed: Vec<&str> = manifest
                        .input_schema
                        .properties
                        .keys()
                        .map(String::as_str)
                        .collect();
                    allowed.sort_unstable();
                    return Err(format!(
                        "input.{key}_unsupported; allowed keys: {}",
                        allowed.join(", ")
                    ));
                }
            }
        }
        for key in &manifest.input_schema.required {
            if is_missing_input_value(input.get(key)) {
                return Err(format!("input.{key}_required"));
            }
        }
        for group in &manifest.input_schema.required_any {
            if group
                .iter()
                .all(|key| is_missing_input_value(input.get(key)))
            {
                return Err(format!("input.any_required:{}", group.join("|")));
            }
        }
        for rule in &manifest.input_schema.required_when {
            if !required_when_matches(rule, input) {
                continue;
            }
            for key in &rule.required {
                if is_missing_input_value(input.get(key)) {
                    return Err(required_when_error(key, rule, input));
                }
            }
        }
        for rule in &manifest.input_schema.required_any_when {
            if !required_when_matches(rule, input) {
                continue;
            }
            if rule
                .required
                .iter()
                .all(|key| is_missing_input_value(input.get(key)))
            {
                return Err(required_any_when_error(rule, input));
            }
        }
        for (key, allowed_values) in &manifest.input_schema.enum_fields {
            let Some(value) = input.get(key) else {
                continue;
            };
            if is_missing_input_value(Some(value)) {
                continue;
            }
            let Some(text) = value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
            else {
                return Err(format!("input.{key}_must_be_string"));
            };
            let normalized = text.to_lowercase();
            if !allowed_values.iter().any(|allowed| allowed == &normalized) {
                return Err(format!("input.{key}_unsupported:{text}"));
            }
        }
        Ok(())
    }

    pub fn skill_headers_value(&self) -> Value {
        let mut headers = Map::new();
        for (id, skill) in &self.skills {
            headers.insert(
                id.clone(),
                json_object([
                    ("title", Value::String(skill.title.clone())),
                    ("summary", Value::String(skill.summary.clone())),
                    ("when_to_use", Value::String(skill.when_to_use.clone())),
                ]),
            );
        }
        Value::Object(headers)
    }

    pub fn render_skill_headers_markdown(&self) -> String {
        if self.skills.is_empty() {
            return "- No optional skills are currently loaded.".to_string();
        }
        self.skills
            .values()
            .map(|skill| {
                format!(
                    "#### `{}`\n- Title: {}\n- Summary: {}\n- Use when: {}",
                    skill.id,
                    one_line(&skill.title),
                    one_line(&skill.summary),
                    one_line(&skill.when_to_use)
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn list_text(&self, kind: &str) -> String {
        match kind {
            "tool" => {
                let rows = self
                    .tools
                    .values()
                    .map(|tool| {
                        format!(
                            "- id={} binding={}:{} summary={}",
                            tool.id, tool.binding.binding_type, tool.binding.name, tool.summary
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("Action result: capmgr\nop: list\nkind: tool\nresults:\n{rows}")
            }
            "skill" => {
                let rows = self
                    .skills
                    .values()
                    .map(|skill| {
                        format!(
                            "- id={} title={} summary={} when_to_use={}",
                            skill.id, skill.title, skill.summary, skill.when_to_use
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("Action result: capmgr\nop: list\nkind: skill\nresults:\n{rows}")
            }
            "" | "all" => format!("{}\n\n{}", self.list_text("tool"), self.list_text("skill")),
            other => {
                format!("Action result: capmgr\nop: list\nkind: {other}\nerror: unsupported_kind")
            }
        }
    }

    pub fn load_text(&self, kind: &str, id: &str) -> String {
        match kind {
            "tool" => match self.tools.get(id) {
                Some(tool) => format!(
                    "Action result: capmgr\nop: load\nkind: tool\nid: {}\nbinding: {}:{}\nmanual:\n{}",
                    tool.id,
                    tool.binding.binding_type,
                    tool.binding.name,
                    render_tool_manifest_markdown(tool, "JSON")
                ),
                None => format!("Action result: capmgr\nop: load\nkind: tool\nid: {id}\nerror: not_found"),
            },
            "skill" => match self.skills.get(id) {
                Some(skill) => format!(
                    "Action result: capmgr\nop: load\nkind: skill\nid: {}\ntitle: {}\nsummary: {}\nbody:\n{}",
                    skill.id, skill.title, skill.summary, skill.body
                ),
                None => format!("Action result: capmgr\nop: load\nkind: skill\nid: {id}\nerror: not_found"),
            },
            other => format!(
                "Action result: capmgr\nop: load\nkind: {other}\nid: {id}\nerror: unsupported_kind"
            ),
        }
    }

    pub fn tool_catalog_value(&self) -> Value {
        let mut catalog = Map::new();
        for (id, manifest) in &self.tools {
            let mut item = Map::new();
            item.insert(
                "description".to_string(),
                Value::String(manifest.description.clone()),
            );
            item.insert(
                "input_schema".to_string(),
                input_schema_value(&manifest.input_schema),
            );
            if !manifest.input_schema.required.is_empty() {
                item.insert(
                    "required".to_string(),
                    Value::Array(
                        manifest
                            .input_schema
                            .required
                            .iter()
                            .cloned()
                            .map(Value::String)
                            .collect(),
                    ),
                );
            }
            if !manifest.input_schema.required_any.is_empty() {
                item.insert(
                    "required_any".to_string(),
                    Value::Array(
                        manifest
                            .input_schema
                            .required_any
                            .iter()
                            .map(|group| {
                                Value::Array(group.iter().cloned().map(Value::String).collect())
                            })
                            .collect(),
                    ),
                );
            }
            if !manifest.input_schema.required_when.is_empty() {
                item.insert(
                    "required_when".to_string(),
                    Value::Array(
                        manifest
                            .input_schema
                            .required_when
                            .iter()
                            .map(required_when_value)
                            .collect(),
                    ),
                );
            }
            if !manifest.input_schema.required_any_when.is_empty() {
                item.insert(
                    "required_any_when".to_string(),
                    Value::Array(
                        manifest
                            .input_schema
                            .required_any_when
                            .iter()
                            .map(required_when_value)
                            .collect(),
                    ),
                );
            }
            item.insert("example".to_string(), manifest.example.clone());
            catalog.insert(id.clone(), Value::Object(item));
        }
        Value::Object(catalog)
    }

    pub fn native_tool_definitions(&self) -> Vec<ToolDefinition> {
        let mut tools = self.native_builtin_tool_definitions();
        tools.extend(self.native_dynamic_tool_definitions());
        tools
    }

    /// Sorted list of every callable action name (builtin, command, MCP).
    /// Used by model-facing dispatch failures so the model sees what it can
    /// call instead of a bare error code.
    pub(crate) fn available_tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tools.keys().cloned().collect();
        names.sort();
        names
    }

    /// Translate a schema-validation issue code into natural language the
    /// model can act on without reading source. The original issue stays
    /// embedded as `detail:` so tests and telemetry keep matching it.
    pub(crate) fn invalid_input_guidance(&self, tool: &str, issue: &str) -> String {
        if let Some(name) = issue.strip_prefix("unsupported_action:") {
            let available = self.available_tool_names().join(", ");
            return format!(
                "The tool \"{name}\" is not available in this session, so nothing was executed \
                 (detail: unsupported_action:{name}). Available tools: {available}. Use one of \
                 the listed tools by its exact name."
            );
        }
        let Some(rest) = issue.strip_prefix("input.") else {
            return format!(
                "Invalid input for tool \"{tool}\" (detail: {issue}). Correct the arguments to \
                 match the tool schema and retry."
            );
        };
        if let Some((key, allowed)) = rest.split_once("_unsupported; allowed keys: ") {
            return format!(
                "The argument \"{key}\" is not defined for tool \"{tool}\" (detail: {issue}). \
                 Allowed arguments: {allowed}. Remove the unknown argument and retry."
            );
        }
        if let Some(fields_and_condition) = rest.strip_prefix("any_required_when_") {
            if let Some((fields, condition)) = fields_and_condition.split_once("_when_") {
                let fields = fields.replace('|', ", ");
                return format!(
                    "When {condition}, tool \"{tool}\" needs at least one of the arguments \
                     {fields} (detail: {issue}). Provide one of them and retry."
                );
            }
        }
        if let Some(fields) = rest.strip_prefix("any_required:") {
            let fields = fields.replace('|', ", ");
            return format!(
                "Tool \"{tool}\" needs at least one of the arguments {fields} (detail: \
                 input.any_required). Provide one of them and retry."
            );
        }
        if let Some((key, condition)) = rest.split_once("_required_when_") {
            return format!(
                "When {condition}, the argument \"{key}\" is required for tool \"{tool}\" \
                 (detail: {issue}). Provide it and retry."
            );
        }
        if let Some((key, value)) = rest.split_once("_unsupported:") {
            let allowed = self
                .tools
                .get(tool)
                .and_then(|manifest| manifest.input_schema.enum_fields.get(key))
                .map(|values| values.join(", "))
                .unwrap_or_else(|| "the values listed in the tool schema".to_string());
            return format!(
                "The argument \"{key}\" of tool \"{tool}\" does not accept \"{value}\" \
                 (detail: {issue}). Allowed values: {allowed}. Use one of them and retry."
            );
        }
        if let Some(key) = rest.strip_suffix("_must_be_string") {
            return format!(
                "The argument \"{key}\" of tool \"{tool}\" must be a non-empty string \
                 (detail: {issue}). Provide it as text and retry."
            );
        }
        if let Some(key) = rest.strip_suffix("_required") {
            return format!(
                "The required argument \"{key}\" is missing for tool \"{tool}\" (detail: \
                 {issue}). Provide it and retry."
            );
        }
        format!(
            "Invalid input for tool \"{tool}\" (detail: {issue}). Correct the arguments to \
             match the tool schema and retry."
        )
    }

    pub fn native_builtin_tool_definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .values()
            .filter(|manifest| manifest.id != "capmgr" && manifest.binding.binding_type != "mcp")
            .map(native_tool_definition)
            .collect()
    }

    pub fn native_dynamic_tool_definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .values()
            .filter(|manifest| manifest.binding.binding_type == "mcp")
            .map(native_tool_definition)
            .collect()
    }

    /// Native tool-call mode catalog: one summary line per builtin tool. The
    /// full description and parameter schema already travel with the API tool
    /// definitions, so repeating them here would duplicate the single
    /// authoritative carrier. Inline mode keeps the full catalog because there
    /// the prompt is the only carrier. MCP tools stay out of the static prefix
    /// on purpose: their set changes per request and the prefix must stay
    /// cacheable.
    pub(crate) fn render_native_builtin_tool_summaries_markdown(&self) -> String {
        self.tools
            .values()
            .filter(|manifest| manifest.id != "capmgr" && manifest.binding.binding_type != "mcp")
            .map(|manifest| format!("- `{}`: {}", manifest.id, one_line(&manifest.summary)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// MCP tools currently registered, one summary line each, for the
    /// per-request native-mode MCP section.
    pub(crate) fn render_native_mcp_tool_summaries_markdown(&self) -> String {
        self.tools
            .values()
            .filter(|manifest| manifest.binding.binding_type == "mcp")
            .map(|manifest| format!("- `{}`: {}", manifest.id, one_line(&manifest.summary)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn render_tool_catalog_json(&self) -> String {
        serde_json::to_string_pretty(&self.tool_catalog_value())
            .expect("tool catalog must render as JSON")
    }

    pub fn render_tool_catalog_markdown(&self) -> String {
        self.render_tool_catalog_markdown_for_protocol("JSON")
    }

    pub fn render_tool_catalog_markdown_for_protocol(&self, protocol_format: &str) -> String {
        self.render_tool_catalog_markdown_matching(protocol_format, |_| true)
    }

    pub fn render_mcp_tool_catalog_markdown_for_protocol(&self, protocol_format: &str) -> String {
        self.render_tool_catalog_markdown_matching(protocol_format, |manifest| {
            manifest.binding.binding_type == "mcp"
        })
    }

    pub(crate) fn render_static_tool_catalog_markdown_for_protocol(
        &self,
        protocol_format: &str,
    ) -> String {
        self.render_tool_catalog_markdown_matching(protocol_format, |manifest| {
            manifest.binding.binding_type != "mcp"
        })
    }

    fn render_tool_catalog_markdown_matching(
        &self,
        protocol_format: &str,
        include: impl Fn(&ToolManifest) -> bool,
    ) -> String {
        self.tools
            .values()
            // Keep capmgr registered and executable, but do not advertise it
            // to the model as part of the prompt tool catalog.
            .filter(|manifest| manifest.id != "capmgr" && include(manifest))
            .map(|manifest| render_tool_manifest_markdown(manifest, protocol_format))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn enrich_static_prompt(&self, static_prompt: &str) -> String {
        self.enrich_static_prompt_for_protocol(static_prompt, "JSON")
    }

    pub fn enrich_static_prompt_for_protocol(
        &self,
        static_prompt: &str,
        protocol_format: &str,
    ) -> String {
        replace_markdown_placeholder_with_text(
            static_prompt,
            "{{TOOL_CATALOG}}",
            &self.render_static_tool_catalog_markdown_for_protocol(protocol_format),
        )
        .unwrap_or_else(|| static_prompt.to_string())
    }
}

fn render_tool_manifest_markdown(manifest: &ToolManifest, protocol_format: &str) -> String {
    let mut lines = Vec::new();
    lines.push(format!("#### `{}`", manifest.id));
    lines.push(String::new());
    lines.push("**Name**".to_string());
    lines.push(format!(
        "`{}` - {}",
        manifest.id,
        one_line(&manifest.summary)
    ));
    lines.push(String::new());
    lines.push("**Synopsis**".to_string());
    lines.extend(render_synopsis(manifest, protocol_format));
    lines.push(String::new());
    lines.push("**Description**".to_string());
    lines.push(one_line(&manifest.description));
    lines.push(String::new());
    lines.push("**Options**".to_string());
    for (name, property) in &manifest.input_schema.properties {
        lines.push(format!("- `{name}`: {}", property_option_text(property)));
    }
    if !manifest.input_schema.required.is_empty() {
        lines.push(format!(
            "- Required: {}",
            inline_code_list(&manifest.input_schema.required)
        ));
    }
    if !manifest.input_schema.required_any.is_empty() {
        let groups = manifest
            .input_schema
            .required_any
            .iter()
            .map(|group| inline_code_list(group))
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("- Required one of: {groups}"));
    }
    if !manifest.input_schema.required_when.is_empty() {
        let rules = manifest
            .input_schema
            .required_when
            .iter()
            .map(required_when_markdown)
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("- Conditional: {rules}"));
    }
    if !manifest.input_schema.required_any_when.is_empty() {
        let rules = manifest
            .input_schema
            .required_any_when
            .iter()
            .map(required_any_when_markdown)
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("- Conditional one of: {rules}"));
    }
    lines.push(
        "If args do not match this tool spec, runtime asks you to repair the response before executing the tool."
            .to_string(),
    );
    lines.join("\n")
}

fn render_synopsis(manifest: &ToolManifest, protocol_format: &str) -> Vec<String> {
    // The machine-checked example_json is the synopsis source in the author's
    // order; the schema shape line is the fallback without a wrapper key.
    if let Some(items) = manifest.example.as_array() {
        if let Some(element_texts) = split_json_top_level_elements(&manifest.example_text) {
            if items.len() == element_texts.len() && items.iter().all(Value::is_object) {
                return items
                    .iter()
                    .zip(element_texts)
                    .map(|(item, source)| {
                        let rendered =
                            render_protocol_action_synopsis(item, &source, protocol_format)
                                .unwrap_or_else(|| source.clone());
                        format!("`{rendered}`")
                    })
                    .collect();
            }
        }
    }
    if manifest
        .example
        .get(&manifest.id)
        .is_some_and(Value::is_object)
    {
        let source = manifest.example_text.clone();
        let rendered = render_protocol_action_synopsis(&manifest.example, &source, protocol_format)
            .unwrap_or(source);
        return vec![format!("`{rendered}`")];
    }
    vec![format!("`{}`", synopsis_from_schema(manifest))]
}

fn render_protocol_action_synopsis(
    action: &Value,
    source: &str,
    protocol_format: &str,
) -> Option<String> {
    let object = action.as_object()?;
    if object.len() != 1 || !object.values().next()?.is_object() {
        return None;
    }
    if protocol_format.eq_ignore_ascii_case("xml") {
        let (name, input) = object.iter().next()?;
        let mut output = String::new();
        render_xml_synopsis_element(name, input, source, &mut output)?;
        Some(output)
    } else {
        Some(source.to_string())
    }
}

fn render_xml_synopsis_element(
    name: &str,
    value: &Value,
    source: &str,
    output: &mut String,
) -> Option<()> {
    output.push('<');
    output.push_str(name);
    output.push('>');
    match value {
        Value::Object(fields) => {
            let mut fields = fields.iter().collect::<Vec<_>>();
            fields.sort_by_key(|(field, _)| {
                source.find(&format!("\"{field}\"")).unwrap_or(usize::MAX)
            });
            for (field, value) in fields {
                render_xml_synopsis_element(field, value, source, output)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                render_xml_synopsis_element("item", item, source, output)?;
            }
        }
        Value::String(text) => output.push_str(&escape_xml_synopsis_text(text)),
        Value::Number(number) => output.push_str(&number.to_string()),
        Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        Value::Null => {}
    }
    output.push_str("</");
    output.push_str(name);
    output.push('>');
    Some(())
}

fn escape_xml_synopsis_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn synopsis_from_schema(manifest: &ToolManifest) -> String {
    let mut parts = vec![manifest.id.clone()];
    let schema = &manifest.input_schema;
    let mut used = Vec::<String>::new();

    for name in &schema.required {
        if let Some(property) = schema.properties.get(name) {
            parts.push(format!("{name}={}", synopsis_placeholder(property)));
            used.push(name.clone());
        }
    }

    for group in &schema.required_any {
        let alternatives = group
            .iter()
            .filter_map(|name| {
                schema
                    .properties
                    .get(name)
                    .map(|property| format!("{name}={}", synopsis_placeholder(property)))
            })
            .collect::<Vec<_>>();
        if !alternatives.is_empty() {
            parts.push(format!("({})", alternatives.join("|")));
            used.extend(group.iter().cloned());
        }
    }

    for name in schema.properties.keys() {
        if used.iter().any(|used_name| used_name == name) {
            continue;
        }
        if synopsis_omits_optional_field(name) {
            continue;
        }
        if let Some(property) = schema.properties.get(name) {
            parts.push(format!("[{name}={}]", synopsis_placeholder(property)));
        }
    }
    parts.join(" ")
}

fn synopsis_omits_optional_field(_name: &str) -> bool {
    false
}

fn synopsis_placeholder(property: &Value) -> String {
    if let Some(values) = property.get("enum").and_then(Value::as_array) {
        let allowed = values.iter().filter_map(Value::as_str).collect::<Vec<_>>();
        if !allowed.is_empty() {
            return format!("<{}>", allowed.join("|"));
        }
    }
    match property
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("value")
    {
        "string" => "<string>".to_string(),
        "integer" | "number" => "<n>".to_string(),
        "boolean" => "<true|false>".to_string(),
        "array" => "<list>".to_string(),
        "object" => "<object>".to_string(),
        other => format!("<{other}>"),
    }
}

fn property_option_text(property: &Value) -> String {
    let mut text = format!("Type: {}.", concise_schema_shape(property, 0));
    if let Some(description) = property
        .get("description")
        .and_then(Value::as_str)
        .map(one_line)
        .filter(|description| !description.is_empty())
    {
        text.push(' ');
        text.push_str(&description);
    }
    if let Some(values) = property.get("enum").and_then(Value::as_array) {
        let allowed = values
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !allowed.is_empty() {
            text.push_str(&format!(" Allowed: {}.", inline_code_list(&allowed)));
        }
    }
    text
}

fn concise_schema_shape(schema: &Value, depth: usize) -> String {
    if depth >= 3 {
        return schema_type_names(schema).join(" | ");
    }
    let types = schema_type_names(schema);
    if types.len() != 1 {
        return types.join(" | ");
    }
    match types[0].as_str() {
        "array" => schema
            .get("prefixItems")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .map(|items| {
                format!(
                    "tuple<{}>",
                    items
                        .iter()
                        .map(|item| concise_schema_shape(item, depth + 1))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .or_else(|| {
                schema
                    .get("items")
                    .map(|items| format!("array<{}>", concise_schema_shape(items, depth + 1)))
            })
            .unwrap_or_else(|| "array".to_string()),
        "object" => {
            let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
                return schema
                    .get("additionalProperties")
                    .filter(|value| value.is_object())
                    .map(|value| {
                        format!("object<string, {}>", concise_schema_shape(value, depth + 1))
                    })
                    .unwrap_or_else(|| "object".to_string());
            };
            let mut fields = properties
                .iter()
                .take(6)
                .map(|(name, value)| format!("{name}: {}", concise_schema_shape(value, depth + 1)))
                .collect::<Vec<_>>();
            if properties.len() > fields.len() {
                fields.push("…".to_string());
            }
            format!("object {{{}}}", fields.join(", "))
        }
        other => other.to_string(),
    }
}

fn schema_type_names(schema: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(name) = schema.get("type").and_then(Value::as_str) {
        names.push(name.to_string());
    } else if let Some(types) = schema.get("type").and_then(Value::as_array) {
        names.extend(types.iter().filter_map(Value::as_str).map(str::to_string));
    } else {
        for alternatives in ["anyOf", "oneOf"] {
            if let Some(items) = schema.get(alternatives).and_then(Value::as_array) {
                for item in items {
                    for name in schema_type_names(item) {
                        if !names.contains(&name) {
                            names.push(name);
                        }
                    }
                }
            }
        }
    }
    if names.is_empty() {
        let values = schema
            .get("const")
            .into_iter()
            .chain(
                schema
                    .get("enum")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
            .collect::<Vec<_>>();
        for value in values {
            let name = match value {
                Value::Null => "null",
                Value::Bool(_) => "boolean",
                Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
                Value::Number(_) => "number",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => "object",
            };
            if !names.iter().any(|existing| existing == name) {
                names.push(name.to_string());
            }
        }
    }
    if names.is_empty() {
        if schema.get("properties").is_some() || schema.get("additionalProperties").is_some() {
            names.push("object".to_string());
        } else if schema.get("items").is_some() || schema.get("prefixItems").is_some() {
            names.push("array".to_string());
        } else {
            names.push("string".to_string());
        }
    }
    names
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// MCP tool definitions carry no summary field of their own, so the one-line
/// catalog entry is the first sentence of the advertised description, bounded
/// to keep the prompt list compact. The full description is still delivered
/// once through the API tool definition.
fn mcp_tool_summary(description: &str) -> String {
    const MAX_CHARS: usize = 160;
    let text = one_line(description);
    if text.is_empty() {
        return "MCP tool".to_string();
    }
    let sentence = text.find(". ").map_or(text.as_str(), |end| &text[..=end]);
    if sentence.chars().count() <= MAX_CHARS {
        return sentence.to_string();
    }
    let truncated = sentence.chars().take(MAX_CHARS).collect::<String>();
    format!("{}…", truncated.trim_end())
}

fn inline_code_list(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("`{}`", item))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Compact a raw JSON document to one line, preserving author key order and
/// string contents verbatim (serde_json Map is order-sensitive to insertion).
fn compact_json_text(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut in_string = false;
    let mut escaped = false;
    for ch in raw.chars() {
        if in_string {
            output.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                output.push(ch);
            }
            c if c.is_whitespace() => {}
            c => output.push(c),
        }
    }
    output
}

/// Split a compacted JSON array document into the compacted text of each
/// top-level element, preserving the author's element and key order. Returns
/// None for non-array documents and any malformed or empty array.
fn split_json_top_level_elements(raw: &str) -> Option<Vec<String>> {
    let text = raw.trim();
    if !text.starts_with('[') || !text.ends_with(']') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut start: Option<usize> = None;
    let mut elements = Vec::new();
    for (index, ch) in text.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => {
                depth += 1;
                if depth == 2 && start.is_none() {
                    start = Some(index);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    let from = start.take()?;
                    elements.push(compact_json_text(&text[from..=index]));
                }
            }
            _ => {}
        }
    }
    if depth != 0 || in_string || elements.is_empty() {
        return None;
    }
    Some(elements)
}

fn parse_tool_manifest(raw: &str) -> Result<ToolManifest, String> {
    let mut top = BTreeMap::<String, String>::new();
    let mut input_properties = BTreeMap::<String, Value>::new();
    let mut required = Vec::<String>::new();
    let mut required_any = Vec::<Vec<String>>::new();
    let mut required_when = Vec::<CapabilityRequiredWhen>::new();
    let mut required_any_when = Vec::<CapabilityRequiredWhen>::new();
    let mut enum_fields = BTreeMap::<String, Vec<String>>::new();
    let mut prompt_description = String::new();
    let mut input_schema_json = String::new();
    let mut example_json = String::new();
    let mut section: Option<&str> = None;

    for line in raw.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line == "description: |" {
            section = Some("description");
            continue;
        }
        if line.starts_with("prompt_synopsis:")
            || line.starts_with("prompt_input:")
            || line.starts_with("prompt_result:")
        {
            // The manifest contract is description + input_schema + example.
            return Err(format!("removed_prompt_field:{line}"));
        }
        if line == "input_properties:" {
            section = Some("input_properties");
            continue;
        }
        if line == "input_schema: |" {
            section = Some("input_schema");
            continue;
        }
        if line == "example_json: |" {
            section = Some("example_json");
            continue;
        }
        if line == "required:" {
            section = Some("required");
            continue;
        }
        if line == "required_any:" {
            section = Some("required_any");
            continue;
        }
        if line == "required_when:" {
            section = Some("required_when");
            continue;
        }
        if line == "required_any_when:" {
            section = Some("required_any_when");
            continue;
        }
        if line == "enum_fields:" {
            section = Some("enum_fields");
            continue;
        }
        match section {
            Some("description") if line.starts_with("  ") => {
                if !prompt_description.is_empty() {
                    prompt_description.push('\n');
                }
                prompt_description.push_str(line.trim());
            }
            Some("example_json") if line.starts_with("  ") => {
                example_json.push_str(line.strip_prefix("  ").unwrap_or(line));
                example_json.push('\n');
            }
            Some("input_schema") if line.starts_with("  ") => {
                input_schema_json.push_str(line.strip_prefix("  ").unwrap_or(line));
                input_schema_json.push('\n');
            }
            Some("input_properties") if line.starts_with("  ") => {
                let trimmed = line.trim();
                let Some((key, value)) = trimmed.split_once(':') else {
                    return Err(format!("input_property_must_use_key_colon_value:{trimmed}"));
                };
                input_properties.insert(
                    key.trim().to_string(),
                    Value::String(value.trim().to_string()),
                );
            }
            Some("required") if line.starts_with("  - ") => {
                let key = line.trim_start().trim_start_matches("- ").trim();
                if key.is_empty() {
                    return Err("required_field_empty".to_string());
                }
                required.push(key.to_string());
            }
            Some("required_any") if line.starts_with("  - ") => {
                let group = line
                    .trim_start()
                    .trim_start_matches("- ")
                    .split('|')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if group.len() < 2 {
                    return Err("required_any_group_needs_at_least_two_fields".to_string());
                }
                required_any.push(group);
            }
            Some("required_when") | Some("required_any_when") if line.starts_with("  ") => {
                let trimmed = line.trim();
                let Some((condition, fields)) = trimmed.split_once(':') else {
                    return Err(format!(
                        "{}_must_use_condition_colon_fields:{trimmed}",
                        section.unwrap_or("required_when")
                    ));
                };
                let Some((field, values)) = condition.split_once('=') else {
                    return Err(format!(
                        "{}_condition_must_use_equals:{condition}",
                        section.unwrap_or("required_when")
                    ));
                };
                let values = values
                    .split('|')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(|value| value.to_lowercase())
                    .collect::<Vec<_>>();
                let required = fields
                    .split(',')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if field.trim().is_empty() || values.is_empty() || required.is_empty() {
                    return Err(format!(
                        "{}_invalid:{trimmed}",
                        section.unwrap_or("required_when")
                    ));
                }
                let rule = CapabilityRequiredWhen {
                    field: field.trim().to_string(),
                    values,
                    required,
                    conditions: BTreeMap::new(),
                };
                if section == Some("required_any_when") {
                    required_any_when.push(rule);
                } else {
                    required_when.push(rule);
                }
            }
            Some("enum_fields") if line.starts_with("  ") => {
                let trimmed = line.trim();
                let Some((key, values)) = trimmed.split_once(':') else {
                    return Err(format!("enum_field_must_use_key_colon_value:{trimmed}"));
                };
                let allowed = values
                    .split('|')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(|value| value.to_lowercase())
                    .collect::<Vec<_>>();
                if key.trim().is_empty() || allowed.is_empty() {
                    return Err(format!("enum_field_invalid:{trimmed}"));
                }
                enum_fields.insert(key.trim().to_string(), allowed);
            }
            _ if !line.starts_with(' ') => {
                section = None;
                let Some((key, value)) = line.split_once(':') else {
                    return Err(format!("top_level_key_must_use_colon:{line}"));
                };
                top.insert(key.trim().to_string(), value.trim().to_string());
            }
            _ => {
                return Err(format!("unsupported_manifest_line:{line}"));
            }
        }
    }

    let id = required_top(&top, "id")?;
    let example = serde_json::from_str(example_json.trim())
        .map_err(|err| format!("{id}:example_json_invalid:{err}"))?;
    let example_text = compact_json_text(example_json.trim());
    let input_schema = if input_schema_json.trim().is_empty() {
        let mut schema = CapabilityInputSchema {
            schema_type: "object".to_string(),
            required,
            required_any,
            required_when,
            required_any_when,
            enum_fields,
            properties: input_properties,
            provider_schema: Value::Null,
        };
        schema.provider_schema = base_provider_schema_value(&schema);
        schema
    } else {
        parse_input_schema_json(&id, input_schema_json.trim())?
    };
    Ok(ToolManifest {
        kind: required_top(&top, "kind")?,
        id,
        binding: CapabilityBinding {
            binding_type: required_top(&top, "binding_type")?,
            name: required_top(&top, "binding_name")?,
            command_path: None,
        },
        requires_host: optional_top(&top, "requires_host"),
        summary: required_top(&top, "summary")?,
        description: prompt_description,
        input_schema,
        example,
        example_text,
    })
}

fn parse_input_schema_json(tool_id: &str, raw: &str) -> Result<CapabilityInputSchema, String> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| format!("{tool_id}:input_schema_json_invalid:{err}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("{tool_id}:input_schema_must_be_object"))?;
    let schema_type = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("object")
        .to_string();
    let properties = object
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{tool_id}:input_schema_properties_required"))?
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    let required = parse_string_array_field(object.get("required"), tool_id, "required")?;
    let required_any =
        parse_string_array_groups_field(object.get("x-required-any"), tool_id, "x-required-any")?;
    let required_when =
        parse_required_when_field(object.get("x-required-when"), tool_id, "x-required-when")?;
    let required_any_when = parse_required_when_field(
        object.get("x-required-any-when"),
        tool_id,
        "x-required-any-when",
    )?;
    let enum_fields = enum_fields_from_properties(&properties);
    Ok(CapabilityInputSchema {
        schema_type,
        required,
        required_any,
        required_when,
        required_any_when,
        enum_fields,
        properties,
        provider_schema: value,
    })
}

fn parse_string_array_field(
    value: Option<&Value>,
    tool_id: &str,
    field: &str,
) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(format!("{tool_id}:{field}_must_be_array"));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{tool_id}:{field}_item_must_be_string"))
        })
        .collect()
}

fn parse_string_array_groups_field(
    value: Option<&Value>,
    tool_id: &str,
    field: &str,
) -> Result<Vec<Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(groups) = value.as_array() else {
        return Err(format!("{tool_id}:{field}_must_be_array"));
    };
    let mut parsed = Vec::new();
    for group in groups {
        let Some(items) = group.as_array() else {
            return Err(format!("{tool_id}:{field}_group_must_be_array"));
        };
        let fields = items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| format!("{tool_id}:{field}_item_must_be_string"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if fields.len() < 2 {
            return Err(format!("{tool_id}:{field}_group_needs_at_least_two_fields"));
        }
        parsed.push(fields);
    }
    Ok(parsed)
}

fn parse_required_when_field(
    value: Option<&Value>,
    tool_id: &str,
    field: &str,
) -> Result<Vec<CapabilityRequiredWhen>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(format!("{tool_id}:{field}_must_be_array"));
    };
    let mut parsed = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            return Err(format!("{tool_id}:{field}_item_must_be_object"));
        };
        let condition_field = object
            .get("field")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let values = parse_string_array_field(object.get("values"), tool_id, "values")?
            .into_iter()
            .map(|value| value.to_lowercase())
            .collect::<Vec<_>>();
        let conditions = parse_required_when_conditions(object.get("when"), tool_id, field)?;
        let required = parse_string_array_field(object.get("required"), tool_id, "required")?;
        if condition_field.is_none() && conditions.is_empty() {
            return Err(format!("{tool_id}:{field}_condition_required"));
        }
        if condition_field.is_some() && values.is_empty() {
            return Err(format!("{tool_id}:{field}_values_required"));
        }
        if required.is_empty() {
            return Err(format!("{tool_id}:{field}_values_and_required_required"));
        }
        parsed.push(CapabilityRequiredWhen {
            field: condition_field.unwrap_or_default(),
            values,
            required,
            conditions,
        });
    }
    Ok(parsed)
}

fn parse_required_when_conditions(
    value: Option<&Value>,
    tool_id: &str,
    field: &str,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    let Some(object) = value.as_object() else {
        return Err(format!("{tool_id}:{field}_when_must_be_object"));
    };
    let mut conditions = BTreeMap::new();
    for (key, raw_values) in object {
        let values = if let Some(text) = raw_values.as_str() {
            vec![text.trim().to_lowercase()]
        } else {
            parse_string_array_field(Some(raw_values), tool_id, "when")?
                .into_iter()
                .map(|value| value.to_lowercase())
                .collect::<Vec<_>>()
        };
        let values = values
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        if values.is_empty() {
            return Err(format!("{tool_id}:{field}_when_values_required:{key}"));
        }
        conditions.insert(key.trim().to_string(), values);
    }
    Ok(conditions)
}

fn enum_fields_from_properties(
    properties: &BTreeMap<String, Value>,
) -> BTreeMap<String, Vec<String>> {
    let mut enum_fields = BTreeMap::new();
    for (key, value) in properties {
        let Some(items) = value.get("enum").and_then(Value::as_array) else {
            continue;
        };
        let allowed = items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| text.to_lowercase())
            .collect::<Vec<_>>();
        if !allowed.is_empty() {
            enum_fields.insert(key.clone(), allowed);
        }
    }
    enum_fields
}

fn is_missing_input_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        Some(Value::Object(object)) => object.is_empty(),
        Some(Value::Bool(_)) | Some(Value::Number(_)) => false,
    }
}

fn required_when_matches(rule: &CapabilityRequiredWhen, input: &Value) -> bool {
    if !rule.field.is_empty() {
        let Some(value) = input.get(&rule.field).and_then(Value::as_str) else {
            return false;
        };
        let normalized = value.trim().to_lowercase();
        if !allowed_values_match(&rule.values, &normalized) {
            return false;
        }
    }
    for (field, allowed_values) in &rule.conditions {
        let Some(value) = input.get(field).and_then(Value::as_str) else {
            return false;
        };
        let normalized = value.trim().to_lowercase();
        if !allowed_values_match(allowed_values, &normalized) {
            return false;
        }
    }
    true
}

fn allowed_values_match(allowed_values: &[String], normalized: &str) -> bool {
    allowed_values
        .iter()
        .any(|allowed| allowed == "*" || allowed == normalized)
}

fn required_when_error(key: &str, rule: &CapabilityRequiredWhen, input: &Value) -> String {
    if !rule.conditions.is_empty() {
        let condition = rule
            .conditions
            .iter()
            .map(|(field, values)| {
                let value = input
                    .get(field)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| values.first().map(String::as_str).unwrap_or(""));
                format!("{field}={value}")
            })
            .collect::<Vec<_>>()
            .join(",");
        return format!("input.{key}_required_when_{condition}");
    }
    let value = input
        .get(&rule.field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| rule.values.first().map(String::as_str).unwrap_or(""));
    format!("input.{key}_required_when_{}={value}", rule.field)
}

fn required_any_when_error(rule: &CapabilityRequiredWhen, input: &Value) -> String {
    let fields = rule.required.join("|");
    if !rule.conditions.is_empty() {
        let condition = rule
            .conditions
            .iter()
            .map(|(field, values)| {
                let value = input
                    .get(field)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| values.first().map(String::as_str).unwrap_or(""));
                format!("{field}={value}")
            })
            .collect::<Vec<_>>()
            .join(",");
        return format!("input.any_required_when_{fields}_when_{condition}");
    }
    let value = input
        .get(&rule.field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| rule.values.first().map(String::as_str).unwrap_or(""));
    format!(
        "input.any_required_when_{fields}_when_{}={value}",
        rule.field
    )
}

fn parse_skill_manifest(raw: &str, body: &str) -> Result<SkillManifest, String> {
    let mut top = BTreeMap::<String, String>::new();
    let mut when_to_use = String::new();
    let mut section: Option<&str> = None;

    for line in raw.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line == "when_to_use: |" {
            section = Some("when_to_use");
            continue;
        }
        match section {
            Some("when_to_use") if line.starts_with("  ") => {
                if !when_to_use.is_empty() {
                    when_to_use.push('\n');
                }
                when_to_use.push_str(line.trim());
            }
            _ if !line.starts_with(' ') => {
                section = None;
                let Some((key, value)) = line.split_once(':') else {
                    return Err(format!("top_level_key_must_use_colon:{line}"));
                };
                top.insert(key.trim().to_string(), value.trim().to_string());
            }
            _ => {
                return Err(format!("unsupported_skill_manifest_line:{line}"));
            }
        }
    }

    Ok(SkillManifest {
        kind: required_top(&top, "kind")?,
        id: required_top(&top, "id")?,
        title: required_top(&top, "title")?,
        summary: required_top(&top, "summary")?,
        when_to_use,
        entry: required_top(&top, "entry")?,
        body: body.trim().to_string(),
    })
}

fn required_top(top: &BTreeMap<String, String>, key: &str) -> Result<String, String> {
    top.get(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{key}_required"))
}

fn optional_top(top: &BTreeMap<String, String>, key: &str) -> Option<String> {
    top.get(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn json_object(items: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut object = Map::new();
    for (key, value) in items {
        object.insert(key.to_string(), value);
    }
    Value::Object(object)
}

fn required_when_value(rule: &CapabilityRequiredWhen) -> Value {
    let mut object = Map::new();
    if !rule.field.is_empty() {
        object.insert("field".to_string(), Value::String(rule.field.clone()));
        object.insert(
            "values".to_string(),
            Value::Array(rule.values.iter().cloned().map(Value::String).collect()),
        );
    }
    if !rule.conditions.is_empty() {
        let mut when = Map::new();
        for (field, values) in &rule.conditions {
            when.insert(
                field.clone(),
                Value::Array(values.iter().cloned().map(Value::String).collect()),
            );
        }
        object.insert("when".to_string(), Value::Object(when));
    }
    object.insert(
        "required".to_string(),
        Value::Array(rule.required.iter().cloned().map(Value::String).collect()),
    );
    Value::Object(object)
}

fn required_when_markdown(rule: &CapabilityRequiredWhen) -> String {
    let condition = if !rule.conditions.is_empty() {
        let mut conditions = rule.conditions.iter().collect::<Vec<_>>();
        conditions.sort_by_key(|(field, _)| condition_field_order(field));
        conditions
            .into_iter()
            .map(|(field, values)| format!("{field}={}", pipe_values(values)))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("{}={}", rule.field, pipe_values(&rule.values))
    };
    format!("({condition}) requires {}", rule.required.join(", "))
}

fn required_any_when_markdown(rule: &CapabilityRequiredWhen) -> String {
    let condition = if !rule.conditions.is_empty() {
        let mut conditions = rule.conditions.iter().collect::<Vec<_>>();
        conditions.sort_by_key(|(field, _)| condition_field_order(field));
        conditions
            .into_iter()
            .map(|(field, values)| format!("{field}={}", pipe_values(values)))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("{}={}", rule.field, pipe_values(&rule.values))
    };
    format!("({condition}) requires one of {}", rule.required.join("|"))
}

fn pipe_values(values: &[String]) -> String {
    values.join("|")
}

fn condition_field_order(field: &str) -> (usize, &str) {
    let rank = match field {
        "type" => 0,
        "op" => 1,
        "kind" => 2,
        _ => 3,
    };
    (rank, field)
}

fn input_schema_value(schema: &CapabilityInputSchema) -> Value {
    let mut object = schema
        .provider_schema
        .as_object()
        .cloned()
        .unwrap_or_else(|| {
            base_provider_schema_value(schema)
                .as_object()
                .cloned()
                .unwrap_or_default()
        });
    object.remove("x-required-any");
    object.remove("x-required-when");
    object.remove("x-required-any-when");
    if !schema.required_any.is_empty() {
        object.insert(
            "required_any".to_string(),
            Value::Array(
                schema
                    .required_any
                    .iter()
                    .map(|group| Value::Array(group.iter().cloned().map(Value::String).collect()))
                    .collect(),
            ),
        );
    }
    if !schema.required_when.is_empty() {
        object.insert(
            "required_when".to_string(),
            Value::Array(
                schema
                    .required_when
                    .iter()
                    .map(required_when_value)
                    .collect(),
            ),
        );
    }
    if !schema.required_any_when.is_empty() {
        object.insert(
            "required_any_when".to_string(),
            Value::Array(
                schema
                    .required_any_when
                    .iter()
                    .map(required_when_value)
                    .collect(),
            ),
        );
    }
    Value::Object(object)
}

fn base_provider_schema_value(schema: &CapabilityInputSchema) -> Value {
    let mut object = Map::new();
    object.insert(
        "type".to_string(),
        Value::String(schema.schema_type.clone()),
    );
    object.insert(
        "properties".to_string(),
        Value::Object(
            schema
                .properties
                .iter()
                .map(|(key, value)| (key.clone(), normalize_provider_schema(value)))
                .collect(),
        ),
    );
    if !schema.required.is_empty() {
        object.insert(
            "required".to_string(),
            Value::Array(schema.required.iter().cloned().map(Value::String).collect()),
        );
    }
    Value::Object(object)
}

fn provider_input_schema_value(schema: &CapabilityInputSchema) -> Value {
    let source = if schema.provider_schema.is_object() {
        schema.provider_schema.clone()
    } else {
        base_provider_schema_value(schema)
    };
    let mut object = normalize_provider_schema(&source)
        .as_object()
        .cloned()
        .unwrap_or_default();
    object.remove("x-required-any");
    object.remove("x-required-when");
    object.remove("x-required-any-when");

    let mut all_of = object
        .remove("allOf")
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    for group in &schema.required_any {
        all_of.push(json_object([(
            "anyOf",
            Value::Array(
                group
                    .iter()
                    .map(|field| {
                        json_object([(
                            "required",
                            Value::Array(vec![Value::String(field.clone())]),
                        )])
                    })
                    .collect(),
            ),
        )]));
    }
    for rule in &schema.required_when {
        all_of.push(provider_conditional_schema(rule, false));
    }
    for rule in &schema.required_any_when {
        all_of.push(provider_conditional_schema(rule, true));
    }
    if !all_of.is_empty() {
        object.insert("allOf".to_string(), Value::Array(all_of));
    }
    optimize_provider_schema(Value::Object(object))
}

fn provider_conditional_schema(rule: &CapabilityRequiredWhen, any_required: bool) -> Value {
    let mut conditions = rule.conditions.clone();
    if !rule.field.trim().is_empty() && !rule.values.is_empty() {
        conditions.insert(rule.field.clone(), rule.values.clone());
    }
    let if_properties = conditions
        .into_iter()
        .map(|(field, values)| {
            // Some OpenAI-compatible gateways reject JSON Schema `const` even
            // though they accept the equivalent single-value `enum`.
            let condition = json_object([
                (
                    "enum",
                    Value::Array(values.into_iter().map(Value::String).collect()),
                ),
                ("type", Value::String("string".to_string())),
            ]);
            (field, condition)
        })
        .collect::<Map<_, _>>();
    let condition_fields = if_properties
        .keys()
        .cloned()
        .map(Value::String)
        .collect::<Vec<_>>();
    let then_schema = if any_required {
        json_object([(
            "anyOf",
            Value::Array(
                rule.required
                    .iter()
                    .map(|field| {
                        json_object([(
                            "required",
                            Value::Array(vec![Value::String(field.clone())]),
                        )])
                    })
                    .collect(),
            ),
        )])
    } else {
        json_object([(
            "required",
            Value::Array(rule.required.iter().cloned().map(Value::String).collect()),
        )])
    };
    json_object([
        (
            "if",
            json_object([
                ("properties", Value::Object(if_properties)),
                ("required", Value::Array(condition_fields)),
            ]),
        ),
        ("then", then_schema),
    ])
}

fn normalize_provider_schema(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut normalized = object
                .iter()
                .map(|(key, value)| (key.clone(), normalize_provider_schema(value)))
                .collect::<Map<_, _>>();
            if let Some(Value::String(schema_type)) = normalized.get_mut("type") {
                let replacement = match schema_type.as_str() {
                    ">0 integer" | ">=0 integer" => Some("integer"),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    *schema_type = replacement.to_string();
                }
            }
            if let Some(constant) = normalized.remove("const") {
                normalized.insert("enum".to_string(), Value::Array(vec![constant]));
            }
            Value::Object(normalized)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize_provider_schema).collect()),
        _ => value.clone(),
    }
}

fn validate_manifest(manifest: &ToolManifest) -> Result<(), String> {
    if (manifest.id == "wait_event") != (manifest.binding.name == "wait_event") {
        return Err("wait_event_reserved_builtin".to_string());
    }
    if manifest.kind != "tool" {
        return Err(format!("{}:kind_must_be_tool", manifest.id));
    }
    if manifest.id.trim().is_empty() {
        return Err("tool_id_required".to_string());
    }
    if manifest.binding.binding_type != "builtin" {
        return Err(format!("{}:unsupported_binding_type", manifest.id));
    }
    if manifest.binding.name.trim().is_empty() {
        return Err(format!("{}:binding_name_required", manifest.id));
    }
    if !crate::tool_registry::BUILTIN_TOOL_BINDINGS.contains(&manifest.binding.name.as_str()) {
        return Err(format!("{}:unsupported_builtin_binding", manifest.id));
    }
    validate_host_requirement(manifest)?;
    if manifest.description.trim().is_empty() {
        return Err(format!("{}:description_required", manifest.id));
    }
    if manifest.input_schema.schema_type != "object" {
        return Err(format!("{}:input_schema_must_be_object", manifest.id));
    }
    for key in manifest.input_schema.enum_fields.keys() {
        if !input_property_declared(&manifest.input_schema.properties, key) {
            return Err(format!("{}:enum_field_without_property:{key}", manifest.id));
        }
    }
    validate_manifest_rule_fields(manifest)?;
    if !example_payload_is_valid(&manifest.example) {
        return Err(format!("{}:example_must_be_object", manifest.id));
    }
    Ok(())
}

/// A tool example payload is either one wrapper object keyed by the tool id
/// or a non-empty array of such objects.
fn example_payload_is_valid(value: &Value) -> bool {
    value.is_object()
        || value
            .as_array()
            .is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_object))
}

fn validate_overlay_manifest(
    manifest: &mut ToolManifest,
    overlay_dir: &Path,
) -> Result<(), String> {
    if manifest.id == "wait_event"
        || (manifest.binding.binding_type == "builtin" && manifest.binding.name == "wait_event")
    {
        return Err("wait_event_reserved_builtin".to_string());
    }
    if manifest.kind != "tool" {
        return Err(format!("{}:kind_must_be_tool", manifest.id));
    }
    if manifest.id.trim().is_empty() {
        return Err("tool_id_required".to_string());
    }
    if manifest.binding.name.trim().is_empty() {
        return Err(format!("{}:binding_name_required", manifest.id));
    }
    validate_host_requirement(manifest)?;
    match manifest.binding.binding_type.as_str() {
        "builtin" => {
            if !crate::tool_registry::BUILTIN_TOOL_BINDINGS
                .contains(&manifest.binding.name.as_str())
            {
                return Err(format!("{}:unsupported_builtin_binding", manifest.id));
            }
        }
        "command" => {
            let path = normalize_child_path(overlay_dir, &manifest.binding.name)?;
            if !path.is_file() {
                return Err(format!("{}:command_binding_not_file", manifest.id));
            }
            manifest.binding.command_path = Some(path);
        }
        _ => return Err(format!("{}:unsupported_binding_type", manifest.id)),
    }
    if manifest.description.trim().is_empty() {
        return Err(format!("{}:description_required", manifest.id));
    }
    if manifest.input_schema.schema_type != "object" {
        return Err(format!("{}:input_schema_must_be_object", manifest.id));
    }
    for key in manifest.input_schema.enum_fields.keys() {
        if !input_property_declared(&manifest.input_schema.properties, key) {
            return Err(format!("{}:enum_field_without_property:{key}", manifest.id));
        }
    }
    validate_manifest_rule_fields(manifest)?;
    if !example_payload_is_valid(&manifest.example) {
        return Err(format!("{}:example_must_be_object", manifest.id));
    }
    Ok(())
}

fn validate_skill_manifest(manifest: &SkillManifest) -> Result<(), String> {
    if manifest.kind != "skill" {
        return Err(format!("{}:kind_must_be_skill", manifest.id));
    }
    if manifest.id.trim().is_empty() {
        return Err("skill_id_required".to_string());
    }
    if manifest.title.trim().is_empty() {
        return Err(format!("{}:title_required", manifest.id));
    }
    if manifest.summary.trim().is_empty() {
        return Err(format!("{}:summary_required", manifest.id));
    }
    if manifest.when_to_use.trim().is_empty() {
        return Err(format!("{}:when_to_use_required", manifest.id));
    }
    if manifest.entry.trim().is_empty() {
        return Err(format!("{}:entry_required", manifest.id));
    }
    if manifest.body.trim().is_empty() {
        return Err(format!("{}:body_required", manifest.id));
    }
    Ok(())
}

fn input_property_declared(properties: &BTreeMap<String, Value>, key: &str) -> bool {
    properties.contains_key(key) || properties.contains_key(&format!("{key}?"))
}

fn validate_host_requirement(manifest: &ToolManifest) -> Result<(), String> {
    match manifest.requires_host.as_deref() {
        None
        | Some("local_command_execution")
        | Some("bash_execution")
        | Some("powershell_execution") => Ok(()),
        Some(requirement) => Err(format!(
            "{}:unsupported_requires_host:{requirement}",
            manifest.id
        )),
    }
}

fn validate_manifest_rule_fields(manifest: &ToolManifest) -> Result<(), String> {
    for group in &manifest.input_schema.required_any {
        for key in group {
            if !input_property_declared(&manifest.input_schema.properties, key) {
                return Err(format!(
                    "{}:required_any_without_property:{key}",
                    manifest.id
                ));
            }
        }
    }
    for rule in &manifest.input_schema.required_when {
        if !rule.field.is_empty()
            && !input_property_declared(&manifest.input_schema.properties, &rule.field)
        {
            return Err(format!(
                "{}:required_when_field_without_property:{}",
                manifest.id, rule.field
            ));
        }
        for key in rule.conditions.keys() {
            if !input_property_declared(&manifest.input_schema.properties, key) {
                return Err(format!(
                    "{}:required_when_condition_without_property:{key}",
                    manifest.id
                ));
            }
        }
        for key in &rule.required {
            if !input_property_declared(&manifest.input_schema.properties, key) {
                return Err(format!(
                    "{}:required_when_required_without_property:{key}",
                    manifest.id
                ));
            }
        }
    }
    for rule in &manifest.input_schema.required_any_when {
        if !rule.field.is_empty()
            && !input_property_declared(&manifest.input_schema.properties, &rule.field)
        {
            return Err(format!(
                "{}:required_any_when_field_without_property:{}",
                manifest.id, rule.field
            ));
        }
        for key in rule.conditions.keys() {
            if !input_property_declared(&manifest.input_schema.properties, key) {
                return Err(format!(
                    "{}:required_any_when_condition_without_property:{key}",
                    manifest.id
                ));
            }
        }
        for key in &rule.required {
            if !input_property_declared(&manifest.input_schema.properties, key) {
                return Err(format!(
                    "{}:required_any_when_required_without_property:{key}",
                    manifest.id
                ));
            }
        }
    }
    Ok(())
}

fn sorted_files_with_extension(dir: &Path, extension: &str) -> Result<Vec<PathBuf>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !dir.is_dir() {
        return Err(format!(
            "capability_subpath_not_directory:{}",
            dir.display()
        ));
    }
    let mut paths = Vec::new();
    for entry in
        fs::read_dir(dir).map_err(|err| format!("read_dir_failed:{}:{err}", dir.display()))?
    {
        let path = entry
            .map_err(|err| format!("read_dir_entry_failed:{}:{err}", dir.display()))?
            .path();
        if path.is_file()
            && path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value == extension)
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn sorted_dirs(dir: &Path) -> Result<Vec<PathBuf>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !dir.is_dir() {
        return Err(format!(
            "capability_subpath_not_directory:{}",
            dir.display()
        ));
    }
    let mut paths = Vec::new();
    for entry in
        fs::read_dir(dir).map_err(|err| format!("read_dir_failed:{}:{err}", dir.display()))?
    {
        let path = entry
            .map_err(|err| format!("read_dir_entry_failed:{}:{err}", dir.display()))?
            .path();
        if path.is_dir() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn skill_entry_from_manifest(raw: &str) -> Result<String, String> {
    let mut top = BTreeMap::<String, String>::new();
    let mut section: Option<&str> = None;
    for line in raw.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line == "when_to_use: |" {
            section = Some("when_to_use");
            continue;
        }
        match section {
            Some("when_to_use") if line.starts_with("  ") => {}
            _ if !line.starts_with(' ') => {
                section = None;
                let Some((key, value)) = line.split_once(':') else {
                    return Err(format!("top_level_key_must_use_colon:{line}"));
                };
                top.insert(key.trim().to_string(), value.trim().to_string());
            }
            _ => return Err(format!("unsupported_skill_manifest_line:{line}")),
        }
    }
    required_top(&top, "entry")
}

fn normalize_child_path(parent: &Path, child: &str) -> Result<PathBuf, String> {
    let path = Path::new(child);
    if path.is_absolute()
        || child
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!("invalid_relative_resource_path:{child}"));
    }
    Ok(parent.join(path))
}

#[cfg(test)]
#[path = "../tests/unit/capability_tests.rs"]
mod tests;
