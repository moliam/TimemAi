use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const ACTION_BUCKET_MS: u64 = 20;
const ACTION_LAST_BUCKET_MS: u64 = 1_000;
const LLM_LATENCY_BOUNDARIES_MS: [u64; 8] =
    [500, 1_000, 3_000, 5_000, 10_000, 15_000, 20_000, 30_000];
const LLM_LATENCY_LABELS: [&str; 9] = [
    "500 ms", "1 s", "3 s", "5 s", "10 s", "15 s", "20 s", "30 s", "30 s+",
];
/// TTFT is the time to first token; its scale is far below the end-to-end
/// request latency, so it uses its own finer histogram boundaries.
const LLM_TTFT_BOUNDARIES_MS: [u64; 7] = [50, 100, 200, 400, 800, 1600, 3200];
const LLM_TTFT_LABELS: [&str; 8] = [
    "50 ms", "100 ms", "200 ms", "400 ms", "800 ms", "1.6 s", "3.2 s", "3.2 s+",
];
/// Endpoint output throughput uses completion tokens over total model request
/// latency, matching the Session Insights telemetry definition.
const LLM_TOKEN_SPEED_BOUNDARIES_TPS: [u64; 7] = [5, 10, 20, 40, 80, 160, 320];
const LLM_TOKEN_SPEED_LABELS: [&str; 8] = [
    "5 t/s", "10 t/s", "20 t/s", "40 t/s", "80 t/s", "160 t/s", "320 t/s", "320+ t/s",
];
/// Newest-first response retention. Fifty entries keep a full debugging
/// session available in one file while still bounding the dump size.
const MAX_LLM_RESPONSE_DUMP_ENTRIES: usize = 50;
const STATISTICS_REFRESH_MS: u64 = 5_000;

/// Refresh script for the debug statistics page. Kept as a standalone
/// template so the hidden-tab pause, unchanged-DOM check, and rescheduling
/// behavior can be unit-tested without rendering a full page.
const STATISTICS_REFRESH_JS: &str = r#"
window.__timemStatsSchedule=()=>{
  clearTimeout(window.__timemStatsRefresh);
  if(document.hidden)return;
  window.__timemStatsRefresh=setTimeout(refresh,__REFRESH_MS__);
};
function currentStatsVersion(){
  const main=document.querySelector('main.shell');
  return main?main.dataset.statsVersion||'':null;
}
async function refresh(){
  if(document.hidden){window.__timemStatsSchedule();return;}
  try{
    const params=new URLSearchParams(location.search);
    params.delete('path');params.delete('download');
    const probe=await fetch('/api/debug/stats-version?'+params.toString(),{cache:'no-store'});
    if(probe.ok){
      const data=await probe.json();
      if(String(data.version)===String(currentStatsVersion())){window.__timemStatsSchedule();return;}
    }
    const res=await fetch(location.href,{cache:'no-store'});
    if(res.ok){
      const doc=new DOMParser().parseFromString(await res.text(),'text/html');
      document.title=doc.title;
      const fresh=doc.querySelector('main.shell');
      const current=document.querySelector('main.shell');
      if(fresh&&current&&fresh.innerHTML!==current.innerHTML){
        current.replaceWith(fresh);
        window.wireStatisticsPage();
      }
    }
  }catch(e){}
  window.__timemStatsSchedule();
}
document.addEventListener('visibilitychange',()=>{
  if(document.hidden){clearTimeout(window.__timemStatsRefresh);}
  else{refresh();}
});
window.__timemStatsSchedule();
"#;

fn statistics_refresh_script() -> String {
    STATISTICS_REFRESH_JS.replace("__REFRESH_MS__", &STATISTICS_REFRESH_MS.to_string())
}
static NEXT_DEBUG_STORE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(crate) struct TemporaryDebugRoot {
    root: PathBuf,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct PersistedEndpoint {
    profile: Option<agent_core::InteractionProfile>,
    requests: u64,
    successes: u64,
    failures: u64,
    action_cpu_ns: Vec<u64>,
    action_cpu_unavailable: u64,
    llm_latency_ms: Vec<u64>,
    llm_ttft_ms: Vec<u64>,
    llm_token_speed_tps: Vec<u64>,
    length_finish_response_bytes: Vec<u64>,
    tools_per_response: Vec<u64>,
    repairs: BTreeMap<String, u64>,
    runtime_root_repair_help: u64,
    prompt_tokens: u64,
    cached_tokens: u64,
    cache_created_tokens: u64,
    completion_tokens: u64,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct PersistedSession {
    request_sequence: u64,
    response_sequence: u64,
    started_at_ms: u64,
    updated_at_ms: u64,
    reasoning_requests: u64,
    endpoints: Vec<(EndpointKey, PersistedEndpoint)>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct PersistedStore {
    sessions: BTreeMap<String, PersistedSession>,
}

#[derive(Debug)]
pub(crate) struct DebugStore {
    root: std::sync::Arc<TemporaryDebugRoot>,
    sessions: Mutex<BTreeMap<String, SessionDebug>>,
    file_render_lock: Mutex<()>,
    persistence_path: Option<std::path::PathBuf>,
    /// Bumped every time the statistics page file is re-rendered, so the
    /// page's refresh probe can skip the full-document fetch when nothing
    /// changed. Never persisted: a process restart starts at 1.
    stats_version: std::sync::atomic::AtomicU64,
}

#[derive(Debug)]
struct LlmResponseDumpEntry {
    sequence: u64,
    request_sequence: Option<u64>,
    worker_id: String,
    round: u32,
    received_at_ms: u128,
    content: String,
    reasoning: String,
    reasoning_truncated: bool,
    tool_calls: Vec<agent_core::NativeToolCall>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DebugLlmResponse<'a> {
    pub(crate) usage: &'a agent_core::UsageStats,
    pub(crate) content: &'a str,
    pub(crate) reasoning: &'a str,
    pub(crate) reasoning_truncated: bool,
    pub(crate) tool_calls: &'a [agent_core::NativeToolCall],
    pub(crate) truncated: bool,
}

#[derive(Debug)]
struct LlmRequestDumpEntry {
    sequence: u64,
    worker_id: String,
    round: u32,
    interaction_request: Option<agent_core::ModelInteractionRequest>,
    api_payload: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
struct EndpointKey {
    model: String,
    gateway: String,
    tool_call_mode: String,
}

impl EndpointKey {
    fn from_profile(profile: &agent_core::InteractionProfile) -> Self {
        Self {
            model: profile.model.clone(),
            gateway: profile.gateway.clone(),
            tool_call_mode: profile.resolved_mode.label().to_string(),
        }
    }

    fn pending() -> Self {
        Self {
            model: "unresolved".to_string(),
            gateway: "unresolved".to_string(),
            tool_call_mode: "pending".to_string(),
        }
    }
}

#[derive(Debug, Default)]
struct EndpointDebug {
    profile: Option<agent_core::InteractionProfile>,
    requests: u64,
    successes: u64,
    failures: u64,
    action_cpu_ns: VecDeque<u64>,
    action_cpu_unavailable: u64,
    llm_latency_ms: VecDeque<u64>,
    llm_ttft_ms: VecDeque<u64>,
    llm_token_speed_tps: VecDeque<u64>,
    length_finish_response_bytes: VecDeque<u64>,
    tools_per_response: [u64; 11],
    repairs: BTreeMap<String, u64>,
    runtime_root_repair_help: u64,
    prompt_tokens: u64,
    cached_tokens: u64,
    cache_created_tokens: u64,
    completion_tokens: u64,
}

#[derive(Debug)]
struct PendingLlmTiming {
    endpoint_key: EndpointKey,
    round: u32,
    latency_ms: u64,
}

const MAX_METRIC_SAMPLES: usize = 2_000;
const MAX_RESPONSE_REASONING_FLAGS: usize = 200;

#[derive(Debug, Default)]
struct SessionDebug {
    request_sequence: u64,
    response_sequence: u64,
    reasoning_requests: u64,
    last_request_reasoning_by_worker: BTreeMap<String, bool>,
    /// Bounded ring of per-response reasoning flags (newest first), decoupled
    /// from the heavy response dump so prompt markers survive longer histories.
    recent_response_reasoning: VecDeque<bool>,
    latest_request: Option<LlmRequestDumpEntry>,
    responses: VecDeque<LlmResponseDumpEntry>,
    started_at_ms: u128,
    updated_at_ms: u128,
    active_endpoint_by_worker: BTreeMap<String, EndpointKey>,
    in_flight_by_worker: BTreeMap<String, EndpointKey>,
    pending_llm_timing_by_worker: BTreeMap<String, PendingLlmTiming>,
    latest_request_sequence_by_worker: BTreeMap<String, u64>,
    endpoints: BTreeMap<EndpointKey, EndpointDebug>,
}

impl TemporaryDebugRoot {
    pub(crate) fn create() -> Result<Self, String> {
        #[cfg(unix)]
        let temporary_root = PathBuf::from("/tmp");
        #[cfg(not(unix))]
        let temporary_root = std::env::temp_dir();

        Self::create_in(&temporary_root, !cfg!(test))
    }

    fn create_in(temporary_root: &Path, reap_stale: bool) -> Result<Self, String> {
        if reap_stale {
            cleanup_stale_debug_roots(temporary_root)?;
        }
        let store_id = NEXT_DEBUG_STORE_ID.fetch_add(1, Ordering::Relaxed);
        let root = temporary_root.join(format!("timem-debug-{}-{store_id}", std::process::id()));
        if root.exists() {
            fs::remove_dir_all(&root)
                .map_err(|error| format!("debug_root_cleanup_failed:{error}"))?;
        }
        create_private_dir(&root)?;
        Ok(Self { root })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.root
    }

    pub(crate) fn cleanup(&self) -> Result<(), String> {
        match fs::remove_dir_all(&self.root) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("debug_root_remove_failed:{error}")),
        }
    }
}

impl Drop for TemporaryDebugRoot {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup() {
            eprintln!("[timem_debug_cleanup_error] {error}");
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PromptRecordMetrics {
    pub(crate) request_sequence: u64,
    pub(crate) state_ms: f64,
    pub(crate) prompt_render_write_ms: f64,
    pub(crate) statistics_render_write_ms: f64,
    pub(crate) total_ms: f64,
}

impl DebugStore {
    #[cfg(test)]
    pub(crate) fn create() -> Result<Self, String> {
        Ok(Self::with_root(std::sync::Arc::new(
            TemporaryDebugRoot::create()?,
        )))
    }

    #[cfg(test)]
    pub(crate) fn with_root(root: std::sync::Arc<TemporaryDebugRoot>) -> Self {
        Self::with_root_and_persistence(root, None)
    }

    pub(crate) fn with_root_and_persistence(
        root: std::sync::Arc<TemporaryDebugRoot>,
        persistence_path: Option<std::path::PathBuf>,
    ) -> Self {
        let mut store = Self {
            root,
            sessions: Mutex::new(BTreeMap::new()),
            file_render_lock: Mutex::new(()),
            persistence_path: None,
            stats_version: std::sync::atomic::AtomicU64::new(1),
        };
        if let Some(path) = persistence_path.as_ref() {
            store.load_persisted(path);
        }
        store.persistence_path = persistence_path;
        store
    }

    fn load_persisted(&mut self, path: &std::path::Path) {
        let Ok(text) = fs::read_to_string(path) else {
            return;
        };
        let Ok(persisted) = serde_json::from_str::<PersistedStore>(&text) else {
            eprintln!("[timem_debug_statistics] persisted statistics unreadable, starting fresh");
            return;
        };
        if let Ok(mut sessions) = self.sessions.lock() {
            *sessions = persisted
                .sessions
                .into_iter()
                .map(|(id, session)| {
                    (
                        id,
                        SessionDebug {
                            request_sequence: session.request_sequence,
                            response_sequence: session.response_sequence,
                            started_at_ms: session.started_at_ms as u128,
                            updated_at_ms: session.updated_at_ms as u128,
                            reasoning_requests: session.reasoning_requests,
                            endpoints: session
                                .endpoints
                                .into_iter()
                                .map(|(key, endpoint)| {
                                    let mut tools = [0u64; 11];
                                    for (index, value) in
                                        endpoint.tools_per_response.iter().enumerate().take(11)
                                    {
                                        tools[index] = *value;
                                    }
                                    (
                                        key,
                                        EndpointDebug {
                                            profile: endpoint.profile,
                                            requests: endpoint.requests,
                                            successes: endpoint.successes,
                                            failures: endpoint.failures,
                                            action_cpu_ns: endpoint.action_cpu_ns.into(),
                                            action_cpu_unavailable: endpoint.action_cpu_unavailable,
                                            llm_latency_ms: endpoint.llm_latency_ms.into(),
                                            llm_ttft_ms: endpoint.llm_ttft_ms.into(),
                                            llm_token_speed_tps: endpoint
                                                .llm_token_speed_tps
                                                .into(),
                                            length_finish_response_bytes: endpoint
                                                .length_finish_response_bytes
                                                .into(),
                                            tools_per_response: tools,
                                            repairs: endpoint.repairs,
                                            runtime_root_repair_help: endpoint
                                                .runtime_root_repair_help,
                                            prompt_tokens: endpoint.prompt_tokens,
                                            cached_tokens: endpoint.cached_tokens,
                                            cache_created_tokens: endpoint.cache_created_tokens,
                                            completion_tokens: endpoint.completion_tokens,
                                        },
                                    )
                                })
                                .collect(),
                            ..SessionDebug::default()
                        },
                    )
                })
                .collect();
        }
    }

    fn save_persisted(&self) {
        let Some(path) = self.persistence_path.as_ref() else {
            return;
        };
        let Ok(sessions) = self.sessions.lock() else {
            return;
        };
        let persisted = PersistedStore {
            sessions: sessions
                .iter()
                .map(|(id, stats)| {
                    (
                        id.clone(),
                        PersistedSession {
                            request_sequence: stats.request_sequence,
                            response_sequence: stats.response_sequence,
                            started_at_ms: stats.started_at_ms.min(u64::MAX as u128) as u64,
                            updated_at_ms: stats.updated_at_ms.min(u64::MAX as u128) as u64,
                            reasoning_requests: stats.reasoning_requests,
                            endpoints: stats
                                .endpoints
                                .iter()
                                .map(|(key, endpoint)| {
                                    (
                                        key.clone(),
                                        PersistedEndpoint {
                                            profile: endpoint.profile.clone(),
                                            requests: endpoint.requests,
                                            successes: endpoint.successes,
                                            failures: endpoint.failures,
                                            action_cpu_ns: endpoint
                                                .action_cpu_ns
                                                .iter()
                                                .copied()
                                                .collect(),
                                            action_cpu_unavailable: endpoint.action_cpu_unavailable,
                                            llm_latency_ms: endpoint
                                                .llm_latency_ms
                                                .iter()
                                                .copied()
                                                .collect(),
                                            llm_ttft_ms: endpoint
                                                .llm_ttft_ms
                                                .iter()
                                                .copied()
                                                .collect(),
                                            llm_token_speed_tps: endpoint
                                                .llm_token_speed_tps
                                                .iter()
                                                .copied()
                                                .collect(),
                                            length_finish_response_bytes: endpoint
                                                .length_finish_response_bytes
                                                .iter()
                                                .copied()
                                                .collect(),
                                            tools_per_response: endpoint
                                                .tools_per_response
                                                .to_vec(),
                                            repairs: endpoint.repairs.clone(),
                                            runtime_root_repair_help: endpoint
                                                .runtime_root_repair_help,
                                            prompt_tokens: endpoint.prompt_tokens,
                                            cached_tokens: endpoint.cached_tokens,
                                            cache_created_tokens: endpoint.cache_created_tokens,
                                            completion_tokens: endpoint.completion_tokens,
                                        },
                                    )
                                })
                                .collect(),
                        },
                    )
                })
                .collect(),
        };
        drop(sessions);
        let Ok(text) = serde_json::to_string(&persisted) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = atomic_private_write(path, text.as_bytes());
    }

    /// Current revision of the rendered statistics page. The page's refresh
    /// probe compares this against the version embedded in its
    /// `data-stats-version` attribute and skips the full-document fetch when
    /// both agree. Never persisted: a process restart starts at 1.
    pub(crate) fn stats_version(&self) -> u64 {
        self.stats_version
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Clears cumulative statistics for one session (reset button).
    pub(crate) fn reset_statistics(&self, session_id: &str) -> Result<(), String> {
        {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let now = now_ms();
            if let Some(stats) = sessions.get_mut(session_id) {
                *stats = SessionDebug {
                    started_at_ms: now,
                    updated_at_ms: now,
                    ..SessionDebug::default()
                };
            }
        }
        self.save_persisted();
        self.render_statistics(session_id)?;
        self.render_llm_prompts(session_id)?;
        self.render_llm_responses(session_id)
    }

    #[cfg(test)]
    fn create_in(temporary_root: &Path, reap_stale: bool) -> Result<Self, String> {
        Ok(Self::with_root(std::sync::Arc::new(
            TemporaryDebugRoot::create_in(temporary_root, reap_stale)?,
        )))
    }

    pub(crate) fn root(&self) -> &Path {
        self.root.path()
    }

    pub(crate) fn cleanup(&self) -> Result<(), String> {
        self.root.cleanup()
    }

    pub(crate) fn session_dir(&self, session_id: &str) -> Result<PathBuf, String> {
        let component = safe_session_component(session_id)?;
        let dir = self.root.path().join(component);
        create_private_dir(&dir)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| "debug_store_poisoned".to_string())?;
        let now = now_ms();
        let inserted = match sessions.entry(session_id.to_string()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(SessionDebug {
                    started_at_ms: now,
                    updated_at_ms: now,
                    ..SessionDebug::default()
                });
                true
            }
            std::collections::btree_map::Entry::Occupied(_) => false,
        };
        drop(sessions);
        if inserted {
            self.render_statistics(session_id)?;
            self.render_llm_prompts(session_id)?;
            self.render_llm_responses(session_id)?;
        }
        Ok(dir)
    }

    pub(crate) fn record_prompt(
        &self,
        session_id: &str,
        worker_id: &str,
        round: u32,
        _prompt: &str,
        interaction_request: Option<&agent_core::ModelInteractionRequest>,
        api_payload: Option<&serde_json::Value>,
    ) -> Result<PromptRecordMetrics, String> {
        let started = std::time::Instant::now();
        self.session_dir(session_id)?;
        let state_started = std::time::Instant::now();
        let request_sequence = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get_mut(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            if let Some(previous) = stats.in_flight_by_worker.remove(worker_id) {
                let endpoint = stats.endpoints.entry(previous).or_default();
                endpoint.failures = endpoint.failures.saturating_add(1);
            }
            stats.pending_llm_timing_by_worker.remove(worker_id);
            let endpoint_key = stats
                .active_endpoint_by_worker
                .get(worker_id)
                .cloned()
                .unwrap_or_else(EndpointKey::pending);
            let endpoint = stats.endpoints.entry(endpoint_key.clone()).or_default();
            endpoint.requests = endpoint.requests.saturating_add(1);
            stats
                .in_flight_by_worker
                .insert(worker_id.to_string(), endpoint_key);
            stats.request_sequence = stats.request_sequence.saturating_add(1);
            let generated_at_ms = now_ms();
            stats
                .latest_request_sequence_by_worker
                .insert(worker_id.to_string(), stats.request_sequence);
            let reasoning_request = interaction_request
                .map(|interaction| interaction.critical_reasoning)
                .unwrap_or(false);
            if reasoning_request {
                stats.reasoning_requests = stats.reasoning_requests.saturating_add(1);
            }
            stats
                .last_request_reasoning_by_worker
                .insert(worker_id.to_string(), reasoning_request);
            stats.latest_request = Some(LlmRequestDumpEntry {
                sequence: stats.request_sequence,
                worker_id: worker_id.to_string(),
                round,
                interaction_request: interaction_request.cloned(),
                api_payload: api_payload.cloned(),
            });
            stats.updated_at_ms = generated_at_ms;
            stats.request_sequence
        };
        let state_ms = state_started.elapsed().as_secs_f64() * 1000.0;
        let prompt_render_started = std::time::Instant::now();
        self.render_llm_prompts(session_id)?;
        let prompt_render_write_ms = prompt_render_started.elapsed().as_secs_f64() * 1000.0;
        let statistics_started = std::time::Instant::now();
        self.render_statistics(session_id)?;
        Ok(PromptRecordMetrics {
            request_sequence,
            state_ms,
            prompt_render_write_ms,
            statistics_render_write_ms: statistics_started.elapsed().as_secs_f64() * 1000.0,
            total_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    pub(crate) fn record_llm_response(
        &self,
        session_id: &str,
        worker_id: &str,
        round: u32,
        response: DebugLlmResponse<'_>,
    ) -> Result<(), String> {
        let DebugLlmResponse {
            usage,
            content,
            reasoning,
            reasoning_truncated,
            tool_calls,
            truncated,
        } = response;
        self.session_dir(session_id)?;
        {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get_mut(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            stats.response_sequence = stats.response_sequence.saturating_add(1);
            let received_at_ms = now_ms();
            let request_sequence = stats
                .latest_request_sequence_by_worker
                .get(worker_id)
                .copied();
            let used_reasoning = stats
                .last_request_reasoning_by_worker
                .remove(worker_id)
                .unwrap_or(false);
            stats.recent_response_reasoning.push_front(used_reasoning);
            stats
                .recent_response_reasoning
                .truncate(MAX_RESPONSE_REASONING_FLAGS);
            stats.responses.push_front(LlmResponseDumpEntry {
                sequence: stats.response_sequence,
                request_sequence,
                worker_id: worker_id.to_string(),
                round,
                received_at_ms,
                content: content.to_string(),
                reasoning: reasoning.to_string(),
                reasoning_truncated,
                tool_calls: tool_calls.to_vec(),
            });
            stats.responses.truncate(MAX_LLM_RESPONSE_DUMP_ENTRIES);
            // ModelRequestCompleted arrives before ModelResponse. Pair them by
            // worker and round so stale timing cannot be attributed to another
            // response.
            let pending_timing = stats.pending_llm_timing_by_worker.remove(worker_id);
            let endpoint_key = pending_timing
                .as_ref()
                .filter(|timing| timing.round == round)
                .map(|timing| timing.endpoint_key.clone())
                .or_else(|| stats.active_endpoint_by_worker.get(worker_id).cloned())
                .unwrap_or_else(EndpointKey::pending);
            let endpoint = stats.endpoints.entry(endpoint_key).or_default();
            endpoint.prompt_tokens = endpoint
                .prompt_tokens
                .saturating_add(u64::from(usage.prompt_tokens));
            endpoint.cached_tokens = endpoint
                .cached_tokens
                .saturating_add(u64::from(usage.cached_tokens));
            endpoint.cache_created_tokens = endpoint
                .cache_created_tokens
                .saturating_add(u64::from(usage.cache_created_tokens));
            endpoint.completion_tokens = endpoint
                .completion_tokens
                .saturating_add(u64::from(usage.completion_tokens));
            if let Some(timing) = pending_timing.filter(|timing| {
                timing.round == round && timing.latency_ms > 0 && usage.completion_tokens > 0
            }) {
                // Keep the Session Insights definition: completion tokens over
                // total model request latency.
                let tokens_per_second =
                    u64::from(usage.completion_tokens).saturating_mul(1_000) / timing.latency_ms;
                endpoint.llm_token_speed_tps.push_back(tokens_per_second);
                endpoint.llm_token_speed_tps.truncate(MAX_METRIC_SAMPLES);
            }
            if truncated {
                endpoint
                    .length_finish_response_bytes
                    .push_back(u64::try_from(content.len()).unwrap_or(u64::MAX));
                endpoint
                    .length_finish_response_bytes
                    .truncate(MAX_METRIC_SAMPLES);
            }
            stats.updated_at_ms = received_at_ms;
        }
        self.render_llm_responses(session_id)?;
        self.render_llm_prompts(session_id)?;
        self.render_statistics(session_id)
    }

    pub(crate) fn record_llm_latency(
        &self,
        session_id: &str,
        worker_id: &str,
        round: u32,
        latency: Duration,
        ttft: Option<Duration>,
    ) -> Result<(), String> {
        self.update(session_id, |stats| {
            if let Some(endpoint_key) = take_in_flight_endpoint(stats, worker_id) {
                let latency_ms = latency.as_millis().min(u64::MAX as u128) as u64;
                let ttft_ms = ttft.map(|value| value.as_millis().min(u64::MAX as u128) as u64);
                let endpoint = stats.endpoints.entry(endpoint_key.clone()).or_default();
                endpoint.successes = endpoint.successes.saturating_add(1);
                endpoint.llm_latency_ms.push_back(latency_ms);
                endpoint.llm_latency_ms.truncate(MAX_METRIC_SAMPLES);
                if let Some(ttft_ms) = ttft_ms {
                    endpoint.llm_ttft_ms.push_back(ttft_ms);
                    endpoint.llm_ttft_ms.truncate(MAX_METRIC_SAMPLES);
                }
                stats.pending_llm_timing_by_worker.insert(
                    worker_id.to_string(),
                    PendingLlmTiming {
                        endpoint_key,
                        round,
                        latency_ms,
                    },
                );
            }
        })
    }

    pub(crate) fn record_model_failure(
        &self,
        session_id: &str,
        worker_id: &str,
    ) -> Result<(), String> {
        self.update(session_id, |stats| {
            if let Some(endpoint_key) = take_in_flight_endpoint(stats, worker_id) {
                let endpoint = stats.endpoints.entry(endpoint_key).or_default();
                endpoint.failures = endpoint.failures.saturating_add(1);
            }
            stats.pending_llm_timing_by_worker.remove(worker_id);
        })
    }

    pub(crate) fn record_tools_per_response(
        &self,
        session_id: &str,
        worker_id: &str,
        count: usize,
    ) -> Result<(), String> {
        self.update(session_id, |stats| {
            let endpoint = endpoint_for_worker(stats, worker_id);
            endpoint.tools_per_response[count.min(10)] =
                endpoint.tools_per_response[count.min(10)].saturating_add(1);
        })
    }

    pub(crate) fn record_interaction_profile(
        &self,
        session_id: &str,
        worker_id: &str,
        profile: &agent_core::InteractionProfile,
    ) -> Result<(), String> {
        self.update(session_id, |stats| {
            let key = EndpointKey::from_profile(profile);
            stats
                .active_endpoint_by_worker
                .insert(worker_id.to_string(), key.clone());
            stats.endpoints.entry(key).or_default().profile = Some(profile.clone());
        })
    }

    pub(crate) fn record_runtime_root_repair_help(
        &self,
        session_id: &str,
        worker_id: &str,
    ) -> Result<(), String> {
        self.update(session_id, |stats| {
            let endpoint = endpoint_for_worker(stats, worker_id);
            endpoint.runtime_root_repair_help = endpoint.runtime_root_repair_help.saturating_add(1);
        })
    }

    pub(crate) fn record_repair(
        &self,
        session_id: &str,
        worker_id: &str,
        issue: &str,
    ) -> Result<(), String> {
        let category = normalize_repair_category(issue);
        self.update(session_id, |stats| {
            let count = endpoint_for_worker(stats, worker_id)
                .repairs
                .entry(category)
                .or_default();
            *count = count.saturating_add(1);
        })
    }

    pub(crate) fn record_action_cpu(
        &self,
        session_id: &str,
        worker_id: &str,
        cpu_time: Option<Duration>,
    ) -> Result<(), String> {
        self.update(session_id, |stats| match cpu_time {
            Some(duration) => {
                let endpoint = endpoint_for_worker(stats, worker_id);
                endpoint
                    .action_cpu_ns
                    .push_back(duration.as_nanos().min(u64::MAX as u128) as u64);
                endpoint.action_cpu_ns.truncate(MAX_METRIC_SAMPLES);
            }
            None => {
                let endpoint = endpoint_for_worker(stats, worker_id);
                endpoint.action_cpu_unavailable = endpoint.action_cpu_unavailable.saturating_add(1);
            }
        })
    }

    fn update(
        &self,
        session_id: &str,
        update: impl FnOnce(&mut SessionDebug),
    ) -> Result<(), String> {
        self.session_dir(session_id)?;
        {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get_mut(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            update(stats);
            stats.updated_at_ms = now_ms();
        }
        self.render_statistics(session_id)
    }

    fn render_statistics(&self, session_id: &str) -> Result<(), String> {
        let _render_guard = self
            .file_render_lock
            .lock()
            .map_err(|_| "debug_file_render_lock_poisoned".to_string())?;
        let dir = self.root.path().join(safe_session_component(session_id)?);
        // Every re-render is a new version: the page's refresh probe compares
        // this value against the one embedded in the served document, so a
        // quiet page never re-fetches the full document.
        let stats_version = self
            .stats_version
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let body = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            render_statistics_html(session_id, stats, stats_version)
        };
        atomic_private_write(&dir.join("statistics.html"), body.as_bytes())?;
        self.save_persisted();
        Ok(())
    }

    fn render_llm_prompts(&self, session_id: &str) -> Result<(), String> {
        let _render_guard = self
            .file_render_lock
            .lock()
            .map_err(|_| "debug_file_render_lock_poisoned".to_string())?;
        let dir = self.root.path().join(safe_session_component(session_id)?);
        let (prompt_body, tool_schema_body) = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            (
                render_llm_prompt_html(
                    session_id,
                    stats.latest_request.as_ref(),
                    &stats.recent_response_reasoning,
                ),
                render_tool_schema_dump(session_id, stats.latest_request.as_ref()),
            )
        };
        atomic_private_write(&dir.join("llm_prompt.html"), prompt_body.as_bytes())?;
        atomic_private_write(&dir.join("tool_schema.dump"), tool_schema_body.as_bytes())
    }

    fn render_llm_responses(&self, session_id: &str) -> Result<(), String> {
        let _render_guard = self
            .file_render_lock
            .lock()
            .map_err(|_| "debug_file_render_lock_poisoned".to_string())?;
        let dir = self.root.path().join(safe_session_component(session_id)?);
        let body = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| "debug_store_poisoned".to_string())?;
            let stats = sessions
                .get(session_id)
                .ok_or_else(|| "debug_session_not_found".to_string())?;
            render_llm_response_dump(session_id, &stats.responses)
        };
        atomic_private_write(&dir.join("llm_response.dump"), body.as_bytes())
    }
}

fn endpoint_for_worker<'a>(stats: &'a mut SessionDebug, worker_id: &str) -> &'a mut EndpointDebug {
    let key = stats
        .active_endpoint_by_worker
        .get(worker_id)
        .cloned()
        .unwrap_or_else(EndpointKey::pending);
    stats.endpoints.entry(key).or_default()
}

fn take_in_flight_endpoint(stats: &mut SessionDebug, worker_id: &str) -> Option<EndpointKey> {
    stats.in_flight_by_worker.remove(worker_id)
}

fn render_llm_prompt_html(
    _session_id: &str,
    request: Option<&LlmRequestDumpEntry>,
    recent_response_reasoning: &VecDeque<bool>,
) -> String {
    let mut out = String::new();
    out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    out.push_str("<title>LLM Prompt Payload</title><style>");
    out.push_str(PROMPT_DUMP_CSS);
    out.push_str(".thinking-tag{border:1px solid #b48ead;background:rgba(180,142,173,.12);padding:.1rem .4rem;margin-left:.4rem;font-weight:700;color:#b48ead;font-size:.8em}</style></head><body><main class=\"shell\"><h1>LLM Prompt Payload</h1><div class=\"timeline\">");
    if let Some(payload) = request.and_then(|request| request.api_payload.as_ref()) {
        // The newest assistant message in the payload corresponds to the newest
        // retained response dump; older reasoning flags map onto earlier
        // assistant messages in reverse order.
        let entries = api_payload_message_entries(payload);
        let assistant_count = entries
            .iter()
            .filter(|entry| {
                let role = payload_entry_role(entry);
                role == "assistant" || role == "message"
            })
            .count();
        let mut assistant_offset = 0usize;
        for (index, entry) in entries.iter().enumerate() {
            let role = payload_entry_role(entry);
            let used_reasoning = if role == "assistant" || role == "message" {
                let reverse_index = assistant_count - 1 - assistant_offset;
                assistant_offset += 1;
                recent_response_reasoning
                    .get(reverse_index)
                    .copied()
                    .unwrap_or(false)
            } else {
                false
            };
            let entry = slim_prompt_payload_entry(entry);
            out.push_str(
                "<article class=\"message\"><div class=\"message-head\"><span class=\"ordinal\">",
            );
            out.push_str(&(index + 1).to_string());
            out.push_str("</span><strong>");
            html_text(&mut out, &payload_entry_role(&entry));
            if used_reasoning {
                out.push_str(" <span class=\"thinking-tag\">USED THINKING HERE</span>");
            }
            out.push_str("</strong></div><pre>");
            let json = serde_json::to_string_pretty(&entry)
                .unwrap_or_else(|error| format!("{{\"dump_error\":{error:?}}}"));
            html_text(&mut out, &json);
            out.push_str("</pre></article>");
        }
    }
    out.push_str("</div></main></body></html>");
    out
}

fn api_payload_message_entries(payload: &serde_json::Value) -> Vec<serde_json::Value> {
    let mut entries = Vec::new();
    if let Some(system) = payload.get("system") {
        entries.push(serde_json::json!({"role": "system", "content": system}));
    }
    if let Some(instructions) = payload.get("instructions") {
        entries.push(serde_json::json!({
            "role": "system",
            "content": instructions
        }));
    }
    if let Some(messages) = payload
        .get("messages")
        .and_then(serde_json::Value::as_array)
    {
        entries.extend(messages.iter().cloned());
    } else if let Some(input) = payload.get("input") {
        match input {
            serde_json::Value::Array(items) => entries.extend(items.iter().cloned()),
            serde_json::Value::String(text) => {
                entries.push(serde_json::json!({"role": "user", "content": text}));
            }
            _ => entries.push(input.clone()),
        }
    }
    entries
}

fn slim_prompt_payload_entry(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(slim_prompt_payload_entry).collect())
        }
        serde_json::Value::Object(object) => {
            const IMPORTANT_FIELDS: &[&str] = &[
                "role",
                "type",
                "content",
                "text",
                "id",
                "name",
                "input",
                "tool_use_id",
                "tool_call_id",
                "tool_calls",
                "function",
                "arguments",
                "call_id",
                "output",
                "is_error",
            ];
            let mut slim = serde_json::Map::new();
            for field in IMPORTANT_FIELDS {
                if let Some(field_value) = object.get(*field) {
                    slim.insert((*field).to_string(), slim_prompt_payload_entry(field_value));
                }
            }
            serde_json::Value::Object(slim)
        }
        _ => value.clone(),
    }
}

fn payload_entry_role(entry: &serde_json::Value) -> String {
    entry
        .get("role")
        .and_then(serde_json::Value::as_str)
        .or_else(|| entry.get("type").and_then(serde_json::Value::as_str))
        .unwrap_or("item")
        .to_string()
}

fn render_tool_schema_dump(session_id: &str, request: Option<&LlmRequestDumpEntry>) -> String {
    let mut out = String::new();
    out.push_str("TIMEM TOOL SCHEMA DUMP\n");
    out.push_str(&format!("session_id: {session_id}\n"));
    out.push_str("scope: latest_request_only\n");
    let Some(request) = request else {
        out.push_str("\n(no model requests recorded)\n");
        return out;
    };
    out.push('\n');
    out.push_str("============================================================\n");
    out.push_str(&format!("request_sequence: {}\n", request.sequence));
    out.push_str(&format!("worker_id: {}\n", request.worker_id));
    out.push_str(&format!("round: {}\n", request.round));
    let Some(interaction) = request
        .interaction_request
        .as_ref()
        .filter(|interaction| interaction.is_native())
    else {
        out.push_str("tool_call_mode: inline\n");
        out.push_str("\n(no native API tools field for the latest request)\n");
        return out;
    };
    let static_tool_count = interaction.static_tool_count.min(interaction.tools.len());
    out.push_str("tool_call_mode: native\n");
    out.push_str(&format!(
        "tool_definitions: {}\nstatic_builtin_tool_definitions: {}\ndynamic_tool_definitions: {}\n",
        interaction.tools.len(),
        static_tool_count,
        interaction.tools.len().saturating_sub(static_tool_count),
    ));
    out.push_str("-------------------------- TOOLS ---------------------------\n");
    let tools = interaction
        .tools
        .iter()
        .map(|tool| {
            serde_json::json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": tool.input_schema,
            })
        })
        .collect::<Vec<_>>();
    out.push_str(
        &serde_json::to_string_pretty(&tools)
            .unwrap_or_else(|error| format!("{{\"dump_error\":{error:?}}}")),
    );
    out.push('\n');
    out.push_str("====================== END TOOL SCHEMA =====================\n");
    out
}

fn render_llm_response_dump(
    session_id: &str,
    responses: &VecDeque<LlmResponseDumpEntry>,
) -> String {
    let mut out = String::new();
    out.push_str("TIMEM LLM RESPONSE DUMP\n");
    out.push_str(&format!("session_id: {session_id}\n"));
    out.push_str(&format!("retained_responses: {}\n", responses.len()));
    out.push_str("order: newest_to_oldest\n");
    if responses.is_empty() {
        out.push_str("\n(no model responses recorded)\n");
        return out;
    }
    for response in responses {
        out.push('\n');
        out.push_str("============================================================\n");
        out.push_str(&format!("response_sequence: {}\n", response.sequence));
        out.push_str(&format!(
            "request_sequence: {}\n",
            response
                .request_sequence
                .map_or_else(|| "unknown".to_string(), |value| value.to_string())
        ));
        out.push_str(&format!("worker_id: {}\n", response.worker_id));
        out.push_str(&format!("round: {}\n", response.round));
        out.push_str(&format!(
            "received_at: {}\n",
            format_timestamp_ms(response.received_at_ms)
        ));
        out.push_str(&format!("content_bytes: {}\n", response.content.len()));
        out.push_str(&format!("thinking_bytes: {}\n", response.reasoning.len()));
        out.push_str(&format!(
            "thinking_chars: {}\n",
            response.reasoning.chars().count()
        ));
        out.push_str(&format!(
            "thinking_truncated: {}\n",
            response.reasoning_truncated
        ));
        out.push_str(&format!("tool_call_count: {}\n", response.tool_calls.len()));
        out.push_str("------------------------------------------------------------\n");
        out.push_str("----------------- THINKING (reasoning_content) --------------\n");
        if response.reasoning.is_empty() {
            out.push_str("(empty or unavailable)\n");
        } else {
            out.push_str(&response.reasoning);
            if !response.reasoning.ends_with('\n') {
                out.push('\n');
            }
            if response.reasoning_truncated {
                out.push_str("(reasoning capture truncated)\n");
            }
        }
        out.push_str("-------------------- END THINKING --------------------------\n");
        out.push_str("------------------- ASSISTANT CONTENT ----------------------\n");
        if response.content.is_empty() {
            out.push_str("(empty assistant text)\n");
        } else {
            out.push_str(&response.content);
            if !response.content.ends_with('\n') {
                out.push('\n');
            }
        }
        out.push_str("----------------- END ASSISTANT CONTENT --------------------\n");
        if !response.tool_calls.is_empty() {
            out.push_str("-------------------- NATIVE TOOL CALLS ---------------------\n");
            out.push_str(
                &serde_json::to_string_pretty(&response.tool_calls)
                    .unwrap_or_else(|error| format!("{{\"dump_error\":{error:?}}}")),
            );
            out.push('\n');
        }
        out.push_str("====================== END RESPONSE ========================\n");
    }
    out
}

fn render_statistics_html(session_id: &str, stats: &SessionDebug, stats_version: u64) -> String {
    let total_requests = stats
        .endpoints
        .values()
        .map(|item| item.requests)
        .sum::<u64>();
    let total_successes = stats
        .endpoints
        .values()
        .map(|item| item.successes)
        .sum::<u64>();
    let total_failures = stats
        .endpoints
        .values()
        .map(|item| item.failures)
        .sum::<u64>();
    let total_repairs = stats
        .endpoints
        .values()
        .flat_map(|item| item.repairs.values())
        .copied()
        .sum::<u64>();
    let mut out = String::new();
    out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    out.push_str("<title>Timem Session Statistics</title><style>");
    out.push_str(STATISTICS_CSS);
    out.push_str(&format!(
        "</style></head><body><main class=\"shell\" data-stats-version=\"{stats_version}\">"
    ));
    out.push_str("<header class=\"page-head\"><div><p class=\"eyebrow\">TIMEM DEBUG TELEMETRY</p><h1>Session Statistics</h1><p class=\"subtitle\">");
    html_text(&mut out, session_id);
    out.push_str(
        "</p></div><div class=\"freshness\"><span class=\"live-dot\"></span>Auto-refresh · ",
    );
    html_text(&mut out, &format_timestamp_ms(stats.updated_at_ms));
    out.push_str(" · <button type=\"button\" id=\"reset-stats\">Reset statistics</button></div></header><section class=\"summary-grid\" aria-label=\"Session overview\">");
    summary_card(
        &mut out,
        "Endpoints",
        stats.endpoints.len().to_string(),
        "distinct model routes",
    );
    summary_card(
        &mut out,
        "Requests",
        total_requests.to_string(),
        "formal model requests",
    );
    summary_card(
        &mut out,
        "Successful",
        total_successes.to_string(),
        "completed API calls",
    );
    summary_card(
        &mut out,
        "Failed",
        total_failures.to_string(),
        "terminal or superseded",
    );
    summary_card(
        &mut out,
        "Repairs",
        total_repairs.to_string(),
        "protocol repair events",
    );
    summary_card(
        &mut out,
        "Reasoning",
        stats.reasoning_requests.to_string(),
        "requests with reasoning effort",
    );
    out.push_str("</section><section class=\"panel overview\"><div class=\"section-head\"><div><p class=\"eyebrow\">OVERVIEW</p><h2>Endpoint matrix</h2></div><div class=\"time-range\">Started ");
    html_text(&mut out, &format_timestamp_ms(stats.started_at_ms));
    out.push_str("</div></div>");
    if stats.endpoints.is_empty() {
        out.push_str("<div class=\"empty-state\">No model endpoint has been negotiated yet. This page refreshes when the first interaction profile arrives.</div>");
    } else {
        out.push_str("<div class=\"table-wrap\"><table><thead><tr><th>Model</th><th>Gateway</th><th>Tool call</th><th>Requests</th><th>Successful</th><th>Failed</th><th>Success rate</th><th>KVC hit rate</th></tr></thead><tbody>");
        for (key, endpoint) in &stats.endpoints {
            out.push_str("<tr><td class=\"strong\">");
            html_text(&mut out, &key.model);
            out.push_str("</td><td class=\"mono gateway\">");
            html_text(&mut out, &key.gateway);
            out.push_str("</td><td>");
            protocol_badge(&mut out, &key.tool_call_mode);
            out.push_str("</td><td>");
            out.push_str(&endpoint.requests.to_string());
            out.push_str("</td><td class=\"success\">");
            out.push_str(&endpoint.successes.to_string());
            out.push_str("</td><td class=\"failure\">");
            out.push_str(&endpoint.failures.to_string());
            out.push_str("</td><td>");
            out.push_str(&success_rate(endpoint.successes, endpoint.requests));
            out.push_str("</td><td>");
            out.push_str(&kvc_hit_rate(
                endpoint.cached_tokens,
                endpoint.prompt_tokens,
            ));
            out.push_str("</td></tr>");
        }
        out.push_str("</tbody></table></div>");
    }
    out.push_str("</section>");
    if !stats.endpoints.is_empty() {
        out.push_str("<nav class=\"tabs\" role=\"tablist\" aria-label=\"Endpoint details\">");
        for (index, (key, _)) in stats.endpoints.iter().enumerate() {
            let endpoint_id = endpoint_dom_id(key);
            out.push_str(&format!("<button type=\"button\" role=\"tab\" data-endpoint-tab=\"{endpoint_id}\" aria-controls=\"{endpoint_id}\" aria-selected=\"{}\">", index == 0));
            html_text(&mut out, &key.model);
            out.push_str(" <span>");
            html_text(&mut out, &key.tool_call_mode);
            out.push_str("</span></button>");
        }
        out.push_str("</nav>");
        for (index, (key, endpoint)) in stats.endpoints.iter().enumerate() {
            render_endpoint_panel(&mut out, key, endpoint, index == 0);
        }
    }
    out.push_str("<footer>Request counts cover logical model-turn requests; retry attempts are folded into their final outcome. Capability-probe traffic is reported in endpoint negotiation details.</footer></main><script>");
    out.push_str(STATISTICS_JS);
    out.push_str(&statistics_refresh_script());
    out.push_str("</script></body></html>");
    out
}

fn render_endpoint_panel(
    out: &mut String,
    key: &EndpointKey,
    endpoint: &EndpointDebug,
    active: bool,
) {
    let endpoint_id = endpoint_dom_id(key);
    out.push_str(&format!(
        "<section id=\"{endpoint_id}\" class=\"endpoint-panel{}\" role=\"tabpanel\">",
        if active { " active" } else { "" }
    ));
    out.push_str("<div class=\"endpoint-title\"><div><p class=\"eyebrow\">ENDPOINT DETAIL</p><h2>");
    html_text(out, &key.model);
    out.push_str("</h2><p class=\"mono\">");
    html_text(out, &key.gateway);
    out.push_str("</p></div>");
    protocol_badge(out, &key.tool_call_mode);
    out.push_str("</div><div class=\"endpoint-kpis\">");
    summary_card(
        out,
        "Requests",
        endpoint.requests.to_string(),
        "model turns",
    );
    summary_card(
        out,
        "Successful",
        endpoint.successes.to_string(),
        "API responses",
    );
    summary_card(
        out,
        "Failed",
        endpoint.failures.to_string(),
        "terminal failures",
    );
    summary_card(
        out,
        "Success rate",
        success_rate(endpoint.successes, endpoint.requests),
        "completed / requested",
    );
    summary_card(
        out,
        "KVC hit rate",
        kvc_hit_rate(endpoint.cached_tokens, endpoint.prompt_tokens),
        "cache read / prompt input",
    );
    out.push_str("</div><div class=\"kvc-strip\">");
    mini_kpi(out, "Prompt input", &format_tokens(endpoint.prompt_tokens));
    mini_kpi(out, "KVC read", &format_tokens(endpoint.cached_tokens));
    mini_kpi(
        out,
        "KVC create",
        &format_tokens(endpoint.cache_created_tokens),
    );
    mini_kpi(out, "Output", &format_tokens(endpoint.completion_tokens));
    out.push_str("</div>");
    let length_finish: Vec<u64> = endpoint
        .length_finish_response_bytes
        .iter()
        .copied()
        .collect();
    render_length_finish_metrics(out, &length_finish);
    if let Some(profile) = endpoint.profile.as_ref() {
        out.push_str("<dl class=\"profile-grid\">");
        profile_item(out, "API protocol", &profile.api_protocol);
        profile_item(out, "Prompt protocol", &profile.active_prompt_protocol);
        profile_item(out, "Requested mode", profile.requested_mode.label());
        profile_item(out, "Resolved mode", profile.resolved_mode.label());
        profile_item(
            out,
            "Probe source",
            &format!("{:?}", profile.source).to_ascii_lowercase(),
        );
        profile_item(
            out,
            "Probe latency",
            &profile
                .probe_latency_ms
                .map(|value| format!("{value} ms"))
                .unwrap_or_else(|| "n/a".to_string()),
        );
        profile_item(
            out,
            "Parallel supported",
            &profile.parallel_supported.to_string(),
        );
        profile_item(
            out,
            "Parallel enabled",
            &profile.parallel_enabled.to_string(),
        );
        profile_item(
            out,
            "Observed probe calls",
            &profile.observed_tool_calls.to_string(),
        );
        profile_item(out, "Negotiation result", &profile.reason);
        out.push_str("</dl>");
    }
    let action_total_ns = endpoint.action_cpu_ns.iter().copied().sum::<u64>();
    let llm_total_ms = endpoint.llm_latency_ms.iter().copied().sum::<u64>();
    let action_ms = endpoint
        .action_cpu_ns
        .iter()
        .map(|value| value / 1_000_000)
        .collect::<Vec<_>>();
    let action_counts = fixed_histogram(&action_ms, ACTION_BUCKET_MS, ACTION_LAST_BUCKET_MS);
    let latency_values: Vec<u64> = endpoint.llm_latency_ms.iter().copied().collect();
    let latency_counts = latency_histogram(&latency_values);
    out.push_str("<div class=\"metric-pair\"><article class=\"panel metric-panel\"><div class=\"section-head compact\"><div><p class=\"eyebrow\">LOCAL EXECUTION</p><h3>Action on-CPU time</h3></div></div><div class=\"mini-kpis\">");
    mini_kpi(out, "Total", &format_duration_ns(action_total_ns));
    mini_kpi(
        out,
        "Mean",
        &format_mean_ns(action_total_ns, endpoint.action_cpu_ns.len()),
    );
    mini_kpi(
        out,
        "Max",
        &endpoint
            .action_cpu_ns
            .iter()
            .copied()
            .max()
            .map(format_duration_ns)
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(
        out,
        "Unavailable",
        &endpoint.action_cpu_unavailable.to_string(),
    );
    out.push_str("</div>");
    render_horizontal_histogram(out, &action_counts, |bucket| {
        if bucket + 1 == action_counts.len() {
            "1s+".to_string()
        } else {
            format!(
                "{}–{} ms",
                bucket as u64 * ACTION_BUCKET_MS,
                (bucket as u64 + 1) * ACTION_BUCKET_MS
            )
        }
    });
    out.push_str("</article><article class=\"panel metric-panel\"><div class=\"section-head compact\"><div><p class=\"eyebrow\">REMOTE SERVICE</p><h3>LLM API latency</h3></div></div><div class=\"mini-kpis\">");
    mini_kpi(out, "Total", &format_duration_ms(llm_total_ms));
    mini_kpi(
        out,
        "Mean",
        &format_mean_ms(llm_total_ms, endpoint.llm_latency_ms.len()),
    );
    mini_kpi(
        out,
        "Max",
        &endpoint
            .llm_latency_ms
            .iter()
            .copied()
            .max()
            .map(format_duration_ms)
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(out, "Samples", &endpoint.llm_latency_ms.len().to_string());
    out.push_str("</div>");
    render_horizontal_histogram(out, &latency_counts, |bucket| {
        LLM_LATENCY_LABELS[bucket].to_string()
    });
    let ttft_values: Vec<u64> = endpoint.llm_ttft_ms.iter().copied().collect();
    let ttft_total_ms: u64 = ttft_values.iter().copied().sum();
    let ttft_counts = ttft_histogram(&ttft_values);
    out.push_str("<div class=\"mini-kpis\">");
    mini_kpi(
        out,
        "TTFT Min",
        &ttft_values
            .iter()
            .copied()
            .min()
            .map(format_duration_ms)
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(
        out,
        "TTFT Mean",
        &format_mean_ms(ttft_total_ms, ttft_values.len()),
    );
    mini_kpi(
        out,
        "TTFT Max",
        &ttft_values
            .iter()
            .copied()
            .max()
            .map(format_duration_ms)
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(out, "TTFT Samples", &ttft_values.len().to_string());
    out.push_str("</div>");
    render_horizontal_histogram(out, &ttft_counts, |bucket| {
        LLM_TTFT_LABELS[bucket].to_string()
    });
    let token_speed_values: Vec<u64> = endpoint.llm_token_speed_tps.iter().copied().collect();
    let token_speed_total: u64 = token_speed_values.iter().copied().sum();
    let token_speed_counts = token_speed_histogram(&token_speed_values);
    out.push_str("<div class=\"mini-kpis\">");
    mini_kpi(
        out,
        "Speed Mean",
        &format_mean_tps(token_speed_total, token_speed_values.len()),
    );
    mini_kpi(
        out,
        "Speed Max",
        &token_speed_values
            .iter()
            .copied()
            .max()
            .map(format_tps)
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(out, "Speed Samples", &token_speed_values.len().to_string());
    mini_kpi(
        out,
        "Output tokens",
        &format_tokens(endpoint.completion_tokens),
    );
    out.push_str("</div>");
    render_horizontal_histogram(out, &token_speed_counts, |bucket| {
        LLM_TOKEN_SPEED_LABELS[bucket].to_string()
    });
    out.push_str(
        "<p class=\"footnote\">Token speed = completion tokens / model request latency.</p>",
    );
    out.push_str("</article></div><div class=\"metric-pair lower\"><article class=\"panel metric-panel\"><div class=\"section-head compact\"><div><p class=\"eyebrow\">PROTOCOL QUALITY</p><h3>Repair error categories</h3></div></div>");
    render_named_bars(out, &endpoint.repairs);
    if endpoint.runtime_root_repair_help > 0 {
        out.push_str("<p class=\"footnote\">Runtime root repair help: ");
        out.push_str(&endpoint.runtime_root_repair_help.to_string());
        out.push_str("</p>");
    }
    out.push_str("</article><article class=\"panel metric-panel\"><div class=\"section-head compact\"><div><p class=\"eyebrow\">TOOL DENSITY</p><h3>Tools per response</h3></div></div>");
    render_horizontal_histogram(out, &endpoint.tools_per_response, |bucket| {
        if bucket == 10 {
            "10+".to_string()
        } else {
            bucket.to_string()
        }
    });
    out.push_str("</article></div></section>");
}

fn render_length_finish_metrics(out: &mut String, response_bytes: &[u64]) {
    let count = response_bytes.len();
    let min = response_bytes.iter().copied().min();
    let max = response_bytes.iter().copied().max();
    let total = response_bytes.iter().copied().map(u128::from).sum::<u128>();
    let average = if count == 0 {
        None
    } else {
        Some(total as f64 / count as f64)
    };

    out.push_str("<article class=\"panel length-finish-panel\"><div class=\"section-head compact\"><div><p class=\"eyebrow\">OUTPUT LIMIT</p><h3>Finish reason: length</h3></div></div><div class=\"mini-kpis\">");
    mini_kpi(out, "Count", &count.to_string());
    mini_kpi(
        out,
        "Min bytes",
        &min.map(|value| value.to_string())
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(
        out,
        "Avg bytes",
        &average
            .map(|value| format!("{value:.1}"))
            .unwrap_or_else(|| "n/a".to_string()),
    );
    mini_kpi(
        out,
        "Max bytes",
        &max.map(|value| value.to_string())
            .unwrap_or_else(|| "n/a".to_string()),
    );
    out.push_str("</div></article>");
}

fn fixed_histogram(values: &[u64], width: u64, last_start: u64) -> Vec<u64> {
    let normal = (last_start / width) as usize;
    let mut counts = vec![0_u64; normal + 1];
    for value in values {
        let index = if *value >= last_start {
            normal
        } else {
            (*value / width) as usize
        };
        counts[index] = counts[index].saturating_add(1);
    }
    counts
}

fn latency_histogram(values: &[u64]) -> Vec<u64> {
    let mut counts = vec![0_u64; LLM_LATENCY_LABELS.len()];
    for value in values {
        let index = LLM_LATENCY_BOUNDARIES_MS.partition_point(|boundary| value > boundary);
        counts[index] = counts[index].saturating_add(1);
    }
    counts
}

fn ttft_histogram(values: &[u64]) -> Vec<u64> {
    let mut counts = vec![0_u64; LLM_TTFT_LABELS.len()];
    for value in values {
        let index = LLM_TTFT_BOUNDARIES_MS.partition_point(|boundary| value > boundary);
        counts[index] = counts[index].saturating_add(1);
    }
    counts
}

fn token_speed_histogram(values: &[u64]) -> Vec<u64> {
    let mut counts = vec![0_u64; LLM_TOKEN_SPEED_LABELS.len()];
    for value in values {
        let index = LLM_TOKEN_SPEED_BOUNDARIES_TPS.partition_point(|boundary| value > boundary);
        counts[index] = counts[index].saturating_add(1);
    }
    counts
}

fn summary_card(out: &mut String, label: &str, value: String, note: &str) {
    out.push_str("<article class=\"summary-card\"><p>");
    html_text(out, label);
    out.push_str("</p><strong>");
    html_text(out, &value);
    out.push_str("</strong><span>");
    html_text(out, note);
    out.push_str("</span></article>");
}

fn mini_kpi(out: &mut String, label: &str, value: &str) {
    out.push_str("<div><span>");
    html_text(out, label);
    out.push_str("</span><strong>");
    html_text(out, value);
    out.push_str("</strong></div>");
}

fn profile_item(out: &mut String, label: &str, value: &str) {
    out.push_str("<div><dt>");
    html_text(out, label);
    out.push_str("</dt><dd>");
    html_text(out, value);
    out.push_str("</dd></div>");
}

fn protocol_badge(out: &mut String, mode: &str) {
    let class = match mode {
        "native" => "native",
        "inline" => "inline",
        _ => "pending",
    };
    out.push_str("<span class=\"badge badge-");
    out.push_str(class);
    out.push_str("\">");
    html_text(out, mode);
    out.push_str("</span>");
}

fn success_rate(successes: u64, requests: u64) -> String {
    if requests == 0 {
        "n/a".to_string()
    } else {
        format!("{:.1}%", successes as f64 * 100.0 / requests as f64)
    }
}

fn kvc_hit_rate(cached_tokens: u64, prompt_tokens: u64) -> String {
    if prompt_tokens == 0 {
        "n/a".to_string()
    } else {
        format!(
            "{:.1}%",
            cached_tokens as f64 * 100.0 / prompt_tokens as f64
        )
    }
}

fn format_tokens(tokens: u64) -> String {
    tokens.to_string()
}

fn format_tps(tokens_per_second: u64) -> String {
    format!("{tokens_per_second} t/s")
}

fn endpoint_dom_id(key: &EndpointKey) -> String {
    // Stable FNV-1a keeps the selected tab attached to the same endpoint when
    // another endpoint is inserted earlier in the sorted overview.
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for part in [&key.model, &key.gateway, &key.tool_call_mode] {
        for byte in part.as_bytes().iter().copied().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    format!("endpoint-{hash:016x}")
}

fn render_horizontal_histogram(out: &mut String, counts: &[u64], label: impl Fn(usize) -> String) {
    let nonzero = counts
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, count)| *count > 0)
        .collect::<Vec<_>>();
    if nonzero.is_empty() {
        out.push_str("<div class=\"empty-chart\">No samples yet</div>");
        return;
    }
    let max = nonzero.iter().map(|(_, count)| *count).max().unwrap_or(1);
    out.push_str("<div class=\"bar-chart\">");
    for (index, count) in nonzero {
        let width = count.saturating_mul(100).div_ceil(max).max(2);
        out.push_str("<div class=\"bar-row\"><span class=\"bar-label\">");
        html_text(out, &label(index));
        out.push_str("</span><span class=\"bar-track\"><i style=\"width:");
        out.push_str(&width.to_string());
        out.push_str("%\"></i></span><strong>");
        out.push_str(&count.to_string());
        out.push_str("</strong></div>");
    }
    out.push_str("</div>");
}

fn render_named_bars(out: &mut String, rows: &BTreeMap<String, u64>) {
    if rows.is_empty() {
        out.push_str("<div class=\"empty-chart success-empty\">No protocol repairs</div>");
        return;
    }
    let max = rows.values().copied().max().unwrap_or(1);
    out.push_str("<div class=\"bar-chart\">");
    for (name, count) in rows {
        let width = count.saturating_mul(100).div_ceil(max).max(2);
        out.push_str("<div class=\"bar-row\"><span class=\"bar-label\">");
        html_text(out, name);
        out.push_str("</span><span class=\"bar-track repair\"><i style=\"width:");
        out.push_str(&width.to_string());
        out.push_str("%\"></i></span><strong>");
        out.push_str(&count.to_string());
        out.push_str("</strong></div>");
    }
    out.push_str("</div>");
}

fn html_text(out: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(character),
        }
    }
}

fn normalize_repair_category(issue: &str) -> String {
    let lower = issue.trim().to_ascii_lowercase();
    if lower.contains("truncated") || lower.contains("empty") {
        "empty_or_truncated_response"
    } else if lower.contains("response_root") || lower.contains("root") {
        "missing_or_invalid_response_root"
    } else if lower.contains("xml") || lower.contains("close_tag") {
        "invalid_xml"
    } else if lower.contains("parallel") {
        "invalid_parallel"
    } else if lower.contains("action") || lower.contains("tool") {
        "invalid_action"
    } else if lower.contains("finish_confirm") {
        "invalid_finish_confirm"
    } else if lower.contains("branch")
        || lower.contains("status")
        || lower.contains("final_answer")
        || lower.contains("next_actions")
    {
        "invalid_branch"
    } else {
        "unknown_protocol_error"
    }
    .to_string()
}

fn format_duration_ns(ns: u64) -> String {
    if ns >= 1_000_000_000 {
        format!("{:.3} s", ns as f64 / 1_000_000_000.0)
    } else {
        format!("{:.3} ms", ns as f64 / 1_000_000.0)
    }
}

fn format_mean_ns(total: u64, count: usize) -> String {
    if count == 0 {
        "n/a".to_string()
    } else {
        format_duration_ns(total / count as u64)
    }
}

fn format_duration_ms(ms: u64) -> String {
    if ms >= 1_000 {
        format!("{:.3} s", ms as f64 / 1_000.0)
    } else {
        format!("{ms} ms")
    }
}

fn format_mean_ms(total: u64, count: usize) -> String {
    if count == 0 {
        "n/a".to_string()
    } else {
        format_duration_ms(total / count as u64)
    }
}

fn format_mean_tps(total: u64, count: usize) -> String {
    if count == 0 {
        "n/a".to_string()
    } else {
        format_tps(total / count as u64)
    }
}

fn safe_session_component(session_id: &str) -> Result<&str, String> {
    if !session_id.is_empty()
        && session_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        Ok(session_id)
    } else {
        Err("invalid_debug_session_id".to_string())
    }
}

fn cleanup_stale_debug_roots(temporary_root: &Path) -> Result<(), String> {
    let entries = match fs::read_dir(temporary_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("debug_root_scan_failed:{error}")),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let Some(pid) = debug_root_owner_pid(&entry.file_name()) else {
            continue;
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_dir() || !debug_root_owned_by_current_user(&entry.path()) {
            continue;
        }
        if process_is_definitely_dead(pid) {
            match fs::remove_dir_all(entry.path()) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("stale_debug_root_remove_failed:{error}")),
            }
        }
    }
    Ok(())
}

fn debug_root_owner_pid(name: &std::ffi::OsStr) -> Option<u32> {
    let name = name.to_str()?.strip_prefix("timem-debug-")?;
    let mut parts = name.split('-');
    let pid = parts.next()?.parse().ok()?;
    match (parts.next(), parts.next()) {
        (None, None) => Some(pid),
        (Some(store_id), None)
            if !store_id.is_empty() && store_id.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Some(pid)
        }
        _ => None,
    }
}

fn debug_root_owned_by_current_user(path: &Path) -> bool {
    agent_core::os::path_owned_by_current_user(path)
}

fn process_is_definitely_dead(pid: u32) -> bool {
    agent_core::os::process_is_definitely_dead(pid)
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| format!("debug_dir_create_failed:{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("debug_dir_permissions_failed:{error}"))?;
    }
    Ok(())
}

fn atomic_private_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let suffix = now_ms();
    let temporary = path.with_extension(format!("tmp-{}-{suffix}", std::process::id()));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| format!("debug_file_open_failed:{error}"))?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("debug_file_write_failed:{error}"));
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("debug_file_replace_failed:{error}"));
    }
    Ok(())
}

fn format_timestamp_ms(timestamp_ms: u128) -> String {
    use chrono::{DateTime, Local, SecondsFormat, Utc};

    let Ok(timestamp_ms) = i64::try_from(timestamp_ms) else {
        return "invalid timestamp".to_string();
    };
    DateTime::<Utc>::from_timestamp_millis(timestamp_ms)
        .map(|timestamp| {
            timestamp
                .with_timezone(&Local)
                .to_rfc3339_opts(SecondsFormat::Millis, false)
        })
        .unwrap_or_else(|| "invalid timestamp".to_string())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

const PROMPT_DUMP_CSS: &str = r#"
:root{color-scheme:light dark;--bg:#f3f6fa;--panel:#fff;--text:#172033;--line:#dfe5ec;--blue:#2563eb;--code:#f7f9fc}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 Inter,ui-sans-serif,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}.shell{width:min(1180px,calc(100% - 32px));margin:0 auto;padding:32px 0 52px}h1{margin:0 0 18px;font-size:24px}.timeline{display:grid;gap:12px}.message{border:1px solid var(--line);border-radius:10px;overflow:hidden}.message-head{display:flex;align-items:center;gap:12px;padding:10px 13px;background:var(--code);text-transform:uppercase;font-size:11px;letter-spacing:.05em}.ordinal{display:grid;place-items:center;width:24px;height:24px;border-radius:50%;background:var(--blue);color:white}.message pre{margin:0;padding:15px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;background:var(--panel);font:12px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace}@media(prefers-color-scheme:dark){:root{--bg:#0d1118;--panel:#151b24;--text:#edf2f8;--line:#2a3442;--blue:#72a4ff;--code:#10161f}}
"#;

const STATISTICS_CSS: &str = r#"
:root{color-scheme:light dark;--bg:#f3f6fa;--panel:#fff;--panel-2:#f8fafc;--text:#172033;--muted:#667085;--line:#dfe5ec;--blue:#2563eb;--green:#16845b;--red:#c33b4a;--shadow:0 10px 30px rgba(27,39,58,.07)}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 Inter,ui-sans-serif,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}.shell{width:min(1480px,calc(100% - 40px));margin:0 auto;padding:34px 0 52px}.page-head,.section-head,.endpoint-title{display:flex;align-items:flex-start;justify-content:space-between;gap:24px}.page-head{margin-bottom:24px}h1,h2,h3,p{margin:0}h1{font-size:30px;letter-spacing:-.03em}h2{font-size:20px}h3{font-size:17px}.subtitle,.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}.subtitle{margin-top:5px;color:var(--muted)}.eyebrow{color:var(--blue);font-size:11px;font-weight:750;letter-spacing:.13em;margin-bottom:6px}.freshness{display:flex;align-items:center;gap:8px;color:var(--muted);font-size:12px;padding-top:8px}.live-dot{width:8px;height:8px;border-radius:50%;background:#20b26b;box-shadow:0 0 0 4px rgba(32,178,107,.12)}.summary-grid,.endpoint-kpis{display:grid;grid-template-columns:repeat(5,minmax(0,1fr));gap:12px;margin-bottom:18px}.summary-card,.panel{background:var(--panel);border:1px solid var(--line);border-radius:12px;box-shadow:var(--shadow)}.summary-card{padding:16px 18px}.summary-card p,.summary-card span{color:var(--muted);font-size:12px}.summary-card strong{display:block;font-size:24px;line-height:1.2;margin:5px 0 2px}.panel{padding:20px}.overview{margin-bottom:18px}.section-head{align-items:center;margin-bottom:16px}.section-head.compact{margin-bottom:14px}.time-range{color:var(--muted);font-size:12px}.table-wrap{overflow:auto;border:1px solid var(--line);border-radius:9px}table{width:100%;border-collapse:collapse}th,td{padding:11px 13px;border-bottom:1px solid var(--line);text-align:right;white-space:nowrap}th:first-child,th:nth-child(2),th:nth-child(3),td:first-child,td:nth-child(2),td:nth-child(3){text-align:left}th{background:var(--panel-2);color:var(--muted);font-size:11px;text-transform:uppercase;letter-spacing:.06em}tbody tr:last-child td{border-bottom:0}.strong{font-weight:700}.gateway{max-width:440px;overflow:hidden;text-overflow:ellipsis}.success{color:var(--green);font-weight:700}.failure{color:var(--red);font-weight:700}.badge{display:inline-flex;padding:3px 9px;border-radius:999px;font-size:11px;font-weight:750;text-transform:uppercase;letter-spacing:.04em}.badge-native{background:#e7f7ef;color:#08764d}.badge-inline{background:#fff2d8;color:#955500}.badge-pending{background:#eef1f5;color:#667085}.tabs{display:flex;gap:8px;overflow:auto;padding:2px 0 12px}.tabs button{appearance:none;border:1px solid var(--line);background:var(--panel);color:var(--muted);border-radius:9px;padding:9px 13px;font:inherit;font-weight:650;cursor:pointer;white-space:nowrap}.tabs button span{font-size:10px;text-transform:uppercase;margin-left:5px}.tabs button[aria-selected=true]{background:var(--text);border-color:var(--text);color:var(--panel)}.endpoint-panel{display:none}.endpoint-panel.active{display:block}.endpoint-title{background:var(--panel);border:1px solid var(--line);border-radius:12px;padding:20px;margin-bottom:12px}.endpoint-title .mono{color:var(--muted);margin-top:4px;overflow-wrap:anywhere}.endpoint-kpis{grid-template-columns:repeat(5,minmax(0,1fr))}.kvc-strip{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px;margin:0 0 12px}.kvc-strip>div{background:var(--panel);border:1px solid var(--line);border-radius:9px;padding:10px 12px}.kvc-strip span{display:block;color:var(--muted);font-size:10px;text-transform:uppercase}.kvc-strip strong{display:block;margin-top:3px}.profile-grid{display:grid;grid-template-columns:repeat(5,minmax(0,1fr));gap:1px;background:var(--line);border:1px solid var(--line);border-radius:11px;overflow:hidden;margin:0 0 12px}.profile-grid>div{background:var(--panel);padding:12px 14px;min-width:0}.profile-grid dt{color:var(--muted);font-size:11px;margin-bottom:3px}.profile-grid dd{margin:0;font-weight:650;overflow-wrap:anywhere}.metric-pair{display:grid;grid-template-columns:1fr 1fr;gap:12px}.metric-pair.lower{margin-top:12px}.metric-panel{min-width:0}.mini-kpis{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px;margin-bottom:16px}.mini-kpis div{background:var(--panel-2);border-radius:8px;padding:9px 10px}.mini-kpis span{display:block;color:var(--muted);font-size:10px;text-transform:uppercase;letter-spacing:.04em}.mini-kpis strong{display:block;margin-top:3px}.bar-chart{display:grid;gap:8px}.bar-row{display:grid;grid-template-columns:minmax(72px,130px) 1fr 38px;gap:9px;align-items:center}.bar-label{color:var(--muted);font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.bar-track{height:9px;background:var(--panel-2);border-radius:99px;overflow:hidden}.bar-track i{display:block;height:100%;border-radius:inherit;background:linear-gradient(90deg,#4b83ec,#2563eb)}.bar-track.repair i{background:linear-gradient(90deg,#f09a4b,#d45b37)}.bar-row strong{text-align:right;font-size:11px}.empty-chart,.empty-state{padding:24px;text-align:center;color:var(--muted);background:var(--panel-2);border-radius:9px}.success-empty{color:var(--green)}.footnote,footer{color:var(--muted);font-size:11px}.footnote{margin-top:12px}footer{text-align:center;padding:24px 10px 0}
@media(max-width:980px){.summary-grid{grid-template-columns:repeat(3,1fr)}.profile-grid{grid-template-columns:repeat(3,1fr)}.metric-pair{grid-template-columns:1fr}}
@media(max-width:640px){.shell{width:min(100% - 22px,1480px);padding-top:20px}.page-head{display:block}.freshness{margin-top:10px}.summary-grid,.endpoint-kpis{grid-template-columns:repeat(2,1fr)}.profile-grid{grid-template-columns:repeat(2,1fr)}.mini-kpis{grid-template-columns:repeat(2,1fr)}.kvc-strip{grid-template-columns:repeat(2,1fr)}.summary-card strong{font-size:20px}.panel{padding:15px}}
@media(prefers-color-scheme:dark){:root{--bg:#0d1118;--panel:#151b24;--panel-2:#10161f;--text:#edf2f8;--muted:#99a6b7;--line:#2a3442;--blue:#72a4ff;--shadow:none}.badge-native{background:#11392b;color:#7ee2b8}.badge-inline{background:#402f10;color:#f0c36d}}
"#;

const STATISTICS_JS: &str = r#"
window.wireStatisticsPage=()=>{const key=`timem-statistics-tab:${location.pathname}`;const buttons=[...document.querySelectorAll('[data-endpoint-tab]')];const panels=[...document.querySelectorAll('.endpoint-panel')];const load=()=>{try{return sessionStorage.getItem(key)}catch{return null}};const save=id=>{try{sessionStorage.setItem(key,id)}catch{return}};function select(id){if(!panels.some(p=>p.id===id))id=panels[0]?.id;buttons.forEach(b=>b.setAttribute('aria-selected',String(b.dataset.endpointTab===id)));panels.forEach(p=>p.classList.toggle('active',p.id===id));if(id)save(id)}buttons.forEach(b=>b.addEventListener('click',()=>select(b.dataset.endpointTab)));select(load()||panels[0]?.id);document.getElementById('reset-stats')?.addEventListener('click',async(ev)=>{ev.preventDefault();clearTimeout(window.__timemStatsRefresh);if(!confirm('Reset cumulative statistics for this session?')){window.__timemStatsSchedule?.();return;}ev.target.disabled=true;const params=new URLSearchParams(location.search);params.delete('path');params.delete('download');try{await fetch('/api/debug/reset?'+params.toString(),{method:'POST'});}catch(e){alert('Reset request failed: '+e);return;}refresh();});};
window.wireStatisticsPage();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_refresh_script_pauses_hidden_tabs_and_skips_unchanged_dom() {
        let script = statistics_refresh_script();
        assert!(script.contains("document.hidden"));
        assert!(script.contains("fresh.innerHTML!==current.innerHTML"));
        assert!(script.contains("__timemStatsSchedule"));
        assert!(script.contains(&format!("setTimeout(refresh,{STATISTICS_REFRESH_MS})")));
        // The probe skips the full-document fetch while the rendered version
        // is unchanged, and the served document carries it on main.shell.
        assert!(script.contains("/api/debug/stats-version?"));
        assert!(script.contains("currentStatsVersion()"));
        // The probe reads the rendered revision from main.shell's data
        // attribute through the DOM dataset API.
        assert!(script.contains("main.dataset.statsVersion"));
    }

    #[test]
    fn statistics_version_bumps_on_every_statistics_render() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let before = store.stats_version();
        store
            .record_prompt("session_probe", "worker_probe", 0, "p", None, None)
            .unwrap();
        assert!(store.stats_version() > before);
        store.reset_statistics("session_probe").unwrap();
        assert!(store.stats_version() > before + 1);
    }

    #[test]
    fn statistics_html_embeds_the_rendered_version_on_main_shell() {
        let guard = debug_store_test_guard();
        let store =
            DebugStore::with_root(std::sync::Arc::new(TemporaryDebugRoot::create().unwrap()));
        store
            .record_prompt("session_embed", "worker_embed", 0, "p", None, None)
            .unwrap();
        let version = store.stats_version();
        let sessions = store.sessions.lock().unwrap();
        let stats = sessions.get("session_embed").unwrap();
        let html = render_statistics_html("session_embed", stats, version);
        drop(sessions);
        drop(guard);
        assert!(html.contains(&format!("data-stats-version=\"{version}\"")));
    }

    static DEBUG_STORE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn debug_store_test_guard() -> std::sync::MutexGuard<'static, ()> {
        DEBUG_STORE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn debug_store_drop_removes_its_root() {
        let _guard = debug_store_test_guard();
        let temporary_root = std::env::temp_dir().join(format!(
            "timem-debug-drop-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        create_private_dir(&temporary_root).unwrap();
        let root = {
            let store = DebugStore::create_in(&temporary_root, false).unwrap();
            let root = store.root().to_path_buf();
            assert!(root.exists());
            root
        };
        assert!(!root.exists());
        fs::remove_dir(&temporary_root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn debug_store_creation_reaps_only_owned_dead_pid_roots() {
        let _guard = debug_store_test_guard();
        let temporary_root = std::env::temp_dir().join(format!(
            "timem-debug-reap-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        create_private_dir(&temporary_root).unwrap();
        let dead_pid = (2..=i32::MAX as u32)
            .rev()
            .find(|pid| process_is_definitely_dead(*pid))
            .expect("a definitely unused pid is available");
        let stale_legacy = temporary_root.join(format!("timem-debug-{dead_pid}"));
        let stale_current = temporary_root.join(format!("timem-debug-{dead_pid}-7"));
        let active = temporary_root.join(format!("timem-debug-{}-99", std::process::id()));
        let malformed = temporary_root.join(format!("timem-debug-{dead_pid}-7-extra"));
        for path in [&stale_legacy, &stale_current, &active, &malformed] {
            create_private_dir(path).unwrap();
        }

        let store = DebugStore::create_in(&temporary_root, true).unwrap();
        assert!(!stale_legacy.exists());
        assert!(!stale_current.exists());
        assert!(active.exists());
        assert!(malformed.exists());
        drop(store);
        fs::remove_dir_all(&temporary_root).unwrap();
    }

    fn profile(
        model: &str,
        gateway: &str,
        mode: agent_core::ToolCallMode,
    ) -> agent_core::InteractionProfile {
        agent_core::InteractionProfile {
            api_protocol: "openai_compatible".to_string(),
            model: model.to_string(),
            gateway: gateway.to_string(),
            requested_mode: agent_core::ToolCallMode::Auto,
            resolved_mode: mode,
            active_prompt_protocol: if mode == agent_core::ToolCallMode::Native {
                "json"
            } else {
                "xml"
            }
            .to_string(),
            parallel_supported: mode == agent_core::ToolCallMode::Native,
            parallel_enabled: mode == agent_core::ToolCallMode::Native,
            source: agent_core::CapabilityProbeSource::Probe,
            reason: "test_probe_result".to_string(),
            probe_latency_ms: Some(42),
            observed_tool_calls: if mode == agent_core::ToolCallMode::Native {
                2
            } else {
                0
            },
        }
    }

    #[test]
    fn timestamps_are_human_readable_rfc3339_with_milliseconds() {
        let formatted = format_timestamp_ms(1_787_066_216_855);
        let parsed = chrono::DateTime::parse_from_rfc3339(&formatted).unwrap();
        assert_eq!(parsed.timestamp_millis(), 1_787_066_216_855);
        assert!(formatted.contains(".855"));
    }

    #[test]
    fn histograms_keep_fixed_last_bucket() {
        assert_eq!(fixed_histogram(&[19, 20, 999, 1_000], 20, 1_000)[50], 1);
    }

    #[test]
    fn token_speed_histogram_uses_throughput_boundaries() {
        let values = [
            0, 5, 6, 10, 11, 20, 21, 40, 41, 80, 81, 160, 161, 320, 321, 999,
        ];

        assert_eq!(token_speed_histogram(&values), vec![2; 8]);
        assert_eq!(
            LLM_TOKEN_SPEED_LABELS,
            ["5 t/s", "10 t/s", "20 t/s", "40 t/s", "80 t/s", "160 t/s", "320 t/s", "320+ t/s",]
        );
    }

    #[test]
    fn llm_latency_histogram_uses_only_the_configured_boundaries() {
        let values = [
            0, 500, 501, 1_000, 1_001, 3_000, 3_001, 5_000, 5_001, 10_000, 10_001, 15_000, 15_001,
            20_000, 20_001, 30_000, 30_001, 45_000,
        ];

        assert_eq!(latency_histogram(&values), vec![2; 9]);
        assert_eq!(
            LLM_LATENCY_LABELS,
            ["500 ms", "1 s", "3 s", "5 s", "10 s", "15 s", "20 s", "30 s", "30 s+",]
        );
    }

    #[test]
    fn debug_store_initializes_private_artifacts_and_rejects_unsafe_session_ids() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let root = store.root().to_path_buf();
        let session_dir = store.session_dir("safe-session_1").unwrap();

        let prompt = fs::read_to_string(session_dir.join("llm_prompt.html")).unwrap();
        let tool_schema = fs::read_to_string(session_dir.join("tool_schema.dump")).unwrap();
        let response = fs::read_to_string(session_dir.join("llm_response.dump")).unwrap();
        let statistics = fs::read_to_string(session_dir.join("statistics.html")).unwrap();
        assert!(prompt.contains("LLM Prompt Payload"));
        assert_eq!(prompt.matches("class=\"message\"").count(), 0);
        assert!(tool_schema.contains("(no model requests recorded)"));
        assert!(response.contains("(no model responses recorded)"));
        assert!(statistics.contains("No model endpoint has been negotiated yet"));
        assert_eq!(fs::read_dir(&session_dir).unwrap().count(), 4);

        for unsafe_id in ["", ".", "../escape", "nested/session", "session space"] {
            assert_eq!(
                store.session_dir(unsafe_id).unwrap_err(),
                "invalid_debug_session_id"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&root).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&session_dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
            for name in [
                "statistics.html",
                "llm_prompt.html",
                "llm_response.dump",
                "tool_schema.dump",
            ] {
                assert_eq!(
                    fs::metadata(session_dir.join(name))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600
                );
            }
        }
        store.cleanup().unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn debug_statistics_accounts_for_every_metric_and_terminal_outcome() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_complete_metrics";
        let native_profile = profile(
            "qwen-plus",
            "https://gateway.example/v1",
            agent_core::ToolCallMode::Native,
        );
        store
            .record_interaction_profile(session, "worker_0", &native_profile)
            .unwrap();
        store
            .record_prompt(session, "worker_0", 1, "successful", None, None)
            .unwrap();
        store
            .record_llm_latency(
                session,
                "worker_0",
                1,
                Duration::from_millis(450),
                Some(Duration::from_millis(120)),
            )
            .unwrap();
        store
            .record_llm_response(
                session,
                "worker_0",
                1,
                DebugLlmResponse {
                    usage: &agent_core::UsageStats {
                        prompt_tokens: 10_000,
                        cached_tokens: 6_000,
                        cache_created_tokens: 2_000,
                        completion_tokens: 500,
                        ..agent_core::UsageStats::zero()
                    },
                    content: "ok",
                    reasoning: "",
                    reasoning_truncated: false,
                    tool_calls: &[],
                    truncated: false,
                },
            )
            .unwrap();
        store
            .record_tools_per_response(session, "worker_0", 2)
            .unwrap();
        store
            .record_action_cpu(session, "worker_0", Some(Duration::from_millis(30)))
            .unwrap();
        store.record_action_cpu(session, "worker_0", None).unwrap();
        store
            .record_repair(session, "worker_0", "xml_response_root_missing")
            .unwrap();
        store
            .record_repair(session, "worker_0", "unknown-new-issue")
            .unwrap();
        store
            .record_runtime_root_repair_help(session, "worker_0")
            .unwrap();
        store
            .record_prompt(session, "worker_0", 2, "failed", None, None)
            .unwrap();
        store.record_model_failure(session, "worker_0").unwrap();
        store
            .record_llm_latency(session, "worker_0", 2, Duration::from_millis(999), None)
            .unwrap();
        store.record_model_failure(session, "worker_0").unwrap();

        {
            let sessions = store.sessions.lock().unwrap();
            let endpoint =
                &sessions[session].endpoints[&EndpointKey::from_profile(&native_profile)];
            assert_eq!(
                (endpoint.requests, endpoint.successes, endpoint.failures),
                (2, 1, 1)
            );
            assert_eq!(endpoint.llm_latency_ms, vec![450]);
            assert_eq!(endpoint.llm_ttft_ms, vec![120]);
            assert_eq!(endpoint.action_cpu_ns, vec![30_000_000]);
            assert_eq!(endpoint.action_cpu_unavailable, 1);
            assert_eq!(endpoint.tools_per_response[2], 1);
            assert_eq!(endpoint.repairs["missing_or_invalid_response_root"], 1);
            assert_eq!(endpoint.repairs["unknown_protocol_error"], 1);
            assert_eq!(endpoint.runtime_root_repair_help, 1);
            assert_eq!(endpoint.prompt_tokens, 10_000);
            assert_eq!(endpoint.cached_tokens, 6_000);
            assert_eq!(endpoint.cache_created_tokens, 2_000);
            assert_eq!(endpoint.completion_tokens, 500);
            assert_eq!(endpoint.llm_token_speed_tps, vec![1_111]);
        }
        let html = fs::read_to_string(store.root().join(session).join("statistics.html")).unwrap();
        for marker in [
            "qwen-plus",
            "50.0%",
            "60.0%",
            "KVC hit rate",
            "KVC read",
            "KVC create",
            "Output",
            "Action on-CPU time",
            "LLM API latency",
            "TTFT Mean",
            "<span>TTFT Min</span><strong>120 ms</strong>",
            "<span>TTFT Samples</span><strong>1</strong>",
            "<span>Speed Mean</span><strong>1111 t/s</strong>",
            "<span>Speed Samples</span><strong>1</strong>",
            "Token speed = completion tokens / model request latency.",
            "<span>Unavailable</span><strong>1</strong>",
            "missing_or_invalid_response_root",
            "unknown_protocol_error",
            "Runtime root repair help: 1",
        ] {
            assert!(html.contains(marker), "missing {marker:?} in {html}");
        }
        store.cleanup().unwrap();
    }

    #[test]
    fn debug_statistics_pairs_token_speed_by_worker_and_round() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_token_speed_pairing";
        let endpoint_profile = profile(
            "shared-model",
            "https://shared.example/v1",
            agent_core::ToolCallMode::Native,
        );
        for worker_id in ["worker_0", "worker_1"] {
            store
                .record_interaction_profile(session, worker_id, &endpoint_profile)
                .unwrap();
        }

        for (worker_id, round, latency_ms, completion_tokens) in [
            ("worker_0", 1, 1_000, 100),
            ("worker_1", 1, 500, 200),
            ("worker_0", 2, 2_000, 300),
        ] {
            store
                .record_prompt(session, worker_id, round, "prompt", None, None)
                .unwrap();
            store
                .record_llm_latency(
                    session,
                    worker_id,
                    round,
                    Duration::from_millis(latency_ms),
                    None,
                )
                .unwrap();
            let usage = agent_core::UsageStats {
                completion_tokens,
                ..agent_core::UsageStats::zero()
            };
            store
                .record_llm_response(
                    session,
                    worker_id,
                    round,
                    DebugLlmResponse {
                        usage: &usage,
                        content: "ok",
                        reasoning: "",
                        reasoning_truncated: false,
                        tool_calls: &[],
                        truncated: false,
                    },
                )
                .unwrap();
        }

        // A stale timing from another round must never be paired with this
        // response merely because it arrived for the same worker first.
        store
            .record_prompt(session, "worker_1", 3, "prompt", None, None)
            .unwrap();
        store
            .record_llm_latency(session, "worker_1", 3, Duration::from_millis(1_000), None)
            .unwrap();
        let mismatched_usage = agent_core::UsageStats {
            completion_tokens: 999,
            ..agent_core::UsageStats::zero()
        };
        store
            .record_llm_response(
                session,
                "worker_1",
                4,
                DebugLlmResponse {
                    usage: &mismatched_usage,
                    content: "ok",
                    reasoning: "",
                    reasoning_truncated: false,
                    tool_calls: &[],
                    truncated: false,
                },
            )
            .unwrap();

        let sessions = store.sessions.lock().unwrap();
        let endpoint = &sessions[session].endpoints[&EndpointKey::from_profile(&endpoint_profile)];
        assert_eq!(endpoint.llm_token_speed_tps, vec![100, 400, 150]);
        assert_eq!(endpoint.completion_tokens, 1_599);
        drop(sessions);
        store.cleanup().unwrap();
    }

    #[test]
    fn debug_statistics_length_finish_metrics_have_explicit_empty_state() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_length_empty";
        let endpoint_profile = profile(
            "no-length-model",
            "https://gateway.example/v1",
            agent_core::ToolCallMode::Native,
        );
        store
            .record_interaction_profile(session, "worker_0", &endpoint_profile)
            .unwrap();

        let html = fs::read_to_string(store.root().join(session).join("statistics.html")).unwrap();
        for marker in [
            "Finish reason: length",
            "<span>Count</span><strong>0</strong>",
            "<span>Min bytes</span><strong>n/a</strong>",
            "<span>Avg bytes</span><strong>n/a</strong>",
            "<span>Max bytes</span><strong>n/a</strong>",
        ] {
            assert!(html.contains(marker), "missing {marker:?} in {html}");
        }
        store.cleanup().unwrap();
    }

    #[test]
    fn debug_statistics_isolates_length_finish_metrics_by_endpoint() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_length_endpoints";
        let first_profile = profile(
            "first-model",
            "https://first.example/v1",
            agent_core::ToolCallMode::Native,
        );
        let second_profile = profile(
            "second-model",
            "https://second.example/v1",
            agent_core::ToolCallMode::Inline,
        );
        store
            .record_interaction_profile(session, "worker_0", &first_profile)
            .unwrap();
        store
            .record_interaction_profile(session, "worker_1", &second_profile)
            .unwrap();
        for (worker_id, content) in [
            ("worker_0", "123"),
            ("worker_0", "12345"),
            ("worker_1", "中文"),
        ] {
            store
                .record_llm_response(
                    session,
                    worker_id,
                    1,
                    DebugLlmResponse {
                        usage: &agent_core::UsageStats::zero(),
                        content,
                        reasoning: "",
                        reasoning_truncated: false,
                        tool_calls: &[],
                        truncated: true,
                    },
                )
                .unwrap();
        }

        let sessions = store.sessions.lock().unwrap();
        let stats = &sessions[session];
        assert_eq!(
            stats.endpoints[&EndpointKey::from_profile(&first_profile)]
                .length_finish_response_bytes,
            vec![3, 5]
        );
        assert_eq!(
            stats.endpoints[&EndpointKey::from_profile(&second_profile)]
                .length_finish_response_bytes,
            vec![6]
        );
        drop(sessions);

        let html = fs::read_to_string(store.root().join(session).join("statistics.html")).unwrap();
        assert!(html.contains("first-model"), "{html}");
        assert!(html.contains("second-model"), "{html}");
        assert_eq!(
            html.matches("<span>Count</span><strong>2</strong>").count(),
            1
        );
        assert_eq!(
            html.matches("<span>Count</span><strong>1</strong>").count(),
            1
        );
        assert!(html.contains("<span>Avg bytes</span><strong>4.0</strong>"));
        assert!(html.contains("<span>Avg bytes</span><strong>6.0</strong>"));
        store.cleanup().unwrap();
    }

    #[test]
    fn debug_statistics_aggregates_length_finish_response_bytes() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_length_finish";
        let endpoint_profile = profile(
            "length-model",
            "https://gateway.example/v1",
            agent_core::ToolCallMode::Native,
        );
        store
            .record_interaction_profile(session, "worker_0", &endpoint_profile)
            .unwrap();

        for (content, truncated) in [
            ("", true),
            ("a", true),
            ("中文", true),
            ("12345678", true),
            ("ignored", false),
        ] {
            store
                .record_llm_response(
                    session,
                    "worker_0",
                    1,
                    DebugLlmResponse {
                        usage: &agent_core::UsageStats::zero(),
                        content,
                        reasoning: "",
                        reasoning_truncated: false,
                        tool_calls: &[],
                        truncated,
                    },
                )
                .unwrap();
        }

        {
            let sessions = store.sessions.lock().unwrap();
            let endpoint =
                &sessions[session].endpoints[&EndpointKey::from_profile(&endpoint_profile)];
            assert_eq!(endpoint.length_finish_response_bytes, vec![0, 1, 6, 8]);
        }
        let html = fs::read_to_string(store.root().join(session).join("statistics.html")).unwrap();
        for marker in [
            "Finish reason: length",
            "<span>Count</span><strong>4</strong>",
            "<span>Min bytes</span><strong>0</strong>",
            "<span>Avg bytes</span><strong>3.8</strong>",
            "<span>Max bytes</span><strong>8</strong>",
        ] {
            assert!(html.contains(marker), "missing {marker:?} in {html}");
        }
        store.cleanup().unwrap();
    }

    #[test]
    fn concurrent_debug_updates_are_atomic_and_worker_isolated() {
        let _guard = debug_store_test_guard();
        let store = std::sync::Arc::new(DebugStore::create().unwrap());
        let session = "session_concurrent";
        const WORKERS: usize = 4;
        const REQUESTS_PER_WORKER: u32 = 3;
        let start = std::sync::Arc::new(std::sync::Barrier::new(WORKERS));
        let threads = (0..WORKERS)
            .map(|worker| {
                let store = std::sync::Arc::clone(&store);
                let start = std::sync::Arc::clone(&start);
                std::thread::spawn(move || {
                    let worker_id = format!("worker_{worker}");
                    store
                        .record_interaction_profile(
                            session,
                            &worker_id,
                            &profile(
                                "shared-model",
                                "https://shared.example/v1",
                                agent_core::ToolCallMode::Native,
                            ),
                        )
                        .unwrap();
                    start.wait();
                    for round in 1..=REQUESTS_PER_WORKER {
                        store
                            .record_prompt(session, &worker_id, round, &worker_id, None, None)
                            .unwrap();
                        store
                            .record_llm_latency(
                                session,
                                &worker_id,
                                round,
                                Duration::from_millis(u64::from(round)),
                                None,
                            )
                            .unwrap();
                        store
                            .record_llm_response(
                                session,
                                &worker_id,
                                round,
                                DebugLlmResponse {
                                    usage: &agent_core::UsageStats::zero(),
                                    content: "ok",
                                    reasoning: "",
                                    reasoning_truncated: false,
                                    tool_calls: &[],
                                    truncated: false,
                                },
                            )
                            .unwrap();
                    }
                })
            })
            .collect::<Vec<_>>();
        for thread in threads {
            thread.join().unwrap();
        }

        let session_dir = store.root().join(session);
        let html = fs::read_to_string(session_dir.join("statistics.html")).unwrap();
        let prompt = fs::read_to_string(session_dir.join("llm_prompt.html")).unwrap();
        let response = fs::read_to_string(session_dir.join("llm_response.dump")).unwrap();
        assert!(html.ends_with("</html>"));
        assert!(html.contains("<strong>12</strong>"));
        assert!(prompt.ends_with("</html>"));
        assert_eq!(prompt.matches("class=\"message\"").count(), 0);
        assert!(response.contains("retained_responses: 12"));
        let artifact_names = fs::read_dir(&session_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            artifact_names,
            [
                "llm_prompt.html",
                "llm_response.dump",
                "statistics.html",
                "tool_schema.dump",
            ]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect()
        );
        store.cleanup().unwrap();
    }

    #[test]
    fn html_groups_multiple_endpoints_and_escapes_dynamic_values() {
        let mut stats = SessionDebug {
            started_at_ms: 1,
            updated_at_ms: 2,
            ..SessionDebug::default()
        };
        let first_profile = profile(
            "qwen-plus<script>",
            "https://one.example/v1?a=<x>",
            agent_core::ToolCallMode::Native,
        );
        let second_profile = profile(
            "other-model",
            "https://two.example/v1",
            agent_core::ToolCallMode::Inline,
        );
        let first_key = EndpointKey::from_profile(&first_profile);
        let second_key = EndpointKey::from_profile(&second_profile);
        stats.endpoints.insert(
            first_key,
            EndpointDebug {
                profile: Some(first_profile),
                requests: 3,
                successes: 2,
                failures: 1,
                action_cpu_ns: vec![1_000_000, 2_000_000].into(),
                llm_latency_ms: vec![100, 250].into(),
                repairs: BTreeMap::from([("invalid_action<script>".to_string(), 2)]),
                ..EndpointDebug::default()
            },
        );
        stats.endpoints.insert(
            second_key,
            EndpointDebug {
                profile: Some(second_profile),
                requests: 1,
                successes: 1,
                ..EndpointDebug::default()
            },
        );
        let html = render_statistics_html("session_native", &stats, 7);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("Endpoint matrix"));
        assert_eq!(html.matches("role=\"tabpanel\"").count(), 2);
        assert!(html.contains("qwen-plus&lt;script&gt;"));
        assert!(html.contains("invalid_action&lt;script&gt;"));
        assert!(!html.contains("qwen-plus<script>"));
        assert!(html.contains("Action on-CPU time"));
        assert!(html.contains("LLM API latency"));
        assert!(html.contains("Repair error categories"));
    }

    #[test]
    fn store_refreshes_profile_and_request_outcomes_per_worker_endpoint() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session = "session_metrics";
        store
            .record_interaction_profile(
                session,
                "worker_0",
                &profile(
                    "qwen",
                    "https://one.example/v1",
                    agent_core::ToolCallMode::Native,
                ),
            )
            .unwrap();
        store
            .record_prompt(session, "worker_0", 1, "prompt", None, None)
            .unwrap();
        store
            .record_llm_latency(session, "worker_0", 1, Duration::from_millis(125), None)
            .unwrap();
        store
            .record_interaction_profile(
                session,
                "worker_0",
                &profile(
                    "gpt",
                    "https://two.example/v1",
                    agent_core::ToolCallMode::Inline,
                ),
            )
            .unwrap();
        store
            .record_prompt(session, "worker_0", 2, "prompt 2", None, None)
            .unwrap();
        store.record_model_failure(session, "worker_0").unwrap();
        let html = fs::read_to_string(store.root().join(session).join("statistics.html")).unwrap();
        assert!(html.contains("qwen"));
        assert!(html.contains("gpt"));
        assert_eq!(html.matches("role=\"tabpanel\"").count(), 2);
        assert!(!html.contains("tool_call: pending"));
        store.cleanup().unwrap();
    }

    #[test]
    fn prompt_dump_keeps_only_latest_request_and_statistics_is_private_html() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let root = store.root().to_path_buf();
        let session_dir = store.session_dir("session_test").unwrap();
        store
            .record_interaction_profile(
                "session_test",
                "worker_0",
                &profile(
                    "qwen",
                    "https://example.test/v1",
                    agent_core::ToolCallMode::Native,
                ),
            )
            .unwrap();
        store
            .record_prompt("session_test", "worker_0", 1, "first prompt", None, None)
            .unwrap();
        let native_request = agent_core::ModelInteractionRequest {
            native_compaction_replays: Vec::new(),
            rendered_prompt: "second prompt".to_string(),
            images: Vec::new(),
            images_delta_id: None,
            supplement_image_groups: Vec::new(),
            static_tool_count: 1,
            tools: vec![
                agent_core::ToolDefinition {
                    name: "self_tool".to_string(),
                    description: "Inspect runtime state".to_string(),
                    input_schema: serde_json::json!({
                        "type": "object",
                        "properties": {"type": {"enum": ["cwd"]}},
                        "additionalProperties": false
                    }),
                },
                agent_core::ToolDefinition {
                    name: "mcp_demo__echo".to_string(),
                    description: "Dynamic MCP echo".to_string(),
                    input_schema: serde_json::json!({"type": "object"}),
                },
            ],
            native_exchanges: vec![agent_core::NativeExchange {
                delta_id: "pd_1".to_string(),
                assistant_text: "checking".to_string(),
                calls: vec![agent_core::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_previous".to_string(),
                    name: "self_tool".to_string(),
                    arguments: serde_json::json!({"type": "cwd"}),
                    raw_arguments: r#"{"type":"cwd"}"#.to_string(),
                }],
                results: vec![agent_core::NativeToolResult {
                    call_id: "call_previous".to_string(),
                    name: "self_tool".to_string(),
                    content: "CWD: /workspace".to_string(),
                    is_error: false,
                }],
            }],
            resolved_mode: agent_core::ToolCallMode::Native,
            parallel_tool_calls: true,
            send_parallel_tool_calls: true,
            tool_choice: agent_core::NativeToolChoice::Auto,
            critical_reasoning: false,
            reasoning_adjust: 0,
        };
        store
            .record_prompt(
                "session_test",
                "worker_0",
                2,
                "second prompt",
                Some(&native_request),
                Some(&serde_json::json!({
                    "messages": [
                        {"role": "system", "content": "second prompt"},
                        {"role": "assistant", "content": "checking", "tool_calls": [{
                            "id": "call_previous",
                            "type": "function",
                            "function": {"name": "self_tool", "arguments": "{\"type\":\"cwd\"}"}
                        }]},
                        {"role": "tool", "tool_call_id": "call_previous", "content": "CWD: /workspace"}
                    ],
                    "model": "ignored-model",
                    "tools": [{"ignored": true}]
                })),
            )
            .unwrap();
        let dump = fs::read_to_string(session_dir.join("llm_prompt.html")).unwrap();
        let tool_schema = fs::read_to_string(session_dir.join("tool_schema.dump")).unwrap();
        assert!(dump.contains("second prompt"));
        assert!(!dump.contains("first prompt"));
        assert!(dump.contains("call_previous"));
        assert!(dump.contains("CWD: /workspace"));
        assert!(!dump.contains("ignored-model"));
        assert!(!dump.contains("ignored"));
        assert!(!dump.contains("mcp_demo__echo"));
        let system = dump.find("second prompt").unwrap();
        let assistant = dump.find("checking").unwrap();
        let tool = dump.find("CWD: /workspace").unwrap();
        assert!(system < assistant && assistant < tool);
        assert!(tool_schema.contains("scope: latest_request_only"));
        assert!(tool_schema.contains("request_sequence: 2"));
        assert!(tool_schema.contains("tool_call_mode: native"));
        assert!(tool_schema.contains("tool_definitions: 2"));
        assert!(tool_schema.contains("mcp_demo__echo"));
        assert!(tool_schema.contains("Dynamic MCP echo"));
        assert!(tool_schema.contains("\"additionalProperties\": false"));
        assert!(tool_schema.contains("\"enum\": ["));
        assert!(!tool_schema.contains("call_previous"));
        assert!(session_dir.join("statistics.html").is_file());
        assert!(!session_dir.join("statistics.md").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(session_dir.join("statistics.html"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        store.cleanup().unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn native_prompt_dump_renders_tool_results_as_runtime_in_model_input_order() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session_dir = store.session_dir("session_native_timeline").unwrap();
        let request = agent_core::ModelInteractionRequest {
            native_compaction_replays: Vec::new(),
            rendered_prompt: "rendered prompt before native messages".to_string(),
            images: Vec::new(),
            images_delta_id: None,
            supplement_image_groups: Vec::new(),
            static_tool_count: 0,
            tools: Vec::new(),
            native_exchanges: vec![
                agent_core::NativeExchange {
                    delta_id: "pd_1".to_string(),
                    assistant_text: "I will inspect the file.".to_string(),
                    calls: vec![agent_core::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_read".to_string(),
                        name: "readfile".to_string(),
                        arguments: serde_json::json!({"path": "README.md"}),
                        raw_arguments: r#"{"path":"README.md"}"#.to_string(),
                    }],
                    results: vec![agent_core::NativeToolResult {
                        call_id: "call_read".to_string(),
                        name: "readfile".to_string(),
                        content: "README content".to_string(),
                        is_error: false,
                    }],
                },
                agent_core::NativeExchange {
                    delta_id: "pd_1".to_string(),
                    assistant_text: "Now I will run the checks.".to_string(),
                    calls: vec![agent_core::NativeToolCall {
                        assistant_continuation: None,
                        id: "call_test".to_string(),
                        name: "run_bash".to_string(),
                        arguments: serde_json::json!({"cmd": "cargo test"}),
                        raw_arguments: r#"{"cmd":"cargo test"}"#.to_string(),
                    }],
                    results: vec![agent_core::NativeToolResult {
                        call_id: "call_test".to_string(),
                        name: "run_bash".to_string(),
                        content: "tests passed".to_string(),
                        is_error: false,
                    }],
                },
            ],
            resolved_mode: agent_core::ToolCallMode::Native,
            parallel_tool_calls: false,
            send_parallel_tool_calls: true,
            tool_choice: agent_core::NativeToolChoice::Auto,
            critical_reasoning: false,
            reasoning_adjust: 0,
        };
        store
            .record_prompt(
                "session_native_timeline",
                "worker_0",
                3,
                &request.rendered_prompt,
                Some(&request),
                Some(&serde_json::json!({
                    "messages": [
                        {"role": "user", "content": "rendered prompt before native messages", "cache_control": {"type": "ephemeral"}},
                        {"role": "assistant", "content": "I will inspect the file.", "tool_calls": [{"id": "call_read", "type": "function", "function": {"name": "readfile", "arguments": "{\"path\":\"README.md\"}"}}]},
                        {"role": "tool", "tool_call_id": "call_read", "content": "README content"},
                        {"role": "assistant", "content": "Now I will run the checks.", "tool_calls": [{"id": "call_test", "type": "function", "function": {"name": "run_bash", "arguments": "{\"cmd\":\"cargo test\"}"}}]},
                        {"role": "tool", "tool_call_id": "call_test", "content": "tests passed"}
                    ],
                    "temperature": 0
                })),
            )
            .unwrap();

        let dump = fs::read_to_string(session_dir.join("llm_prompt.html")).unwrap();
        let prompt = dump.find("rendered prompt before native messages").unwrap();
        let assistant_1 = dump.find("I will inspect the file.").unwrap();
        let call_1 = dump.find("call_read").unwrap();
        let result_1 = dump.find("README content").unwrap();
        let assistant_2 = dump.find("Now I will run the checks.").unwrap();
        let call_2 = dump.find("call_test").unwrap();
        let result_2 = dump.find("tests passed").unwrap();
        assert!(prompt < assistant_1);
        assert!(assistant_1 < call_1);
        assert!(call_1 < result_1);
        assert!(result_1 < assistant_2);
        assert!(assistant_2 < call_2);
        assert!(call_2 < result_2);
        assert!(!dump.contains("cache_control"));
        assert!(!dump.contains("temperature"));
        store.cleanup().unwrap();
    }

    #[test]
    fn inline_prompt_dump_records_mode_without_inventing_native_payload() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session_dir = store.session_dir("session_inline_dump").unwrap();
        let request = agent_core::ModelInteractionRequest::inline("inline prompt");
        store
            .record_prompt(
                "session_inline_dump",
                "worker_inline",
                1,
                "inline prompt",
                Some(&request),
                Some(&serde_json::json!({
                    "system": [{"type": "text", "text": "static system", "cache_control": {"type": "ephemeral"}}],
                    "messages": [{"role": "user", "content": [{"type": "text", "text": "inline prompt", "cache_control": {"type": "ephemeral"}}]}],
                    "max_tokens": 4096
                })),
            )
            .unwrap();

        let dump = fs::read_to_string(session_dir.join("llm_prompt.html")).unwrap();
        let tool_schema = fs::read_to_string(session_dir.join("tool_schema.dump")).unwrap();
        assert!(dump.contains("static system"));
        assert!(dump.contains("inline prompt"));
        assert!(dump.find("static system").unwrap() < dump.find("inline prompt").unwrap());
        assert!(!dump.contains("cache_control"));
        assert!(!dump.contains("max_tokens"));
        assert!(tool_schema.contains("tool_call_mode: inline"));
        assert!(tool_schema.contains("no native API tools field"));
        store.cleanup().unwrap();
    }

    #[test]
    fn responses_api_input_payload_keeps_item_order_and_drops_transport_details() {
        let request = LlmRequestDumpEntry {
            sequence: 1,
            worker_id: "worker_0".to_string(),
            round: 1,
            interaction_request: None,
            api_payload: Some(serde_json::json!({
                "model": "ignored-model",
                "instructions": "responses system instructions",
                "input": [
                    {"role": "user", "content": [{"type": "input_text", "text": "first", "cache_control": {"type": "ephemeral"}}]},
                    {"type": "function_call", "call_id": "call_1", "name": "readfile", "arguments": "{\"path\":\"README.md\"}", "status": "completed"},
                    {"type": "function_call_output", "call_id": "call_1", "output": "second"},
                    {"role": "user", "content": [{"type": "input_text", "text": "third"}]}
                ],
                "parallel_tool_calls": true,
                "max_output_tokens": 4096
            })),
        };

        let html = render_llm_prompt_html(
            "session_responses_input",
            Some(&request),
            &Default::default(),
        );
        let instructions = html.find("responses system instructions").unwrap();
        let first = html.find("first").unwrap();
        let call = html.find("call_1").unwrap();
        let second = html.find("second").unwrap();
        let third = html.find("third").unwrap();
        assert!(instructions < first);
        assert!(first < call && call < second && second < third);
        assert!(html.contains("function_call"));
        assert!(html.contains("function_call_output"));
        assert!(!html.contains("ignored-model"));
        assert!(!html.contains("cache_control"));
        assert!(!html.contains("parallel_tool_calls"));
        assert!(!html.contains("max_output_tokens"));
        assert!(!html.contains("status"));
    }

    #[test]
    fn llm_response_dump_keeps_newest_fifty_in_reverse_chronological_order() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session_dir = store.session_dir("session_responses").unwrap();
        for index in 1..=52 {
            let tool_calls = if index == 52 {
                vec![agent_core::NativeToolCall {
                    assistant_continuation: None,
                    id: "call_latest".to_string(),
                    name: "self_tool".to_string(),
                    arguments: serde_json::json!({"type": "cwd"}),
                    raw_arguments: r#"{"type":"cwd"}"#.to_string(),
                }]
            } else {
                Vec::new()
            };
            store
                .record_llm_response(
                    "session_responses",
                    "worker_0",
                    index,
                    DebugLlmResponse {
                        usage: &agent_core::UsageStats::zero(),
                        content: &format!("response-{index}"),
                        reasoning: "",
                        reasoning_truncated: false,
                        tool_calls: &tool_calls,
                        truncated: false,
                    },
                )
                .unwrap();
        }
        let dump = fs::read_to_string(session_dir.join("llm_response.dump")).unwrap();
        assert!(dump.contains("retained_responses: 50"));
        assert!(dump.find("response-52").unwrap() < dump.find("response-51").unwrap());
        assert!(!dump.contains("response-1\n"));
        assert!(!dump.contains("response-2\n"));
        assert!(dump.contains("response-3\n"));
        assert!(dump.contains("tool_call_count: 1"));
        assert!(dump.contains("NATIVE TOOL CALLS"));
        assert!(dump.contains("call_latest"));
        assert!(dump.contains("raw_arguments"));
        store.cleanup().unwrap();
    }

    #[test]
    fn llm_response_dump_renders_structured_thinking_and_content_sections() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session_dir = store.session_dir("session_thinking_dump").unwrap();
        store
            .record_llm_response(
                "session_thinking_dump",
                "worker_0",
                1,
                DebugLlmResponse {
                    usage: &agent_core::UsageStats::zero(),
                    content: "final answer",
                    reasoning: "step 1: inspect\nstep 2: answer",
                    reasoning_truncated: false,
                    tool_calls: &[],
                    truncated: false,
                },
            )
            .unwrap();
        let dump = fs::read_to_string(session_dir.join("llm_response.dump")).unwrap();
        assert!(dump.contains("thinking_bytes: 30"), "{dump}");
        assert!(dump.contains("thinking_chars: 30"), "{dump}");
        assert!(dump.contains("thinking_truncated: false"), "{dump}");
        assert!(dump.contains("THINKING (reasoning_content)"), "{dump}");
        assert!(dump.contains("END THINKING"), "{dump}");
        assert!(dump.contains("ASSISTANT CONTENT"), "{dump}");
        let thinking = dump.find("step 1: inspect").unwrap();
        let content = dump.find("final answer").unwrap();
        assert!(thinking < content, "{dump}");
        store.cleanup().unwrap();
    }

    #[test]
    fn llm_response_dump_marks_empty_and_truncated_thinking() {
        let _guard = debug_store_test_guard();
        let store = DebugStore::create().unwrap();
        let session_dir = store.session_dir("session_thinking_flags").unwrap();
        for (round, reasoning, truncated) in
            [(1, "", false), (2, "partial reasoning that was cut", true)]
        {
            store
                .record_llm_response(
                    "session_thinking_flags",
                    "worker_0",
                    round,
                    DebugLlmResponse {
                        usage: &agent_core::UsageStats::zero(),
                        content: "answer",
                        reasoning,
                        reasoning_truncated: truncated,
                        tool_calls: &[],
                        truncated: false,
                    },
                )
                .unwrap();
        }
        let dump = fs::read_to_string(session_dir.join("llm_response.dump")).unwrap();
        assert!(dump.contains("(empty or unavailable)"), "{dump}");
        assert!(dump.contains("thinking_truncated: true"), "{dump}");
        assert!(dump.contains("(reasoning capture truncated)"), "{dump}");
        store.cleanup().unwrap();
    }

    #[test]
    fn large_prompt_reasoning_markers_keep_reverse_response_order() {
        let messages: Vec<_> = (0..2_000)
            .map(|index| {
                if index % 2 == 0 {
                    serde_json::json!({"role": "user", "content": format!("user-{index}")})
                } else {
                    serde_json::json!({"role": "assistant", "content": format!("assistant-{index}")})
                }
            })
            .collect();
        let request = LlmRequestDumpEntry {
            sequence: 1,
            worker_id: "worker_0".to_string(),
            round: 1,
            interaction_request: None,
            api_payload: Some(serde_json::json!({"messages": messages})),
        };
        // Newest response flag maps to the newest assistant message. With
        // alternating flags, exactly half of the 1,000 assistant entries are
        // marked. This large fixture also guards against reintroducing a
        // per-entry search through all assistant positions.
        let flags: VecDeque<bool> = (0..1_000).map(|index| index % 2 == 0).collect();
        let html = render_llm_prompt_html("linear_reasoning", Some(&request), &flags);
        assert_eq!(html.matches("USED THINKING HERE").count(), 500);
        let oldest_marked = html.find("assistant-3").unwrap();
        let oldest_unmarked = html.find("assistant-1").unwrap();
        assert!(oldest_unmarked < oldest_marked);
    }

    #[test]
    fn reasoning_usage_is_counted_and_marked_in_prompt_dump() {
        let store = DebugStore::create().unwrap();
        let interaction = agent_core::ModelInteractionRequest {
            rendered_prompt: "p".to_string(),
            critical_reasoning: true,
            reasoning_adjust: 0,
            ..agent_core::ModelInteractionRequest::inline("p")
        };
        let payload = serde_json::json!({
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "thinking answer"}
            ]
        });
        store
            .record_prompt("s", "w", 1, "p", Some(&interaction), Some(&payload))
            .unwrap();
        let response = DebugLlmResponse {
            usage: &agent_core::UsageStats::zero(),
            content: "thinking answer",
            reasoning: "",
            reasoning_truncated: false,
            tool_calls: &[],
            truncated: false,
        };
        store.record_llm_response("s", "w", 1, response).unwrap();
        let dir = store.root().join("s");
        let stats_html = fs::read_to_string(dir.join("statistics.html")).unwrap();
        assert!(stats_html.contains("Reasoning"));
        assert!(stats_html.contains("requests with reasoning effort"));
        let prompt_html = fs::read_to_string(dir.join("llm_prompt.html")).unwrap();
        assert!(prompt_html.contains("USED THINKING HERE"));
        store.cleanup().unwrap();
    }

    #[test]
    fn statistics_persist_across_store_rebuild_and_reset_clears_them() {
        let root = std::sync::Arc::new(TemporaryDebugRoot::create().unwrap());
        let persistence = root.path().join("stats.json");
        {
            let store =
                DebugStore::with_root_and_persistence(root.clone(), Some(persistence.clone()));
            store.record_prompt("s", "w", 1, "p", None, None).unwrap();
            store
                .record_llm_latency(
                    "s",
                    "w",
                    1,
                    Duration::from_millis(1_000),
                    Some(Duration::from_millis(200)),
                )
                .unwrap();
            let usage = agent_core::UsageStats {
                completion_tokens: 100,
                ..agent_core::UsageStats::zero()
            };
            store
                .record_llm_response(
                    "s",
                    "w",
                    1,
                    DebugLlmResponse {
                        usage: &usage,
                        content: "ok",
                        reasoning: "",
                        reasoning_truncated: false,
                        tool_calls: &[],
                        truncated: false,
                    },
                )
                .unwrap();
        }
        {
            let store =
                DebugStore::with_root_and_persistence(root.clone(), Some(persistence.clone()));
            let html_path = store.root().join("s").join("statistics.html");
            let html = fs::read_to_string(&html_path).unwrap();
            assert!(
                html.contains("Requests"),
                "statistics rendered after reload"
            );
            assert!(
                html.contains("Speed Mean"),
                "persisted token speed is rendered after reload"
            );
            let sessions = store.sessions.lock().unwrap();
            let stats = sessions.get("s").unwrap();
            assert_eq!(
                stats.request_sequence, 1,
                "persisted counters survive rebuild"
            );
            let endpoint = stats.endpoints.values().next().unwrap();
            assert_eq!(endpoint.completion_tokens, 100);
            assert_eq!(endpoint.llm_token_speed_tps, vec![100]);
            drop(sessions);
            store.reset_statistics("s").unwrap();
            let sessions = store.sessions.lock().unwrap();
            let stats = sessions.get("s").unwrap();
            assert_eq!(stats.request_sequence, 0, "reset clears counters");
        }
        root.cleanup().unwrap();
    }
}
