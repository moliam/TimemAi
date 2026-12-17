use crate::capability::CapabilityRegistry;
use crate::prompt_spec;
use crate::response_protocol::{PromptBoundarySpec, ResponseProtocolSuite};
use crate::tool_result_gate::{self, Retention};
use crate::{PromptDelta, PromptSlice, ToolCallMode};
use timem_ui_contract::preferences::{AssistantResponseFormat, InterfacePreferences};

pub(crate) const RESPONSE_TRAILER: &str =
    "Please continue the work and respond as protocol requires in user's language:";
pub(crate) const NATIVE_RESPONSE_TRAILER: &str = "Continue the work and express thought in the user's language.  Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary:";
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
const NATIVE_PROTOCOL_SECTION: &str = "## Tool Calling\n\nYou can respond with tool calls to collect supporting information for your work. You can issue multiple tools if possible. Text accompanying calls is a user-visible progress note. A response without tool calls does not finish the turn; explicitly call the task_finished tool with the final answer to end it.";
const NATIVE_RESPONSE_MODE_INSTRUCTION: &str =
    "Use the API tool-call channel for runtime capabilities; ordinary response text is user-visible progress or answers.";
const INLINE_RESPONSE_MODE_INSTRUCTION: &str =
    "Your response MUST be exactly protocol-compliant in the response protocol below.";
const INLINE_TOOL_CATALOG_SECTION_HEADING: &str = "## Actions\n\nGenerate actions to drive the runtime to do things for you. There are several builtin actions:\n\n### Available capabilities";
const NATIVE_BUILTIN_TOOLS_HEADING: &str = "## Built-in Tools\n\nEach built-in tool is listed with a one-line summary. Its full description and parameter schema are delivered with the API tool definitions.";
pub(crate) const MAX_ACTION_RESULT_PROMPT_BYTES: usize =
    tool_result_gate::MAX_MODEL_TOOL_RESULT_BYTES;
pub(crate) const REASONING_INTENSITY_UPGRADE_TRAILER: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. Please continue the work and respond as protocol requires in user's language:";
const REASONING_UPGRADE_NOTE: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection.";
pub(crate) const NATIVE_REASONING_INTENSITY_UPGRADE_TRAILER: &str = "This request is using stronger reasoning than the normal H0 baseline. Use this opportunity to provide more direction and methodology for the work, and to identify and correct possible mistakes or weak assumptions through reflection. Continue the work and express thought in the user's language. Use tools smartly. When all work is genuinely done, call the task_finished tool with the complete final answer as its summary:";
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
        "result_of_llm_action" | "response_repair" | "context_compressed" => {
            VisiblePromptRole::Runtime
        }
        _ => VisiblePromptRole::Runtime,
    }
}

fn is_action_result_prompt_type(prompt_type: &str) -> bool {
    prompt_type == "result_of_llm_action"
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
    if boundaries.uses_xml_role_elements() {
        "Each `<prompt_delta>` is an outer dynamic transport container that may wrap `<USER>`, \
`<ASSISTANT>`, and `<RUNTIME>` entries in chronological order. Initial \
user input uses `<USER>` and later input in the same turn uses \
`<USER kind=\"supplement\">`. Explicit direct resume uses `<USER kind=\"user resume directly\">` with an empty body. Assistant entries may carry a `kind` attribute such as `thinking` or `context_compression_summary`. User-kind attributes describe structured behavior, not user-authored text. `<RUNTIME>` entries are notes the runtime system injects for you (feedback, tips, reminders, disk or job status); keep them in mind and act on them when relevant, but do not visibly respond to them in user-facing output unless the user asks. Readable UTC input timestamps annotate non-empty user questions and supplements only, never synthetic transport messages. Restart/supporting context and admission-time runtime notes precede the user entry, which closes its delta; later runtime observations follow in subsequent deltas. Static system content is separate in `<Timem System Prompt>`."
            .to_string()
    } else {
        format!(
            "A dynamic delta starts with `[BEGIN DELTA delta_id: <id>]` and extends through every following provider-native message until the next BEGIN DELTA marker or the end of the current model input. Deltas are transport batches, not user turns. Initial user input uses `## {user_role}`; later input in the same turn uses `## {user_role} (supplement)`. Explicit direct resume uses the header `## {user_role} (user resume directly)` with an empty body. Assistant entries use the heading `## {assistant_role}`; its thinking and context compression checkpoints use `## {assistant_role} (thinking)` and `## {assistant_role} (context compression summary)`. Runtime entries use `## {runtime_role}`. These annotations describe structured behavior, not user-authored text. RUNTIME entries are notes the runtime system injects for you (feedback, tips, reminders, disk or job status); keep them in mind and act on them when relevant, but do not visibly respond to them in user-facing output unless the user asks. Readable UTC input timestamps annotate non-empty user questions and supplements only, never synthetic transport messages. Restart/supporting context and admission-time runtime notes precede the user entry, which closes its delta; later runtime observations follow in subsequent deltas. There is no END DELTA marker. Static system content is enclosed separately by the system-prompt boundaries.",
            user_role = boundaries.user_role,
            assistant_role = boundaries.assistant_role,
            runtime_role = boundaries.runtime_role,
        )
    }
}

fn render_prompt_delta_example(boundaries: crate::response_protocol::PromptBoundarySpec) -> String {
    let mut example = boundaries.render_delta_open("pd_1", 123);
    let roles = [
        (
            VisiblePromptRole::User,
            "new user input, or user supplement entered while the current turn was already in\nprogress.",
        ),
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
            "Timem Runtime's feedback, tips, etc.\nRUNTIME's 'TIPS' will occasionally show up. They are the philosophy you should really seriously respect.",
        ),
    ];

    example.push_str("\nUse the delta `id` for context maintenance when needed.\n");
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
    example.push('\n');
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
    let with_protocol = static_prompt.replace("{{UI_PREFERENCE}}", ui_preference);
    let tool_discovery_instruction = if interface_preferences.claude_codex_tool_discovery {
        r#"If a task appears to involve some specific skill out of your scope, maybe in third-party agent's reusable skill or tool, search:
1. Infer the required capability from intent, not a named skill.
2. Inspect exposed tools, project/user Claude and Codex skill directories, and enabled plugin paths.
3. Cover Linux, macOS, and Windows locations, including symlinks and junctions.
4. Use available platform-native tools to enumerate files. Follow linked directories safely, prevent cycles, and do not use methods that may omit them.
5. Match SKILL.md frontmatter (name, description, requires) or head part to the task.
6. Read only matched instructions and required references.
7. Verify dependencies, authentication, permissions, and a minimal read-only call when possible.
8. Report candidate, loaded, or usable based only on verified evidence; disclose incomplete discovery."#
    } else {
        ""
    };
    let with_protocol = with_protocol.replace(
        "{{CLAUDE_CODEX_TOOL_DISCOVERY_INSTRUCTION}}",
        tool_discovery_instruction,
    );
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
    // The everyday completion trailer is constant, so it belongs to the
    // cacheable static prefix. Keeping it out of the dynamic tail makes each
    // request a strict extension of the previous one, which is what
    // prompt-prefix caches require; compression and reasoning-upgrade
    // trailers stay request-local because they intentionally replace the
    // prompt.
    let static_prompt = if tool_call_mode == ToolCallMode::Native {
        format!("{static_prompt}\n\n{NATIVE_RESPONSE_TRAILER}")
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
    pub work_instructions: Option<String>,
    pub session_skills: Option<String>,
    pub work_file: Option<String>,
}

pub(crate) const RESIDENT_PREFIX: &str = "resident_";

impl ResidentDeltas {
    fn append(&self, out: &mut String, boundaries: &PromptBoundarySpec, can_read: bool) {
        // Stable order: keep the most frequently updated work file last. Unlike
        // PromptDelta, slots have no time, history sequence, or shrinkable slices.
        let limits = crate::runtime_info::resident_resource_report();
        for (id, text) in [
            ("resident_limits", limits.as_deref()),
            ("resident_work", self.work_instructions.as_deref()),
            (
                "resident_skills",
                self.session_skills.as_deref().filter(|_| can_read),
            ),
            ("resident_work_file", self.work_file.as_deref()),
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
    if boundaries.uses_xml_role_elements() {
        out.push_str(&escape_xml_text(text));
    } else {
        // A file may contain a literal delta example; keep it inside its slot.
        for line in text.split_inclusive('\n') {
            if line.starts_with("[BEGIN DELTA") || line.starts_with("<prompt_delta ") {
                out.push(' ');
            }
            out.push_str(line);
        }
    }
    out.push('\n');
    if let Some(close) = boundaries.render_role_close(boundaries.runtime_role) {
        out.push_str(&close);
        out.push('\n');
    }
    out.push_str(boundaries.delta_close());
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
    append_rendered_deltas_for_mode(&mut out, deltas, protocol_suite, tool_call_mode);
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
                    out.push_str(&escape_xml_text(&slice.text));
                } else {
                    out.push_str(&slice.text);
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
                    slice.text.as_str()
                } else {
                    slice.text.trim()
                }));
            } else {
                out.push_str(if next_joins {
                    slice.text.as_str()
                } else {
                    slice.text.trim()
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
        .cloned()
        .collect()
}

#[cfg(test)]
#[path = "../tests/unit/prompt_render_tests.rs"]
mod tests;
