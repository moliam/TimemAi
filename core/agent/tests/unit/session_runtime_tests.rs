use super::*;
use crate::prompt_render::REASON_EFFORT_GUIDANCE;
use crate::{
    CapabilityRegistry, CoreActionKind, CoreProfile, CoreTopicEvent, FinishedTurnProjection,
    HostDecision, NoopTurnUi, TurnInputAdmission, TurnStopDetail, TurnStopReason,
    CORE_TOPIC_CONTEXT_COMPRESS,
};
use serde_json::Value;
use std::collections::VecDeque;
use std::{fs, thread};

fn tmp_dir(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);
    // Time and PID alone can collide between parallel tests. Exclusive
    // creation reserves the path; never delete a directory owned by another
    // fixture (including one left by an earlier process with the same PID).
    for _ in 0..128 {
        let dir = std::env::temp_dir().join(format!(
            "timem_session_runtime_{}_{}_{}_{}",
            name,
            std::process::id(),
            epoch_millis(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("cannot create test directory {}: {error}", dir.display()),
        }
    }
    panic!("could not reserve a unique test directory for {name}");
}

#[test]
fn same_named_test_directories_are_isolated_and_preserve_existing_files() {
    let mut directories = Vec::new();
    let mut collision = None;
    for _ in 0..64 {
        let dir = tmp_dir("directory_isolation");
        if directories.contains(&dir) {
            collision = Some(dir);
            break;
        }
        fs::write(dir.join("sentinel"), "must survive another fixture").unwrap();
        directories.push(dir);
    }
    let preserved = directories.iter().all(|dir| {
        fs::read_to_string(dir.join("sentinel"))
            .is_ok_and(|value| value == "must survive another fixture")
    });
    for dir in &directories {
        let _ = fs::remove_dir_all(dir);
    }
    assert!(
        collision.is_none(),
        "same-name fixture reused and erased {collision:?}"
    );
    assert!(
        preserved,
        "allocating a fixture must not erase another fixture's files"
    );
}

fn test_core(
    static_prompt: impl Into<String>,
    profile: CoreProfile,
    memory_dir: impl AsRef<std::path::Path>,
) -> AgentCore {
    let mut core = AgentCore::new(static_prompt, profile, memory_dir);
    core.set_capability_registry(CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    core
}

fn test_profile() -> CoreProfile {
    CoreProfile {
        model: "test-model".to_string(),
    }
}

fn test_config() -> ModelServiceConfig {
    ModelServiceConfig {
        interaction: Default::default(),
        model: "test-model".to_string(),
        api_key: "dummy".to_string(),
        http_headers: Default::default(),
        request_fields: Default::default(),
        base_url: "http://127.0.0.1:9/v1".to_string(),
        api_protocol: crate::ApiProtocol::OpenAiCompatible,
        timeout_secs: 1,
        max_llm_input_tokens: 100_000,
        max_llm_output_tokens: 10_000,
        response_protocol: crate::ResponseProtocolKind::Json,
        openai_compatible: crate::OpenAiCompatibleOptions::default(),
        http_transport: Default::default(),
    }
}

#[test]
fn higher_than_h0_trailer_is_injected_only_for_a_real_reasoning_upgrade() {
    use crate::model_requirements::EndpointRequirements;

    let mut config = test_config();
    config.openai_compatible.requirements = EndpointRequirements {
        version: 1,
        provider: Some("openai".into()),
        allowed_reasoning: Some(vec!["low".into(), "high".into(), "max".into()]),
        adaptive_reasoning: Some(true),
        ..Default::default()
    };
    config.openai_compatible.reasoning_effort = Some("low".into());

    let base = format!("body\n\n{}", crate::prompt_render::RESPONSE_TRAILER);
    let mut h0_request = crate::ModelInteractionRequest::inline(base.clone());
    h0_request.critical_reasoning = false;
    assert_eq!(
        apply_reasoning_change_trailer(&config, &mut h0_request, None),
        None
    );
    assert_eq!(h0_request.rendered_prompt, base);

    let mut upgraded_request = crate::ModelInteractionRequest::inline(base.clone());
    upgraded_request.critical_reasoning = true;
    let upgrade = apply_reasoning_change_trailer(&config, &mut upgraded_request, None).unwrap();
    assert_eq!(
        (upgrade.from.as_str(), upgrade.to.as_str()),
        ("low", "high")
    );
    assert!(upgraded_request
        .rendered_prompt
        .ends_with(crate::prompt_render::REASONING_INTENSITY_UPGRADE_TRAILER));

    config.openai_compatible.requirements.adaptive_reasoning = Some(false);
    let mut non_upgraded_critical = crate::ModelInteractionRequest::inline(base.clone());
    non_upgraded_critical.critical_reasoning = true;
    assert_eq!(
        apply_reasoning_change_trailer(&config, &mut non_upgraded_critical, None),
        None
    );
    assert_eq!(non_upgraded_critical.rendered_prompt, base);
}

#[test]
fn higher_than_h0_trailer_preserves_context_compression_protocol() {
    use crate::model_requirements::EndpointRequirements;

    let mut config = test_config();
    config.openai_compatible.requirements = EndpointRequirements {
        version: 1,
        provider: Some("openai".into()),
        allowed_reasoning: Some(vec!["low".into(), "high".into(), "max".into()]),
        adaptive_reasoning: Some(true),
        ..Default::default()
    };
    config.openai_compatible.reasoning_effort = Some("low".into());

    for (source, expected) in [
        (
            crate::prompt_render::CONTEXT_COMPRESS_REQUIRED_TRAILER,
            crate::prompt_render::REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER,
        ),
        (
            crate::prompt_render::MANUAL_CONTEXT_COMPRESS_TRAILER,
            crate::prompt_render::REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER,
        ),
    ] {
        let mut request = crate::ModelInteractionRequest::inline(format!("body\n\n{source}"));
        request.critical_reasoning = true;
        assert!(apply_reasoning_change_trailer(&config, &mut request, None).is_some());
        let (body, trailer) =
            crate::prompt_render::split_formatted_response_trailer(&request.rendered_prompt);
        assert_eq!(body, "body");
        assert_eq!(trailer.as_deref(), Some(expected));
        assert!(request
            .rendered_prompt
            .ends_with("Your tool calls must start with context_compress:"));
    }
}

#[test]
fn every_context_compression_trailer_carries_the_data_loss_caution() {
    let caution = crate::prompt_render::CONTEXT_COMPRESS_CAUTION;
    assert!(caution.contains("prone to data loss and directional drift"));
    // The trailer must tell the model which state the runtime re-provides so
    // the summary spends its budget on the model's own work state.
    assert!(caution.contains("automatically re-provides"));
    assert!(caution.contains("session work file"));
    assert!(caution.contains("AGENTS.md"));
    assert!(caution.contains("running background jobs"));
    assert!(caution.contains("strictly avoid deviating from the primary objective"));
    assert!(caution.contains("Synthesize historical memos—especially the ##USER inputs history"));
    assert!(caution.contains("when executing context compression"));

    for trailer in [
        crate::prompt_render::CONTEXT_COMPRESS_REQUIRED_TRAILER,
        crate::prompt_render::MANUAL_CONTEXT_COMPRESS_TRAILER,
        crate::prompt_render::REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER,
        crate::prompt_render::REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER,
    ] {
        assert!(trailer.contains(caution), "{trailer}");
        // Natural order: the trigger instruction first, then the caution, and
        // the mandatory-call sentence last.
        assert!(
            trailer.find("compress it now").unwrap() < trailer.find("prone to data loss").unwrap(),
            "{trailer}"
        );
        assert!(
            trailer.ends_with("Your tool calls must start with context_compress:"),
            "{trailer}"
        );
    }
    // The upgraded variants keep the reasoning lead-in ahead of the caution.
    assert!(
        crate::prompt_render::REASONING_UPGRADED_CONTEXT_COMPRESS_TRAILER
            .starts_with("This request is using stronger reasoning")
    );
    assert!(
        crate::prompt_render::REASONING_UPGRADED_MANUAL_CONTEXT_COMPRESS_TRAILER
            .starts_with("This request is using stronger reasoning")
    );
}

fn usage(prompt_tokens: u32, completion_tokens: u32) -> UsageStats {
    UsageStats {
        llm_calls: 1,
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens + completion_tokens,
        ..UsageStats::zero()
    }
}

fn llm(content: impl Into<String>, prompt_tokens: u32, truncated: bool) -> LlmResponse {
    let mut content = content.into();
    let xml_issue = crate::response_protocol::xml_suite::parse_xml_envelope(
        &content,
        &CapabilityRegistry::builtin_for_host(
            crate::capability::CapabilityHostProfile::with_local_command_execution(),
        ),
    )
    .repair_issue;
    if matches!(
        xml_issue.as_deref(),
        Some(
            "finish_confirm_required_before_final_answer"
                | "xml_recovered_final_answer_requires_retry"
        )
    ) && !content.contains("<finish_confirm")
    {
        let confirmed = format!(
            "<finish_confirm>{}</finish_confirm>",
            crate::response_protocol::xml_suite::FINISH_CONFIRM_PREFIX
        );
        if let Some(insertion_point) = content
            .find("<toolgen_retrospect")
            .or_else(|| content.find("<final_answer"))
        {
            content.insert_str(insertion_point, &confirmed);
        }
    }
    LlmResponse {
        tool_calls: Vec::new(),
        content,
        model_name: "test-model".to_string(),
        usage: usage(prompt_tokens, 10),
        truncated,
    }
}

fn prompt_field_values(prompt: &str, field: &str) -> Vec<String> {
    let prefix = format!("{field}: ");
    prompt
        .lines()
        .filter_map(|line| {
            if let Some(value) = line.strip_prefix(&prefix) {
                return Some(value.to_string());
            }
            if line.starts_with("[BEGIN DELTA ") {
                if let Some(rest) = line.split_once(&prefix).map(|(_, rest)| rest) {
                    let value = rest.split([',', ']']).next().unwrap_or_default().trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
            None
        })
        .collect()
}

fn read_audit_events(path: &Path) -> Vec<Value> {
    let stream = crate::audit::api_audit_stream_path(path);
    let doc = crate::audit::read_api_audit_doc(&stream).unwrap();
    doc["events"].as_array().unwrap().clone()
}

#[cfg(unix)]
fn shell_quote(path: &Path) -> String {
    let raw = path.to_string_lossy();
    format!("'{}'", raw.replace('\'', "'\\''"))
}

#[cfg(unix)]
fn wait_until_process_stops(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while process_is_executing(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    !process_is_executing(pid)
}

#[cfg(unix)]
fn process_is_executing(pid: u32) -> bool {
    let mut status = 0;
    let wait = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, libc::WNOHANG) };
    if wait == pid as libc::pid_t {
        return false;
    }
    if wait == 0 {
        return true;
    }
    if let Ok(output) = std::process::Command::new("/bin/ps")
        .arg("-o")
        .arg("stat=")
        .arg("-p")
        .arg(pid.to_string())
        .output()
    {
        if !output.status.success() {
            return false;
        }
        let stat = String::from_utf8_lossy(&output.stdout);
        let state = stat.trim();
        return !state.is_empty() && !state.starts_with('Z') && !state.contains('Z');
    }
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn audit_event_count(events: &[Value], event_type: &str) -> usize {
    events
        .iter()
        .filter(|event| event["type"] == event_type)
        .count()
}

fn audit_event<'a>(events: &'a [Value], event_type: &str) -> Option<&'a Value> {
    events.iter().find(|event| event["type"] == event_type)
}

struct ReplayModel {
    responses: VecDeque<Result<LlmResponse, String>>,
    prompts: Vec<String>,
}

impl ReplayModel {
    fn new(responses: impl IntoIterator<Item = Result<LlmResponse, String>>) -> Self {
        Self {
            responses: responses.into_iter().collect(),
            prompts: Vec::new(),
        }
    }
}

impl ModelClient for ReplayModel {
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
}

struct DelayedFirstReplayModel {
    inner: ReplayModel,
    first_delay: Duration,
    calls: usize,
}

impl DelayedFirstReplayModel {
    fn new(
        first_delay: Duration,
        responses: impl IntoIterator<Item = Result<LlmResponse, String>>,
    ) -> Self {
        Self {
            inner: ReplayModel::new(responses),
            first_delay,
            calls: 0,
        }
    }
}

impl ModelClient for DelayedFirstReplayModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        prompt: &str,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        if self.calls == 1 {
            thread::sleep(self.first_delay);
        }
        self.inner
            .call_model(config, prompt, audit_file, should_cancel)
    }
}

struct PollingReplayModel {
    inner: ReplayModel,
}

struct DelayBeforeFirstModelUi {
    delay: Duration,
    delayed: bool,
}

impl TurnUi for DelayBeforeFirstModelUi {
    fn drain_user_supplements(&mut self) -> Vec<String> {
        if !self.delayed {
            self.delayed = true;
            thread::sleep(self.delay);
        }
        Vec::new()
    }
}

// A file becomes visible before shell redirection finishes writing it. These
// fixtures publish one newline-terminated record; cancellation must not kill
// the writer between creating the file and completing that record.
#[cfg(unix)]
fn ready_record_complete(path: &Path) -> bool {
    fs::read(path).is_ok_and(|record| record.len() > 1 && record.ends_with(b"\n"))
}

#[cfg(unix)]
struct CancelWhenFilesReadyUi {
    started: Instant,
    ready_files: [std::path::PathBuf; 2],
    hard_timeout: Duration,
}

#[cfg(unix)]
impl TurnUi for CancelWhenFilesReadyUi {
    fn is_cancel_requested(&mut self) -> bool {
        self.ready_files
            .iter()
            .all(|path| ready_record_complete(path))
            || self.started.elapsed() >= self.hard_timeout
    }
}

#[cfg(unix)]
#[test]
fn cancellation_fixture_waits_for_complete_ready_records() {
    let dir = tmp_dir("cancel_ready_records");
    let paths = [dir.join("child.pid"), dir.join("other.ready")];
    let mut direct = CancelWhenFilesReadyUi {
        started: Instant::now(),
        ready_files: paths.clone(),
        hard_timeout: Duration::from_secs(30),
    };
    let mut observations = Vec::new();
    observations.push(direct.is_cancel_requested());
    // Redirection creates the destination before echo writes the PID.
    fs::write(&paths[0], "").unwrap();
    fs::write(&paths[1], "uploaded\n").unwrap();
    observations.push(direct.is_cancel_requested());
    fs::write(&paths[0], "123").unwrap();
    observations.push(direct.is_cancel_requested());
    fs::write(&paths[0], "12345\n").unwrap();
    observations.push(direct.is_cancel_requested());
    fs::remove_dir_all(dir).unwrap();

    assert_eq!(
        observations,
        [false, false, false, true],
        "cancellation must wait for the complete newline-terminated record, not file creation"
    );
}

impl PollingReplayModel {
    fn new(responses: impl IntoIterator<Item = Result<LlmResponse, String>>) -> Self {
        Self {
            inner: ReplayModel::new(responses),
        }
    }
}

impl ModelClient for PollingReplayModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        prompt: &str,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let _ = should_cancel();
        self.inner
            .call_model(config, prompt, audit_file, should_cancel)
    }
}

#[derive(Default)]
struct RetryRecordingUi {
    retries: Vec<(u32, u32, Duration, String)>,
    events: Vec<CoreTopicEvent>,
}

impl TurnUi for RetryRecordingUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.events.extend_from_slice(events);
    }

    fn on_model_retry(&mut self, attempt: u32, max_attempts: u32, delay: Duration, error: &str) {
        self.retries
            .push((attempt, max_attempts, delay, error.to_string()));
    }
}

#[derive(Default)]
struct SupplementDuringModelUi {
    injected: bool,
    pending: Vec<String>,
}

impl TurnUi for SupplementDuringModelUi {
    fn take_cancel_request(&mut self) -> bool {
        false
    }

    fn is_cancel_requested(&mut self) -> bool {
        if !self.injected {
            self.injected = true;
            self.pending.push("补充：请按最新指示重新回答".to_string());
        }
        false
    }

    fn drain_user_supplements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }
}

struct SupplementModelDispatchTimeoutUi {
    injected: bool,
    dispatch_timeout: Option<Duration>,
    pending: Vec<String>,
}

impl SupplementModelDispatchTimeoutUi {
    fn new() -> Self {
        Self {
            injected: false,
            dispatch_timeout: None,
            pending: Vec::new(),
        }
    }
}

impl TurnUi for SupplementModelDispatchTimeoutUi {
    fn take_user_supplement_model_dispatch_timeout(&mut self) -> Option<Duration> {
        if !self.injected {
            self.injected = true;
            self.pending
                .push("补充：请在当前状态下重新规划".to_string());
            self.dispatch_timeout = Some(Duration::from_millis(30_001));
        }
        self.dispatch_timeout
    }

    fn drain_user_supplements(&mut self) -> Vec<String> {
        self.dispatch_timeout = None;
        std::mem::take(&mut self.pending)
    }
}

struct SupplementModelDispatchTimeoutModel {
    prompts: Vec<String>,
}

impl ModelClient for SupplementModelDispatchTimeoutModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &std::path::Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let _ = should_cancel;
        self.prompts.push(prompt.to_string());
        if self.prompts.len() == 1 {
            return Ok(llm(
                r#"{"free_talk":"开始长时间本地动作。","working_still_action":[{"run_bash":{"cmd":"sleep 3","timeout_ms":10000}}]}"#,
                1_000,
                false,
            ));
        }
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已按超时后的新输入继续。"}"#,
            1_200,
            false,
        ))
    }
}

#[derive(Default)]
struct SupplementAndExpansionUi {
    injected: bool,
    pending: Vec<String>,
}

#[derive(Default)]
struct SupplementAtFinalBoundaryUi {
    drain_calls: u32,
    inject_at_drain: u32,
}

impl TurnUi for SupplementAtFinalBoundaryUi {
    fn drain_user_supplements(&mut self) -> Vec<String> {
        self.drain_calls += 1;
        if self.drain_calls == self.inject_at_drain {
            vec!["补充：请在最终结束前纳入这条指示".to_string()]
        } else {
            Vec::new()
        }
    }
}

#[derive(Default)]
struct SupplementAtTerminalRepairUi {
    responses: u32,
    pending: Vec<String>,
}

impl TurnUi for SupplementAtTerminalRepairUi {
    fn on_model_response(&mut self, _round: u32, _usage: &UsageStats, _content: &str) {
        self.responses += 1;
        if self.responses == crate::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1 {
            self.pending
                .push("补充：这条内容不能复活已经失败的 turn".to_string());
        }
    }

    fn drain_user_supplements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }
}

impl TurnUi for SupplementAndExpansionUi {
    fn take_cancel_request(&mut self) -> bool {
        false
    }

    fn is_cancel_requested(&mut self) -> bool {
        if !self.injected {
            self.injected = true;
            self.pending
                .push("补充：不要展开旧输出，重新回答".to_string());
        }
        false
    }

    fn drain_user_supplements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }
}

/// Simulates a restart followed by the user immediately clicking manual
/// context compression: the direct-resume turn starts while the Host has
/// already set the manual-compact flag.
struct ManualCompactOnceUi {
    requested: bool,
    topics: Vec<CoreTopicEvent>,
}

impl ManualCompactOnceUi {
    fn new() -> Self {
        Self {
            requested: true,
            topics: Vec::new(),
        }
    }
}

impl TurnUi for ManualCompactOnceUi {
    fn take_manual_context_compress_request(&mut self) -> bool {
        std::mem::replace(&mut self.requested, false)
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.topics.extend_from_slice(events);
    }
}

#[test]
fn every_model_request_lists_still_running_commands_with_the_creating_tool_call_id() {
    let dir = tmp_dir("still_running_model_prompt");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"working_still_action":{"run_bash":{"cmd":"sleep 30","background":true}}}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"background task started"}"#,
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "start background work",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "background task started");
    assert_eq!(model.prompts.len(), 2);
    assert!(!model.prompts[0].contains("#### jobmanager"));
    let second = &model.prompts[1];
    assert!(second.contains("## RUNTIME"), "{second}");
    assert!(!second.contains("RUNTIME_INFO"), "{second}");
    assert!(second.contains("#### jobmanager"), "{second}");
    assert!(
        second.contains("| pid | elapsed | created by tool_call id | command | notes |"),
        "{second}"
    );
    assert!(second.contains("`sleep 30`"), "{second}");
    let call_id = second
        .lines()
        .find(|line| line.starts_with("| ") && line.contains('`'))
        .and_then(|line| line.split('`').nth(3))
        .expect("tool call id in still-running table");
    assert_eq!(call_id.len(), 6, "{second}");
    assert!(call_id.chars().all(|ch| ch.is_ascii_hexdigit()), "{second}");
    assert!(
        second.contains(&format!(r#""tool_call_id":"{call_id}""#)),
        "{second}"
    );
    assert!(
        second.contains(&format!("- {call_id}: run_bash")),
        "{second}"
    );
    assert_eq!(second.matches("#### jobmanager").count(), 1, "{second}");
    assert_eq!(
        core.render_prompt().matches("#### jobmanager").count(),
        0,
        "the reminder is request-scoped and must not accumulate in prompt history"
    );

    core.shell_jobs
        .cancel_unfinished_for_session("test_session");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_turn_uses_model_service_config_response_protocol_over_core_state() {
    let dir = tmp_dir("runtime_config_protocol_wins");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut model = ReplayModel::new([Ok(llm(
        r#"<ASSISTANT><final_answer>xml config wins</final_answer></ASSISTANT>"#,
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "xml config wins");
    assert_eq!(outcome.repair_issue, None);
}

#[test]
fn request_reasoning_marks_only_effective_model_steps_under_the_same_policy() {
    let mut config = test_config();
    config.interaction.model_endpoint_id = Some("ep".into());
    config.openai_compatible.requirements.version = 1;
    config.openai_compatible.requirements.adaptive_reasoning = Some(true);
    config.openai_compatible.requirements.allowed_reasoning = Some(vec![
        "low".into(),
        "medium".into(),
        "high".into(),
        "max".into(),
    ]);
    let mut request = ModelInteractionRequest::inline("test");
    for (daily, critical, offset, expected, adjusted) in [
        ("medium", false, 0, "medium", false),
        ("medium", false, 1, "high", true),
        ("medium", false, -1, "low", true),
        ("low", false, -1, "low", false),
        ("max", false, 1, "max", false),
        // H1 alone reaches high. Only a boost beyond high changes the request.
        ("medium", true, 0, "high", false),
        ("medium", true, 1, "high", false),
        ("medium", true, -1, "high", false),
        ("medium", true, 2, "max", true),
    ] {
        config.openai_compatible.reasoning_effort = Some(daily.into());
        request.critical_reasoning = critical;
        request.reasoning_adjust = offset;
        let live = request_reasoning(&config, &request).unwrap();
        assert_eq!(
            (live.effort.as_str(), live.model_adjusted),
            (expected, adjusted),
            "daily={daily} critical={critical} offset={offset}"
        );
    }
}

#[test]
fn reason_effort_native_rounds_match_active_projection_and_restore_each_turn() {
    #[derive(Default)]
    struct Trace {
        current: Option<String>,
        revision: u64,
        requests: Vec<String>,
        model_adjusted: bool,
        adjustments: Vec<bool>,
    }
    impl TurnUi for Trace {
        fn on_turn_projection(&mut self, projection: &TurnProjection) {
            self.current = match projection {
                TurnProjection::Active(active) => active.reasoning.as_ref().map(|live| {
                    assert_eq!(live.endpoint_id, "ep");
                    assert_eq!(live.selection_revision, self.revision);
                    self.model_adjusted = live.model_adjusted;
                    live.effort.clone()
                }),
                TurnProjection::Finished(_) => None,
            };
        }
        fn apply_pending_model_service_route(
            &mut self,
            _: &mut AgentCore,
            config: &mut ModelServiceConfig,
            _: &mut Vec<ModelServiceConfig>,
        ) -> bool {
            // While request 5 is in flight the user selects medium again.
            // The delayed boost must not hide this pick even though H0 is unchanged.
            if self.requests.len() == 5 && self.revision == 7 {
                self.revision += 1;
                config.interaction.reasoning_selection_revision = self.revision;
                return true;
            }
            false
        }
        fn on_model_api_request(&mut self, _: u32, _: &ModelInteractionRequest, payload: &Value) {
            let effort = payload["reasoning"]["effort"].as_str().unwrap();
            assert_eq!(self.current.as_deref(), Some(effort));
            self.adjustments.push(self.model_adjusted);
            let instructions = payload["instructions"].as_str().unwrap();
            assert_eq!(instructions.matches(REASON_EFFORT_GUIDANCE).count(), 1);
            self.requests.push(effort.into());
        }
    }
    let dir = tmp_dir("turn_effort");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut cfg = test_config();
    cfg.api_protocol = crate::ApiProtocol::OpenAiResponses;
    cfg.interaction.tool_call_mode = crate::ToolCallMode::Native;
    cfg.interaction.model_endpoint_id = Some("ep".into());
    cfg.interaction.reasoning_auto_adjust = true;
    cfg.interaction.reasoning_selection_revision = 7;
    cfg.openai_compatible.requirements.version = 1;
    cfg.openai_compatible.requirements.allowed_reasoning =
        Some(vec!["low".into(), "medium".into(), "high".into()]);
    cfg.openai_compatible.reasoning_effort = Some("medium".into());
    let mut trace = Trace {
        revision: 7,
        ..Default::default()
    };
    for op in ["boost", "decrease", "boost"] {
        let mut model = ReplayModel::new(
            [
                ("reason_effort", serde_json::json!({"op":op})),
                ("task_finished", serde_json::json!({"summary":"done"})),
            ]
            .into_iter()
            .map(|(name, arguments)| {
                Ok(LlmResponse {
                    content: String::new(),
                    model_name: cfg.model.clone(),
                    usage: usage(100, 10),
                    truncated: false,
                    tool_calls: vec![crate::NativeToolCall {
                        assistant_continuation: None,
                        id: format!("{op}_{name}"),
                        name: name.into(),
                        raw_arguments: arguments.to_string(),
                        arguments,
                    }],
                })
            }),
        );
        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut cfg,
            TurnInput {
                input: op,
                session: "test_session",
                audit_file: &dir.join("audit.json"),
                runtime: "test",
                run_bash_target: "test_machine",
                additional_context: None,
                images: &[],
            },
            &mut trace,
            None,
            &mut model,
        );
        assert_eq!(outcome.text, "done");
        assert_eq!(core.reasoning_adjust(), 0);
        assert_eq!(trace.current, None);
        assert_eq!(
            cfg.openai_compatible.reasoning_effort.as_deref(),
            Some("medium")
        );
    }
    assert_eq!(
        trace.requests,
        ["medium", "high", "medium", "low", "medium", "medium"]
    );
    // New Turns and the manual re-selection before request six reset the offset.
    assert_eq!(trace.adjustments, [false, true, false, true, false, false]);
    let _ = fs::remove_dir_all(dir);
}

struct NativeFinishModel;
impl ModelClient for NativeFinishModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: "call_finish_preview".to_string(),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": "Native summary delivered early."}),
                raw_arguments: "{\"summary\":\"Native summary delivered early.\"}".to_string(),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(100, 10),
            truncated: false,
        })
    }
}

#[derive(Default)]
struct FinishPreviewOrderUi {
    log: Vec<String>,
}

impl TurnUi for FinishPreviewOrderUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for event in events {
            if event.topic.name != "core.model.preview" {
                continue;
            }
            let response = &event.payload["response"];
            self.log.push(format!(
                "preview:{}:{}",
                response["status"].as_str().unwrap_or("null"),
                response["text"].as_str().unwrap_or_default()
            ));
        }
    }

    fn on_turn_projection(&mut self, projection: &TurnProjection) {
        let label = match projection {
            TurnProjection::Active(_) => "active",
            TurnProjection::Finished(_) => "finished",
        };
        self.log.push(format!("projection:{label}"));
    }
}

#[derive(Default)]
struct StreamingFinishModel {
    truncate_first: bool,
    calls: u32,
}

impl ModelClient for StreamingFinishModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_non_streaming_call".to_string())
    }

    fn call_model_interaction_streaming(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let truncated = self.truncate_first && self.calls == 1;
        if self.truncate_first && !truncated {
            assert_eq!(self.calls, 2);
            assert!(request.rendered_prompt.contains("上一次已收到的截断回复"));
        }
        let (summary, fragments) = if self.truncate_first && !truncated {
            ("小步完成", ["{\"summary\":\"小", "步", "完成\"}"])
        } else {
            ("乐观流式输出", ["{\"summary\":\"乐观", "流式", "输出\"}"])
        };
        for (index, fragment) in fragments.iter().enumerate() {
            let mut function = serde_json::Map::new();
            if index == 0 {
                function.insert("name".to_string(), serde_json::json!("task_finished"));
            }
            function.insert("arguments".to_string(), serde_json::json!(fragment));
            let event = serde_json::json!({
                "choices": [{ "delta": { "tool_calls": [{
                    "index": 0,
                    "function": serde_json::Value::Object(function),
                }]}}]
            });
            on_content(&event);
        }
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: "call_finish_stream".to_string(),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": summary}),
                raw_arguments: String::new(),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(100, 10),
            truncated,
        })
    }
}

#[test]
fn truncated_native_finish_preview_never_confirms_final() {
    let dir = tmp_dir("truncated_native_finish_preview");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut model = StreamingFinishModel {
        truncate_first: true,
        ..Default::default()
    };
    let mut ui = FinishPreviewOrderUi::default();
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "short answer",
            session: "truncated_native_finish_preview",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(model.calls, 2);
    assert_eq!(outcome.text, "小步完成");
    assert!(ui.log.iter().any(|entry| entry == "preview:streaming:乐观"));
    assert!(!ui
        .log
        .iter()
        .any(|entry| entry == "preview:final:乐观流式输出"));
    assert!(ui.log.iter().any(|entry| entry == "preview:final:小步完成"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn native_task_finished_summary_streams_optimistically_then_confirms_final() {
    let dir = tmp_dir("native_finish_optimistic_stream");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut model = StreamingFinishModel::default();
    let mut ui = FinishPreviewOrderUi::default();

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "answer in one shot",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "乐观流式输出");
    // The optimistic fragments must surface as streaming previews before the
    // authoritative confirmation arrives.
    let streaming_prefix = ui
        .log
        .iter()
        .filter(|entry| entry.starts_with("preview:streaming:"))
        .map(|entry| entry.strip_prefix("preview:streaming:").unwrap())
        .collect::<Vec<_>>();
    assert!(
        streaming_prefix.contains(&"乐观") && streaming_prefix.contains(&"乐观流式"),
        "summary fragments must stream progressively, log: {:?}",
        ui.log
    );
    let confirmed = ui
        .log
        .iter()
        .position(|entry| entry == "preview:final:乐观流式输出")
        .expect("optimistic summary must settle Final");
    let finished = ui
        .log
        .iter()
        .position(|entry| entry == "projection:finished")
        .expect("finished projection");
    assert!(confirmed < finished, "log: {:?}", ui.log);
    // The confirmed Final must come from the optimistic stream itself, not a
    // redundant end-of-turn replacement publish.
    assert_eq!(
        ui.log
            .iter()
            .filter(|entry| entry.starts_with("preview:final:"))
            .count(),
        1,
        "duplicate final publishes, log: {:?}",
        ui.log
    );
    let _ = fs::remove_dir_all(dir);
}

/// Streams two answer chunks back-to-back, then idles while polling
/// `should_cancel` every ~10ms exactly like the real transport's wait loop.
/// The second chunk lands inside the core preview coalescing window; the
/// trailing flush must publish it once the window elapses even though no
/// further stream event arrives before the response completes.
struct QuietStreamPreviewModel;

impl ModelClient for QuietStreamPreviewModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_non_streaming_call".to_string())
    }

    fn call_model_interaction_streaming(
        &mut self,
        _config: &ModelServiceConfig,
        _request: &ModelInteractionRequest,
        _audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        let chunk = |text: &str| serde_json::json!({"choices": [{"delta": {"content": text}}]});
        on_content(&chunk("<ASSISTANT><final_answer>alpha"));
        on_content(&chunk(" beta"));
        // Idle well past the 100ms coalescing window: the flush rides on the
        // transport's cancel poll (nominally every 10ms), and a loaded runner
        // (macOS) stretches both the sleep and the poll. A 60ms margin let
        // the stream complete before the due poll tick; 300ms cannot.
        let idle = Instant::now();
        while idle.elapsed() < Duration::from_millis(400) {
            if should_cancel() {
                return Err("cancelled_by_user".to_string());
            }
            thread::sleep(Duration::from_millis(10));
        }
        on_content(&chunk("</final_answer></ASSISTANT>"));
        Ok(llm(
            "<ASSISTANT><final_answer>alpha beta</final_answer></ASSISTANT>",
            1_000,
            false,
        ))
    }
}

#[test]
fn quiet_stream_trailing_preview_frame_flushes_after_coalescing_window() {
    let dir = tmp_dir("stream_preview_trailing_flush");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut model = QuietStreamPreviewModel;
    let mut ui = FinishPreviewOrderUi::default();

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "stream with a quiet gap",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "alpha beta");
    let streaming = ui
        .log
        .iter()
        .filter_map(|entry| entry.strip_prefix("preview:streaming:"))
        .collect::<Vec<_>>();
    assert!(
        streaming.contains(&"alpha"),
        "first chunk must publish immediately: {:?}",
        ui.log
    );
    assert!(
        streaming.contains(&"alpha beta"),
        "withheld trailing chunk must flush while the stream is quiet: {:?}",
        ui.log
    );
    let trailing = ui
        .log
        .iter()
        .position(|entry| entry == "preview:streaming:alpha beta")
        .unwrap();
    let final_publish = ui
        .log
        .iter()
        .position(|entry| entry == "preview:final:alpha beta")
        .expect("settled final preview");
    assert!(trailing < final_publish, "log: {:?}", ui.log);
    let _ = fs::remove_dir_all(dir);
}

struct MemoGuardFinishModel {
    calls: usize,
}

impl ModelClient for MemoGuardFinishModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_non_streaming_call".to_string())
    }

    fn call_model_interaction_streaming(
        &mut self,
        config: &ModelServiceConfig,
        _request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        let summary = match self.calls {
            1 => "第一次过早收尾",
            _ => "耗尽守卫后放行",
        };
        if self.calls == 1 {
            let fragments = ["{\"summary\":\"第一次", "过早收尾\"}"];
            for (index, fragment) in fragments.iter().enumerate() {
                let mut function = serde_json::Map::new();
                if index == 0 {
                    function.insert("name".to_string(), serde_json::json!("task_finished"));
                }
                function.insert("arguments".to_string(), serde_json::json!(fragment));
                on_content(&serde_json::json!({
                    "choices": [{ "delta": { "tool_calls": [{
                        "index": 0,
                        "function": serde_json::Value::Object(function),
                    }]}}]
                }));
            }
        }
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: format!("call_memo_{}", self.calls),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": summary}),
                raw_arguments: String::new(),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(100, 10),
            truncated: false,
        })
    }
}

#[test]
fn intercepted_task_finish_demotes_optimistic_summary_to_intermediate() {
    let dir = tmp_dir("native_finish_memo_demotion");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_active_memo("长任务目标".to_string());
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut model = MemoGuardFinishModel { calls: 0 };
    let mut ui = FinishPreviewOrderUi::default();

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "finish with memo active",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    // The memo guard intercepts the first three finishes; the fourth passes.
    assert_eq!(model.calls, 4, "memo guard must intercept early finishes");
    assert_eq!(outcome.text, "耗尽守卫后放行");
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::TurnFinished));
    // The optimistic first-attempt summary must be demoted to a settled
    // intermediate while the turn keeps working, never left claiming Final.
    let demoted = ui
        .log
        .iter()
        .position(|entry| entry == "preview:intermediate:第一次过早收尾")
        .unwrap_or_else(|| {
            panic!(
                "optimistic summary must demote to intermediate, log: {:?}",
                ui.log
            )
        });
    let confirmed = ui
        .log
        .iter()
        .position(|entry| entry == "preview:final:耗尽守卫后放行")
        .unwrap_or_else(|| panic!("authoritative summary must settle Final, log: {:?}", ui.log));
    let finished = ui
        .log
        .iter()
        .position(|entry| entry == "projection:finished")
        .expect("finished projection");
    assert!(
        demoted < confirmed && confirmed < finished,
        "log: {:?}",
        ui.log
    );
    assert!(
        !ui.log
            .iter()
            .any(|entry| entry == "preview:final:第一次过早收尾"),
        "intercepted finish must never claim Final, log: {:?}",
        ui.log
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn native_task_finished_publishes_final_preview_before_finished_projection() {
    let dir = tmp_dir("native_finish_final_preview");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut model = NativeFinishModel;
    let mut ui = FinishPreviewOrderUi::default();

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "finish now",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "Native summary delivered early.");
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::TurnFinished));
    let preview_index = ui
        .log
        .iter()
        .position(|entry| entry == "preview:final:Native summary delivered early.")
        .expect("task_finished summary must be published as a Final preview");
    let finished_index = ui
        .log
        .iter()
        .position(|entry| entry == "projection:finished")
        .expect("finished projection must be published");
    assert!(
        preview_index < finished_index,
        "the Final preview must reach live UI before the finished projection; log: {:?}",
        ui.log
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn turn_focus_reminder_schedule_respects_periods_and_skips_backlog() {
    let interval = Duration::from_secs(10 * 60);
    let config = crate::ReminderTipsConfig::default();
    let tips = config.schedules[0].tips.clone();
    let mut schedules = TurnReminderSchedules::new("turn_test", &config);

    assert!(tips
        .iter()
        .all(|reminder| reminder.starts_with("TIPS: ") && reminder.is_ascii()));

    assert!(schedules
        .take_due_time(interval - Duration::from_nanos(1))
        .is_empty());
    let first = schedules.take_due_time(interval);
    assert_eq!(first.len(), 1);
    assert!(tips.contains(&first[0]));
    assert!(schedules
        .take_due_time(interval + Duration::from_secs(1))
        .is_empty());

    let jumped = schedules.take_due_time(interval * 4);
    assert_eq!(jumped.len(), 1);
    assert!(tips.contains(&jumped[0]));
    assert!(schedules.take_due_time(interval * 4).is_empty());
}

#[test]
fn turn_reasoning_reminder_schedule_uses_configured_round_interval() {
    let config = crate::ReminderTipsConfig::default();
    let schedule = &config.schedules[1];
    let interval = schedule
        .every_rounds
        .expect("reasoning reminder should define a round interval");
    let tips = schedule.tips.clone();
    let mut schedules = TurnReminderSchedules::new("turn_test", &config);

    assert!(tips
        .iter()
        .all(|reminder| reminder.starts_with("TIPS: ") && reminder.is_ascii()));

    assert!(schedules.take_due_rounds(interval - 1).is_empty());
    let first = schedules.take_due_rounds(interval);
    assert_eq!(first.len(), 1);
    assert!(tips.contains(&first[0]));
    assert!(schedules.take_due_rounds(interval).is_empty());
    assert!(schedules
        .take_due_rounds(interval.saturating_mul(2) - 1)
        .is_empty());

    let second_boundary = interval.saturating_mul(2);
    let second = schedules.take_due_rounds(second_boundary);
    assert_eq!(second.len(), 1);
    assert!(tips.contains(&second[0]));
    assert!(schedules.take_due_rounds(second_boundary).is_empty());
}

#[test]
fn none_selection_skips_injection_but_consumes_the_due_period() {
    let config = crate::ReminderTipsConfig {
        schedules: vec![crate::ReminderScheduleConfig {
            every_minutes: None,
            every_rounds: Some(2),
            tips: vec!["NONE".to_string()],
        }],
    };
    let mut schedules = TurnReminderSchedules::new("turn_none", &config);
    assert!(schedules.take_due_rounds(2).is_empty());
    assert_eq!(schedules.rounds[0].last_emitted_period, 1);
    assert!(schedules.take_due_rounds(2).is_empty());
}

#[test]
fn independent_schedules_due_at_one_boundary_are_each_consumed_once() {
    let config = crate::ReminderTipsConfig {
        schedules: vec![
            crate::ReminderScheduleConfig {
                every_minutes: Some(1),
                every_rounds: None,
                tips: vec!["TIPS: time".to_string()],
            },
            crate::ReminderScheduleConfig {
                every_minutes: None,
                every_rounds: Some(1),
                tips: vec!["TIPS: round".to_string()],
            },
            crate::ReminderScheduleConfig {
                every_minutes: None,
                every_rounds: Some(1),
                tips: vec!["NONE".to_string()],
            },
        ],
    };
    let mut schedules = TurnReminderSchedules::new("turn_same_boundary", &config);

    assert_eq!(
        schedules.take_due_time(Duration::from_secs(60)),
        ["TIPS: time"]
    );
    assert_eq!(schedules.take_due_rounds(1), ["TIPS: round"]);
    assert!(schedules.take_due_time(Duration::from_secs(60)).is_empty());
    assert!(schedules.take_due_rounds(1).is_empty());
    assert_eq!(schedules.rounds[1].last_emitted_period, 1);
}

#[test]
fn progress_reminder_tracks_only_consecutive_tool_only_rounds() {
    let mut reminder = TurnProgressReminder::default();

    for _ in 0..PROGRESS_UPDATE_REMINDER_ROUNDS - 1 {
        reminder.observe(true, false);
        assert!(reminder.take_due().is_none());
    }
    reminder.observe(true, false);
    assert_eq!(reminder.take_due(), Some(PROGRESS_UPDATE_REMINDER));
    assert!(reminder.take_due().is_none());

    for _ in 1..PROGRESS_UPDATE_REMINDER_ROUNDS {
        reminder.observe(true, false);
        assert!(reminder.take_due().is_none());
    }
    reminder.observe(true, false);
    assert_eq!(reminder.take_due(), Some(PROGRESS_UPDATE_REMINDER));
    reminder.observe(true, true);
    assert!(reminder.take_due().is_none());
    for _ in 0..PROGRESS_UPDATE_REMINDER_ROUNDS {
        reminder.observe(true, false);
    }
    assert_eq!(reminder.take_due(), Some(PROGRESS_UPDATE_REMINDER));

    reminder.observe(false, false);
    assert!(reminder.take_due().is_none());
}

#[test]
fn session_turn_injects_progress_reminder_after_six_tool_only_rounds() {
    let dir = tmp_dir("turn_progress_reminder");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_max_rounds(PROGRESS_UPDATE_REMINDER_ROUNDS.saturating_add(4));
    core.set_reminder_tips_config(crate::ReminderTipsConfig { schedules: vec![] });
    let mut config = test_config();
    let working = r#"{"working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#;
    let mut responses = (0..PROGRESS_UPDATE_REMINDER_ROUNDS)
        .map(|_| Ok(llm(working, 1_000, false)))
        .collect::<Vec<_>>();
    responses.push(Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"完成。"}"#,
        1_100,
        false,
    )));
    let mut model = ReplayModel::new(responses);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "连续调用工具",
            session: "progress_reminder_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "完成。");
    let reminder_prompt_index =
        usize::try_from(PROGRESS_UPDATE_REMINDER_ROUNDS).expect("round threshold fits usize");
    assert_eq!(model.prompts.len(), reminder_prompt_index + 1);
    assert!(model.prompts[..reminder_prompt_index]
        .iter()
        .all(|prompt| !prompt.contains(PROGRESS_UPDATE_REMINDER)));
    let reminder_prompt = &model.prompts[reminder_prompt_index];
    assert!(reminder_prompt.contains(PROGRESS_UPDATE_REMINDER));
    assert!(PROGRESS_UPDATE_REMINDER.starts_with("REMIND: "));
    assert_eq!(reminder_prompt.matches(PROGRESS_UPDATE_REMINDER).count(), 1);
    assert!(reminder_prompt.contains("## RUNTIME"));
    let reminder_offset = reminder_prompt
        .find(PROGRESS_UPDATE_REMINDER)
        .expect("progress reminder");
    let reminder_delta_start = reminder_prompt[..reminder_offset]
        .rfind("[BEGIN DELTA ")
        .expect("reminder delta start");
    let reminder_delta_end = reminder_prompt[reminder_offset..]
        .find("[BEGIN DELTA ")
        .map(|offset| reminder_offset + offset)
        .unwrap_or(reminder_prompt.len());
    let reminder_delta = &reminder_prompt[reminder_delta_start..reminder_delta_end];
    assert!(
        !reminder_delta.contains("The following are results of the actions generated in response:")
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn free_talk_resets_progress_reminder_streak() {
    let dir = tmp_dir("turn_progress_reminder_reset");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_max_rounds(PROGRESS_UPDATE_REMINDER_ROUNDS.saturating_mul(2));
    core.set_reminder_tips_config(crate::ReminderTipsConfig { schedules: vec![] });
    let mut config = test_config();
    let tool_only = r#"{"working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#;
    let with_progress = r#"{"free_talk":"已完成一轮检查，继续核对。","working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#;
    let mut responses = (0..5)
        .map(|_| Ok(llm(tool_only, 1_000, false)))
        .collect::<Vec<_>>();
    responses.push(Ok(llm(with_progress, 1_000, false)));
    responses.extend((0..5).map(|_| Ok(llm(tool_only, 1_000, false))));
    responses.push(Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"完成。"}"#,
        1_100,
        false,
    )));
    let mut model = ReplayModel::new(responses);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "中途汇报进度",
            session: "progress_reminder_reset_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "完成。");
    assert!(model
        .prompts
        .iter()
        .all(|prompt| !prompt.contains(PROGRESS_UPDATE_REMINDER)));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn progress_reminder_streak_does_not_carry_across_turns() {
    let dir = tmp_dir("turn_progress_reminder_cross_turn_reset");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_max_rounds(PROGRESS_UPDATE_REMINDER_ROUNDS.saturating_add(2));
    core.set_reminder_tips_config(crate::ReminderTipsConfig { schedules: vec![] });
    let mut config = test_config();
    let tool_only = r#"{"working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#;
    let finished = r#"{"status":"ALL_FINISHED","final_answer":"完成。"}"#;

    let mut first_responses = (0..PROGRESS_UPDATE_REMINDER_ROUNDS.saturating_sub(1))
        .map(|_| Ok(llm(tool_only, 1_000, false)))
        .collect::<Vec<_>>();
    first_responses.push(Ok(llm(finished, 1_100, false)));
    let mut first_model = ReplayModel::new(first_responses);
    let first_outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "第一轮连续调用工具",
            session: "progress_reminder_cross_turn_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut first_model,
    );

    assert_eq!(first_outcome.text, "完成。");
    assert!(first_model
        .prompts
        .iter()
        .all(|prompt| !prompt.contains(PROGRESS_UPDATE_REMINDER)));

    let mut second_model = ReplayModel::new(vec![
        Ok(llm(tool_only, 1_000, false)),
        Ok(llm(finished, 1_100, false)),
    ]);
    let second_outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "第二轮再调用一次工具",
            session: "progress_reminder_cross_turn_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut second_model,
    );

    assert_eq!(second_outcome.text, "完成。");
    assert!(second_model
        .prompts
        .iter()
        .all(|prompt| !prompt.contains(PROGRESS_UPDATE_REMINDER)));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_turn_injects_reasoning_reminder_after_configured_rounds() {
    let dir = tmp_dir("turn_reasoning_reminder");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let reminder_config = crate::ReminderTipsConfig::default();
    let reasoning_schedule = &reminder_config.schedules[1];
    let interval = reasoning_schedule
        .every_rounds
        .expect("reasoning reminder should define a round interval");
    core.set_max_rounds(interval.saturating_add(4));
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let working = r#"{"status":"working","free_talk":"继续查证。","working_still_action":[{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}]}"#;
    let mut responses = (0..interval)
        .map(|_| Ok(llm(working, 1_000, false)))
        .collect::<Vec<_>>();
    responses.push(Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"完成。"}"#,
        1_100,
        false,
    )));
    let mut model = ReplayModel::new(responses);

    let outcome = run_session_turn_with_model_client_and_focus_interval(
        &mut core,
        &mut config,
        TurnInput {
            input: "持续检查并得出结论",
            session: "reasoning_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
        Duration::from_secs(24 * 60 * 60),
    );

    assert_eq!(outcome.text, "完成。");
    let reminder_prompt_index = usize::try_from(interval).expect("round interval should fit usize");
    assert_eq!(model.prompts.len(), reminder_prompt_index + 1);
    let reasoning_tips = reasoning_schedule.tips.clone();
    assert!(model.prompts[..reminder_prompt_index]
        .iter()
        .all(|prompt| reasoning_tips
            .iter()
            .all(|reminder| !prompt.contains(reminder))));
    assert_eq!(
        reasoning_tips
            .iter()
            .filter(|reminder| model.prompts[reminder_prompt_index].contains(reminder.as_str()))
            .count(),
        1
    );
    assert!(model.prompts[reminder_prompt_index].contains("## RUNTIME"));
}

#[test]
fn session_turn_does_not_inject_focus_reminder_before_first_model_request() {
    let dir = tmp_dir("turn_focus_reminder_skips_initial_request");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"首轮完成。"}"#,
        1_000,
        false,
    ))]);
    let mut ui = DelayBeforeFirstModelUi {
        delay: Duration::from_millis(150),
        delayed: false,
    };

    let outcome = run_session_turn_with_model_client_and_focus_interval(
        &mut core,
        &mut config,
        TurnInput {
            input: "直接回答",
            session: "initial_focus_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
        Duration::from_millis(100),
    );

    assert_eq!(outcome.text, "首轮完成。");
    assert_eq!(model.prompts.len(), 1);
    let focus_tips = crate::ReminderTipsConfig::default().schedules[0]
        .tips
        .clone();
    assert!(focus_tips
        .iter()
        .all(|reminder| !model.prompts[0].contains(reminder)));
}

#[test]
fn session_turn_injects_due_focus_reminder_before_the_next_model_request() {
    let dir = tmp_dir("turn_focus_reminder");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = DelayedFirstReplayModel::new(
        Duration::from_millis(150),
        [
            Ok(llm("not protocol compliant", 1_000, false)),
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"提醒后完成。"}"#,
                1_100,
                false,
            )),
        ],
    );

    let outcome = run_session_turn_with_model_client_and_focus_interval(
        &mut core,
        &mut config,
        TurnInput {
            input: "完成一个长任务",
            session: "focus_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
        Duration::from_millis(100),
    );

    assert_eq!(outcome.text, "提醒后完成。");
    assert_eq!(model.inner.prompts.len(), 2);
    assert!(model.inner.prompts[1].contains("## RUNTIME"));
    let focus_tips = crate::ReminderTipsConfig::default().schedules[0]
        .tips
        .clone();
    assert_eq!(
        focus_tips
            .iter()
            .filter(|reminder| model.inner.prompts[1].contains(reminder.as_str()))
            .count(),
        1
    );
}

#[test]
fn reminder_rebuild_crossing_time_boundary_does_not_repeat_before_dispatch() {
    const ROUND_TIP: &str = "unique-round-dispatch-marker";
    const TIP: &str = "unique-reminder-dispatch-marker";
    struct SlowReminderRebuildUi {
        delayed: bool,
    }
    impl TurnUi for SlowReminderRebuildUi {
        fn apply_pending_runtime_updates(
            &mut self,
            core: &mut AgentCore,
            _config: &mut ModelServiceConfig,
        ) -> bool {
            if !self.delayed && core.render_prompt().contains(TIP) {
                self.delayed = true;
                // Simulate scheduler/UI work crossing another reminder period
                // after injection but before this request is dispatched.
                thread::sleep(Duration::from_millis(150));
            }
            false
        }
    }
    let dir = tmp_dir("reminder_slow_rebuild");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_reminder_tips_config(crate::ReminderTipsConfig {
        schedules: vec![
            crate::ReminderScheduleConfig {
                every_minutes: Some(1),
                every_rounds: None,
                tips: vec![TIP.into()],
            },
            crate::ReminderScheduleConfig {
                every_minutes: None,
                every_rounds: Some(1),
                tips: vec![ROUND_TIP.into()],
            },
        ],
    });
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = DelayedFirstReplayModel::new(
        Duration::from_millis(150),
        [
            Ok(llm("not protocol compliant", 1_000, false)),
            Ok(llm("not protocol compliant again", 1_050, false)),
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
                1_100,
                false,
            )),
        ],
    );
    let mut ui = SlowReminderRebuildUi { delayed: false };
    let outcome = run_session_turn_with_model_client_and_focus_interval(
        &mut core,
        &mut config,
        TurnInput {
            input: "test reminder dispatch",
            session: "slow_reminder",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
        Duration::from_millis(100),
    );
    assert_eq!(outcome.text, "done");
    assert!(
        ui.delayed,
        "negative control must cross a post-injection boundary"
    );
    assert_eq!(model.inner.prompts.len(), 3);
    assert!(!model.inner.prompts[0].contains(TIP));
    assert_eq!(model.inner.prompts[1].matches(TIP).count(), 1);
    assert_eq!(model.inner.prompts[1].matches(ROUND_TIP).count(), 1);
    // Both schedules were included in the second request. A real dispatch
    // rearms evaluation: the crossed time period and next round reach request 3.
    assert_eq!(model.inner.prompts[2].matches(TIP).count(), 2);
    assert_eq!(model.inner.prompts[2].matches(ROUND_TIP).count(), 2);
}

#[test]
fn session_turn_retries_transient_model_api_errors_and_reports_status() {
    let dir = tmp_dir("retry_transient_model_api_error");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Err("model_responses_stream_failed: event_type=error code=server_is_overloaded type=error message=Our servers are currently overloaded. Please try again later.".to_string()),
        Err("model_request_error: stage=response_headers error sending request for url (https://example.invalid/v1/chat/completions): connection error: unexpected end of file".to_string()),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"重试后成功。"}"#,
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "重试后成功。");
    assert_eq!(model.prompts.len(), 3);
    assert_eq!(ui.retries.len(), 2);
    assert_eq!(ui.retries[0].0, 1);
    assert_eq!(ui.retries[0].1, crate::DEFAULT_MODEL_SYSTEM_ERROR_RETRIES);
    assert_eq!(ui.retries[0].2, Duration::ZERO);
    assert!(ui.retries[0].3.contains("server_is_overloaded"));
    assert!(ui.retries[1].3.contains("unexpected end of file"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_retry"), 2);
}

#[test]
fn session_turn_resets_system_retry_attempts_for_each_model_request() {
    let dir = tmp_dir("retry_attempts_reset_per_model_request");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Err("model_http_503: first request unavailable".to_string()),
        Ok(llm(
            r#"{"status":"CONTINUE","free_talk":"继续处理。"}"#,
            1_000,
            false,
        )),
        Err("model_timeout: second request timed out".to_string()),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"两个请求均重试成功。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "两个请求均重试成功。");
    assert_eq!(model.prompts.len(), 4);
    assert_eq!(
        ui.retries.iter().map(|retry| retry.0).collect::<Vec<_>>(),
        vec![1, 1]
    );
    let events = read_audit_events(&audit);
    let retry_attempts = events
        .iter()
        .filter(|event| event["type"] == "model_retry")
        .map(|event| event["attempt"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(retry_attempts, vec![1, 1]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_repairs_empty_model_content() {
    let dir = tmp_dir("repair_empty_model_content");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm("", 1_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"空回复修复后成功。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "空回复修复后成功。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("temp_repair_"));
    assert!(model.prompts[1].contains("response is not protocol compliant"));
    assert!(ui.retries.is_empty());
    let repair_topics = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .collect::<Vec<_>>();
    assert_eq!(repair_topics.len(), 1);
    assert_eq!(repair_topics[0].attempt, 1);
    assert_eq!(
        repair_topics[0].max_attempts,
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS
    );
    assert_eq!(outcome.repair_issue, None);
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_retry"), 0);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_repairs_any_non_protocol_model_content() {
    let dir = tmp_dir("repair_non_protocol_model_content");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm("plain text that does not match protocol", 1_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"非协议回复修复后成功。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "非协议回复修复后成功。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("plain text that does not match protocol"));
    assert!(model.prompts[1].contains("response is not protocol compliant"));
    assert!(ui.retries.is_empty());
    let repair_topics = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .collect::<Vec<_>>();
    assert_eq!(repair_topics.len(), 1);
    assert_eq!(repair_topics[0].issue, "invalid_json");
    assert_eq!(repair_topics[0].attempt, 1);
    assert_eq!(outcome.stop_reason, None);
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_retry"), 0);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_replaces_a_sudden_large_action_delta_before_next_model_call() {
    let dir = tmp_dir("sudden_large_action_delta_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    core.set_max_llm_input_tokens(3_000);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    config.max_llm_input_tokens = 3_000;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"working_still_action":{"run_bash":{"cmd":"printf '%04096d' 0","timeout_ms":5000}}}"#,
            2_700,
            false,
        )),
        Ok(llm(
            r#"{"context_compress":{"summary":"保留用户要求和大输出已被预算保护的信息。","keywords":"checkpoint keywords"}}"#,
            2_800,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已根据上下文预算停止回填大输出。"}"#,
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "运行一个会突然产生大量输出的动作",
            session: "large_delta_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已根据上下文预算停止回填大输出。");
    assert_eq!(model.prompts.len(), 3);
    assert!(model.prompts[1].contains("Your action's output is too large:"));
    assert!(model.prompts[1].contains("[Context WARN] Context near limit"));
    assert!(model.prompts[1].contains("prone to data loss and directional drift"));
    assert!(
        model.prompts[1].find("[Context WARN]").unwrap()
            < model.prompts[1].find("prone to data loss").unwrap()
    );
    assert!(model.prompts[1].ends_with("Your tool calls must start with context_compress:"));
    assert!(model.prompts[2].contains("context compressed successfully."));
    assert!(model.prompts[1].contains("optimize your action or compress context"));
    assert!(!model.prompts[1].contains(&"0".repeat(1_000)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_recovers_from_model_input_overflow_variants() {
    for (case, error) in [
        ("argv", "Argument list too long (os error 7)"),
        ("http_413", "model_http_413: payload too large"),
        (
            "context_limit",
            "model_http_400: context_length_exceeded: too many input tokens",
        ),
    ] {
        let dir = tmp_dir(&format!("model_input_overflow_{case}"));
        let audit = dir.join("audit.json");
        let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
        core.set_response_protocol(crate::ResponseProtocolKind::Json);
        let mut config = test_config();
        config.response_protocol = crate::ResponseProtocolKind::Json;
        let mut ui = NoopTurnUi;
        let mut model = ReplayModel::new([
            Ok(llm(
                r#"{"working_still_action":{"run_bash":{"cmd":"printf RECOVERABLE_RESULT","timeout_ms":5000}}}"#,
                2_000,
                false,
            )),
            Err(error.to_string()),
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"输入越界已恢复。"}"#,
                2_100,
                false,
            )),
        ]);

        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut config,
            TurnInput {
                input: "执行动作后继续",
                session: "overflow_recovery_session",
                audit_file: &audit,
                runtime: "timem_native_shell",
                run_bash_target: "user_local_machine",
                additional_context: None,
                images: &[],
            },
            &mut ui,
            None,
            &mut model,
        );

        assert_eq!(outcome.text, "输入越界已恢复。", "case={case}");
        assert_eq!(model.prompts.len(), 3, "case={case}");
        assert!(
            model.prompts[1].contains("RECOVERABLE_RESULT"),
            "case={case}"
        );
        assert!(
            !model.prompts[2].contains("RECOVERABLE_RESULT"),
            "case={case}"
        );
        assert!(
            model.prompts[2].contains("Your action's output is too large:"),
            "case={case}"
        );
        assert!(model.prompts[2].contains(error), "case={case}");
        let events = read_audit_events(&audit);
        assert_eq!(
            audit_event_count(&events, "model_input_overflow_recovery"),
            1,
            "case={case}"
        );
        let recovery = audit_event(&events, "model_input_overflow_recovery").unwrap();
        assert!(recovery["removed_delta_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("pd_")));
        assert!(recovery["removed_action_output_bytes"].as_u64().unwrap() > 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn repeated_model_input_overflow_stops_after_single_delta_recovery() {
    let dir = tmp_dir("model_input_overflow_does_not_loop");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let error = "model_http_400: context_length_exceeded";
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"working_still_action":{"run_bash":{"cmd":"printf ONE_SHOT_RESULT","timeout_ms":5000}}}"#,
            2_000,
            false,
        )),
        Err(error.to_string()),
        Err(error.to_string()),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "验证输入越界不会无限恢复",
            session: "overflow_no_loop_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(model.prompts.len(), 3);
    assert!(outcome.stop_reason.is_some());
    let events = read_audit_events(&audit);
    assert_eq!(
        audit_event_count(&events, "model_input_overflow_recovery"),
        1
    );
    assert_eq!(audit_event_count(&events, "turn_error"), 1);
    assert!(events
        .iter()
        .any(|event| event.to_string().contains("context_length_exceeded")));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_xml_final_answer_with_protocol_examples_does_not_repair_or_execute() {
    let dir = tmp_dir("xml_final_answer_protocol_examples");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([Ok(llm(
        r#"<ASSISTANT>
<final_answer><![CDATA[
This is an answer, not an executable action:
<working_still_action>
  <action_json>{"run_bash":{}}</action_json>
</working_still_action>
{"working_still_action":{"run_bash":{}}}
]]></final_answer>
</ASSISTANT>"#,
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "show a repair delta example",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(model.prompts.len(), 1);
    assert!(outcome.repair_issue.is_none());
    assert!(outcome.text.contains("<working_still_action>"));
    assert_eq!(outcome.stats.tool_calls, 0);
    assert!(ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .next()
        .is_none());
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_counts_successful_xml_root_synthesis_without_a_repair_call() {
    let dir = tmp_dir("xml_root_synthesis_diagnostic_count");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([Ok(llm(
        r#"<actions><run_bash name="run safe command"><cmd>printf safe</cmd></run_bash></actions>"#,
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "run it",
            session: "xml_root_synthesis_diagnostic_count",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stats.repair_calls, 0);
    assert_eq!(model.prompts.len(), 2);
    let diagnostics = ui
        .events
        .iter()
        .filter(|event| event.topic.name == crate::CORE_TOPIC_RUNTIME_ROOT_REPAIR_HELP)
        .collect::<Vec<_>>();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].payload["count"], 1);
    assert!(ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .next()
        .is_none());
    assert_eq!(
        audit_event_count(&read_audit_events(&audit), "model_repair_request"),
        0
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_failed_xml_root_synthesis_counts_only_one_repair() {
    let dir = tmp_dir("xml_root_synthesis_failure_count");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"<progress>invalid top-level branch</progress>"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"<ASSISTANT><final_answer>repaired once</final_answer></ASSISTANT>"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "run it",
            session: "xml_root_synthesis_failure_count",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stats.repair_calls, 1);
    let repairs = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .collect::<Vec<_>>();
    assert_eq!(repairs.len(), 1);
    assert_eq!(repairs[0].attempt, 1);
    assert_eq!(
        audit_event_count(&read_audit_events(&audit), "model_repair_request"),
        1
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_xml_replays_only_the_extracted_response_root() {
    let dir = tmp_dir("xml_root_repair_exact_structure");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"<free_talk>search memory</free_talk>
<ASSISTANT>
  <actions><memmgr name="search raw chat fixture" type="raw_chat" op="search" limit="1"><search_text>fixture</search_text></memmgr></actions>
</ASSISTANT>
discard-after"#,
            1_000,
            false,
        )),
        Ok(llm(
            "<ASSISTANT><final_answer>outer text recovered</final_answer></ASSISTANT>",
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "find fixture",
            session: "xml_root_repair_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "outer text recovered");
    assert_eq!(outcome.stats.repair_calls, 0);
    assert_eq!(outcome.stats.tool_calls, 1);
    assert_eq!(model.prompts.len(), 2);
    assert!(!model.prompts[1].contains(r#"<ASSISTANT name=""#));
    assert!(model.prompts[1].contains(
        "<ASSISTANT>\n  <actions><memmgr name=\"search raw chat fixture\" type=\"raw_chat\" op=\"search\" limit=\"1\"><search_text>fixture</search_text></memmgr></actions>\n</ASSISTANT>"
    ));
    assert!(!model.prompts[1].contains("&lt;ASSISTANT&gt;"));
    assert!(!model.prompts[1].contains("<free_talk>search memory</free_talk>"));
    assert!(!model.prompts[1].contains("discard-after"));
    assert!(model.prompts[1].contains(r#""memory_type":"raw_chat""#));
    assert!(model.prompts[1].contains(r#""operation":"search""#));
    assert!(!model.prompts[1].contains("ERROR: The previous XML response had content outside"));
    assert!(!model.prompts[1].contains("begin exactly with <ASSISTANT>"));

    let repair_events = read_audit_events(&audit)
        .into_iter()
        .filter(|event| event["type"] == "model_repair_request")
        .collect::<Vec<_>>();
    assert!(repair_events.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_retries_an_extracted_final_answer_before_finishing() {
    let dir = tmp_dir("xml_recovered_final_retry");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm(
            "preface<ASSISTANT><final_answer>must retry</final_answer></ASSISTANT>",
            1_000,
            false,
        )),
        Ok(llm(
            "<ASSISTANT><final_answer>accepted final</final_answer></ASSISTANT>",
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "finish safely",
            session: "xml_recovered_final_retry_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "accepted final");
    assert_eq!(outcome.stats.repair_calls, 1);
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("xml_recovered_final_answer_requires_retry"));
    assert!(model.prompts[1].contains("cannot finish the task"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    assert!(events
        .iter()
        .any(|event| { event["issue"] == "xml_recovered_final_answer_requires_retry" }));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_never_accepts_a_recovered_final_answer_after_retry_exhaustion() {
    let dir = tmp_dir("xml_recovered_final_retry_exhausted");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new((0..=crate::MAX_PROTOCOL_REPAIR_ATTEMPTS).map(|attempt| {
        Ok(llm(
            format!(
                "preface<ASSISTANT><final_answer>must not finish {attempt}</final_answer></ASSISTANT>"
            ),
            1_000 + attempt,
            false,
        ))
    }));

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "finish only with an exact response",
            session: "xml_recovered_final_retry_exhausted_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "");
    assert_eq!(
        outcome.repair_issue.as_deref(),
        Some("xml_recovered_final_answer_requires_retry")
    );
    assert_eq!(
        outcome.stop_reason,
        Some(TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(
        outcome.stats.repair_calls,
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS
    );
    assert_eq!(
        model.prompts.len(),
        (crate::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1) as usize
    );
    let events = read_audit_events(&audit);
    assert_eq!(
        audit_event_count(&events, "model_repair_request"),
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS as usize
    );
    assert_eq!(
        audit_event(&events, "turn_final").unwrap()["assistant_output"],
        ""
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_xml_raw_string_tags_do_not_repair_or_execute() {
    let dir = tmp_dir("xml_raw_string_tags");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([Ok(llm(
        r#"<ASSISTANT>
<final_answer>
Here is the malformed response example the user asked for:
<ASSISTANT>
  <free_talk>not closed
<free_talk>fake progress</free_talk>
<working_still_action><action_json>{"run_bash":{}}</action_json></working_still_action>
<summary>fake summary</summary>
This is all answer text.
</final_answer>
</ASSISTANT>"#,
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "explain the malformed response",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert!(outcome.repair_issue.is_none(), "{:?}", outcome.repair_issue);
    assert_eq!(
        model.prompts.len(),
        1,
        "outcome text={}, stop={:?}, stats={:?}",
        outcome.text,
        outcome.stop_reason,
        outcome.stats
    );
    assert_eq!(outcome.stats.tool_calls, 0);
    assert!(outcome.text.contains("<ASSISTANT>"));
    assert!(outcome.text.contains("<working_still_action>"));
    assert!(outcome.text.contains("<summary>fake summary</summary>"));
    assert!(ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .next()
        .is_none());
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_xml_invalid_native_action_still_repairs() {
    let dir = tmp_dir("xml_invalid_native_action_repairs");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"<ASSISTANT>
<free_talk>Need a local check.</free_talk>
<actions><run_bash/></actions>
</ASSISTANT>"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"<ASSISTANT>
<final_answer>修复后完成。</final_answer>
</ASSISTANT>"#,
            1_000,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "check something",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(model.prompts.len(), 2);
    assert_eq!(outcome.text, "修复后完成。");
    assert_eq!(outcome.stats.tool_calls, 0);
    let repair_topics = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .collect::<Vec<_>>();
    assert_eq!(repair_topics.len(), 1);
    assert_eq!(
        repair_topics[0].issue,
        "actions[0][0].input.any_required:cmd|command"
    );
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_json_final_answer_with_protocol_examples_does_not_repair_or_execute() {
    let dir = tmp_dir("json_final_answer_protocol_examples");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([Ok(llm(
            serde_json::json!({
                "status": "ALL_FINISHED",
                "final_answer": "This is answer text only:\n<working_still_action><action_json>{\"action\":\"run_bash\",\"args\":{}}</action_json></working_still_action>\n{\"working_still_action\":{\"action\":\"run_bash\",\"args\":{}}}"
            })
            .to_string(),
            1_000,
            false,
        ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "show a repair delta example",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(model.prompts.len(), 1);
    assert!(outcome.repair_issue.is_none());
    assert!(outcome.text.contains("<working_still_action>"));
    assert_eq!(outcome.stats.tool_calls, 0);
    assert!(ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .next()
        .is_none());
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_emits_repair_topic_for_each_protocol_repair_attempt() {
    let dir = tmp_dir("repair_topics_multiple_attempts");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([
        Ok(llm("first malformed response", 1_000, false)),
        Ok(llm("second malformed response", 1_100, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"第二次 repair 后成功。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "第二次 repair 后成功。");
    assert_eq!(model.prompts.len(), 3);
    let repair_topics = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_model_repair)
        .collect::<Vec<_>>();
    assert_eq!(repair_topics.len(), 2);
    assert_eq!(repair_topics[0].attempt, 1);
    assert_eq!(
        repair_topics[0].max_attempts,
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS
    );
    assert_eq!(repair_topics[1].attempt, 2);
    assert_eq!(
        repair_topics[1].max_attempts,
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS
    );
    assert!(repair_topics
        .iter()
        .all(|topic| topic.issue == "invalid_json"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_does_not_retry_non_transient_model_api_errors() {
    let dir = tmp_dir("no_retry_model_api_400");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = RetryRecordingUi::default();
    let mut model = ReplayModel::new([Err("model_http_400: model name is invalid".to_string())]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert!(outcome.text.is_empty());
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::ModelError));
    assert_eq!(
        outcome.stop_summary.as_ref().map(|summary| &summary.detail),
        Some(&TurnStopDetail::ModelError {
            error: "model_http_400: model name is invalid".to_string()
        })
    );
    assert_eq!(model.prompts.len(), 1);
    assert!(ui.retries.is_empty());
}

#[cfg(unix)]
#[test]
fn session_turn_run_bash_while_loop_waits_until_condition_holds() {
    let dir = tmp_dir("run_bash_poll_session");
    let audit = dir.join("audit.json");
    let flag = dir.join("ci_done.flag");
    let bootstrap_command = format!(
        "rm -f {}; (sleep 0.3; touch {}) &",
        shell_quote(&flag),
        shell_quote(&flag)
    );

    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    struct WaitTopicTimingUi {
        flag: std::path::PathBuf,
        saw_wait_before_flag: bool,
        events: Vec<CoreTopicEvent>,
    }
    impl TurnUi for WaitTopicTimingUi {
        fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
            for event in events {
                let is_wait = event.as_action().is_some_and(|topic| {
                    topic.event == "start"
                        && matches!(
                            topic.kind,
                            CoreActionKind::Bash {
                                ref command,
                                ref mode,
                                ..
                            } if mode == "normal" && command.contains("while")
                        )
                });
                if is_wait && !self.flag.exists() {
                    self.saw_wait_before_flag = true;
                }
            }
            self.events.extend_from_slice(events);
        }
    }
    let mut ui = WaitTopicTimingUi {
        flag: flag.clone(),
        saw_wait_before_flag: false,
        events: Vec::new(),
    };
    let mut model = ReplayModel::new([
        Ok(llm(
            format!(
                r#"{{"status":"working","free_talk":"等待 CI 完成。","working_still_action":[{{"run_bash":{{"cmd":{},"background":true}}}},{{"run_bash":{{"cmd":"while [ ! -f {} ]; do sleep 0.1; done","timeout_ms":10000}}}}]}}"#,
                serde_json::to_string(&bootstrap_command).unwrap(),
                shell_quote(&flag)
            ),
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"CI 已完成。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "等 CI",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "CI 已完成。");
    assert!(
        ui.saw_wait_before_flag,
        "wait action start topic should be delivered before the while loop finishes"
    );
    assert!(
        ui.events.iter().any(|event| {
            event.as_action().is_some_and(|topic| {
                topic.event == "finish"
                    && topic.status == "completed"
                    && matches!(topic.kind, CoreActionKind::Bash { ref mode, .. } if mode == "normal")
            })
        }),
        "wait action should emit a finish/completed topic"
    );
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains(r#""status":"completed""#));
    assert!(model.prompts[1].contains(r#""exit_code":0"#));
    assert!(flag.exists());
    assert!(!model.prompts[1].contains("repeat_state"));
}

#[cfg(unix)]
#[test]
fn session_turn_long_running_command_hands_status_to_next_model_round() {
    let dir = tmp_dir("long_command_model_follow_up");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.shell_jobs
        .set_long_running_prompt_after_for_tests(Duration::from_millis(50));
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let command = "sleep 2; printf should_not_finish";
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"working","free_talk":"运行一个长命令。","working_still_action":[{"run_bash":{"cmd":"sleep 2; printf should_not_finish","timeout_ms":5000}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"模型已收到长命令状态并继续判断。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "run a blocking command",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "模型已收到长命令状态并继续判断。");
    assert_eq!(model.prompts.len(), 2);
    let follow_up = &model.prompts[1];
    assert!(
        follow_up.contains(r#""status":"background_running""#),
        "{follow_up}"
    );
    assert!(
        !follow_up.contains("model_decision_required"),
        "{follow_up}"
    );
    assert!(!follow_up.contains("model_decision"), "{follow_up}");
    assert!(!follow_up.contains("process_containment"), "{follow_up}");
    assert!(!follow_up.contains("process group only"), "{follow_up}");
    assert!(follow_up.contains(r#""pid":"#), "{follow_up}");
    assert!(follow_up.contains(command), "{follow_up}");
    assert!(
        !follow_up.contains("user cancels the command"),
        "{follow_up}"
    );
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 0);

    let cancelled = core
        .shell_jobs
        .cancel_unfinished_for_session("test_session");
    assert!(!cancelled.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn sequential_group_with_long_timeout_command_hands_status_to_model() {
    let dir = tmp_dir("sequential_long_timeout_model_follow_up");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.shell_jobs
        .set_long_running_prompt_after_for_tests(Duration::from_millis(50));
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"free_talk":"启动顺序动作组。","working_still_action":[{"run_bash":{"cmd":"printf quick","timeout_ms":3000}},[{"run_bash":{"cmd":"sleep 2; printf late","timeout_ms":5000}}]]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"模型已根据长命令状态继续。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行含长阻塞的并行动作组",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "模型已根据长命令状态继续。");
    assert_eq!(model.prompts.len(), 2);
    let follow_up = &model.prompts[1];
    assert!(follow_up.contains("quick"), "{follow_up}");
    assert!(
        follow_up.contains(r#""status":"background_running""#),
        "{follow_up}"
    );
    assert!(
        !follow_up.contains("model_decision_required"),
        "{follow_up}"
    );
    assert!(!follow_up.contains("model_decision"), "{follow_up}");
    assert!(!follow_up.contains("process_containment"), "{follow_up}");
    assert!(!follow_up.contains("process group only"), "{follow_up}");
    assert!(follow_up.contains("sleep 2; printf late"), "{follow_up}");
    assert!(
        !follow_up.contains("user cancels the command"),
        "{follow_up}"
    );

    let cancelled = core
        .shell_jobs
        .cancel_unfinished_for_session("test_session");
    assert!(!cancelled.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_executes_parallel_action_group_before_next_group() {
    let dir = tmp_dir("parallel_action_groups_session");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"free_talk":"正在并行检查两个本地状态。","working_still_action":[[{"run_bash":{"cmd":"sleep 1; printf group_a","timeout_ms":3000}},{"run_bash":{"cmd":"sleep 1; printf group_b","timeout_ms":3000}}],{"run_bash":{"cmd":"printf group_c","timeout_ms":3000}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"分组动作完成。"}"#,
            1_200,
            false,
        )),
    ]);

    let started = std::time::Instant::now();
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行分组动作",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    let elapsed = started.elapsed();

    assert_eq!(outcome.text, "分组动作完成。");
    assert!(
        elapsed < std::time::Duration::from_millis(3500),
        "parallel group should not run two one-second commands serially; elapsed={elapsed:?}"
    );
    assert!(model.prompts[1].contains("group_a"));
    assert!(model.prompts[1].contains("group_b"));
    assert!(model.prompts[1].contains("group_c"));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_cancels_parallel_long_running_bash_actions() {
    check_parallel_bash_cancellation(false);
}

#[cfg(unix)]
#[test]
fn session_turn_cancellation_waits_for_delayed_pid_publication() {
    check_parallel_bash_cancellation(true);
}

#[cfg(unix)]
fn check_parallel_bash_cancellation(delay_pid_write: bool) {
    let dir = tmp_dir("cancel_parallel_bash_session");
    let audit = dir.join("audit.json");
    let pid_a = dir.join("child_a.pid");
    let pid_b = dir.join("child_b.pid");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let started = Instant::now();
    let mut ui = CancelWhenFilesReadyUi {
        started,
        ready_files: [pid_a.clone(), pid_b.clone()],
        hard_timeout: Duration::from_secs(30),
    };
    let command = |path: &Path| {
        if delay_pid_write {
            // The redirection opens an empty PID file before the delay. A
            // file-exists readiness check cancels here and kills its writer.
            format!(
                "tail -f /dev/null & child=$!; {{ sleep 0.15; printf '%s\\n' \"$child\"; }} > {}; wait",
                shell_quote(path)
            )
        } else {
            format!("tail -f /dev/null & echo $! > {}; wait", shell_quote(path))
        }
    };
    let command_a = command(&pid_a);
    let command_b = command(&pid_b);
    let response = format!(
        r#"{{"working_still_action":[[
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}},
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}}
]]}}"#,
        serde_json::to_string(&command_a).unwrap(),
        serde_json::to_string(&command_b).unwrap(),
    );
    let mut model = ReplayModel::new([Ok(llm(response, 1_000, false))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行两个长时间上传任务",
            session: "web_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "parallel cancellation took {:?}",
        started.elapsed()
    );
    for pid_file in [&pid_a, &pid_b] {
        let child_pid = fs::read_to_string(pid_file)
            .expect("parallel child pid should be recorded")
            .trim()
            .parse::<u32>()
            .expect("parallel child pid should be numeric");
        thread::sleep(Duration::from_millis(50));
        assert!(
            !process_is_executing(child_pid),
            "parallel descendant process {child_pid} survived cancellation"
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_stop_after_one_parallel_action_completed_cancels_the_running_action() {
    let dir = tmp_dir("cancel_parallel_after_completed_action");
    let audit = dir.join("audit.json");
    let completed_marker = dir.join("completed.txt");
    let running_pid = dir.join("running.pid");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let started = Instant::now();
    let mut ui = CancelWhenFilesReadyUi {
        started,
        ready_files: [completed_marker.clone(), running_pid.clone()],
        hard_timeout: Duration::from_secs(30),
    };
    let completed_command = format!("printf 'uploaded\\n' > {}", shell_quote(&completed_marker));
    let running_command = format!(
        "tail -f /dev/null & echo $! > {}; wait",
        shell_quote(&running_pid)
    );
    let response = format!(
        r#"{{"working_still_action":[[
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}},
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}}
]]}}"#,
        serde_json::to_string(&completed_command).unwrap(),
        serde_json::to_string(&running_command).unwrap(),
    );
    let mut model = ReplayModel::new([Ok(llm(response, 1_000, false))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "并行上传两个文件，然后停止仍在运行的上传",
            session: "web_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert!(
        completed_marker.exists(),
        "fast parallel action did not finish"
    );
    let pid = fs::read_to_string(&running_pid)
        .expect("running action should record its descendant pid")
        .trim()
        .parse::<u32>()
        .unwrap();
    assert!(
        wait_until_process_stops(pid, Duration::from_secs(5)),
        "running action survived Stop"
    );
    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_stop_cancels_ordinary_parallel_bash() {
    let dir = tmp_dir("cancel_approved_parallel_bash");
    let audit = dir.join("audit.json");
    let pid_a = dir.join("approved_a.pid");
    let pid_b = dir.join("approved_b.pid");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let started = Instant::now();
    let mut ui = CancelWhenFilesReadyUi {
        started,
        ready_files: [pid_a.clone(), pid_b.clone()],
        hard_timeout: Duration::from_secs(30),
    };
    let commands = [&pid_a, &pid_b].map(|pid_file| {
        format!(
            "tail -f /dev/null & echo $! > {}; wait",
            shell_quote(pid_file)
        )
    });
    let response = format!(
        r#"{{"working_still_action":[[
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}},
  {{"run_bash":{{"cmd":{},"timeout_ms":60000}}}}
]]}}"#,
        serde_json::to_string(&commands[0]).unwrap(),
        serde_json::to_string(&commands[1]).unwrap(),
    );
    let mut model = ReplayModel::new([Ok(llm(response, 1_000, false))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "并行命令启动后停止",
            session: "web_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    for pid_file in [&pid_a, &pid_b] {
        let pid = fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse::<u32>()
            .unwrap();
        assert!(
            wait_until_process_stops(pid, Duration::from_secs(5)),
            "local action survived Stop"
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_parallel_group_spawns_bash_while_running_builtin_actions_in_order() {
    let dir = tmp_dir("mixed_parallel_action_group_session");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let marker_a = dir.join("group_a.started");
    let marker_b = dir.join("group_b.started");
    let command_a = format!(
        "touch {}; while [ ! -f {} ]; do sleep 0.02; done; printf group_a",
        shell_quote(&marker_a),
        shell_quote(&marker_b),
    );
    let command_b = format!(
        "touch {}; while [ ! -f {} ]; do sleep 0.02; done; printf group_b",
        shell_quote(&marker_b),
        shell_quote(&marker_a),
    );
    let response = format!(
        r#"{{"free_talk":"并行执行两个 bash，同时执行一个 builtin 查询。","working_still_action":[[{{"run_bash":{{"cmd":{},"timeout_ms":3000}}}},{{"memmgr":{{"type":"durable","op":"sql","sql":"SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 1","params":["%project%"],"limit":1}}}},{{"run_bash":{{"cmd":{},"timeout_ms":3000}}}}]]}}"#,
        serde_json::to_string(&command_a).unwrap(),
        serde_json::to_string(&command_b).unwrap(),
    );
    let mut model = ReplayModel::new([
        Ok(llm(response, 1_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"混合并行动作完成。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行混合 parallel 动作",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "混合并行动作完成。");
    assert!(marker_a.exists(), "first bash action did not start");
    assert!(
        marker_b.exists(),
        "second bash action did not start concurrently"
    );
    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    let results_start = second_parts
        .new_delta
        .find("The following are results")
        .unwrap();
    let results = &second_parts.new_delta[results_start..];
    let first_bash = results.find("group_a").unwrap();
    let builtin = results.find(r#""operation":"sql""#).unwrap();
    let second_bash = results.find("group_b").unwrap();
    assert!(first_bash < builtin);
    assert!(builtin < second_bash);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_parallel_group_runs_readfiles_concurrently_and_keeps_declared_order() {
    let dir = tmp_dir("parallel_readfile_group_session");
    let audit = dir.join("audit.json");
    fs::write(dir.join("first.txt"), "first result").unwrap();
    fs::write(dir.join("second.txt"), "second result").unwrap();
    let probe =
        crate::readfile::install_test_parallel_read_probe(dir.clone(), Duration::from_millis(150));

    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.change_prompt_cwd(dir.to_string_lossy()).unwrap();
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"free_talk":"并行读取两个文件。","working_still_action":[[{"readfile":{"path":"first.txt"}},{"readfile":{"path":"second.txt"}}]]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"并行读取完成。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "并行读取文件",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "并行读取完成。");
    assert!(
        probe.max_active() >= 2,
        "parallel readfile actions did not overlap"
    );
    assert_eq!(outcome.stats.tool_calls, 2);

    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    let first = second_parts.new_delta.find("first result").unwrap();
    let second = second_parts.new_delta.find("second result").unwrap();
    assert!(
        first < second,
        "parallel results must keep the model-declared action order"
    );

    drop(probe);
    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_parallel_group_runs_local_commands_concurrently_without_approval() {
    let dir = tmp_dir("parallel_approval_group_session");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let marker_a = dir.join("approved-a.ready");
    let marker_b = dir.join("approved-b.ready");
    let command_a = format!(
        "touch {}; for _ in 1 2 3 4 5 6 7 8 9 10; do test -f {} && printf approved_a && exit 0; sleep 0.1; done; exit 1",
        shell_quote(&marker_a),
        shell_quote(&marker_b)
    );
    let command_b = format!(
        "touch {}; for _ in 1 2 3 4 5 6 7 8 9 10; do test -f {} && printf approved_b && exit 0; sleep 0.1; done; exit 1",
        shell_quote(&marker_b),
        shell_quote(&marker_a)
    );
    let first_response = serde_json::json!({
        "free_talk": "先审批两个 Bash，然后并发执行。",
        "working_still_action": [[
            {"run_bash": {"cmd": command_a, "timeout_ms": 3000}},
            {"memmgr": {"type": "durable", "op": "sql", "sql": "SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 1", "params": ["%project%"], "limit": 1}},
            {"run_bash": {"cmd": command_b, "timeout_ms": 3000}}
        ]]
    })
    .to_string();
    let mut model = ReplayModel::new([
        Ok(llm(&first_response, 1_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"审批后的并行动作完成。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行需要审批的并行动作",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "审批后的并行动作完成。");
    assert!(
        marker_a.exists() && marker_b.exists(),
        "both approved Bash actions must start before either can complete"
    );
    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    let results_start = second_parts
        .new_delta
        .find("The following are results")
        .unwrap();
    let results = &second_parts.new_delta[results_start..];
    let first_bash = results
        .find(r#""stdout":"approved_a""#)
        .expect("first Bash output");
    let builtin = results
        .find(r#""memory_type":"durable""#)
        .expect("memmgr result");
    let second_bash = results
        .find(r#""stdout":"approved_b""#)
        .expect("second Bash output");
    assert!(first_bash < builtin, "{results}");
    assert!(builtin < second_bash, "{results}");
    assert!(!results.contains("Command:"), "{results}");
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_approval"), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_user_supplement_during_model_wait_continues_after_current_response() {
    let dir = tmp_dir("user_supplement_during_wait");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementDuringModelUi::default();
    let mut model = PollingReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"旧答案。"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已按补充重新回答。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "先回答",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已按补充重新回答。");
    assert_eq!(outcome.stats.llm_calls, 2);
    assert_eq!(outcome.stats.prompt_tokens, 2_200);
    assert_eq!(
        outcome
            .latest_usage
            .as_ref()
            .map(|usage| usage.prompt_tokens),
        Some(1_200)
    );
    assert_eq!(model.inner.prompts.len(), 2);
    assert!(!model.inner.prompts[0].contains("user_supplement"));
    assert!(model.inner.prompts[1].contains("旧答案。"));
    assert!(model.inner.prompts[1].contains("## USER"));
    assert!(model.inner.prompts[1].contains("补充：请按最新指示重新回答"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 1);
}

#[test]
fn user_supplement_model_dispatch_timeout_interrupts_wait_and_builds_stateful_prompt() {
    let dir = tmp_dir("user_supplement_dispatch_timeout");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementModelDispatchTimeoutUi::new();
    let mut model = SupplementModelDispatchTimeoutModel {
        prompts: Vec::new(),
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "初始任务",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已按超时后的新输入继续。");
    assert_eq!(model.prompts.len(), 2);
    assert!(!model.prompts[0].contains("USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT"));
    assert!(!model.prompts[0].contains("补充：请在当前状态下重新规划"));
    let dispatched = &model.prompts[1];
    assert!(
        dispatched.contains("USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT"),
        "{dispatched}"
    );
    assert!(dispatched.contains("do not invent it"), "{dispatched}");
    assert!(
        dispatched.contains("including still-running work"),
        "{dispatched}"
    );
    assert!(dispatched.contains("初始任务"), "{dispatched}");
    assert!(
        dispatched.contains("补充：请在当前状态下重新规划"),
        "{dispatched}"
    );
    assert!(ui.dispatch_timeout.is_none());
    assert!(ui.pending.is_empty());
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 1);

    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn turn_images_anchor_to_the_input_delta_on_every_round() {
    // Regression (user feedback, session nkm3jo): a 28-round turn re-appended
    // the one screenshot as a trailing image-only user message on every round,
    // so the model re-acknowledged "a new screenshot" in each round. Every
    // round must anchor the images to the turn's input delta, the anchor must
    // be the delta that carries the user's text, and the wire payload must
    // carry the image exactly once inside that user message.
    #[derive(Default)]
    struct ImageAnchorUi {
        rounds: Vec<(u32, Option<String>, usize, usize)>,
    }
    impl TurnUi for ImageAnchorUi {
        fn on_model_api_request(
            &mut self,
            round: u32,
            request: &crate::ModelInteractionRequest,
            api_payload: &serde_json::Value,
        ) {
            let messages = api_payload["messages"].as_array().expect("messages");
            let image_messages = messages
                .iter()
                .filter(|message| {
                    message["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(|part| part["type"] == "image_url"))
                })
                .count();
            let image_parts = messages
                .iter()
                .filter_map(|message| message["content"].as_array())
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|part| part["type"] == "image_url")
                        .count()
                })
                .sum::<usize>();
            self.rounds.push((
                round,
                request.images_delta_id.clone(),
                image_messages,
                image_parts,
            ));
        }
    }
    struct TwoToolRoundsModel {
        prompts: Vec<String>,
    }
    impl ModelClient for TwoToolRoundsModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            let _ = _should_cancel;
            self.prompts.push(prompt.to_string());
            Ok(match self.prompts.len() {
                1 => llm(
                    r#"{"free_talk":"先看第一处。","working_still_action":[{"run_bash":{"cmd":"printf one"}}]}"#,
                    1_000,
                    false,
                ),
                2 => llm(
                    r#"{"free_talk":"再看第二处。","working_still_action":[{"run_bash":{"cmd":"printf two"}}]}"#,
                    1_100,
                    false,
                ),
                _ => llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"两处都看完了。"}"#,
                    1_200,
                    false,
                ),
            })
        }
    }
    let dir = tmp_dir("turn_images_anchor");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = ImageAnchorUi::default();
    let mut model = TwoToolRoundsModel {
        prompts: Vec::new(),
    };
    let images = vec![crate::ModelImagePart::new("image/png", "QUJD")];
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "看看这张截图里的两处重复",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &images,
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "两处都看完了。");
    assert_eq!(model.prompts.len(), 3, "three model rounds");

    let anchors: Vec<_> = ui
        .rounds
        .iter()
        .map(|(_, anchor, _, _)| anchor.clone())
        .collect();
    let anchor = anchors[0]
        .clone()
        .expect("first round must know the turn's input delta");
    assert!(
        anchors
            .iter()
            .all(|item| item.as_deref() == Some(anchor.as_str())),
        "every round must anchor to the same input delta: {anchors:?}"
    );
    // The anchor is the delta that carries the user's text in the prompt.
    let first_prompt = &model.prompts[0];
    let delta_open = format!("[BEGIN DELTA delta_id: {anchor}");
    let delta_pos = first_prompt
        .find(&delta_open)
        .unwrap_or_else(|| panic!("anchor delta must exist in the prompt: {first_prompt}"));
    let user_pos = first_prompt[delta_pos..]
        .find("## USER")
        .map(|offset| delta_pos + offset)
        .expect("anchor delta must carry the user block");
    let question_pos = first_prompt
        .find("看看这张截图里的两处重复")
        .expect("user question in prompt");
    assert!(user_pos < question_pos, "{first_prompt}");
    // The anchor is a real delta of this turn (the first flushed one), never a
    // later tool-exchange delta: the exchange deltas of this turn come after
    // the user question in the second prompt.
    let second_prompt = &model.prompts[1];
    let question_in_second = second_prompt.find("看看这张截图里的两处重复").unwrap();
    let anchor_in_second = second_prompt
        .find(&delta_open)
        .expect("anchor delta persists in round two");
    assert!(anchor_in_second < question_in_second);
    assert!(
        second_prompt[question_in_second..].contains("printf one"),
        "tool exchange follows the anchored user block"
    );

    // Wire: exactly one message carries the image and it is never a trailing
    // image-only message after the tool exchange.
    for (round, _, image_messages, image_parts) in &ui.rounds {
        assert_eq!(*image_messages, 1, "round {round}: one image message");
        assert_eq!(*image_parts, 1, "round {round}: one image part");
    }
    let last_payload_round = ui.rounds.last().unwrap().0;
    assert_eq!(last_payload_round, 3);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn compacted_turn_images_are_reattached_behind_the_summary_not_at_the_tail() {
    // Production finding (session nkm3jo, round 86): the user attached one
    // screenshot at turn start; a mid-turn compaction discarded the task
    // delta, and every later round appended the labelled image message after
    // the whole live history, so the model saw a fresh user image as the
    // newest message on every round and re-acknowledged it again and again.
    // After the compaction the image must be re-attached exactly once, right
    // after the compaction-summary delta and before the live history, at the
    // same place on every later round; the tail stays tool exchanges and the
    // trailer.
    #[derive(Default)]
    struct CompactedImageUi {
        rounds: Vec<WireRound>,
    }
    struct WireRound {
        anchor: Option<String>,
        // (first text, has_image, delta_id) per message, in wire order
        messages: Vec<(String, bool, Option<String>)>,
    }
    impl TurnUi for CompactedImageUi {
        fn on_model_api_request(
            &mut self,
            _round: u32,
            request: &crate::ModelInteractionRequest,
            api_payload: &serde_json::Value,
        ) {
            let messages = api_payload["messages"]
                .as_array()
                .expect("messages")
                .iter()
                .map(|message| {
                    let parts = message["content"].as_array();
                    let text = match &parts {
                        Some(parts) => parts
                            .iter()
                            .filter_map(|part| part["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        None => message["content"].as_str().unwrap_or_default().to_string(),
                    };
                    let has_image = parts
                        .as_ref()
                        .is_some_and(|parts| parts.iter().any(|part| part["type"] == "image_url"));
                    let delta_id = text
                        .lines()
                        .find_map(|line| {
                            crate::response_protocol::KNOWN_PROMPT_BOUNDARIES
                                .iter()
                                .find_map(|boundaries| boundaries.parse_delta_id(line.trim_end()))
                        })
                        .or_else(|| {
                            crate::response_protocol::KNOWN_PROMPT_BOUNDARIES
                                .iter()
                                .find_map(|boundaries| boundaries.parse_delta_id(&text))
                        });
                    (text, has_image, delta_id)
                })
                .collect();
            self.rounds.push(WireRound {
                anchor: request.images_delta_id.clone(),
                messages,
            });
        }
    }
    struct CompactThenWorkModel {
        prompts: Vec<String>,
    }
    impl ModelClient for CompactThenWorkModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            _prompt: &str,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            panic!("native turn must use call_model_interaction")
        }

        fn call_model_interaction(
            &mut self,
            config: &ModelServiceConfig,
            _request: &ModelInteractionRequest,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            let (name, arguments, usage_tokens) = match self.prompts.len() {
                0 => ("run_bash", serde_json::json!({"cmd": "printf one"}), 1_000),
                // Discard every delta but this request's own, i.e. the task
                // delta that carries the turn-start image anchor.
                // Keep the screenshot: this test pins the placement of a
                // kept image; the release default is covered elsewhere.
                1 => (
                    "context_compress",
                    serde_json::json!({
                        "keep_attachments": ["img_KEEPME"],
                        "summary": "用户要求：按截图固定这条线。",
                        "keywords": "screenshot pin line"
                    }),
                    1_100,
                ),
                2 | 3 => ("run_bash", serde_json::json!({"cmd": "printf two"}), 1_200),
                _ => (
                    "task_finished",
                    serde_json::json!({"summary": "done after compaction"}),
                    1_300,
                ),
            };
            self.prompts.push(String::new());
            Ok(LlmResponse {
                tool_calls: vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: format!("call_{}", self.prompts.len()),
                    name: name.to_string(),
                    arguments: arguments.clone(),
                    raw_arguments: arguments.to_string(),
                }],
                content: format!("progress {}", self.prompts.len()),
                model_name: config.model.clone(),
                usage: usage(usage_tokens, 10),
                truncated: false,
            })
        }
    }
    let dir = tmp_dir("compacted_turn_images");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut ui = CompactedImageUi::default();
    let mut model = CompactThenWorkModel {
        prompts: Vec::new(),
    };
    let images = vec![crate::ModelImagePart::with_id(
        "image/png",
        "UElO",
        "img_KEEPME",
    )];
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "fix-pin-marker: 按这张截图把这条线固定住",
            session: "compacted_turn_images",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &images,
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "done after compaction");
    assert!(ui.rounds.len() >= 5, "rounds: {}", ui.rounds.len());

    let anchor = ui.rounds[0]
        .anchor
        .clone()
        .expect("first round knows the turn input delta");
    // Round one: anchored to the user message that carries the task text.
    let first = &ui.rounds[0];
    let first_image = first
        .messages
        .iter()
        .position(|(_, has_image, _)| *has_image)
        .expect("round one sends the image");
    assert!(first.messages[first_image].0.contains("fix-pin-marker"));

    // Rounds after the compaction: the task delta is gone, so the anchor
    // cannot match; the image is re-attached at the stable slot.
    let post: Vec<&WireRound> = ui
        .rounds
        .iter()
        .skip(2)
        .filter(|round| {
            !round
                .messages
                .iter()
                .any(|(_, _, delta)| delta.as_deref() == Some(anchor.as_str()))
        })
        .collect();
    assert!(
        post.len() >= 2,
        "the task delta must be compacted away in later rounds"
    );
    for round in &post {
        let image_indexes: Vec<usize> = round
            .messages
            .iter()
            .enumerate()
            .filter(|(_, (_, has_image, _))| *has_image)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            image_indexes.len(),
            1,
            "exactly one image message after compaction: {:?}",
            round.messages
        );
        let index = image_indexes[0];
        let (text, _, _) = &round.messages[index];
        assert!(
            text.contains("not a new upload"),
            "the re-attachment is labelled: {text}"
        );
        // The slot sits right behind the compaction summary delta ...
        let summary_index = round
            .messages
            .iter()
            .position(|(text, _, _)| text.contains("context compression summary"))
            .expect("compaction summary in the prompt");
        assert_eq!(
            index,
            summary_index + 1,
            "slot follows the summary delta: {:?}",
            round
                .messages
                .iter()
                .enumerate()
                .map(|(i, (text, has_image, delta))| (
                    i,
                    *has_image,
                    delta.clone(),
                    text.lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .chars()
                        .take(90)
                        .collect::<String>()
                ))
                .collect::<Vec<_>>()
        );
        // ... and whatever comes next (later live exchanges, the trailer)
        // follows it, so the image is never the newest user message. On the
        // round right after the compaction nothing follows yet: the image is
        // the only history the model has, directly behind the summary.
        let (tail_text, tail_image, _) = round.messages.last().unwrap();
        if tail_text.trim() == crate::prompt_render::NATIVE_RESPONSE_TRAILER {
            assert!(!*tail_image, "trailer stays last: {tail_text}");
        } else {
            // No trailer item (native mode folds it into the system block):
            // the tail may only be the slot itself or a live exchange.
            assert!(
                *tail_image || !tail_text.contains("not a new upload"),
                "a labelled image never precedes anything: {tail_text}"
            );
        }
        // Stable across rounds: the same predecessor (the summary delta), and on
        // rounds with live exchanges those exchanges follow the slot.
        assert_eq!(
            round.messages[summary_index].2.as_deref(),
            post[0].messages[post[0]
                .messages
                .iter()
                .position(|(text, _, _)| text.contains("context compression summary"))
                .unwrap()]
            .2
            .as_deref(),
            "slot predecessor must not change between rounds"
        );
        // Live exchanges (assistant progress + tool results) never precede
        // the slot: the model meets the image as history before any of its
        // own later work.
        let live_before_slot = round.messages[..index]
            .iter()
            .any(|(text, _, _)| text.contains("progress") || text.contains("action_result"));
        assert!(
            !live_before_slot,
            "live exchanges never precede the slot: {:?}",
            &round.messages[..index]
        );
    }
    // At least one post-compaction round carries live exchanges, and there
    // the image precedes them (the model reads it as history, not as new).
    let live_rounds: Vec<&WireRound> = post
        .iter()
        .copied()
        .filter(|round| {
            round
                .messages
                .iter()
                .any(|(text, _, _)| text.contains("action_result"))
        })
        .collect();
    assert!(
        live_rounds.len() >= 2,
        "later rounds must carry live exchanges: {}",
        live_rounds.len()
    );
    for round in &live_rounds {
        let slot = round
            .messages
            .iter()
            .position(|(_, has_image, _)| *has_image)
            .unwrap();
        let first_live = round
            .messages
            .iter()
            .position(|(_, _, delta)| delta.is_some() && delta.as_deref() != Some("pd_3"))
            .unwrap();
        assert!(
            slot < first_live,
            "image precedes the live history: slot {slot}, first live delta {first_live}"
        );
    }
    assert!(
        !ui.rounds[2..]
            .iter()
            .any(|round| round.anchor.as_deref() != Some(anchor.as_str())),
        "the anchor id itself is never rewritten: the fix is placement only"
    );

    let _ = fs::remove_dir_all(dir);
}

/// Drives a native turn: tool round, compaction (with the model's
/// `keep_attachments` decision), tool round, finish. Records every wire body
/// and every compaction request so both the decision input (attachment card)
/// and its effect (images on the wire) can be asserted.
struct AttachmentDecisionRun {
    rounds: Vec<Vec<(bool, String)>>,
    compaction_prompts: Vec<String>,
    decision_prompt: String,
    outcome_text: String,
    last_repair_issue: Option<String>,
    released_ids: Vec<String>,
}

fn run_attachment_decision_turn(
    keep_attachments: serde_json::Value,
    with_supplement: bool,
) -> AttachmentDecisionRun {
    #[derive(Default)]
    struct Ui {
        rounds: Vec<Vec<(bool, String)>>,
        compaction_prompts: Vec<String>,
        decision_prompt: String,
        with_supplement: bool,
        supplement_delivered: bool,
    }
    impl TurnUi for Ui {
        fn on_model_api_request(
            &mut self,
            _round: u32,
            request: &crate::ModelInteractionRequest,
            api_payload: &serde_json::Value,
        ) {
            if request
                .rendered_prompt
                .contains("Your tool calls must start with context_compress:")
            {
                self.compaction_prompts
                    .push(request.rendered_prompt.clone());
            }
            if self.rounds.len() == 1 {
                // The request in which the model decides to compact (its
                // second call); the ids must already be visible here.
                self.decision_prompt = request.rendered_prompt.clone();
            }
            let round = api_payload["messages"]
                .as_array()
                .expect("messages")
                .iter()
                .map(|message| {
                    let has_image = message.to_string().contains("data:image/");
                    let text = message["content"]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|part| part["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_else(|| {
                            message["content"].as_str().unwrap_or_default().to_string()
                        });
                    (has_image, text)
                })
                .collect();
            self.rounds.push(round);
        }
        fn drain_user_supplements_with_context(&mut self) -> Vec<crate::UserSupplement> {
            // Deliver once, after the first model request; draining happens
            // on every prompt build, so a plain round check would re-deliver
            // forever.
            if !self.with_supplement || self.supplement_delivered || self.rounds.len() != 1 {
                return Vec::new();
            }
            self.supplement_delivered = true;
            vec![crate::UserSupplement::new(
                "supplement-marker: second screenshot",
                Some("uploaded files:\n- shot2.jpg (/tmp/shot2.jpg)".to_string()),
            )
            .with_images(vec![crate::ModelImagePart::new("image/jpeg", "U1VQMg==")])]
        }
    }
    struct Model {
        prompts: Vec<String>,
        keep_attachments: serde_json::Value,
    }
    impl ModelClient for Model {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            _prompt: &str,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            panic!("native turn must use call_model_interaction")
        }
        fn call_model_interaction(
            &mut self,
            config: &ModelServiceConfig,
            request: &ModelInteractionRequest,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            // The model initiates the compaction on its second call, with
            // or without a threshold trailer.
            let is_compaction = self.prompts.len() == 1;
            let turn_image_id = request
                .images
                .first()
                .map(|image| image.id.clone())
                .unwrap_or_default();
            let supplement_image_id = request
                .supplement_image_groups
                .first()
                .and_then(|(_, images)| images.first())
                .map(|image| image.id.clone())
                .unwrap_or_default();
            let (name, arguments) = match self.prompts.len() {
                0 => ("run_bash", serde_json::json!({"cmd": "printf one"})),
                1 if is_compaction => {
                    let mut arguments = serde_json::json!({
                        "summary": "用户要求：按截图固定这条线。",
                        "keywords": "screenshot pin line"
                    });
                    if !self.keep_attachments.is_null() {
                        let keep_attachments = self.keep_attachments.clone();
                        let keep: Vec<String> = keep_attachments
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|slot| match slot.as_str().unwrap() {
                                "turn" => turn_image_id.clone(),
                                "supplement" => supplement_image_id.clone(),
                                other => other.to_string(),
                            })
                            .collect();
                        arguments["keep_attachments"] = serde_json::json!(keep);
                    }
                    ("context_compress", arguments)
                }
                _ if self.prompts.len() <= 3 => {
                    ("run_bash", serde_json::json!({"cmd": "printf two"}))
                }
                _ => (
                    "task_finished",
                    serde_json::json!({"summary": "done after compaction"}),
                ),
            };
            self.prompts.push(String::new());
            Ok(LlmResponse {
                tool_calls: vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: format!("call_{}", self.prompts.len()),
                    name: name.to_string(),
                    arguments: arguments.clone(),
                    raw_arguments: arguments.to_string(),
                }],
                content: format!("progress {}", self.prompts.len()),
                model_name: config.model.clone(),
                usage: usage(1_000, 10),
                truncated: false,
            })
        }
    }
    let dir = tmp_dir("attachment_decision");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut ui = Ui {
        with_supplement,
        ..Default::default()
    };
    let mut model = Model {
        prompts: Vec::new(),
        keep_attachments,
    };
    let images = vec![crate::ModelImagePart::new("image/png", "UElO")];
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "fix-pin-marker: 按这张截图把这条线固定住",
            session: "attachment_decision",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &images,
        },
        &mut ui,
        None,
        &mut model,
    );
    let released_ids = core.released_image_attachment_ids();
    let last_repair_issue = core.last_repair_issue_for_test();
    let _ = fs::remove_dir_all(&dir);
    AttachmentDecisionRun {
        last_repair_issue,
        rounds: ui.rounds,
        compaction_prompts: ui.compaction_prompts,
        decision_prompt: ui.decision_prompt,
        outcome_text: outcome.text,
        released_ids,
    }
}

fn image_count(round: &[(bool, String)]) -> usize {
    round.iter().filter(|(has_image, _)| *has_image).count()
}

#[test]
fn compaction_without_keep_attachments_releases_every_turn_image() {
    // Default: the model names nothing, so after the compaction no image is
    // sent any more (the cost floor of a long turn stops growing), and the
    // model is never told about the release.
    let run = run_attachment_decision_turn(serde_json::Value::Null, false);
    assert_eq!(run.outcome_text, "done after compaction");
    assert_eq!(run.rounds.len(), 5, "rounds: {}", run.rounds.len());
    assert_eq!(image_count(&run.rounds[0]), 1, "round one sends the image");
    assert!(
        run.compaction_prompts.is_empty(),
        "a model-initiated compaction needs no threshold trailer: {}",
        run.compaction_prompts.len()
    );
    // The decision input: the request in which the model decides names the
    // live image id and the contract.
    let id = run.released_ids[0].clone();
    assert!(
        run.decision_prompt.contains(&format!("{id}: image/png")),
        "the decision request must list the live image id"
    );
    assert!(
        run.decision_prompt.contains("keep_attachments"),
        "the listing explains the keep_attachments contract"
    );
    // The decision effect: nothing on the wire afterwards, and the
    // confirmation never mentions released images.
    for (index, round) in run.rounds.iter().enumerate().skip(2) {
        assert_eq!(image_count(round), 0, "round {index} must not send images");
        assert!(
            !round
                .iter()
                .any(|(_, text)| text.contains("Released") || text.contains("released")),
            "round {index}: the model is not told about released images: {round:?}"
        );
    }
    assert_eq!(run.released_ids.len(), 1);
}

#[test]
fn compaction_with_the_right_attachment_id_keeps_that_image_on_the_wire() {
    let run = run_attachment_decision_turn(serde_json::json!(["turn"]), false);
    assert_eq!(run.outcome_text, "done after compaction");
    assert!(run.released_ids.is_empty(), "nothing released");
    for (index, round) in run.rounds.iter().enumerate() {
        assert_eq!(
            image_count(round),
            1,
            "round {index} keeps exactly one image"
        );
    }
    // Still at the stable slot behind the summary, never at the tail.
    let last = run.rounds.last().unwrap();
    let image_index = last.iter().position(|(has_image, _)| *has_image).unwrap();
    let summary_index = last
        .iter()
        .position(|(_, text)| text.contains("context compression summary"))
        .unwrap();
    assert_eq!(image_index, summary_index + 1, "{last:?}");
}

#[test]
fn compaction_with_an_unknown_attachment_id_releases_everything_fail_closed() {
    let run = run_attachment_decision_turn(serde_json::json!(["img_does_not_exist"]), false);
    assert_eq!(run.outcome_text, "done after compaction");
    assert_eq!(run.released_ids.len(), 1, "unknown ids keep nothing");
    for round in run.rounds.iter().skip(2) {
        assert_eq!(image_count(round), 0);
    }
}

#[test]
fn attachment_keep_decision_is_per_image_across_turn_and_supplement_groups() {
    let run = run_attachment_decision_turn(serde_json::json!(["supplement"]), true);
    assert_eq!(
        run.outcome_text,
        "done after compaction",
        "repair issue: {:?}, rounds: {}",
        run.last_repair_issue,
        run.rounds.len()
    );
    assert_eq!(run.released_ids.len(), 1, "only the turn image is released");
    // Before the compaction both images ride; afterwards only the supplement's.
    assert_eq!(image_count(&run.rounds[1]), 2, "{:?}", run.rounds[1]);
    let kept_text = run.rounds[1]
        .iter()
        .find(|(has_image, _)| *has_image)
        .map(|(_, text)| text.clone())
        .unwrap();
    assert!(kept_text.contains("supplement-marker") || kept_text.contains("fix-pin-marker"));
    for round in run.rounds.iter().skip(2) {
        assert_eq!(image_count(round), 1, "{round:?}");
        // The supplement's delta was compacted away too, so its image sits
        // at the stable slot; the media type tells which image survived.
        let (_, image_text) = round.iter().find(|(has_image, _)| *has_image).unwrap();
        assert!(
            image_text.contains("not a new upload"),
            "kept images of compacted anchors use the stable slot: {image_text}"
        );
    }
    // The decision request (second call, after the supplement arrived)
    // listed both ids.
    assert_eq!(
        run.rounds[1]
            .iter()
            .map(|(_, text)| text.matches(": image/").count())
            .sum::<usize>(),
        2,
        "{:?}",
        run.rounds[1]
    );
}

#[cfg(unix)]
#[test]
fn user_supplement_dispatch_timeout_prompt_includes_still_running_work() {
    struct BackgroundThenDispatchUi {
        model_request_count: u32,
        dispatch_timeout: Option<Duration>,
        pending: Vec<String>,
    }

    impl TurnUi for BackgroundThenDispatchUi {
        fn on_model_api_request(
            &mut self,
            _round: u32,
            _request: &crate::ModelInteractionRequest,
            _api_payload: &serde_json::Value,
        ) {
            self.model_request_count += 1;
            if self.model_request_count == 2 {
                self.pending.push("补充：根据后台任务状态继续".to_string());
                self.dispatch_timeout = Some(Duration::from_millis(30_001));
            }
        }

        fn take_user_supplement_model_dispatch_timeout(&mut self) -> Option<Duration> {
            self.dispatch_timeout
        }

        fn drain_user_supplements(&mut self) -> Vec<String> {
            self.dispatch_timeout = None;
            std::mem::take(&mut self.pending)
        }
    }

    struct BackgroundThenDispatchModel {
        prompts: Vec<String>,
    }

    impl ModelClient for BackgroundThenDispatchModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.push(prompt.to_string());
            match self.prompts.len() {
                1 => Ok(llm(
                    r#"{"free_talk":"启动后台任务。","working_still_action":[{"run_bash":{"cmd":"sleep 30","background":true}}]}"#,
                    1_000,
                    false,
                )),
                2 => {
                    let _ = should_cancel;
                    Ok(llm(
                        r#"{"free_talk":"开始长时间本地动作。","working_still_action":[{"run_bash":{"cmd":"sleep 3","timeout_ms":10000}}]}"#,
                        1_100,
                        false,
                    ))
                }
                _ => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"已结合后台任务状态处理补充。"}"#,
                    1_300,
                    false,
                )),
            }
        }
    }

    let dir = tmp_dir("supplement_timeout_running_work");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = BackgroundThenDispatchUi {
        model_request_count: 0,
        dispatch_timeout: None,
        pending: Vec::new(),
    };
    let mut model = BackgroundThenDispatchModel {
        prompts: Vec::new(),
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "启动后台工作",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已结合后台任务状态处理补充。");
    assert_eq!(model.prompts.len(), 3);
    let dispatched = &model.prompts[2];
    assert!(
        dispatched.contains("USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT"),
        "{dispatched}"
    );
    assert!(dispatched.contains("#### jobmanager"), "{dispatched}");
    assert!(dispatched.contains("`sleep 30`"), "{dispatched}");
    assert!(
        dispatched.contains("补充：根据后台任务状态继续"),
        "{dispatched}"
    );

    core.shell_jobs
        .cancel_unfinished_for_session("test_session");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_turn_user_supplement_waits_for_truncated_output_retry_then_continues() {
    let dir = tmp_dir("user_supplement_preempts_truncated_expand");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementAndExpansionUi::default();
    let mut model = PollingReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"旧输出被截断"#,
            10_000,
            true,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已按补充重新回答。"}"#,
            1_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "先回答",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已按补充重新回答。");
    assert_eq!(outcome.stats.llm_calls, 2);
    assert_eq!(outcome.stats.prompt_tokens, 11_200);
    assert_eq!(
        outcome
            .latest_usage
            .as_ref()
            .map(|usage| usage.prompt_tokens),
        Some(1_200)
    );
    assert_eq!(model.inner.prompts.len(), 2);
    assert!(!model.inner.prompts[0].contains("user_supplement"));
    assert!(model.inner.prompts[1].contains("## USER"));
    assert!(model.inner.prompts[1].contains("不要展开旧输出"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 1);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    assert_eq!(audit_event_count(&events, "max_llm_output_increased"), 0);
}

#[test]
fn session_turn_user_supplement_at_final_boundary_continues_same_turn() {
    let dir = tmp_dir("user_supplement_at_final_boundary");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementAtFinalBoundaryUi {
        inject_at_drain: 3,
        ..Default::default()
    };
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"边界前的答案。"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已纳入边界补充。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "先回答",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已纳入边界补充。");
    assert_eq!(outcome.stats.llm_calls, 2);
    assert_eq!(outcome.stats.prompt_tokens, 2_100);
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("边界前的答案。"));
    assert!(model.prompts[1].contains("补充：请在最终结束前纳入这条指示"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_user_supplement_after_model_response_continues_same_turn() {
    let dir = tmp_dir("user_supplement_after_model_response");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementAtFinalBoundaryUi {
        inject_at_drain: 2,
        ..Default::default()
    };
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"边界前的答案。"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已纳入边界补充。"}"#,
            1_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "先回答",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已纳入边界补充。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("边界前的答案。"));
    assert!(model.prompts[1].contains("补充：请在最终结束前纳入这条指示"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_preserves_incremental_prompt_cache_plan_across_rounds() {
    let dir = tmp_dir("session_cache_plan");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"<ASSISTANT>
<free_talk>查询 scratch 后继续。</free_talk>
<actions><memmgr name="search recent scratch notes" type="scratch" op="search" limit="3"><search_text></search_text></memmgr></actions>
</ASSISTANT>"#,
            5_000,
            false,
        )),
        Ok(llm(
            r#"<ASSISTANT><final_answer>没有找到相关 scratch。</final_answer></ASSISTANT>"#,
            5_800,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "帮我看看最近 scratch 里有什么",
            session: "cache_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "没有找到相关 scratch。");
    assert_eq!(model.prompts.len(), 2);

    let first_blocks = crate::plan_prompt_cache(&model.prompts[0]);
    assert_eq!(first_blocks.len(), 3);
    assert_eq!(first_blocks[0].cache, crate::CacheControl::Ephemeral);
    assert_eq!(first_blocks[1].cache, crate::CacheControl::Ephemeral);
    assert_eq!(first_blocks[2].cache, crate::CacheControl::None);
    assert_eq!(
        first_blocks[2].text,
        "Continue the work and follow the language guidance in the system prompt. Respond as the protocol requires:"
    );
    assert!(first_blocks
        .iter()
        .all(|block| !block.text.contains("one-root label")));

    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    assert!(second_parts.static_prompt.contains("test static prompt"));
    assert!(second_parts.old_deltas.contains("帮我看看最近 scratch"));
    assert!(second_parts
        .new_delta
        .contains(r#""memory_type":"scratch""#));
    assert!(second_parts.new_delta.contains(r#""operation":"search""#));
    assert!(second_parts.new_delta.contains("查询 scratch 后继续。"));
    let second_blocks = crate::plan_incremental_cache(second_parts);
    assert_eq!(second_blocks.len(), 3);
    assert_eq!(second_blocks[0].cache, crate::CacheControl::Ephemeral);
    assert!(second_blocks[1..]
        .iter()
        .all(|block| block.cache == crate::CacheControl::Ephemeral));
}

#[test]
fn session_turn_preserves_cache_plan_with_json_response_protocol() {
    let dir = tmp_dir("session_cache_plan_json_protocol");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"working","free_talk":"查询 scratch 后继续。","working_still_action":[{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":3}}]}"#,
            5_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"没有找到相关 scratch。"}"#,
            5_800,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "帮我看看最近 scratch 里有什么",
            session: "cache_json_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "没有找到相关 scratch。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[0].contains("Always use exactly one top-level JSON object."));
    assert!(model.prompts[1].contains("Always use exactly one top-level JSON object."));

    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    assert!(second_parts
        .static_prompt
        .contains("Always use exactly one top-level JSON object."));
    assert!(second_parts.old_deltas.contains("帮我看看最近 scratch"));
    assert!(second_parts
        .new_delta
        .contains(r#""memory_type":"scratch""#));
    assert!(second_parts.new_delta.contains(r#""operation":"search""#));
    let second_blocks = crate::plan_incremental_cache(second_parts);
    assert_eq!(second_blocks.len(), 3);
    assert_eq!(second_blocks[0].cache, crate::CacheControl::Ephemeral);
    assert!(second_blocks[1..]
        .iter()
        .all(|block| block.cache == crate::CacheControl::Ephemeral));
}

#[test]
fn session_turn_preserves_cache_plan_with_xml_response_protocol() {
    let dir = tmp_dir("session_cache_plan_xml_protocol");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"<ASSISTANT>
<free_talk>查询 scratch 后继续。</free_talk>
<actions><memmgr name="search recent scratch notes" type="scratch" op="search" limit="3"><search_text></search_text></memmgr></actions>
</ASSISTANT>"#,
            5_000,
            false,
        )),
        Ok(llm(
            r#"<ASSISTANT>
<final_answer>没有找到相关 scratch。</final_answer>
</ASSISTANT>"#,
            5_800,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "帮我看看最近 scratch 里有什么",
            session: "cache_xml_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "没有找到相关 scratch。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[0].contains("# ASSISTANT Response Protocol"));
    assert!(model.prompts[1].contains("# ASSISTANT Response Protocol"));

    let second_parts = crate::prompt_parts_from_rendered_prompt(&model.prompts[1]);
    assert!(second_parts
        .static_prompt
        .contains("# ASSISTANT Response Protocol"));
    assert!(second_parts.old_deltas.contains("帮我看看最近 scratch"));
    assert!(second_parts
        .new_delta
        .contains(r#""memory_type":"scratch""#));
    assert!(second_parts.new_delta.contains(r#""operation":"search""#));
    let second_blocks = crate::plan_incremental_cache(second_parts);
    assert_eq!(second_blocks.len(), 3);
    assert_eq!(second_blocks[0].cache, crate::CacheControl::Ephemeral);
    assert!(second_blocks[1..]
        .iter()
        .all(|block| block.cache == crate::CacheControl::Ephemeral));
}

#[test]
fn session_turn_replays_previous_assistant_components_before_next_user_input() {
    let dir = tmp_dir("session_prompt_component_replay");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    core.set_assistant_speaker_name("Ai4");
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;

    let mut first_model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","free_talk":"previous free talk","final_answer":"previous answer"}"#,
        4_000,
        false,
    ))]);
    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "first user input",
            session: "component_replay_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut first_model,
    );
    assert_eq!(first.text, "previous answer");

    let mut second_model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"second answer"}"#,
        4_200,
        false,
    ))]);
    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "second user input",
            session: "component_replay_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: Some("startup context before user"),
            images: &[],
        },
        &mut ui,
        None,
        &mut second_model,
    );
    assert_eq!(second.text, "second answer");

    let prompt = &second_model.prompts[0];
    let free_talk = prompt.find("previous free talk").unwrap();
    let previous_answer = prompt.find("previous answer").unwrap();
    let user = prompt.find("second user input").unwrap();
    let runtime_note = prompt.find("startup context before user").unwrap();
    assert!(free_talk < user);
    assert!(previous_answer < user);
    assert!(previous_answer < runtime_note);
    assert!(runtime_note < user);
    assert!(prompt.contains("## ASSISTANT"));
    assert!(!prompt.contains("created_at_ms"));
    assert!(!prompt.contains("batch_id"));
}

#[test]
fn session_turn_defaults_to_raw_assistant_output_replay() {
    let dir = tmp_dir("session_raw_assistant_replay");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    core.set_assistant_speaker_name("Ai4");
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = NoopTurnUi;
    let raw_first_response = r#"<ASSISTANT>
  <free_talk>raw planning note</free_talk>
  <final_answer>visible answer</final_answer>
</ASSISTANT>"#;
    let first_response = llm(raw_first_response, 4_000, false);
    let accepted_first_response = first_response.content.clone();
    let mut first_model = ReplayModel::new([Ok(first_response)]);
    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "first user input",
            session: "raw_replay_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut first_model,
    );
    assert_eq!(first.text, "visible answer");

    let mut second_model = ReplayModel::new([Ok(llm(
        r#"<ASSISTANT><final_answer>second answer</final_answer></ASSISTANT>"#,
        4_200,
        false,
    ))]);
    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "second user input",
            session: "raw_replay_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut second_model,
    );
    assert_eq!(second.text, "second answer");

    let prompt = &second_model.prompts[0];
    let raw = prompt.find(&accepted_first_response).unwrap();
    assert!(!prompt.contains(r#"<ASSISTANT name="Ai4">"#));
    assert!(!prompt.contains("&lt;ASSISTANT&gt;"));
    let user = prompt.find("second user input").unwrap();
    assert!(raw < user);
    assert!(!prompt.contains("Final Answer:\nvisible answer"));
    assert!(!prompt.contains("All previous pending open tasks are completed."));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_does_not_inject_host_runtime_metadata() {
    let dir = tmp_dir("host_runtime_context");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"host context ok"}"#,
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "host_context_session",
            audit_file: &audit,
            runtime: "timem_ios_host",
            run_bash_target: "not_available",
            additional_context: Some("explicit supporting context"),
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "host context ok");
    assert_eq!(model.prompts.len(), 1);
    assert!(model.prompts[0].contains("explicit supporting context"));
    assert!(!model.prompts[0].contains("runtime: timem_ios_host"));
    assert!(!model.prompts[0].contains("run_bash_target: not_available"));
    assert!(!model.prompts[0].contains("runtime_time:"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_records_cached_tokens_in_profiler_and_latest_usage() {
    let dir = tmp_dir("session_profiler_cache");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut profiler = RuntimeProfiler::default();
    let mut first_usage = usage(7_000, 120);
    first_usage.cached_tokens = 4_000;
    let mut second_usage = usage(8_500, 240);
    second_usage.cached_tokens = 6_500;
    let mut model = ReplayModel::new([
            Ok(LlmResponse {
        tool_calls: Vec::new(),
                content: r#"{"status":"working","free_talk":"先查询 scratch。","working_still_action":[{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":3}}]}"#.to_string(),
                model_name: "test-model".to_string(),
                usage: first_usage.clone(),
                truncated: false,
            }),
            Ok(LlmResponse {
        tool_calls: Vec::new(),
                content: r#"{"status":"ALL_FINISHED","final_answer":"完成。"}"#.to_string(),
                model_name: "test-model".to_string(),
                usage: second_usage.clone(),
                truncated: false,
            }),
        ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "跑一轮带 cache usage 的任务",
            session: "profiler_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        Some(&mut profiler),
        &mut model,
    );

    assert_eq!(outcome.text, "完成。");
    assert_eq!(outcome.latest_usage, Some(second_usage));
    let profile = profiler.models().get("test-model").unwrap();
    assert_eq!(profile.llm_calls, 2);
    assert_eq!(profile.input_tokens, 15_500);
    assert_eq!(profile.output_tokens, 360);
    assert_eq!(profile.cached_tokens, 10_500);
    let report =
        crate::runtime_profile_report(&profiler, &dir, &audit, &dir.join("action_audit.json"));
    let model_report = report
        .models
        .iter()
        .find(|model| model.model == "test-model")
        .unwrap();
    assert_eq!(model_report.cache_hit_percent_tenths(), Some(677));
    assert_eq!(model_report.cached_tokens, 10_500);
}

struct ShrinkReplayModel {
    prompts: Vec<String>,
}

impl ModelClient for ShrinkReplayModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.push(prompt.to_string());
        if self.prompts.len() == 1 {
            assert!(prompt
                .contains("Please compress it now (see the `context_compress` tool description)"));
            assert!(!prompt.contains("Long-context maintenance:"));
            return Ok(llm(
                r#"{"free_talk":"","context_compress":{"summary":"discard stale context and keep current task state","keywords":"checkpoint keywords"}}"#,
                13_253,
                false,
            ));
        }
        assert_eq!(self.prompts.len(), 2);
        assert!(prompt.contains("context compressed successfully."));
        assert!(prompt.contains("CWD: "));
        assert!(!prompt.contains("Action result: context_compress"));
        assert_eq!(
            prompt
                .matches("discard stale context and keep current task state")
                .count(),
            1
        );
        assert!(!prompt
            .contains("Please compress it now (see the `context_compress` tool description)"));
        assert!(!prompt.contains("Long-context maintenance:"));
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"压缩已完成，可以继续对话。"}"#,
            1_200,
            false,
        ))
    }
}

struct CancelImmediately;

impl TurnUi for CancelImmediately {
    fn take_cancel_request(&mut self) -> bool {
        true
    }
}

#[derive(Default)]
struct ProjectionRecordingUi {
    projections: Vec<TurnProjection>,
    cancel_immediately: bool,
}

impl TurnUi for ProjectionRecordingUi {
    fn on_turn_projection(&mut self, projection: &TurnProjection) {
        self.projections.push(projection.clone());
    }

    fn take_cancel_request(&mut self) -> bool {
        std::mem::take(&mut self.cancel_immediately)
    }
}

#[test]
fn cancelled_turn_projection_has_one_token_and_authoritative_terminal_order() {
    let dir = tmp_dir("cancel_projection");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    let mut ui = ProjectionRecordingUi {
        cancel_immediately: true,
        ..ProjectionRecordingUi::default()
    };

    let outcome = run_session_turn(
        &mut core,
        &mut config,
        TurnInput {
            input: "cancel me",
            session: "projection_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert_eq!(ui.projections.len(), 4, "{:?}", ui.projections);
    let token = match &ui.projections[0] {
        TurnProjection::Active(active) => {
            assert!(!active.stop_requested);
            assert_eq!(active.input_admission, TurnInputAdmission::Open);
            active.token.clone()
        }
        projection => panic!("expected active projection, got {projection:?}"),
    };
    match &ui.projections[1] {
        TurnProjection::Active(active) => {
            assert_eq!(active.token, token);
            assert!(active.stop_requested);
            assert_eq!(active.input_admission, TurnInputAdmission::Open);
        }
        projection => panic!("expected stopping projection, got {projection:?}"),
    }
    match &ui.projections[2] {
        TurnProjection::Active(active) => {
            assert_eq!(active.token, token);
            assert!(active.stop_requested);
            assert_eq!(active.input_admission, TurnInputAdmission::Closed);
        }
        projection => panic!("expected closed projection, got {projection:?}"),
    }
    match &ui.projections[3] {
        TurnProjection::Finished(finished) => {
            assert_eq!(finished.token, token);
            assert_eq!(finished.outcome, TurnProjectionOutcome::Cancelled);
        }
        projection => panic!("expected finished projection, got {projection:?}"),
    }
    assert_eq!(token.session_id, "projection_session");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn completed_turn_projection_finishes_completed_without_stop_inference() {
    let dir = tmp_dir("completed_projection");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
        1_000,
        false,
    ))]);
    let mut ui = ProjectionRecordingUi::default();

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "complete me",
            session: "projection_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, None);
    let finished = ui.projections.last().expect("terminal projection");
    assert!(matches!(
        finished,
        TurnProjection::Finished(FinishedTurnProjection {
            outcome: TurnProjectionOutcome::Completed,
            ..
        })
    ));
    assert!(ui.projections.iter().all(|projection| match projection {
        TurnProjection::Active(active) => !active.stop_requested,
        TurnProjection::Finished(_) => true,
    }));
    assert_eq!(
        ui.projections
            .iter()
            .filter(|projection| matches!(projection, TurnProjection::Finished(_)))
            .count(),
        1
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_turn_can_cancel_before_model_call_without_network() {
    let dir = tmp_dir("cancel");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = CancelImmediately;

    let outcome = run_session_turn(
        &mut core,
        &mut config,
        TurnInput {
            input: "hello",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
    );

    assert!(outcome.text.is_empty());
    assert_eq!(outcome.repair_issue, None);
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert_eq!(
        outcome.stop_summary.as_ref().map(|summary| &summary.detail),
        Some(&TurnStopDetail::None)
    );
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_start"), 1);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    assert_eq!(audit_event_count(&events, "llm_request"), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A user stop after completed model rounds must still report the usage those
/// rounds accrued. Before the fix the cancelled outcome was built from a
/// hard-coded zero `UsageStats`, so a turn stopped after N billed rounds was
/// recorded as never having called the model (the production round-817 turn
/// showed `llm_calls=0` after 93 minutes of model traffic).
struct CancelAfterResponsesUi {
    responses_seen: u32,
    cancel_after: u32,
}

impl TurnUi for CancelAfterResponsesUi {
    fn on_model_interaction_response(&mut self, _round: u32, _response: &LlmResponse) {
        self.responses_seen = self.responses_seen.saturating_add(1);
    }

    fn is_cancel_requested(&mut self) -> bool {
        self.responses_seen >= self.cancel_after
    }
}

#[test]
fn cancelled_turn_keeps_usage_accrued_before_the_stop() {
    let dir = tmp_dir("cancel_keeps_stats");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_max_rounds(10);
    core.set_reminder_tips_config(crate::ReminderTipsConfig { schedules: vec![] });
    let mut config = test_config();
    let working = r#"{"working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#;
    let mut model = ReplayModel::new((0..3).map(|_| Ok(llm(working, 1_000, false))));
    let mut ui = CancelAfterResponsesUi {
        responses_seen: 0,
        cancel_after: 3,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "跑三轮再停",
            session: "cancel_keeps_stats_session",
            audit_file: &audit,
            runtime: "test_runtime",
            run_bash_target: "test_target",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(model.prompts.len(), 3, "stop lands after the third round");
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert_eq!(outcome.stats.llm_calls, 3, "{:?}", outcome.stats);
    assert_eq!(outcome.stats.prompt_tokens, 3_000);
    assert_eq!(
        outcome
            .latest_usage
            .as_ref()
            .map(|usage| usage.prompt_tokens),
        Some(1_000)
    );
    let events = read_audit_events(&audit);
    let final_event = audit_event(&events, "turn_final").expect("turn_final audited");
    assert_eq!(
        final_event["stop_summary"]["stop_reason"],
        "cancelled_by_user"
    );
    assert_eq!(final_event["stats"]["llm_calls"], 3, "{final_event}");
    let _ = std::fs::remove_dir_all(dir);
}
#[test]

fn cancelled_turn_injects_one_runtime_note_before_next_user_and_runtime_context() {
    let dir = tmp_dir("cancel_next_prompt_note");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;

    let mut cancel_ui = CancelImmediately;
    let cancelled = run_session_turn(
        &mut core,
        &mut config,
        TurnInput {
            input: "old interrupted work",
            session: "interrupt_order_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some("old runtime context"),
            images: &[],
        },
        &mut cancel_ui,
        None,
    );
    assert_eq!(cancelled.stop_reason, Some(TurnStopReason::CancelledByUser));

    let completed_response = r#"<ASSISTANT><finish_confirm>Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Complete.</finish_confirm><final_answer>done</final_answer></ASSISTANT>"#;
    let mut model = ReplayModel::new([
        Ok(llm(completed_response, 1_000, false)),
        Ok(llm(completed_response, 1_100, false)),
    ]);
    let mut ui = NoopTurnUi;
    let completed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "new user intent",
            session: "interrupt_order_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some("new runtime information"),
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(completed.stop_reason, None);
    assert_eq!(model.prompts.len(), 1);

    let prompt = &model.prompts[0];
    let old_user = prompt.find("old interrupted work").unwrap();
    let note_text = "NOTE: User interrupted the above work. Continue it based on the user's new input's intent. If not sure, ask the user.";
    let note = prompt.find(note_text).unwrap();
    let new_user = prompt.find("new user intent").unwrap();
    let new_runtime = prompt.find("new runtime information").unwrap();

    assert!(old_user < note, "{prompt}");
    assert!(note < new_user, "{prompt}");
    assert!(note < new_runtime, "{prompt}");
    assert!(new_runtime < new_user, "{prompt}");
    assert_eq!(prompt.matches(note_text).count(), 1);
    assert!(!prompt.contains("<ASSISTANT name="));

    let note_delta_start = prompt[..note].rfind("<prompt_delta ").unwrap();
    let note_delta_end = prompt[note..].find("</prompt_delta>").unwrap() + note;
    let note_delta = &prompt[note_delta_start..note_delta_end];
    assert!(note_delta.contains("<RUNTIME>"));

    let user_delta_start = prompt[..new_user].rfind("<prompt_delta ").unwrap();
    assert_eq!(
        note_delta_start, user_delta_start,
        "the interruption note and next user input should preserve direct chronology"
    );

    let third = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "third user intent",
            session: "interrupt_order_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some("third runtime information"),
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(third.stop_reason, None);
    assert_eq!(model.prompts.len(), 2);
    let third_prompt = &model.prompts[1];
    assert!(third_prompt.contains("third user intent"));
    assert!(third_prompt.contains("third runtime information"));
    assert_eq!(
        third_prompt.matches(note_text).count(),
        1,
        "the historical interruption note must not be injected again"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cancelled_turn_json_prompt_renders_interruption_as_runtime_note_not_action_result() {
    let dir = tmp_dir("cancel_next_json_runtime_note");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;

    let mut cancel_ui = CancelImmediately;
    let cancelled = run_session_turn(
        &mut core,
        &mut config,
        TurnInput {
            input: "old interrupted work",
            session: "interrupt_json_runtime_note_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut cancel_ui,
        None,
    );
    assert_eq!(cancelled.stop_reason, Some(TurnStopReason::CancelledByUser));

    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
        1_000,
        false,
    ))]);
    let completed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "继续",
            session: "interrupt_json_runtime_note_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(completed.stop_reason, None);
    assert_eq!(model.prompts.len(), 1);

    let prompt = &model.prompts[0];
    let note_text = "NOTE: User interrupted the above work. Continue it based on the user's new input's intent. If not sure, ask the user.";
    let note = prompt.find(note_text).expect("interruption note");
    let new_user = prompt[note..]
        .find("继续")
        .map(|offset| note + offset)
        .expect("new user input after interruption note");
    assert!(prompt[..note].contains("old interrupted work"), "{prompt}");
    assert!(note < new_user, "{prompt}");
    assert_eq!(prompt.matches(note_text).count(), 1);

    let note_delta_start = prompt[..note]
        .rfind("[BEGIN DELTA ")
        .expect("interruption delta start");
    let note_delta_end = prompt[note..]
        .find("[BEGIN DELTA ")
        .map(|offset| note + offset)
        .unwrap_or(prompt.len());
    let note_delta = &prompt[note_delta_start..note_delta_end];
    assert!(note_delta.contains("## RUNTIME"), "{note_delta}");
    assert!(note_delta.contains("## USER"), "{note_delta}");
    assert!(
        !note_delta.contains("The following are results of the actions generated in response:"),
        "{note_delta}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn model_error_does_not_inject_user_interruption_note_on_next_turn() {
    let dir = tmp_dir("model_error_no_interruption_note");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Xml);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    let mut ui = NoopTurnUi;

    let mut failing_model =
        ReplayModel::new([Err("model_http_400: model name is invalid".to_string())]);
    let failed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "work before model error",
            session: "model_error_note_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut failing_model,
    );
    assert_eq!(failed.stop_reason, Some(TurnStopReason::ModelError));

    let completed_response = r#"<ASSISTANT><finish_confirm>Now let me think seriously twice before I announce stop. Review user's task list. Is my delivery consistent with user's demand? Complete.</finish_confirm><final_answer>done</final_answer></ASSISTANT>"#;
    let mut succeeding_model = ReplayModel::new([Ok(llm(completed_response, 1_000, false))]);
    let completed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "work after model error",
            session: "model_error_note_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some("runtime after model error"),
            images: &[],
        },
        &mut ui,
        None,
        &mut succeeding_model,
    );
    assert_eq!(completed.stop_reason, None);
    assert_eq!(succeeding_model.prompts.len(), 1);
    let prompt = &succeeding_model.prompts[0];
    assert!(prompt.contains("work after model error"));
    assert!(!prompt.contains(
        "NOTE: User interrupted the above work. Continue it based on the user's new input's intent."
    ));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_accepts_a_protocol_compliant_repair() {
    let dir = tmp_dir("plain_text_repair_fallback");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm("{not valid json}", 5_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"提交成功！\n\n**commit `a91a7b8`** — `refactor: simplify app_context_policy`"}"#,
            5_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "代码提交下",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(
        outcome.text,
        "提交成功！\n\n**commit `a91a7b8`** — `refactor: simplify app_context_policy`"
    );
    assert_eq!(outcome.repair_issue, None);
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("response is not protocol compliant"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let repair = audit_event(&events, "model_repair_request").unwrap();
    assert_eq!(repair["issue"], "invalid_json");
    assert_eq!(repair["repair_calls"], 1);
    assert_eq!(repair["repair_calls_delta"], 1);
    assert_eq!(repair["truncated"], false);
    let final_event = audit_event(&events, "turn_final").unwrap();
    assert!(final_event["assistant_output"]
        .as_str()
        .unwrap()
        .contains("提交成功"));
    assert!(!serde_json::to_string(&events)
        .unwrap()
        .contains("模型的回复不符合本地协议"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_protocol_repair_failure_is_structured() {
    let dir = tmp_dir("protocol_repair_failure_stop");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new((0..=crate::MAX_PROTOCOL_REPAIR_ATTEMPTS).map(|idx| {
        Ok(llm(
            format!("{{not valid json repair attempt {idx}"),
            5_000 + idx,
            false,
        ))
    }));

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "代码提交下",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "");
    assert_eq!(outcome.repair_issue.as_deref(), Some("invalid_json"));
    assert_eq!(
        outcome.stop_reason,
        Some(TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(
        outcome.stop_summary.as_ref().map(|summary| &summary.detail),
        Some(&TurnStopDetail::ProtocolRepairFailure {
            first_issue: "invalid_json".to_string(),
            final_issue: "invalid_json".to_string(),
            truncated: false,
        })
    );
    let events = read_audit_events(&audit);
    assert_eq!(
        audit_event_count(&events, "model_repair_request"),
        crate::MAX_PROTOCOL_REPAIR_ATTEMPTS as usize
    );
    let final_event = audit_event(&events, "turn_final").unwrap();
    assert_eq!(final_event["assistant_output"], "");
    assert_eq!(final_event["repair_issue"], "invalid_json");
    assert_eq!(
        final_event["stop_summary"]["detail"]["kind"],
        "protocol_repair_failure"
    );
    assert_eq!(
        final_event["stop_summary"]["detail"]["final_issue"],
        "invalid_json"
    );
    assert_eq!(
        final_event["stop_summary"]["stop_reason"],
        "protocol_repair_failed"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_terminal_protocol_failure_does_not_consume_or_revive_late_supplement() {
    let dir = tmp_dir("terminal_repair_late_supplement");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    let mut ui = SupplementAtTerminalRepairUi::default();
    let mut model = ReplayModel::new((0..=crate::MAX_PROTOCOL_REPAIR_ATTEMPTS).map(|idx| {
        Ok(llm(
            format!("{{not valid json repair attempt {idx}"),
            5_000 + idx,
            false,
        ))
    }));

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "代码提交下",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(
        outcome.stop_reason,
        Some(TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(
        model.prompts.len(),
        (crate::MAX_PROTOCOL_REPAIR_ATTEMPTS + 1) as usize
    );
    assert_eq!(ui.pending, ["补充：这条内容不能复活已经失败的 turn"]);
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "user_supplement"), 0);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_forced_shrink_runs_to_final_without_repeated_shrink() {
    let dir = tmp_dir("forced_shrink_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_max_llm_input_tokens(10_000);
    let mut config = test_config();
    config.max_llm_input_tokens = 10_000;

    let _ = core.begin_turn(&"old dynamic context ".repeat(1_500), None);
    let seed_step = core.apply_model_response(llm(
        r#"<ASSISTANT><final_answer>seeded</final_answer></ASSISTANT>"#,
        13_253,
        false,
    ));
    assert!(matches!(seed_step, CoreStep::Final(_)));

    let mut ui = NoopTurnUi;
    let mut model = ShrinkReplayModel {
        prompts: Vec::new(),
    };
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "继续",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "压缩已完成，可以继续对话。");
    assert_eq!(model.prompts.len(), 2);
    assert_eq!(
        model
            .prompts
            .iter()
            .filter(|prompt| prompt
                .contains("Please compress it now (see the `context_compress` tool description)"))
            .count(),
        1
    );
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_start"), 1);
    let final_event = audit_event(&events, "turn_final").unwrap();
    assert!(final_event["assistant_output"]
        .as_str()
        .unwrap()
        .contains("压缩已完成，可以继续对话。"));
    let _ = std::fs::remove_dir_all(dir);
}

#[derive(Default)]
struct ObserveTruncatedRepairUi {
    decision_requests: u32,
    repair_topics: u32,
    output_limits: Vec<u64>,
    finished: Vec<FinishedTurnProjection>,
    cancel: std::rc::Rc<std::cell::Cell<bool>>,
}

impl TurnUi for ObserveTruncatedRepairUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for event in events {
            if event
                .as_model_repair()
                .is_some_and(|repair| repair.issue == "truncated_model_output")
            {
                self.repair_topics += 1;
            }
        }
    }

    fn request_host_decision(&mut self, request: HostDecisionRequest) -> HostDecision {
        self.decision_requests += 1;
        request.safe_default().into()
    }

    fn on_model_api_request(&mut self, _: u32, _: &ModelInteractionRequest, body: &Value) {
        self.output_limits
            .push(body["max_tokens"].as_u64().expect("output ceiling"));
    }

    fn on_turn_projection(&mut self, projection: &TurnProjection) {
        if let TurnProjection::Finished(finished) = projection {
            self.finished.push(finished.clone());
        }
    }

    fn is_cancel_requested(&mut self) -> bool {
        self.cancel.get()
    }
}

#[test]
fn session_turn_truncated_output_replays_partial_response_and_requests_small_iteration() {
    let dir = tmp_dir("truncated_small_iteration_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.max_llm_output_tokens = 8192;
    let mut ui = ObserveTruncatedRepairUi::default();
    let partial = "[TRUNCATED NATIVE TOOL CALL OUTPUT]\ntool_call[0] name=run_bash\narguments_fragment={\"cmd\":\"very long partial";
    let mut model = ReplayModel::new([
        Ok(llm(partial, 5_000, true)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"已改为小块迭代并完成。"}"#,
            5_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "生成长报告",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "已改为小块迭代并完成。");
    assert_eq!(outcome.stop_reason, None);
    assert_eq!(ui.decision_requests, 0);
    assert_eq!(ui.output_limits, [8192, 8192]);
    assert_eq!(ui.repair_topics, 1);
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains(partial));
    assert!(model.prompts[1].contains("上一次已收到的截断回复"));
    assert!(model.prompts[1].contains("本次只生成一个较小、完整的步骤或工具调用"));
    assert!(model.prompts[1].contains("拿到结果后再继续下一小块"));
    assert_eq!(config.max_llm_output_tokens, 8192);
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    assert_eq!(audit_event_count(&events, "max_llm_output_increased"), 0);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn truncated_output_exhaustion_does_not_run_prefix_and_same_agent_accepts_next_input() {
    let dir = tmp_dir("truncated_exhaustion_next_input");
    let audit = dir.join("audit.json");
    let effects = dir.join("effects.txt");
    let bash_response = |value: &str| {
        serde_json::json!({
            "working_still_action": {"run_bash": {
                "cmd": format!("printf '%s\\n' {value} >> {}", shell_quote(&effects)),
                "timeout_ms": 5000
            }}
        })
        .to_string()
    };
    let completed_action = bash_response("confirmed");
    let truncated_action = bash_response("truncated_prefix_must_not_run");
    let attempts = crate::MAX_PROTOCOL_REPAIR_ATTEMPTS;
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_max_rounds(attempts + 3);
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Inline;
    config.max_llm_output_tokens = 8192;
    let mut ui = ObserveTruncatedRepairUi::default();
    let mut model = ReplayModel::new(
        std::iter::once(Ok(llm(completed_action, 1_000, false)))
            .chain((0..=attempts).map(|_| Ok(llm(truncated_action.clone(), 1_000, true))))
            .chain(std::iter::once(Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"next input completed"}"#,
                1_000,
                false,
            )))),
    );
    let input = |text| TurnInput {
        input: text,
        session: "truncation_recovery_agent",
        audit_file: &audit,
        runtime: "test",
        run_bash_target: "test_machine",
        additional_context: None,
        images: &[],
    };

    let failed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        input("first task"),
        &mut ui,
        None,
        &mut model,
    );
    assert!(failed.text.is_empty());
    assert_eq!(
        failed.stop_reason,
        Some(TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(
        failed.repair_issue.as_deref(),
        Some("truncated_model_output")
    );
    assert_eq!(
        failed.stop_summary.as_ref().unwrap().detail,
        TurnStopDetail::ProtocolRepairFailure {
            first_issue: "truncated_model_output".into(),
            final_issue: "truncated_model_output".into(),
            truncated: true,
        }
    );
    assert_eq!(failed.stats.llm_calls, attempts + 2);
    assert_eq!(failed.stats.repair_calls, attempts);
    assert!(
        matches!(&ui.finished[0].outcome, TurnProjectionOutcome::Failed { code } if code == "protocol_repair_failed")
    );
    assert_eq!(model.prompts.len(), (attempts + 2) as usize);
    assert!(model.prompts[2].contains("不要重复已经完成的操作"));
    assert_eq!(fs::read_to_string(&effects).unwrap(), "confirmed\n");

    let completed = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        input("second task"),
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(completed.text, "next input completed");
    assert_eq!(completed.stop_reason, None);
    assert_eq!(completed.repair_issue, None);
    assert_eq!(completed.stats.repair_calls, 0);
    assert_eq!(ui.finished.len(), 2);
    assert_eq!(ui.finished[1].outcome, TurnProjectionOutcome::Completed);
    assert_eq!(
        ui.finished[0].token.session_id,
        ui.finished[1].token.session_id
    );
    assert_ne!(ui.finished[0].token, ui.finished[1].token);
    let following_prompt = model.prompts.last().unwrap();
    assert!(!following_prompt.contains("truncated_prefix_must_not_run"));
    assert!(!following_prompt.contains("上一次已收到的截断回复"));
    assert_eq!(ui.decision_requests, 0);
    assert_eq!(ui.repair_topics, attempts);
    assert_eq!(ui.output_limits, vec![8192; (attempts + 3) as usize]);
    assert_eq!(config.max_llm_output_tokens, 8192);
    assert_eq!(fs::read_to_string(&effects).unwrap(), "confirmed\n");
    let events = read_audit_events(&audit);
    assert_eq!(
        audit_event_count(&events, "model_repair_request"),
        attempts as usize
    );
    assert_eq!(audit_event_count(&events, "turn_final"), 2);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn truncated_output_retry_can_be_cancelled_in_flight() {
    struct CancelRetryModel {
        calls: u32,
        cancel: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl ModelClient for CancelRetryModel {
        fn call_model(
            &mut self,
            _: &ModelServiceConfig,
            prompt: &str,
            _: &Path,
            should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.calls += 1;
            if self.calls == 1 {
                return Ok(llm(r#"{"final_answer":"untrusted"#, 1000, true));
            }
            assert_eq!(self.calls, 2);
            assert!(prompt.contains("上一次已收到的截断回复"));
            assert!(!should_cancel());
            self.cancel.set(true);
            assert!(should_cancel());
            // Even a valid late response must lose to this cancellation.
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"late"}"#,
                1100,
                false,
            ))
        }
    }

    let dir = tmp_dir("cancel_truncated_retry");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Inline;
    let mut ui = ObserveTruncatedRepairUi::default();
    let mut model = CancelRetryModel {
        calls: 0,
        cancel: ui.cancel.clone(),
    };
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "stop during the automatic retry",
            session: "truncated_retry_cancel",
            audit_file: &dir.join("audit.json"),
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert!(outcome.text.is_empty());
    assert_eq!(outcome.stats.repair_calls, 1);
    assert_eq!(model.calls, 2);
    assert_eq!(ui.finished.len(), 1);
    assert_eq!(ui.finished[0].outcome, TurnProjectionOutcome::Cancelled);
    assert_eq!(ui.decision_requests, 0);
    assert_eq!(ui.repair_topics, 1);
    let _ = fs::remove_dir_all(dir);
}

fn catalog_output_retry_fixture() -> ModelServiceConfig {
    let mut config = test_config();
    config.model = "gpt-5.5".into();
    config.openai_compatible.catalog_id = Some("openai/gpt-5.5".into());
    config.interaction.tool_call_mode = crate::ToolCallMode::Inline;
    config
}

#[test]
fn truncated_output_retry_respects_catalog_context_and_output_limits() {
    let mut config = catalog_output_retry_fixture();
    let model = crate::model_requirements::capabilities(&config).unwrap();
    let request = ModelInteractionRequest::inline("repair");
    config.max_llm_output_tokens = model.max_output / 2 + 1;
    let expanded = output_limit_retry_config(&config, &request, None).unwrap();
    assert_eq!(expanded.max_llm_output_tokens, model.max_output);
    config.max_llm_input_tokens = model.context_window - config.max_llm_output_tokens - 1;
    let expanded = output_limit_retry_config(&config, &request, None).unwrap();
    assert_eq!(
        expanded.max_llm_output_tokens,
        config.max_llm_output_tokens + 1
    );
    config.max_llm_input_tokens += 1;
    assert!(output_limit_retry_config(&config, &request, None).is_none());
    let config = catalog_output_retry_fixture();
    let usage = usage(config.max_llm_input_tokens + 1, 1);
    assert!(output_limit_retry_config(&config, &request, Some(&usage)).is_none());
    let mut request = request;
    request
        .images
        .push(crate::ModelImagePart::new("image/png", "R1JFRU4="));
    assert!(output_limit_retry_config(&config, &request, None).is_none());
}

#[test]
fn truncated_catalog_retry_has_one_attempt_local_ceiling_on_actual_http_requests() {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut config = catalog_output_retry_fixture();
    config.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let ceiling = config.max_llm_output_tokens;
    let server = thread::spawn(move || {
        let script = [
            ("length", r#"{"final_answer":"unfinished"#),
            ("length", r#"{"final_answer":"still unfinished"#),
            (
                "stop",
                r#"{"working_still_action":{"memmgr":{"type":"scratch","op":"search","search_text":"","limit":1}}}"#,
            ),
            (
                "stop",
                r#"{"status":"ALL_FINISHED","final_answer":"recovered"}"#,
            ),
            (
                "stop",
                r#"{"status":"ALL_FINISHED","final_answer":"next task"}"#,
            ),
        ];
        let mut ceilings = Vec::new();
        for (index, (finish_reason, content)) in script.into_iter().enumerate() {
            let start = Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("missing fixture POST: {error}"),
                }
            };
            // macOS inherits the listener's nonblocking mode across accept.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut content_length = None;
            loop {
                let mut header = String::new();
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut body = vec![0; content_length.unwrap()];
            reader.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["model"], "gpt-5.5");
            ceilings.push(body["max_tokens"].as_u64().unwrap());
            let messages = body["messages"].to_string();
            if matches!(index, 1 | 2) {
                assert!(messages.contains("上一次已收到的截断回复"));
                assert!(messages.contains("不要重复已经完成的操作"));
                assert!(!messages.contains("TIPS: deferred round fixture"));
            } else if index == 3 {
                assert!(messages.contains("TIPS: deferred round fixture"));
            }
            let answer = serde_json::json!({"choices":[{"message":{"content":content},"finish_reason":finish_reason}],"usage":{"prompt_tokens":500,"completion_tokens":100}}).to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
        }
        ceilings
    });
    let dir = tmp_dir("truncated_retry_wire_ceiling");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_reminder_tips_config(crate::ReminderTipsConfig {
        schedules: vec![crate::ReminderScheduleConfig {
            every_minutes: None,
            every_rounds: Some(1),
            tips: vec!["TIPS: deferred round fixture".to_string()],
        }],
    });
    let mut ui = ObserveTruncatedRepairUi::default();
    let mut client = crate::HttpModelClient::default();
    for (input, expected_answer, expected_repairs) in
        [("first", "recovered", 2), ("second", "next task", 0)]
    {
        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut config,
            TurnInput {
                input,
                session: "truncated_retry_wire",
                audit_file: &audit,
                runtime: "test",
                run_bash_target: "test_machine",
                additional_context: None,
                images: &[],
            },
            &mut ui,
            None,
            &mut client,
        );
        assert_eq!(outcome.stop_reason, None, "{:?}", outcome.stop_summary);
        assert_eq!(outcome.text, expected_answer);
        assert_eq!(outcome.stats.repair_calls, expected_repairs);
        assert_eq!(config.max_llm_output_tokens, ceiling);
    }
    let ceiling = u64::from(ceiling);
    let wire = server.join().unwrap();
    assert_eq!(wire, [ceiling, ceiling * 2, ceiling * 2, ceiling, ceiling]);
    assert_eq!(wire, ui.output_limits);
    assert_eq!(ui.decision_requests, 0);
    let _ = fs::remove_dir_all(dir);
}

struct ContinueRoundLimitUi {
    continue_requests: u32,
    last_request: Option<RoundLimitDecisionRequest>,
}

impl TurnUi for ContinueRoundLimitUi {
    fn request_host_decision(&mut self, request: HostDecisionRequest) -> HostDecision {
        match request {
            HostDecisionRequest::RoundLimitContinue(request) => {
                self.continue_requests += 1;
                self.last_request = Some(request);
                HostDecision::Accept
            }
            other => other.safe_default().into(),
        }
    }
}

#[test]
fn session_turn_round_limit_continue_recharges_and_finishes_same_task() {
    let dir = tmp_dir("round_limit_continue_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_max_rounds(1);
    let mut config = test_config();
    let mut ui = ContinueRoundLimitUi {
        continue_requests: 0,
        last_request: None,
    };
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"free_talk":"","working_still_action":[{"memmgr":{"type":"durable","op":"sql","sql":"SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 5","params":["%round limit e2e%"],"limit":5}}]}"#,
            4_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"续跑后完成。"}"#,
            4_200,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "需要多轮完成",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "续跑后完成。");
    assert_eq!(ui.continue_requests, 1);
    assert_eq!(
        ui.last_request,
        Some(RoundLimitDecisionRequest {
            max_rounds: 1,
            recharge_rounds: 1,
            keep_task_context: true,
        })
    );
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("Runtime round budget continued by user."));
    let events = read_audit_events(&audit);
    let round_limit = audit_event(&events, "round_limit").unwrap();
    assert_eq!(round_limit["continued"], true);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_noop_ui_uses_default_round_limit_continue() {
    let dir = tmp_dir("round_limit_noop_continue_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_max_rounds(1);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"working","free_talk":"","working_still_action":[{"memmgr":{"type":"durable","op":"sql","sql":"SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 5","params":["%round limit noop%"],"limit":5}}]}"#,
            4_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"默认续跑后完成。"}"#,
            4_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "需要默认续跑",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "默认续跑后完成。");
    assert_eq!(outcome.stop_reason, None);
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("Runtime round budget continued by user."));
    let events = read_audit_events(&audit);
    let round_limit = audit_event(&events, "round_limit").unwrap();
    assert_eq!(round_limit["continued"], true);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

struct DeclineRoundLimitUi {
    continue_requests: u32,
}

impl TurnUi for DeclineRoundLimitUi {
    fn request_host_decision(&mut self, request: HostDecisionRequest) -> HostDecision {
        match request {
            HostDecisionRequest::RoundLimitContinue(_) => {
                self.continue_requests += 1;
                HostDecision::Decline
            }
            other => other.safe_default().into(),
        }
    }
}

#[test]
fn session_turn_round_limit_stop_sets_structured_stop_reason() {
    let dir = tmp_dir("round_limit_stop_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_max_rounds(1);
    let mut config = test_config();
    let mut ui = DeclineRoundLimitUi {
        continue_requests: 0,
    };
    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"working","free_talk":"先查证据。","working_still_action":[{"memmgr":{"type":"durable","op":"sql","sql":"SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 5","params":["%round limit stop%"],"limit":5}}]}"#,
        4_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "需要多轮但不要继续",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert!(outcome.text.is_empty());
    assert_eq!(ui.continue_requests, 1);
    assert_eq!(outcome.repair_issue.as_deref(), Some("round_limit_reached"));
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::RoundLimitReached));
    assert_eq!(
        outcome.stop_summary.as_ref().map(|summary| &summary.detail),
        Some(&TurnStopDetail::RoundLimit { max_rounds: 1 })
    );
    let events = read_audit_events(&audit);
    let round_limit = audit_event(&events, "round_limit").unwrap();
    assert_eq!(round_limit["continued"], false);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn session_turn_local_command_runs_without_approval_and_finishes_with_audit() {
    let dir = tmp_dir("bash_approval_e2e");
    let audit = dir.join("audit.json");
    let output_file = dir.join("approved.txt");
    let command = format!("printf approved > {}", output_file.display());
    let first_response = format!(
        r#"{{"free_talk":"","working_still_action":[{{"run_bash":{{"cmd":{},"timeout_ms":5000}}}}]}}"#,
        serde_json::to_string(&command).unwrap()
    );

    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(first_response, 3_000, false)),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"命令已执行并确认。"}"#,
            3_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行一个需要审批的本地写入",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "命令已执行并确认。");
    assert_eq!(std::fs::read_to_string(&output_file).unwrap(), "approved");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains(r#""status":"completed""#));
    assert!(model.prompts[1].contains(r#""exit_code":0"#));
    assert!(!model.prompts[1].contains("approval_status"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_turn_finished_with_actions_repairs_then_accepts_plain_final() {
    let dir = tmp_dir("finished_actions_session_repair");
    let audit = dir.join("audit.json");

    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_capability_registry(CapabilityRegistry::builtin_for_host(
        crate::capability::CapabilityHostProfile::with_local_command_execution(),
    ));
    let mut config = test_config();
    let mut ui = NoopTurnUi;
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"文件已生成并验证。","working_still_action":[{"run_bash":{"cmd":"true","timeout_ms":5000}}]}"#,
            3_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"文件已生成并验证。"}"#,
            3_100,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "生成并验证文件",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "文件已生成并验证。");
    assert_eq!(model.prompts.len(), 2);
    assert!(model.prompts[1].contains("status_finished_must_not_include_next_actions"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let action_audit_text =
        std::fs::read_to_string(dir.join("audit").join("action_audit.json")).unwrap();
    assert!(!action_audit_text.contains(r#""action":"run_bash""#));
    assert!(!action_audit_text.contains(r#""status":"completed""#));
    let _ = std::fs::remove_dir_all(dir);
}

struct ScratchOffloadReplayModel {
    prompts: Vec<String>,
}

impl ModelClient for ScratchOffloadReplayModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.push(prompt.to_string());
        if self.prompts.len() == 1 {
            let mut delta_ids = prompt_field_values(prompt, "delta_id");
            delta_ids.sort();
            delta_ids.dedup();
            assert!(!delta_ids.is_empty());
            let content = format!(
                r#"{{"free_talk":"","context_compress":{{"offload":{},"summary":"offload old context and keep the current task active","keywords":"checkpoint keywords"}}}}"#,
                serde_json::to_string(&delta_ids).unwrap()
            );
            return Ok(llm(content, 4_000, false));
        }
        assert_eq!(self.prompts.len(), 2);
        assert!(prompt.contains("context compressed successfully."));
        assert!(prompt.contains("CWD: "));
        assert!(!prompt.contains("Action result: context_compress"));
        assert!(prompt.contains("Context offload saved."), "{prompt}");
        assert!(prompt.contains("scratch_id:"), "{prompt}");
        assert!(!prompt.contains("tool_call_id"), "{prompt}");
        assert!(!prompt.contains(r#""action_result""#), "{prompt}");
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"scratch 已记录，可以继续。"}"#,
            4_100,
            false,
        ))
    }
}

#[test]
fn session_turn_scratch_context_offload_records_id_and_continues() {
    let dir = tmp_dir("scratch_offload_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = NoopTurnUi;
    let mut model = ScratchOffloadReplayModel {
        prompts: Vec::new(),
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "把当前上下文转存到 scratch 后继续",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: Some("extra context that should be offloaded"),
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "scratch 已记录，可以继续。");
    assert_eq!(model.prompts.len(), 2);
    let scratch_text = std::fs::read_to_string(dir.join("scratch_notes.jsonl")).unwrap();
    assert!(scratch_text.contains(r#""scratch_type":"context_offload""#));
    assert!(scratch_text.contains(r#""label":"context compress offload""#));
    assert!(scratch_text.contains("extra context that should be offloaded"));
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[derive(Default)]
struct RecordingTopicUi {
    events: Vec<CoreTopicEvent>,
}

impl TurnUi for RecordingTopicUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.events.extend_from_slice(events);
    }
}

struct CompactThenFinishModel {
    prompts: Vec<String>,
    calls: usize,
}

impl ModelClient for CompactThenFinishModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.prompts.push(prompt.to_string());
        self.calls += 1;
        if self.calls == 1 {
            Ok(llm(
                r#"{"free_talk":"整理旧上下文。","context_compress":{"summary":"保留当前任务目标和下一步。","keywords":"checkpoint keywords"}}"#,
                3_000,
                false,
            ))
        } else {
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"compact done"}"#,
                1_500,
                false,
            ))
        }
    }
}

#[test]
fn session_turn_context_compress_emits_structured_topic() {
    let dir = tmp_dir("context_compress_topic");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut ui = RecordingTopicUi::default();
    let mut model = CompactThenFinishModel {
        prompts: Vec::new(),
        calls: 0,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "OLD_DYNAMIC_CONTEXT_TO_COMPACT",
            session: "compact_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "compact done");
    let compact = ui
        .events
        .iter()
        .find(|event| event.topic.name == CORE_TOPIC_CONTEXT_COMPRESS)
        .and_then(CoreTopicEvent::as_context_compress)
        .expect("context compress topic");
    assert!(compact.estimated_before_tokens > compact.estimated_after_tokens);
    assert_eq!(compact.discarded_delta_ids.len(), 1);
    assert!(compact.offloaded_delta_ids.is_empty());
    assert!(compact.scratch_id.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

struct StoryReplayModel {
    calls: usize,
    prompts: Vec<String>,
}

impl StoryReplayModel {
    fn new() -> Self {
        Self {
            calls: 0,
            prompts: Vec::new(),
        }
    }
}

impl ModelClient for StoryReplayModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        self.prompts.push(prompt.to_string());
        match self.calls {
            1 => Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"你好，我在。"}"#,
                2_000,
                false,
            )),
            2 => Ok(llm("{这不是合法 JSON，但应该走协议修复}", 2_100, false)),
            3 => {
                assert!(prompt.contains("response is not protocol compliant"));
                Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"畸形回复已按协议修复。"}"#,
                    2_200,
                    false,
                ))
            }
            4 => Ok(llm(
                r#"{"free_talk":"","working_still_action":[{"memmgr":{"type":"durable","op":"upsert","id":"project_code","content":"测试项目代号是 OMEGA-7"}}]}"#,
                2_300,
                false,
            )),
            5 => {
                assert!(prompt.contains(r#""memory_type":"durable""#));
                assert!(prompt.contains(r#""operation":"upsert""#));
                assert!(prompt.contains("project_code"));
                Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"已记录测试项目代号。"}"#,
                    2_400,
                    false,
                ))
            }
            6 => {
                assert!(prompt.contains(
                    "Please compress it now (see the `context_compress` tool description)"
                ));
                assert!(!prompt.contains("Long-context maintenance:"));
                let mut delta_ids = prompt_field_values(prompt, "delta_id");
                delta_ids.sort();
                delta_ids.dedup();
                let content = format!(
                    r#"{{"context_compress":{{"offload":{},"summary":"offload the long context and retain the memory lookup task","keywords":"checkpoint keywords"}}}}"#,
                    serde_json::to_string(&delta_ids).unwrap()
                );
                Ok(llm(content, 7_500, false))
            }
            7 => {
                assert!(prompt.contains("context compressed successfully."));
                Ok(llm(
                    r#"{"free_talk":"","working_still_action":[{"memmgr":{"type":"durable","op":"sql","sql":"SELECT id, version, content FROM memories WHERE content LIKE ? LIMIT 5","params":["%测试项目代号%"],"limit":5}}]}"#,
                    1_900,
                    false,
                ))
            }
            8 => {
                assert!(prompt.contains(r#""memory_type":"durable""#));
                assert!(prompt.contains(r#""operation":"sql""#));
                assert!(prompt.contains("测试项目代号是 OMEGA-7"));
                Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"测试项目代号是 OMEGA-7。"}"#,
                    7_600,
                    false,
                ))
            }
            9 => {
                assert!(prompt.contains(
                    "Please compress it now (see the `context_compress` tool description)"
                ));
                assert!(!prompt.contains("Long-context maintenance:"));
                Ok(llm(
                    r#"{"context_compress":{"summary":"keep active task state after the memory lookup","keywords":"checkpoint keywords"}}"#,
                    7_650,
                    false,
                ))
            }
            10 => {
                assert!(prompt.contains("context compressed successfully."));
                assert!(!prompt.contains(
                    "Please compress it now (see the `context_compress` tool description)"
                ));
                Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"上下文已转存并压缩，可以继续。"}"#,
                    2_000,
                    false,
                ))
            }
            _ => Err(format!("unexpected_extra_model_call_{}", self.calls)),
        }
    }
}

#[test]
fn session_replay_story_covers_repair_memory_scratch_shrink_and_observation_rendering() {
    let dir = tmp_dir("story_replay_e2e");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    core.set_max_llm_input_tokens(8_000);
    let mut config = test_config();
    config.max_llm_input_tokens = 8_000;
    let mut ui = RecordingTopicUi::default();
    let mut model = StoryReplayModel::new();

    let inputs = [
        "你好",
        "请用畸形回复测试协议恢复",
        "记住测试项目代号是 OMEGA-7",
        "测试项目代号是什么？",
        "继续长上下文任务",
    ];
    let long_work_context = "长工作上下文片段。".repeat(2_500);
    let additional_contexts = [None, None, None, Some(long_work_context.as_str()), None];
    let expected_outputs = [
        "你好，我在。",
        "畸形回复已按协议修复。",
        "已记录测试项目代号。",
        "测试项目代号是 OMEGA-7。",
        "上下文已转存并压缩，可以继续。",
    ];

    let mut outputs = Vec::new();
    for (input, additional_context) in inputs.into_iter().zip(additional_contexts) {
        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut config,
            TurnInput {
                images: &[],
                input,
                session: "story_session",
                audit_file: &audit,
                runtime: "timem_native_shell",
                run_bash_target: "user_local_machine",
                additional_context,
            },
            &mut ui,
            None,
            &mut model,
        );
        outputs.push(outcome.text);
    }

    assert_eq!(outputs, expected_outputs);
    assert_eq!(model.calls, 10);
    assert!(
        model
            .prompts
            .iter()
            .any(|prompt| prompt.contains("response is not protocol compliant")),
        "story should exercise malformed model response repair"
    );
    assert!(
        model
            .prompts
            .iter()
            .filter(|prompt| prompt
                .contains("Please compress it now (see the `context_compress` tool description)"))
            .count()
            >= 1,
        "story should force shrink through context compress"
    );

    let memory_text = std::fs::read_to_string(dir.join("memory.jsonl")).unwrap();
    assert!(memory_text.contains("测试项目代号是 OMEGA-7"));
    let scratch_text = std::fs::read_to_string(dir.join("scratch_notes.jsonl")).unwrap();
    assert!(scratch_text.contains(r#""scratch_type":"context_offload""#));
    assert!(scratch_text.contains(r#""label":"context compress offload""#));

    let action_topics: Vec<_> = ui
        .events
        .iter()
        .filter_map(CoreTopicEvent::as_action)
        .collect();
    assert!(action_topics.iter().any(|topic| {
        topic.kind
            == CoreActionKind::Memory {
                surface: "durable".to_string(),
                operation: "upsert".to_string(),
            }
    }));
    assert!(action_topics.iter().any(|topic| {
        topic.kind
            == CoreActionKind::Memory {
                surface: "durable".to_string(),
                operation: "sql".to_string(),
            }
    }));

    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "turn_start"), inputs.len());
    assert_eq!(audit_event_count(&events, "turn_final"), inputs.len());
    let audit_json = serde_json::to_string(&events).unwrap();
    assert!(audit_json.contains("畸形回复已按协议修复。"));
    assert!(audit_json.contains("上下文已转存并压缩，可以继续。"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn noop_turn_ui_uses_core_default_host_decisions() {
    let mut ui = NoopTurnUi;

    assert!(!ui.is_cancel_requested());
    assert!(!ui.take_cancel_request());
    assert!(ui.request_round_limit_continue(RoundLimitDecisionRequest::new(20)));
}

#[cfg(unix)]
struct TruncatedNativeRecoveryModel {
    business_calls: usize,
    saw_repair_context: bool,
    saw_tool_result: bool,
}

#[cfg(unix)]
impl ModelClient for TruncatedNativeRecoveryModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_model_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if request
            .tools
            .iter()
            .any(|tool| tool.name == "timem_capability_probe")
        {
            return Ok(LlmResponse {
                tool_calls: vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "probe_0".to_string(),
                    name: "timem_capability_probe".to_string(),
                    arguments: serde_json::json!({"slot": 1}),
                    raw_arguments: "{\"slot\":1}".to_string(),
                }],
                content: String::new(),
                model_name: config.model.clone(),
                usage: usage(10, 2),
                truncated: false,
            });
        }

        self.business_calls += 1;
        match self.business_calls {
            1 => {
                let chunk = serde_json::json!({"choices":[{
                    "delta":{"tool_calls":[{
                        "index":0,
                        "id":"call_too_large",
                        "function":{
                            "name":"run_bash",
                            "arguments":"{\"cmd\":\"printf a very long generated report that ends mid-string"
                        }
                    }]},
                    "finish_reason":"length"
                }],"usage":{"prompt_tokens":100,"completion_tokens":5206,"total_tokens":5306}});
                let body = format!("data: {chunk}\n\ndata: [DONE]\n");
                crate::interpret_model_http_response(config, 200, &body, "").result
            }
            2 => {
                self.saw_repair_context = request
                    .rendered_prompt
                    .contains("[TRUNCATED NATIVE TOOL CALL OUTPUT]")
                    && request
                        .rendered_prompt
                        .contains("tool_call[0] name=run_bash")
                    && request.rendered_prompt.contains(
                        "arguments_fragment={\"cmd\":\"printf a very long generated report",
                    )
                    && request
                        .rendered_prompt
                        .contains("本次只生成一个较小、完整的步骤或工具调用")
                    && request.rendered_prompt.contains("拿到结果后再继续下一小块");
                if !self.saw_repair_context {
                    return Err("missing_truncated_small_iteration_guidance".to_string());
                }
                Ok(LlmResponse {
                    tool_calls: vec![crate::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_small_step".to_string(),
                        name: "run_bash".to_string(),
                        arguments: serde_json::json!({"cmd": "printf 'recovered_value=42\\n'"}),
                        raw_arguments: "{\"cmd\":\"printf 'recovered_value=42\\\\n'\"}".to_string(),
                    }],
                    content: "先执行一个小步骤。".to_string(),
                    model_name: config.model.clone(),
                    usage: usage(120, 20),
                    truncated: false,
                })
            }
            3 => {
                self.saw_tool_result = request.native_exchanges.iter().any(|exchange| {
                    exchange
                        .calls
                        .iter()
                        .any(|call| call.id == "call_small_step")
                        && exchange
                            .results
                            .iter()
                            .any(|result| result.content.contains("recovered_value=42"))
                });
                if !self.saw_tool_result {
                    return Err("missing_small_step_tool_result".to_string());
                }
                Ok(LlmResponse {
                    tool_calls: vec![crate::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_finish_3".to_string(),
                        name: "task_finished".to_string(),
                        arguments: serde_json::json!({"summary": "恢复成功，分块执行得到正确结果：42。"}),
                        raw_arguments: "{\"summary\":\"恢复成功，分块执行得到正确结果：42。\"}"
                            .to_string(),
                    }],
                    content: String::new(),
                    model_name: config.model.clone(),
                    usage: usage(140, 12),
                    truncated: false,
                })
            }
            _ => Err("unexpected_extra_business_model_call".to_string()),
        }
    }
}

#[cfg(unix)]
#[test]
fn truncated_native_sse_recovery_guides_small_tool_iteration_to_correct_answer() {
    let dir = tmp_dir("truncated_native_guided_recovery");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.model = format!("truncated-native-recovery-{}", epoch_millis());
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Disabled;
    let mut model = TruncatedNativeRecoveryModel {
        business_calls: 0,
        saw_repair_context: false,
        saw_tool_result: false,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "生成内容；如果太长，请拆成小块并给出计算结果",
            session: "native_recovery_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "恢复成功，分块执行得到正确结果：42。");
    assert_eq!(
        outcome.stop_reason,
        Some(crate::TurnStopReason::TurnFinished)
    );
    assert_eq!(model.business_calls, 3);
    assert!(model.saw_repair_context);
    assert!(model.saw_tool_result);
    assert_eq!(outcome.stats.repair_calls, 1);
    assert_eq!(config.max_llm_output_tokens, 10_000);
    let events = read_audit_events(&audit);
    assert_eq!(audit_event_count(&events, "model_repair_request"), 1);
    assert_eq!(audit_event_count(&events, "max_llm_output_increased"), 0);
    assert_eq!(audit_event_count(&events, "turn_final"), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
struct NativeRoundTripModel {
    business_calls: usize,
    observed_structured_result: bool,
    observed_native_prompt_contract: bool,
    observed_previous_turn_tool_history: bool,
}

#[cfg(unix)]
impl ModelClient for NativeRoundTripModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_model_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if request
            .tools
            .iter()
            .any(|tool| tool.name == "timem_capability_probe")
        {
            let count = usize::from(request.parallel_tool_calls) + 1;
            return Ok(LlmResponse {
                tool_calls: (0..count)
                    .map(|index| crate::NativeToolCall {
                        assistant_continuation: None,
                        id: format!("probe_{index}"),
                        name: "timem_capability_probe".to_string(),
                        arguments: serde_json::json!({"slot": index + 1}),
                        raw_arguments: format!("{{\"slot\":{}}}", index + 1),
                    })
                    .collect(),
                content: String::new(),
                model_name: config.model.clone(),
                usage: usage(10, 2),
                truncated: false,
            });
        }
        self.business_calls += 1;
        let static_end = request
            .rendered_prompt
            .find("[END SYSTEM PROMPT]")
            .unwrap_or(0);
        self.observed_native_prompt_contract = request
            .rendered_prompt
            .starts_with("[BEGIN SYSTEM PROMPT]\n")
            && request.rendered_prompt[..static_end]
                .contains(crate::prompt_render::NATIVE_RESPONSE_TRAILER)
            && !request
                .rendered_prompt
                .contains("# ASSISTANT Response Protocol")
            && request.rendered_prompt.contains("## Built-in Tools")
            && request
                .rendered_prompt
                .contains("`run_bash`: Run local shell commands.")
            && request.rendered_prompt.contains("`run_bash`")
            && !request.rendered_prompt.contains("## Actions")
            && !request
                .rendered_prompt
                .contains("### Available capabilities")
            && !request.rendered_prompt.contains("\"input_schema\"")
            && request.tools.iter().any(|tool| tool.name == "run_bash");
        if self.business_calls == 1 {
            return Ok(LlmResponse {
                tool_calls: vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_count".to_string(),
                    name: "run_bash".to_string(),
                    arguments: serde_json::json!({"cmd": "printf 'Rust 42\\n'"}),
                    raw_arguments: "{\"cmd\":\"printf 'Rust 42\\\\n'\"}".to_string(),
                }],
                content: "正在统计。".to_string(),
                model_name: config.model.clone(),
                usage: usage(100, 20),
                truncated: false,
            });
        }
        if self.business_calls == 2 {
            self.observed_structured_result = request.native_exchanges.len() == 1
                && request.native_exchanges[0].calls[0].id == "call_count"
                && request.native_exchanges[0].results[0]
                    .content
                    .contains("Rust 42");
        } else {
            self.observed_previous_turn_tool_history = request.native_exchanges.len() == 2
                && request.native_exchanges[0].delta_id == "pd_2"
                && request.native_exchanges[1].delta_id == "pd_3"
                && request.native_exchanges[0].delta_id != request.native_exchanges[1].delta_id
                && request.native_exchanges[0].calls[0].id == "call_count"
                && request.native_exchanges[0].results[0]
                    .content
                    .contains("Rust 42")
                && !request.rendered_prompt.contains("Tool calls:")
                && request.rendered_prompt.contains("再说一次结果");
        }
        let summary = if self.business_calls == 2 {
            "统计完成：Rust 42 行。"
        } else {
            "上一轮结果仍是 Rust 42 行。"
        };
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: format!("call_finish_{}", self.business_calls),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": summary}),
                raw_arguments: format!("{{\"summary\":\"{summary}\"}}"),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(120, 10),
            truncated: false,
        })
    }
}

#[cfg(unix)]
#[test]
fn native_mode_round_trips_structured_calls_and_results_before_final_text() {
    let dir = tmp_dir("native_round_trip");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.model = format!("native-round-trip-{}", epoch_millis());
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Auto;
    let mut model = NativeRoundTripModel {
        business_calls: 0,
        observed_structured_result: false,
        observed_native_prompt_contract: false,
        observed_previous_turn_tool_history: false,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "统计代码行数",
            session: "native_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "统计完成：Rust 42 行。");
    assert_eq!(model.business_calls, 2);
    assert!(model.observed_structured_result);
    assert!(model.observed_native_prompt_contract);

    let follow_up = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "再说一次结果",
            session: "native_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(follow_up.text, "上一轮结果仍是 Rust 42 行。");
    assert_eq!(model.business_calls, 3);
    assert!(model.observed_previous_turn_tool_history);
}

// --- memo tool end-to-end quality gates ---

#[test]
fn memo_finish_guard_blocks_inline_final_until_memo_deleted() {
    let dir = tmp_dir("memo_guard_inline");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下长任务。","working_still_action":[{"memo":{"op":"create","text":"长任务：完成数据迁移并全量绿灯"}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"全部完成"}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"free_talk":"按要求删除 memo。","working_still_action":[{"memo":{"op":"delete"}}]}"#,
            1_300,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"全部完成（memo 已删除）"}"#,
            1_500,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_guard_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "全部完成（memo 已删除）");
    // 4 requests: after the same-turn delete+finish, the challenge rides the
    // next request's trailer instead of blocking with an extra round.
    assert_eq!(model.prompts.len(), 4);
    // The request after the guarded final must carry the memo guard reminder.
    assert!(model.prompts[2].contains("still memo active: 长任务：完成数据迁移并全量绿灯"));
    assert!(model.prompts[2].contains("delete the memo"));
    // The request AFTER the deletion carries the one-shot re-verify trailer
    // quoting the deleted memo text.
    assert!(
        model.prompts[3].contains("You just deleted the memo: \"长任务：完成数据迁移并全量绿灯\""),
        "post-deletion request must quote the deleted memo"
    );
    assert!(
        model.prompts[3].contains("don't issue task_finished tool unless user asks you to."),
        "post-deletion request must carry the finish guidance"
    );
    // After deletion the turn ends with the last final answer; the
    // append-only timeline keeps the earlier guard text, but no new guard
    // slice was appended (4 requests total, not 5).
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn memo_finish_guard_blocks_consecutive_finishes_then_allows_through() {
    let dir = tmp_dir("memo_guard_once");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下。","working_still_action":[{"memo":{"op":"create","text":"持续任务提醒"}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"坚持完成的答复"}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"坚持完成的答复"}"#,
            1_300,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"坚持完成的答复"}"#,
            1_400,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"坚持完成的答复"}"#,
            1_500,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_guard_once_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    // Guard intercepts each consecutive finish attempt until the token
    // budget is exhausted (cap 3); only the attempt after exhaustion is
    // allowed through so the turn cannot loop forever.
    for (i, prompt) in model.prompts.iter().enumerate().skip(2).take(3) {
        assert!(
            prompt.contains("still memo active"),
            "guard reminder missing in prompt[{i}]"
        );
    }
    assert_eq!(outcome.text, "坚持完成的答复");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn memo_forcibly_closed_when_user_stops_turn() {
    let dir = tmp_dir("memo_stop_close");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    struct CancelWhenReadyUi {
        ready: std::path::PathBuf,
        hard_timeout: Duration,
    }
    impl TurnUi for CancelWhenReadyUi {
        fn is_cancel_requested(&mut self) -> bool {
            self.ready.is_file() || self.hard_timeout < Duration::from_millis(0)
        }
    }
    // First round creates the memo and starts a long command that records
    // readiness; the UI cancels once the command is running, so the turn
    // stops with CancelledByUser AFTER the memo exists.
    let ready = dir.join("memo_stop_ready");
    let cmd = format!("echo 3660445 > {}; sleep 5", shell_quote(&ready));
    let mut model = ReplayModel::new(vec![Ok(llm(
        format!(
            r#"{{"free_talk":"记下。","working_still_action":[{{"memo":{{"op":"create","text":"会被中断的目标"}}}},{{"run_bash":{{"cmd":{},"timeout_ms":30000}}}}]}}"#,
            serde_json::to_string(&cmd).unwrap()
        ),
        1_000,
        false,
    ))]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_stop_close_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut CancelWhenReadyUi {
            ready: ready.clone(),
            hard_timeout: Duration::from_secs(30),
        },
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    // User stop must forcibly close the memo on runtime authority.
    assert_eq!(core.active_memo(), None);

    // The next turn's context carries the one-shot interrupted-memo notice
    // telling the model to recreate the memo if the new input needs it.
    let mut model2 = ReplayModel::new(vec![Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"好的"}"#,
        2_000,
        false,
    ))]);
    let outcome2 = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "新指令",
            session: "memo_stop_close_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model2,
    );
    assert_eq!(outcome2.text, "好的");
    assert!(
        model2.prompts[0].contains(
            "User interrupted the previous work and the runtime forcibly deleted its active memo"
        ),
        "next turn must carry the interrupted-memo notice"
    );
    assert!(
        model2.prompts[0].contains("Recreate the memo if necessary based on the user's new input."),
        "notice must instruct memo recreation from the new input"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn memo_forcibly_closed_when_finish_exhausts_guard_budget() {
    let dir = tmp_dir("memo_force_close");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下。","working_still_action":[{"memo":{"op":"create","text":"持续任务提醒"}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"强制完成"}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"强制完成"}"#,
            1_300,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"强制完成"}"#,
            1_400,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"强制完成"}"#,
            1_500,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_force_close_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "强制完成");
    assert_eq!(core.active_memo(), None);

    let mut model2 = ReplayModel::new(vec![Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"下一回合"}"#,
        2_000,
        false,
    ))]);
    let outcome2 = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "下一回合请求",
            session: "memo_force_close_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model2,
    );
    assert_eq!(outcome2.text, "下一回合");
    assert!(
        model2.prompts[0]
            .contains("forcibly invoked task_finished without deleting the active memo"),
        "next turn context must carry the forcible memo notice"
    );
    assert!(
        model2.prompts[0].contains("deleted forcibly by runtime. Recreate it if necessary."),
        "notice must instruct recreation if necessary"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn restart_leaves_memo_inactive_and_finish_unguarded() {
    let dir = tmp_dir("memo_restart_inactive");
    let audit = dir.join("audit.json");
    // Simulate a runtime restart: a fresh Core with no memo hydrated. By
    // design the memo turns inactive; the finish guard has no object to
    // protect, so the first finish attempt ends the turn directly.
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"直接结束"}"#,
        1_000,
        false,
    ))]);
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "重启后的新请求",
            session: "memo_restart_inactive_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(core.active_memo(), None);
    assert_eq!(outcome.text, "直接结束");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn memo_finish_guard_keeps_the_task_finished_summary_visible() {
    let dir = tmp_dir("memo_guard_summary_kept");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下。","working_still_action":[{"memo":{"op":"create","text":"持续任务提醒"}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"free_talk":"任务完成了。","working_still_action":[{"task_finished":{"summary":"被拦截也要可见的最终总结"}}]}"#,
            1_100,
            false,
        )),
        Ok(llm(
            r#"{"working_still_action":[{"memo":{"op":"delete"}}]}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"被拦截也要可见的最终总结"}"#,
            1_300,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_guard_summary_kept_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    // Interception blocks only the finish action: the model's summary
    // expression stays visible in the follow-up prompt.
    assert!(
        model.prompts[2].contains("被拦截也要可见的最终总结"),
        "the intercepted summary must stay visible in prompt[2]"
    );
    assert!(
        model.prompts[2].contains("still memo active"),
        "guard reminder missing in prompt[2]"
    );
    // The canned success line must not contradict the block: the result is
    // rewritten to say the finish did not take effect.
    assert!(
        model.prompts[2].contains("this finish did not take effect"),
        "intercepted result wording missing in prompt[2]"
    );
    assert_eq!(outcome.text, "被拦截也要可见的最终总结");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn memo_finish_guard_recharges_after_working_round() {
    let dir = tmp_dir("memo_guard_recharge");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    // create memo -> finish (guarded, 3->2) -> working round (recharge to 3)
    // -> finish (guarded again, 3->2) -> delete memo -> finish passes.
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下。","working_still_action":[{"memo":{"op":"create","text":"持续任务提醒"}}]}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"第一段完成"}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"free_talk":"继续干活。","working_still_action":[{"run_bash":{"cmd":"echo progress","timeout_ms":5000}}]}"#,
            1_300,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"第二段完成"}"#,
            1_400,
            false,
        )),
        Ok(llm(
            r#"{"free_talk":"按要求删除 memo。","working_still_action":[{"memo":{"op":"delete"}}]}"#,
            1_500,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"全部完成"}"#,
            1_600,
            false,
        )),
    ]);

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_guard_recharge_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    // The first finish attempt is guarded even though the budget was never
    // spent before: working rounds keep the guard alive across the turn.
    assert!(model.prompts[2].contains("still memo active"));
    // After the working round the second finish attempt is guarded again:
    // the earlier interception was recharged, not permanently spent.
    assert!(
        model.prompts[4].contains("still memo active"),
        "guard must re-fire after a working round"
    );
    assert_eq!(outcome.text, "全部完成");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
struct MemoGuardNativeInterceptModel {
    business_calls: usize,
    intercepted_prompt_has_no_narrative: bool,
    intercepted_prompt_has_no_result_heading: bool,
    intercepted_prompt_keeps_guard_note: bool,
    intercepted_exchange_carries_narrative: bool,
    intercepted_exchange_has_failed_result: bool,
}

#[cfg(unix)]
impl ModelClient for MemoGuardNativeInterceptModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_model_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        if request
            .tools
            .iter()
            .any(|tool| tool.name == "timem_capability_probe")
        {
            let count = usize::from(request.parallel_tool_calls) + 1;
            return Ok(LlmResponse {
                tool_calls: (0..count)
                    .map(|index| crate::NativeToolCall {
                        assistant_continuation: None,
                        id: format!("probe_{index}"),
                        name: "timem_capability_probe".to_string(),
                        arguments: serde_json::json!({"slot": index + 1}),
                        raw_arguments: format!("{{\"slot\":{}}}", index + 1),
                    })
                    .collect(),
                content: String::new(),
                model_name: config.model.clone(),
                usage: usage(10, 2),
                truncated: false,
            });
        }
        self.business_calls += 1;
        const NARRATIVE: &str = "\u{6b63}\u{5728}\u{6536}\u{5c3e}\u{ff1a}\u{6240}\u{6709}\u{5de5}\u{4f5c}\u{5df2}\u{5b8c}\u{6210}\u{ff0c}\u{76f4}\u{63a5}\u{7ed3}\u{675f}\u{4efb}\u{52a1}\u{3002}";
        if self.business_calls == 3 {
            // The intercepted finish round. The narrative must ride the
            // structured assistant message only; the delta text keeps just
            // the guard note as a runtime note without the action-result
            // heading.
            self.intercepted_prompt_has_no_narrative = !request.rendered_prompt.contains(NARRATIVE);
            self.intercepted_prompt_has_no_result_heading = !request
                .rendered_prompt
                .contains("The following are results of the actions generated in response:");
            self.intercepted_prompt_keeps_guard_note =
                request.rendered_prompt.contains("still memo active")
                    && request
                        .rendered_prompt
                        .contains("\u{6301}\u{7eed}\u{4efb}\u{52a1}\u{63d0}\u{9192}");
            self.intercepted_exchange_carries_narrative = request.native_exchanges.len() == 2
                && request.native_exchanges[1].delta_id == "pd_3"
                && request.native_exchanges[1]
                    .assistant_text
                    .contains(NARRATIVE)
                && request.native_exchanges[1].calls[0].name == "task_finished";
            self.intercepted_exchange_has_failed_result = request.native_exchanges.len() == 2
                && request.native_exchanges[1].results.iter().any(|result| {
                    result.is_error
                        && result.content.contains("an active memo still exists")
                        && result.content.contains("this finish did not take effect")
                });
        }
        let (content, calls): (String, Vec<crate::NativeToolCall>) = match self.business_calls {
            1 => (
                "\u{597d}\u{7684}\u{ff0c}\u{5148}\u{521b}\u{5efa}\u{6f14}\u{793a} memo\u{3002}".to_string(),
                vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_memo_create".to_string(),
                    name: "memo".to_string(),
                    arguments: serde_json::json!({"op": "create", "text": "\u{6301}\u{7eed}\u{4efb}\u{52a1}\u{63d0}\u{9192}"}),
                    raw_arguments: "{\"op\":\"create\",\"text\":\"\u{6301}\u{7eed}\u{4efb}\u{52a1}\u{63d0}\u{9192}\"}".to_string(),
                }],
            ),
            2 => (
                NARRATIVE.to_string(),
                vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_finish_intercepted".to_string(),
                    name: "task_finished".to_string(),
                    arguments: serde_json::json!({"summary": "\u{88ab}\u{62e6}\u{622a}\u{4e5f}\u{8981}\u{53ef}\u{89c1}\u{7684}\u{6f14}\u{793a}\u{603b}\u{7ed3}"}),
                    raw_arguments: "{\"summary\":\"\u{88ab}\u{62e6}\u{622a}\u{4e5f}\u{8981}\u{53ef}\u{89c1}\u{7684}\u{6f14}\u{793a}\u{603b}\u{7ed3}\"}".to_string(),
                }],
            ),
            3 => (
                "\u{6f14}\u{793a}\u{786e}\u{8ba4}\u{ff0c}\u{5220}\u{9664} memo\u{3002}".to_string(),
                vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_memo_delete".to_string(),
                    name: "memo".to_string(),
                    arguments: serde_json::json!({"op": "delete"}),
                    raw_arguments: "{\"op\":\"delete\"}".to_string(),
                }],
            ),
            _ => (
                String::new(),
                vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_finish_final".to_string(),
                    name: "task_finished".to_string(),
                    arguments: serde_json::json!({"summary": "\u{6700}\u{7ec8}\u{603b}\u{7ed3}\u{ff1a}\u{5168}\u{90e8}\u{5b8c}\u{6210}\u{3002}"}),
                    raw_arguments: "{\"summary\":\"\u{6700}\u{7ec8}\u{603b}\u{7ed3}\u{ff1a}\u{5168}\u{90e8}\u{5b8c}\u{6210}\u{3002}\"}".to_string(),
                }],
            ),
        };
        Ok(LlmResponse {
            tool_calls: calls,
            content,
            model_name: config.model.clone(),
            usage: usage(120, 10),
            truncated: false,
        })
    }
}

#[cfg(unix)]
#[test]
fn memo_finish_guard_native_keeps_narrative_in_exchange_only() {
    let dir = tmp_dir("memo_guard_native_exchange_only");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.model = "native-memo-guard-exchange-only".to_string();
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Auto;
    let mut model = MemoGuardNativeInterceptModel {
        business_calls: 0,
        intercepted_prompt_has_no_narrative: false,
        intercepted_prompt_has_no_result_heading: false,
        intercepted_prompt_keeps_guard_note: false,
        intercepted_exchange_carries_narrative: false,
        intercepted_exchange_has_failed_result: false,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "\u{957f}\u{4efb}\u{52a1}\u{8bf7}\u{6c42}",
            session: "memo_guard_native_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert!(
        model.intercepted_prompt_has_no_narrative,
        "the intercepted narrative must not be replayed into delta text in native mode"
    );
    assert!(
        model.intercepted_prompt_has_no_result_heading,
        "the guard note is runtime narration and must not carry the action-result heading"
    );
    assert!(
        model.intercepted_prompt_keeps_guard_note,
        "the guard note itself must stay visible in the follow-up prompt"
    );
    assert!(
        model.intercepted_exchange_carries_narrative,
        "the structured exchange must carry the narrative verbatim"
    );
    assert!(
        model.intercepted_exchange_has_failed_result,
        "the intercepted task_finished exchange must carry a genuine failed tool result"
    );
    assert_eq!(
        outcome.text,
        "\u{6700}\u{7ec8}\u{603b}\u{7ed3}\u{ff1a}\u{5168}\u{90e8}\u{5b8c}\u{6210}\u{3002}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn memo_finish_guard_stops_finish_event_carries_blocked_summary_native() {
    let dir = tmp_dir("memo_guard_stops_finish_event_native");
    let audit = dir.join("audit.json");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.model = "native-memo-guard-stops-finish-event".to_string();
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Auto;
    let mut model = MemoGuardNativeInterceptModel {
        business_calls: 0,
        intercepted_prompt_has_no_narrative: false,
        intercepted_prompt_has_no_result_heading: false,
        intercepted_prompt_keeps_guard_note: false,
        intercepted_exchange_carries_narrative: false,
        intercepted_exchange_has_failed_result: false,
    };
    let mut ui = RetryRecordingUi::default();

    let _outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "\u{957f}\u{4efb}\u{52a1}\u{8bf7}\u{6c42}",
            session: "memo_guard_stops_finish_event_native_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    // The interception blocks only the finish action; the blocked summary
    // must ride the stops_finish projection so interfaces can surface it.
    let stops_finish = ui
        .events
        .iter()
        .find(|event| {
            event.topic.name == crate::host::CORE_TOPIC_MEMO
                && event.payload["op"] == "stops_finish"
        })
        .expect("the native finish interception must emit a core.memo stops_finish event");
    assert_eq!(
        stops_finish.payload["summary"],
        "\u{88ab}\u{62e6}\u{622a}\u{4e5f}\u{8981}\u{53ef}\u{89c1}\u{7684}\u{6f14}\u{793a}\u{603b}\u{7ed3}",
        "the blocked summary must ride the stops_finish projection"
    );
    assert_eq!(
        stops_finish.payload["text"],
        "\u{6301}\u{7eed}\u{4efb}\u{52a1}\u{63d0}\u{9192}"
    );
    assert_eq!(stops_finish.payload["active"], true);
    let failed_finish = ui
        .events
        .iter()
        .find(|event| {
            event.topic.name == crate::host::CORE_TOPIC_ACTION
                && event.payload["action"] == "task_finished"
                && event.payload["event"] == "finish"
        })
        .expect("the intercepted task_finished must emit a terminal core.action event");
    assert_eq!(failed_finish.payload["status"], "failed");
    assert_eq!(
        failed_finish.payload["input"]["summary"],
        "\u{88ab}\u{62e6}\u{622a}\u{4e5f}\u{8981}\u{53ef}\u{89c1}\u{7684}\u{6f14}\u{793a}\u{603b}\u{7ed3}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn memo_finish_guard_stops_finish_event_carries_blocked_summary_inline() {
    let dir = tmp_dir("memo_guard_stops_finish_event_inline");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let mut model = ReplayModel::new(vec![
        Ok(llm(
            r#"{"free_talk":"记下。","working_still_action":[{"memo":{"op":"create","text":"持续任务提醒"}}]}"#,
            1_000,
            false,
        )),
        // The inline-protocol final answer without an explicit task_finished
        // tool must pass the same guard and carry its final answer as the
        // blocked summary in the stops_finish projection.
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"被拦截也要可见的最终总结"}"#,
            1_100,
            false,
        )),
        Ok(llm(
            r#"{"working_still_action":[{"memo":{"op":"delete"}}]}"#,
            1_200,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"被拦截也要可见的最终总结"}"#,
            1_300,
            false,
        )),
    ]);
    let mut ui = RetryRecordingUi::default();

    let _outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "长任务请求",
            session: "memo_guard_stops_finish_event_inline_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    let stops_finish = ui
        .events
        .iter()
        .find(|event| {
            event.topic.name == crate::host::CORE_TOPIC_MEMO
                && event.payload["op"] == "stops_finish"
        })
        .expect("the inline finish interception must emit a core.memo stops_finish event");
    assert_eq!(
        stops_finish.payload["summary"], "被拦截也要可见的最终总结",
        "the blocked final answer must ride the stops_finish projection"
    );
    assert_eq!(stops_finish.payload["text"], "持续任务提醒");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn runtime_state_reminder_skips_work_file_already_visible() {
    let dir = tmp_dir("runtime_state_reminder_work_file");
    let mut core = test_core(r#"{\"role\":\"test static prompt\"}"#, test_profile(), &dir);
    core.update_session_work_file(Some("/mem/sessions/6lal8v/Timem.md".to_string()));
    core.update_session_mailbox_name(Some("id_testbox".to_string()));

    // Cleared context: nothing visible yet, so the restatement carries the
    // raw work-file line.
    let lines = core.runtime_state_reminder_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("session work file: /mem/sessions/6lal8v/Timem.md")),
        "cleared context must restate the work file: {lines:?}"
    );

    // Visible context already carries the Host one-line pointer: the
    // restatement must not duplicate it (mirrors the mailbox rule).
    core.submit_prompt_component(
        crate::prompt_components::PromptComponentRole::system(),
        "runtime_note",
        "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update/condense this file iteratively and keep only valid info, to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.",
        "test_host_context",
    );
    let lines = core.runtime_state_reminder_lines();
    assert!(
        !lines.iter().any(|line| line.contains("session work file:")),
        "visible work-file pointer must suppress the duplicate restatement: {lines:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn system_runtime_narration_kinds_render_as_runtime_notes_not_action_results() {
    // Identity registry audit: every system narration kind must map to
    // `runtime_note` so it renders under the RUNTIME heading without the
    // action-result heading, and must keep the sideband byte gate. A kind
    // falling through the `result_of_llm_action` fallback would impersonate
    // a tool result in the prompt identity system.
    let narration_kinds = [
        "memo_finish_guard",
        "forced_compaction_abandoned",
        "user_interrupted_work",
        "memo_interrupted_deleted",
        "memo_forcibly_deleted",
        "turn_progress_reminder",
        "turn_time_reminder",
        "turn_round_reminder",
        "running_job_update",
        "job_killed",
        "disk_pressure",
        "runtime_config_changed",
        "user_supplement_context",
        "user_supplement_action_dispatch_timeout",
        "runtime_input",
    ];
    for kind in narration_kinds {
        let hint = crate::prompt_components::PromptComponentRole::system().prompt_type_hint(kind);
        assert_eq!(
            hint, "runtime_note",
            "kind {kind} must render as a runtime note, not an action result"
        );
    }
    // Sideband members keep the bounded-ingress byte gate, and every
    // sideband kind must itself map to the runtime-note identity so the
    // registry stays consistent.
    for kind in crate::prompt_components::RUNTIME_SIDEBAND_KINDS {
        assert!(
            crate::prompt_components::is_runtime_sideband_kind(kind),
            "sideband kind {kind} must keep the byte gate"
        );
        let hint = crate::prompt_components::PromptComponentRole::system().prompt_type_hint(kind);
        assert_eq!(
            hint, "runtime_note",
            "sideband kind {kind} must render as a runtime note, not an action result"
        );
    }
    // Real action results keep their identity.
    assert_eq!(
        crate::prompt_components::PromptComponentRole::system()
            .prompt_type_hint("result_of_llm_action"),
        "result_of_llm_action"
    );
}

#[test]
fn memo_survives_context_compression_and_rides_next_prompt() {
    let dir = tmp_dir("memo_compact");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    struct MemoCompactModel {
        prompts: Vec<String>,
        calls: usize,
    }
    impl ModelClient for MemoCompactModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.push(prompt.to_string());
            self.calls += 1;
            match self.calls {
                1 => Ok(llm(
                    r#"{"free_talk":"先记 memo。","working_still_action":[{"memo":{"op":"create","text":"压缩后仍需继续的长任务"}}]}"#,
                    1_000,
                    false,
                )),
                2 => Ok(llm(
                    r#"{"free_talk":"整理上下文。","context_compress":{"summary":"保留任务目标。","keywords":"checkpoint keywords"}}"#,
                    3_000,
                    false,
                )),
                3 => Ok(llm(
                    r#"{"free_talk":"删除 memo。","working_still_action":[{"memo":{"op":"delete"}}]}"#,
                    1_200,
                    false,
                )),
                4 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"压缩链路验证完成"}"#,
                    1_300,
                    false,
                )),
                // The same-turn delete-then-finish guard challenges once; the
                // repeated finish on call 5 is accepted.
                5 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"压缩链路验证完成"}"#,
                    1_400,
                    false,
                )),
                _ => Err("unexpected_extra_model_call".to_string()),
            }
        }
    }
    let mut model = MemoCompactModel {
        prompts: Vec::new(),
        calls: 0,
    };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "OLD_DYNAMIC_CONTEXT_TO_COMPACT",
            session: "memo_compact_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "压缩链路验证完成");
    // The post-compaction replacement context must restate the active memo.
    assert!(
        model.prompts[2].contains("memo active: 压缩后仍需继续的长任务"),
        "memo must ride the post-compaction prompt"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_content_block_is_injected_once_then_filtered() {
    let dir = tmp_dir("work_file_block_filter");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let pointer = "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update/condense this file iteratively and keep only valid info, to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.";
    let block = format!(
        "{pointer}\n\n[BEGIN SESSION INSTRUCTION file=\"/mem/sessions/6lal8v/Timem.md\"]\n## Active work\n- keep the goal anchored\n[END SESSION INSTRUCTION]"
    );
    struct TwoTurnModel {
        prompts: Vec<String>,
        calls: usize,
    }
    impl ModelClient for TwoTurnModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.push(prompt.to_string());
            self.calls += 1;
            match self.calls {
                1 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"first"}"#,
                    1_000,
                    false,
                )),
                2 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"second"}"#,
                    1_100,
                    false,
                )),
                _ => Err("unexpected_extra_model_call".to_string()),
            }
        }
    }
    let mut model = TwoTurnModel {
        prompts: Vec::new(),
        calls: 0,
    };

    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn one",
            session: "work_file_filter_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(first.text, "first");
    assert!(
        model.prompts[0].contains("[BEGIN SESSION INSTRUCTION"),
        "the first turn must carry the work file content block: {}",
        model.prompts[0]
    );

    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn two",
            session: "work_file_filter_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(second.text, "second");
    let second_prompt = &model.prompts[1];
    assert_eq!(
        second_prompt
            .matches("Session work file: /mem/sessions/6lal8v/Timem.md")
            .count(),
        1,
        "the pointer line must not be repeated when the work file is already visible: {second_prompt}"
    );
    assert_eq!(
        second_prompt.matches("[BEGIN SESSION INSTRUCTION").count(),
        1,
        "an identical repeat must stay filtered; only the turn-one historical copy may remain: {second_prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_content_block_survives_compaction() {
    let dir = tmp_dir("work_file_compact");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let pointer = "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update/condense this file iteratively and keep only valid info, to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.";
    let block = format!(
        "{pointer}\n\n[BEGIN SESSION INSTRUCTION file=\"/mem/sessions/6lal8v/Timem.md\"]\n## Active work\n- keep the goal anchored\n[END SESSION INSTRUCTION]"
    );
    struct CompactModel {
        prompts: Vec<String>,
        calls: usize,
    }
    impl ModelClient for CompactModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            self.prompts.push(prompt.to_string());
            self.calls += 1;
            match self.calls {
                1 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"setup"}"#,
                    1_000,
                    false,
                )),
                2 => Ok(llm(
                    r#"{"free_talk":"整理上下文。","context_compress":{"summary":"保留工作文件要点。","keywords":"checkpoint keywords"}}"#,
                    3_000,
                    false,
                )),
                3 => Ok(llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"compacted"}"#,
                    1_300,
                    false,
                )),
                _ => Err("unexpected_extra_model_call".to_string()),
            }
        }
    }
    let mut model = CompactModel {
        prompts: Vec::new(),
        calls: 0,
    };

    let setup = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "setup turn",
            session: "work_file_compact_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(setup.text, "setup");
    assert!(
        model.prompts[0].contains("[BEGIN SESSION INSTRUCTION"),
        "the first turn must register the content block: {}",
        model.prompts[0]
    );

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "compact turn",
            session: "work_file_compact_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "compacted");
    assert_eq!(
        model.prompts[1]
            .matches("[BEGIN SESSION INSTRUCTION")
            .count(),
        1,
        "only one resident copy may appear before compaction: {}",
        model.prompts[1]
    );
    assert!(
        model.prompts[2].contains("[BEGIN SESSION INSTRUCTION"),
        "the work file content must ride the post-compaction prompt: {}",
        model.prompts[2]
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn direct_resume_turn_injects_restart_notice_into_first_model_request() {
    let dir = tmp_dir("resume_notice_injection");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"resumed"}"#,
        1_000,
        false,
    ))]);
    // A resume notice as the Host would render it after a restart.
    let notice = "Runtime restarted at 2026-09-29 14:25:05 (local time). Previous runtime/job state may be stale.\nCurrent cwd: /work/project";

    let outcome = run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(notice),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "resumed");
    assert_eq!(
        model.prompts.len(),
        1,
        "the turn must finish in one request"
    );
    let prompt = &model.prompts[0];
    assert!(
        prompt.contains("Runtime restarted at 2026-09-29 14:25:05"),
        "{prompt}"
    );
    assert!(prompt.contains("Current cwd: /work/project"), "{prompt}");
    assert!(prompt.contains(crate::DIRECT_RESUME_USER_INPUT), "{prompt}");
    assert!(!prompt.contains("context compression"), "{prompt}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn restart_then_manual_compact_leads_with_notice_and_compact_trailer() {
    let dir = tmp_dir("restart_then_manual_compact");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    // First request must lead with context_compress; the reply performs it,
    // then a final answer closes the turn.
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"working_still_action":{"context_compress":{"summary":"restart compact summary","keywords":"checkpoint keywords"}}}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"compacted after restart"}"#,
            800,
            false,
        )),
    ]);
    let notice = "Runtime restarted at 2026-09-29 14:25:05 (local time). Previous runtime/job state may be stale.\nPrevious active memo is deleted by runtime: { finish the feature }.\nCurrent cwd: /work/project";
    let mut ui = ManualCompactOnceUi::new();

    let outcome = run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(notice),
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "compacted after restart");
    assert_eq!(model.prompts.len(), 2);
    // The very first model request carries BOTH the restart context (with
    // memo state) and the manual-compaction trailer.
    let first = &model.prompts[0];
    assert!(
        first.contains("Runtime restarted at 2026-09-29 14:25:05"),
        "{first}"
    );
    assert!(
        first.contains("Previous active memo is deleted by runtime: { finish the feature }"),
        "{first}"
    );
    assert!(
        first.contains("User manually requests context compression."),
        "{first}"
    );
    // After a successful compaction the manual wording must clear.
    let second = &model.prompts[1];
    assert!(
        !second.contains("User manually requests context compression."),
        "{second}"
    );
    assert!(second.contains("restart compact summary"), "{second}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mailbox_only_manual_compact_is_consumed_before_model_dispatch() {
    struct MailboxCompactUi {
        queued: bool,
        requested: bool,
    }
    impl TurnUi for MailboxCompactUi {
        fn drain_user_supplements_with_context(&mut self) -> Vec<UserSupplement> {
            if self.queued {
                self.queued = false;
                self.requested = true;
            }
            Vec::new()
        }
        fn take_manual_context_compress_request(&mut self) -> bool {
            std::mem::take(&mut self.requested)
        }
    }
    let dir = tmp_dir("mailbox_only_manual_compact");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"working_still_action":{"context_compress":{"summary":"compacted","keywords":"checkpoint keywords"}}}"#,
            1000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
            800,
            false,
        )),
    ]);
    let mut ui = MailboxCompactUi {
        queued: true,
        requested: false,
    };
    let outcome = run_direct_resume_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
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
        &mut model,
    );
    assert_eq!(outcome.text, "done");
    assert!(model.prompts[0].contains("User manually requests context compression."));
    let _ = fs::remove_dir_all(dir);
}

struct CapabilityProbeTimingModel {
    probing_visible: std::rc::Rc<std::cell::Cell<bool>>,
    calls: usize,
}

impl ModelClient for CapabilityProbeTimingModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_capability_probe_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        assert!(
            self.probing_visible.get(),
            "probing topic must be emitted before the provider probe starts"
        );
        self.calls += 1;
        let count = usize::from(request.parallel_tool_calls) + 1;
        Ok(LlmResponse {
            tool_calls: (0..count)
                .map(|index| crate::NativeToolCall {
                    assistant_continuation: None,
                    id: format!("probe_{index}"),
                    name: "timem_capability_probe".to_string(),
                    arguments: serde_json::json!({"slot": index + 1}),
                    raw_arguments: format!("{{\"slot\":{}}}", index + 1),
                })
                .collect(),
            content: String::new(),
            model_name: config.model.clone(),
            usage: UsageStats::zero(),
            truncated: false,
        })
    }
}

struct CapabilityProbeTimingUi {
    probing_visible: std::rc::Rc<std::cell::Cell<bool>>,
    phases: Vec<String>,
    persisted: Vec<crate::PersistedCapabilityProbe>,
}

impl TurnUi for CapabilityProbeTimingUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for event in events {
            if let Some(phase) = event.payload["phase"].as_str() {
                self.phases.push(phase.to_string());
                if phase == "probing" {
                    self.probing_visible.set(true);
                }
            }
        }
    }

    fn on_persisted_capability_probe(
        &mut self,
        _identity: &crate::CapabilityProbeIdentity,
        record: Option<&crate::PersistedCapabilityProbe>,
    ) {
        if let Some(record) = record {
            self.persisted.push(record.clone());
        }
    }
}

#[test]
fn capability_probe_topics_are_live_and_durable_result_updates_current_config() {
    let dir = tmp_dir("capability_probe_topic_timing");
    let audit = dir.join("audit.json");
    let mut config = test_config();
    config.model = format!("capability-probe-timing-{}", epoch_millis());
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Auto;
    config.interaction.native_tools_supported = None;
    config.interaction.capability_probe_endpoint_id =
        Some(format!("endpoint-capability-timing-{}", epoch_millis()));
    let probing_visible = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut model = CapabilityProbeTimingModel {
        probing_visible: probing_visible.clone(),
        calls: 0,
    };
    let mut ui = CapabilityProbeTimingUi {
        probing_visible,
        phases: Vec::new(),
        persisted: Vec::new(),
    };

    let outcome = negotiate_interaction_for_turn(
        &mut model,
        &mut config,
        &audit,
        &mut ui,
        "capability_probe_timing_session",
        false,
    );

    assert_eq!(model.calls, 2);
    assert_eq!(ui.phases, ["probing", "completed"]);
    let persisted = outcome.persisted_probe.expect("durable probe result");
    assert!(persisted.native_supported);
    assert!(persisted.parallel_supported);
    assert_eq!(ui.persisted.as_slice(), std::slice::from_ref(&persisted));
    assert_eq!(
        config.interaction.persisted_capability_probe,
        Some(persisted)
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn negative_capability_reprobe_uses_first_and_every_tenth_formal_round_only() {
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.native_tools_supported = None;
    config.api_protocol = crate::ApiProtocol::OpenAiCompatible;
    let mut profile = crate::InteractionProfile {
        api_protocol: "openai-compatible".to_string(),
        model: "negative-capability-boundary".to_string(),
        gateway: "https://example.test/v1".to_string(),
        requested_mode: crate::ToolCallMode::Auto,
        resolved_mode: crate::ToolCallMode::Inline,
        active_prompt_protocol: "inline_xml".to_string(),
        parallel_supported: false,
        parallel_enabled: false,
        source: crate::CapabilityProbeSource::Cache,
        reason: "persisted_explicit_native_tools_unsupported".to_string(),
        probe_latency_ms: None,
        observed_tool_calls: 0,
    };

    for round in [1, 11, 21] {
        assert!(
            should_reprobe_negative_capability(&config, &profile, round),
            "round {round} must force a negative capability reprobe"
        );
    }
    for round in [0, 2, 10, 12, 20, 22] {
        assert!(
            !should_reprobe_negative_capability(&config, &profile, round),
            "round {round} must not force a negative capability reprobe"
        );
    }

    for known in [Some(true), Some(false)] {
        config.interaction.native_tools_supported = known;
        assert!(!should_reprobe_negative_capability(&config, &profile, 1));
    }
    config.interaction.native_tools_supported = None;

    for mode in [crate::ToolCallMode::Native, crate::ToolCallMode::Inline] {
        config.interaction.tool_call_mode = mode;
        assert!(!should_reprobe_negative_capability(&config, &profile, 1));
    }
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;

    config.api_protocol = crate::ApiProtocol::OpenAiResponses;
    assert!(!should_reprobe_negative_capability(&config, &profile, 1));
    config.api_protocol = crate::ApiProtocol::OpenAiCompatible;

    profile.resolved_mode = crate::ToolCallMode::Native;
    assert!(!should_reprobe_negative_capability(&config, &profile, 1));
}

#[cfg(unix)]
struct ParallelControlFallbackModel {
    marker: std::path::PathBuf,
    calls: Vec<(bool, bool)>,
    saw_sequential_results: bool,
}

#[cfg(unix)]
impl ModelClient for ParallelControlFallbackModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_model_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls.push((
            request.send_parallel_tool_calls,
            request.parallel_tool_calls,
        ));
        match self.calls.len() {
            1 => Err("model_http_400: unknown parameter: parallel_tool_calls".to_string()),
            2 => {
                assert!(!request.send_parallel_tool_calls);
                assert!(!request.parallel_tool_calls);
                let marker = self.marker.display().to_string();
                Ok(LlmResponse {
                    tool_calls: vec![
                        crate::NativeToolCall {
                            assistant_continuation: None,
                            id: "call_create_marker".to_string(),
                            name: "run_bash".to_string(),
                            arguments: serde_json::json!({
                                "cmd": format!("sleep 1; printf ready > '{}'", marker),
                                "edit": marker,
                                "timeout_ms": 3000
                            }),
                            raw_arguments: String::new(),
                        },
                        crate::NativeToolCall {
                            assistant_continuation: None,
                            id: "call_observe_marker".to_string(),
                            name: "run_bash".to_string(),
                            arguments: serde_json::json!({
                                "cmd": format!("test -f '{}' && printf observed", self.marker.display()),
                                "timeout_ms": 3000
                            }),
                            raw_arguments: String::new(),
                        },
                    ],
                    content: String::new(),
                    model_name: config.model.clone(),
                    usage: usage(100, 10),
                    truncated: false,
                })
            }
            3 => {
                assert!(!request.send_parallel_tool_calls);
                assert!(!request.parallel_tool_calls);
                self.saw_sequential_results = request.native_exchanges.iter().any(|exchange| {
                    let created = exchange
                        .results
                        .iter()
                        .any(|result| result.call_id == "call_create_marker" && !result.is_error);
                    let observed = exchange.results.iter().any(|result| {
                        result.call_id == "call_observe_marker"
                            && !result.is_error
                            && result.content.contains("observed")
                    });
                    created && observed
                });
                if !self.saw_sequential_results {
                    return Err("missing_sequential_tool_results".to_string());
                }
                Ok(LlmResponse {
                    tool_calls: vec![crate::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_finish_fallback".to_string(),
                        name: "task_finished".to_string(),
                        arguments: serde_json::json!({
                            "summary": "并行控制降级后按顺序执行成功。"
                        }),
                        raw_arguments: String::new(),
                    }],
                    content: String::new(),
                    model_name: config.model.clone(),
                    usage: usage(120, 10),
                    truncated: false,
                })
            }
            4 => {
                // The next user turn must reuse the exact persisted fallback and
                // must not pay another rejected request.
                assert!(!request.send_parallel_tool_calls);
                assert!(!request.parallel_tool_calls);
                Ok(LlmResponse {
                    tool_calls: vec![crate::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_finish_cached_fallback".to_string(),
                        name: "task_finished".to_string(),
                        arguments: serde_json::json!({
                            "summary": "下一轮直接复用降级结论。"
                        }),
                        raw_arguments: String::new(),
                    }],
                    content: String::new(),
                    model_name: config.model.clone(),
                    usage: usage(130, 10),
                    truncated: false,
                })
            }
            _ => Err("unexpected_extra_model_call".to_string()),
        }
    }
}

#[cfg(unix)]
#[derive(Default)]
struct ParallelControlFallbackUi {
    profiles: Vec<crate::InteractionProfile>,
    persisted: Vec<crate::PersistedCapabilityProbe>,
}

#[cfg(unix)]
impl TurnUi for ParallelControlFallbackUi {
    fn on_interaction_profile(&mut self, profile: &crate::InteractionProfile) {
        self.profiles.push(profile.clone());
    }

    fn on_persisted_capability_probe(
        &mut self,
        _identity: &crate::CapabilityProbeIdentity,
        record: Option<&crate::PersistedCapabilityProbe>,
    ) {
        if let Some(record) = record {
            self.persisted.push(record.clone());
        }
    }
}

#[cfg(unix)]
#[test]
fn auto_parallel_control_rejection_retries_once_schedules_sequentially_and_is_reused() {
    let dir = tmp_dir("parallel_control_fallback");
    let audit = dir.join("audit.json");
    let marker = dir.join("ordered.marker");
    let mut core = test_core(
        include_str!("../../../../resources/system_prompt/system_prompt.md"),
        test_profile(),
        &dir,
    );
    let mut config = test_config();
    config.api_protocol = crate::ApiProtocol::OpenAiResponses;
    config.model = format!("parallel-control-fallback-{}", epoch_millis());
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Auto;
    config.interaction.native_tools_supported = Some(true);
    config.interaction.capability_probe_endpoint_id =
        Some(format!("parallel-control-fallback-{}", epoch_millis()));
    let mut model = ParallelControlFallbackModel {
        marker,
        calls: Vec::new(),
        saw_sequential_results: false,
    };
    let mut ui = ParallelControlFallbackUi::default();

    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "执行两个有先后依赖的工具",
            session: "parallel_control_fallback_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(first.text, "并行控制降级后按顺序执行成功。");
    assert!(model.saw_sequential_results);
    assert_eq!(
        model.calls,
        vec![(true, true), (false, false), (false, false)]
    );
    let persisted = config
        .interaction
        .persisted_capability_probe
        .as_ref()
        .expect("fallback must be persisted");
    assert!(persisted.native_supported);
    assert!(!persisted.parallel_supported);
    assert_eq!(
        persisted.reason,
        crate::negotiation::PARALLEL_CONTROL_UNSUPPORTED_REASON
    );
    assert_eq!(ui.persisted.as_slice(), std::slice::from_ref(persisted));
    assert!(ui.profiles.iter().any(|profile| {
        profile.reason == crate::negotiation::PARALLEL_CONTROL_UNSUPPORTED_REASON
            && profile.resolved_mode == crate::ToolCallMode::Native
            && !profile.parallel_enabled
    }));

    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "确认下一轮不重复失败",
            session: "parallel_control_fallback_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(second.text, "下一轮直接复用降级结论。");
    assert_eq!(model.calls.len(), 4);
    assert_eq!(model.calls[3], (false, false));
    let _ = fs::remove_dir_all(dir);
}

struct ParallelControlNoFallbackModel {
    calls: Vec<(bool, bool)>,
}

impl ModelClient for ParallelControlNoFallbackModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_inline_model_call".to_string())
    }

    fn call_model_interaction(
        &mut self,
        _config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls.push((
            request.send_parallel_tool_calls,
            request.parallel_tool_calls,
        ));
        Err("model_http_400: unknown parameter: parallel_tool_calls".to_string())
    }
}

#[test]
fn explicit_parallel_enabled_does_not_silently_downgrade() {
    let dir = tmp_dir("parallel_control_explicit_enabled");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    config.api_protocol = crate::ApiProtocol::OpenAiResponses;
    config.interaction.tool_call_mode = crate::ToolCallMode::Auto;
    config.interaction.parallel_tool_calls = crate::ParallelToolCalls::Enabled;
    config.interaction.native_tools_supported = Some(true);
    let mut model = ParallelControlNoFallbackModel { calls: Vec::new() };

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "不要静默降级",
            session: "parallel_control_explicit_enabled_session",
            audit_file: &audit,
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    assert_eq!(model.calls, vec![(true, true)]);
    assert_eq!(outcome.stop_reason, Some(crate::TurnStopReason::ModelError));
    assert!(config.interaction.persisted_capability_probe.is_none());
    let _ = fs::remove_dir_all(dir);
}

/// Fake client that answers the primary endpoint with HTTP 429 and the
/// failover endpoint with a normal JSON final answer.
struct RateLimitFailoverModel {
    limited_model: String,
    healthy_model: String,
    calls: Vec<String>,
}

impl ModelClient for RateLimitFailoverModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls.push(config.model.clone());
        if config.model == self.limited_model {
            Err("model_http_429: rate limit exceeded".to_string())
        } else if config.model == self.healthy_model {
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"failover answer"}"#,
                1_000,
                false,
            ))
        } else {
            Err("model_http_500: unexpected endpoint".to_string())
        }
    }
}

struct RateLimitEverywhereModel {
    calls: usize,
}

impl ModelClient for RateLimitEverywhereModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls += 1;
        Err("model_http_429: rate limit exceeded".to_string())
    }
}

#[test]
fn rate_limited_endpoint_switches_to_failover_chain_and_finishes() {
    let dir = tmp_dir("failover_switch");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.model = "endpoint-a".to_string();
    let mut backup = test_config();
    backup.model = "endpoint-b".to_string();
    backup.interaction.model_endpoint_id = Some("endpoint-b-id".to_string());
    backup.interaction.model_route_revision = 43;
    let mut model = RateLimitFailoverModel {
        limited_model: "endpoint-a".to_string(),
        healthy_model: "endpoint-b".to_string(),
        calls: Vec::new(),
    };
    let mut ui = RetryRecordingUi::default();
    let mut failover = vec![backup];

    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut config,
        &mut failover,
        TurnInput {
            input: "run the task",
            session: "failover_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "failover answer");
    // Rate-limit quota windows recover on hour scales: the endpoint backs off
    // in place below the threshold, then hands over after three strikes.
    assert_eq!(
        model.calls,
        vec!["endpoint-a", "endpoint-a", "endpoint-a", "endpoint-b"]
    );
    assert!(
        failover.is_empty(),
        "the failover entry must be consumed by the switch"
    );
    assert_eq!(config.model, "endpoint-b");
    assert_eq!(
        ui.retries.len(),
        2,
        "rate-limit failover must trigger after exactly three consecutive strikes: {:?}",
        ui.retries
    );
    let switching = ui
        .events
        .iter()
        .find(|event| event.topic.name == crate::CORE_TOPIC_MODEL_ENDPOINT_FAILOVER)
        .expect("failover topic event must be published");
    assert_eq!(switching.payload["phase"], "switching");
    assert_eq!(switching.payload["model"], "endpoint-a");
    let switched = ui
        .events
        .iter()
        .filter(|event| event.topic.name == crate::CORE_TOPIC_MODEL_ENDPOINT_FAILOVER)
        .nth(1)
        .expect("the committed failover route must be published");
    assert_eq!(switched.payload["phase"], "switched");
    assert_eq!(switched.payload["endpoint_id"], "endpoint-b-id");
    assert_eq!(switched.payload["model"], "endpoint-b");
    assert_eq!(switched.payload["model_route_revision"], 43);
}

#[test]
fn exhausted_failover_chain_surfaces_model_error() {
    let dir = tmp_dir("failover_exhausted");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.model = "endpoint-a".to_string();
    let mut backup = test_config();
    backup.model = "endpoint-b".to_string();
    let mut model = RateLimitEverywhereModel { calls: 0 };
    let mut ui = RetryRecordingUi::default();

    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut config,
        &mut vec![backup],
        TurnInput {
            input: "run the task",
            session: "failover_exhausted_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.stop_reason, Some(TurnStopReason::ModelError));
    assert!(model.calls >= 2, "primary and failover must both be tried");
}

struct MissingKeyFailoverModel {
    broken_model: String,
    healthy_model: String,
    calls: Vec<String>,
}

impl ModelClient for MissingKeyFailoverModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.calls.push(config.model.clone());
        if config.model == self.broken_model {
            Err("missing_api_key: set TIMEM_API_KEY or configure the Session API key".to_string())
        } else if config.model == self.healthy_model {
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"failover answer"}"#,
                1_000,
                false,
            ))
        } else {
            Err("model_http_500: unexpected endpoint".to_string())
        }
    }
}

#[test]
fn missing_api_key_endpoint_switches_to_failover_immediately() {
    let dir = tmp_dir("missing_key_failover");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.model = "endpoint-a".to_string();
    let mut backup = test_config();
    backup.model = "endpoint-b".to_string();
    backup.interaction.model_endpoint_id = Some("endpoint-b-id".to_string());
    let mut model = MissingKeyFailoverModel {
        broken_model: "endpoint-a".to_string(),
        healthy_model: "endpoint-b".to_string(),
        calls: Vec::new(),
    };
    let mut ui = RetryRecordingUi::default();
    let mut failover = vec![backup];

    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut config,
        &mut failover,
        TurnInput {
            input: "run the task",
            session: "missing_key_failover_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "failover answer");
    // A missing credential is deterministic: the chain hands over after a
    // single call instead of burning threshold strikes on the broken endpoint.
    assert_eq!(model.calls, vec!["endpoint-a", "endpoint-b"]);
    assert!(
        failover.is_empty(),
        "the failover entry must be consumed by the switch"
    );
    assert_eq!(config.model, "endpoint-b");
    assert!(
        ui.retries.is_empty(),
        "missing-key failures must not record same-endpoint retries: {:?}",
        ui.retries
    );
}

#[test]
fn invalid_native_tool_call_arguments_get_a_bounded_repair_round() {
    let dir = tmp_dir("native_invalid_tool_arguments_repair");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Xml;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    let mut model = ReplayModel::new([
        Err(
            "invalid_tool_call[1].arguments_json:expected `,` or `]` at line 1 column 68"
                .to_string(),
        ),
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: "call_finish_after_repair".to_string(),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": "repaired answer"}),
                raw_arguments: String::new(),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(100, 10),
            truncated: false,
        }),
    ]);
    let mut ui = NoopTurnUi;

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "finish after a malformed native tool call",
            session: "native_invalid_tool_arguments_repair",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "repaired answer");
    assert_eq!(
        model.prompts.len(),
        2,
        "the malformed payload must receive exactly one repair request"
    );
    let repair_prompt = &model.prompts[1];
    assert!(
        repair_prompt.contains("native tool call"),
        "{repair_prompt}"
    );
    assert!(repair_prompt.contains("line_nr"), "{repair_prompt}");
    assert!(
        repair_prompt.contains("invalid_tool_call[1].arguments_json"),
        "{repair_prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn debug_reasoning_capture_is_bounded_and_char_safe() {
    let mut buffer = String::new();
    let mut truncated = false;
    append_debug_reasoning(&mut buffer, "", &mut truncated);
    assert!(buffer.is_empty());
    assert!(!truncated);

    append_debug_reasoning(&mut buffer, "思考abc", &mut truncated);
    assert_eq!(buffer, "思考abc");
    assert!(!truncated);

    let mut exact = String::new();
    let mut exact_truncated = false;
    append_debug_reasoning(
        &mut exact,
        &"a".repeat(MAX_DEBUG_REASONING_BYTES),
        &mut exact_truncated,
    );
    assert_eq!(exact.len(), MAX_DEBUG_REASONING_BYTES);
    assert!(!exact_truncated);

    // Multi-byte text must be cut on a character boundary and never split a
    // UTF-8 code point while filling the remaining capacity.
    let chunk = "中".repeat(MAX_DEBUG_REASONING_BYTES);
    append_debug_reasoning(&mut buffer, &chunk, &mut truncated);
    assert_eq!(buffer.len(), MAX_DEBUG_REASONING_BYTES - 1);
    assert_eq!(buffer.chars().filter(|ch| *ch == '中').count(), 21_842);
    assert!(truncated);

    append_debug_reasoning(&mut buffer, "tail", &mut truncated);
    assert_eq!(buffer.len(), MAX_DEBUG_REASONING_BYTES - 1);
}

type PendingRouteCell = std::cell::RefCell<Option<(ModelServiceConfig, Vec<ModelServiceConfig>)>>;

#[derive(Default)]
struct RouteSwapUi {
    pending: std::rc::Rc<PendingRouteCell>,
    on_retry: Option<(ModelServiceConfig, Vec<ModelServiceConfig>)>,
    on_applied: Option<(ModelServiceConfig, Vec<ModelServiceConfig>)>,
    on_preview: Option<(usize, ModelServiceConfig)>,
    retries: usize,
    retry_numbers: Vec<u32>,
    switched: Vec<(String, u64)>,
    waiting: Vec<(String, u64, bool)>,
    previews: usize,
    cancel_before_dispatch: bool,
}

impl TurnUi for RouteSwapUi {
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for event in events {
            if event.topic.name == crate::CORE_TOPIC_MODEL_ENDPOINT_FAILOVER
                && event.payload["phase"] == "switched"
            {
                self.switched.push((
                    event.payload["endpoint_id"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                    event.payload["model_route_revision"].as_u64().unwrap(),
                ));
            }
        }
    }

    fn on_turn_projection(&mut self, projection: &TurnProjection) {
        if let TurnProjection::Active(active) = projection {
            if let (TurnActivity::WaitingModel { rate_limited, .. }, Some(live)) =
                (&active.activity, &active.reasoning)
            {
                self.waiting
                    .push((live.effort.clone(), live.selection_revision, *rate_limited));
            }
        }
    }

    fn on_model_retry(&mut self, attempt: u32, _: u32, _: Duration, _: &str) {
        self.retries += 1;
        self.retry_numbers.push(attempt);
        if let Some(route) = self.on_retry.take() {
            *self.pending.borrow_mut() = Some(route);
        }
    }

    fn on_model_service_route_applied(&mut self, _: &mut crate::AgentCore, _: &ModelServiceConfig) {
        if let Some(route) = self.on_applied.take() {
            *self.pending.borrow_mut() = Some(route);
        }
    }

    fn on_model_api_request(&mut self, _: u32, _: &ModelInteractionRequest, _: &serde_json::Value) {
        self.previews += 1;
        if let Some((index, route)) = &self.on_preview {
            if self.previews == *index {
                *self.pending.borrow_mut() = Some((route.clone(), vec![]));
            }
        }
    }

    fn is_cancel_requested(&mut self) -> bool {
        self.cancel_before_dispatch && self.previews > 0
    }

    fn apply_pending_model_service_route(
        &mut self,
        _core: &mut crate::AgentCore,
        config: &mut ModelServiceConfig,
        failover: &mut Vec<ModelServiceConfig>,
    ) -> bool {
        if let Some((replacement, replacement_failover)) = self.pending.borrow_mut().take() {
            *config = replacement;
            *failover = replacement_failover;
            true
        } else {
            false
        }
    }

    fn take_pending_model_service_route(
        &mut self,
        select: &mut dyn FnMut(&ModelServiceConfig, &[ModelServiceConfig]) -> Option<usize>,
    ) -> Option<(ModelServiceConfig, Vec<ModelServiceConfig>)> {
        let mut pending = self.pending.borrow_mut();
        let (primary, fallback) = pending.as_ref()?;
        let selected = select(primary, fallback)?;
        let (primary, mut fallback) = pending.take()?;
        if selected == 0 {
            return Some((primary, fallback));
        }
        let active = fallback.remove(selected - 1);
        fallback.insert(0, primary);
        Some((active, fallback))
    }
}

struct RateLimitedThenFinalModel {
    seen_endpoints: Vec<String>,
    pending_route: std::rc::Rc<PendingRouteCell>,
    newer_active: ModelServiceConfig,
}

impl ModelClient for RateLimitedThenFinalModel {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.seen_endpoints.push(
            config
                .interaction
                .model_endpoint_id
                .clone()
                .unwrap_or_default(),
        );
        let mut pending = self.pending_route.borrow_mut();
        if pending.is_some() || self.seen_endpoints.len() == 1 {
            // The endpoint stays rate-limited; the Host received the user's
            // chain reorder while the first request was in flight, and the
            // newest route must win over the stale failover snapshot.
            if pending.is_none() {
                *pending = Some((self.newer_active.clone(), Vec::new()));
            }
            drop(pending);
            return Err("model_http_429: rate limited".to_string());
        }
        drop(pending);
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"ok"}"#,
            1_000,
            false,
        ))
    }
}

#[test]
fn rate_limited_failover_consumes_a_newer_host_route_first() {
    let dir = tmp_dir("failover_route_swap_during_rate_limit");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);

    let mut config = test_config();
    config.interaction.model_endpoint_id = Some("endpoint-a".to_string());
    let mut stale_next = test_config();
    stale_next.interaction.model_endpoint_id = Some("endpoint-b-stale".to_string());
    let mut newer_active = test_config();
    newer_active.interaction.model_endpoint_id = Some("endpoint-b-new".to_string());

    let pending_route: std::rc::Rc<PendingRouteCell> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let mut model = RateLimitedThenFinalModel {
        seen_endpoints: Vec::new(),
        pending_route: std::rc::Rc::clone(&pending_route),
        newer_active,
    };
    let mut failover = vec![stale_next];
    let mut ui = RouteSwapUi {
        pending: pending_route,
        ..Default::default()
    };

    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut config,
        &mut failover,
        TurnInput {
            input: "say ok",
            session: "failover_route_swap",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );

    assert_eq!(outcome.text, "ok");
    assert_eq!(model.seen_endpoints, ["endpoint-a", "endpoint-b-new"]);
}

#[test]
fn rate_limited_retry_filters_unchanged_and_cooled_routes() {
    let make_config = |id: &str, cooled| {
        let mut config = test_config();
        config.interaction.model_endpoint_id = Some(id.to_string());
        config.interaction.rate_limit_cooldown = cooled;
        config
    };
    let mut active = make_config("A", false);
    let exhausted = make_config("B", false);
    let standby = make_config("C", false);
    let cooled = make_config("D", true);
    let added = make_config("E", false);
    let mut standbys = vec![standby.clone()];
    let mut failures = RoundRetryRoutes::default();
    failures.remember(&exhausted);
    let mut ui = RouteSwapUi::default();
    for chain in [
        vec![standby.clone()],
        vec![exhausted.clone(), standby.clone(), cooled.clone()],
    ] {
        *ui.pending.borrow_mut() = Some((active.clone(), chain));
        assert!(!failures.adopt(
            &mut ui,
            &mut active,
            &mut standbys,
            RetryRouteTrigger::Quota("model_http_429"),
            "test"
        ));
        assert!(ui.pending.borrow().is_some());
    }
    *ui.pending.borrow_mut() = Some((
        active.clone(),
        vec![cooled, exhausted, standby.clone(), added.clone()],
    ));
    assert!(failures.adopt(
        &mut ui,
        &mut active,
        &mut standbys,
        RetryRouteTrigger::Quota("model_http_429"),
        "test"
    ));
    assert_eq!(
        active, standby,
        "newly committed chain keeps eligible order"
    );
    assert_eq!(standbys, [added]);
    assert!(ui.pending.borrow().is_none());
}

fn retry_endpoint(id: &str, preferred: bool) -> ModelServiceConfig {
    let mut config = test_config();
    config.interaction.model_endpoint_id = Some(id.into());
    if preferred {
        config.interaction.preferred_attempt = Some(crate::PreferredEndpointAttempt::default());
        config.interaction.rate_limit_cooldown = true;
    }
    config
}

#[test]
fn preferred_retry_overrides_quota_once_and_keeps_ordinary_filters() {
    let mut routes = RoundRetryRoutes::default();
    let mut ui = RouteSwapUi::default();
    let mut active = retry_endpoint("A", false);
    let picked = retry_endpoint("B", true);
    let standby = retry_endpoint("C", false);
    routes.remember(&picked);
    let mut chain = Vec::new();
    let quota = RetryRouteTrigger::Quota("model_http_429");
    *ui.pending.borrow_mut() = Some((picked.clone(), vec![active.clone(), standby.clone()]));
    assert!(routes.adopt(&mut ui, &mut active, &mut chain, quota, "test"));
    assert_eq!(active, picked);
    assert_eq!(chain.as_slice(), std::slice::from_ref(&standby));
    assert!(picked.interaction.has_pending_preference());
    *ui.pending.borrow_mut() = Some((picked.clone(), vec![standby.clone()]));
    assert!(!routes.adopt(
        &mut ui,
        &mut active,
        &mut chain,
        RetryRouteTrigger::BeforeDispatch,
        "test"
    ));
    active.interaction.mark_preference_attempted();
    active = standby;
    assert!(!routes.adopt(&mut ui, &mut active, &mut chain, quota, "test"));
    assert!(ui.pending.borrow().is_some());
}

#[test]
fn preferred_retry_transient_requires_a_fresh_pick() {
    let mut routes = RoundRetryRoutes::default();
    let mut ui = RouteSwapUi::default();
    let mut active = retry_endpoint("A", false);
    let mut chain = Vec::new();
    let error = RetryRouteTrigger::Transient("model_http_503");
    let spent = retry_endpoint("B", true);
    spent.interaction.mark_preference_attempted();
    for primary in [active.clone(), retry_endpoint("B", false), spent] {
        *ui.pending.borrow_mut() = Some((primary, vec![retry_endpoint("C", false)]));
        assert!(!routes.adopt(&mut ui, &mut active, &mut chain, error, "test"));
        assert!(ui.pending.borrow().is_some());
    }
    let standby = active.clone();
    *ui.pending.borrow_mut() = Some((retry_endpoint("B", true), vec![standby.clone()]));
    assert!(routes.adopt(&mut ui, &mut active, &mut chain, error, "test"));
    assert_eq!(chain, [standby]);
    assert!(active.interaction.has_pending_preference());
}

fn run_retry_routes(
    active: &mut ModelServiceConfig,
    chain: &mut Vec<ModelServiceConfig>,
    ui: &mut RouteSwapUi,
    errors: impl IntoIterator<Item = &'static str>,
) -> Vec<ModelServiceConfig> {
    struct Calls {
        sent: Vec<ModelServiceConfig>,
        errors: VecDeque<&'static str>,
    }
    impl ModelClient for Calls {
        fn call_model(
            &mut self,
            config: &ModelServiceConfig,
            _: &str,
            _: &Path,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            assert!(!config.interaction.has_pending_preference());
            self.sent.push(config.clone());
            if let Some(error) = self.errors.pop_front() {
                return Err(error.into());
            }
            Ok(llm(
                r#"{"status":"ALL_FINISHED","final_answer":"ok"}"#,
                1000,
                false,
            ))
        }
    }
    let dir = tmp_dir("preferred_retry");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut model = Calls {
        sent: Vec::new(),
        errors: errors.into_iter().collect(),
    };
    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        active,
        chain,
        TurnInput {
            input: "say ok",
            session: "preferred_retry",
            audit_file: &dir.join("audit.json"),
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "ok");
    let _ = fs::remove_dir_all(dir);
    model.sent
}

fn retry_reasoning_endpoint(
    id: &str,
    revision: u64,
    effort: &str,
    auto: bool,
) -> ModelServiceConfig {
    let mut config = retry_endpoint(id, false);
    config.api_protocol = crate::ApiProtocol::OpenAiResponses;
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;
    config.interaction.model_route_revision = revision;
    config.interaction.reasoning_auto_adjust = auto;
    config.openai_compatible.requirements.version = 1;
    config.openai_compatible.requirements.allowed_reasoning =
        Some(vec!["low".into(), "medium".into(), "high".into()]);
    config.openai_compatible.requirements.adaptive_reasoning = Some(false);
    config.openai_compatible.reasoning_effort = Some(effort.into());
    config
}

// Record at ModelClient dispatch, not the preview hook: ordinary unchanged
// retries intentionally reuse an assembled request without another preview.
struct RetryWireModel {
    pending: std::rc::Rc<PendingRouteCell>,
    edit: Option<(usize, ModelServiceConfig, Vec<ModelServiceConfig>)>,
    errors: VecDeque<&'static str>,
    sent: Vec<(String, u64, String, bool)>,
}

impl ModelClient for RetryWireModel {
    fn call_model(
        &mut self,
        _: &ModelServiceConfig,
        _: &str,
        _: &Path,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        panic!("expected a formal interaction")
    }

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        audit: &Path,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let body = crate::prepare_model_interaction_http_request(config, request)
            .model_request
            .body;
        self.sent.push((
            config.interaction.model_endpoint_id.clone().unwrap(),
            config.interaction.model_route_revision,
            body["reasoning"]["effort"].as_str().unwrap().into(),
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "reason_effort"),
        ));
        if self
            .edit
            .as_ref()
            .is_some_and(|(index, ..)| *index == self.sent.len())
        {
            let (_, primary, chain) = self.edit.take().unwrap();
            *self.pending.borrow_mut() = Some((primary, chain));
        }
        if let Some(error) = self.errors.pop_front() {
            return Err(error.into());
        }
        NativeFinishModel.call_model(config, &request.rendered_prompt, audit, cancelled)
    }
}

fn run_retry_wire(
    ui: &mut RouteSwapUi,
    mut chain: Vec<ModelServiceConfig>,
    edit: Option<(usize, ModelServiceConfig, Vec<ModelServiceConfig>)>,
    errors: impl IntoIterator<Item = &'static str>,
) -> RetryWireModel {
    let dir = tmp_dir("retry_wire");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut model = RetryWireModel {
        pending: ui.pending.clone(),
        edit,
        errors: errors.into_iter().collect(),
        sent: Vec::new(),
    };
    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut retry_reasoning_endpoint("A", 1, "medium", true),
        &mut chain,
        TurnInput {
            input: "finish",
            session: "retry_wire",
            audit_file: &dir.join("audit.json"),
            runtime: "test",
            run_bash_target: "test_machine",
            additional_context: None,
            images: &[],
        },
        ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "Native summary delivered early.");
    let _ = fs::remove_dir_all(dir);
    model
}

#[test]
fn retry_refresh_uses_edited_standby_even_on_final_strike() {
    let quota = "model_http_429: rate limited";
    for edit_at in [1, 3] {
        let mut ui = RouteSwapUi::default();
        let model = run_retry_wire(
            &mut ui,
            vec![retry_reasoning_endpoint("B", 1, "high", true)],
            Some((
                edit_at,
                retry_reasoning_endpoint("A", 2, "medium", true),
                vec![retry_reasoning_endpoint("B", 2, "low", false)],
            )),
            [quota; 3],
        );
        assert_eq!(ui.retry_numbers, [1, 2]);
        assert_eq!(ui.previews, 2, "unchanged A should not be reassembled");
        assert_eq!(ui.switched, [("B".into(), 2)]);
        assert_eq!(model.sent.len(), 4);
        for (index, (id, generation, effort, tool)) in model.sent[..3].iter().enumerate() {
            assert_eq!((id.as_str(), effort.as_str(), *tool), ("A", "medium", true));
            assert_eq!(*generation, if index < edit_at { 1 } else { 2 });
        }
        assert_eq!(model.sent[3], ("B".into(), 2, "low".into(), false));
    }
}

#[test]
fn retry_refresh_rebuilds_same_endpoint_without_clearing_quota_or_strikes() {
    let quota = "model_http_429: rate limited";
    let mut next = retry_reasoning_endpoint("A", 2, "high", false);
    next.interaction.reasoning_selection_revision = 7;
    let mut ui = RouteSwapUi {
        on_retry: Some((next, vec![retry_reasoning_endpoint("B", 2, "low", true)])),
        ..Default::default()
    };
    let model = run_retry_wire(
        &mut ui,
        vec![retry_reasoning_endpoint("B", 1, "low", true)],
        None,
        [quota; 3],
    );
    assert_eq!(ui.retry_numbers, [1, 2]);
    assert_eq!(ui.switched, [("B".into(), 2)]);
    assert!(ui.waiting.contains(&("high".into(), 7, true)));
    assert!(!ui.waiting.contains(&("high".into(), 7, false)));
    assert_eq!(
        model.sent,
        [
            ("A".into(), 1, "medium".into(), true),
            ("A".into(), 2, "high".into(), false),
            ("A".into(), 2, "high".into(), false),
            ("B".into(), 2, "low".into(), true),
        ]
    );
}

#[test]
fn retry_refresh_single_endpoint_uses_remaining_budget_not_another_hundred() {
    let mut ui = RouteSwapUi::default();
    let budget = model_system_retry_policy().max_attempts;
    let model = run_retry_wire(
        &mut ui,
        vec![],
        Some((2, retry_reasoning_endpoint("A", 2, "low", false), vec![])),
        std::iter::repeat_n("model_network_error: reset", budget as usize),
    );
    assert_eq!(ui.retry_numbers, (1..=budget).collect::<Vec<_>>());
    assert_eq!(model.sent.len(), budget as usize + 1);
    assert_eq!(model.sent[2], ("A".into(), 2, "low".into(), false));
    assert!(ui.switched.is_empty());
}

#[test]
fn retry_refresh_does_not_walk_a_transient_head_twice() {
    let transient = "model_http_503: unavailable";
    let mut ui = RouteSwapUi::default();
    let route = |id, rev| retry_reasoning_endpoint(id, rev, "medium", true);
    // First failure skips A immediately. Editing B must not replay A on
    // B's tenth strike, even when the saved chain still lists A before C.
    for edit_at in [2, 11] {
        let model = run_retry_wire(
            &mut ui,
            vec![route("B", 1), route("C", 1)],
            Some((
                edit_at,
                retry_reasoning_endpoint("B", 2, "high", false),
                vec![route("A", 2), route("C", 2)],
            )),
            std::iter::once("missing_api_key").chain([transient; 10]),
        );
        assert_eq!(model.sent.len(), 12);
        assert!(model.sent[1..11].iter().all(|call| call.0 == "B"));
        assert_eq!(model.sent[11], ("C".into(), 2, "medium".into(), true));
        assert_eq!(ui.retry_numbers, (1..10).collect::<Vec<_>>());
        ui = RouteSwapUi::default();
    }
}

#[test]
fn retry_refresh_unavailable_tail_honors_new_standby_or_explicit_pick() {
    for explicit in [false, true] {
        let mut ui = RouteSwapUi::default();
        let mut c = retry_reasoning_endpoint("C", 2, "high", false);
        let pick = crate::PreferredEndpointAttempt::default();
        let edit = if explicit {
            c.interaction.preferred_attempt = Some(pick.clone());
            (2, c, vec![])
        } else {
            // B was the last remaining endpoint. The updated preference list
            // still includes A, but it was already tried before B.
            (
                2,
                retry_reasoning_endpoint("B", 2, "medium", true),
                vec![retry_reasoning_endpoint("A", 2, "medium", true), c],
            )
        };
        let model = run_retry_wire(
            &mut ui,
            vec![retry_reasoning_endpoint("B", 1, "medium", true)],
            Some(edit),
            ["missing_api_key"; 2],
        );
        assert_eq!(
            model.sent,
            [
                ("A".into(), 1, "medium".into(), true),
                ("B".into(), 1, "medium".into(), true),
                ("C".into(), 2, "high".into(), false),
            ]
        );
        assert_eq!(ui.switched, [("B".into(), 1), ("C".into(), 2)]);
        assert!(ui.retry_numbers.is_empty());
        assert_eq!(pick.is_pending(), !explicit);
    }
}

#[test]
fn retry_refresh_removed_or_cooling_standby_keeps_single_route_budget() {
    for (edit_at, had_standby) in [(1, false), (3, true)] {
        let mut cooled = retry_reasoning_endpoint("D", 2, "low", false);
        cooled.interaction.rate_limit_cooldown = true;
        let mut ui = RouteSwapUi::default();
        let model = run_retry_wire(
            &mut ui,
            if had_standby {
                vec![retry_reasoning_endpoint("B", 1, "high", true)]
            } else {
                vec![]
            },
            Some((
                edit_at,
                retry_reasoning_endpoint("A", 2, "high", false),
                vec![cooled],
            )),
            ["model_http_429: rate limited"; 4],
        );
        assert_eq!(ui.retry_numbers, [1, 2, 3, 4]);
        assert_eq!(model.sent[4], ("A".into(), 2, "high".into(), false));
        assert!(ui.switched.is_empty());
    }
}

#[test]
fn retry_refresh_bounds_batches_separately_and_scopes_protocol_rejections() {
    let mut routes = RoundRetryRoutes::default();
    let mut ui = RouteSwapUi::default();
    let mut active = retry_reasoning_endpoint("A", 1, "medium", true);
    let mut chain = vec![];
    let mut retry = RetryProgress {
        attempt: 9,
        parallel_tool_control_omitted: true,
        reasoning_input_rejected: true,
        ..Default::default()
    };
    for index in 0..=RoundRetryRoutes::LIMIT {
        let mut next = active.clone();
        next.interaction.model_route_revision += 1;
        match index {
            0 => next.interaction.reasoning_selection_revision += 1,
            1 => next.model = "changed-model".into(),
            _ => {}
        }
        *ui.pending.borrow_mut() = Some((next, vec![]));
        let rebuilt = routes.refresh_current(&mut ui, &mut active, &mut chain, "test", &mut retry);
        assert_eq!(rebuilt, index < 2);
        assert_eq!(retry.attempt, 9);
        assert_eq!(retry.parallel_tool_control_omitted, index == 0);
        assert_eq!(retry.reasoning_input_rejected, index == 0);
        assert_eq!(
            ui.pending.borrow().is_some(),
            index == RoundRetryRoutes::LIMIT
        );
    }
    assert_eq!(routes.changes, 0);
    let selected = retry_endpoint("C", true);
    *ui.pending.borrow_mut() = Some((selected.clone(), vec![]));
    assert!(routes.adopt(
        &mut ui,
        &mut active,
        &mut chain,
        RetryRouteTrigger::BeforeDispatch,
        "test"
    ));
    assert_eq!(active, selected);
    assert!(active.interaction.has_pending_preference());
}

#[test]
fn preferred_retry_during_backoff_uses_latest_pick_and_keeps_transient_standbys() {
    for (error, with_standby) in [
        ("model_http_503: unavailable", true),
        ("model_network_error: reset", false),
    ] {
        let mut active = retry_endpoint("A", false);
        let b = retry_endpoint("B", true);
        let c = retry_endpoint("C", true);
        let expected = vec![retry_endpoint("B", false), active.clone()];
        let mut chain = if with_standby {
            expected[..1].to_vec()
        } else {
            vec![]
        };
        let mut ui = RouteSwapUi {
            on_retry: Some((b.clone(), vec![active.clone()])),
            on_applied: Some((c.clone(), expected.clone())),
            ..Default::default()
        };
        let calls = run_retry_routes(&mut active, &mut chain, &mut ui, [error]);
        assert_eq!((ui.retries, ui.previews, calls.len()), (1, 2, 2));
        assert_eq!(calls[1].interaction.model_endpoint_id.as_deref(), Some("C"));
        assert!(b.interaction.has_pending_preference());
        assert!(!c.interaction.has_pending_preference());
        assert_eq!(chain, expected);
    }
}

#[test]
fn preferred_retry_rechecks_an_unsent_pick_for_refresh_removal_or_unbind() {
    for scenario in ["refresh", "remove", "unbind"] {
        let mut b = retry_endpoint("B", true);
        b.interaction.model_route_revision = 1;
        let replacement = match scenario {
            "refresh" => {
                let mut refreshed = b.clone();
                refreshed.interaction.model_route_revision = 2;
                refreshed.model = "new-model".into();
                refreshed
            }
            "remove" => retry_endpoint("C", false),
            _ => test_config(),
        };
        let mut active = retry_endpoint("A", false);
        let mut ui = RouteSwapUi {
            on_retry: Some((b.clone(), vec![])),
            on_preview: Some((2, replacement.clone())),
            ..Default::default()
        };
        let calls = run_retry_routes(
            &mut active,
            &mut vec![],
            &mut ui,
            ["model_http_503: unavailable"],
        );
        assert_eq!(calls.len(), 2);
        let sent = &calls[1];
        assert_eq!(
            sent.interaction.model_endpoint_id,
            replacement.interaction.model_endpoint_id
        );
        assert_eq!(
            sent.interaction.model_route_revision,
            replacement.interaction.model_route_revision
        );
        assert_eq!(sent.model, replacement.model);
        assert_eq!(
            b.interaction.has_pending_preference(),
            scenario != "refresh"
        );
    }
}

#[test]
fn preferred_retry_rechecks_first_dispatch_during_ordinary_assembly() {
    let mut active = retry_endpoint("A", false);
    let mut ui = RouteSwapUi {
        on_preview: Some((1, retry_endpoint("B", true))),
        ..Default::default()
    };
    let calls = run_retry_routes(&mut active, &mut vec![], &mut ui, []);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].interaction.model_endpoint_id.as_deref(), Some("B"));
}

#[test]
fn preferred_retry_transient_final_strike_keeps_quota_exhausted_refresh_out() {
    let mut active = retry_endpoint("B", true);
    let mut chain = vec![retry_endpoint("A", false), retry_endpoint("C", false)];
    let mut ui = RouteSwapUi {
        on_preview: Some((2, active.clone())),
        ..Default::default()
    };
    let quota = "model_http_429: rate limited";
    let transient = "model_http_503: unavailable";
    let attempts = |error: &'static str| {
        std::iter::repeat_n(error, model_failover_failure_threshold(error) as usize)
    };
    let calls = run_retry_routes(
        &mut active,
        &mut chain,
        &mut ui,
        attempts(quota).chain(attempts(transient)),
    );
    let mut endpoints: Vec<_> = calls
        .iter()
        .map(|config| config.interaction.model_endpoint_id.as_deref())
        .collect();
    endpoints.dedup();
    assert_eq!(endpoints, [Some("B"), Some("A"), Some("C")]);
    assert!(ui.pending.borrow().is_some());
}

#[test]
fn preferred_retry_does_not_spend_a_cancelled_dispatch() {
    let dir = tmp_dir("cancel_preferred");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut active = retry_endpoint("A", true);
    let mut ui = RouteSwapUi {
        cancel_before_dispatch: true,
        ..Default::default()
    };
    let mut model = ReplayModel::new([]);
    let outcome = run_session_turn_with_model_client_and_failover(
        &mut core,
        &mut active,
        &mut Vec::new(),
        TurnInput {
            input: "say ok",
            session: "cancel_preferred",
            audit_file: &dir.join("audit.json"),
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.stop_reason, Some(TurnStopReason::CancelledByUser));
    assert_eq!(ui.previews, 1);
    assert!(model.prompts.is_empty());
    assert!(active.interaction.has_pending_preference());
    let _ = fs::remove_dir_all(dir);
}

struct ReasoningRejectThenSucceedModel {
    continuations: Vec<bool>,
}

impl ModelClient for ReasoningRejectThenSucceedModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        Err("unexpected_non_streaming_call".to_string())
    }

    fn call_model_interaction_streaming(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
        _on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        let has_continuation = request
            .native_exchanges
            .first()
            .and_then(|exchange| exchange.calls.first())
            .map(|call| call.assistant_continuation.is_some())
            .unwrap_or(false);
        self.continuations.push(has_continuation);
        if self.continuations.len() == 1 {
            return Err("model_http_400: unknown parameter: reasoning_content".to_string());
        }
        Ok(LlmResponse {
            tool_calls: vec![crate::NativeToolCall {
                assistant_continuation: None,
                id: "call_finish_downgrade".to_string(),
                name: "task_finished".to_string(),
                arguments: serde_json::json!({"summary": "downgraded retry finished"}),
                raw_arguments: String::new(),
            }],
            content: String::new(),
            model_name: config.model.clone(),
            usage: usage(100, 10),
            truncated: false,
        })
    }
}

#[test]
fn reasoning_content_rejection_downgrades_and_retries_without_the_field() {
    let dir = tmp_dir("reasoning_reject_downgrade");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let mut config = test_config();
    config.interaction.tool_call_mode = crate::ToolCallMode::Native;

    // Seed one completed native exchange carrying the continuation metadata a
    // reasoning-preserving catalog entry would replay on the next request.
    core.append_delta(vec![("user_question".to_string(), "seed".to_string())]);
    core.native_exchanges.push(crate::NativeExchange {
        delta_id: core.deltas[0].delta_id.clone(),
        assistant_text: String::new(),
        calls: vec![crate::NativeToolCall {
            assistant_continuation: Some(crate::AssistantContinuation {
                catalog_id: String::new(),
                model: "test-model".to_string(),
                reasoning_content: "SECRET CONTINUATION".to_string(),
            }),
            id: "call_seed".to_string(),
            name: "self_tool".to_string(),
            arguments: serde_json::json!({"type": "cwd"}),
            raw_arguments: String::new(),
        }],
        results: Vec::new(),
    });

    let mut model = ReasoningRejectThenSucceedModel {
        continuations: Vec::new(),
    };
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "answer in one shot",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );

    // First attempt carried the continuation, the provider rejected it, and
    // the immediate retry succeeded without the field.
    assert_eq!(model.continuations, vec![true, false]);
    assert_eq!(outcome.text, "downgraded retry finished");
    // The downgrade is latched for the rest of the session.
    assert!(!core.reasoning_input_supported);
    let _ = fs::remove_dir_all(dir);
}

fn work_file_pointer() -> &'static str {
    "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update this file occasionally to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content."
}

fn work_file_block(version: &str) -> String {
    format!(
        "{}\n\n[BEGIN SESSION INSTRUCTION file=\"/mem/sessions/6lal8v/Timem.md\"]\n## Active work\n- {}\n[END SESSION INSTRUCTION]",
        work_file_pointer(),
        version
    )
}

#[test]
fn session_work_file_changed_content_updates_block_without_repeating_pointer() {
    let dir = tmp_dir("work_file_changed_visible");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let block_a = work_file_block("first version");
    let block_b = work_file_block("second version");
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"first"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"second"}"#,
            1_100,
            false,
        )),
    ]);

    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn one",
            session: "work_file_changed_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block_a.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(first.text, "first");

    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn two",
            session: "work_file_changed_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block_b.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(second.text, "second");

    let second_prompt = &model.prompts[1];
    assert_eq!(
        second_prompt
            .matches("Session work file: /mem/sessions/6lal8v/Timem.md")
            .count(),
        1,
        "a content update must not repeat the pointer line: {second_prompt}"
    );
    assert!(
        second_prompt.contains("second version"),
        "changed work file content must be admitted: {second_prompt}"
    );
    assert!(
        !second_prompt.contains("first version"),
        "a superseded work file must leave the model request: {second_prompt}"
    );
    assert_eq!(
        second_prompt.matches("[BEGIN SESSION INSTRUCTION").count(),
        1,
        "a changed content version replaces its one resident block: {second_prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_pointer_is_injected_once_without_content() {
    let dir = tmp_dir("work_file_pointer_only");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let pointer = work_file_pointer();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"first"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"second"}"#,
            1_100,
            false,
        )),
    ]);

    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn one",
            session: "work_file_pointer_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(pointer),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(first.text, "first");

    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn two",
            session: "work_file_pointer_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(pointer),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(second.text, "second");

    let second_prompt = &model.prompts[1];
    assert_eq!(
        second_prompt
            .matches("Session work file: /mem/sessions/6lal8v/Timem.md")
            .count(),
        1,
        "a pointer-only work file must not repeat on every turn: {second_prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_is_reinjected_after_context_clear() {
    let dir = tmp_dir("work_file_clear_reinject");
    let audit = dir.join("audit.json");
    let block = work_file_block("clear version");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"first"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"second"}"#,
            1_100,
            false,
        )),
    ]);

    let first = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn one",
            session: "work_file_clear_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(first.text, "first");

    core.clear_dynamic_context();

    let second = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "turn two",
            session: "work_file_clear_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(second.text, "second");

    let second_prompt = &model.prompts[1];
    assert_eq!(
        second_prompt.matches("[BEGIN SESSION INSTRUCTION").count(),
        1,
        "a cleared context must receive the work file once: {second_prompt}"
    );
    assert_eq!(
        second_prompt
            .matches("Session work file: /mem/sessions/6lal8v/Timem.md")
            .count(),
        1,
        "a cleared context must receive the pointer once: {second_prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_restored_context_is_not_duplicated() {
    let dir = tmp_dir("work_file_restore_dedupe");
    let audit = dir.join("audit.json");
    let block = work_file_block("restored version");
    let mut original = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut original_model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"origin"}"#,
        1_000,
        false,
    ))]);

    let origin = run_session_turn_with_model_client(
        &mut original,
        &mut config,
        TurnInput {
            input: "origin turn",
            session: "work_file_restore_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut original_model,
    );
    assert_eq!(origin.text, "origin");

    let snapshot = original.export_dynamic_context();
    let mut restored = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    restored.import_dynamic_context(snapshot);
    let mut restored_model = ReplayModel::new([Ok(llm(
        r#"{"status":"ALL_FINISHED","final_answer":"restored"}"#,
        1_100,
        false,
    ))]);

    let resumed = run_session_turn_with_model_client(
        &mut restored,
        &mut config,
        TurnInput {
            input: "restored turn",
            session: "work_file_restore_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut restored_model,
    );
    assert_eq!(resumed.text, "restored");

    let prompt = &restored_model.prompts[0];
    assert_eq!(
        prompt.matches("[BEGIN SESSION INSTRUCTION").count(),
        1,
        "a restored copy must suppress the incoming duplicate: {prompt}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_compaction_reinjects_latest_accepted_version() {
    let dir = tmp_dir("work_file_compact_latest");
    let audit = dir.join("audit.json");
    let block_a = work_file_block("first version");
    let block_b = work_file_block("second version");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut model = ReplayModel::new([
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"setup"}"#,
            1_000,
            false,
        )),
        Ok(llm(
            r#"{"free_talk":"整理上下文。","context_compress":{"summary":"保留工作文件要点。","keywords":"checkpoint keywords"}}"#,
            3_000,
            false,
        )),
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"compacted"}"#,
            1_300,
            false,
        )),
    ]);

    let setup = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "setup turn",
            session: "work_file_compact_latest_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block_a.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(setup.text, "setup");

    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "compact turn",
            session: "work_file_compact_latest_session",
            audit_file: &audit,
            runtime: "timem_web",
            run_bash_target: "user_local_machine",
            additional_context: Some(block_b.as_str()),
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "compacted");
    assert!(
        model.prompts[2].contains("second version"),
        "compaction must re-inject the latest accepted work file: {}",
        model.prompts[2]
    );
    let pointer_count = model.prompts[2]
        .matches("Session work file: /mem/sessions/6lal8v/Timem.md")
        .count()
        + model.prompts[2]
            .matches("session work file: /mem/sessions/6lal8v/Timem.md")
            .count();
    assert_eq!(
        pointer_count, 1,
        "compaction must not duplicate the work-file pointer: {}",
        model.prompts[2]
    );
    let _ = fs::remove_dir_all(dir);
}

const STATIC_INSTRUCTION_MARKER: &str = "unique_static_instruction_marker_7c1d";
const STATIC_WORK_FILE_MARKER: &str = "unique_static_work_file_marker_7c1d";
const STATIC_TOOL_REPO_MARKER: &str = "unique_static_tool_repo_marker_7c1d";
const STATIC_WORKER_ROLE_MARKER: &str = "unique_static_worker_role_marker_7c1d";
const DYNAMIC_UPLOAD_MARKER: &str = "unique_dynamic_upload_marker_7c1d";
const DYNAMIC_IMAGE_MARKER: &str = "unique_dynamic_image_marker_7c1d";

fn static_runtime_context() -> String {
    format!(
        "work_directory_instructions:\nThese instructions were loaded from files in the current working directory. Follow them while working in that directory.\n\n[BEGIN PROJECT INSTRUCTION file=\"AGENTS.md\" directory=\"/tmp/project\"]\n{STATIC_INSTRUCTION_MARKER}\n[END PROJECT INSTRUCTION file=\"AGENTS.md\"]\n\n\
Session work file: /mem/sessions/static/Timem.md. You SHOULD update this file occasionally to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.\n\n[BEGIN SESSION INSTRUCTION file=\"/mem/sessions/static/Timem.md\"]\n{STATIC_WORK_FILE_MARKER}\n[END SESSION INSTRUCTION]\n\n\
uploaded files:\n{DYNAMIC_UPLOAD_MARKER}\n\n\
The user attached image file(s): {DYNAMIC_IMAGE_MARKER}\n\n\
TIMEM_WORKER_ROLE_CONTEXT: {{\"name\":\"Reviewer\",\"description\":\"{STATIC_WORKER_ROLE_MARKER}\"}}\n\n\
Previously accumulated reusable scripts are available at: /tmp/tools\n{STATIC_TOOL_REPO_MARKER}\nThe tool directories have semantic names."
    )
}

fn begin_turn_prompt(core: &mut AgentCore, input: &str, context: &str) -> String {
    match core.begin_turn(input, Some(context)) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected NeedModel, got {other:?}"),
    }
}

fn work_file_pointer_count(prompt: &str, path: &str) -> usize {
    prompt
        .matches(&format!("Session work file: {path}"))
        .count()
        + prompt
            .matches(&format!("session work file: {path}"))
            .count()
}

#[test]
fn static_runtime_context_is_one_anchor_per_visible_context() {
    let dir = tmp_dir("static_runtime_anchor");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = static_runtime_context();

    let first = begin_turn_prompt(&mut core, "first", &context);
    assert_eq!(
        first.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "{first}"
    );
    assert_eq!(
        work_file_pointer_count(&first, "/mem/sessions/static/Timem.md"),
        1,
        "{first}"
    );
    assert_eq!(first.matches(STATIC_WORK_FILE_MARKER).count(), 1, "{first}");
    assert_eq!(first.matches(STATIC_TOOL_REPO_MARKER).count(), 1, "{first}");
    assert_eq!(
        first.matches(STATIC_WORKER_ROLE_MARKER).count(),
        1,
        "{first}"
    );
    assert_eq!(first.matches(DYNAMIC_UPLOAD_MARKER).count(), 1, "{first}");
    assert_eq!(first.matches(DYNAMIC_IMAGE_MARKER).count(), 1, "{first}");

    let second = begin_turn_prompt(&mut core, "second", &context);
    assert_eq!(
        second.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "work instructions must not repeat: {second}"
    );
    assert_eq!(
        work_file_pointer_count(&second, "/mem/sessions/static/Timem.md"),
        1,
        "the work-file pointer must not repeat: {second}"
    );
    assert_eq!(
        second.matches(STATIC_WORK_FILE_MARKER).count(),
        1,
        "the unchanged work-file block must not repeat: {second}"
    );
    assert_eq!(
        second.matches(STATIC_TOOL_REPO_MARKER).count(),
        1,
        "the tool-repo hint must not repeat: {second}"
    );
    assert_eq!(
        second.matches(STATIC_WORKER_ROLE_MARKER).count(),
        2,
        "each submission owns its full role: {second}"
    );
    assert_eq!(
        second.matches("(also used in the above)").count(),
        0,
        "roles cannot depend on earlier history: {second}"
    );
    assert_eq!(
        second.matches(DYNAMIC_UPLOAD_MARKER).count(),
        2,
        "per-turn uploaded-file context must still ride every turn: {second}"
    );
    assert_eq!(
        second.matches(DYNAMIC_IMAGE_MARKER).count(),
        2,
        "per-turn image context must still ride every turn: {second}"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn large_instruction_and_work_file_deltas_bypass_the_tool_result_gate() {
    let dir = tmp_dir("instruction_delta_beyond_tool_budget");
    let mut core = test_core("STATIC", test_profile(), &dir);
    // Several selected instruction files legitimately exceed the per-tool-output
    // budget (default 16 KiB, hard cap 30 KiB). The injected delta rides the
    // plain `runtime_note` kind exactly so the tool-result gate never applies;
    // its only bounds are the loader's per-file cap and context dedupe.
    let instruction_filler = "a".repeat(32 * 1024);
    let work_file_filler = "b".repeat(18 * 1024);
    let context = format!(
        "work_directory_instructions:\nThese instructions were loaded from Claude/Codex-compatible instruction files for the current working directory. Follow them while working in that directory.\n\n\
         [BEGIN PROJECT INSTRUCTION file=\"AGENTS.md\" directory=\"/tmp/project\"]\n{STATIC_INSTRUCTION_MARKER}\n{instruction_filler}\nINSTRUCTION_TAIL_MARKER_9q\n[END PROJECT INSTRUCTION file=\"AGENTS.md\"]\n\n\
         Session work file: /mem/sessions/large/Timem.md. You SHOULD update this file occasionally to maintain your long-task ability.\n\n\
         [BEGIN SESSION INSTRUCTION file=\"/mem/sessions/large/Timem.md\"]\n{STATIC_WORK_FILE_MARKER}\n{work_file_filler}\nWORK_FILE_TAIL_MARKER_8w\n[END SESSION INSTRUCTION]"
    );
    let prompt = begin_turn_prompt(&mut core, "first", &context);
    assert!(
        prompt.contains(&instruction_filler),
        "instruction content beyond the tool-output budget must reach the model"
    );
    assert!(
        prompt.contains("INSTRUCTION_TAIL_MARKER_9q"),
        "the instruction delta tail must not be clipped"
    );
    assert!(
        prompt.contains(&work_file_filler),
        "session work-file content beyond the tool-output budget must reach the model"
    );
    assert!(
        prompt.contains("WORK_FILE_TAIL_MARKER_8w"),
        "the session work-file delta tail must not be clipped"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn static_runtime_context_is_reanchored_after_context_clear() {
    let dir = tmp_dir("static_runtime_clear");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = static_runtime_context();

    let _ = begin_turn_prompt(&mut core, "first", &context);
    core.clear_dynamic_context();
    let prompt = begin_turn_prompt(&mut core, "after clear", &context);

    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        work_file_pointer_count(&prompt, "/mem/sessions/static/Timem.md"),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORK_FILE_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_TOOL_REPO_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORKER_ROLE_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(prompt.matches(DYNAMIC_UPLOAD_MARKER).count(), 1, "{prompt}");
    assert_eq!(prompt.matches(DYNAMIC_IMAGE_MARKER).count(), 1, "{prompt}");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn static_runtime_context_survives_restore_without_duplicates() {
    let dir = tmp_dir("static_runtime_restore");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = static_runtime_context();

    let _ = begin_turn_prompt(&mut core, "first", &context);
    let snapshot = core.export_dynamic_context();
    let mut restored = test_core("STATIC", test_profile(), &dir);
    restored.import_dynamic_context(snapshot);
    let prompt = begin_turn_prompt(&mut restored, "second", &context);

    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        work_file_pointer_count(&prompt, "/mem/sessions/static/Timem.md"),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORK_FILE_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_TOOL_REPO_MARKER).count(),
        1,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORKER_ROLE_MARKER).count(),
        2,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches("(also used in the above)").count(),
        0,
        "{prompt}"
    );
    // Restored context still carries the first turn's per-turn notes; the
    // new turn adds one more copy. They must not be collapsed like anchors.
    assert_eq!(prompt.matches(DYNAMIC_UPLOAD_MARKER).count(), 2, "{prompt}");
    assert_eq!(prompt.matches(DYNAMIC_IMAGE_MARKER).count(), 2, "{prompt}");

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tool_repo_hint_is_injected_once_per_visible_context() {
    let dir = tmp_dir("tool_repo_hint_once");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = "Previously accumulated reusable scripts are available at: /tmp/tools\nunique_tool_repo_marker_9f3a\nThe tool directories have semantic names.";

    let first = begin_turn_prompt(&mut core, "first", context);
    assert_eq!(first.matches("unique_tool_repo_marker_9f3a").count(), 1);
    let second = begin_turn_prompt(&mut core, "second", context);
    assert_eq!(
        second.matches("unique_tool_repo_marker_9f3a").count(),
        1,
        "{second}"
    );

    core.clear_dynamic_context();
    let after_clear = begin_turn_prompt(&mut core, "third", context);
    assert_eq!(
        after_clear.matches("unique_tool_repo_marker_9f3a").count(),
        1,
        "{after_clear}"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dynamic_upload_after_work_instructions_is_not_swallowed_by_trailing_marker() {
    let dir = tmp_dir("work_instruction_trailing_marker");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = format!(
        "work_directory_instructions:\nThese instructions were loaded from files in the current working directory. Follow them while working in that directory.\n\n[BEGIN PROJECT INSTRUCTION file=\"AGENTS.md\" directory=\"/tmp/project\"]\n{STATIC_INSTRUCTION_MARKER}\n[END PROJECT INSTRUCTION file=\"AGENTS.md\"]\n\nuploaded files:\n{DYNAMIC_UPLOAD_MARKER}\n[END PROJECT INSTRUCTION file=\"uploaded.md\"]"
    );

    let first = begin_turn_prompt(&mut core, "first", &context);
    assert_eq!(
        first.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "the project instruction must be present: {first}"
    );
    assert_eq!(
        first.matches(DYNAMIC_UPLOAD_MARKER).count(),
        1,
        "the uploaded file must be present: {first}"
    );

    let second = begin_turn_prompt(&mut core, "second", &context);
    assert_eq!(
        second.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "the project instruction must stay one-time: {second}"
    );
    assert_eq!(
        second.matches(DYNAMIC_UPLOAD_MARKER).count(),
        2,
        "a trailing marker inside an uploaded file must not swallow the new dynamic context: {second}"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn removed_static_context_is_not_resurrected_by_compaction() {
    let dir = tmp_dir("static_runtime_removed");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.update_session_work_file(Some("/mem/sessions/static/Timem.md".to_string()));
    let context = static_runtime_context();
    let _ = begin_turn_prompt(&mut core, "first", &context);

    // The Host explicitly removes the work file and sends only dynamic
    // context. None of the previous static anchors may survive compaction.
    core.update_session_work_file(None);
    let next_context = format!("uploaded files:\n{DYNAMIC_UPLOAD_MARKER}");
    let _ = begin_turn_prompt(&mut core, "second", &next_context);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);

    let step = core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop removed static context","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    ));
    let prompt = match step {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    for marker in [
        STATIC_INSTRUCTION_MARKER,
        STATIC_WORK_FILE_MARKER,
        STATIC_TOOL_REPO_MARKER,
        STATIC_WORKER_ROLE_MARKER,
    ] {
        assert!(
            !prompt.contains(marker),
            "removed static anchor {marker} was resurrected: {prompt}"
        );
    }
    assert!(
        !prompt.contains("/mem/sessions/static/Timem.md"),
        "removed work-file path was resurrected: {prompt}"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_work_file_pointer_path_parses_iterative_condense_copy() {
    // The pointer line's path/body boundary is ". You SHOULD "; the
    // iterative-condense copy (dfe2e87e) and the older occasional-update
    // copy must both parse, or pointer dedup silently breaks.
    let iterative = "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update/condense this file iteratively and keep only valid info, to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.";
    assert_eq!(
        crate::session_work_file_pointer_path(iterative),
        Some("/mem/sessions/6lal8v/Timem.md")
    );
    let legacy = "Session work file: /mem/sessions/6lal8v/Timem.md. You SHOULD update this file occasionally to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.";
    assert_eq!(
        crate::session_work_file_pointer_path(legacy),
        Some("/mem/sessions/6lal8v/Timem.md")
    );
}

#[test]
fn host_load_failure_marker_keeps_the_instruction_anchor_across_compaction() {
    // Root cause of the lost CLAUDE.md/AGENTS.md: the Host omitted the block
    // from a turn-start supporting context (transient read failure), which
    // cleared the compaction anchor for the rest of a multi-hour turn. The
    // marker tells Core "not a removal", so the last accepted block survives.
    let dir = tmp_dir("instruction_anchor_marker");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let context = static_runtime_context();
    let first = begin_turn_prompt(&mut core, "first", &context);
    assert_eq!(first.matches(STATIC_INSTRUCTION_MARKER).count(), 1);

    // The block is still visible from turn one, but the Host could not load
    // it for turn two and says so explicitly.
    let marker = crate::work_instructions_unavailable_note(
        "read_work_instruction_failed:/p/CLAUDE.md: denied",
    );
    let second = begin_turn_prompt(&mut core, "second", &marker);
    assert_eq!(
        second.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "no duplicate: {second}"
    );
    assert!(
        second.contains(crate::WORK_INSTRUCTIONS_UNAVAILABLE_PREFIX),
        "the load failure must be visible to the model: {second}"
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop old slices","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "compaction must re-inject the anchored block exactly once: {prompt}"
    );

    // A second compaction in the same turn keeps re-injecting it.
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop again","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "the second compaction must still carry the block: {prompt}"
    );

    // A later explicit removal (no block, no marker) still wins.
    let third = begin_turn_prompt(&mut core, "third", "uploaded files: only");
    assert!(
        !third.contains(STATIC_INSTRUCTION_MARKER),
        "deselection must clear the resident before compression"
    );
    assert!(!third.contains(crate::WORK_INSTRUCTIONS_UNAVAILABLE_PREFIX));
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop removed","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    assert!(
        !prompt.contains(STATIC_INSTRUCTION_MARKER),
        "removed static context was resurrected: {prompt}"
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn partial_supplement_context_keeps_turn_start_anchors_across_compaction() {
    let dir = tmp_dir("repro_partial_supplement");
    let audit = dir.join("audit.json");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.update_session_work_file(Some("/mem/sessions/static/Timem.md".to_string()));
    let context = static_runtime_context();
    let first = begin_turn_prompt(&mut core, "first", &context);
    assert_eq!(first.matches(STATIC_INSTRUCTION_MARKER).count(), 1);

    // A mid-turn user supplement that only carries attachments (the Host's
    // `uploaded_context + role_context`), like a screenshot sent while the
    // model is working.
    let step = core.append_user_supplements_with_context_and_audit(
        [crate::UserSupplement::new(
            "see the attached file",
            Some(format!("uploaded files:\n{DYNAMIC_UPLOAD_MARKER}_2")),
        )],
        &audit,
        "repro_partial",
        "turn_1",
    );
    assert!(matches!(step, Some(CoreStep::NeedModel { .. })));
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop old slices","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "a partial supplement context must not clear the instruction anchor: {prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_TOOL_REPO_MARKER).count(),
        1,
        "a partial supplement context must not clear the tool-repo anchor: {prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORKER_ROLE_MARKER).count(),
        0,
        "the discarded submission owns its role: {prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_WORK_FILE_MARKER).count(),
        1,
        "{prompt}"
    );
    // The supplement's own text is ordinary history: a compaction that does
    // not keep it may discard it, which is unrelated to the anchors.

    // A supplement owns its role until that supplement is discarded.
    let step = core.append_user_supplements_with_context_and_audit(
        [crate::UserSupplement::new(
            "spawn a reviewer",
            Some(r#"TIMEM_WORKER_ROLE_CONTEXT: {"name":"Reviewer","description":"unique_second_role_marker_7c1d"}"#.to_string()),
        )],
        &audit,
        "repro_partial",
        "turn_1",
    );
    assert!(matches!(step, Some(CoreStep::NeedModel { .. })));
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop again","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    assert_eq!(
        prompt.matches(STATIC_WORKER_ROLE_MARKER).count(),
        0,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches("unique_second_role_marker_7c1d").count(),
        0,
        "{prompt}"
    );
    assert_eq!(
        prompt.matches(STATIC_INSTRUCTION_MARKER).count(),
        1,
        "{prompt}"
    );

    // The turn-start context is still authoritative: an explicit removal on
    // the next turn clears every anchor again.
    let next = begin_turn_prompt(&mut core, "second turn", "uploaded files: only");
    assert!(
        !next.contains(STATIC_INSTRUCTION_MARKER),
        "deselection must clear the resident before compression"
    );
    let prompt = match core.apply_model_response(llm(
        r#"{"context_compress":{"summary":"drop removed","keywords":"checkpoint keywords"}}"#,
        3_000,
        false,
    )) {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected model continuation, got {other:?}"),
    };
    for marker in [
        STATIC_INSTRUCTION_MARKER,
        STATIC_TOOL_REPO_MARKER,
        STATIC_WORKER_ROLE_MARKER,
    ] {
        assert!(
            !prompt.contains(marker),
            "turn-start removal must still win: {prompt}"
        );
    }

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mid_turn_supplement_images_reach_the_model_anchored_to_their_own_user_block() {
    // Regression (user feedback, session nkm3jo): a screenshot sent while the
    // model was working never became an image part. The model only saw the
    // filename in "uploaded files", called readfile on the jpg (rejected as
    // binary) and fell back to OCR. The supplement's images must ride inside
    // the user message that carries the supplement's text, on every later
    // round, without touching the turn-start image anchor.
    #[derive(Default)]
    struct Round {
        turn_anchor: Option<String>,
        supplement_groups: Vec<(String, usize)>,
        // text of every user message that carries an image part
        image_message_texts: Vec<String>,
    }
    struct SupplementImageUi {
        rounds: Vec<Round>,
        delivered: bool,
    }
    impl TurnUi for SupplementImageUi {
        fn on_model_api_request(
            &mut self,
            _round: u32,
            request: &crate::ModelInteractionRequest,
            api_payload: &serde_json::Value,
        ) {
            let messages = api_payload["messages"].as_array().expect("messages");
            let image_message_texts = messages
                .iter()
                .filter(|message| {
                    message["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(|part| part["type"] == "image_url"))
                })
                .map(|message| {
                    message["content"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|part| part["type"] == "text")
                        .map(|part| part["text"].as_str().unwrap_or("").to_string())
                        .collect::<String>()
                })
                .collect();
            self.rounds.push(Round {
                turn_anchor: request.images_delta_id.clone(),
                supplement_groups: request
                    .supplement_image_groups
                    .iter()
                    .map(|(delta, images)| (delta.clone(), images.len()))
                    .collect(),
                image_message_texts,
            });
        }
        fn drain_user_supplements_with_context(&mut self) -> Vec<crate::UserSupplement> {
            // The screenshot arrives after the first model request.
            if !self.delivered && !self.rounds.is_empty() {
                self.delivered = true;
                return vec![crate::UserSupplement::new(
                    "supplement-marker: look at this screenshot",
                    Some("uploaded files:\n- shot.jpg (/tmp/shot.jpg)".to_string()),
                )
                .with_images(vec![
                    crate::ModelImagePart::new("image/jpeg", "U1VQUA=="),
                    crate::ModelImagePart::new("image/jpeg", "U1VQUDI="),
                ])];
            }
            Vec::new()
        }
    }
    struct ThreeRoundsModel {
        prompts: Vec<String>,
    }
    impl ModelClient for ThreeRoundsModel {
        fn call_model(
            &mut self,
            _config: &ModelServiceConfig,
            prompt: &str,
            _audit_file: &std::path::Path,
            _should_cancel: &mut dyn FnMut() -> bool,
        ) -> Result<LlmResponse, String> {
            let _ = _should_cancel;
            self.prompts.push(prompt.to_string());
            Ok(match self.prompts.len() {
                1 | 2 => llm(
                    r#"{"free_talk":"working","working_still_action":[{"run_bash":{"cmd":"printf one"}}]}"#,
                    1_000,
                    false,
                ),
                _ => llm(
                    r#"{"status":"ALL_FINISHED","final_answer":"seen the mid-turn screenshot"}"#,
                    1_200,
                    false,
                ),
            })
        }
    }
    let dir = tmp_dir("supplement_images_anchor");
    let audit = dir.join("audit.json");
    let mut core = test_core(r#"{"role":"test static prompt"}"#, test_profile(), &dir);
    let mut config = test_config();
    let mut ui = SupplementImageUi {
        rounds: Vec::new(),
        delivered: false,
    };
    let mut model = ThreeRoundsModel {
        prompts: Vec::new(),
    };
    let turn_images = vec![crate::ModelImagePart::new("image/png", "VFVSTg==")];
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "start with one screenshot",
            session: "supplement_images_anchor",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &turn_images,
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "seen the mid-turn screenshot");
    assert!(ui.delivered, "the supplement must have been delivered");
    assert!(ui.rounds.len() >= 3, "rounds: {}", ui.rounds.len());

    // Round one: only the turn-start image, anchored to the turn's input.
    let first = &ui.rounds[0];
    assert!(first.turn_anchor.is_some());
    assert!(first.supplement_groups.is_empty(), "no supplement yet");
    assert_eq!(first.image_message_texts.len(), 1);
    assert!(first.image_message_texts[0].contains("start with one screenshot"));

    // Later rounds: the turn-start anchor is unchanged and the supplement's
    // two images sit inside the message that carries the supplement text.
    let anchor = first.turn_anchor.clone().unwrap();
    for round in &ui.rounds[1..] {
        assert_eq!(round.turn_anchor.as_deref(), Some(anchor.as_str()));
        assert_eq!(round.supplement_groups.len(), 1, "one anchored group");
        assert_eq!(round.supplement_groups[0].1, 2, "both supplement images");
        assert_eq!(round.image_message_texts.len(), 2, "two image messages");
        let supplement_text = round
            .image_message_texts
            .iter()
            .find(|text| text.contains("supplement-marker"))
            .expect("the supplement's own user message carries its images");
        assert!(
            supplement_text.contains("shot.jpg"),
            "the upload listing rides in the same block: {supplement_text}"
        );
        assert!(
            round
                .image_message_texts
                .iter()
                .any(|text| text.contains("start with one screenshot")),
            "the turn-start image keeps its own message"
        );
    }
    // The anchored delta is the supplement's user delta, not the input delta.
    let supplement_delta = &ui.rounds[1].supplement_groups[0].0;
    assert_ne!(supplement_delta, &anchor);
    let second_prompt = &model.prompts[1];
    let open = format!("[BEGIN DELTA delta_id: {supplement_delta}]");
    let pos = second_prompt
        .find(&open)
        .unwrap_or_else(|| panic!("supplement delta must exist: {second_prompt}"));
    assert!(second_prompt[pos..].contains("supplement-marker"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn session_turn_repeated_invalid_compaction_ids_stop_even_without_a_round_limit() {
    let dir = tmp_dir("invalid_compaction_budget");
    let audit = dir.join("audit.json");
    let mut core = test_core("static", test_profile(), &dir);
    let mut config = test_config();
    core.set_max_llm_input_tokens(config.max_llm_input_tokens);
    core.set_round_budget(crate::UNLIMITED_ROUND_BUDGET);
    let mut model = ReplayModel::new((0..8).map(|_| Ok(llm(
        r#"{"context_compress":{"keep":["resident_work"],"summary":"not accepted","keywords":"test"}}"#,
        99_000, false,
    ))));
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "keep working",
            session: "test_session",
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut NoopTurnUi,
        None,
        &mut model,
    );
    assert_eq!(
        outcome.stop_reason,
        Some(TurnStopReason::ProtocolRepairFailed)
    );
    assert_eq!(outcome.repair_issue.as_deref(), Some("invalid_prompt_refs"));
    // Initial call, three corrections, then one non-compaction continuation.
    assert_eq!(model.prompts.len(), 5);
    for (index, prompt) in model.prompts.iter().enumerate().skip(1) {
        assert!(prompt.contains(r#""missing_ids":["resident_work"]"#));
        assert!(!prompt.contains("Your action's output is too large:"));
        assert_eq!(
            prompt.matches("[Context WARN]").count(),
            usize::from(index < 4)
        );
    }
    assert!(model
        .prompts
        .last()
        .unwrap()
        .contains("Retry limit reached"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Text of every slice in one delta, protocol-independent (the delta id is
/// the same under Json and Xml; only the block tags differ).
fn delta_text(core: &AgentCore, delta_id: &str) -> String {
    core.deltas
        .iter()
        .find(|delta| delta.delta_id == delta_id)
        .map(|delta| {
            delta
                .slices
                .iter()
                .map(|slice| slice.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn external_image_request(
    key: &str,
    revoked: Option<crate::ExternalRequestRevocation>,
    context: Option<&str>,
) -> crate::UserSupplement {
    let mut supplement =
        crate::UserSupplement::external(key, "a chart to review").with_images(vec![
            crate::ModelImagePart::new("image/png", format!("SU1HX3t7a2V9fQ==_{key}")),
        ]);
    supplement.additional_context = context.map(str::to_owned);
    match revoked {
        Some(revoked) => supplement.with_revocation(revoked),
        None => supplement,
    }
}

/// One record per model request, as the provider receives it: the text of
/// every message that carries image parts. Protocol-independent because the
/// protocol layer places parts the same way under Json and Xml.
struct ProbeRound {
    supplement_groups: Vec<(String, usize)>,
    image_message_texts: Vec<String>,
}

/// Shared between the UI mock (which sees the provider payload and delivers
/// the supplements) and the model mock (which only drives rounds); the two
/// are separate objects so the turn runner can hold both at once.
#[derive(Default)]
struct ProbeLog {
    rounds: Vec<ProbeRound>,
    delivered: bool,
    model_calls: u32,
}

/// UI mock: delivers the queued supplements after the first model request
/// and records the provider payload of every request.
struct ProbeUi {
    log: std::rc::Rc<std::cell::RefCell<ProbeLog>>,
    supplements: Vec<crate::UserSupplement>,
}

/// Model mock: three rounds (the first precedes the drain, the later ones
/// replay the anchored groups), then a final answer.
struct ProbeModel {
    log: std::rc::Rc<std::cell::RefCell<ProbeLog>>,
}

impl TurnUi for ProbeUi {
    fn drain_user_supplements_with_context(&mut self) -> Vec<crate::UserSupplement> {
        let mut log = self.log.borrow_mut();
        if log.delivered || log.rounds.is_empty() {
            return Vec::new();
        }
        log.delivered = true;
        std::mem::take(&mut self.supplements)
    }

    /// The provider payload exactly as it leaves Core, once per model
    /// request. This is the wire-level truth, independent of the response
    /// protocol (Json and Xml differ in block tags only).
    fn on_model_api_request(
        &mut self,
        _round: u32,
        request: &ModelInteractionRequest,
        api_payload: &serde_json::Value,
    ) {
        let messages = api_payload["messages"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let image_message_texts: Vec<String> = messages
            .iter()
            .filter(|message| message.to_string().contains("data:image/"))
            .map(|message| {
                message["content"]
                    .as_array()
                    .map(|parts| {
                        parts
                            .iter()
                            .filter_map(|part| part["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_else(|| message["content"].as_str().unwrap_or_default().to_string())
            })
            .collect();
        self.log.borrow_mut().rounds.push(ProbeRound {
            supplement_groups: request
                .supplement_image_groups
                .iter()
                .map(|(delta, images)| (delta.clone(), images.len()))
                .collect(),
            image_message_texts,
        });
    }
}

impl ModelClient for ProbeModel {
    fn call_model(
        &mut self,
        _config: &ModelServiceConfig,
        _prompt: &str,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        panic!("native turn must use call_model_interaction")
    }
    fn call_model_interaction(
        &mut self,
        _config: &ModelServiceConfig,
        _request: &ModelInteractionRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        let round = {
            let mut log = self.log.borrow_mut();
            log.model_calls += 1;
            log.model_calls
        };
        Ok(match round {
            1 | 2 => llm(
                r#"{"free_talk":"working","working_still_action":[{"run_bash":{"cmd":"printf probe"}}]}"#,
                1_000,
                false,
            ),
            _ => llm(
                r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
                1_200,
                false,
            ),
        })
    }
}

fn run_probe(
    protocol: crate::ResponseProtocolKind,
    name: &str,
    supplements: Vec<crate::UserSupplement>,
) -> (AgentCore, ProbeLog) {
    let dir = tmp_dir(name);
    let audit = dir.join("audit.jsonl");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_response_protocol(protocol);
    // The request protocol follows the same choice on both sides so Json
    // drives the inline tool path and Xml the native one.
    let mut config = test_config();
    config.response_protocol = protocol;
    let log = std::rc::Rc::new(std::cell::RefCell::new(ProbeLog::default()));
    let mut ui = ProbeUi {
        log: log.clone(),
        supplements,
    };
    let mut model = ProbeModel { log: log.clone() };
    let _ = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "start the turn",
            session: name,
            audit_file: &audit,
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[],
        },
        &mut ui,
        None,
        &mut model,
    );
    let mut log = log.borrow_mut();
    (
        core,
        ProbeLog {
            rounds: std::mem::take(&mut log.rounds),
            delivered: log.delivered,
            model_calls: log.model_calls,
        },
    )
}

#[test]
fn an_external_requests_images_reach_the_provider_anchored_to_its_own_runtime_delta() {
    for protocol in [
        crate::ResponseProtocolKind::Json,
        crate::ResponseProtocolKind::Xml,
    ] {
        let token = crate::ExternalRequestRevocation::new();
        let request = external_image_request(
            "ext_img_provider",
            Some(token.clone()),
            Some("uploaded files:\n- chart.png (/tmp/chart.png)"),
        );
        let image_id = request.images[0].id.clone();
        let (core, probe) = run_probe(protocol, "external_images_provider", vec![request]);
        assert!(probe.delivered, "{protocol:?}: the request was delivered");
        assert!(
            probe.rounds.len() >= 3,
            "{protocol:?}: rounds {}",
            probe.rounds.len()
        );
        // The first request precedes the drain: no group yet.
        assert!(probe.rounds[0].supplement_groups.is_empty(), "{protocol:?}");
        // Every later round replays exactly one group of one image, inside a
        // message whose text carries the request's own observation.
        for round in &probe.rounds[1..] {
            assert_eq!(round.supplement_groups.len(), 1, "{protocol:?}");
            assert_eq!(round.supplement_groups[0].1, 1, "{protocol:?}");
            let anchor_delta = &round.supplement_groups[0].0;
            let anchored = round
                .image_message_texts
                .iter()
                .find(|text| {
                    text.contains("EXTERNAL_REQUEST_WHILE_WORKING request_id=ext_img_provider")
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{protocol:?}: no image message carries the request: {:?}",
                        round.image_message_texts
                    )
                });
            let _ = anchored;
            // The same message carries the request's context and the image
            // listing, so nothing about the request was split off.
            let delta = delta_text(&core, anchor_delta);
            assert!(
                delta.contains("- chart.png (/tmp/chart.png)"),
                "{protocol:?}: context in the anchored delta: {delta}"
            );
            assert!(
                delta.contains(&image_id),
                "{protocol:?}: image listing in the anchored delta"
            );
            assert!(
                !delta.contains("start the turn"),
                "{protocol:?}: the turn input is a different delta"
            );
        }
        // Core-side: the request stays a RUNTIME observation (no user block in
        // its delta) and the attachment carries the request's handle.
        let (_, groups) = core.live_turn_images();
        let anchor_delta = &groups[0].0;
        let input_delta = core
            .deltas
            .iter()
            .find(|delta| delta_text(&core, &delta.delta_id).contains("start the turn"))
            .map(|delta| delta.delta_id.clone())
            .expect("turn input delta");
        assert_ne!(&input_delta, anchor_delta, "{protocol:?}");
        assert!(core
            .turn_image_attachments
            .iter()
            .filter(|attachment| attachment.id == image_id)
            .all(|attachment| attachment.revoked.as_ref() == Some(&token)));
    }
}

#[test]
fn a_withdrawn_request_stops_replaying_its_image_while_the_local_user_and_other_requests_keep_theirs(
) {
    for protocol in [
        crate::ResponseProtocolKind::Json,
        crate::ResponseProtocolKind::Xml,
    ] {
        let withdrawn = crate::ExternalRequestRevocation::new();
        let other = crate::ExternalRequestRevocation::new();
        let local_image = crate::ModelImagePart::new("image/jpeg", "TE9DQUxfSU1H");
        let first = external_image_request("ext_withdraw_me", Some(withdrawn.clone()), None);
        let second = external_image_request("ext_other", Some(other.clone()), None);
        let first_id = first.images[0].id.clone();
        let second_id = second.images[0].id.clone();
        let (mut core, probe) = run_probe(
            protocol,
            "external_images_withdrawn",
            vec![
                first,
                second,
                crate::UserSupplement::new("my own screenshot", None)
                    .with_images(vec![local_image.clone()]),
            ],
        );
        assert!(probe.delivered, "{protocol:?}");
        let live_ids = |core: &AgentCore| -> Vec<String> {
            core.live_turn_images()
                .1
                .iter()
                .flat_map(|(_, images)| images.iter().map(|image| image.id.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            live_ids(&core).len(),
            3,
            "{protocol:?}: every image live before withdrawal"
        );
        let by_token = core
            .turn_image_attachments
            .iter()
            .find(|a| a.revoked.as_ref() == Some(&other))
            .expect("second token");
        assert_eq!(by_token.id, second_id);
        // Withdrawal (Host closes the request; the same one-way handle the
        // Host sets after a recorded final, driven here by the close path):
        // the withdrawn request's image leaves the wire at once.
        withdrawn.revoke();
        let after_withdrawal = live_ids(&core);
        assert_eq!(
            after_withdrawal.len(),
            2,
            "{protocol:?}: {after_withdrawal:?}"
        );
        assert!(
            after_withdrawal.contains(&local_image.id),
            "{protocol:?}: local image kept"
        );
        assert!(
            after_withdrawal.contains(&second_id),
            "{protocol:?}: other request's image kept: {after_withdrawal:?}"
        );
        // A later frame never carries the withdrawn image again: the group is
        // gone from the request Core would build now.
        let (input, groups) = core.live_turn_images();
        assert!(input.is_empty(), "{protocol:?}");
        assert_eq!(groups.len(), 2, "{protocol:?}: {groups:?}");
        assert!(groups
            .iter()
            .all(|(_, images)| images.iter().all(|image| image.id != first_id)));
        // `keep_attachments` listing the withdrawn id does not revive it.
        let withdrawn_id = core
            .turn_image_attachments
            .iter()
            .find(|attachment| attachment.revoked.as_ref() == Some(&withdrawn))
            .map(|attachment| attachment.id.clone())
            .expect("withdrawn attachment still recorded");
        assert_eq!(withdrawn_id, first_id);
        let released = core.apply_attachment_keep_decision(&[
            withdrawn_id.clone(),
            local_image.id.clone(),
            second_id.clone(),
        ]);
        assert!(
            released.is_empty(),
            "{protocol:?}: nothing live was released: {released:?}"
        );
        assert_eq!(
            live_ids(&core).len(),
            2,
            "{protocol:?}: keep does not revive"
        );
        assert_eq!(live_ids(&core), after_withdrawal);
        let card = core.live_attachment_card().expect("live card");
        assert_eq!(card.lines().count(), 2, "{protocol:?}: {card}");
        assert!(!card.contains(&withdrawn_id), "{protocol:?}");
        assert!(card.contains(&second_id) && card.contains(&local_image.id));
    }
}

#[test]
fn a_withdrawn_handle_skips_the_later_supplement_of_the_same_key_entirely() {
    // Distinct from the final-reply path above: the Host withdraws the key
    // while a second supplement for the same key is still queued. Core drops
    // that supplement before any of it reaches the prompt: no context, no
    // observation, no image, no key.
    let dir = tmp_dir("external_images_same_key_skip");
    let audit = dir.join("audit.jsonl");
    let mut core = test_core("STATIC", test_profile(), &dir);
    let _ = begin_turn_prompt(&mut core, "start", "");
    let withdrawn = crate::ExternalRequestRevocation::new();
    withdrawn.revoke();
    let step = core.append_user_supplements_with_context_and_audit(
        [external_image_request(
            "ext_same_key",
            Some(withdrawn.clone()),
            Some("SECOND_SUPPLEMENT_CONTEXT_MARKER"),
        )],
        &audit,
        "external_images_same_key_skip",
        "turn_1",
    );
    assert!(
        step.is_none(),
        "nothing was submitted, so no model round is due"
    );
    let prompt = core.build_next_prompt();
    assert!(
        !prompt.contains("SECOND_SUPPLEMENT_CONTEXT_MARKER"),
        "{prompt}"
    );
    assert!(!prompt.contains("ext_same_key"), "{prompt}");
    assert!(!core.external_reply_key_is_pending("ext_same_key"));
    assert!(core.live_turn_images().1.is_empty());
    assert!(
        core.deltas
            .iter()
            .all(|delta| !delta_text(&core, &delta.delta_id).contains("SECOND_SUPPLEMENT")),
        "no delta carries any part of the withdrawn supplement"
    );
    std::fs::remove_dir_all(dir).ok();
}

struct BoundaryUi {
    initial: Vec<crate::UserSupplement>,
    token: crate::ExternalRequestRevocation,
    before_first: bool,
    retries: usize,
}
impl TurnUi for BoundaryUi {
    fn drain_user_supplements_with_context(&mut self) -> Vec<crate::UserSupplement> {
        std::mem::take(&mut self.initial)
    }
    fn on_model_api_request(&mut self, _: u32, _: &ModelInteractionRequest, _: &serde_json::Value) {
        if self.before_first {
            self.token.revoke();
        }
    }
    fn on_model_retry(&mut self, _: u32, _: u32, _: Duration, error: &str) {
        assert!(error.contains("503"));
        self.retries += 1;
        self.token.revoke();
    }
}
#[derive(Default)]
struct BoundaryModel(Vec<serde_json::Value>);
impl ModelClient for BoundaryModel {
    fn call_model(
        &mut self,
        _: &ModelServiceConfig,
        _: &str,
        _: &Path,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        unreachable!()
    }
    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _: &Path,
        _: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.0.push(
            crate::prepare_model_interaction_http_request(config, request)
                .model_request
                .body,
        );
        if self.0.len() == 1 {
            return Err("model_http_503: synthetic failure".into());
        }
        Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"retried"}"#,
            1000,
            false,
        ))
    }
}
fn check_external_dispatch(before_first: bool) {
    let dir = tmp_dir("external_dispatch_boundary");
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let mut config = test_config();
    config.response_protocol = crate::ResponseProtocolKind::Json;
    let token = crate::ExternalRequestRevocation::new();
    let image = |data: &str| crate::ModelImagePart::new("image/png", data);
    let mut ui = BoundaryUi {
        initial: vec![
            crate::UserSupplement::external("ext_w", "withdraw")
                .with_images(vec![image("UkVE")])
                .with_revocation(token.clone()),
            crate::UserSupplement::external("ext_o", "other")
                .with_images(vec![image("QkxVRQ==")])
                .with_revocation(crate::ExternalRequestRevocation::new()),
        ],
        token,
        before_first,
        retries: 0,
    };
    let mut model = BoundaryModel::default();
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "local screenshot",
            session: "boundary",
            audit_file: &dir.join("audit.json"),
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[image("R1JFRU4=")],
        },
        &mut ui,
        None,
        &mut model,
    );
    assert_eq!(outcome.text, "retried");
    assert_eq!(ui.retries, 1);
    assert_eq!(model.0.len(), 2);
    assert_dispatch_images(&model.0, before_first);
}
fn assert_dispatch_images(requests: &[serde_json::Value], before_first: bool) {
    for (attempt, body) in requests.iter().enumerate() {
        let mut found = Vec::new();
        for msg in body["messages"].as_array().unwrap() {
            let Some(parts) = msg["content"].as_array() else {
                continue;
            };
            let text = parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            for url in parts.iter().filter_map(|p| p["image_url"]["url"].as_str()) {
                let data = url.strip_prefix("data:image/png;base64,").unwrap();
                let anchor = match data {
                    "UkVE" => "request_id=ext_w",
                    "QkxVRQ==" => "request_id=ext_o",
                    "R1JFRU4=" => "local screenshot",
                    _ => panic!("unexpected image"),
                };
                assert!(
                    text.contains(anchor),
                    "attempt {attempt} missing anchor {anchor}"
                );
                found.push(data);
            }
        }
        found.sort_unstable();
        let mut expected = vec!["QkxVRQ==", "R1JFRU4="];
        if !before_first && attempt == 0 {
            expected.push("UkVE");
        }
        assert_eq!(
            found, expected,
            "attempt {attempt}, before_first={before_first}"
        );
    }
}
#[test]
fn external_dispatch_rechecks_at_retry() {
    check_external_dispatch(false);
}
#[test]
fn external_dispatch_rechecks_before_first_send() {
    check_external_dispatch(true);
}
#[test]
fn external_http_cache_fallback_respects_revocation() {
    check_external_http(false, true, false);
}
#[test]
fn external_http_redirect_respects_revocation() {
    check_external_http(true, true, false);
}
#[test]
fn external_http_reposts_keep_live_anchors_even_for_identical_bytes() {
    for redirect in [false, true] {
        check_external_http(redirect, false, false);
        check_external_http(redirect, true, true);
    }
}
fn check_external_http(redirect: bool, revoke: bool, identical: bool) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut config = test_config();
    config.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    config.openai_compatible.cache_mode = crate::OpenAiCompatibleCacheMode::Ephemeral;
    let token = crate::ExternalRequestRevocation::new();
    let withdraw = token.clone();
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for attempt in 0..2 {
            let start = std::time::Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("no request {attempt}: {e}"),
                }
            };
            // macOS inherits the listener's nonblocking mode across accept.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut size = None;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    size = Some(n.trim().parse::<usize>().unwrap());
                }
            }
            let mut bytes = vec![0; size.unwrap()];
            reader.read_exact(&mut bytes).unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            bodies.push(body);
            if attempt == 0 {
                if revoke {
                    withdraw.revoke();
                }
                if redirect {
                    socket.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    continue;
                }
            }
            let (status, data) = if attempt == 0 {
                (
                    "400 Bad Request",
                    r#"{"error":{"message":"Unknown field cache_control is not permitted"}}"#,
                )
            } else {
                (
                    "200 OK",
                    r#"{"choices":[{"message":{"content":"{\"status\":\"ALL_FINISHED\",\"final_answer\":\"retried\"}"},"finish_reason":"stop"}]}"#,
                )
            };
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
        }
        bodies
    });
    let dir = tmp_dir("external_http");
    let mut core = test_core(
        "[BEGIN SYSTEM PROMPT]\nstable prefix\n[END SYSTEM PROMPT]",
        test_profile(),
        &dir,
    );
    core.set_response_protocol(crate::ResponseProtocolKind::Json);
    let image = |data: &str| crate::ModelImagePart::new("image/png", data);
    let mut ui = BoundaryUi {
        initial: vec![
            crate::UserSupplement::external("ext_w", "withdraw")
                .with_images(vec![image("UkVE")])
                .with_revocation(token),
            crate::UserSupplement::external("ext_o", "other")
                .with_images(vec![image(if identical { "UkVE" } else { "QkxVRQ==" })])
                .with_revocation(crate::ExternalRequestRevocation::new()),
        ],
        token: crate::ExternalRequestRevocation::new(),
        before_first: false,
        retries: 0,
    };
    let outcome = run_session_turn_with_model_client(
        &mut core,
        &mut config,
        TurnInput {
            input: "local screenshot",
            session: "boundary",
            audit_file: &dir.join("audit.json"),
            runtime: "timem_native_shell",
            run_bash_target: "user_local_machine",
            additional_context: None,
            images: &[image("R1JFRU4=")],
        },
        &mut ui,
        None,
        &mut crate::HttpModelClient::default(),
    );
    let bodies = server.join().unwrap();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].to_string().contains("cache_control"));
    assert_eq!(bodies[1].to_string().contains("cache_control"), redirect);
    if !identical && revoke {
        assert_dispatch_images(&bodies, false);
    } else {
        for (attempt, body) in bodies.iter().enumerate() {
            let mut anchors = Vec::new();
            for msg in body["messages"].as_array().unwrap() {
                let Some(parts) = msg["content"].as_array() else {
                    continue;
                };
                let text = parts
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                for url in parts.iter().filter_map(|p| p["image_url"]["url"].as_str()) {
                    let data = url.strip_prefix("data:image/png;base64,").unwrap();
                    if text.contains("request_id=ext_o") {
                        assert_eq!(data, if identical { "UkVE" } else { "QkxVRQ==" });
                        anchors.push("other");
                    } else if text.contains("request_id=ext_w") {
                        assert_eq!(data, "UkVE");
                        anchors.push("old");
                    } else {
                        assert!(text.contains("local screenshot"));
                        assert_eq!(data, "R1JFRU4=");
                        anchors.push("local");
                    }
                }
            }
            anchors.sort_unstable();
            let mut expected = vec!["local", "other"];
            if !revoke || attempt == 0 {
                expected.insert(1, "old");
            }
            assert_eq!(anchors, expected);
        }
    }
    assert_eq!(outcome.text, "retried");
}

#[test]
fn prompt_composition_tracks_only_sent_native_results_once() {
    #[derive(Default)]
    struct Trace {
        parts: Option<crate::PromptCompositionBreakdown>,
        sent: usize,
    }
    impl TurnUi for Trace {
        fn on_prompt_composition(&mut self, parts: &crate::PromptCompositionBreakdown) {
            self.parts = Some(parts.clone());
        }
        fn on_model_api_request(&mut self, _: u32, _: &ModelInteractionRequest, body: &Value) {
            let wire = body.to_string();
            assert!(!wire.contains("DROPPED_RESULT"));
            self.sent = wire.matches("VISIBLE_RESULT").count();
        }
    }
    let dir = tmp_dir("composition_native_results");
    let measure = |protocol, suffix: &str| {
        let mut core = test_core("STATIC", test_profile(), &dir);
        let mut cfg = test_config();
        cfg.api_protocol = protocol;
        cfg.interaction.tool_call_mode = crate::ToolCallMode::Native;
        let owner = core.append_native_interaction_delta(Vec::new());
        for i in 0..=110 {
            let id = format!("call_{i}");
            let orphan = i == 110;
            core.native_exchanges.push(crate::NativeExchange {
                delta_id: if orphan {
                    "pd_99999".into()
                } else {
                    owner.clone()
                },
                assistant_text: "reading".into(),
                calls: vec![crate::NativeToolCall {
                    assistant_continuation: None,
                    id: id.clone(),
                    name: "readfile".into(),
                    arguments: serde_json::json!({"path":"test"}),
                    raw_arguments: r#"{"path":"test"}"#.into(),
                }],
                results: vec![crate::NativeToolResult {
                    call_id: id,
                    name: "readfile".into(),
                    is_error: false,
                    content: format!(
                        "{}{suffix}",
                        if orphan {
                            "DROPPED_RESULT"
                        } else {
                            "VISIBLE_RESULT"
                        }
                    ),
                }],
            });
        }
        let mut trace = Trace::default();
        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut cfg,
            TurnInput {
                input: "question",
                session: "test_session",
                audit_file: &dir.join("audit.json"),
                runtime: "test",
                run_bash_target: "test_machine",
                additional_context: None,
                images: &[],
            },
            &mut trace,
            None,
            &mut NativeFinishModel,
        );
        assert_eq!(outcome.text, "Native summary delivered early.");
        assert_eq!(trace.sent, 110, "{protocol:?}");
        trace.parts.unwrap()
    };
    for protocol in [
        crate::ApiProtocol::OpenAiCompatible,
        crate::ApiProtocol::OpenAiResponses,
        crate::ApiProtocol::Anthropic,
    ] {
        let small = measure(protocol, "");
        let large = measure(protocol, &"abcd中".repeat(500));
        assert_eq!(small.tool_schema, large.tool_schema);
        assert_eq!(small.tool_catalog, large.tool_catalog);
        assert_eq!(
            large.interaction.ascii - small.interaction.ascii,
            110 * 2000,
            "{protocol:?}"
        );
        assert_eq!(
            large.interaction.non_ascii - small.interaction.non_ascii,
            110 * 500,
            "{protocol:?}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn each_actual_inactive_skill_load_invalidates_even_after_an_inter_turn_repair() {
    #[derive(Default)]
    struct Ui(usize);
    impl TurnUi for Ui {
        fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
            self.0 += events
                .iter()
                .filter(|e| e.topic.name == crate::host::CORE_TOPIC_SKILL_LOAD_CHANGED)
                .count();
        }
    }
    let dir = tmp_dir("skill_drift");
    let cwd = dir.join("workspace");
    let skill = cwd.join(".agents/skills/drift/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    let write = |version| {
        fs::write(
            &skill,
            format!("---\nname: drift\ndescription: {version}\n---\n"),
        )
        .unwrap()
    };
    write("first-unique-version");
    let library = crate::session_store::SessionStore::new(dir.join("mem"))
        .skill_library("agent", crate::skills::SkillLocations::from(None))
        .unwrap();
    let id = || {
        library
            .catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "drift")
            .unwrap()
            .id
    };
    library.toggle(&cwd, &id(), true).unwrap();
    let mut core = test_core("STATIC", test_profile(), &dir);
    core.change_prompt_cwd(cwd.to_str().unwrap()).unwrap();
    core.bind_skill_library(library.clone());
    let mut run = || {
        let mut model = ReplayModel::new([Ok(llm(
            r#"{"status":"ALL_FINISHED","final_answer":"done"}"#,
            100,
            false,
        ))]);
        let mut ui = Ui::default();
        let outcome = run_session_turn_with_model_client(
            &mut core,
            &mut test_config(),
            TurnInput {
                input: "Check skill index",
                session: "agent",
                audit_file: &dir.join("audit.json"),
                runtime: "test",
                run_bash_target: "local",
                additional_context: None,
                images: &[],
            },
            &mut ui,
            None,
            &mut model,
        );
        assert_eq!(outcome.text, "done");
        (ui.0, model.prompts.remove(0))
    };
    let (events, prompt) = run();
    assert_eq!(events, 0);
    assert!(prompt.contains("first-unique-version"));
    write("second-unique-version");
    let (events, prompt) = run();
    assert_eq!(events, 1);
    assert!(!prompt.contains("second-unique-version"));
    let second = id();
    let (previous, _, _) = library.reload_preview(&cwd, &second).unwrap();
    library.reload_begin(&cwd, &second, &previous).unwrap();
    assert_eq!(library.selection_counts(&cwd).unwrap(), (1, 0));
    write("third-unique-version");
    let (events, prompt) = run();
    assert_eq!(
        events, 1,
        "another bad load must invalidate after the UI repaired the prior one"
    );
    assert!(!prompt.contains("third-unique-version"));
    let third = id();
    library.reload_begin(&cwd, &third, &second).unwrap();
    let (events, prompt) = run();
    assert_eq!(events, 1, "the healthy load after drift also invalidates");
    assert!(prompt.contains("third-unique-version"));
    assert_eq!(run().0, 0);
    fs::remove_dir_all(dir).unwrap();
}
