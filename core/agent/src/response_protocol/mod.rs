pub mod json_suite;
pub mod xml_suite;

use serde_json::Value;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::capability::CapabilityRegistry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptDeltaBoundary {
    Bracketed,
    XmlElement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptRoleBoundary {
    MarkdownHeading,
    XmlElement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptBoundarySpec {
    pub static_begin: &'static str,
    pub static_end: &'static str,
    pub delta_boundary: PromptDeltaBoundary,
    pub role_boundary: PromptRoleBoundary,
    pub user_role: &'static str,
    pub runtime_role: &'static str,
    pub assistant_role: &'static str,
}

pub const BRACKETED_PROMPT_BOUNDARIES: PromptBoundarySpec = PromptBoundarySpec {
    static_begin: "[BEGIN SYSTEM PROMPT]",
    static_end: "[END SYSTEM PROMPT]",
    delta_boundary: PromptDeltaBoundary::Bracketed,
    role_boundary: PromptRoleBoundary::MarkdownHeading,
    user_role: "USER",
    runtime_role: "RUNTIME",
    assistant_role: "ASSISTANT",
};

pub const XML_PROMPT_BOUNDARIES: PromptBoundarySpec = PromptBoundarySpec {
    static_begin: "<Timem System Prompt>",
    static_end: "</Timem System Prompt>",
    delta_boundary: PromptDeltaBoundary::XmlElement,
    role_boundary: PromptRoleBoundary::XmlElement,
    user_role: "USER",
    runtime_role: "RUNTIME",
    assistant_role: "ASSISTANT",
};

pub const KNOWN_PROMPT_BOUNDARIES: &[PromptBoundarySpec] =
    &[BRACKETED_PROMPT_BOUNDARIES, XML_PROMPT_BOUNDARIES];

pub(crate) const RESIDENT_HEADER: &str = "RESIDENT DELTA: ";
const RESIDENT_NAMES: [&str; crate::PROMPT_RESIDENT_SLOT_IDS.len()] = [
    "user's additional system prompt",
    "team's additional system prompt",
    "team members",
    "runtime's additional system prompt",
    "role's additional system prompt",
    "project instructions",
    "skills",
    "workfile",
    "reusable scripts location",
    "process scopes",
    "restart notice",
    "runtime state",
];

impl PromptBoundarySpec {
    pub fn wrap_static_prompt(self, prompt: &str) -> String {
        format!("{}\n{}\n{}", self.static_begin, prompt, self.static_end)
    }

    pub fn user_heading_line(&self) -> String {
        format!("## {}", self.user_role)
    }

    pub fn runtime_heading_line(&self) -> String {
        format!("## {}", self.runtime_role)
    }

    pub fn uses_xml_role_elements(self) -> bool {
        self.role_boundary == PromptRoleBoundary::XmlElement
    }

    pub fn render_role_open(self, role: &str) -> String {
        match self.role_boundary {
            PromptRoleBoundary::MarkdownHeading => format!("## {role}"),
            PromptRoleBoundary::XmlElement => format!("<{role}>"),
        }
    }

    pub fn render_role_close(self, role: &str) -> Option<String> {
        match self.role_boundary {
            PromptRoleBoundary::MarkdownHeading => None,
            PromptRoleBoundary::XmlElement => Some(format!("</{role}>")),
        }
    }

    pub fn render_delta_open(self, delta_id: &str, _time_ms: i64) -> String {
        if let Some(index) = crate::PROMPT_RESIDENT_SLOT_IDS
            .iter()
            .position(|id| *id == delta_id)
        {
            return format!("{RESIDENT_HEADER}{}\n", RESIDENT_NAMES[index]);
        }
        match self.delta_boundary {
            PromptDeltaBoundary::Bracketed => {
                format!("[BEGIN DELTA delta_id: {delta_id}]\n")
            }
            PromptDeltaBoundary::XmlElement => {
                format!("<prompt_delta id=\"{delta_id}\">\n")
            }
        }
    }

    pub fn delta_close(self) -> &'static str {
        match self.delta_boundary {
            PromptDeltaBoundary::Bracketed => "",
            PromptDeltaBoundary::XmlElement => "</prompt_delta>",
        }
    }

    pub fn delta_start_marker(self) -> &'static str {
        match self.delta_boundary {
            PromptDeltaBoundary::Bracketed => "[BEGIN DELTA ",
            PromptDeltaBoundary::XmlElement => "<prompt_delta ",
        }
    }

    pub fn parse_delta_id(self, segment: &str) -> Option<String> {
        if let Some(name) = segment.lines().next()?.strip_prefix(RESIDENT_HEADER) {
            if name == "compatible work file" {
                return Some("resident_work".into());
            }
            return RESIDENT_NAMES
                .iter()
                .position(|n| *n == name)
                .map(|i| crate::PROMPT_RESIDENT_SLOT_IDS[i].to_owned());
        }
        match self.delta_boundary {
            PromptDeltaBoundary::Bracketed => {
                let first_line = segment.lines().next().unwrap_or_default();
                if let Some(rest) = first_line.strip_prefix(self.delta_start_marker()) {
                    let rest = rest.strip_prefix("delta_id:")?.trim_start();
                    let id = rest
                        .split_once(',')
                        .map(|(id, _)| id)
                        .unwrap_or(rest.strip_suffix(']')?);
                    let id = id.trim();
                    return (!id.is_empty()).then(|| id.to_string());
                }
                if first_line == "[BEGIN DELTA]" {
                    return segment.lines().find_map(|line| {
                        line.strip_prefix("delta_id:")
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_string)
                    });
                }
                None
            }
            PromptDeltaBoundary::XmlElement => {
                let first_line = segment.lines().next().unwrap_or_default();
                let rest = first_line.strip_prefix(self.delta_start_marker())?;
                let rest = rest.split_once("id=\"")?.1;
                let (id, _) = rest.split_once('"')?;
                (!id.is_empty()).then(|| id.to_string())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResponseProtocolKind {
    Json,
    #[default]
    Xml,
}

impl ResponseProtocolKind {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "" => Self::default(),
            "json" | "json_v1" | "response_v1" => Self::Json,
            "xml" | "xml_v1" => Self::Xml,
            _ => Self::default(),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Xml => "xml",
        }
    }

    pub fn lang_format(&self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Xml => "XML",
        }
    }

    pub fn suite(&self) -> &'static dyn ResponseProtocolSuite {
        match self {
            Self::Json => &json_suite::JsonSuiteV1,
            Self::Xml => &xml_suite::XmlSuiteV1,
        }
    }
}

static INLINE_TOOL_CALL_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn generated_inline_tool_call_id() -> String {
    let seq = INLINE_TOOL_CALL_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    std::process::id().hash(&mut hasher);
    now.hash(&mut hasher);
    seq.hash(&mut hasher);
    format!("{:06x}", hasher.finish() & 0x00ff_ffff)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAction {
    pub action: String,
    pub name: Option<String>,
    pub call_id: String,
    pub raw_input: Value,
}
impl ParsedAction {
    pub fn audit_input(&self) -> Value {
        self.raw_input.clone()
    }

    pub fn input_str(&self, key: &str) -> String {
        self.raw_input
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    }

    pub fn input_raw_str(&self, key: &str) -> String {
        self.raw_input
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    pub fn input_lower(&self, key: &str) -> String {
        self.input_str(key).to_lowercase()
    }

    pub fn input_u64(&self, key: &str) -> Option<u64> {
        self.raw_input.get(key).and_then(json_u64)
    }

    pub fn input_i64(&self, key: &str) -> Option<i64> {
        self.raw_input.get(key).and_then(json_i64)
    }

    pub fn input_bool(&self, key: &str) -> bool {
        self.raw_input
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn input_bool_or(&self, key: &str, default: bool) -> bool {
        self.raw_input
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }

    pub fn input_list(&self, key: &str) -> Vec<String> {
        self.raw_input
            .get(key)
            .map(json_string_list)
            .unwrap_or_default()
    }

    pub fn input_params(&self) -> Vec<String> {
        self.raw_input
            .get("params")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(json_sql_param_to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }

    pub fn timeout_ms(&self, default_ms: u64) -> u64 {
        self.input_u64("timeout_ms").unwrap_or(default_ms)
    }

    pub fn timeout_ms_i64(&self, default_ms: i64) -> i64 {
        self.input_i64("timeout_ms").unwrap_or(default_ms)
    }

    pub fn shell_timeout_ms(&self) -> u64 {
        self.timeout_ms(5000).max(1)
    }

    pub fn status_timeout_ms(&self) -> u64 {
        self.timeout_ms(0).min(15000)
    }

    pub fn background(&self) -> bool {
        self.input_bool("background")
    }
}

pub(crate) fn parse_action_object(
    value: &Value,
    label: &str,
    capabilities: &CapabilityRegistry,
) -> Result<ParsedAction, String> {
    let Some(object) = value.as_object() else {
        return Err(format!("{label}.action_missing"));
    };
    if object.len() != 1 {
        return Err(format!("{label}.action_missing"));
    }
    let (name, input) = object.iter().next().expect("checked len");
    if !input.is_object() {
        return Err(format!("{label}.args_must_be_object"));
    }
    validate_parsed_action(name.to_string(), input.clone(), label, capabilities)
}

pub(crate) fn is_tool_action_object(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if object.len() != 1 {
        return false;
    }
    let (name, input) = object.iter().next().expect("checked len");
    !matches!(
        name.as_str(),
        "order"
            | "actions"
            | "status"
            | "final_answer"
            | "free_talk"
            | "working_still_action"
            | "next_actions"
            | "context_compress"
            | "context_compresses"
            | "memory_candidates"
    ) && input.is_object()
}

pub(crate) fn parse_action_workflow_value(
    value: &Value,
    label: &str,
    capabilities: &CapabilityRegistry,
) -> Result<Vec<ParsedActionGroup>, String> {
    if value.is_object() {
        return Ok(vec![ParsedActionGroup {
            order: ActionGroupOrder::Sequential,
            actions: vec![parse_action_object(value, label, capabilities)?],
        }]);
    }

    let Some(items) = value.as_array() else {
        return Err("actions_section_must_be_action_or_array".to_string());
    };
    if items.is_empty() {
        return Err(format!("{label}.actions_required"));
    }

    if items.iter().all(is_tool_action_object) {
        return Ok(vec![ParsedActionGroup {
            order: ActionGroupOrder::Parallel,
            actions: parse_action_array(items, label, capabilities)?,
        }]);
    }

    let mut groups = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let item_label = format!("{label}[{idx}]");
        if item.is_object() {
            groups.push(ParsedActionGroup {
                order: ActionGroupOrder::Sequential,
                actions: vec![parse_action_object(item, &item_label, capabilities)?],
            });
        } else if let Some(inner) = item.as_array() {
            if inner.is_empty() {
                return Err(format!("{item_label}.actions_required"));
            }
            groups.push(ParsedActionGroup {
                order: ActionGroupOrder::Parallel,
                actions: parse_action_array(inner, &item_label, capabilities)?,
            });
        } else {
            return Err(format!("{item_label}.action_missing"));
        }
    }
    Ok(groups)
}

fn parse_action_array(
    items: &[Value],
    label: &str,
    capabilities: &CapabilityRegistry,
) -> Result<Vec<ParsedAction>, String> {
    let mut actions = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        actions.push(parse_action_object(
            item,
            &format!("{label}[{idx}]"),
            capabilities,
        )?);
    }
    Ok(actions)
}

fn validate_parsed_action(
    name: String,
    input: Value,
    label: &str,
    capabilities: &CapabilityRegistry,
) -> Result<ParsedAction, String> {
    if !capabilities.contains_tool(&name) {
        return Err(format!("unsupported_action:{name}"));
    }
    if capabilities.validates_input_during_protocol_parse(&name) {
        if let Err(issue) = capabilities.validate_action_input(&name, &input) {
            return Err(format!("{label}.{issue}"));
        }
    }
    Ok(ParsedAction {
        action: name,
        name: None,
        call_id: generated_inline_tool_call_id(),
        raw_input: input,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedActionGroup {
    pub order: ActionGroupOrder,
    pub actions: Vec<ParsedAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionGroupOrder {
    Sequential,
    Parallel,
}

impl ActionGroupOrder {
    pub fn from_name(name: &str) -> Self {
        if name.trim().eq_ignore_ascii_case("parallel") {
            Self::Parallel
        } else {
            Self::Sequential
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
            Self::Parallel => "parallel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]

pub struct ParsedEnvelope {
    pub final_answer: String,
    pub toolgen_retrospect: String,
    pub continue_work: bool,
    pub thought: String,
    pub thought_keep_in_context: bool,
    pub next_actions: Vec<ParsedAction>,
    pub action_groups: Vec<ParsedActionGroup>,
    pub context_compresses: Vec<ParsedContextCompress>,
    pub memory_candidates: Vec<String>,
    /// Exact protocol response accepted by the runtime for assistant replay.
    ///
    /// XML recovery may extract a complete response root. In that case the
    /// next prompt must replay this accepted response instead of the polluted
    /// raw model output.
    pub accepted_response: Option<String>,
    pub runtime_note: Option<String>,
    /// Protocol defect observed and recovered without requesting another model response.
    ///
    /// Hosts may count this for diagnostics, but it must not increment repair_calls.
    pub recovered_issue: Option<String>,
    pub repair_issue: Option<String>,
}

impl ParsedEnvelope {
    pub fn final_text(&self) -> String {
        self.final_answer.trim().to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedContextCompress {
    pub call_id: String,
    pub keep_delta_ids: Vec<String>,
    /// Attachment ids (`img_...`) the model still needs on the wire after the
    /// compaction. Every live image not listed here is released.
    pub keep_attachments: Vec<String>,
    pub offload_delta_ids: Vec<String>,
    pub delta_ids: Vec<String>,
    pub slice_ids: Vec<String>,
    pub summary: String,
    /// Standalone keyword index for the checkpoint. Provided as its own
    /// argument, never embedded in `summary`; the runtime validates it is
    /// present and echoes it back into the next prompt as a dedicated
    /// "Thought pieces" section.
    pub keywords: String,
}

/// Trait for response protocol implementations.
pub trait ResponseProtocolSuite {
    fn name(&self) -> &str;
    fn prompt_boundaries(&self) -> &'static PromptBoundarySpec;
    fn lang_format(&self) -> &str;
    fn action_result_heading(&self) -> Option<&str>;
    fn response_shape_hint(&self) -> &str;
    fn protocol_schema(&self) -> &str;
    fn protocol_examples(&self) -> &str;
    fn response_schema_summary(&self) -> &str;
    fn protocol_prompt_section(&self) -> String {
        format!("{}\n\n{}", self.protocol_schema(), self.protocol_examples())
    }
    fn parse(&self, raw: &str, capabilities: &CapabilityRegistry) -> ParsedEnvelope;
    fn repair_instruction(&self, issue: &str) -> &str;
    fn repair_instruction_for_response(&self, issue: &str, _raw_response: &str) -> String {
        self.repair_instruction(issue).to_string()
    }
    fn repair_reason(&self, issue: &str) -> &str;
    fn focused_repair_text(&self, issue: &str, text: &str) -> String;
    fn can_show_plain_text_after_repair_failure(&self, content: &str) -> bool;
}

pub fn json_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|raw| i64::try_from(raw).ok()))
}

pub fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|raw| u64::try_from(raw).ok()))
        .or_else(|| value.as_str().and_then(|raw| raw.trim().parse().ok()))
}

pub fn json_string_array(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter_map(|value| {
            value
                .as_str()
                .map(ToString::to_string)
                .or_else(|| value.as_i64().map(|raw| raw.to_string()))
                .or_else(|| value.as_u64().map(|raw| raw.to_string()))
        })
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect()
}

pub fn json_string_list(value: &Value) -> Vec<String> {
    if let Some(items) = value.as_array() {
        return json_string_array(items);
    }
    value
        .as_str()
        .map(|text| {
            // Models sometimes stringify the whole array (edit: "[\"/a/b.py\"]");
            // parse it as JSON first so brackets never leak into item text.
            if let Ok(items) = serde_json::from_str::<Vec<String>>(text) {
                // A parsed JSON array is authoritative even when empty:
                // edit: "[]" means "no edits", never a path named "[]".
                return items;
            }
            text.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| item.trim_matches(['[', ']', '"', '\'']).to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn json_sql_param_to_string(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    if let Some(num) = value.as_i64() {
        return Some(num.to_string());
    }
    if let Some(num) = value.as_u64() {
        return Some(num.to_string());
    }
    if let Some(num) = value.as_f64() {
        return Some(num.to_string());
    }
    value.as_bool().map(|flag| flag.to_string())
}

#[cfg(test)]
#[path = "../../tests/unit/response_protocol_mod_tests.rs"]
mod tests;
