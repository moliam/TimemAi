//! Recovery for rejected compactions. A rejected model request never supplies
//! a summary, a discard set or an attachment decision to emergency recovery.
use super::*;

// One initial call plus three corrections, independent of the turn round budget.
pub(super) const MAX_COMPACTION_ATTEMPTS: u32 = 4;
const MAX_EMERGENCY_DELTAS: usize = 5;
const MAX_REF_SAMPLES: usize = 12;

impl AgentCore {
    pub(super) fn hard_over_budget(&self) -> bool {
        self.last_observed_prompt_tokens >= self.max_llm_input_tokens
            || self.dynamic_context_estimated_tokens() >= self.max_llm_input_tokens
    }

    pub(super) fn invalid_compaction_refs<'a>(
        &self,
        compacts: &'a [ParsedContextCompress],
    ) -> Option<(&'a ParsedContextCompress, Vec<String>)> {
        // In a multi-checkpoint inline response the next call sees only the
        // preceding keep set, not everything live at the start of the batch.
        for (index, compact) in compacts.iter().enumerate() {
            let mut missing = self.missing_prompt_refs(&compact.delta_ids, &compact.slice_ids);
            if index > 0 {
                let retained = &compacts[index - 1].keep_delta_ids;
                missing.extend(
                    compact
                        .delta_ids
                        .iter()
                        .filter(|id| !retained.contains(id))
                        .cloned(),
                );
                missing.sort();
                missing.dedup();
            }
            if !missing.is_empty() {
                return Some((compact, missing));
            }
        }
        None
    }

    pub(super) fn abandon_compaction_requirement(&mut self) {
        self.forced_compaction_refusals = 0;
        self.context_compress_required = false;
        self.threshold_compaction_reasoning_required = false;
        self.manual_compact_trailer_pending = false;
        self.pending_compact_request_notice = None;
        self.post_compaction_verification = None;
        self.threshold_compaction_followup_state = ThresholdCompactionFollowupState::Exhausted;
    }

    pub(super) fn reject_compaction_refs(
        &mut self,
        compact: &ParsedContextCompress,
        missing: &[String],
        response: &LlmResponse,
        parsed: &ParsedEnvelope,
        runtime: &mut dyn ActionRuntime,
    ) -> CoreStep {
        self.invalid_compact_attempts = self.invalid_compact_attempts.saturating_add(1);
        let exhausted = self.invalid_compact_attempts >= MAX_COMPACTION_ATTEMPTS;
        if self.invalid_compact_attempts > MAX_COMPACTION_ATTEMPTS
            || (exhausted && self.hard_over_budget())
        {
            return self.compaction_exhausted("invalid_prompt_refs", &response.usage, runtime);
        }
        let advice = if exhausted {
            self.abandon_compaction_requirement();
            "Retry limit reached. Stop retrying this compression and continue the task."
        } else {
            "Retry with keep/offload limited to live pd_* ids on the delta markers."
        };
        // Do not echo an arbitrary model-sized id list into privileged input.
        // Ordinary ids fit verbatim; the count discloses any omitted entries.
        let samples: Vec<_> = missing
            .iter()
            .take(MAX_REF_SAMPLES)
            .map(|id| {
                if id.len() <= 48 && !id.contains(char::is_control) {
                    id.as_str()
                } else {
                    "[invalid id]"
                }
            })
            .collect();
        let native_ids: HashSet<_> = self
            .native_exchanges
            .iter()
            .map(|e| e.delta_id.as_str())
            .collect();
        let refs = self
            .deltas
            .iter()
            .rev()
            .map(|delta| delta.delta_id.as_str())
            .filter(|id| native_ids.contains(id) && is_history_id(id))
            .take(MAX_REF_SAMPLES)
            .collect::<Vec<_>>()
            .join(", ");
        let outcome = ActionOutcome::failed(format!(
            "The compression was rejected (invalid_prompt_refs); no changes applied. {advice} \
             See missing_ids. Text ids are on their own markers. Recent native owners only:\ncurrent_live_delta_refs: {refs}"
        ))
        .with_runtime_metadata("error_type", "InvalidPromptRefs")
        .with_runtime_metadata("missing_ids", json!(samples))
        .with_runtime_metadata("missing_count", json!(missing.len()));
        let result = self.format_context_compress_outcome(compact, &outcome, runtime);
        self.hide_prompt_slices_by_type("compaction_rejection");
        // Keep ordinary inline evidence, but don't replay a potentially huge
        // failed checkpoint (or its reasoning) into an already crowded window.
        let mut slices =
            if self.resolved_tool_call_mode != ToolCallMode::Native && parsed.continue_work {
                self.assistant_response_slices(&response.content, Some(parsed), None)
            } else {
                self.take_reasoning_slice().into_iter().collect()
            };
        let replay_tokens = slices
            .iter()
            .map(|(_, text)| estimate_action_output_tokens(text))
            .fold(0u32, u32::saturating_add);
        let projected = self
            .current_prompt_token_baseline()
            .saturating_add(PROMPT_DELTA_RENDER_OVERHEAD_TOKENS)
            .saturating_add(estimate_action_output_tokens(&result))
            .saturating_add(replay_tokens);
        if projected > self.action_output_safety_limit() {
            slices.clear();
        }
        slices.push(("compaction_rejection".into(), result));
        self.submit_running_job_updates_for_session(&self.current_session_id(), runtime);
        self.append_delta_with_action_output_budget(slices);
        self.append_in_turn_shrink_review_if_needed();
        self.compaction_continuation()
    }

    pub(super) fn compaction_continuation(&mut self) -> CoreStep {
        if self.remaining_rounds() == 0 {
            return CoreStep::RoundLimitReached {
                max_rounds: self.round_budget,
            };
        }
        CoreStep::NeedModel {
            prompt: self.render_request_prompt(),
            rounds_remaining: self.remaining_rounds(),
        }
    }

    fn stop_compaction(&mut self, issue: &str, usage: &UsageStats) -> CoreStep {
        self.abandon_compaction_requirement();
        self.pending_model_reasoning = None;
        CoreStep::Final(Box::new(TurnFinal {
            final_answer: String::new(),
            toolgen_retrospect: String::new(),
            stats: self.current_stats.clone(),
            profile_label: self.profile.label(),
            repair_issue: Some(issue.into()),
            stop_summary: Some(TurnStopSummary::protocol_repair_failed(
                issue,
                issue,
                false,
                self.current_stats.clone(),
                Some(usage.clone()),
            )),
        }))
    }

    pub(super) fn compaction_exhausted(
        &mut self,
        issue: &str,
        usage: &UsageStats,
        runtime: &mut dyn ActionRuntime,
    ) -> CoreStep {
        if self.emergency_trimmed || !self.hard_over_budget() || self.pending_approval.is_some() {
            return self.stop_compaction(issue, usage);
        }
        let discarded_delta_ids = self.emergency_candidates();
        if discarded_delta_ids.is_empty() || runtime.should_cancel() {
            return self.stop_compaction(issue, usage);
        }
        self.emergency_trimmed = true;
        self.abandon_compaction_requirement();
        self.pending_model_reasoning = None;
        let observed = self.last_observed_prompt_tokens;
        let before = self.dynamic_context_token_estimate();
        self.apply_prompt_shrink(&discarded_delta_ids, &[]);
        let after = self.dynamic_context_token_estimate();
        let report = host::CoreContextCompressTopic {
            estimated_before_tokens: before.total_tokens(),
            estimated_after_tokens: after.total_tokens(),
            estimated_text_before_tokens: before.text_tokens,
            estimated_text_after_tokens: after.text_tokens,
            estimated_native_before_tokens: before.native_tokens,
            estimated_native_after_tokens: after.native_tokens,
            discarded_delta_ids,
            offloaded_delta_ids: Vec::new(),
            scratch_id: None,
        };
        runtime.on_core_topic_events(&[host::emergency_trim_topic_event(
            self.current_session_id(),
            &report,
        )]);
        self.hide_prompt_slices_by_type("compaction_rejection");
        self.submit_running_job_updates_for_session(&self.current_session_id(), runtime);
        self.submit_prompt_component(
            PromptComponentRole::system(),
            "runtime_note",
            "Compression failed. Older tool history was released to free space without a checkpoint. \
             Do not repeat the failed call. Continue the task and recheck missing evidence as needed.",
            "turn_runtime",
        );
        self.guard_pending_action_output_budget();
        self.flush_pending_prompt_components();
        // apply_prompt_shrink invalidates the old observation. Don't assume a
        // tiny deletion fixed a provider-reported overflow: credit only the
        // net estimated savings after the recovery notice and pending inputs.
        let remaining = self.dynamic_context_estimated_tokens();
        let saved = before.total_tokens().saturating_sub(remaining);
        if remaining >= self.max_llm_input_tokens
            || observed.saturating_sub(saved) >= self.max_llm_input_tokens
        {
            return self.stop_compaction("context_compress_still_over_budget", usage);
        }
        self.compaction_continuation()
    }

    fn emergency_candidates(&self) -> Vec<String> {
        // Never split a native assistant/tool exchange or a mixed delta. An
        // unknown component kind is protected, including hidden components.
        let mut native = HashMap::new();
        for exchange in &self.native_exchanges {
            let complete = !exchange.calls.is_empty()
                && exchange.calls.len() == exchange.results.len()
                && exchange
                    .calls
                    .iter()
                    .zip(&exchange.results)
                    .all(|(call, result)| {
                        !call.id.is_empty()
                            && call.id == result.call_id
                            && call.name == result.name
                            && !matches!(call.name.as_str(), "task_finished" | "context_compress")
                    });
            let tokens = native
                .entry(exchange.delta_id.as_str())
                .or_insert(Some(0u32));
            *tokens = tokens
                .filter(|_| complete)
                .map(|sum| sum.saturating_add(estimate_native_exchange_tokens(exchange)));
        }
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        for delta in &self.deltas {
            let id = delta.delta_id.as_str();
            // Removal is by id: an ambiguous imported snapshot could otherwise
            // delete a protected namesake or exceed the five-delta cap.
            if !seen.insert(id) {
                return Vec::new();
            }
            if !is_history_id(id)
                || self.turn_input_delta_id.as_deref() == Some(id)
                || self
                    .pending_native_exchange
                    .as_ref()
                    .is_some_and(|pending| pending.0 == id)
                || !delta.hidden_slice_ids.is_empty()
            {
                continue;
            }
            let Some(mut tokens) = native.get(id).copied().unwrap_or(Some(0)) else {
                continue;
            };
            let mut tool_history = tokens > 0;
            for slice in &delta.slices {
                match slice.prompt_type.as_str() {
                    "result_of_llm_action" => tool_history = true,
                    "llm_response"
                    | "llm_response_raw_xml"
                    | "llm_free_talk"
                    | "model_reasoning" => (),
                    _ => {
                        tool_history = false;
                        break;
                    }
                }
                tokens = tokens.saturating_add(estimate_prompt_tokens(&slice.text));
            }
            if tool_history && tokens > 0 {
                candidates.push((delta.time_ms, tokens, id));
            }
        }
        // Both sorts are stable: same timestamp -> timeline order, same size
        // -> oldest first. Never backfill from the recent half, even if huge.
        candidates.sort_by_key(|&(time, _, _)| time);
        candidates.truncate(candidates.len() / 2);
        candidates.sort_by_key(|&(_, tokens, _)| std::cmp::Reverse(tokens));
        candidates
            .into_iter()
            .take(MAX_EMERGENCY_DELTAS)
            .map(|(_, _, id)| id.to_owned())
            .collect()
    }
}

fn is_history_id(id: &str) -> bool {
    id.strip_prefix("pd_")
        .is_some_and(|n| !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit()))
}
