use crate::capability::CapabilityRegistry;
use crate::prompt_spec;
use crate::response_protocol::{PromptBoundarySpec, ResponseProtocolSuite};
use crate::tool_result_gate::{self, Retention};
use crate::{PromptDelta, PromptSlice, ToolCallMode};
use timem_ui_contract::preferences::{AssistantResponseFormat, InterfacePreferences};

pub(crate) const RESPONSE_TRAILER: &str =
    "Please continue the work and respond as protocol requires in user's language:";
pub(crate) const NATIVE_RESPONSE_TRAILER: &str = "Continue the work and express thought in the user's language.  Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary, or call emit_content with parts and as_final_answer: true to deliver existing content verbatim:";
pub(crate) const NATIVE_RESPONSE_TRAILER_WITHOUT_EMIT: &str = "Continue the work and express thought in the user's language.  Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary:";
/// Caution shared by every compression trailer. Compression drops detail and
/// easily drifts away from the primary objective, so the model must re-anchor
/// on the overarching workflow cadence and the user's own inputs while
/// compacting.
macro_rules! context_compress_caution {
    () => {
        "Compression is an operation prone to data loss and directional drift. So be careful, and step back to evaluate the overarching workflow cadence and strictly avoid deviating from the primary objective. Synthesize historical memos—especially the ##USER inputs history—when executing context compression. After compression the runtime automatically re-provides the session work file, the project work-directory instructions (e.g. AGENTS.md), the current working directory, the active memo, timers, the mailbox address, running background jobs, and process scopes—do not spend summary space copying them; preserve your own work state instead. "
    };
}
/// Canonical copy of the caution for assertions; production trailers embed it
/// through `context_compress_caution!` at compile time.
#[cfg(test)]
pub(crate) const CONTEXT_COMPRESS_CAUTION: &str = context_compress_caution!();
pub(crate) const CONTEXT_COMPRESS_REQUIRED_TRAILER: &str = concat!(
    "[Context WARN] Context near limit. Please compress it now (see the `context_compress` tool description). Use this reasoning pass to carefully review the context and preserve work blueprint, directions, decisions, unfinished work, etc. ",
    context_compress_caution!(),
    "Your tool calls must start with context_compress:"
);
pub(crate) const MANUAL_CONTEXT_COMPRESS_TRAILER: &str = concat!(
    "User manually requests context compression. Please compress it now (see the `context_compress` tool description), before further work. Carefully review the context and preserve work blueprint, directions, decisions, unfinished work, etc. ",
    context_compress_caution!(),
    "Your tool calls must start with context_compress:"
);
/// One Guide bullet. It is rendered only while the `reason_effort` tool is
/// actually offered, and the tool's own description carries the usage detail.
pub(crate) const REASON_EFFORT_GUIDANCE: &str = "You are passed a super-parameter that out of your prompt ctx controlling reasoning effort. You can 'boost' it when avoidable failures keep occurring, or the task itself is hard / extreme high-quality required; or 'decrease' when progress goes very smoothly and efficiently, achieving cost-time-quality balance. Refer to the tool for usage.";
const NATIVE_PROTOCOL_SECTION: &str = "## Tool Calling\n\nBatch independent calls when useful. Text alongside calls is visible progress; text alone cannot finish the turn.";
const NATIVE_RESPONSE_MODE_INSTRUCTION: &str =
    "Use the API tool-call channel for runtime capabilities; ordinary response text is user-visible progress or answers.";
const INLINE_RESPONSE_MODE_INSTRUCTION: &str =
    "Your response MUST be exactly protocol-compliant in the response protocol below.";
const INLINE_TOOL_CATALOG_SECTION_HEADING: &str = "## Actions\n\nGenerate actions to drive the runtime to do things for you. There are several builtin actions:\n\n### Available capabilities";
const NATIVE_BUILTIN_TOOLS_HEADING: &str =
    "## Built-in Tools\n\nSee API definitions for parameters.";
pub(crate) const MAX_ACTION_RESULT_PROMPT_BYTES: usize =
    tool_result_gate::MAX_MODEL_TOOL_RESULT_BYTES;
pub(crate) const REASONING_INTENSITY_UPGRADE_TRAILER: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. Please continue the work and respond as protocol requires in user's language:";
const REASONING_UPGRADE_NOTE: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection.";
pub(crate) const NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. Continue the work and express thought in the user's language. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary, or call emit_content with parts and as_final_answer: true to deliver existing content verbatim:";
pub(crate) const NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER_WITHOUT_EMIT: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. Continue the work and express thought in the user's language. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary:";
pub(crate) const REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER: &str = concat!(
    "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. ",
    "[Context WARN] Context near limit. Please compress it now (see the `context_compress` tool description). Carefully review the context and preserve work blueprint, directions, decisions, unfinished work, etc. ",
    context_compress_caution!(),
    "Your tool calls must start with context_compress:"
);
pub(crate) const REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER: &str = concat!(
    "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. ",
    "User manually requests context compression. Please compress it now (see the `context_compress` tool description), before further work. Carefully review the context and preserve work blueprint, directions, decisions, unfinished work, etc. ",
    context_compress_caution!(),
    "Your tool calls must start with context_compress:"
);

pub(crate) fn is_structured_action_result_envelope(text: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return false;
    };
    let Some(result) = value
        .get("action_result")
        .and_then(serde_json::Value::as_object)
    else {
        return false;
    };
    result
        .get("tool_call_id")
        .is_some_and(serde_json::Value::is_string)
        && result
            .get("runtime_metadata")
            .is_some_and(serde_json::Value::is_object)
        && result
            .get("tool_output")
            .is_some_and(serde_json::Value::is_object)
}

pub(crate) fn truncate_action_result_for_prompt(text: &str) -> String {
    if is_structured_action_result_envelope(text) {
        text.to_string()
    } else {
        tool_result_gate::fit(text, MAX_ACTION_RESULT_PROMPT_BYTES, Retention::Head)
    }
}

pub(crate) fn formatted_response_trailer() -> String {
    RESPONSE_TRAILER.to_string()
}

pub(crate) fn apply_reasoning_intensity_upgrade_trailer(
    rendered_prompt: &str,
    tool_call_mode: ToolCallMode,
) -> String {
    let (body, trailer) = split_formatted_response_trailer(rendered_prompt);
    let upgraded_trailer = match trailer.as_deref() {
        Some(CONTEXT_COMPRESS_REQUIRED_TRAILER) => REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER,
        Some(MANUAL_CONTEXT_COMPRESS_TRAILER) => REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER,
        Some(
            REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER
            | REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER,
        ) => return rendered_prompt.to_string(),
        Some(NATIVE_RESPONSE_TRAILER_WITHOUT_EMIT) => {
            NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER_WITHOUT_EMIT
        }
        Some(NATIVE_RESPONSE_TRAILER) => NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER,
        _ if tool_call_mode == ToolCallMode::Native => REASONING_UPGRADE_NOTE,
        _ => REASONING_INTENSITY_UPGRADE_TRAILER,
    };
    format!("{}\n\n{}", body.trim_end(), upgraded_trailer)
}

pub(crate) fn split_formatted_response_trailer(rendered_prompt: &str) -> (&str, Option<String>) {
    let trimmed = rendered_prompt.trim_end();
    for trailer in [
        RESPONSE_TRAILER,
        NATIVE_RESPONSE_TRAILER,
        NATIVE_RESPONSE_TRAILER_WITHOUT_EMIT,
        NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER_WITHOUT_EMIT,
        CONTEXT_COMPRESS_REQUIRED_TRAILER,
        MANUAL_CONTEXT_COMPRESS_TRAILER,
        REASONING_INTENSITY_UPGRADE_TRAILER,
        REASONING_UPGRADE_NOTE,
        NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER,
        REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER,
        REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER,
    ] {
        let marker = format!("\n\n{trailer}");
        if let Some(trailer_start) = trimmed.strip_suffix(&marker).map(str::len) {
            let prefix = trimmed[..trailer_start].trim_end();
            return (prefix, Some(trailer.to_string()));
        }
    }
    (rendered_prompt, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisiblePromptRole {
    User,
    UserSupplement,
    UserResumeDirectly,
    You,
    Thinking,
    ContextCompressionSummary,
    Runtime,
}

impl VisiblePromptRole {
    fn label(self, spec: &PromptBoundarySpec) -> &str {
        match self {
            VisiblePromptRole::User
            | VisiblePromptRole::UserSupplement
            | VisiblePromptRole::UserResumeDirectly => spec.user_role,
            VisiblePromptRole::You
            | VisiblePromptRole::Thinking
            | VisiblePromptRole::ContextCompressionSummary => spec.assistant_role,
            VisiblePromptRole::Runtime => spec.runtime_role,
        }
    }

    fn render_open(self, spec: &PromptBoundarySpec) -> String {
        if self == VisiblePromptRole::UserResumeDirectly {
            if spec.uses_xml_role_elements() {
                format!("<{} kind=\"user resume directly\">", spec.user_role)
            } else {
                format!("## {} (user resume directly)", spec.user_role)
            }
        } else if self == VisiblePromptRole::UserSupplement {
            if spec.uses_xml_role_elements() {
                format!("<{} kind=\"supplement\">", spec.user_role)
            } else {
                format!("## {} (supplement)", spec.user_role)
            }
        } else if self == VisiblePromptRole::Thinking {
            if spec.uses_xml_role_elements() {
                format!("<{} kind=\"thinking\">", spec.assistant_role)
            } else {
                format!("## {} (thinking)", spec.assistant_role)
            }
        } else if self == VisiblePromptRole::ContextCompressionSummary {
            if spec.uses_xml_role_elements() {
                format!(
                    "<{} kind=\"context_compression_summary\">",
                    spec.assistant_role
                )
            } else {
                format!("## {} (context compression summary)", spec.assistant_role)
            }
        } else {
            spec.render_role_open(self.label(spec))
        }
    }
}

fn visible_role(prompt_type: &str) -> VisiblePromptRole {
    match prompt_type {
        "user_question" => VisiblePromptRole::User,
        "user_supplement" => VisiblePromptRole::UserSupplement,
        "user_resume_directly" => VisiblePromptRole::UserResumeDirectly,
        "llm_response" | "llm_response_raw_xml" | "llm_free_talk" => VisiblePromptRole::You,
        "model_reasoning" => VisiblePromptRole::Thinking,
        "context_compression_summary" => VisiblePromptRole::ContextCompressionSummary,
        crate::native_compaction::NATIVE_COMPACTION_RECORD_PROMPT_TYPE => {
            VisiblePromptRole::Runtime
        }
        "result_of_llm_action" | "response_repair" | "context_compressed" => {
            VisiblePromptRole::Runtime
        }
        _ => VisiblePromptRole::Runtime,
    }
}

fn is_action_result_prompt_type(prompt_type: &str) -> bool {
    matches!(prompt_type, "result_of_llm_action" | "compaction_rejection")
}

fn is_raw_xml_assistant_response(prompt_type: &str, boundaries: &PromptBoundarySpec) -> bool {
    boundaries.uses_xml_role_elements() && prompt_type == "llm_response_raw_xml"
}

fn escape_xml_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn render_prompt_context_structure(
    boundaries: crate::response_protocol::PromptBoundarySpec,
) -> String {
    let structure = if boundaries.uses_xml_role_elements() {
        "Each `<prompt_delta>` is an outer dynamic transport container that may wrap `<USER>`, `<ASSISTANT>` and `<RUNTIME>` entries. \
`<USER kind=\"supplement\">` adds input to the same turn; empty `<USER kind=\"user resume directly\">` resumes it. \
Assistant entries may have a `kind` attribute such as `thinking` or `context_compression_summary`. \
`<RUNTIME>` entries are notes the runtime system injects".to_string()
    } else {
        format!(
            "A dynamic delta starts with `[BEGIN DELTA delta_id: <id>]` and includes all messages up to the next marker or end of input. It is a batch, not a turn. \
`## {user_role}` is user input; `## {user_role} (supplement)` adds to this turn; empty `## {user_role} (user resume directly)` resumes it. \
Assistant entries use the heading `## {assistant_role}`; variants: `## {assistant_role} (thinking)` and `## {assistant_role} (context compression summary)`. \
`## {runtime_role}` entries are runtime notes",
            user_role = boundaries.user_role,
            assistant_role = boundaries.assistant_role,
            runtime_role = boundaries.runtime_role,
        )
    };
    format!("{structure}: act on relevant notes, but do not visibly respond to them in user-facing output unless asked. Labels and UTC timestamps are not user text.")
}

fn render_prompt_delta_example(boundaries: crate::response_protocol::PromptBoundarySpec) -> String {
    let mut example = boundaries.render_delta_open("pd_1", 123);
    let roles = [
        (VisiblePromptRole::User, "user request"),
        (
            VisiblePromptRole::You,
            match boundaries.role_boundary {
                crate::response_protocol::PromptRoleBoundary::XmlElement => {
                    "this whole xml-root is your response"
                }
                crate::response_protocol::PromptRoleBoundary::MarkdownHeading => {
                    "your response in this round"
                }
            },
        ),
        (
            VisiblePromptRole::Runtime,
            "Follow RUNTIME's 'TIPS' when relevant.",
        ),
    ];

    for (role, body) in roles {
        example.push('\n');
        example.push_str(&boundaries.render_role_open(role.label(&boundaries)));
        example.push('\n');
        example.push_str(body);
        if let Some(close) = boundaries.render_role_close(role.label(&boundaries)) {
            example.push('\n');
            example.push_str(&close);
        }
        example.push('\n');
    }
    example.push_str(boundaries.delta_close());
    example
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_static_prompt(
    static_prompt: &str,
    capabilities: &CapabilityRegistry,
    protocol_suite: &dyn ResponseProtocolSuite,
    assistant_heading: &str,
) -> String {
    render_static_prompt_for_mode(
        static_prompt,
        capabilities,
        protocol_suite,
        assistant_heading,
        ToolCallMode::Inline,
    )
}

pub(crate) fn render_static_prompt_for_mode(
    static_prompt: &str,
    capabilities: &CapabilityRegistry,
    protocol_suite: &dyn ResponseProtocolSuite,
    assistant_heading: &str,
    tool_call_mode: ToolCallMode,
) -> String {
    render_static_prompt_for_mode_with_preferences(
        static_prompt,
        capabilities,
        protocol_suite,
        assistant_heading,
        tool_call_mode,
        InterfacePreferences::default(),
    )
}

pub(crate) fn render_static_prompt_for_mode_with_preferences(
    static_prompt: &str,
    capabilities: &CapabilityRegistry,
    protocol_suite: &dyn ResponseProtocolSuite,
    assistant_heading: &str,
    tool_call_mode: ToolCallMode,
    interface_preferences: InterfacePreferences,
) -> String {
    // 1. Fill {{RESPONSE_PROTOCOL_SECTION}} from protocol suite
    let protocol_section = if tool_call_mode == ToolCallMode::Native {
        NATIVE_PROTOCOL_SECTION.to_string()
    } else {
        protocol_suite.protocol_prompt_section()
    };
    let ui_preference = match interface_preferences.assistant_response_format {
        AssistantResponseFormat::Unspecified => "a format compatible with the active interface",
        AssistantResponseFormat::Markdown => "Markdown",
        AssistantResponseFormat::PlainText => "plain-text",
    };
    let diagram_guidance = match interface_preferences.assistant_response_format {
        AssistantResponseFormat::Markdown => {
            "\n- Use a `mermaid` fence directly for simple diagrams, or use a relevant skill if one is listed in `RESIDENT DELTA: skills` for complex expression. Use diagrams when needed to make information better understood."
        }
        _ => "",
    };
    // Same fact that exposes the `reason_effort` tool (the Host's "allow
    // automatic adjustment" switch plus the endpoint's declared levels): the
    // Guide never advertises an adjustment the model cannot actually make.
    let reasoning_effort_guidance = if capabilities.contains_tool("reason_effort") {
        REASON_EFFORT_GUIDANCE
    } else {
        ""
    };
    // The Guide placeholder carries it as a bullet. A caller supplying its
    // own static text without the placeholder still gets the guidance (as a
    // trailing paragraph) rather than silently losing it.
    let has_guide_placeholder = static_prompt.contains("{{REASONING_ADJUST_GUIDANCE}}");
    let guide_bullet = if reasoning_effort_guidance.is_empty() {
        String::new()
    } else {
        format!("- {reasoning_effort_guidance}\n")
    };
    let with_protocol = static_prompt
        .replace("{{UI_PREFERENCE}}", ui_preference)
        .replace("{{MARKDOWN_DIAGRAM_GUIDANCE}}", diagram_guidance)
        .replace("{{REASONING_ADJUST_GUIDANCE}}", &guide_bullet);
    let with_protocol = if guide_bullet.is_empty() || has_guide_placeholder {
        with_protocol
    } else {
        format!("{with_protocol}\n\n{reasoning_effort_guidance}")
    };
    let with_protocol = with_protocol.replace("{{RESPONSE_PROTOCOL_SECTION}}", &protocol_section);
    let response_mode_instruction = if tool_call_mode == ToolCallMode::Native {
        NATIVE_RESPONSE_MODE_INSTRUCTION
    } else {
        INLINE_RESPONSE_MODE_INSTRUCTION
    };
    let with_protocol =
        with_protocol.replace("{{RESPONSE_MODE_INSTRUCTION}}", response_mode_instruction);
    let with_protocol =
        with_protocol.replace("{{CURRENT_PROTOCOL_LANG}}", protocol_suite.lang_format());
    let with_protocol = with_protocol.replace(
        "{{PROMPT_CONTEXT_STRUCTURE}}",
        &render_prompt_context_structure(*protocol_suite.prompt_boundaries()),
    );
    let with_protocol = with_protocol.replace(
        "{{PROMPT_DELTA_EXAMPLE}}",
        &render_prompt_delta_example(*protocol_suite.prompt_boundaries()),
    );
    let assistant_heading = assistant_heading.trim();
    let with_protocol = with_protocol.replace("{{ASSSISTANT_ID}}", assistant_heading);
    let with_protocol = with_protocol.replace("ASSSISTANT_ID", assistant_heading);
    let tool_catalog_heading = if tool_call_mode == ToolCallMode::Native {
        NATIVE_BUILTIN_TOOLS_HEADING
    } else {
        INLINE_TOOL_CATALOG_SECTION_HEADING
    };
    let with_protocol =
        with_protocol.replace("{{TOOL_CATALOG_SECTION_HEADING}}", tool_catalog_heading);
    // 2. Fill {{TOOL_CATALOG}} from capabilities
    let with_caps = if tool_call_mode == ToolCallMode::Native {
        with_protocol.replace(
            "{{TOOL_CATALOG}}",
            &capabilities.render_native_builtin_tool_summaries_markdown(),
        )
    } else {
        capabilities.enrich_static_prompt_for_protocol(&with_protocol, protocol_suite.lang_format())
    };
    // A containment note is appended only when the platform actually runs
    // inside a managed facility (cgroup scope / job object); platforms
    // without one keep the catalog untouched.
    let with_caps = match crate::resource_caps::instance_containment_prompt_note() {
        Some(note) => format!("{with_caps}\n\n{note}"),
        None => with_caps,
    };
    // 3. Fill {{RESPONSE_V1_SCHEMA}} from prompt_spec
    let static_prompt = prompt_spec::enrich_static_prompt_with_response_schema(
        &with_caps,
        protocol_suite.response_schema_summary(),
    );
    // Custom sections (user, team and runtime guidance) are NOT part of the
    // static prompt: they are rendered as the first resident slots by
    // `ResidentDeltas::append`, right after the base system prompt.
    // The everyday completion trailer closes the static prompt. It is
    // constant, so it belongs to the cacheable static prefix (each request is
    // a strict extension of the previous one, which is what prompt-prefix
    // caches require), and it must stay the LAST sentence: the cache planner
    // recognises it only as a suffix of the whole prompt, and the model should
    // read every custom section (runtime guidance, Agent prompt, team prompt)
    // before the closing instruction. Compression and reasoning-upgrade
    // trailers stay request-local because they intentionally replace it.
    let static_prompt = if tool_call_mode == ToolCallMode::Native {
        let trailer = if capabilities.contains_tool("emit_content")
            && capabilities.contains_tool("task_finished")
        {
            NATIVE_RESPONSE_TRAILER
        } else {
            NATIVE_RESPONSE_TRAILER_WITHOUT_EMIT
        };
        format!("{static_prompt}\n\n{trailer}")
    } else {
        static_prompt
    };
    protocol_suite
        .prompt_boundaries()
        .wrap_static_prompt(&static_prompt)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_prompt_with_rendered_static(
    rendered_static_prompt: &str,
    deltas: &[PromptDelta],
    protocol_suite: &dyn ResponseProtocolSuite,
) -> String {
    render_prompt_with_rendered_static_for_mode(
        rendered_static_prompt,
        deltas,
        protocol_suite,
        ToolCallMode::Inline,
    )
}

/// Runtime-owned slots, not history. Their fixed ids are protocol boundaries for
/// native exchange ordering and cache planning, never compression handles.
#[derive(Debug, Default)]
pub(crate) struct ResidentDeltas {
    /// This Agent's own system prompt, heading included (`USER_SYSTEM_PROMPT_HEADING`).
    pub user_system_prompt: Option<String>,
    /// The team-wide system prompt, heading included (`TEAM_SYSTEM_PROMPT_HEADING`).
    pub team_system_prompt: Option<String>,
    /// Host-selected runtime guidance, heading included
    /// (`EXTERNAL_REPLY_GUIDANCE_HEADING`); never user text.
    pub runtime_guidance: Option<String>,
    pub work_instructions: Option<String>,
    pub session_skills: Option<String>,
    pub work_file: Option<String>,
    /// Host-projected team roster (name, peers with mailbox ids). Unlike the
    /// mailbox address this is re-sent on every request: peers join and leave
    /// while a Session lives, and the model must address the current roster.
    pub team: Option<String>,
    pub checkpoint: CheckpointResidents,
}

/// Runtime-owned restatements, independent of the checkpoint's wire format.
#[derive(Debug, Default)]
pub(crate) struct CheckpointResidents {
    pub tool_repo: Option<String>,
    pub scopes: Option<String>,
    pub restart: Option<String>,
    pub runtime: String,
}

impl CheckpointResidents {
    fn append(&self, out: &mut String, boundaries: &PromptBoundarySpec) {
        for (id, text) in [
            ("resident_tool_repo", self.tool_repo.as_deref()),
            ("resident_scopes", self.scopes.as_deref()),
            ("resident_restart", self.restart.as_deref()),
            ("resident_runtime", Some(self.runtime.as_str())),
        ] {
            if let Some(text) = text.filter(|text| !text.is_empty()) {
                append_runtime_delta(out, boundaries, id, text);
            }
        }
    }
}

pub(crate) const RESIDENT_PREFIX: &str = "resident_";

/// Resident slot ids in the order `PromptComposition::resident_slots` lists
/// them. Mirrors the append order of `ResidentDeltas::append` followed by
/// `CheckpointResidents::append`, so a slot is measured exactly where the
/// prompt carries it.
pub(crate) const RESIDENT_SLOTS: [&str; 11] = [
    "resident_user_prompt",
    "resident_team_prompt",
    "resident_runtime_guidance",
    "resident_work",
    "resident_skills",
    "resident_work_file",
    "resident_team",
    "resident_tool_repo",
    "resident_scopes",
    "resident_restart",
    "resident_runtime",
];

/// The prompt type of a retained model reasoning block; `visible_role`
/// maps it to Thinking. Every other dynamic type counts as interaction.
pub(crate) const THINKING_PROMPT_TYPE: &str = "model_reasoning";

/// Character counts of one prompt part, split by how the tokenizer prices
/// them: ASCII runs at roughly four characters per token, non-ASCII (CJK,
/// full-width punctuation, emoji) at roughly one. Display-only; the Host
/// anchors these counts to the provider's exact `prompt_tokens`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CharCounts {
    pub ascii: usize,
    pub non_ascii: usize,
}

impl CharCounts {
    pub(crate) fn of(text: &str) -> Self {
        let mut counts = Self::default();
        for ch in text.chars() {
            if ch.is_ascii() {
                counts.ascii += 1;
            } else {
                counts.non_ascii += 1;
            }
        }
        counts
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.ascii += other.ascii;
        self.non_ascii += other.non_ascii;
    }
}

/// Prompt composition by part, for the UI's context composition panel only.
/// Every part is rendered through the same wrapper the prompt uses, so the
/// parts add up to the text the request actually carries. Nothing here feeds
/// the compaction threshold; that decision keeps reading the provider's
/// exact `prompt_tokens`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PromptComposition {
    /// The static prompt with the tool catalog substituted in.
    pub system: CharCounts,
    /// The tool catalog text that was substituted into the static prompt.
    pub tool_catalog: CharCounts,
    /// One entry per `RESIDENT_SLOTS`, in that order; empty slots are zero.
    pub resident_slots: [CharCounts; RESIDENT_SLOTS.len()],
    /// The request-scoped MCP section appended in native mode (Inline mode
    /// carries MCP tools inside the catalog, counted in `tool_catalog`).
    pub mcp: CharCounts,
    /// Model reasoning blocks retained in the context.
    pub thinking: CharCounts,
    /// Everything else in the dynamic history: user input, tool results,
    /// runtime notes, turn boundaries.
    pub interaction: CharCounts,
}

impl PromptComposition {
    /// Measures the prompt parts the way `render_prompt_with_residents`
    /// renders them: `system` is the static prompt with the catalog removed,
    /// residents are each rendered through `append_runtime_delta`, and the
    /// dynamic deltas are split by prompt type. Hidden slices and opaque
    /// provider compaction items are not text the model reads, so they are
    /// not counted.
    pub(crate) fn measure(
        rendered_static_prompt: &str,
        tool_catalog: &str,
        residents: &ResidentDeltas,
        boundaries: &PromptBoundarySpec,
        can_read: bool,
        deltas: &[PromptDelta],
    ) -> Self {
        // `system` is what remains of the static prompt once the catalog is
        // taken out; a catalog that was not substituted (empty or absent)
        // leaves the whole static prompt in `system`.
        let system = CharCounts::of(&remove_first(rendered_static_prompt, tool_catalog));
        // Render each resident slot through the same wrapper the prompt
        // uses, so the slot counts add up to exactly what the prompt carries.
        let slot = |id: &str, text: &str| {
            let mut out = String::new();
            append_runtime_delta(&mut out, boundaries, id, text);
            CharCounts::of(&out)
        };
        let resident_slots = [
            residents
                .user_system_prompt
                .as_deref()
                .map(|t| slot("resident_user_prompt", t))
                .unwrap_or_default(),
            residents
                .team_system_prompt
                .as_deref()
                .map(|t| slot("resident_team_prompt", t))
                .unwrap_or_default(),
            residents
                .runtime_guidance
                .as_deref()
                .map(|t| slot("resident_runtime_guidance", t))
                .unwrap_or_default(),
            residents
                .work_instructions
                .as_deref()
                .map(|t| slot("resident_work", t))
                .unwrap_or_default(),
            residents
                .session_skills
                .as_deref()
                .filter(|_| can_read)
                .map(|t| slot("resident_skills", t))
                .unwrap_or_default(),
            residents
                .work_file
                .as_deref()
                .map(|t| slot("resident_work_file", t))
                .unwrap_or_default(),
            residents
                .team
                .as_deref()
                .map(|t| slot("resident_team", t))
                .unwrap_or_default(),
            residents
                .checkpoint
                .tool_repo
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| slot("resident_tool_repo", t))
                .unwrap_or_default(),
            residents
                .checkpoint
                .scopes
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| slot("resident_scopes", t))
                .unwrap_or_default(),
            residents
                .checkpoint
                .restart
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| slot("resident_restart", t))
                .unwrap_or_default(),
            slot("resident_runtime", &residents.checkpoint.runtime),
        ];
        let mut composition = Self {
            system,
            tool_catalog: CharCounts::of(tool_catalog),
            resident_slots,
            ..Self::default()
        };
        for delta in deltas {
            for slice in &delta.slices {
                if delta.hidden_slice_ids.contains(&slice.slice_id) {
                    continue;
                }
                // The opaque provider compaction item is protocol payload,
                // never text the model reads.
                if slice.prompt_type == crate::native_compaction::NATIVE_COMPACTION_ITEM_PROMPT_TYPE
                {
                    continue;
                }
                // A provider compaction record is rendered as one marker line;
                // its continuation chunks add nothing beyond the first.
                let is_compaction_record = slice.prompt_type
                    == crate::native_compaction::NATIVE_COMPACTION_RECORD_PROMPT_TYPE;
                if is_compaction_record && slice.slice_index > 0 {
                    continue;
                }
                let text = if is_compaction_record {
                    crate::native_compaction::NATIVE_COMPACTION_MARKER
                } else {
                    slice.text.as_str()
                };
                let counts = CharCounts::of(text);
                if slice.prompt_type == THINKING_PROMPT_TYPE {
                    composition.thinking.add(counts);
                } else {
                    composition.interaction.add(counts);
                }
            }
        }
        composition
    }
}

/// Removes the first occurrence of `needle` from `haystack`. An empty
/// needle removes nothing.
fn remove_first(haystack: &str, needle: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    match haystack.find(needle) {
        Some(at) => {
            let mut out = String::with_capacity(haystack.len() - needle.len());
            out.push_str(&haystack[..at]);
            out.push_str(&haystack[at + needle.len()..]);
            out
        }
        None => haystack.to_string(),
    }
}

impl ResidentDeltas {
    fn append(&self, out: &mut String, boundaries: &PromptBoundarySpec, can_read: bool) {
        // Stable order: keep the most frequently updated work file last. Unlike
        // PromptDelta, slots have no time, history sequence, or shrinkable slices.
        // The additional system prompts open the Resident area, each present
        // only when its source has content, independent of one another.
        for (id, text) in [
            ("resident_user_prompt", self.user_system_prompt.as_deref()),
            ("resident_team_prompt", self.team_system_prompt.as_deref()),
            (
                "resident_runtime_guidance",
                self.runtime_guidance.as_deref(),
            ),
            ("resident_work", self.work_instructions.as_deref()),
            (
                "resident_skills",
                self.session_skills.as_deref().filter(|_| can_read),
            ),
            ("resident_work_file", self.work_file.as_deref()),
            ("resident_team", self.team.as_deref()),
        ] {
            let Some(text) = text else { continue };
            append_runtime_delta(out, boundaries, id, text);
        }
    }
}

/// A new boundary prevents request-local state from mutating the previous
/// user message and, for native calls, puts it after the owned tool results.
pub(crate) fn append_runtime_delta(
    out: &mut String,
    boundaries: &PromptBoundarySpec,
    id: &str,
    text: &str,
) {
    out.push('\n');
    out.push_str(&boundaries.render_delta_open(id, 0));
    out.push_str(&boundaries.render_role_open(boundaries.runtime_role));
    out.push('\n');
    // Literal boundary examples in a file must stay inside its slot.
    let escaped;
    let body = if boundaries.uses_xml_role_elements() {
        escaped = escape_xml_text(text);
        escaped.as_str()
    } else {
        text
    };
    for line in body.split_inclusive('\n') {
        if line.starts_with(crate::response_protocol::RESIDENT_HEADER)
            || line.starts_with("[BEGIN DELTA")
            || line.starts_with("<prompt_delta ")
        {
            out.push(' ');
        }
        out.push_str(line);
    }
    out.push('\n');
    if let Some(close) = boundaries.render_role_close(boundaries.runtime_role) {
        out.push_str(&close);
        out.push('\n');
    }
    if !id.starts_with(RESIDENT_PREFIX) {
        out.push_str(boundaries.delta_close());
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_prompt_with_rendered_static_for_mode(
    rendered_static_prompt: &str,
    deltas: &[PromptDelta],
    protocol_suite: &dyn ResponseProtocolSuite,
    tool_call_mode: ToolCallMode,
) -> String {
    render_prompt_with_residents(
        rendered_static_prompt,
        &ResidentDeltas::default(),
        false,
        deltas,
        protocol_suite,
        tool_call_mode,
    )
}

pub(crate) fn render_prompt_with_residents(
    rendered_static_prompt: &str,
    residents: &ResidentDeltas,
    can_read: bool,
    deltas: &[PromptDelta],
    protocol_suite: &dyn ResponseProtocolSuite,
    tool_call_mode: ToolCallMode,
) -> String {
    let mut out = rendered_static_prompt.to_string();
    residents.append(&mut out, protocol_suite.prompt_boundaries(), can_read);
    // Keep the stable prefix unchanged and the runtime snapshot immediately
    // after its checkpoint, not after newer work that supersedes the snapshot.
    let split = if residents.checkpoint.runtime.is_empty() {
        0
    } else {
        deltas
            .iter()
            .rposition(|delta| {
                delta.slices.iter().any(|slice| {
                    matches!(
                        slice.prompt_type.as_str(),
                        "context_compression_summary"
                            | crate::native_compaction::NATIVE_COMPACTION_RECORD_PROMPT_TYPE
                    ) && !delta.hidden_slice_ids.contains(&slice.slice_id)
                })
            })
            .map_or(0, |i| i + 1)
    };
    let (history, continuation) = deltas.split_at(split);
    append_rendered_deltas_for_mode(&mut out, history, protocol_suite, tool_call_mode);
    residents
        .checkpoint
        .append(&mut out, protocol_suite.prompt_boundaries());
    append_rendered_deltas_for_mode(&mut out, continuation, protocol_suite, tool_call_mode);
    if tool_call_mode != ToolCallMode::Native {
        out.push_str("\n\n");
        out.push_str(&formatted_response_trailer());
    }
    out
}

pub(crate) fn append_rendered_deltas_for_mode(
    out: &mut String,
    deltas: &[PromptDelta],
    protocol_suite: &dyn ResponseProtocolSuite,
    tool_call_mode: ToolCallMode,
) {
    for delta in deltas {
        let slices = render_delta_slices_for_mode(delta, tool_call_mode);
        if slices.is_empty() && tool_call_mode != ToolCallMode::Native {
            continue;
        }
        out.push('\n');
        let boundaries = protocol_suite.prompt_boundaries();
        out.push_str(&boundaries.render_delta_open(&delta.delta_id, delta.time_ms));
        let mut last_role: Option<VisiblePromptRole> = None;
        let mut last_was_action_result = false;
        let mut last_was_raw_xml = false;
        let mut last_component_id = String::new();
        let mut last_slice_index = 0usize;
        for (index, slice) in slices.iter().enumerate() {
            let next_joins = slices.get(index + 1).is_some_and(|next| {
                !next.component_id.is_empty()
                    && next.component_id == slice.component_id
                    && next.slice_index == slice.slice_index + 1
            });
            // Slices produced by PROMPT_SLICE_TEXT_LIMIT splitting share the
            // source component id. Adjacent slices continuing the same
            // component must reassemble byte-for-byte, so they render without
            // separators, trim, headings, or re-gating. A hidden slice breaks
            // the adjacency and forces a fresh slice so a continuation can
            // never bridge text the model cannot see.
            let is_continuation = !slice.component_id.is_empty()
                && slice.slice_index > 0
                && last_component_id == slice.component_id
                && last_slice_index + 1 == slice.slice_index;
            last_component_id = slice.component_id.clone();
            last_slice_index = slice.slice_index;
            // A provider compaction record header is metadata: one marker line
            // stands in for the opaque item and continuation chunks add nothing.
            let is_compaction_record =
                slice.prompt_type == crate::native_compaction::NATIVE_COMPACTION_RECORD_PROMPT_TYPE;
            if is_compaction_record && is_continuation {
                continue;
            }
            let visible_text = if is_compaction_record {
                crate::native_compaction::NATIVE_COMPACTION_MARKER
            } else {
                slice.text.as_str()
            };
            if is_raw_xml_assistant_response(&slice.prompt_type, boundaries) {
                if let Some(previous_role) = last_role.take() {
                    if let Some(close) =
                        boundaries.render_role_close(previous_role.label(boundaries))
                    {
                        out.push_str(&close);
                        out.push('\n');
                    }
                }
                if !last_was_raw_xml {
                    out.push('\n');
                }
                out.push_str(&slice.text);
                last_was_raw_xml = true;
                last_was_action_result = false;
                continue;
            }
            if last_was_raw_xml {
                out.push('\n');
                last_was_raw_xml = false;
            }
            let role = visible_role(&slice.prompt_type);
            if last_role != Some(role) {
                if let Some(previous_role) = last_role {
                    if let Some(close) =
                        boundaries.render_role_close(previous_role.label(boundaries))
                    {
                        out.push_str(&close);
                        out.push('\n');
                    }
                }
                out.push('\n');
                out.push_str(&role.render_open(boundaries));
                out.push('\n');
                last_role = Some(role);
                last_was_action_result = false;
            }
            if is_continuation {
                if boundaries.uses_xml_role_elements() {
                    out.push_str(&escape_xml_text(visible_text));
                } else {
                    out.push_str(visible_text);
                }
                last_was_action_result = is_action_result_prompt_type(&slice.prompt_type);
                continue;
            }
            // Semantic input kinds, not provider message roles: native transport
            // uses user messages for synthetic delta separators too.
            if matches!(
                slice.prompt_type.as_str(),
                "user_question" | "user_supplement"
            ) && !slice.text.trim().is_empty()
            {
                if let Ok(time) =
                    time::OffsetDateTime::from_unix_timestamp(slice.time_ms.div_euclid(1000))
                {
                    out.push_str(&format!(
                        "\n[User input time: {:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC]\n",
                        time.year(),
                        time.month() as u8,
                        time.day(),
                        time.hour(),
                        time.minute(),
                        time.second()
                    ));
                }
            }
            let is_action_result = is_action_result_prompt_type(&slice.prompt_type);
            if is_action_result && !last_was_action_result {
                if let Some(heading) = protocol_suite.action_result_heading() {
                    out.push('\n');
                    out.push_str(heading);
                    out.push('\n');
                }
            }
            out.push('\n');
            if is_action_result {
                let piece = truncate_action_result_for_prompt(&slice.text);
                out.push_str(if next_joins {
                    piece.as_str()
                } else {
                    piece.trim()
                });
            } else if boundaries.uses_xml_role_elements() {
                out.push_str(&escape_xml_text(if next_joins {
                    visible_text
                } else {
                    visible_text.trim()
                }));
            } else {
                out.push_str(if next_joins {
                    visible_text
                } else {
                    visible_text.trim()
                });
            }
            // A following same-component chunk reattaches verbatim, so this
            // slice must not leave padding that would split the original
            // content.
            if !next_joins {
                out.push('\n');
            }
            last_was_action_result = is_action_result;
        }
        if last_was_raw_xml {
            out.push('\n');
        }
        if let Some(role) = last_role {
            if let Some(close) = boundaries.render_role_close(role.label(boundaries)) {
                out.push_str(&close);
                out.push('\n');
            }
        }
        out.push('\n');
        out.push_str(boundaries.delta_close());
    }
}

pub(crate) fn render_prompt_slices(deltas: &[PromptDelta]) -> Vec<PromptSlice> {
    deltas
        .iter()
        .flat_map(render_delta_slices)
        .collect::<Vec<_>>()
}

pub(crate) fn render_delta_slices_for_mode(
    delta: &PromptDelta,
    tool_call_mode: ToolCallMode,
) -> Vec<PromptSlice> {
    render_delta_slices(delta)
        .into_iter()
        .filter(|slice| {
            slice.prompt_type != "mcp_capability_catalog"
                && (tool_call_mode != ToolCallMode::Native
                    || slice.prompt_type != "mcp_capability_update")
        })
        .collect()
}

pub(crate) fn render_delta_slices(delta: &PromptDelta) -> Vec<PromptSlice> {
    delta
        .slices
        .iter()
        .filter(|slice| !delta.hidden_slice_ids.contains(&slice.slice_id))
        // The opaque provider compaction item is protocol payload, never text.
        .filter(|slice| {
            slice.prompt_type != crate::native_compaction::NATIVE_COMPACTION_ITEM_PROMPT_TYPE
        })
        .cloned()
        .collect()
}

pub(crate) fn is_native_completion_trailer(text: &str) -> bool {
    matches!(
        text.trim(),
        NATIVE_RESPONSE_TRAILER
            | NATIVE_RESPONSE_TRAILER_WITHOUT_EMIT
            | NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER
            | NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER_WITHOUT_EMIT
    )
}

#[cfg(test)]
#[path = "../tests/unit/prompt_render_tests.rs"]
mod tests;
