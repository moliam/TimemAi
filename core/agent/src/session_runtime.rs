use crate::model_stream::{
    JsonPublicTextStream, NativeFinishSummaryStream, PublicTextTarget, TurnResponsePreview,
    XmlPublicTextStream,
};
use crate::turn_state::{allocate_turn_token, TurnProjectionState};
use crate::{
    append_audit_event, is_endpoint_unavailable_error, is_invalid_native_tool_call_error,
    is_model_input_too_large_error, is_model_rate_limited_error, is_retryable_model_system_error,
    model_failover_failure_threshold, model_failover_strike_delay,
    model_input_overflow_recovery_audit_event, model_retry_audit_event, model_retry_decision,
    normalize_user_supplements_with_context, prepare_native_compaction_http_request, ActionRuntime,
    AgentCore, CoreStep, CoreTopicEvent, HostDecisionRequest, HttpModelClient, LlmResponse,
    LongRunningCommandDecision, LongRunningCommandStatus, ModelCallOutcome,
    ModelInteractionRequest, ModelServiceConfig, ModelSystemRetryPolicy, NativeCompactionFailure,
    NativeCompactionObservation, PromptComponentRole, RoundLimitDecisionRequest,
    RoundLimitResolution, RuntimeProfiler, StoppedTurn, TurnActivity, TurnInput, TurnOutcome,
    TurnProjection, TurnProjectionOutcome, TurnStopReason, TurnStopSummary, TurnUi, UsageStats,
    UserSupplement,
};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CAPABILITY_NEGATIVE_REPROBE_ROUND_INTERVAL: u32 = 10;

struct TimeReminderSchedule {
    interval: Duration,
    last_emitted_period: u64,
    tips: Vec<String>,
}

struct RoundReminderSchedule {
    interval: u32,
    last_emitted_period: u32,
    tips: Vec<String>,
}

struct TurnReminderSchedules {
    time: Vec<TimeReminderSchedule>,
    rounds: Vec<RoundReminderSchedule>,
    random_state: RandomState,
    turn_id: String,
}

const PROGRESS_UPDATE_REMINDER_ROUNDS: u32 = 6;
const PROGRESS_UPDATE_REMINDER: &str = "REMIND: It has been 6 rounds since your last progress update to the user (that is, a useful update beyond tool calls). Pay attention to the user experience and keep the user well informed.";

#[derive(Default)]
struct TurnProgressReminder {
    consecutive_tool_only_rounds: u32,
    last_emitted_period: u32,
}

impl TurnProgressReminder {
    fn observe(&mut self, has_tool_call: bool, has_free_talk: bool) {
        if has_tool_call && !has_free_talk {
            self.consecutive_tool_only_rounds = self.consecutive_tool_only_rounds.saturating_add(1);
            return;
        }
        self.consecutive_tool_only_rounds = 0;
        self.last_emitted_period = 0;
    }

    fn take_due(&mut self) -> Option<&'static str> {
        let period = self.consecutive_tool_only_rounds / PROGRESS_UPDATE_REMINDER_ROUNDS;
        if period == 0 || period <= self.last_emitted_period {
            return None;
        }
        self.last_emitted_period = period;
        Some(PROGRESS_UPDATE_REMINDER)
    }
}

impl TurnReminderSchedules {
    fn new(turn_id: &str, config: &crate::ReminderTipsConfig) -> Self {
        let mut time = Vec::new();
        let mut rounds = Vec::new();
        for schedule in &config.schedules {
            if let Some(minutes) = schedule.every_minutes {
                time.push(TimeReminderSchedule {
                    interval: Duration::from_secs(minutes.saturating_mul(60)),
                    last_emitted_period: 0,
                    tips: schedule.tips.clone(),
                });
            }
            if let Some(interval) = schedule.every_rounds.filter(|interval| *interval > 0) {
                rounds.push(RoundReminderSchedule {
                    interval,
                    last_emitted_period: 0,
                    tips: schedule.tips.clone(),
                });
            }
        }
        Self {
            time,
            rounds,
            random_state: RandomState::new(),
            turn_id: turn_id.to_string(),
        }
    }

    fn override_first_time_interval(&mut self, interval: Duration) {
        if let Some(schedule) = self.time.first_mut() {
            schedule.interval = interval;
        }
    }

    fn take_due_time(&mut self, active_elapsed: Duration) -> Vec<String> {
        let mut due = Vec::new();
        for (index, schedule) in self.time.iter_mut().enumerate() {
            let interval_nanos = schedule.interval.as_nanos();
            if interval_nanos == 0 {
                continue;
            }
            let period = active_elapsed.as_nanos() / interval_nanos;
            let period = u64::try_from(period).unwrap_or(u64::MAX);
            if period == 0 || period <= schedule.last_emitted_period {
                continue;
            }
            // Collapse missed periods after a long blocking operation instead
            // of injecting a backlog of stale reminders.
            schedule.last_emitted_period = period;
            if let Some(tip) = choose_tip(
                &self.random_state,
                &self.turn_id,
                "minutes",
                index,
                period,
                &schedule.tips,
            ) {
                due.push(tip);
            }
        }
        due
    }

    fn take_due_rounds(&mut self, completed_rounds: u32) -> Vec<String> {
        let mut due = Vec::new();
        for (index, schedule) in self.rounds.iter_mut().enumerate() {
            let period = completed_rounds / schedule.interval;
            if period == 0 || period <= schedule.last_emitted_period {
                continue;
            }
            schedule.last_emitted_period = period;
            if let Some(tip) = choose_tip(
                &self.random_state,
                &self.turn_id,
                "rounds",
                index,
                u64::from(period),
                &schedule.tips,
            ) {
                due.push(tip);
            }
        }
        due
    }
}

fn choose_tip(
    random_state: &RandomState,
    turn_id: &str,
    schedule_kind: &str,
    schedule_index: usize,
    period: u64,
    tips: &[String],
) -> Option<String> {
    if tips.is_empty() {
        return None;
    }
    let mut hasher = random_state.build_hasher();
    turn_id.hash(&mut hasher);
    schedule_kind.hash(&mut hasher);
    schedule_index.hash(&mut hasher);
    period.hash(&mut hasher);
    let tip = tips[(hasher.finish() as usize) % tips.len()].trim();
    (!tip.eq_ignore_ascii_case("NONE")).then(|| tip.to_string())
}

pub trait ModelClient {
    fn call_model(
        &mut self,
        config: &ModelServiceConfig,
        prompt: &str,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String>;

    fn call_model_interaction(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<LlmResponse, String> {
        self.call_model(config, &request.rendered_prompt, audit_file, should_cancel)
    }

    /// Optional public-content observer. This is provisional transport data, not
    /// permission to execute tools or accept a response protocol.
    fn call_model_interaction_streaming(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        _on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        self.call_model_interaction(config, request, audit_file, should_cancel)
    }

    /// Core-internal dispatch hook for clients that issue additional POSTs.
    /// Single-send clients receive the already filtered attempt as before.
    #[doc(hidden)]
    fn stream_checked(
        &mut self,
        config: &ModelServiceConfig,
        request: &ModelInteractionRequest,
        _live: Option<&dyn Fn(&str) -> bool>,
        audit_file: &Path,
        should_cancel: &mut dyn FnMut() -> bool,
        on_content: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<LlmResponse, String> {
        self.call_model_interaction_streaming(
            config,
            request,
            audit_file,
            should_cancel,
            on_content,
        )
    }

    /// Provider-native context compaction over the endpoint's own transport.
    /// The default declines; the turn then falls back to the model-driven
    /// `context_compress` request in the same round.
    fn native_compact(
        &mut self,
        _config: &ModelServiceConfig,
        _http_request: &crate::PreparedModelHttpRequest,
        _audit_file: &Path,
        _should_cancel: &mut dyn FnMut() -> bool,
    ) -> Result<(serde_json::Value, u32), NativeCompactionFailure> {
        Err(NativeCompactionFailure::Transient(
            "model_client_native_compaction_unavailable".to_string(),
        ))
    }
}

enum NativeCompactionOutcome {
    Compacted,
    Fallback,
    /// The user cancelled the turn while the compaction request was in
    /// flight. The cancel flag is left set: the caller must end the turn at
    /// the next loop boundary exactly like any other cancelled model wait.
    Cancelled,
}

fn apply_user_system_prompt_update(core: &mut AgentCore, ui: &mut dyn TurnUi) -> bool {
    let mut changed = false;
    if let Some(text) = ui.take_user_system_prompt_update() {
        match core.set_user_system_prompt(text) {
            Ok(true) => changed = true,
            Ok(false) => {}
            Err(error) => eprintln!("[session_config_warning] {error}"),
        }
    }
    if let Some(text) = ui.take_team_system_prompt_update() {
        match core.set_team_system_prompt(text) {
            Ok(true) => changed = true,
            Ok(false) => {}
            Err(error) => eprintln!("[session_config_warning] {error}"),
        }
    }
    if let Some(text) = ui.take_role_system_prompt_update() {
        match core.set_role_system_prompt(text) {
            Ok(true) => changed = true,
            Ok(false) => {}
            Err(error) => eprintln!("[session_config_warning] {error}"),
        }
    }
    // Host-authored runtime guidance for external replies rides the same
    // request boundary; it never persists and never reaches a projection.
    if let Some(guidance) = ui.take_external_reply_guidance_update() {
        changed |= core.set_external_reply_guidance(guidance);
    }
    changed
}

/// Runs the provider-native compaction strategy for a pending forced
/// compaction. Success rewrites the context and the caller re-renders the
/// prompt; any failure falls back to the model-driven `context_compress`
/// request already built for this round, remembering endpoints that lack the
/// capability so they are not asked again.
#[allow(clippy::too_many_arguments)]
fn run_native_compaction(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    model_client: &mut dyn ModelClient,
    interaction_request: &ModelInteractionRequest,
    audit_file: &Path,
    ui: &mut dyn TurnUi,
    session: &str,
    turn_projection: &mut TurnProjectionState,
    round: u32,
) -> NativeCompactionOutcome {
    let identity = crate::native_compaction::native_compaction_identity(config);
    let endpoint_id = config
        .interaction
        .model_endpoint_id
        .clone()
        .unwrap_or_default();
    let attempt = prepare_native_compaction_http_request(config, interaction_request)
        .map_err(NativeCompactionFailure::Transient)
        .and_then(|http_request| {
            publish_turn_projection(
                ui,
                turn_projection
                    .waiting_model(round, request_reasoning(config, interaction_request)),
            );
            // The transport polls this predicate on every tick. It must only
            // observe the flag: consuming it here would clear a user cancel
            // while the request keeps running, and the turn loop would never
            // see it again. The flag is consumed at the loop boundary.
            let shared_ui = std::cell::RefCell::new(&mut *ui);
            let mut should_cancel = || shared_ui.borrow_mut().is_cancel_requested();
            model_client.native_compact(config, &http_request, audit_file, &mut should_cancel)
        });
    // A cancel that arrived during the compaction request ends the turn; it
    // is not a compaction failure and must not fall back to the model-driven
    // path.
    if ui.is_cancel_requested() {
        publish_turn_projection(ui, turn_projection.request_stop());
        return NativeCompactionOutcome::Cancelled;
    }
    match attempt {
        Ok((item, item_tokens)) => {
            let report = core.record_native_compaction(&identity, item, item_tokens);
            ui.on_core_topic_events(&[crate::context_compress_topic_event(session, &report)]);
            if config
                .interaction
                .native_compaction
                .observation
                .as_ref()
                .is_some_and(|observation| !observation.supported)
            {
                config.interaction.native_compaction.observation = None;
                ui.on_persisted_native_compaction_observation(&endpoint_id, None);
            }
            NativeCompactionOutcome::Compacted
        }
        Err(failure) => {
            let reason = failure.reason().to_string();
            if let NativeCompactionFailure::Unsupported(_) = &failure {
                let observation = NativeCompactionObservation {
                    identity: identity.clone(),
                    supported: false,
                    reason: reason.clone(),
                };
                config.interaction.native_compaction.observation = Some(observation.clone());
                ui.on_persisted_native_compaction_observation(&endpoint_id, Some(&observation));
            }
            ui.on_core_topic_events(&[crate::native_compaction_fallback_topic_event(
                session, &reason,
            )]);
            NativeCompactionOutcome::Fallback
        }
    }
}

pub fn run_session_turn(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
) -> TurnOutcome {
    let mut model_client = HttpModelClient::default();
    run_session_turn_with_model_client(core, config, request, ui, profiler, &mut model_client)
}

pub fn run_direct_resume_turn(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
) -> TurnOutcome {
    let mut model_client = HttpModelClient::default();
    run_direct_resume_turn_with_model_client(core, config, request, ui, profiler, &mut model_client)
}

pub fn run_direct_resume_turn_with_model_client(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        None,
        true,
        false,
        &mut Vec::new(),
    )
}

pub fn run_direct_resume_turn_with_model_client_and_failover(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    failover: &mut Vec<ModelServiceConfig>,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        None,
        true,
        false,
        failover,
    )
}

pub fn run_session_turn_with_model_client(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        None,
        false,
        false,
        &mut Vec::new(),
    )
}

pub fn run_session_turn_with_model_client_and_failover(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    failover: &mut Vec<ModelServiceConfig>,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        None,
        false,
        false,
        failover,
    )
}

/// Runs one Turn whose input was produced by the runtime itself (mailbox
/// delivery, timer fire, queued interruption) instead of typed by the user.
/// The input renders as a runtime observation, never as a `USER` question.
pub fn run_system_turn_with_model_client_and_failover(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    failover: &mut Vec<ModelServiceConfig>,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        None,
        false,
        true,
        failover,
    )
}

#[cfg(test)]
fn run_session_turn_with_model_client_and_focus_interval(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
    focus_reminder_interval: Duration,
) -> TurnOutcome {
    run_session_turn_with_model_client_and_reminder_override(
        core,
        config,
        request,
        ui,
        profiler,
        model_client,
        Some(focus_reminder_interval),
        false,
        false,
        &mut Vec::new(),
    )
}

fn negotiate_interaction_for_turn(
    model_client: &mut dyn ModelClient,
    config: &mut ModelServiceConfig,
    audit_file: &Path,
    ui: &mut dyn TurnUi,
    session: &str,
    force_probe: bool,
) -> crate::NegotiationOutcome {
    let identity = crate::capability_probe_identity(config);
    let ui_cell = std::cell::RefCell::new(ui);
    let outcome = crate::negotiation::negotiate_interaction_outcome_with_observer(
        model_client,
        config,
        audit_file,
        &mut || ui_cell.borrow_mut().is_cancel_requested(),
        force_probe,
        &mut || {
            ui_cell.borrow_mut().on_core_topic_events(&[
                crate::capability_negotiation_topic_event(
                    session,
                    "probing",
                    identity.as_ref(),
                    None,
                    None,
                ),
            ]);
        },
    );
    let ui = ui_cell.into_inner();
    if outcome.profile.source == crate::CapabilityProbeSource::Cache {
        ui.on_core_topic_events(&[crate::capability_negotiation_topic_event(
            session,
            "cache_hit",
            identity.as_ref(),
            Some(&outcome.profile),
            Some(&outcome.profile.reason),
        )]);
    }
    ui.on_core_topic_events(&[crate::capability_negotiation_topic_event(
        session,
        "completed",
        identity.as_ref(),
        Some(&outcome.profile),
        Some(&outcome.profile.reason),
    )]);
    if let Some(record) = outcome.persisted_probe.as_ref() {
        config.interaction.persisted_capability_probe = Some(record.clone());
        ui.on_persisted_capability_probe(&record.identity, Some(record));
    }
    outcome
}

// Keep this reusable crate compatible with compilers predating `is_multiple_of`.
#[allow(unknown_lints)] // Older Clippy predates this lint.
#[allow(clippy::manual_is_multiple_of)]
fn should_reprobe_negative_capability(
    config: &ModelServiceConfig,
    profile: &crate::InteractionProfile,
    round: u32,
) -> bool {
    config.interaction.tool_call_mode == crate::ToolCallMode::Auto
        && config.interaction.native_tools_supported.is_none()
        && config.api_protocol != crate::ApiProtocol::OpenAiResponses
        && profile.resolved_mode == crate::ToolCallMode::Inline
        && round > 0
        && (round - 1) % CAPABILITY_NEGATIVE_REPROBE_ROUND_INTERVAL == 0
}

fn request_reasoning(
    config: &ModelServiceConfig,
    request: &ModelInteractionRequest,
) -> Option<timem_ui_contract::projections::TurnReasoning> {
    let endpoint_id = config.interaction.model_endpoint_id.as_ref()?;
    let resolved = crate::model_requirements::resolve_reasoning(
        config,
        request.critical_reasoning,
        request.reasoning_adjust,
    );
    let effort = resolved.intensity_label();
    (!effort.is_empty()).then(|| timem_ui_contract::projections::TurnReasoning {
        endpoint_id: endpoint_id.clone(),
        effort: effort.to_owned(),
        selection_revision: config.interaction.reasoning_selection_revision,
        // Hold the critical policy fixed: H1 can raise the effort on its own
        // or mask an offset. The ordinary zero-offset path resolves only once.
        model_adjusted: request.reasoning_adjust != 0
            && crate::model_requirements::resolve_reasoning(config, request.critical_reasoning, 0)
                .intensity_label()
                != effort,
    })
}

// Re-evaluate the user's switch and daily selection on route updates as
// well as Turn admission. Even two endpoints with identical level lists
// must not share a temporary step. Switching never refills the Turn budget.
fn project_turn_reasoning(core: &mut AgentCore, config: &ModelServiceConfig, reset_offset: bool) {
    if reset_offset {
        core.reasoning_adjust = 0;
    }
    let (available, levels) = crate::model_requirements::reasoning_adjust_projection(config);
    core.configure_reasoning_adjust(
        available && config.interaction.reasoning_auto_adjust,
        levels,
    );
}

// This internal orchestration boundary deliberately keeps the turn-owned services
// explicit; grouping them would obscure borrowing and lifecycle ownership.
#[allow(clippy::too_many_arguments)]
fn run_session_turn_with_model_client_and_reminder_override(
    core: &mut AgentCore,
    config: &mut ModelServiceConfig,
    request: TurnInput<'_>,
    ui: &mut dyn TurnUi,
    mut profiler: Option<&mut RuntimeProfiler>,
    model_client: &mut dyn ModelClient,
    focus_reminder_interval: Option<Duration>,
    direct_resume: bool,
    system_input: bool,
    failover: &mut Vec<ModelServiceConfig>,
) -> TurnOutcome {
    core.set_response_protocol(config.response_protocol);
    core.set_wait_event_available(ui.supports_wait_event());
    let turn_token = allocate_turn_token(request.session, epoch_millis());
    let turn_id = turn_token.turn_id.clone();
    let (mut turn_projection, started_projection) = TurnProjectionState::start(turn_token);
    ui.on_turn_projection(&started_projection);
    let mut reminders = TurnReminderSchedules::new(&turn_id, core.reminder_tips_config());
    let mut progress_reminder = TurnProgressReminder::default();
    let mut response_preview = TurnResponsePreview::default();
    let mut last_round_for_preview: u32 = 0;
    // Consecutive model failures on the active endpoint within this Turn;
    // drives threshold-based failover while an ordered chain is available.
    let mut consecutive_endpoint_failures: u32 = 0;
    let mut retry_routes = RoundRetryRoutes::default();
    let mut redispatching_retry_round = false;
    if let Some(interval) = focus_reminder_interval {
        reminders.override_first_time_interval(interval);
    }
    let effective_input = if direct_resume {
        crate::DIRECT_RESUME_USER_INPUT
    } else {
        request.input
    };
    core.record_turn_start_audit(
        request.audit_file,
        request.session,
        &turn_id,
        effective_input,
    );
    let mut profile = negotiate_interaction_for_turn(
        model_client,
        config,
        request.audit_file,
        ui,
        request.session,
        false,
    )
    .profile;
    core.set_interaction_profile(&profile);
    ui.on_interaction_profile(&profile);
    project_turn_reasoning(core, config, false);
    let start = Instant::now();
    let mut user_wait_this_turn = Duration::ZERO;
    let additional_context = request
        .additional_context
        .map(str::trim)
        .filter(|context| !context.is_empty());
    apply_user_system_prompt_update(core, ui);
    let mut step = if direct_resume {
        core.begin_direct_resume_turn(additional_context)
    } else if system_input {
        core.begin_runtime_turn(request.input, additional_context)
    } else {
        core.begin_turn(request.input, additional_context)
    };
    if core.take_turn_skill_load_changed() {
        ui.on_core_topic_events(&[CoreTopicEvent::new(
            request.session,
            crate::host::CoreTopic::new(
                crate::host::CORE_TOPIC_SKILL_LOAD_CHANGED,
                serde_json::json!({}),
            ),
            crate::host::CoreSessionState::Running,
            serde_json::json!({}),
        )]);
    }
    let mut rounds = 0u32;
    // Wire level of the previous request in this turn; the first request
    // compares against H0 inside `reasoning_change`.
    let mut previous_reasoning: Option<String> = None;
    let mut reminders_evaluated_after_round = None;
    // One provider-native attempt per turn: a transient failure falls back to
    // the model-driven path, and a repeated refusal must not re-ask the
    // endpoint on every round.
    let mut native_compaction_attempted = false;
    let mut model_wait_this_turn = Duration::ZERO;
    let mut latest_usage: Option<UsageStats> = None;
    let mut output_limit_retry = false;

    let (text, stopped, final_parts) = loop {
        if take_cancel_request(ui, &mut turn_projection) {
            break cancelled_turn_parts(core.current_stats(), latest_usage.clone());
        }
        // Forced-compaction notices ride the earliest loop iteration after a
        // threshold crossing or provider-usage quality follow-up so live UI can
        // show "compacting..." without conflating the two diagnostic reasons.
        if let Some((estimated_prompt_tokens, force_threshold, quality_target)) =
            core.take_pending_compact_request_notice()
        {
            ui.on_core_topic_events(&[crate::host::context_compress_requested_topic_event(
                request.session,
                estimated_prompt_tokens,
                force_threshold,
                quality_target,
            )]);
        }
        if matches!(step, CoreStep::NeedModel { .. }) && ui.take_manual_context_compress_request() {
            core.request_manual_context_compress();
        }
        match step {
            CoreStep::NeedModel { ref prompt, .. } => {
                if apply_user_system_prompt_update(core, ui) {
                    output_limit_retry = false;
                    step = CoreStep::NeedModel {
                        prompt: core.build_next_prompt(),
                        rounds_remaining: core.remaining_rounds(),
                    };
                    continue;
                }
                let prior_endpoint = config.interaction.model_endpoint_id.clone();
                let prior_selection = config.interaction.reasoning_selection_revision;
                // Once a retry selected an eligible committed route, do not
                // overwrite it with an unfiltered update during prompt rebuild.
                // New picks or an update to an unsent pick can supersede it.
                // Keep the quota guard even after a later transient failover.
                let route_changed =
                    if redispatching_retry_round || !retry_routes.exhausted.is_empty() {
                        let changed = retry_routes.adopt(
                            ui,
                            config,
                            failover,
                            RetryRouteTrigger::BeforeDispatch,
                            request.session,
                        );
                        if changed {
                            ui.on_model_service_route_applied(core, config);
                        }
                        changed
                    } else {
                        retry_routes.apply_unfiltered(ui, core, config, failover)
                    };
                if route_changed {
                    retry_routes.resume = None;
                    consecutive_endpoint_failures = 0;
                }
                let runtime_changed =
                    route_changed || ui.apply_pending_runtime_updates(core, config);
                // The opaque compaction item is readable only by the endpoint
                // that produced it; align the covered history with the current
                // route before any profile change materializes native exchanges.
                let compaction_view_changed =
                    core.sync_native_compaction_view(&crate::native_compaction_identity(config));
                if runtime_changed {
                    project_turn_reasoning(
                        core,
                        config,
                        prior_endpoint != config.interaction.model_endpoint_id
                            || prior_selection != config.interaction.reasoning_selection_revision,
                    );
                }
                if runtime_changed || compaction_view_changed {
                    output_limit_retry = false;
                    core.set_response_protocol(config.response_protocol);
                    profile = negotiate_interaction_for_turn(
                        model_client,
                        config,
                        request.audit_file,
                        ui,
                        request.session,
                        false,
                    )
                    .profile;
                    core.set_interaction_profile(&profile);
                    ui.on_interaction_profile(&profile);
                    step = CoreStep::NeedModel {
                        prompt: core.build_next_prompt(),
                        rounds_remaining: core.remaining_rounds(),
                    };
                    continue;
                }
                if let Some(update) = ui.take_live_mcp_update() {
                    match core.apply_live_mcp_update(update) {
                        Ok(true) => {
                            output_limit_retry = false;
                            step = CoreStep::NeedModel {
                                prompt: core.build_next_prompt(),
                                rounds_remaining: core.remaining_rounds(),
                            };
                            continue;
                        }
                        Ok(false) => {}
                        Err(error) => ui.on_model_error(&error),
                    }
                }
                if let Some(context) = ui.take_resident_work_refresh() {
                    // An unchanged refresh must not consume a model round, enqueue
                    // an input or add even a one-line compaction reminder.
                    if core.refresh_resident_work(&context) {
                        output_limit_retry = false;
                        step = CoreStep::NeedModel {
                            prompt: core.build_next_prompt(),
                            rounds_remaining: core.remaining_rounds(),
                        };
                        continue;
                    }
                }
                let supplements = normalize_user_supplements_with_context(
                    ui.drain_user_supplements_with_context(),
                );
                // This drain IS the `wait_event` request baseline (I3): it
                // takes the whole queue under the mailbox lock, so whatever
                // is queued afterwards is "input the model has not seen" and
                // the next wait reports it. No boundary hook and no stored
                // timestamp: the queue's membership is the baseline.
                // Draining the mailbox can turn a compact marker into a request
                // without returning any user text. Consume it before dispatch.
                if ui.take_manual_context_compress_request() {
                    core.request_manual_context_compress();
                }
                if !supplements.is_empty() {
                    if let Some(next_step) = core.append_user_supplements_with_context_and_audit(
                        supplements,
                        request.audit_file,
                        request.session,
                        &turn_id,
                    ) {
                        output_limit_retry = false;
                        step = next_step;
                    }
                    continue;
                }
                // Reminders guide an already-running model turn. Never inject one
                // before the first model request, even when runtime preparation
                // has already crossed a time boundary.
                // A routine reminder must not replace the temporary repair
                // prompt or invalidate its request-local output reservation.
                if !output_limit_retry
                    && rounds > 0
                    && reminders_evaluated_after_round != Some(rounds)
                {
                    // Evaluate once per dispatch boundary, not once per prompt
                    // rebuild. Slow host work must not accumulate time reminders
                    // before the same model request can leave this loop.
                    reminders_evaluated_after_round = Some(rounds);
                    let mut injected = false;
                    if let Some(reminder) = progress_reminder.take_due() {
                        core.submit_prompt_component(
                            PromptComponentRole::system(),
                            "turn_progress_reminder",
                            reminder,
                            "turn_runtime",
                        );
                        injected = true;
                    }
                    let active_elapsed = start.elapsed().saturating_sub(user_wait_this_turn);
                    let time_reminders = reminders.take_due_time(active_elapsed);
                    if !time_reminders.is_empty() {
                        for reminder in time_reminders {
                            core.submit_prompt_component(
                                PromptComponentRole::system(),
                                "turn_time_reminder",
                                reminder,
                                "turn_runtime",
                            );
                        }
                        injected = true;
                    }
                    let round_reminders = reminders.take_due_rounds(rounds);
                    if !round_reminders.is_empty() {
                        for reminder in round_reminders {
                            core.submit_prompt_component(
                                PromptComponentRole::system(),
                                "turn_round_reminder",
                                reminder,
                                "turn_runtime",
                            );
                        }
                        injected = true;
                    }
                    if injected {
                        step = CoreStep::NeedModel {
                            prompt: core.build_next_prompt(),
                            rounds_remaining: core.remaining_rounds(),
                        };
                        continue;
                    }
                }
                rounds += 1;
                redispatching_retry_round = false;
                if should_reprobe_negative_capability(config, &profile, rounds) {
                    let identity = crate::capability_probe_identity(config);
                    ui.on_core_topic_events(&[crate::capability_negotiation_topic_event(
                        request.session,
                        "retrying",
                        identity.as_ref(),
                        Some(&profile),
                        Some("periodic_negative_capability_reprobe"),
                    )]);
                    let outcome = negotiate_interaction_for_turn(
                        model_client,
                        config,
                        request.audit_file,
                        ui,
                        request.session,
                        true,
                    );
                    if outcome.profile.resolved_mode == crate::ToolCallMode::Native
                        && outcome.persisted_probe.is_none()
                    {
                        if let Some(identity) = identity.as_ref() {
                            ui.on_persisted_capability_probe(identity, None);
                        }
                        config.interaction.persisted_capability_probe = None;
                    }
                    profile = outcome.profile;
                    core.set_interaction_profile(&profile);
                    ui.on_interaction_profile(&profile);
                }
                let mut action_runtime = TurnActionRuntime::new(ui);
                let prompt =
                    core.build_model_request_prompt_with_runtime(prompt, &mut action_runtime);
                let mut interaction_request = core.model_interaction_request(prompt);
                // Core owns the turn's image table: the Host supplies the
                // bytes once; every round sends what the model has not
                // released at a compaction.
                if rounds == 1 {
                    core.set_turn_input_images(request.images);
                }
                let (live_images, live_groups) = core.live_turn_images();
                interaction_request.images = live_images;
                interaction_request.supplement_image_groups = live_groups;
                // Every round anchors the turn's images to the turn's input
                // block; a trailing image-only user message per round made the
                // model re-acknowledge "a new screenshot" in every round.
                interaction_request.images_delta_id = core
                    .turn_input_delta_id()
                    .map(str::to_string)
                    .filter(|_| !interaction_request.images.is_empty());
                let reasoning_upgrade = apply_reasoning_change_trailer(
                    config,
                    &mut interaction_request,
                    previous_reasoning.as_deref(),
                );
                if !native_compaction_attempted
                    && core.native_compaction_required()
                    && crate::native_compaction_attempt_allowed(config)
                {
                    native_compaction_attempted = true;
                    match run_native_compaction(
                        core,
                        config,
                        model_client,
                        &interaction_request,
                        request.audit_file,
                        ui,
                        request.session,
                        &mut turn_projection,
                        rounds,
                    ) {
                        NativeCompactionOutcome::Compacted => {
                            output_limit_retry = false;
                            step = CoreStep::NeedModel {
                                prompt: core.build_next_prompt(),
                                rounds_remaining: core.remaining_rounds(),
                            };
                            continue;
                        }
                        // The loop head consumes the still-set cancel flag and
                        // emits the authoritative cancelled turn outcome.
                        NativeCompactionOutcome::Cancelled => continue,
                        NativeCompactionOutcome::Fallback => {}
                    }
                }
                if let Some(retry) = &retry_routes.resume {
                    retry.apply_downgrades(&mut interaction_request);
                }
                let attempt_config = std::mem::take(&mut output_limit_retry)
                    .then(|| {
                        output_limit_retry_config(
                            config,
                            &interaction_request,
                            latest_usage.as_ref(),
                        )
                    })
                    .flatten();
                let api_payload = crate::prepare_model_interaction_http_request(
                    attempt_config.as_ref().unwrap_or(config),
                    &interaction_request,
                )
                .model_request
                .body;
                let reasoning = request_reasoning(config, &interaction_request);
                let dispatched_reasoning =
                    reasoning_upgrade.as_ref().map(|change| change.to.clone());
                let mut waiting = turn_projection.waiting_model(rounds, reasoning);
                if retry_routes
                    .resume
                    .as_ref()
                    .is_some_and(|retry| retry.rate_limited)
                {
                    // Rebuilding the same unanswered request must not briefly clear 429.
                    waiting = turn_projection.set_model_rate_limited(true);
                }
                publish_turn_projection(ui, waiting);
                ui.on_reasoning_upgrade(reasoning_upgrade);
                // Inline history already lives in the prompt deltas. Only native
                // requests carry additional structured exchanges on the wire.
                let mut composition = core.prompt_composition();
                if interaction_request.is_native() {
                    let history =
                        crate::model_api::native_history_chars(config.api_protocol, &api_payload);
                    composition.interaction.ascii += history.ascii;
                    composition.interaction.non_ascii += history.non_ascii;
                }
                ui.on_prompt_composition(&composition);
                ui.on_model_api_request(rounds, &interaction_request, &api_payload);
                last_round_for_preview = rounds;
                let model_call = call_model_with_system_retries(
                    model_client,
                    config,
                    attempt_config.as_ref(),
                    &interaction_request,
                    request.audit_file,
                    ui,
                    &mut profiler,
                    request.session,
                    &turn_id,
                    &mut response_preview,
                    failover,
                    &mut consecutive_endpoint_failures,
                    &mut retry_routes,
                    core,
                    rounds,
                    &mut turn_projection,
                );
                match model_call {
                    Ok(
                        RetryOutcome::RouteChanged { waited } | RetryOutcome::Rebuild { waited },
                    ) => {
                        model_wait_this_turn = model_wait_this_turn.saturating_add(waited);
                        if take_cancel_request(ui, &mut turn_projection) {
                            break cancelled_turn_parts(core.current_stats(), latest_usage.clone());
                        }
                        let resume = retry_routes.resume.as_ref();
                        if resume.is_none() {
                            publish_turn_projection(
                                ui,
                                turn_projection.set_model_rate_limited(false),
                            );
                            consecutive_endpoint_failures = 0;
                        } else {
                            output_limit_retry = attempt_config.is_some();
                        }
                        redispatching_retry_round = true;
                        ui.on_model_service_route_applied(core, config);
                        project_turn_reasoning(
                            core,
                            config,
                            resume.is_none_or(|retry| retry.reset_offset),
                        );
                        core.set_response_protocol(config.response_protocol);
                        core.sync_native_compaction_view(&crate::native_compaction_identity(
                            config,
                        ));
                        profile = negotiate_interaction_for_turn(
                            model_client,
                            config,
                            request.audit_file,
                            ui,
                            request.session,
                            false,
                        )
                        .profile;
                        core.set_interaction_profile(&profile);
                        ui.on_interaction_profile(&profile);
                        rounds = rounds.saturating_sub(1);
                        step = CoreStep::NeedModel {
                            prompt: core.build_next_prompt(),
                            rounds_remaining: core.remaining_rounds(),
                        };
                        continue;
                    }
                    Ok(RetryOutcome::Response(response)) => {
                        model_wait_this_turn = model_wait_this_turn.saturating_add(
                            response.model_wait.saturating_add(response.retry_wait),
                        );
                        if take_cancel_request(ui, &mut turn_projection) {
                            break cancelled_turn_parts(core.current_stats(), latest_usage.clone());
                        }
                        retry_routes.clear();
                        if dispatched_reasoning.is_some() {
                            previous_reasoning = dispatched_reasoning;
                        }
                        publish_turn_projection(
                            ui,
                            turn_projection.set_activity(TurnActivity::Running),
                        );
                        if response.parallel_tool_control_omitted {
                            profile.parallel_supported = false;
                            profile.parallel_enabled = false;
                            profile.source = crate::CapabilityProbeSource::Fallback;
                            profile.reason =
                                crate::negotiation::PARALLEL_CONTROL_UNSUPPORTED_REASON.to_string();
                            profile.observed_tool_calls = response.response.tool_calls.len();
                            core.set_interaction_profile(&profile);
                            ui.on_interaction_profile(&profile);
                            if let Some(identity) = crate::capability_probe_identity(config) {
                                let record = crate::PersistedCapabilityProbe {
                                    identity: identity.clone(),
                                    native_supported: true,
                                    parallel_supported: false,
                                    observed_tool_calls: profile.observed_tool_calls,
                                    reason: profile.reason.clone(),
                                };
                                config.interaction.persisted_capability_probe =
                                    Some(record.clone());
                                ui.on_persisted_capability_probe(&identity, Some(&record));
                            }
                        }
                        if response.reasoning_input_rejected {
                            core.note_reasoning_input_rejected();
                        }
                        latest_usage = Some(response.response.usage.clone());
                        ui.on_model_interaction_reasoning(
                            rounds,
                            &response.reasoning,
                            response.reasoning_truncated,
                        );
                        core.set_model_reasoning(&response.reasoning, response.reasoning_truncated);
                        if !core.should_suppress_model_response(&response.response) {
                            ui.on_model_interaction_response(rounds, &response.response);
                        }
                        let continue_supplements_after_final_answer =
                            ui.continue_supplements_after_final_answer();
                        let mut action_runtime = TurnActionRuntime::new(ui);
                        action_runtime.projection = Some(&mut turn_projection);
                        action_runtime.preview =
                            Some((&mut response_preview, request.session, &turn_id));
                        let truncated = response.response.truncated;
                        step = core.apply_model_response_with_repair_audit_and_runtime(
                            response.response,
                            request.audit_file,
                            request.session,
                            &turn_id,
                            &mut action_runtime,
                        );
                        output_limit_retry =
                            truncated && matches!(step, CoreStep::NeedModel { .. });
                        // Optimistic finish adjudication: a streamed
                        // task_finished summary stays provisional until the
                        // authoritative step is known. A terminal stop confirms
                        // it as Final; an intercepted or failed finish (memo
                        // guard, approval, failed actions, round limit) demotes
                        // it to a settled intermediate so the answer area stops
                        // claiming it while the turn keeps working.
                        if let Some((preview, session, turn_id)) = action_runtime.preview.as_mut() {
                            if preview.finish_pending() {
                                preview.resolve_finish(is_terminal_stop(&step));
                            }
                            preview.publish(action_runtime.ui, session, turn_id);
                        }
                        if let Some((has_tool_call, has_free_talk)) =
                            action_runtime.take_model_response_progress()
                        {
                            progress_reminder.observe(has_tool_call, has_free_talk);
                        }
                        user_wait_this_turn =
                            user_wait_this_turn.saturating_add(action_runtime.user_wait());
                        if !is_terminal_stop(&step)
                            && (!matches!(step, CoreStep::Final(_))
                                || continue_supplements_after_final_answer)
                        {
                            let dispatch_waited = action_runtime.dispatch_timeout;
                            let mut all_supplements = action_runtime
                                .take_pending_supplements()
                                .into_iter()
                                .map(UserSupplement::from)
                                .collect::<Vec<_>>();
                            all_supplements.extend(normalize_user_supplements_with_context(
                                ui.drain_user_supplements_with_context(),
                            ));
                            if !all_supplements.is_empty() {
                                if let Some(waited) = dispatch_waited {
                                    core.submit_prompt_component(
                                        PromptComponentRole::system(),
                                        "user_supplement_action_dispatch_timeout",
                                        user_supplement_dispatch_timeout_component_text(waited),
                                        "turn_runtime",
                                    );
                                }
                                if let Some(next_step) = core
                                    .append_user_supplements_with_context_and_audit(
                                        all_supplements,
                                        request.audit_file,
                                        request.session,
                                        &turn_id,
                                    )
                                {
                                    output_limit_retry = false;
                                    step = next_step;
                                }
                            }
                        }
                    }
                    Err(err) => {
                        if take_cancel_request(ui, &mut turn_projection) {
                            break cancelled_turn_parts(core.current_stats(), latest_usage.clone());
                        }
                        publish_turn_projection(
                            ui,
                            turn_projection.set_activity(TurnActivity::Running),
                        );
                        // A rejected native tool-call payload is a protocol
                        // violation, not a dead endpoint: the response never
                        // reached action execution, so ask for corrected tool
                        // calls instead of failing the whole turn.
                        if is_invalid_native_tool_call_error(&err) {
                            let mut repair_runtime = TurnActionRuntime::new(ui);
                            if let Some(next_step) =
                                core.request_native_tool_call_repair(&err, &mut repair_runtime)
                            {
                                step = next_step;
                                continue;
                            }
                        }
                        // A failing endpoint must not burn unbounded backoff
                        // when an ordered failover chain is available: once the
                        // consecutive-failure threshold is reached (tight for
                        // rate-limit quota windows, looser for transient system
                        // errors), switch and retry this round on the next
                        // endpoint.
                        if is_retryable_model_system_error(&err)
                            || is_endpoint_unavailable_error(&err)
                        {
                            // A Host route update queued while this request
                            // was in flight (e.g. the user reordering the
                            // chain during rate-limit retries) must win over
                            // the stale snapshot before the failover advances
                            // through it.
                            let failed_endpoint = config.interaction.model_endpoint_id.clone();
                            let prior_selection = config.interaction.reasoning_selection_revision;
                            let rate_limited = is_model_rate_limited_error(&err);
                            // A transient final strike after a quota failover must not
                            // revive an exhausted head from an ordinary refresh.
                            let route_changed = !rate_limited
                                && retry_routes.apply_unfiltered(ui, core, config, failover);
                            if route_changed {
                                project_turn_reasoning(
                                    core,
                                    config,
                                    failed_endpoint != config.interaction.model_endpoint_id
                                        || prior_selection
                                            != config.interaction.reasoning_selection_revision,
                                );
                            }
                            if route_changed
                                && config.interaction.model_endpoint_id.as_deref()
                                    != failed_endpoint.as_deref()
                            {
                                consecutive_endpoint_failures = 0;
                                ui.on_core_topic_events(&[
                                    crate::host::model_endpoint_switched_topic_event(
                                        request.session,
                                        config,
                                    ),
                                ]);
                                core.set_response_protocol(config.response_protocol);
                                core.set_max_llm_input_tokens(config.max_llm_input_tokens);
                                profile = negotiate_interaction_for_turn(
                                    model_client,
                                    config,
                                    request.audit_file,
                                    ui,
                                    request.session,
                                    false,
                                )
                                .profile;
                                core.set_interaction_profile(&profile);
                                ui.on_interaction_profile(&profile);
                                rounds = rounds.saturating_sub(1);
                                step = CoreStep::NeedModel {
                                    prompt: core.build_next_prompt(),
                                    rounds_remaining: core.remaining_rounds(),
                                };
                                continue;
                            }
                            if !failover.is_empty() {
                                if rate_limited {
                                    retry_routes.remember(config);
                                    redispatching_retry_round = true;
                                }
                                ui.on_core_topic_events(&[
                                    crate::host::model_endpoint_failover_topic_event(
                                        request.session,
                                        "switching",
                                        config.interaction.model_endpoint_id.as_deref(),
                                        Some(config.model.as_str()),
                                        Some(config.base_url.as_str()),
                                        Some(&err),
                                    ),
                                ]);
                                if retry_routes.traversed.len() < RoundRetryRoutes::LIMIT {
                                    retry_routes.traversed.push(QuotaRoute::of(config));
                                }
                                *config = failover.remove(0);
                                project_turn_reasoning(core, config, true);
                                consecutive_endpoint_failures = 0;
                                ui.on_core_topic_events(&[
                                    crate::host::model_endpoint_switched_topic_event(
                                        request.session,
                                        config,
                                    ),
                                ]);
                                core.set_response_protocol(config.response_protocol);
                                core.set_max_llm_input_tokens(config.max_llm_input_tokens);
                                profile = negotiate_interaction_for_turn(
                                    model_client,
                                    config,
                                    request.audit_file,
                                    ui,
                                    request.session,
                                    false,
                                )
                                .profile;
                                core.set_interaction_profile(&profile);
                                ui.on_interaction_profile(&profile);
                                rounds = rounds.saturating_sub(1);
                                step = CoreStep::NeedModel {
                                    prompt: core.build_next_prompt(),
                                    rounds_remaining: core.remaining_rounds(),
                                };
                                continue;
                            }
                        }
                        if is_model_input_too_large_error(&err) {
                            if let Some(recovery) = core.recover_from_model_input_too_large(&err) {
                                let _ = append_audit_event(
                                    request.audit_file,
                                    &model_input_overflow_recovery_audit_event(
                                        request.session,
                                        &turn_id,
                                        &recovery.removed_delta_id,
                                        recovery.removed_action_output_bytes,
                                        &err,
                                    ),
                                );
                                step = recovery.step;
                                continue;
                            }
                        }
                        ui.on_model_error(&err);
                        core.record_turn_error_audit(
                            request.audit_file,
                            request.session,
                            &turn_id,
                            &err,
                        );
                        break turn_stop_parts(TurnStopSummary::model_error(err));
                    }
                }
            }
            CoreStep::RoundLimitReached { max_rounds } => {
                let decision_request = RoundLimitDecisionRequest::new(max_rounds);
                publish_turn_projection(
                    ui,
                    turn_projection.set_activity(TurnActivity::WaitingUser),
                );
                ui.pause_for_user_decision();
                let user_wait_start = Instant::now();
                let should_continue = ui
                    .request_host_decision_topic(
                        request.session,
                        HostDecisionRequest::RoundLimitContinue(decision_request),
                    )
                    .as_bool();
                user_wait_this_turn = user_wait_this_turn.saturating_add(user_wait_start.elapsed());
                publish_turn_projection(ui, turn_projection.set_activity(TurnActivity::Running));
                match core.resolve_round_limit_with_audit(
                    decision_request,
                    should_continue,
                    latest_usage.clone(),
                    request.audit_file,
                    request.session,
                    &turn_id,
                ) {
                    RoundLimitResolution::Continue(next_step) => {
                        step = next_step;
                        ui.resume_after_user_decision();
                    }
                    RoundLimitResolution::Stop(stop) => break turn_stop_parts(stop),
                }
            }
            CoreStep::Final(turn) => {
                if let Some(stop) = turn.stop_summary {
                    // task_finished keeps its summary as the user-visible
                    // final answer text; stop metadata still records why.
                    let text = match stop.detail {
                        crate::host::TurnStopDetail::TurnFinished { .. } => turn.final_answer,
                        _ => String::new(),
                    };
                    break (text, Some(stop.into_stopped_turn()), None);
                }
                if ui.continue_supplements_after_final_answer() {
                    let supplements = normalize_user_supplements_with_context(
                        ui.drain_user_supplements_with_context(),
                    );
                    if !supplements.is_empty() {
                        if let Some(next_step) = core
                            .append_user_supplements_with_context_and_audit(
                                supplements,
                                request.audit_file,
                                request.session,
                                &turn_id,
                            )
                        {
                            step = next_step;
                            continue;
                        }
                    }
                }
                break (
                    turn.final_answer,
                    None,
                    Some((
                        turn.stats,
                        latest_usage,
                        turn.repair_issue,
                        turn.toolgen_retrospect,
                    )),
                );
            }
        }
    };

    let elapsed = start.elapsed().saturating_sub(user_wait_this_turn);
    let mut outcome = match (stopped, final_parts) {
        (Some(stopped), None) => TurnOutcome::stopped(text, stopped, elapsed),
        (None, Some((stats, latest_usage, repair_issue, toolgen_retrospect))) => {
            TurnOutcome::final_response(text, stats, latest_usage, repair_issue, elapsed)
                .with_toolgen_retrospect(toolgen_retrospect)
        }
        _ => unreachable!("session turn loop must produce exactly one outcome kind"),
    };
    if outcome.stop_reason == Some(TurnStopReason::CancelledByUser) {
        response_preview.interrupt("cancelled");
        response_preview.publish(ui, request.session, &turn_id);
        // Stop performs an immediate best-effort resource sweep. Repeat it at
        // the authoritative turn boundary to catch a background job whose
        // registration raced the first sweep.
        core.cancel_background_resources_for_session(request.session);
        core.mark_user_interrupted_work();
    }
    if outcome.stop_reason == Some(TurnStopReason::TurnFinished)
        && !outcome.text.is_empty()
        && !response_preview.finish_confirmed_final(&outcome.text)
    {
        // A task_finished summary otherwise reaches live UIs only with the
        // authoritative turn_finished delivery, which the host emits after its
        // terminal persistence. Route the answer through the same provisional
        // Final preview path the streamed <final_answer> protocol already uses,
        // while the turn projection is still Active, so stream UIs render it
        // immediately instead of showing an empty answer area. An optimistically
        // streamed summary that already settled Final with the same text skips
        // the redundant replacement publish.
        response_preview.begin(last_round_for_preview);
        if response_preview
            .append(PublicTextTarget::Response, &outcome.text)
            .is_ok()
        {
            response_preview.validated(true, true);
            response_preview.publish(ui, request.session, &turn_id);
        }
    }
    let mut action_runtime = TurnActionRuntime::new(ui);
    if outcome.stop_reason == Some(TurnStopReason::CancelledByUser) {
        // A user stop abandons the turn's authority: the memo must not
        // outlive it as stale state. Close it on runtime authority so the
        // next turn starts clean and can recreate it from the new input.
        if let Some(_memo) = core.force_close_memo_on_interrupt() {
            action_runtime.on_core_topic_events(&[crate::host::memo_topic_event_with_op(
                request.session.to_string(),
                None,
                "force_deleted",
            )]);
        }
    }
    outcome =
        outcome.with_running_jobs(core.consume_completed_shell_jobs_for_session_with_runtime(
            request.session,
            Some(&mut action_runtime),
        ));
    if let Some(profiler) = profiler {
        profiler.record_turn(elapsed, model_wait_this_turn);
    }
    core.record_turn_final_audit(request.audit_file, request.session, &turn_id, &outcome);
    core.finish_action_audit_turn();
    core.reset_turn_reasoning();
    core.set_wait_event_available(false);
    publish_turn_projection(ui, turn_projection.close_input());
    let projection_outcome = projection_outcome_from_turn_outcome(&outcome);
    publish_turn_projection(ui, turn_projection.finish(projection_outcome));
    outcome
}

fn user_supplement_dispatch_timeout_component_text(waited: Duration) -> String {
    format!(
        "USER_SUPPLEMENT_ACTION_DISPATCH_TIMEOUT\nThe next model dispatch was delayed because the oldest accepted user supplement waited {} ms while local work held the turn. That local work may have been interrupted and its result may be missing or partial; do not invent it. Reassess the authoritative runtime state below, including still-running work, then apply the following user input.",
        waited.as_millis()
    )
}

fn publish_turn_projection(ui: &mut dyn TurnUi, projection: Option<TurnProjection>) {
    if let Some(projection) = projection {
        ui.on_turn_projection(&projection);
    }
}

fn take_cancel_request(ui: &mut dyn TurnUi, turn_projection: &mut TurnProjectionState) -> bool {
    if !ui.take_cancel_request() {
        return false;
    }
    publish_turn_projection(ui, turn_projection.request_stop());
    true
}

fn projection_outcome_from_turn_outcome(outcome: &TurnOutcome) -> TurnProjectionOutcome {
    match outcome.stop_reason {
        None => TurnProjectionOutcome::Completed,
        Some(TurnStopReason::CancelledByUser) => TurnProjectionOutcome::Cancelled,
        Some(TurnStopReason::TurnFinished) => TurnProjectionOutcome::Completed,
        Some(TurnStopReason::ModelError) => TurnProjectionOutcome::Failed {
            code: "model_error".to_string(),
        },
        Some(TurnStopReason::ProtocolRepairFailed) => TurnProjectionOutcome::Failed {
            code: "protocol_repair_failed".to_string(),
        },
        Some(TurnStopReason::OutputLimitStoppedByUser) => TurnProjectionOutcome::Interrupted {
            code: "output_limit_stopped_by_user".to_string(),
        },
        Some(TurnStopReason::RoundLimitReached) => TurnProjectionOutcome::Interrupted {
            code: "round_limit_reached".to_string(),
        },
    }
}

fn is_terminal_stop(step: &CoreStep) -> bool {
    matches!(step, CoreStep::Final(turn) if turn.stop_summary.is_some())
}

struct TurnActionRuntime<'a> {
    projection: Option<&'a mut TurnProjectionState>,
    ui: &'a mut dyn TurnUi,
    pending_supplements: Vec<String>,
    user_wait: Duration,
    model_response_progress: Option<(bool, bool)>,
    preview: Option<(&'a mut TurnResponsePreview, &'a str, &'a str)>,
    dispatch_timeout: Option<Duration>,
}

impl<'a> TurnActionRuntime<'a> {
    fn new(ui: &'a mut dyn TurnUi) -> Self {
        Self {
            ui,
            projection: None,
            pending_supplements: Vec::new(),
            user_wait: Duration::ZERO,
            model_response_progress: None,
            preview: None,
            dispatch_timeout: None,
        }
    }

    fn take_pending_supplements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_supplements)
    }

    fn user_wait(&self) -> Duration {
        self.user_wait
    }

    fn take_model_response_progress(&mut self) -> Option<(bool, bool)> {
        self.model_response_progress.take()
    }
}

impl ActionRuntime for TurnActionRuntime<'_> {
    fn take_model_tool_result_bytes_update(&mut self) -> Option<usize> {
        self.ui.take_model_tool_result_bytes_update()
    }

    fn on_model_response_validated(&mut self, accepted: bool, final_response: bool) {
        if let Some((preview, session, turn_id)) = self.preview.as_mut() {
            preview.validated(accepted, final_response);
            preview.publish(self.ui, session, turn_id);
        }
    }

    fn should_cancel(&mut self) -> bool {
        self.ui.is_cancel_requested()
    }

    fn wait_for_wake(
        &mut self,
        request: crate::WaitEventRequest,
        pending_job: &dyn Fn() -> bool,
        effective_context: &dyn Fn(crate::WaitEventContext<'_>) -> bool,
    ) -> crate::WaitEventResult {
        if self.ui.supports_wait_event() {
            self.ui
                .wait_for_wake(request, pending_job, effective_context)
        } else {
            crate::WaitEventResult::Unavailable
        }
    }

    fn should_force_handoff(&mut self) -> bool {
        if self.dispatch_timeout.is_none() {
            self.dispatch_timeout = self.ui.take_user_supplement_model_dispatch_timeout();
        }
        self.dispatch_timeout.is_some()
    }

    fn post_local_content(&mut self, event: &CoreTopicEvent) -> bool {
        self.ui.post_local_content(event)
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        self.ui.on_core_topic_events(events);
    }

    /// Background render probe, not a user decision: the turn keeps running and
    /// the user is never asked to confirm. A client that cannot answer in time
    /// simply leaves the static validation as the verdict.
    fn request_diagram_review(&mut self, event: &CoreTopicEvent) -> Option<crate::TopicReply> {
        self.projection.as_ref()?;
        self.ui.request_diagram_review(event)
    }

    fn endpoint_command(
        &mut self,
        command: crate::endpoint::Command,
    ) -> Result<serde_json::Value, String> {
        self.ui.endpoint_command(command)
    }

    fn confirm_endpoint(&mut self, event: &CoreTopicEvent) -> crate::HostDecision {
        let Some(projection) = self.projection.as_deref_mut() else {
            return crate::HostDecision::Decline;
        };
        publish_turn_projection(self.ui, projection.set_activity(TurnActivity::WaitingUser));
        self.ui.pause_for_user_decision();
        let start = Instant::now();
        let decision = self.ui.confirm_endpoint(event);
        self.user_wait = self.user_wait.saturating_add(start.elapsed());
        self.ui.resume_after_user_decision();
        publish_turn_projection(self.ui, projection.set_activity(TurnActivity::Running));
        decision
    }

    fn request_mail_send(&mut self, event: &CoreTopicEvent) -> Option<crate::MailSendReply> {
        self.ui.request_mail_send(event)
    }

    fn request_external_reply(
        &mut self,
        event: &CoreTopicEvent,
    ) -> Option<crate::ExternalReplyReceipt> {
        self.ui.request_external_reply(event)
    }

    fn post_choice(&mut self, event: &CoreTopicEvent) -> bool {
        self.ui.post_choice(event)
    }

    fn on_model_response_parsed(
        &mut self,
        tool_count: usize,
        has_free_talk: bool,
        has_tool_call: bool,
    ) {
        self.model_response_progress = Some((has_tool_call, has_free_talk));
        self.ui.on_model_response_parsed(tool_count);
    }

    fn on_long_running_command(
        &mut self,
        _status: &LongRunningCommandStatus,
    ) -> LongRunningCommandDecision {
        LongRunningCommandDecision::Continue
    }
}

/// Debug-only reasoning capture bound. The dump is meant for developers, so
/// keep enough text to understand the model's thinking without letting a
/// pathological stream grow the retained entry without limit.
const MAX_DEBUG_REASONING_BYTES: usize = 64 * 1024;

fn append_debug_reasoning(buffer: &mut String, text: &str, truncated: &mut bool) {
    if text.is_empty() || *truncated {
        return;
    }
    let remaining = MAX_DEBUG_REASONING_BYTES.saturating_sub(buffer.len());
    if text.len() <= remaining {
        buffer.push_str(text);
        return;
    }
    let mut cut = remaining;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    buffer.push_str(&text[..cut]);
    *truncated = true;
}

enum RetryOutcome {
    Response(ModelCallOutcome<LlmResponse>),
    RouteChanged { waited: Duration },
    Rebuild { waited: Duration },
}

/// A new batch can change the prompt and available tools without starting a
/// new attempt. Keep the original budget and request-local protocol fallbacks.
#[derive(Default)]
struct RetryProgress {
    attempt: u32,
    parallel_tool_control_omitted: bool,
    reasoning_input_rejected: bool,
    rate_limited: bool,
    reset_offset: bool,
}

impl RetryProgress {
    fn apply_downgrades(&self, request: &mut ModelInteractionRequest) {
        if self.parallel_tool_control_omitted {
            request.send_parallel_tool_calls = false;
            request.parallel_tool_calls = false;
        }
        if self.reasoning_input_rejected {
            for exchange in &mut request.native_exchanges {
                for call in &mut exchange.calls {
                    call.assistant_continuation = None;
                }
            }
        }
    }
}

/// The live chain is bounded by the Host. Also bound revisions that could
/// otherwise keep replacing the route indefinitely within one formal round.
#[derive(Default)]
struct RoundRetryRoutes {
    exhausted: Vec<QuotaRoute>,
    // A manual pick can revisit an endpoint, including one that never failed.
    // Bound route changes separately from the set of real quota failures.
    changes: usize,
    // Do not spend the explicit pick budget on ordinary batch updates.
    refreshes: usize,
    // Unlike quota exhaustion, a traversed standby is local to the current
    // automatic traversal. An explicit new pick starts a fresh traversal.
    traversed: Vec<QuotaRoute>,
    resume: Option<RetryProgress>,
}

#[derive(Clone, Copy)]
enum RetryRouteTrigger<'a> {
    Quota(&'a str),
    Transient(&'a str),
    BeforeDispatch,
}

#[derive(PartialEq, Eq)]
struct QuotaRoute {
    id: Option<String>,
    protocol: crate::ApiProtocol,
    base_url: String,
    model: String,
}

impl QuotaRoute {
    fn of(config: &ModelServiceConfig) -> Self {
        Self {
            id: config.interaction.model_endpoint_id.clone(),
            protocol: config.api_protocol,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            model: config.model.clone(),
        }
    }

    fn matches(&self, candidate: &ModelServiceConfig) -> bool {
        match (&self.id, &candidate.interaction.model_endpoint_id) {
            (Some(id), Some(other)) => id == other,
            _ => {
                self.protocol == candidate.api_protocol
                    && self.base_url == candidate.base_url.trim_end_matches('/')
                    && self.model == candidate.model
            }
        }
    }

    fn is_same_route(left: &ModelServiceConfig, right: &ModelServiceConfig) -> bool {
        match (
            &left.interaction.model_endpoint_id,
            &right.interaction.model_endpoint_id,
        ) {
            (Some(id), Some(other)) => id == other,
            _ => {
                left.api_protocol == right.api_protocol
                    && left.base_url.trim_end_matches('/') == right.base_url.trim_end_matches('/')
                    && left.model == right.model
            }
        }
    }
}

impl RoundRetryRoutes {
    const LIMIT: usize = 20;

    fn remember(&mut self, config: &ModelServiceConfig) {
        if self.exhausted.len() < Self::LIMIT
            && !self.exhausted.iter().any(|prior| prior.matches(config))
        {
            self.exhausted.push(QuotaRoute::of(config));
        }
    }

    fn clear(&mut self) {
        self.exhausted.clear();
        self.changes = 0;
        self.refreshes = 0;
        self.traversed.clear();
        self.resume = None;
    }

    fn traversed(&self, config: &ModelServiceConfig) -> bool {
        self.traversed.iter().any(|old| old.matches(config))
    }

    /// Refresh a committed route in place, never choose a new retry target.
    /// Called only after backoff or at the terminal strike, not by the wait
    /// poller. A newer explicit pick is exclusively owned by `adopt`.
    fn refresh_current(
        &mut self,
        ui: &mut dyn TurnUi,
        config: &mut ModelServiceConfig,
        failover: &mut Vec<ModelServiceConfig>,
        session: &str,
        retry: &mut RetryProgress,
    ) -> bool {
        if self.refreshes >= Self::LIMIT || self.traversed.len() >= Self::LIMIT {
            return false;
        }
        let Some(id) = config.interaction.model_endpoint_id.as_ref() else {
            return false;
        };
        let mut standby = false;
        let mut select = |primary: &ModelServiceConfig, chain: &[ModelServiceConfig]| {
            if primary.interaction.has_pending_preference()
                || primary.interaction.model_route_revision
                    <= config.interaction.model_route_revision
            {
                return None;
            }
            standby = primary.interaction.model_endpoint_id.as_ref() != Some(id);
            if standby
                && !self.traversed(primary)
                && !self.exhausted.iter().any(|old| old.matches(primary))
            {
                return None;
            }
            std::iter::once(primary)
                .chain(chain)
                .position(|candidate| candidate.interaction.model_endpoint_id.as_ref() == Some(id))
        };
        let Some((replacement, mut remaining)) = ui.take_pending_model_service_route(&mut select)
        else {
            return false;
        };
        self.refreshes += 1;
        // A committed preference list may include a head we already passed.
        remaining.retain(|candidate| {
            !self.traversed(candidate)
                && !self.exhausted.iter().any(|old| old.matches(candidate))
                && !candidate.interaction.rate_limit_cooldown
        });
        *failover = remaining;
        // Changes to routing metadata alone (notably an edited standby)
        // require neither another negotiation nor another preview of A.
        config.interaction.model_route_revision = replacement.interaction.model_route_revision;
        config.interaction.rate_limit_cooldown = replacement.interaction.rate_limit_cooldown;
        config.interaction.preferred_attempt = replacement.interaction.preferred_attempt.clone();
        let rebuild = *config != replacement;
        let provider_changed = config.model != replacement.model
            || config.api_protocol != replacement.api_protocol
            || config.response_protocol != replacement.response_protocol
            || config.base_url != replacement.base_url
            || config.openai_compatible.requirements.provider
                != replacement.openai_compatible.requirements.provider;
        if provider_changed {
            retry.parallel_tool_control_omitted = false;
            retry.reasoning_input_rejected = false;
        }
        retry.reset_offset = provider_changed
            || config.interaction.reasoning_selection_revision
                != replacement.interaction.reasoning_selection_revision;
        *config = replacement;
        if standby {
            ui.on_core_topic_events(&[crate::host::model_endpoint_switched_topic_event(
                session, config,
            )]);
        }
        rebuild
    }

    // Initial request assembly and ordinary non-quota terminal failover may
    // reload the chain. Count both against the same round-local change bound.
    fn apply_unfiltered(
        &mut self,
        ui: &mut dyn TurnUi,
        core: &mut AgentCore,
        config: &mut ModelServiceConfig,
        failover: &mut Vec<ModelServiceConfig>,
    ) -> bool {
        if !self.exhausted.is_empty()
            || !self.traversed.is_empty()
            || self.changes >= Self::LIMIT
            || !ui.apply_pending_model_service_route(core, config, failover)
        {
            return false;
        }
        self.changes += 1;
        true
    }

    fn adopt(
        &mut self,
        ui: &mut dyn TurnUi,
        config: &mut ModelServiceConfig,
        failover: &mut Vec<ModelServiceConfig>,
        trigger: RetryRouteTrigger<'_>,
        session: &str,
    ) -> bool {
        if self.changes >= Self::LIMIT {
            return false;
        }
        let current = &*config;
        let mut select = |primary: &ModelServiceConfig, standbys: &[ModelServiceConfig]| {
            // The slot is the newest committed batch. An unsent selection may
            // have been edited (same marker) or removed (even an unversioned
            // unbound template). Neither case is a retry of an attempted pick.
            let different_pick =
                primary.interaction.preferred_attempt != current.interaction.preferred_attempt;
            let superseded = matches!(trigger, RetryRouteTrigger::BeforeDispatch)
                && current.interaction.has_pending_preference()
                && (different_pick
                    || primary.interaction.model_route_revision
                        != current.interaction.model_route_revision);
            if superseded || (different_pick && primary.interaction.has_pending_preference()) {
                return Some(0);
            }
            if !matches!(trigger, RetryRouteTrigger::Quota(_))
                || self.exhausted.len() >= Self::LIMIT
            {
                return None;
            }
            let eligible = |candidate: &&ModelServiceConfig| {
                !QuotaRoute::is_same_route(current, candidate)
                    && !self.traversed(candidate)
                    && !self.exhausted.iter().any(|old| old.matches(candidate))
                    && !candidate.interaction.rate_limit_cooldown
            };
            let mut ordered = std::iter::once(primary).chain(standbys);
            let moved_primary = eligible(&primary);
            let added_eligible = ordered.clone().filter(eligible).any(|candidate| {
                !failover
                    .iter()
                    .any(|old| QuotaRoute::is_same_route(old, candidate))
            });
            if !moved_primary && !added_eligible {
                return None;
            }
            ordered.position(|candidate| eligible(&candidate))
        };
        let Some((replacement, replacement_failover)) =
            ui.take_pending_model_service_route(&mut select)
        else {
            return false;
        };
        self.changes += 1;
        let from = std::mem::replace(config, replacement);
        *failover = replacement_failover;
        if config.interaction.has_pending_preference() {
            self.traversed.clear();
        }
        if matches!(trigger, RetryRouteTrigger::Quota(_)) {
            self.remember(&from);
        }
        // A transient error or superseded, unsent pick is not exhaustion.
        // Keep the committed chain intact unless this round saw a real quota failure.
        if !self.exhausted.is_empty() {
            failover.retain(|candidate| {
                !self.traversed(candidate)
                    && !self.exhausted.iter().any(|old| old.matches(candidate))
                    && !candidate.interaction.rate_limit_cooldown
            });
        }
        let switched = crate::host::model_endpoint_switched_topic_event(session, config);
        match trigger {
            RetryRouteTrigger::Quota(error) | RetryRouteTrigger::Transient(error) => {
                ui.on_core_topic_events(&[
                    crate::host::model_endpoint_failover_topic_event(
                        session,
                        "switching",
                        from.interaction.model_endpoint_id.as_deref(),
                        Some(&from.model),
                        Some(&from.base_url),
                        Some(error),
                    ),
                    switched,
                ]);
            }
            RetryRouteTrigger::BeforeDispatch => ui.on_core_topic_events(&[switched]),
        }
        true
    }
}

/// An output-limit retry may reserve extra output only inside a known model's
/// validated budget. It never rewrites the endpoint or ratchets above twice
/// the configured output. Conservatively reserve the whole configured input
/// limit, and fall back when observed input already exceeded that reservation.
fn output_limit_retry_config(
    config: &ModelServiceConfig,
    request: &ModelInteractionRequest,
    previous_usage: Option<&UsageStats>,
) -> Option<ModelServiceConfig> {
    let model = crate::model_requirements::capabilities(config)?;
    if !request.images.is_empty()
        || !request.supplement_image_groups.is_empty()
        || !request.native_compaction_replays.is_empty()
        || previous_usage.is_some_and(|usage| usage.prompt_tokens > config.max_llm_input_tokens)
    {
        // Without a trustworthy per-request estimate for media or opaque
        // compaction, keep the configured reservation untouched.
        return None;
    }
    let output = config
        .max_llm_output_tokens
        .saturating_mul(2)
        .min(model.max_output)
        .min(
            model
                .context_window
                .saturating_sub(config.max_llm_input_tokens),
        );
    if output <= config.max_llm_output_tokens {
        return None;
    }
    let mut attempt = config.clone();
    attempt.max_llm_output_tokens = output;
    crate::model_requirements::validate_config(&attempt).ok()?;
    Some(attempt)
}

#[allow(clippy::too_many_arguments)]
fn call_model_with_system_retries(
    model_client: &mut dyn ModelClient,
    config: &mut ModelServiceConfig,
    attempt_config: Option<&ModelServiceConfig>,
    request: &ModelInteractionRequest,
    audit_file: &Path,
    ui: &mut dyn TurnUi,
    profiler: &mut Option<&mut RuntimeProfiler>,
    session: &str,
    turn_id: &str,
    preview: &mut TurnResponsePreview,
    failover: &mut Vec<ModelServiceConfig>,
    consecutive_failures: &mut u32,
    retry_routes: &mut RoundRetryRoutes,
    core: &AgentCore,
    round: u32,
    turn_projection: &mut TurnProjectionState,
) -> Result<RetryOutcome, String> {
    let retry_policy = model_system_retry_policy();
    let mut total_model_wait = Duration::ZERO;
    let mut total_retry_wait = Duration::ZERO;
    // External image supplements seal their own delta. Never key permission
    // by a content-derived image id: two sources may supply identical bytes.
    let grants: std::collections::HashMap<_, _> = core
        .turn_image_attachments
        .iter()
        .filter_map(|a| {
            if let crate::TurnImageAnchor::Supplement(delta) = &a.anchor {
                Some((delta.as_str(), a.revoked.as_ref()?))
            } else {
                None
            }
        })
        .collect();
    let live = |delta: &str| grants.get(delta).is_none_or(|token| !token.is_revoked());
    let mut effective_request = request.clone();
    let mut retry = retry_routes.resume.take().unwrap_or_default();
    // Streaming deltas arrive far faster than anyone reads; coalescing the
    // preview publishes to ~10x/second cuts wire traffic and, more
    // importantly, the client-side markdown re-render cost per arrival.
    // A frame withheld inside that window must still reach the UI when the
    // stream goes quiet: `preview_pending` remembers it and the transport's
    // cancellation poll tick (see `should_cancel`, polled every
    // CANCEL_POLL_INTERVAL while waiting for the next chunk) publishes it as
    // soon as the window elapses, instead of waiting for a stream event that
    // may never arrive.
    let preview_last_publish: std::cell::Cell<Option<Instant>> = std::cell::Cell::new(None);
    let preview_pending = std::cell::Cell::new(false);
    for attempt in retry.attempt..=retry_policy.max_attempts {
        let model_wait_start = Instant::now();
        // Only the attempt that actually produces the accepted response is
        // retained; a retried attempt's partial reasoning must not merge into
        // the final dump entry.
        let mut reasoning = String::new();
        let mut reasoning_truncated = false;
        let preview_cell = std::cell::RefCell::new(&mut *preview);
        preview_cell.borrow_mut().begin(round);
        preview_pending.set(false);
        let mut json = JsonPublicTextStream::default();
        let mut xml = XmlPublicTextStream::default();
        let mut finish = NativeFinishSummaryStream::default();
        let mut preview_error = false;
        // The request assembled for the UI may now be stale, including on
        // the first attempt. Preserve any protocol fallback edits but take
        // the live supplement set again at each model-client dispatch.
        if !effective_request.supplement_image_groups.is_empty() {
            effective_request
                .supplement_image_groups
                .retain(|(delta, _)| live(delta));
        }
        if ui.is_cancel_requested() {
            return Err("cancelled_by_user".to_string());
        }
        // Host changes may also arrive during ordinary prompt assembly, or
        // after the retry boundary while preparing the selected endpoint.
        if retry_routes.adopt(
            ui,
            config,
            failover,
            RetryRouteTrigger::BeforeDispatch,
            session,
        ) {
            return Ok(RetryOutcome::RouteChanged {
                waited: total_model_wait.saturating_add(total_retry_wait),
            });
        }
        if retry_routes.refresh_current(ui, config, failover, session, &mut retry) {
            retry.attempt = attempt;
            retry_routes.resume = Some(retry);
            return Ok(RetryOutcome::Rebuild {
                waited: total_model_wait.saturating_add(total_retry_wait),
            });
        }
        let shared_ui = std::cell::RefCell::new(&mut *ui);
        // Probes and prompt rebuilds do not spend a manual pick. The local
        // output-limit override shares the Host's one-shot marker too.
        let dispatch = attempt_config.unwrap_or(config);
        dispatch.interaction.mark_preference_attempted();
        let result = model_client.stream_checked(
            dispatch,
            &effective_request,
            effective_request
                .supplement_image_groups
                .iter()
                .any(|(delta, _)| grants.contains_key(delta.as_str()))
                .then_some(&live as &dyn Fn(&str) -> bool),
            audit_file,
            &mut || {
                // The transport polls this predicate while it waits for the
                // response or the next body chunk. A withheld preview whose
                // coalescing window has elapsed is flushed here so a quiet
                // stream never leaves the last frame invisible forever.
                if preview_pending.get() {
                    let preview_interval = if preview_cell
                        .try_borrow()
                        .is_ok_and(|preview| preview.thinking_active())
                    {
                        Duration::from_millis(50)
                    } else {
                        Duration::from_millis(100)
                    };
                    let due = preview_last_publish
                        .get()
                        .is_none_or(|last| last.elapsed() >= preview_interval);
                    if due {
                        if let (Ok(mut preview), Ok(mut ui)) =
                            (preview_cell.try_borrow_mut(), shared_ui.try_borrow_mut())
                        {
                            preview_last_publish.set(Some(Instant::now()));
                            preview_pending.set(false);
                            preview.publish(&mut **ui, session, turn_id);
                        }
                    }
                }
                shared_ui.borrow_mut().is_cancel_requested()
            },
            &mut |event| {
                if preview_error {
                    return;
                }
                if let Some(text) = crate::model_stream::reasoning_delta(event) {
                    append_debug_reasoning(&mut reasoning, text, &mut reasoning_truncated);
                }
                let mut preview_guard = preview_cell.borrow_mut();
                let preview: &mut TurnResponsePreview = &mut preview_guard;
                let mut changed = preview.observe_stream_event(event);
                let mut append_error = false;
                let mut emit = |target, text: &str| match preview.append(target, text) {
                    Ok(value) => changed |= value,
                    Err(_) => append_error = true,
                };
                let content = crate::model_stream::public_text_delta(event).unwrap_or("");
                let parsed = if effective_request.is_native() {
                    emit(PublicTextTarget::Response, content);
                    // Optimistic finish: stream the task_finished summary out
                    // of the tool-call argument deltas while they arrive, so a
                    // single long Q&A answer renders progressively instead of
                    // appearing only after the whole transport completes. The
                    // authoritative outcome still settles or retracts it later.
                    finish.push_event(event, &mut |text| {
                        emit(PublicTextTarget::FinishSummary, text);
                    });
                    Ok(())
                } else if config.response_protocol
                    == crate::response_protocol::ResponseProtocolKind::Json
                {
                    json.push(content, &mut |text| emit(PublicTextTarget::Response, text))
                } else {
                    xml.push_typed(content, &mut emit)
                };
                if parsed.is_err() || append_error {
                    preview_error = true;
                    preview.retract();
                    changed = true;
                }
                if changed {
                    // Thinking text is a tiny, bounded strip and is cheap to
                    // paint; publish it at ~20fps so it reads as continuous.
                    // Answer previews keep the 100ms coalescing window because
                    // each one re-runs the markdown pipeline.
                    let preview_interval = if preview.thinking_active() {
                        Duration::from_millis(50)
                    } else {
                        Duration::from_millis(100)
                    };
                    let due = preview_last_publish
                        .get()
                        .is_none_or(|last| last.elapsed() >= preview_interval);
                    // Retraction / parse-failure states must not be swallowed
                    // by the coalescing window: nothing else republishes them.
                    if due || preview_error || preview.finish_pending() {
                        preview_last_publish.set(Some(Instant::now()));
                        preview_pending.set(false);
                        preview.publish(&mut **shared_ui.borrow_mut(), session, turn_id);
                    } else {
                        // The next stream event may be the last one for a
                        // while; remember the withheld frame for the poll tick.
                        preview_pending.set(true);
                    }
                }
            },
        );
        if let Err(error) = &result {
            let error = error.as_str();
            let mut preview = preview_cell.borrow_mut();
            let preview: &mut TurnResponsePreview = &mut preview;
            if error.starts_with("invalid_model_stream_") || error == "model_stream_event_too_large"
            {
                preview.retract();
            } else {
                preview.interrupt(if error == "cancelled_by_user" {
                    "cancelled"
                } else if [
                    "model_network_error:",
                    "model_timeout:",
                    "model_proxy_error:",
                    "model_dns_error:",
                    "model_tls_error:",
                    "model_connect_error:",
                    "model_body_error:",
                ]
                .iter()
                .any(|prefix| error.starts_with(prefix))
                {
                    "network_error"
                } else {
                    "model_error"
                });
            }
            preview.publish(ui, session, turn_id);
            preview_pending.set(false);
            preview_last_publish.set(Some(Instant::now()));
        }
        let model_wait = model_wait_start.elapsed();
        total_model_wait = total_model_wait.saturating_add(model_wait);
        match result {
            Ok(response) => {
                *consecutive_failures = 0;
                ui.on_model_request_completed(round, model_wait, preview.ttft());
                if let Some(profiler) = profiler.as_deref_mut() {
                    profiler.record_model_wait(&response.model_name, &response.usage, model_wait);
                }
                return Ok(RetryOutcome::Response(ModelCallOutcome {
                    response,
                    model_wait: total_model_wait,
                    retry_wait: total_retry_wait,
                    parallel_tool_control_omitted: retry.parallel_tool_control_omitted,
                    reasoning_input_rejected: retry.reasoning_input_rejected,
                    reasoning,
                    reasoning_truncated,
                }));
            }
            Err(err) => {
                if ui.is_cancel_requested() {
                    return Err("cancelled_by_user".to_string());
                }
                let rate_limited = is_model_rate_limited_error(&err);
                publish_turn_projection(ui, turn_projection.set_model_rate_limited(rate_limited));
                retry.rate_limited = rate_limited;
                if !retry.parallel_tool_control_omitted
                    && effective_request.is_native()
                    && effective_request.send_parallel_tool_calls
                    && config.interaction.parallel_tool_calls == crate::ParallelToolCalls::Auto
                    && crate::retry_policy::is_explicit_parallel_tool_control_unsupported(&err)
                {
                    // Retry the same formal round once with only the optional
                    // provider control field omitted. Native tools remain on.
                    retry.parallel_tool_control_omitted = true;
                    retry.apply_downgrades(&mut effective_request);
                    continue;
                }
                if !retry.reasoning_input_rejected
                    && effective_request.is_native()
                    && crate::retry_policy::is_reasoning_content_input_rejected(&err)
                {
                    // Retry the same formal round once without the provider
                    // specific reasoning continuation: the catalog predicted
                    // reasoning_content support, but the provider rejects the
                    // field at runtime. Strip it for the immediate retry; the
                    // downgrade is latched on the core below so later requests
                    // are built without it from the start.
                    retry.reasoning_input_rejected = true;
                    retry.apply_downgrades(&mut effective_request);
                    continue;
                }
                if let Some(profiler) = profiler.as_deref_mut() {
                    profiler.record_model_wait(&config.model, &UsageStats::zero(), model_wait);
                }
                // Try the new route even on the final strike. Do not disturb a
                // healthy in-flight request, or make an ineligible edit wake it.
                let retryable = is_retryable_model_system_error(&err);
                let unavailable = is_endpoint_unavailable_error(&err);
                let trigger = if rate_limited {
                    RetryRouteTrigger::Quota(&err)
                } else {
                    RetryRouteTrigger::Transient(&err)
                };
                if (rate_limited || retryable || unavailable)
                    && retry_routes.adopt(ui, config, failover, trigger, session)
                {
                    return Ok(RetryOutcome::RouteChanged {
                        waited: total_model_wait.saturating_add(total_retry_wait),
                    });
                }
                // An edit may land on the final strike. Refresh before deciding
                // whether a standby still exists. If the last one disappeared,
                // keep the ordinary delay and resume the same attempt budget.
                let final_strike = retryable
                    && consecutive_failures.saturating_add(1)
                        >= model_failover_failure_threshold(&err);
                // Even a former tail can have a newly committed standby.
                let rebuild = (unavailable || (!failover.is_empty() && final_strike))
                    && retry_routes.refresh_current(ui, config, failover, session, &mut retry);
                let failover_available = !failover.is_empty();
                let mut adopt_route = |ui: &mut dyn TurnUi| {
                    retry_routes.adopt(ui, config, failover, trigger, session)
                };
                if failover_available && unavailable {
                    // A missing key or a rejected credential cannot recover by
                    // waiting: hand the raw error to the caller so the ordered
                    // failover chain takes over immediately instead of burning
                    // threshold strikes on the same endpoint.
                    return Err(err);
                }
                if failover_available && retryable {
                    // Threshold failover: rate-limit errors switch after a few
                    // consecutive strikes (hour-scale quota windows); other
                    // retryable system errors after a longer run. Between
                    // strikes the endpoint waits only the short strike cadence,
                    // and a single-endpoint chain keeps the full retry policy.
                    *consecutive_failures = consecutive_failures.saturating_add(1);
                    let threshold = model_failover_failure_threshold(&err);
                    if *consecutive_failures >= threshold {
                        // Hand the raw error to the caller so the ordered
                        // endpoint failover chain can take over.
                        return Err(err);
                    }
                    let strike_delay = model_failover_strike_delay(&err);
                    ui.on_model_retry(*consecutive_failures, threshold, strike_delay, &err);
                    let _ = append_audit_event(
                        audit_file,
                        &model_retry_audit_event(
                            session,
                            turn_id,
                            *consecutive_failures,
                            threshold,
                            strike_delay,
                            &err,
                        ),
                    );
                    let (waited, adopted) = wait_retry_delay(ui, strike_delay, &mut adopt_route);
                    total_retry_wait = total_retry_wait.saturating_add(waited);
                    if adopted {
                        return Ok(RetryOutcome::RouteChanged {
                            waited: total_model_wait.saturating_add(total_retry_wait),
                        });
                    }
                    if ui.is_cancel_requested() {
                        return Err("cancelled_by_user".to_string());
                    }
                    continue;
                }
                let Some(decision) =
                    model_retry_decision(&err, attempt, retry_policy, ui.is_cancel_requested())
                else {
                    return Err(err);
                };
                ui.on_model_retry(
                    decision.retry_attempt,
                    decision.max_attempts,
                    decision.delay,
                    &err,
                );
                let _ = append_audit_event(
                    audit_file,
                    &model_retry_audit_event(
                        session,
                        turn_id,
                        decision.retry_attempt,
                        decision.max_attempts,
                        decision.delay,
                        &err,
                    ),
                );
                let (waited, adopted) = wait_retry_delay(ui, decision.delay, &mut adopt_route);
                total_retry_wait = total_retry_wait.saturating_add(waited);
                if adopted {
                    return Ok(RetryOutcome::RouteChanged {
                        waited: total_model_wait.saturating_add(total_retry_wait),
                    });
                }
                if ui.is_cancel_requested() {
                    return Err("cancelled_by_user".to_string());
                }
                if rebuild {
                    retry.attempt = attempt + 1;
                    retry_routes.resume = Some(retry);
                    return Ok(RetryOutcome::Rebuild {
                        waited: total_model_wait.saturating_add(total_retry_wait),
                    });
                }
            }
        }
    }
    Err("model_network_error: retry loop exhausted".to_string())
}

#[cfg(not(test))]
fn model_system_retry_policy() -> ModelSystemRetryPolicy {
    ModelSystemRetryPolicy::default()
}

#[cfg(test)]
fn model_system_retry_policy() -> ModelSystemRetryPolicy {
    ModelSystemRetryPolicy {
        delay: Duration::ZERO,
        ..ModelSystemRetryPolicy::default()
    }
}

fn wait_retry_delay(
    ui: &mut dyn TurnUi,
    delay: Duration,
    mut adopt_route: impl FnMut(&mut dyn TurnUi) -> bool,
) -> (Duration, bool) {
    let start = Instant::now();
    loop {
        if ui.is_cancel_requested() {
            return (start.elapsed().min(delay), false);
        }
        if adopt_route(ui) {
            return (start.elapsed().min(delay), true);
        }
        let remaining = delay.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return (delay, false);
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}

pub fn cancelled_turn_result() -> (
    String,
    UsageStats,
    Option<UsageStats>,
    Option<String>,
    Option<TurnStopReason>,
) {
    let (text, stopped, _) = cancelled_turn_parts(&UsageStats::zero(), None);
    let stopped = stopped.expect("cancelled turn must stop");
    (
        text,
        stopped.stats,
        stopped.latest_usage,
        stopped.repair_issue,
        Some(stopped.stop_reason),
    )
}

#[allow(clippy::type_complexity)]
fn cancelled_turn_parts(
    stats: &UsageStats,
    latest_usage: Option<UsageStats>,
) -> (
    String,
    Option<StoppedTurn>,
    Option<(UsageStats, Option<UsageStats>, Option<String>, String)>,
) {
    turn_stop_parts(TurnStopSummary::cancelled_by_user_with_stats(
        stats.clone(),
        latest_usage,
    ))
}

#[allow(clippy::type_complexity)]
fn turn_stop_parts(
    stop: TurnStopSummary,
) -> (
    String,
    Option<StoppedTurn>,
    Option<(UsageStats, Option<UsageStats>, Option<String>, String)>,
) {
    (String::new(), Some(stop.into_stopped_turn()), None)
}

/// Projects the real wire-level change against the previous request of this
/// turn (H0 for the first request) and injects the model-facing trailer only
/// when the request is a real increase above H0.
fn apply_reasoning_change_trailer(
    config: &ModelServiceConfig,
    request: &mut crate::ModelInteractionRequest,
    previous: Option<&str>,
) -> Option<crate::model_requirements::ReasoningUpgrade> {
    let upgrade = crate::model_requirements::reasoning_change(
        config,
        previous,
        request.critical_reasoning,
        request.reasoning_adjust,
    );
    if upgrade.is_some()
        && crate::model_requirements::is_above_daily(
            config,
            &crate::model_requirements::resolve_reasoning(
                config,
                request.critical_reasoning,
                request.reasoning_adjust,
            ),
        )
    {
        request.rendered_prompt = crate::prompt_render::apply_reasoning_intensity_upgrade_trailer(
            &request.rendered_prompt,
            request.resolved_mode,
        );
    }
    upgrade
}

fn epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[cfg(test)]
#[path = "../tests/unit/session_runtime_tests.rs"]
mod tests;

#[cfg(test)]
mod external_reply_bridge_tests {
    //! The per-turn ActionRuntime bridge must forward the external reply hook
    //! to the TurnUi; a missing forwarding shows up only end to end as
    //! `host_unavailable` from the tool.
    use super::*;
    use crate::host::{external_reply_topic_event, CoreTopicEvent, ExternalReplyReceipt, TurnUi};
    use std::cell::RefCell;

    #[derive(Default)]
    struct RecordingUi {
        topics: RefCell<Vec<CoreTopicEvent>>,
    }

    impl TurnUi for RecordingUi {
        fn request_external_reply(
            &mut self,
            event: &CoreTopicEvent,
        ) -> Option<ExternalReplyReceipt> {
            self.topics.borrow_mut().push(event.clone());
            Some(ExternalReplyReceipt {
                accepted: true,
                closed: false,
                status: "recorded".to_string(),
            })
        }
    }

    #[test]
    fn turn_action_runtime_forwards_external_reply_to_the_ui() {
        let mut ui = RecordingUi::default();
        let mut bridge = TurnActionRuntime::new(&mut ui);
        let event = external_reply_topic_event("session_bridge", "req_bridge", "x", false);
        let receipt = bridge
            .request_external_reply(&event)
            .expect("forwarded receipt");
        assert!(receipt.accepted && !receipt.closed && receipt.status == "recorded");
        let topics = ui.topics.borrow();
        assert_eq!(topics.len(), 1);
        assert_eq!(topics[0].payload["request_id"], "req_bridge");
        assert_eq!(topics[0].payload["final"], false);
    }

    #[test]
    fn turn_action_runtime_reports_no_host_when_the_ui_has_none() {
        struct NoHost;
        impl TurnUi for NoHost {}
        let mut ui = NoHost;
        let mut bridge = TurnActionRuntime::new(&mut ui);
        let event = external_reply_topic_event("session_bridge", "req_bridge", "x", true);
        assert!(bridge.request_external_reply(&event).is_none());
    }

    #[test]
    fn turn_action_runtime_forwards_choice_without_waiting_for_a_pick() {
        #[derive(Default)]
        struct ChoiceUi {
            topics: RefCell<Vec<CoreTopicEvent>>,
        }
        impl TurnUi for ChoiceUi {
            fn post_choice(&mut self, event: &CoreTopicEvent) -> bool {
                self.topics.borrow_mut().push(event.clone());
                true
            }
        }
        let event = crate::host::choice_topic_event("s", "c1", "Q?", &["a".into(), "b".into()], -1);
        let mut ui = ChoiceUi::default();
        assert!(TurnActionRuntime::new(&mut ui).post_choice(&event));
        let topics = ui.topics.borrow();
        assert_eq!(topics.len(), 1);
        assert_eq!(topics[0].payload["choice_id"], "c1");

        struct NoHost;
        impl TurnUi for NoHost {}
        let mut ui = NoHost;
        assert!(!TurnActionRuntime::new(&mut ui).post_choice(&event));
    }
}
