//! Host-authoritative whole-history model telemetry for Session Insights.
//!
//! Snapshot transport intentionally slims historical turn events to a bounded
//! window. Aggregating the dashboard from those events therefore samples only
//! the tail of a long session. This module folds the complete retained
//! `worker_activity` stream into an O(1) aggregate plus a fixed 15-sample pulse,
//! restored by streaming raw history and updated from live worker events.

use super::{ChatHistoryRecord, SessionStore, Value};
use agent_core::UsageStats;
use serde::{Serialize, Serializer};
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::time::Duration;

pub(super) const MODEL_PULSE_LIMIT: usize = 15;
/// Pending request timings are bounded independently of session lifetime. A
/// worker normally completes one round before starting the next; retaining a
/// small first-match cache keeps duplicate/out-of-order replays stable.
const MAX_PENDING_MODEL_TIMINGS: usize = 512;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct WebModelTelemetryPulse {
    pub tokens_per_second: Vec<f64>,
    pub ttft_seconds: Vec<f64>,
    pub cache_hit_percent: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct WebModelTelemetry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_mean_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_std_dev_seconds: Option<f64>,
    pub samples: u64,
    pub pulse: WebModelTelemetryPulse,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ModelTimingKey {
    turn_id: String,
    context_id: String,
    worker_id: String,
    round: u64,
}

impl ModelTimingKey {
    fn new(turn_id: &str, context_id: &str, worker_id: &str, round: u64) -> Self {
        Self {
            turn_id: turn_id.to_string(),
            context_id: context_id.to_string(),
            worker_id: worker_id.to_string(),
            round,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ModelTiming {
    latency_ms: Option<f64>,
    ttft_ms: Option<f64>,
}

#[derive(Debug, Clone)]
struct ModelPulseSample {
    created_at_ms: u128,
    sequence: u64,
    tokens_per_second: Option<f64>,
    ttft_seconds: Option<f64>,
    cache_hit_percent: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct SessionModelTelemetryState {
    completion_tokens: f64,
    model_latency_ms: f64,
    ttft_samples: u64,
    ttft_mean_seconds: f64,
    ttft_m2: f64,
    pulse: Vec<ModelPulseSample>,
    pulse_sequence: u64,
    pending_timings: HashMap<ModelTimingKey, ModelTiming>,
    pending_order: VecDeque<ModelTimingKey>,
}

impl Serialize for SessionModelTelemetryState {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.projection().serialize(serializer)
    }
}

impl SessionModelTelemetryState {
    pub(super) fn projection(&self) -> WebModelTelemetry {
        let mut tokens_per_second = Vec::new();
        let mut ttft_seconds = Vec::new();
        let mut cache_hit_percent = Vec::new();
        for sample in &self.pulse {
            if let Some(value) = sample.tokens_per_second {
                tokens_per_second.push(value);
            }
            if let Some(value) = sample.ttft_seconds {
                ttft_seconds.push(value);
            }
            if let Some(value) = sample.cache_hit_percent {
                cache_hit_percent.push(value);
            }
        }
        WebModelTelemetry {
            // `then_some` would divide by `model_latency_ms` even when it is
            // zero; keep the lazy form so the rate is only computed for a
            // real sample.
            #[allow(clippy::unnecessary_lazy_evaluations)]
            tokens_per_second: (self.model_latency_ms > 0.0)
                .then(|| self.completion_tokens * 1000.0 / self.model_latency_ms),
            ttft_mean_seconds: (self.ttft_samples > 0).then_some(self.ttft_mean_seconds),
            ttft_std_dev_seconds: (self.ttft_samples > 0)
                .then(|| (self.ttft_m2 / self.ttft_samples as f64).max(0.0).sqrt()),
            samples: self.ttft_samples,
            pulse: WebModelTelemetryPulse {
                tokens_per_second,
                ttft_seconds,
                cache_hit_percent,
            },
        }
    }

    /// Clears the observation window for the explicit dashboard reset. Pending
    /// request timings stay paired so a response crossing the reset boundary
    /// still matches its completion, matching history replay semantics.
    pub(super) fn clear_observations(&mut self) {
        self.completion_tokens = 0.0;
        self.model_latency_ms = 0.0;
        self.ttft_samples = 0;
        self.ttft_mean_seconds = 0.0;
        self.ttft_m2 = 0.0;
        self.pulse.clear();
    }

    pub(super) fn observe_model_request_completed(
        &mut self,
        turn_id: &str,
        context_id: &str,
        worker_id: &str,
        round: u32,
        latency: Duration,
        ttft: Option<Duration>,
    ) {
        self.record_completed(
            ModelTimingKey::new(turn_id, context_id, worker_id, u64::from(round)),
            Some(latency.as_millis() as f64),
            ttft.map(|value| value.as_millis() as f64),
        );
    }

    /// Folds one paired `model_response` event. Returns true when the response
    /// was accepted into the observation window, so the caller can publish the
    /// updated Host projection.
    pub(super) fn observe_model_response(
        &mut self,
        turn_id: &str,
        context_id: &str,
        worker_id: &str,
        round: u32,
        created_at_ms: u128,
        reset_at_ms: Option<u128>,
        usage: &UsageStats,
    ) -> bool {
        self.observe_paired_response(
            ModelTimingKey::new(turn_id, context_id, worker_id, u64::from(round)),
            created_at_ms,
            reset_at_ms,
            Some(f64::from(usage.completion_tokens)),
            Some(f64::from(usage.prompt_tokens)),
            Some(f64::from(usage.cached_tokens)),
        )
    }

    fn record_completed(
        &mut self,
        key: ModelTimingKey,
        latency_ms: Option<f64>,
        ttft_ms: Option<f64>,
    ) {
        // Match the client's first-match semantics for duplicated rounds.
        if self.pending_timings.contains_key(&key) {
            return;
        }
        while self.pending_timings.len() >= MAX_PENDING_MODEL_TIMINGS {
            let Some(oldest) = self.pending_order.pop_front() else {
                break;
            };
            if self.pending_timings.remove(&oldest).is_some() {
                break;
            }
        }
        self.pending_order.push_back(key.clone());
        self.pending_timings.insert(
            key,
            ModelTiming {
                latency_ms,
                ttft_ms,
            },
        );
    }

    fn observe_paired_response(
        &mut self,
        key: ModelTimingKey,
        created_at_ms: u128,
        reset_at_ms: Option<u128>,
        output_tokens: Option<f64>,
        prompt_tokens: Option<f64>,
        cached_tokens: Option<f64>,
    ) -> bool {
        if reset_at_ms.is_some_and(|reset| created_at_ms < reset) {
            return false;
        }
        let Some(timing) = self.pending_timings.get(&key).copied() else {
            return false;
        };
        if let (Some(latency_ms), Some(tokens)) = (timing.latency_ms, output_tokens) {
            if latency_ms > 0.0 {
                self.completion_tokens += tokens;
                self.model_latency_ms += latency_ms;
            }
        }
        if let Some(ttft_ms) = timing.ttft_ms {
            let seconds = ttft_ms / 1000.0;
            self.ttft_samples += 1;
            let delta = seconds - self.ttft_mean_seconds;
            self.ttft_mean_seconds += delta / self.ttft_samples as f64;
            self.ttft_m2 += delta * (seconds - self.ttft_mean_seconds);
        }
        let tokens_per_second = match (timing.latency_ms, output_tokens) {
            (Some(latency_ms), Some(tokens)) if latency_ms > 0.0 => {
                Some(tokens * 1000.0 / latency_ms)
            }
            _ => None,
        };
        let cache_hit_percent = match (prompt_tokens, cached_tokens) {
            (Some(prompt), Some(cached)) if prompt > 0.0 => {
                Some(((cached * 100.0) / prompt).clamp(0.0, 100.0))
            }
            _ => None,
        };
        self.pulse_sequence = self.pulse_sequence.saturating_add(1);
        self.retain_pulse_sample(ModelPulseSample {
            created_at_ms,
            sequence: self.pulse_sequence,
            tokens_per_second,
            ttft_seconds: timing.ttft_ms.map(|value| value / 1000.0),
            cache_hit_percent,
        });
        true
    }

    fn retain_pulse_sample(&mut self, sample: ModelPulseSample) {
        let mut insert_at = self.pulse.len();
        while insert_at > 0
            && compare_pulse_samples(&self.pulse[insert_at - 1], &sample) == Ordering::Greater
        {
            insert_at -= 1;
        }
        self.pulse.insert(insert_at, sample);
        if self.pulse.len() > MODEL_PULSE_LIMIT {
            self.pulse.remove(0);
        }
    }
}

fn compare_pulse_samples(left: &ModelPulseSample, right: &ModelPulseSample) -> Ordering {
    left.created_at_ms
        .cmp(&right.created_at_ms)
        .then(left.sequence.cmp(&right.sequence))
}

fn finite_payload_number(payload: &Value, key: &str) -> Option<f64> {
    payload
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// Rebuilds whole-history telemetry from the complete retained raw history.
/// Only worker-activity lines are parsed; the buffer itself is streamed, so a
/// long session never materializes all records in memory.
pub(super) fn restore_session_model_telemetry(
    store: &SessionStore,
    session_id: &str,
    reset_at_ms: Option<u128>,
) -> Result<SessionModelTelemetryState, String> {
    let path = store.history_path_for_session(session_id);
    let mut state = SessionModelTelemetryState::default();
    if !path.exists() {
        return Ok(state);
    }
    let file = File::open(&path).map_err(|_| "chat_history_open_failed".to_string())?;
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|_| "chat_history_read_failed".to_string())?;
        if !line.contains("worker_activity") || !line.contains("\"source\"") {
            continue;
        }
        let Some(record) = agent_core::session_store::parse_chat_history_record_line(&line) else {
            continue;
        };
        let ChatHistoryRecord::Event {
            turn_id,
            created_at_ms,
            extra,
            ..
        } = record
        else {
            continue;
        };
        if extra.get("source").and_then(Value::as_str) != Some("worker_activity") {
            continue;
        }
        let Some(payload) = extra.get("payload") else {
            continue;
        };
        let Some(kind) = payload.get("kind").and_then(Value::as_str) else {
            continue;
        };
        if kind != "model_request_completed" && kind != "model_response" {
            continue;
        }
        let Some(round) = payload.get("round").and_then(Value::as_u64) else {
            continue;
        };
        let context_id = payload
            .get("context_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let worker_id = payload
            .get("worker_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let key = ModelTimingKey::new(&turn_id, context_id, worker_id, round);
        match kind {
            "model_request_completed" => {
                state.record_completed(
                    key,
                    finite_payload_number(payload, "latency_ms"),
                    finite_payload_number(payload, "ttft_ms"),
                );
            }
            "model_response" => {
                let Some(usage) = payload.get("usage") else {
                    continue;
                };
                let Ok(created_at_ms) = u128::try_from(created_at_ms) else {
                    continue;
                };
                state.observe_paired_response(
                    key,
                    created_at_ms,
                    reset_at_ms,
                    finite_payload_number(usage, "completion_tokens"),
                    finite_payload_number(usage, "prompt_tokens"),
                    finite_payload_number(usage, "cached_tokens"),
                );
            }
            _ => {}
        }
    }
    Ok(state)
}
