mod agent_api;
mod choice;
mod command_dedup;
mod command_lane;
mod context_composition;
mod desktop_launch;
mod endpoint_authoring;
mod external_access;
mod feishu_link;
mod feishu_process;
mod file_preview;
mod mem_maintenance;
mod model_endpoint_import;
mod model_endpoint_share;
mod response_preview;
mod self_upgrade;
mod session_model_telemetry;
mod session_resource_monitor;
mod session_work_file_monitor;
mod skills;
use timem_session::skills::{DefaultSkillAction, SkillAction, SkillLocations, SkillResult};
mod websocket_delivery;
mod work_diagrams;
use work_diagrams::WorkDiagrams;

use crate::semantic_delivery::OrderedEventDelivery;
use crate::session_groups::{
    load_session_groups, normalize_session_group_name, normalize_session_group_system_prompt,
    save_session_groups, SessionGroup, SessionGroupSummary, MAX_SESSION_GROUPS,
};
use crate::session_teams::render_resident_team;
use crate::web_instance::{WebInstanceInfo, WebInstanceLease, WebInstanceRegistration};
use crate::worker_roles::{
    load_role_library, load_roles, normalize_group_name, normalize_role_fields,
    recover_role_library, role_library_path, roles_path_for_history, save_role_library, WorkerRole,
    WorkerRoleGroup, WorkerRoleLibrary, MAX_ROLE_FILE_BYTES, MAX_WORKER_ROLES,
    MAX_WORKER_ROLE_GROUPS,
};
use crate::{
    debug_session::{DebugStore, TemporaryDebugRoot},
    lifecycle_diagnostics::LifecycleDiagnostics,
    runtime_log::RuntimeLog,
};
use agent_core::chat_library::{
    ChatFavorite, ChatLibrary, ChatLibraryCapacity, ChatSearchHit, CreateFavoriteOutcome,
};
use agent_core::diagram;
use agent_core::mcp::{McpRuntime, McpServerConfig, McpServerReport, McpStore, McpTool};
use agent_core::session_store::{
    ChatCommandDeliveryState, ChatHistoryEventKind, ChatHistoryRecord, ChatHistoryRole,
    SessionResumeNotice, SessionStore, StoredSession, StoredSessionProfile, StoredSessionState,
};
use agent_core::{
    apply_runtime_config_value, combine_additional_contexts,
    context_compress_requested_topic_event, create_memory_dir, default_memory_dir,
    discover_work_instruction_candidates, is_model_rate_limited_error,
    load_workspace_dirs_from_path, model_service_config_from_sources_allow_missing_api_key,
    resolve_memory_dir, runtime_config_menu_report, validate_api_key,
    work_instruction_load_report_selected, work_instruction_load_request_selected,
    work_instruction_mode_from_sources, AgentCore, BashApprovalMode, CoreSessionWorkerWorkspace,
    HostDecision, HostDecisionRequest, HttpModelClient, InterfacePreferences, ModelClient,
    ModelServiceConfig, ModelServiceConfigSource, ResponseProtocolKind, RuntimeDataLayout,
    SessionToolRepo, TimerSpec, ToolDetail, ToolSummary, TopicReply, TurnProjection,
    WorkInstructionLoadMode, WorkInstructionLoadStatus, CORE_TOPIC_ACTION,
    CORE_TOPIC_CONTEXT_COMPRESS, CORE_TOPIC_MAILBOX, CORE_TOPIC_MODEL_ENDPOINT_FAILOVER,
    CORE_TOPIC_MODEL_REPAIR, CORE_TOPIC_MODEL_RESPONSE, CORE_TOPIC_RUNTIME_ROOT_REPAIR_HELP,
    CORE_TOPIC_TIMER, CORE_TOPIC_TOOLGEN, CORE_TOPIC_USER_APPROVAL_REQUEST,
    CORE_TOPIC_WORK_INSTRUCTION_LOAD,
};
use agent_core::{
    capability::CapabilityRegistry, rolling_file_store::RollingCapacity, self_tool::SelfToolPaths,
    tool_jobs::FileToolJobStore,
};
use axum::{
    extract::{
        ws::{WebSocket, WebSocketUpgrade},
        ConnectInfo, Multipart, Query, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
#[cfg(test)]
use command_dedup::COMMAND_DEDUP_CAPACITY;
use command_dedup::{CommandDedupCache, CommandDedupState, MAX_COMMAND_DEDUP_RESULT_BYTES};
use command_lane::TicketCommandLane;
#[cfg(test)]
use desktop_launch::{browser_auto_open_allowed_for, browser_command};
use desktop_launch::{open_browser, open_directory_in_terminal, should_auto_open_browser};
use mem_maintenance::*;

// Bind the persisted key to the typed field, including same-value updates.
macro_rules! set_explicit {
    ($settings:ident, $field:ident, $value:expr) => {{
        $settings.$field = $value;
        $settings.mark_explicit(stringify!($field));
    }};
}
use model_endpoint_import::{
    scan_model_endpoint_imports, ModelEndpointImportCandidate, ModelEndpointImportCandidateReport,
    MAX_MODEL_ENDPOINT_IMPORT_CANDIDATES,
};
use self_upgrade::{SharedUpgradeRuntime, UpgradePhase};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use session_model_telemetry::{
    restore_session_model_telemetry, SessionModelTelemetryState, WebModelTelemetry,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::{IsTerminal, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
#[cfg(test)]
use timem_http_websocket::apply_browser_security_headers;
use timem_http_websocket::{
    build_browser_router, request_origin_allowed, split_json_websocket, BrowserRouteHandlers,
    InboundJson, JsonWebSocketSender, NextTurnIntentQueue, ProjectionApplyResult,
    TurnProjectionCache, VersionedTurnProjection,
};
use timem_session::{
    message_queue::{
        MessageQueueBlockReason, MessageQueueProjection, SessionMessageQueue,
        SessionMessageQueueError,
    },
    CoreSessionWorkerEvent, CoreSessionWorkerHandle, CoreSessionWorkerLifecycleState,
    CoreSessionWorkerManager, ToolGenRequest,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{broadcast, mpsc as tokio_mpsc, oneshot, Notify},
    time::{sleep, timeout, Instant},
};
use websocket_delivery::{command_ack, finish_command_dedup};
#[cfg(test)]
use websocket_delivery::{
    command_lane, execute_browser_command, reserve_command_dedup, run_ordered_blocking_queue,
};

include!(concat!(env!("OUT_DIR"), "/embedded_web_assets.rs"));

const MAX_NEXT_TURN_INTENTS: usize = 128;
const MAX_NEXT_TURN_INTENT_FILE_BYTES: u64 = 64 * 1024 * 1024;

const STATIC_PROMPT: &str = include_str!("../../../resources/system_prompt/system_prompt.md");
const PORT_START: u16 = 12_345;
const PORT_END: u16 = 23_456;
const DEFAULT_MEM_PREFERRED_PORT: u16 = 13_764;
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(40);
const EVENT_CHANNEL_CAPACITY: usize = 256;
const TIMER_SCHEDULER_INTERVAL: Duration = Duration::from_millis(500);
const TEMPORARY_MAINTENANCE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const TEMPORARY_MAINTENANCE_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(15 * 60);
const TEMPORARY_MAINTENANCE_BUSY_RETRY_INTERVAL: Duration = Duration::from_secs(60);
/// Rolling eviction cadence for conversation history. The idle-only pass
/// cannot serve a long-running multi-agent workload, so history is also
/// trimmed on this cadence while sessions keep working.
const CONVERSATION_ROLLING_INTERVAL: Duration = Duration::from_secs(60);
// Cap on concurrent session-restore worker threads.
const SESSION_RESTORE_WORKERS: usize = 3;

// Restore only the most recent slice of history for the initial snapshot;
// earlier turns load lazily via the history_page command while scrolling.
const SESSION_HISTORY_PAGE_LIMIT: usize = 30;
/// Turns per chat-library jump window (`session_turn_locate`); matches the
/// Web client's stored-history page size so the merged page stays bounded.
const STORED_HISTORY_PAGE_SIZE: usize = 50;
const DEFAULT_MEM_TEMPORARY_RETENTION_DAYS: u16 = 5;
const MEM_CAPACITY_32_MB: u64 = 32 * 1024 * 1024;
const MEM_CAPACITY_64_MB: u64 = 64 * 1024 * 1024;
const MEM_CAPACITY_128_MB: u64 = 128 * 1024 * 1024;
const MEM_CAPACITY_256_MB: u64 = 256 * 1024 * 1024;
const MEM_CAPACITY_512_MB: u64 = 512 * 1024 * 1024;
const MEM_CAPACITY_1_GB: u64 = 1024 * 1024 * 1024;
const MEM_CAPACITY_5_GB: u64 = 5 * 1024 * 1024 * 1024;
const MEM_CAPACITY_20_GB: u64 = 20 * 1024 * 1024 * 1024;
const MILLIS_PER_DAY: i64 = 24 * 60 * 60 * 1_000;
const MAX_MEM_TEMPORARY_SCAN_ENTRIES: usize = 20_000;
const MAX_MEM_TEMPORARY_SCAN_DEPTH: usize = 32;
const MAX_MEM_TEMPORARY_ITEMS: usize = 100;
const MAX_SESSION_MESSAGES: usize = 2_000;
const MAX_SESSION_TURNS: usize = 200;
const MAX_TURN_USER_ENTRIES: usize = 200;
pub(crate) const MAX_UPLOAD_BYTES: usize = 20 * 1024 * 1024;
/// Hard cap for a persisted per-session prompt context snapshot. When the
/// serialized snapshot exceeds it, the context is not restored after restart
/// (the session starts from an empty dynamic context instead of failing).
const MAX_PROMPT_CONTEXT_SNAPSHOT_BYTES: u64 = 16 * 1024 * 1024;
/// Prefix on errors raised after the server has served, i.e. during graceful
/// shutdown. Lets the entry point distinguish them from startup failures.
pub const SHUTDOWN_PHASE_ERROR_PREFIX: &str = "graceful_shutdown_error:";
const MAX_SESSION_UPLOADS: usize = 20;
const MAX_BROWSER_COMMAND_BYTES: usize = 1024 * 1024;
/// Settings PUT body: the previous list and the new list, each within the
/// binding byte budget, plus field names and the epoch. Larger bodies are
/// refused before parsing; a legitimate list never reaches this.
fn external_access_settings_body_limit() -> usize {
    2 * agent_core::session_store::MAX_FEISHU_BINDINGS_BYTES + 1024
}
const BROWSER_COMMAND_QUEUE_CAPACITY: usize = 32;
const MAX_COMMAND_ID_BYTES: usize = 256;
const MAX_MODEL_ENDPOINT_DELETE_IDS: usize = 100;
const MAX_MODEL_ENDPOINT_CHAIN: usize = 20;
/// A rate-limited endpoint is skipped when selecting the active chain endpoint.
const MODEL_ENDPOINT_RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(30 * 60);
/// Background scan cadence for endpoints marked rate-limited long ago.
const MODEL_ENDPOINT_HEALTH_SCAN_INTERVAL: Duration = Duration::from_secs(60);
/// Endpoints unavailable for at least this long are probed proactively so a
/// recovered endpoint drops its stale rate-limited state within minutes.
const MODEL_ENDPOINT_AUTO_PROBE_AFTER: Duration = Duration::from_secs(5 * 60);
/// Session env keys fully owned by the currently selected model endpoint.
const ENDPOINT_OWNED_ENV_KEYS: [&str; 11] = [
    "TIMEM_MODEL",
    "TIMEM_API_PROTOCOL",
    "TIMEM_RESPONSE_PROTOCOL",
    "TIMEM_BASE_URL",
    "TIMEM_MAX_LLM_INPUT",
    "TIMEM_MAX_LLM_OUTPUT",
    "TIMEM_MODEL_CATALOG_ID",
    "TIMEM_MODEL_REQUIREMENTS",
    "TIMEM_ENABLE_THINKING",
    "TIMEM_REASONING_EFFORT",
    "TIMEM_STREAM",
];
/// Route-affinity header. When an endpoint already carries this header, the
/// Host replaces its value with a stable per-Session key so one conversation
/// keeps the same upstream route across rounds and model upgrades.
const SESSION_STICKY_HEADER: &str = "X-Sticky-Key";
const WORK_INSTRUCTION_DECISION_TIMEOUT: Duration = Duration::from_secs(30);
const INSTANCE_HANDOFF_TIMEOUT: Duration = Duration::from_secs(3);
const INSTANCE_HANDOFF_POLL_INTERVAL: Duration = Duration::from_millis(50);
const INSTANCE_HEALTH_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_INSTANCE_HEALTH_RESPONSE_BYTES: u64 = 16 * 1024;
static NEXT_WEB_ID: AtomicU64 = AtomicU64::new(1);

type SemanticEventDelivery = OrderedEventDelivery<WireEvent>;

#[derive(Clone)]
struct AppState {
    token: String,
    listen_port: std::sync::Arc<std::sync::atomic::AtomicU16>,
    session_restore_in_progress: std::sync::Arc<std::sync::atomic::AtomicBool>,
    public_access: bool,
    manager: Arc<Mutex<CoreSessionWorkerManager>>,
    template: Arc<WorkerTemplate>,
    mem: Arc<Mutex<WebMemState>>,
    model_endpoint_imports: Arc<Mutex<Vec<ModelEndpointImportCandidate>>>,
    /// In-memory availability state per model endpoint. Never persisted: a
    /// process restart gives every endpoint a clean slate.
    model_endpoint_health: Arc<Mutex<BTreeMap<String, ModelEndpointHealthState>>>,
    events: broadcast::Sender<WireEvent>,
    // Creation and rename use different command lanes. Serialize only name
    // writers, without holding the session table across creation I/O.
    agent_name_gate: Arc<Mutex<()>>,
    sessions: Arc<Mutex<BTreeMap<String, WebSession>>>,
    /// 客户端上报的会话选中时间（ms）。仅视图排序元数据——供快照 LRU 排序与
    /// turns 预算使用，绝不承载领域状态；持久化为 mem 目录下的有界 JSON。
    session_view_focus: Arc<Mutex<BTreeMap<String, u64>>>,
    choices: Arc<Mutex<timem_session::choice::Choices>>,
    command_dedup: Arc<Mutex<CommandDedupCache>>,
    semantic_delivery: Arc<SemanticEventDelivery>,
    web_instance: Arc<Mutex<WebInstanceLease>>,
    web_instance_registration: Arc<Mutex<Option<WebInstanceRegistration>>>,
    command_lanes: Arc<Mutex<HashMap<String, Arc<TicketCommandLane>>>>,
    command_global_barrier: Arc<RwLock<()>>,
    mem_epoch: Arc<RwLock<u64>>,
    agent_api: Arc<agent_api::AgentApi>,
    external_access: Arc<external_access::Runtime>,
    debug: Option<Arc<DebugStore>>,
    runtime_log: RuntimeLog,
    lifecycle_diagnostics: LifecycleDiagnostics,
    /// Local time label captured at process start; used by the session resume
    /// notice so it reports the actual restart moment, not the turn moment.
    runtime_started_at: String,
    upgrade: SharedUpgradeRuntime,
    /// Fired by the upgrade restart endpoint; wakes the graceful shutdown
    /// path so the replacement process can take over the listener and lease.
    restart_notify: Arc<Notify>,
    /// Original launch arguments reused for the replacement process.
    restart_args: Arc<Vec<String>>,
    /// Public access token forwarded to the replacement process so browser
    /// URLs keep working across an upgrade restart.
    restart_public_token: Option<String>,
    mem_mail_runtime: Arc<MemMailRuntime>,
    mailbox_state_cache: Arc<Mutex<HashMap<PathBuf, CachedMailboxState>>>,
    /// Mail ids whose read receipt is being folded into the send action
    /// result. mailbox_tick suppresses their terminal notice while watched,
    /// so the receipt is not delivered twice.
    mailbox_send_receipt_watch: Arc<Mutex<BTreeSet<(String, String)>>>,
    // Serializes mailbox index read/modify/write; never held during the fast-read wait.
    mailbox_mutation: Arc<Mutex<()>>,
    /// Per-session send lanes: mailbox send handling waits synchronously for
    /// the fast-read receipt window off the bridge loop. Cross-session sends
    /// run in parallel (mailbox state files are per-session), while
    /// same-session sends stay serialized because they share one state file.
    mailbox_send_lane_locks: Arc<Mutex<HashMap<String, Arc<std::sync::Mutex<()>>>>>,
    /// Latest monitor sweep shared by every `session_resource_usage_query`:
    /// browser tabs (Insights panel, header chip) read one kernel-level
    /// sample per 2s sweep instead of each re-reading cgroupfs and /proc.
    resource_samples: Arc<session_resource_monitor::ResourceSampleCache>,
    /// Short-lived capability links for read-only local-file previews.
    file_previews: Arc<file_preview::FilePreviewLinks>,
}

#[derive(Default)]
struct MemMailRuntime {
    io_lock: Mutex<()>,
    usage_bytes: AtomicU64,
    usage_files: AtomicU64,
    usage_root: Mutex<Option<PathBuf>>,
    usage_initialized: std::sync::atomic::AtomicBool,
    next_maintenance_ms: AtomicU64,
    next_capacity_maintenance_ms: AtomicU64,
    maintenance_runs: AtomicU64,
    reclaimed_files: AtomicU64,
    reclaimed_bytes: AtomicU64,
    capacity_rejections: AtomicU64,
    index_loads: AtomicU64,
    index_saves: AtomicU64,
    body_reads: AtomicU64,
    body_writes: AtomicU64,
    /// Blocks evicted since the last mailbox tick. A tick drains this to drop
    /// entries it had already loaded into memory before the eviction.
    evicted_ids: Mutex<HashSet<String>>,
}

#[derive(Clone)]
struct WorkerTemplate {
    settings: Arc<Mutex<RuntimeSettings>>,
    data_dir: PathBuf,
    initial_space: String,
    env: BTreeMap<String, String>,
    current_dir: PathBuf,
    workspace_dirs: Vec<PathBuf>,
    reminder_tips_config: agent_core::ReminderTipsConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ModelEndpointHealthState {
    /// When the endpoint last answered with a rate-limit/quota error.
    rate_limited_since_ms: Option<u128>,
    /// An availability probe is currently in flight for this endpoint.
    probing: bool,
    /// When the last availability probe finished, regardless of its result.
    /// Transport errors leave the judgement unchanged, so the automatic
    /// re-probe cadence is anchored here instead of retrying every scan tick.
    last_probe_ms: Option<u128>,
}

#[derive(Debug, Clone)]
struct WebMemState {
    space: String,
    layout: RuntimeDataLayout,
    session_store: SessionStore,
    mcp_store: McpStore,
    mcp_runtime: McpRuntime,
    mcp_configs: Vec<McpServerConfig>,
    mcp_reports: BTreeMap<String, McpServerReport>,
    model_endpoints: Vec<ModelEndpointConfig>,
    role_library: WorkerRoleLibrary,
    session_groups: Vec<SessionGroup>,
    settings: ManagedMemSettings,
    temporary_maintenance: TemporaryMaintenanceRuntimeState,
}

impl WebMemState {
    #[cfg(test)]
    fn new(data_dir: PathBuf, space: String) -> Result<Self, String> {
        Self::new_with_debug_defaults(data_dir, space, false)
    }

    fn new_with_debug_defaults(
        data_dir: PathBuf,
        space: String,
        debug: bool,
    ) -> Result<Self, String> {
        let layout = if Path::new(&space).is_absolute() {
            let memory_dir = validate_web_mem_directory(Path::new(&space))?;
            create_memory_dir(&memory_dir)?;
            RuntimeDataLayout::from_memory_dir(data_dir, &memory_dir)
        } else {
            validate_web_space_name(&space)?;
            RuntimeDataLayout::new(data_dir, space.clone())
        };
        let mcp_store = McpStore::new(layout.memory_dir());
        let mcp_configs = load_mcp_configs_resilient(&mcp_store)?;
        let role_library = load_role_library_resilient(&role_library_path(&layout.memory_dir()))?;
        let model_endpoints = load_model_endpoints_resilient(&layout.memory_dir())?;
        let session_groups = load_session_groups(&layout.memory_dir())?;
        let settings = load_web_mem_settings(&layout.memory_dir(), debug)?;
        let temporary_maintenance = load_temporary_maintenance_runtime_state(&layout.memory_dir())?;
        let session_store = SessionStore::new(layout.memory_dir());
        Ok(Self {
            space,
            session_store,
            mcp_store,
            mcp_runtime: McpRuntime::default(),
            mcp_configs,
            mcp_reports: BTreeMap::new(),
            model_endpoints,
            role_library,
            session_groups,
            settings,
            temporary_maintenance,
            layout,
        })
    }

    fn from_directory_with_debug_defaults(
        path: impl AsRef<Path>,
        debug: bool,
    ) -> Result<Self, String> {
        let path = validate_web_mem_directory(path.as_ref())?;
        Self::new_with_debug_defaults(path.clone(), path.display().to_string(), debug)
    }

    fn info(&self) -> WebMemInfo {
        WebMemInfo {
            space: self.space.clone(),
            data_dir: absolute_path(self.layout.data_root()).display().to_string(),
            space_dir: absolute_path(self.layout.space_dir()).display().to_string(),
            memory_dir: absolute_path(self.layout.memory_dir())
                .display()
                .to_string(),
            temporary_retention_days: self.settings.temporary_retention_days,
            temporary_capacity_bytes: self.settings.temporary_capacity_bytes,
            conversation_capacity_bytes: self.settings.conversation_capacity_bytes,
            mailbox_capacity_bytes: self.settings.mailbox_capacity_bytes,
            model_tool_result_bytes: self.settings.model_tool_result_bytes,
            context_compress_threshold_percent: self.settings.context_compress_threshold_percent,
            include_reasoning_in_context: self.settings.include_reasoning_in_context,
            restore_prompt_context_on_startup: self.settings.restore_prompt_context_on_startup,
            system_cpu_cap_percent: self.settings.system_cpu_cap_percent,
            system_mem_cap_percent: self.settings.system_mem_cap_percent,
            system_cpu_cap_enabled: self.settings.system_cpu_cap_enabled,
            system_mem_cap_enabled: self.settings.system_mem_cap_enabled,
            resource_caps: resource_caps_projection(&self.settings),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ModelEndpointConfig {
    #[serde(default)]
    catalog_id: Option<String>,
    #[serde(default)]
    requirements: agent_core::model_requirements::EndpointRequirements,
    id: String,
    name: String,
    model: String,
    api_protocol: String,
    response_protocol: String,
    base_url: String,
    #[serde(default = "default_endpoint_max_input_tokens")]
    max_llm_input_tokens: u32,
    #[serde(default = "default_endpoint_max_output_tokens")]
    max_llm_output_tokens: u32,
    #[serde(default)]
    stream: bool,
    api_key: String,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    #[serde(default)]
    request_fields: BTreeMap<String, Value>,
    #[serde(default)]
    allow_cross_origin_redirects: bool,
    #[serde(default)]
    private_ca_pem: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default = "default_true")]
    function_calling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capability_probe: Option<agent_core::PersistedCapabilityProbe>,
    /// User preference: prefer the provider's native compaction. The UI only
    /// offers it once the endpoint demonstrated the capability.
    #[serde(default = "default_true")]
    native_compaction: bool,
    /// Core's durable probe result for the current endpoint identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_compaction_observation: Option<agent_core::NativeCompactionObservation>,
}

fn default_true() -> bool {
    true
}

fn default_endpoint_max_input_tokens() -> u32 {
    100_000
}

fn default_endpoint_max_output_tokens() -> u32 {
    10_000
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct ModelEndpointReport {
    #[serde(default)]
    catalog_id: Option<String>,
    #[serde(default)]
    requirements: agent_core::model_requirements::EndpointRequirements,
    id: String,
    name: String,
    model: String,
    api_protocol: String,
    response_protocol: String,
    base_url: String,
    max_llm_input_tokens: u32,
    max_llm_output_tokens: u32,
    stream: bool,
    api_key_configured: bool,
    http_headers: BTreeMap<String, String>,
    request_fields: BTreeMap<String, Value>,
    allow_cross_origin_redirects: bool,
    private_ca_configured: bool,
    reasoning_effort: Option<String>,
    function_calling: bool,
    native_compaction: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_compaction_observation: Option<agent_core::NativeCompactionObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate_limited_since_ms: Option<u128>,
    #[serde(default, skip_serializing_if = "is_false")]
    probing: bool,
}

impl From<&ModelEndpointConfig> for ModelEndpointReport {
    fn from(endpoint: &ModelEndpointConfig) -> Self {
        Self {
            catalog_id: endpoint.catalog_id.clone(),
            requirements: endpoint.requirements.clone(),
            id: endpoint.id.clone(),
            name: endpoint.name.clone(),
            model: endpoint.model.clone(),
            api_protocol: endpoint.api_protocol.clone(),
            response_protocol: endpoint.response_protocol.clone(),
            base_url: endpoint.base_url.clone(),
            max_llm_input_tokens: endpoint.max_llm_input_tokens,
            max_llm_output_tokens: endpoint.max_llm_output_tokens,
            stream: endpoint.stream,
            api_key_configured: !endpoint.api_key.is_empty(),
            http_headers: endpoint
                .http_headers
                .keys()
                .map(|name| (name.clone(), "****".to_string()))
                .collect(),
            request_fields: endpoint
                .request_fields
                .keys()
                .map(|name| (name.clone(), Value::String("****".to_string())))
                .collect(),
            allow_cross_origin_redirects: endpoint.allow_cross_origin_redirects,
            private_ca_configured: !endpoint.private_ca_pem.is_empty(),
            reasoning_effort: endpoint.reasoning_effort.clone(),
            function_calling: endpoint.function_calling,
            native_compaction: endpoint.native_compaction,
            // A record for another identity says nothing about this endpoint.
            native_compaction_observation: endpoint.native_compaction_observation.clone().filter(
                |observation| {
                    observation.identity
                        == agent_core::native_compaction_identity_parts(
                            &endpoint.api_protocol,
                            &endpoint.base_url,
                            &endpoint.model,
                        )
                },
            ),
            rate_limited_since_ms: None,
            probing: false,
        }
    }
}

fn model_endpoints_path(memory_dir: &Path) -> PathBuf {
    memory_dir.join("model_endpoints.json")
}

const MODEL_ENDPOINTS_README: &str = include_str!("../../../resources/model_endpoints.README.txt");

fn model_endpoints_readme_path(memory_dir: &Path) -> PathBuf {
    memory_dir.join("model_endpoints.README.txt")
}

fn ensure_model_endpoints_readme(memory_dir: &Path) {
    let path = model_endpoints_readme_path(memory_dir);
    if path.exists() {
        return;
    }
    // Best-effort self-describing note next to the store; never fail the save.
    let _ = std::fs::write(&path, MODEL_ENDPOINTS_README);
}

fn load_model_endpoints_resilient(memory_dir: &Path) -> Result<Vec<ModelEndpointConfig>, String> {
    let path = model_endpoints_path(memory_dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("model_endpoint_store_read_failed:{error}"))?;
    match serde_json::from_str::<Vec<ModelEndpointConfig>>(&raw) {
        Ok(mut endpoints) => {
            for endpoint in &mut endpoints {
                // Read-time normalization only (the file is not rewritten):
                // an unknown id, or one naming a different model than this
                // endpoint sends, is treated as absent so the Core and the UI
                // read this endpoint's own facts.
                endpoint.catalog_id = agent_core::model_catalog::consistent_id(
                    endpoint.catalog_id.as_deref(),
                    endpoint.requirements.version,
                    endpoint.requirements.provider.as_deref(),
                    &endpoint.model,
                );
            }
            Ok(endpoints)
        }
        Err(error) => {
            let backup =
                backup_and_replace_corrupt_state(&path, b"[]\n", "model-endpoints-corrupt-backup")?;
            eprintln!(
                "[timem_web_warning] model_endpoint_corruption_quarantined error={error} backup={}",
                backup.display()
            );
            Ok(Vec::new())
        }
    }
}

fn save_model_endpoints(
    memory_dir: &Path,
    endpoints: &[ModelEndpointConfig],
) -> Result<(), String> {
    let path = model_endpoints_path(memory_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("model_endpoint_store_dir_failed:{error}"))?;
    }
    ensure_model_endpoints_readme(memory_dir);
    let temporary = path.with_extension("json.tmp");
    let raw = serde_json::to_vec_pretty(endpoints)
        .map_err(|error| format!("model_endpoint_store_serialize_failed:{error}"))?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| format!("model_endpoint_store_open_failed:{error}"))?;
    file.write_all(&raw)
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("model_endpoint_store_write_failed:{error}"))?;
    std::fs::rename(&temporary, &path)
        .map_err(|error| format!("model_endpoint_store_replace_failed:{error}"))
}

fn load_mcp_configs_resilient(mcp_store: &McpStore) -> Result<Vec<McpServerConfig>, String> {
    match mcp_store.list() {
        Ok(configs) => Ok(configs),
        Err(error) if error.starts_with("mcp_store_parse_failed:") => {
            let backup = backup_and_replace_corrupt_state(
                mcp_store.file(),
                b"[]\n",
                "mcp-config-corrupt-backup",
            )?;
            eprintln!(
                "[timem_web_warning] mcp_config_corruption_quarantined error={error} backup={}",
                backup.display()
            );
            mcp_store.list()
        }
        Err(error) => Err(error),
    }
}

fn load_role_library_resilient(path: &Path) -> Result<WorkerRoleLibrary, String> {
    match load_role_library(path) {
        Ok(library) => Ok(library),
        Err(error) if worker_role_error_is_recoverable(&error) => {
            let recovered = std::fs::metadata(path)
                .ok()
                .filter(|metadata| metadata.is_file() && metadata.len() <= MAX_ROLE_FILE_BYTES)
                .and_then(|_| std::fs::read(path).ok())
                .map(|original| recover_role_library(&original))
                .unwrap_or_default();
            let replacement = serde_json::to_vec_pretty(&recovered).map_err(|serialize_error| {
                format!("worker_role_recovery_serialize_failed:{serialize_error}")
            })?;
            let backup = quarantine_and_replace_corrupt_state(
                path,
                &replacement,
                "worker-roles-corrupt-backup",
            )
            .map_err(|repair_error| {
                format!(
                    "Worker role data is invalid ({error}) and automatic recovery failed ({repair_error}). Fix permissions or free disk space, then move {} aside and restart. The original file must be preserved for manual recovery.",
                    path.display()
                )
            })?;
            eprintln!(
                "[timem_web_warning] worker_role_corruption_repaired error={error} recovered_roles={} recovered_groups={} backup={}",
                recovered.roles.len(),
                recovered.groups.len(),
                backup.display()
            );
            Ok(recovered)
        }
        Err(error) => Err(format!(
            "Worker role data could not be read ({error}). Timem did not modify {}. Fix file permissions or storage access and restart.",
            path.display()
        )),
    }
}

fn worker_role_error_is_recoverable(error: &str) -> bool {
    error == "worker_role_store_parse_failed"
        || error == "worker_role_store_invalid"
        || error.starts_with("worker_role_id_")
        || error.starts_with("worker_role_name_")
        || error.starts_with("worker_role_description_")
        || error.starts_with("worker_role_group_")
        || error == "worker_role_limit_reached"
}

#[derive(Debug, Clone)]
struct RuntimeSettings {
    config: ModelServiceConfig,
    bash_approval_mode: BashApprovalMode,
    work_instruction_mode: WorkInstructionLoadMode,
    include_reasoning_in_context: bool,
    max_rounds: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct RestartCwdDecision {
    runtime_cwd: String,
    session_cwd: String,
    session_cwd_available: bool,
    /// Canonical filesystem path retained separately from its browser-facing
    /// representation. Windows canonicalization may add a `\\?\` namespace
    /// prefix that is valid internally but should not leak into ordinary UI.
    #[serde(skip)]
    runtime_cwd_path: PathBuf,
}

/// Host-authoritative scheduled timer. `spec` carries the Core-owned
/// semantics (prompt, mode, schedule description); the remaining fields are
/// Host scheduling state persisted in the session's timers.json.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct WebTimer {
    #[serde(flatten)]
    spec: TimerSpec,
    created_at_ms: u128,
    #[serde(default = "default_true")]
    enabled: bool,
    /// Wall-clock ms of the next scheduled fire; recomputed from the spec
    /// when the timer is (re)created.
    next_fire_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_fired_ms: Option<u128>,
    /// Why the runtime parked (auto-disabled) this timer after a failed
    /// delivery. None for user-paused timers; cleared on re-enable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parked_reason: Option<String>,
}

/// One discovered ecosystem instruction candidate in the resident-context
/// picker. `path` is the authoritative selection key; `selected` mirrors the
/// Host-side per-session selection.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct WebWorkInstructionFileView {
    path: String,
    filename: String,
    directory: String,
    source: String,
    selected: bool,
    /// Bytes of the file on disk at projection time; 0 when it cannot be read.
    size_bytes: u64,
}

/// Host projection of the resident-context file list for one session:
/// discovered Claude/Codex-compatible candidates plus the always-resident
/// session work file pointer.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct WebWorkInstructionView {
    mode: String,
    files: Vec<WebWorkInstructionFileView>,
    session_work_file: String,
    /// Bytes of the always-resident session work file; 0 before it is created.
    session_work_file_size_bytes: u64,
}

impl Default for WebWorkInstructionView {
    fn default() -> Self {
        Self {
            mode: agent_core::work_instruction_mode_label(WorkInstructionLoadMode::Silent)
                .to_string(),
            files: Vec::new(),
            session_work_file: String::new(),
            session_work_file_size_bytes: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct WebSession {
    session_id: String,
    created_at_ms: i64,
    /// Only on projections that omit turns. A sidebar must not load history or
    /// use the transport's view-focus LRU to place a session by activity.
    #[serde(skip_serializing_if = "Option::is_none")]
    omitted_turn_activity_at_ms: Option<u128>,
    display_name: String,
    group_id: Option<String>,
    ordinal: u32,
    state: String,
    #[serde(serialize_with = "serialize_path_for_user_display")]
    current_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart_cwd_decision: Option<RestartCwdDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_dir: Option<String>,
    max_llm_input_tokens: u32,
    tools: Vec<ToolSummary>,
    mcp_server_ids: Vec<String>,
    /// False while the Session still follows the MEM default MCP selection.
    mcp_selection_customized: bool,
    #[serde(skip)]
    mcp_config_revision: u64,
    #[serde(skip)]
    applied_mcp_config_revision: u64,
    #[serde(skip)]
    preview_throttle: response_preview::PreviewThrottleState,
    runtime_profile: WebSessionRuntimeProfile,
    #[serde(skip)]
    user_system_prompt: String,
    #[serde(skip)]
    external_access: agent_core::session_store::ExternalAccessSettings,
    // Process-local grant identity. Rotate on every effective switch so a
    // request waiting for its body or lane cannot cross a revoke/regrant.
    #[serde(skip)]
    file_generation: Arc<()>,
    // Effective Host projection only. A saved Feishu profile is not a listener.
    // The per-channel projection the sidebar shows; `accepts_external_input`
    // is its "any channel" bit, kept for older clients.
    external_input: external_access::ExternalInputProjection,
    accepts_external_input: bool,
    contexts: Vec<WebContext>,
    workers: Vec<WebWorker>,
    active_context_id: String,
    primary_worker_id: String,
    attachments: Vec<WebAttachment>,
    roles: Vec<WorkerRole>,
    #[serde(skip)]
    consumed_attachment_ids: BTreeSet<String>,
    messages: Vec<WebChatMessage>,
    turns: Vec<WebTurn>,
    /// 仅传输投影：恢复期间或超出 Hello 预算时可省略 turns，经 `session_turns_load`
    /// 取回；权威内存会话中恒为 false。
    #[serde(skip_serializing_if = "is_false")]
    turns_omitted: bool,
    history_before_cursor: Option<String>,
    history_has_more: bool,
    #[serde(skip)]
    resume_notice_pending: bool,
    active_turn_id: Option<String>,
    /// The current pending/active Turn after a cancel command has been accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    cancelling_turn_id: Option<String>,
    /// A durable Host intent that has not yet emitted Core TurnStarted.
    /// This is routing metadata, not live working state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_turn_id: Option<String>,
    /// Latest complete Core-owned lifecycle projection. Pod caches and delivers
    /// this value but never reconstructs it from worker or topic events.
    turn_projection: TurnProjectionCache,
    /// Active long-task memo text (core.memo topic). None when no memo is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    active_memo: Option<String>,
    /// Host-authoritative timers (user + model created), persisted in the
    /// session's own timers.json and fired by the timer scheduler.
    timers: Vec<WebTimer>,
    /// Wall-clock ms of the latest explicit context clear; usage events at or
    /// before it must not feed the ctx meter.
    #[serde(skip_serializing_if = "Option::is_none")]
    context_cleared_at_ms: Option<u128>,
    telemetry_reset_at_ms: Option<u128>,
    /// Host-authoritative whole-history model telemetry projection. Derived
    /// from the complete retained history rather than the slimmed snapshot
    /// event window, so Session Insights never samples only the turn tail.
    model_telemetry: SessionModelTelemetryState,
    /// Memo text saved in the restored prompt-context snapshot. A restart
    /// makes the memo inactive; this value only feeds the resume notice.
    #[serde(skip)]
    previous_memo_for_notice: Option<String>,
    message_queue: SessionMessageQueue<WebNextTurnPayload>,
    #[serde(skip)]
    pending_completion_message_id: Option<String>,
    #[serde(skip)]
    pending_unconsumed_supplements: Vec<timem_session::UnconsumedSupplement>,
    #[serde(skip)]
    reported_session_working_worker_count: Option<usize>,
    /// Prompt-token baseline restored from the persisted context snapshot.
    /// The ctx meter shows this until the new runtime instance produces its
    /// first real model usage, so a restored context does not read as 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    restored_context_prompt_tokens: Option<u32>,
    #[serde(skip)]
    work_instruction_allowed: Option<bool>,
    #[serde(skip)]
    pending_work_instruction_turn: Option<PendingWorkInstructionTurn>,
    /// Host-authoritative per-file resident selection over discovered
    /// ecosystem instruction candidates. `None` keeps every discovered file,
    /// preserving the pre-selection loading behavior; an explicit selection
    /// (including an empty one) is honored verbatim after validation.
    work_instruction_selection: Option<BTreeSet<String>>,
    /// Cached candidate projection, refreshed on create, restore, popover
    /// refresh, selection updates, and loading-mode changes. Clients treat it
    /// as display state and re-request it on demand.
    work_instruction: WebWorkInstructionView,
    #[serde(skip)]
    runtime: WebSessionRuntime,
}

fn initial_mcp_revisions(server_ids: &[String]) -> (u64, u64) {
    if server_ids.is_empty() {
        (0, 0)
    } else {
        // MCP discovery may involve a slow or unavailable external process.
        // Keep the desired selection pending until the next turn boundary.
        (1, 0)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct WebContext {
    context_id: String,
    #[serde(serialize_with = "serialize_path_for_user_display")]
    current_dir: String,
    worker_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct WebWorker {
    worker_id: String,
    context_id: String,
    display_name: String,
    ordinal: u32,
    state: String,
    parent_worker_id: Option<String>,
}

#[derive(Debug, Clone)]
struct WebSessionRuntime {
    model_endpoint_id: Option<String>,
    /// Host-observed in-flight route. This is runtime-only, not a durable binding.
    active_model_endpoint_id: Option<String>,
    /// Ordered failover chain; the first entry is the user's first preference.
    model_endpoint_ids: Vec<String>,
    /// Session-only choice layered over compatible endpoint route snapshots.
    reasoning_effort_override: Option<String>,
    /// Per-endpoint session reasoning selections keyed by endpoint id; they
    /// take precedence over the session-wide override.
    endpoint_reasoning_efforts: BTreeMap<String, String>,
    /// Per-endpoint "allow automatic adjustment" switch; absent means off.
    endpoint_reasoning_auto_adjust: BTreeMap<String, bool>,
    /// Per-endpoint session input-token window overrides keyed by endpoint id.
    endpoint_max_input_tokens: BTreeMap<String, u32>,
    settings: RuntimeSettings,
    env: BTreeMap<String, String>,
    env_overrides: BTreeMap<String, String>,
    forward_compatible_cache: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct WebSessionRuntimeProfile {
    reasoning_selection_revision: u64,
    model_endpoint_id: Option<String>,
    /// Host-observed route; pending binding snapshots apply before the next model API request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_model_endpoint_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    model_endpoint_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    endpoint_reasoning_efforts: BTreeMap<String, String>,
    /// Endpoint ids whose "allow automatic adjustment" switch is on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    endpoint_reasoning_auto_adjust: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    endpoint_max_input_tokens: BTreeMap<String, u32>,
    model: String,
    api_protocol: String,
    response_protocol: String,
    base_url: String,
    timeout_secs: u64,
    max_llm_input_tokens: u32,
    max_llm_output_tokens: u32,
    stream: bool,
    max_rounds: String,
    bash_approval: String,
    work_instructions: String,
    include_reasoning_in_context: bool,
    /// True when the Agent pins its own choice: the system switch is only the
    /// default, so a restored Agent keeps an explicit choice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    include_reasoning_in_context_overridden: bool,
    api_key_configured: bool,
}

#[derive(Debug, Clone, Serialize)]
struct WebTurn {
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<Value>,
    turn_id: String,
    state: String,
    created_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    interrupted_at_ms: Option<u128>,
    user_entries: Vec<WebTurnUserEntry>,
    events: Vec<WebTurnEvent>,
    final_answer: Option<String>,
    completion: Option<Value>,
    /// True when restored/snapshot events were slimmed (256-byte string cap,
    /// core.action skeleton, snapshot tail cap). Live turns keep a full-fidelity window.
    /// Clients use this flag to pull full detail via `turn_history_page`
    /// instead of rendering `…[truncated]` previews.
    #[serde(skip_serializing_if = "is_false")]
    events_slimmed: bool,
    /// Total events this turn recorded before transport trimming. Lets clients
    /// decide whether a restored turn is cheap enough to hydrate in full; 0
    /// for live turns, which use a rolling projection instead.
    history_event_count: usize,
    /// Authoritative begin-to-end file-change summary of the turn. The host
    /// folds it as events arrive (and once from the full raw history when a
    /// turn is restored), so the client renders it instead of re-deriving the
    /// fact from an event stream that is trimmed for transport.
    #[serde(skip_serializing_if = "Option::is_none")]
    file_changes: Option<WebTurnFileChanges>,
    /// Ordered publications and direct diagrams, independent of the event tail.
    #[serde(skip_serializing_if = "WorkDiagrams::is_empty")]
    work_diagrams: WorkDiagrams,
    /// Folding state behind `file_changes`; transport-only, never serialized.
    #[serde(skip)]
    file_change_state: TurnFileChangeAccumulator,
}

/// Turn-level file-change summary. Bounded: at most `TURN_FILE_CHANGES_LIMIT`
/// paths, one bounded diff per text path, metadata only for everything else.
#[derive(Debug, Clone, Serialize, Default)]
struct WebTurnFileChanges {
    edits: Vec<WebTurnFileChange>,
    #[serde(skip_serializing_if = "is_zero_usize")]
    overflow_count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct WebTurnFileChange {
    path: String,
    op: String,
    /// Text files keep the final diff; non-text captures carry no diff at all.
    diff: Option<String>,
    added_lines: u32,
    removed_lines: u32,
    truncated: bool,
    skip_reason: Option<String>,
    /// Size at capture time: the only evidence for binary/oversized files.
    size_bytes: Option<u64>,
}

fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

/// Per-path folding state across one turn: the first non-skipped capture says
/// whether the path existed when the turn started, the last one is the end
/// state.
#[derive(Debug, Clone, Default)]
struct TurnFileChangeState {
    start_op: Option<String>,
    /// First comparable capture. When the path did not exist at the turn
    /// boundary this is the creation itself, i.e. whole-file evidence.
    opening: Option<WebTurnFileChange>,
    display: Option<WebTurnFileChange>,
}

#[derive(Debug, Clone, Default)]
struct TurnFileChangeAccumulator {
    states: Vec<TurnFileChangeState>,
    index: HashMap<String, usize>,
    /// `turn_edits` rows observed on this turn's events: the ledger's
    /// authoritative begin-to-end evidence. When present it replaces the
    /// heuristic fold above (older archives have no ledger rows).
    net: Option<WebTurnFileChanges>,
}

const TURN_FILE_CHANGES_LIMIT: usize = 128;
const TURN_FILE_CHANGE_DIFF_BYTES: usize = 1024 * 1024;

/// The `edits` array of a `core.action` topic payload, if it carries one.
fn action_event_edits(payload: &Value) -> &[Value] {
    if payload
        .get("topic")
        .and_then(|topic| topic.get("name"))
        .and_then(Value::as_str)
        != Some(CORE_TOPIC_ACTION)
    {
        return &[];
    }
    payload
        .get("payload")
        .and_then(|inner| inner.get("edits"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

impl TurnFileChangeAccumulator {
    /// Borrow the evidence before moving the event into history or its preview.
    /// An explicitly empty ledger is authoritative too.
    fn observe_payload(&mut self, payload: &Value) -> bool {
        let edits = action_event_edits(payload);
        self.observe(edits);
        if let Some(rows) = action_event_turn_edits(payload) {
            self.observe_net(rows);
            return true;
        }
        !edits.is_empty()
    }

    /// Fold one `core.action` payload's `edits` array into the turn summary.
    fn observe(&mut self, edits: &[Value]) {
        for edit in edits {
            let Some(change) = web_turn_file_change(edit) else {
                continue;
            };
            let slot = match self.index.get(&change.path) {
                Some(slot) => *slot,
                None => {
                    self.states.push(TurnFileChangeState::default());
                    self.index
                        .insert(change.path.clone(), self.states.len() - 1);
                    self.states.len() - 1
                }
            };
            let state = &mut self.states[slot];
            if change.op == "skipped" || change.op == "unchanged" {
                // Neither is a change worth summarizing: a skipped capture has
                // no comparable baseline, and an unchanged capture would add a
                // "no change" row next to real edits. The real edit recorded
                // earlier for this path is not erased by a later no-op.
                continue;
            }
            if state.start_op.is_none() {
                state.start_op = Some(change.op.clone());
            }
            if state.opening.is_none() {
                state.opening = Some(change.clone());
            }
            state.display = Some(change);
        }
    }

    fn summary(&self) -> WebTurnFileChanges {
        let mut edits = Vec::new();
        let mut overflow_count = 0usize;
        for state in &self.states {
            let Some(change) = net_turn_file_change(state) else {
                continue;
            };
            if edits.len() >= TURN_FILE_CHANGES_LIMIT {
                overflow_count += 1;
                continue;
            }
            edits.push(change);
        }
        WebTurnFileChanges {
            edits,
            overflow_count,
        }
    }

    fn observe_net(&mut self, rows: &[Value]) {
        let mut summary = web_turn_file_changes_from_rows(rows);
        self.merge_net_diffs_into(&mut summary);
        self.net = Some(summary);
    }

    /// Net ledger rows deliberately carry no diff text: the same large diff
    /// would otherwise be persisted on every action event. Attach the evidence
    /// collected from per-call `edits` so the summary card still shows it.
    fn merge_net_diffs_into(&self, summary: &mut WebTurnFileChanges) {
        for change in &mut summary.edits {
            if change.diff.is_some() {
                continue;
            }
            let Some(slot) = self.index.get(&change.path).copied() else {
                continue;
            };
            let state = &self.states[slot];
            let source = if change.op == "created" {
                state.opening.as_ref().or(state.display.as_ref())
            } else {
                state.display.as_ref().or(state.opening.as_ref())
            };
            let Some(source) = source else {
                continue;
            };
            if let Some(diff) = source.diff.as_ref() {
                change.diff = Some(diff.clone());
                change.truncated = source.truncated;
            }
        }
    }

    fn summary_if_any(&self) -> Option<WebTurnFileChanges> {
        if self.net.is_some() {
            return self.net.clone();
        }
        (!self.states.is_empty()).then(|| self.summary())
    }
}

/// The `turn_edits` array of a `core.action` topic payload, when the event
/// carries ledger rows. Presence (even empty) marks authoritative net
/// evidence: a created-then-deleted file legitimately yields no row.
fn action_event_turn_edits(payload: &Value) -> Option<&[Value]> {
    let topic = payload
        .get("topic")
        .and_then(|topic| topic.get("name"))
        .and_then(Value::as_str)?;
    // Mid-turn action events carry metadata rows; the final model response
    // carries the same net rows with the retained diff text exactly once.
    if topic != CORE_TOPIC_ACTION && topic != CORE_TOPIC_MODEL_RESPONSE {
        return None;
    }
    payload
        .get("payload")
        .and_then(|inner| inner.get("turn_edits"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

/// Clamp ledger rows into the same bounded summary shape as the fold.
fn web_turn_file_changes_from_rows(rows: &[Value]) -> WebTurnFileChanges {
    let mut edits = Vec::new();
    let mut overflow_count = 0usize;
    for row in rows {
        let Some(change) = web_turn_file_change(row) else {
            continue;
        };
        if edits.len() >= TURN_FILE_CHANGES_LIMIT {
            overflow_count += 1;
            continue;
        }
        edits.push(change);
    }
    WebTurnFileChanges {
        edits,
        overflow_count,
    }
}

fn web_turn_file_change(edit: &Value) -> Option<WebTurnFileChange> {
    let path = edit.get("path").and_then(Value::as_str)?.to_string();
    let op = edit.get("op").and_then(Value::as_str)?.to_string();
    let diff = edit
        .get("diff")
        .and_then(Value::as_str)
        .map(|text| clamp_restored_diff(text, TURN_FILE_CHANGE_DIFF_BYTES));
    let truncated = edit
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || diff.as_ref().is_some_and(|(_, cut)| *cut);
    Some(WebTurnFileChange {
        path,
        op,
        diff: diff.map(|(text, _)| text),
        added_lines: edit.get("added_lines").and_then(Value::as_u64).unwrap_or(0) as u32,
        removed_lines: edit
            .get("removed_lines")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        truncated,
        skip_reason: edit
            .get("skip_reason")
            .and_then(Value::as_str)
            .map(str::to_string),
        size_bytes: edit.get("size_bytes").and_then(Value::as_u64),
    })
}

/// Net begin-to-end change of one path. A path created and deleted inside the
/// same turn never existed at either boundary, so it is dropped instead of
/// leaving a misleading row behind.
fn net_turn_file_change(state: &TurnFileChangeState) -> Option<WebTurnFileChange> {
    let mut change = state.display.clone()?;
    let start_existed = state.start_op.as_deref() != Some("created");
    let end_existed = change.op != "deleted";
    if !start_existed && !end_existed {
        return None;
    }
    if !start_existed {
        // The row reads "created", so its +/− must describe the whole new file.
        // The last capture can be a later in-turn touch (formatter, codemod) whose
        // delta is meaningless next to a created file: a 428-line file formatted
        // afterwards would otherwise claim "+9 −2". Keep the creation capture as
        // the diff/count evidence.
        if let Some(opening) = state.opening.as_ref() {
            change.diff = opening.diff.clone();
            change.added_lines = opening.added_lines;
            change.removed_lines = opening.removed_lines;
            change.truncated = opening.truncated;
            change.size_bytes = opening.size_bytes;
        }
        change.op = "created".to_string();
    } else if change.op == "created" {
        change.op = "modified".to_string();
    }
    Some(change)
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WebNextTurnPayload {
    // Live explicit Send after Stop; never replay this intent after restart.
    #[serde(skip)]
    send_after_cancel: bool,
    turn_id: String,
    created_at_ms: u128,
    text: String,
    attachments: Vec<WebAttachment>,
    worker_roles: Vec<WorkerRole>,
    /// Timer queue entry's wall-clock retry deadline. A positive
    /// `queue_timeout_minutes` caps FIFO waiting; an immediate-delivery
    /// fallback uses fire time so the scheduler retries it on its next tick.
    /// Once reached, the entry is dispatched immediately out of queue order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dispatch_deadline_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct WebTurnUserEntry {
    kind: String,
    text: String,
    attachments: Vec<WebAttachment>,
    created_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery_state: Option<ChatCommandDeliveryState>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    worker_roles: Vec<WorkerRole>,
    /// Structured mail identity for interfaces that draw a sender/recipients
    /// card; present only for entries the Host could prove (see
    /// `StoredMailCard`). Never inferred from the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail_card: Option<agent_core::session_store::StoredMailCard>,
}

#[derive(Debug, Clone, Serialize)]
struct WebTurnEvent {
    event_id: String,
    source: String,
    payload: Value,
    created_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline_seq: Option<u64>,
}

fn next_turn_timeline_seq(turn: &WebTurn) -> u64 {
    turn.user_entries
        .iter()
        .filter_map(|entry| entry.timeline_seq)
        .chain(turn.events.iter().filter_map(|event| event.timeline_seq))
        .chain(
            turn.preview
                .as_ref()
                .and_then(|preview| preview.get("timeline_seq"))
                .and_then(Value::as_u64),
        )
        .max()
        .map_or(0, |value| value.saturating_add(1))
}

#[derive(Debug, Clone)]
struct PendingWorkInstructionTurn {
    turn_id: String,
    request_id: String,
    text: String,
    attachments: Vec<WebAttachment>,
    command_id: Option<String>,
    worker_roles: Vec<WorkerRole>,
    direct_resume: bool,
    external_key: Option<String>,
    legacy_external: bool,
    /// Preserves the runtime origin across the Host decision delay.
    entry_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WebAttachment {
    id: String,
    name: String,
    path: String,
    bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
struct WebChatMessage {
    id: String,
    role: String,
    text: String,
    created_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    completion: Option<Value>,
}

/// Snapshot turns budget (8MiB, 用户反馈)：会话按 LRU 排序装进 hello，
/// 瘦身后的 turns 在预算内随帧携带；超出预算的会话带 `turns_omitted` 置空，
/// 由客户端选中时用 `session_turns_load` 按需拉取。
const SNAPSHOT_TURNS_BUDGET_BYTES: usize = 8 * 1024 * 1024;

/// 持久化 view-focus 条目硬上限；每次写入都先剪枝到存活会话。
const SESSION_VIEW_FOCUS_ENTRY_LIMIT: usize = 512;

fn session_view_focus_path(memory_dir: &std::path::Path) -> std::path::PathBuf {
    memory_dir.join("session_view_focus.json")
}

fn load_session_view_focus(memory_dir: &std::path::Path) -> BTreeMap<String, u64> {
    let Ok(text) = std::fs::read_to_string(session_view_focus_path(memory_dir)) else {
        return BTreeMap::new();
    };
    match serde_json::from_str::<BTreeMap<String, u64>>(&text) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("[session_view_focus] ignoring unreadable file: {error}");
            BTreeMap::new()
        }
    }
}

/// 剪枝到存活会话与条目上限，按时间新到旧排。
fn prune_session_view_focus(
    focus: &BTreeMap<String, u64>,
    live: &BTreeSet<String>,
) -> BTreeMap<String, u64> {
    let mut entries: Vec<(String, u64)> = focus
        .iter()
        .filter(|(id, _)| live.contains(*id))
        .map(|(id, ms)| (id.clone(), *ms))
        .collect();
    entries.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    entries.truncate(SESSION_VIEW_FOCUS_ENTRY_LIMIT);
    entries.into_iter().collect()
}

fn save_session_view_focus(state: &AppState) {
    let live: BTreeSet<String> = match state.sessions.lock() {
        Ok(sessions) => sessions.keys().cloned().collect(),
        Err(_) => return,
    };
    let pruned = match state.session_view_focus.lock() {
        Ok(focus) => prune_session_view_focus(&focus, &live),
        Err(_) => return,
    };
    let Ok(memory_dir) = state.mem.lock().map(|mem| mem.layout.memory_dir()) else {
        return;
    };
    let payload = match serde_json::to_vec(&pruned) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("[session_view_focus] encode failed: {error}");
            return;
        }
    };
    let path = session_view_focus_path(&memory_dir);
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, payload)
        .and_then(|_| std::fs::rename(&temp, &path))
        .is_err()
    {
        eprintln!("[session_view_focus] persist failed: {}", path.display());
    }
}

/// 快照 LRU 排序键：客户端上报的 view-focus 与最后 turn 活动时间的较大者。
fn session_view_recency(view_focus: &BTreeMap<String, u64>, session: &WebSession) -> u128 {
    let focus = view_focus
        .get(&session.session_id)
        .copied()
        .map(u128::from)
        .unwrap_or(0);
    let last_turn_at = session
        .turns
        .last()
        .map(|turn| turn.created_at_ms)
        .unwrap_or(0);
    focus.max(last_turn_at)
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireEvent {
    ChoiceUpdated {
        choice: timem_session::choice::ChoiceProjection,
    },
    DefaultSkillResult {
        request_id: String,
        result: SkillResult,
    },
    DefaultSkillsChanged {
        sessions_changed: bool,
        template_changed: bool,
    },
    SkillResult {
        session_id: String,
        request_id: String,
        result: SkillResult,
    },
    SkillsChanged {
        session_id: String,
    },
    SessionTurns {
        session_id: String,
        turns: Vec<WebTurn>,
    },
    MailboxUpdated {
        session_id: String,
        mailbox: MailboxSnapshot,
    },
    Hello {
        snapshot: WebSnapshot,
        event_cursor: u64,
        event_replay_floor: u64,
    },
    SemanticEvent {
        event_seq: u64,
        event: Box<WireEvent>,
    },
    SessionCreated {
        session: Box<WebSession>,
    },
    SessionUpdated {
        session: Box<WebSession>,
    },
    SessionExternalInputChanged {
        session_id: String,
        accepts_external_input: bool,
        external_input: external_access::ExternalInputProjection,
    },
    SessionRenamed {
        session_id: String,
        display_name: String,
    },
    SessionMemoUpdated {
        session_id: String,
        memo_text: Option<String>,
    },
    TimersUpdated {
        session_id: String,
        timers: Vec<WebTimer>,
    },
    SessionContextCleared {
        session_id: String,
        cleared_at_ms: u128,
    },
    SessionUsageReset {
        session_id: String,
        reset_at_ms: u128,
    },
    SessionModelTelemetryUpdated {
        session_id: String,
        telemetry: WebModelTelemetry,
    },
    SessionResourceUsage {
        session_id: String,
        sampled_at_ms: u128,
        usage: Option<WebSessionResourceUsage>,
        #[serde(skip_serializing_if = "Option::is_none")]
        system: Option<WebSystemResourceUsage>,
    },
    SessionRestartCwdResolved {
        session: Box<WebSession>,
    },
    SessionDeleted {
        session_id: String,
    },
    /// Team identities only (`has_system_prompt` marks a prompt). Carrying
    /// `SessionGroup` here would keep every team's prompt inside a broadcast
    /// value even though serialisation narrows it.
    SessionGroupsUpdated {
        groups: Vec<SessionGroupSummary>,
    },
    /// A Session moved into, out of, or between teams. The Web protocol has
    /// carried this event since groups were introduced; the Host now emits it.
    SessionGroupChanged {
        session_id: String,
        group_id: Option<String>,
    },
    SessionOrderUpdated {
        group_id: Option<String>,
        session_ids: Vec<String>,
    },
    WorkerRoleLibraryUpdated {
        library: WorkerRoleLibrary,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_id: Option<String>,
    },
    ChatMessageDeleted {
        session_id: String,
        turn_id: String,
        role: String,
        role_index: usize,
    },
    ChatSearchResult {
        query: String,
        hits: Vec<ChatSearchHit>,
    },
    FavoritesList {
        favorites: Vec<ChatFavorite>,
        capacity: ChatLibraryCapacity,
    },
    FavoriteCreated {
        favorite: ChatFavorite,
        capacity: ChatLibraryCapacity,
        nearing_limit: bool,
    },
    FavoriteCapacityReached {
        capacity: ChatLibraryCapacity,
    },
    FavoriteCapacityUpdated {
        capacity: ChatLibraryCapacity,
    },
    FavoriteDeleted {
        favorite_id: String,
    },
    SessionRuntimeUpdated {
        session_id: String,
        runtime_profile: WebSessionRuntimeProfile,
    },
    SessionRuntimeConfigUpdated {
        session_id: String,
        key: String,
        value: String,
        runtime_profile: WebSessionRuntimeProfile,
    },
    SessionSystemPromptResult {
        session_id: String,
        request_id: String,
        text: String,
    },
    SessionGroupSystemPromptResult {
        group_id: String,
        request_id: String,
        text: String,
    },
    /// Result of a `session_group_lead_set` command. The authoritative team
    /// list arrives separately as `session_groups_updated`.
    SessionGroupLeadResult {
        group_id: String,
        request_id: String,
        lead_session_id: String,
    },
    SessionWorkInstructionUpdated {
        session_id: String,
        work_instruction: WebWorkInstructionView,
    },
    SessionApiKeyRevealed {
        session_id: String,
        api_key: String,
    },
    CoreTopic {
        session_id: String,
        turn_id: Option<String>,
        turn_event_id: Option<String>,
        timeline_seq: Option<u64>,
        created_at_ms: Option<u128>,
        event: Value,
    },
    WorkerActivity {
        session_id: String,
        context_id: String,
        worker_id: String,
        turn_id: Option<String>,
        turn_event_id: Option<String>,
        timeline_seq: Option<u64>,
        created_at_ms: Option<u128>,
        event: Value,
    },
    TurnFinished {
        session_id: String,
        turn_id: Option<String>,
        outcome: Value,
    },
    TurnProjection {
        session_id: String,
        projection: VersionedTurnProjection,
    },
    TurnCancelling {
        session: Box<WebSession>,
        target_command_id: Option<String>,
    },
    TurnStarted {
        session_id: String,
        context_id: String,
        worker_id: String,
        turn: WebTurn,
    },
    TurnUpdated {
        session_id: String,
        turn: WebTurn,
    },
    MessageQueueUpdated {
        session_id: String,
        message_queue: MessageQueueProjection<WebNextTurnPayload>,
    },
    HostError {
        message: String,
    },
    #[allow(dead_code)]
    RuntimeNotice {
        session_id: String,
        level: String,
        title: String,
        message: String,
    },
    CommandAck {
        command_id: String,
        status: CommandAckStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    HostConfigUpdated {
        key: String,
        value: String,
        session_env_defaults: BTreeMap<String, String>,
    },
    MemSettingsUpdated {
        temporary_retention_days: Option<u16>,
        temporary_capacity_bytes: Option<u64>,
        conversation_capacity_bytes: Option<u64>,
        mailbox_capacity_bytes: Option<u64>,
        model_tool_result_bytes: usize,
        context_compress_threshold_percent: u8,
        include_reasoning_in_context: bool,
        restore_prompt_context_on_startup: bool,
        system_cpu_cap_percent: f64,
        system_mem_cap_percent: f64,
        system_cpu_cap_enabled: bool,
        system_mem_cap_enabled: bool,
        resource_caps: WireResourceCaps,
    },
    MemStorageUsage {
        temporary_bytes: u64,
        conversation_bytes: u64,
        mailbox_bytes: u64,
        mailbox_files: u64,
        favorite_bytes: u64,
        dialogue_bytes: u64,
        process_bytes: u64,
    },
    MemTemporaryItems {
        items: Vec<MemTemporaryItem>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    FileUploaded {
        session_id: String,
        file: WebAttachment,
    },
    AttachmentRemoved {
        session_id: String,
        attachment_id: String,
    },
    TurnHistoryPageFailed {
        session_id: String,
        turn_id: String,
        offset: usize,
        code: &'static str,
    },
    TurnHistoryPage {
        session_id: String,
        turn_id: String,
        offset: usize,
        records: Vec<ChatHistoryRecord>,
        next_offset: Option<usize>,
    },
    HistoryPage {
        session_id: String,
        records: Vec<ChatHistoryRecord>,
        before_cursor: Option<String>,
        has_more: bool,
    },
    /// One history page ending at the requested Turn (chat-library jump to a
    /// Turn older than the restored window). `found: false` = the session has
    /// no record of that Turn (deleted/rotated); the client drops the jump.
    /// The requested `turn_id` is always echoed so the client can match the
    /// answer to its pending request.
    SessionTurnLocated {
        session_id: String,
        turn_id: String,
        found: bool,
        records: Vec<ChatHistoryRecord>,
        before_cursor: Option<String>,
        has_more: bool,
    },
    ToolRepoUpdated {
        session_id: String,
        tools: Vec<ToolSummary>,
    },
    ToolRepoSearchResult {
        session_id: String,
        query: String,
        tools: Vec<ToolSummary>,
    },
    ToolRepoDetail {
        session_id: String,
        detail: ToolDetail,
    },
    /// MEM default flags changed; no Session selection is implied by this event.
    McpDefaultsChanged {
        servers: Vec<McpServerReport>,
    },
    McpUpdated {
        session_id: Option<String>,
        servers: Vec<McpServerReport>,
        enabled_server_ids: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mcp_selection_customized: Option<bool>,
    },
    /// Connection-local receipt. Session selections travel in ordered updates instead.
    McpGroupShareResult {
        request_id: String,
        session_id: String,
        added: usize,
    },
    McpServerSecretsRevealed {
        server_id: String,
        values: BTreeMap<String, String>,
    },
    ModelEndpointShareExported {
        request_id: String,
        data: String,
    },
    ModelEndpointShareImported {
        request_id: String,
        name: String,
    },
    ModelEndpointsUpdated {
        endpoints: Vec<ModelEndpointReport>,
    },
    ModelEndpointImportScanned {
        candidates: Vec<ModelEndpointImportCandidateReport>,
        issues: Vec<String>,
    },
    ModelEndpointSecretRevealed {
        endpoint_id: String,
        api_key: String,
        http_headers: BTreeMap<String, String>,
        request_fields: BTreeMap<String, Value>,
        private_ca_pem: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CommandAckStatus {
    Accepted,
    Committed,
    Rejected,
}

/// Read-only resource sample for the Session Insights dashboard. `None`
/// fields mean the platform cannot account for that dimension right now.
#[derive(Debug, Clone, Serialize)]
struct WebSystemResourceUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_busy_ticks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_total_ticks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_available_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct WebSessionResourceUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_usage_usec: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_quota_cores: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_current_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_anon_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_file_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_file_mapped_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_peak_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    swap_current_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_high_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_max_bytes: Option<u64>,
    oom_kill_count: u64,
}

#[derive(Debug, Clone, Serialize)]
struct WebSnapshot {
    choices: Vec<timem_session::choice::ChoiceProjection>,
    server: ServerInfo,
    sessions: Vec<WebSession>,
    role_library: WorkerRoleLibrary,
    session_groups: Vec<SessionGroupSummary>,
}

#[derive(Debug, Clone, Serialize)]
struct ServerInfo {
    version: String,
    protocol_version: u8,
    supports_skill_count: bool,
    supports_session_system_prompt: bool,
    supports_default_skills: bool,
    supports_session_create_endpoint: bool,
    supports_external_access: bool,
    supports_turn_history_page_failure: bool,
    port: u16,
    bind_host: String,
    public_access: bool,
    debug_mode: bool,
    performance_trace: bool,
    restoring: bool,
    mem: WebMemInfo,
    runtime_options: Vec<WebRuntimeOption>,
    session_env_defaults: BTreeMap<String, String>,
    workspace_dirs: Vec<String>,
    mcp_servers: Vec<McpServerReport>,
    model_catalog: Vec<agent_core::model_catalog::CatalogModel>,
    model_providers: Vec<agent_core::model_catalog::ProviderSpec>,
    model_endpoints: Vec<ModelEndpointReport>,
}

#[derive(Debug, Clone, Serialize)]
struct WebMemInfo {
    space: String,
    data_dir: String,
    space_dir: String,
    memory_dir: String,
    temporary_retention_days: Option<u16>,
    temporary_capacity_bytes: Option<u64>,
    conversation_capacity_bytes: Option<u64>,
    mailbox_capacity_bytes: Option<u64>,
    model_tool_result_bytes: usize,
    context_compress_threshold_percent: u8,
    include_reasoning_in_context: bool,
    restore_prompt_context_on_startup: bool,
    system_cpu_cap_percent: f64,
    system_mem_cap_percent: f64,
    system_cpu_cap_enabled: bool,
    system_mem_cap_enabled: bool,
    resource_caps: WireResourceCaps,
}

#[derive(Debug, Clone, Serialize)]
struct WebRuntimeOption {
    key: String,
    value: String,
    applies_to: &'static str,
}

#[derive(Debug, Deserialize)]
struct AuthQuery {
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UploadQuery {
    token: Option<String>,
    session_id: String,
}

#[derive(Debug, Deserialize)]
struct DebugBrowseQuery {
    token: Option<String>,
    session_id: String,
    /// Sub-path inside the session's debug directory. Empty lists the root.
    path: Option<String>,
    /// When set, serve the file as an attachment instead of a preview.
    #[serde(default)]
    download: bool,
}

#[derive(Debug, Deserialize)]
struct ClientPerformanceTrace {
    stage: String,
    session_id: String,
    command_id: String,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    elapsed_ms: Option<f64>,
    #[serde(default)]
    event_count: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct BrowserCommand {
    #[serde(default)]
    command_id: Option<String>,
    #[serde(skip)]
    accepted_mem_epoch: u64,
    #[serde(skip)]
    accepted_lane: Option<AcceptedCommandLane>,
    #[serde(skip, default = "now_ms")]
    accepted_at_ms: u128,
    #[serde(default)]
    performance_sent_at_ms: Option<f64>,
    #[serde(flatten)]
    command: ClientCommand,
}

#[derive(Debug)]
struct AcceptedCommandLane {
    key: String,
    lane: Arc<TicketCommandLane>,
    lanes: Arc<Mutex<HashMap<String, Arc<TicketCommandLane>>>>,
    ticket: u64,
}

impl Drop for AcceptedCommandLane {
    fn drop(&mut self) {
        let Ok(mut lanes) = self.lanes.lock() else {
            return;
        };
        let Some(mapped) = lanes.get(&self.key) else {
            return;
        };
        if !Arc::ptr_eq(mapped, &self.lane) || Arc::strong_count(&self.lane) != 2 {
            return;
        }
        let idle = self.lane.is_idle();
        if idle {
            lanes.remove(&self.key);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ModelEndpointInput {
    #[serde(default)]
    catalog_id: Option<String>,
    #[serde(default)]
    requirements: agent_core::model_requirements::EndpointRequirements,
    #[serde(default)]
    id: Option<String>,
    name: String,
    model: String,
    api_protocol: String,
    response_protocol: String,
    base_url: String,
    max_llm_input_tokens: u32,
    max_llm_output_tokens: u32,
    #[serde(default)]
    stream: bool,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    #[serde(default)]
    request_fields: BTreeMap<String, Value>,
    #[serde(default)]
    allow_cross_origin_redirects: bool,
    #[serde(default)]
    private_ca_pem: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default = "default_true")]
    function_calling: bool,
    #[serde(default = "default_true")]
    native_compaction: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientCommand {
    ChoiceConfirm {
        session_id: String,
        choice_id: String,
        #[serde(flatten)]
        selection: timem_session::choice::ChoiceSelection,
    },
    DefaultSkills {
        action: DefaultSkillAction,
    },
    Skills {
        session_id: String,
        action: SkillAction,
    },
    MailboxClear {
        session_id: String,
    },
    MailboxGet {
        session_id: String,
    },
    SessionCreate {
        display_name: Option<String>,
        workspace_dir: Option<String>,
        #[serde(default)]
        group_id: Option<String>,
        #[serde(default)]
        model_endpoint_id: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// 视图提示：用户在 WebUI 选中了某会话。仅参与快照 LRU 排序与 turns
    /// 预算；不承载任何领域状态。
    SessionFocus {
        session_id: String,
    },
    /// 拉取被快照省略 turns 的会话的（瘦身）turns。
    SessionTurnsLoad {
        session_id: String,
    },
    SessionRename {
        session_id: String,
        display_name: String,
    },
    SessionRestartCwdResolve {
        session_id: String,
        decision: String,
    },
    SessionGroupCreate {
        name: String,
    },
    SessionGroupUpdate {
        group_id: String,
        name: String,
    },
    SessionGroupDelete {
        group_id: String,
    },
    SessionGroupsReorder {
        groups: Vec<SessionGroup>,
    },
    SessionGroupMove {
        session_id: String,
        group_id: Option<String>,
    },
    /// Sets the lead of `group_id` to `session_id`, on behalf of the member
    /// `requester`. `previous` is the lead the client last read (optimistic
    /// concurrency). A non-empty team's lead cannot be cleared from a client;
    /// only the Host clears it when the lead leaves. The requester and the
    /// new lead must both be current members.
    SessionGroupLeadSet {
        requester: String,
        group_id: String,
        session_id: String,
        previous: Option<String>,
    },
    SessionReorder {
        #[serde(default)]
        group_id: Option<String>,
        session_ids: Vec<String>,
    },
    SessionApiKeyUpdate {
        session_id: String,
        api_key: String,
    },
    SessionApiKeyReveal {
        session_id: String,
    },
    SessionStop {
        session_id: String,
    },
    SessionClearContext {
        session_id: String,
    },
    SessionRequestContextCompress {
        session_id: String,
    },
    TimerCreate {
        session_id: String,
        #[serde(default)]
        name: Option<String>,
        prompt: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        after_ms: Option<u64>,
        #[serde(default)]
        at: Option<String>,
        #[serde(default)]
        interval_ms: Option<u64>,
        /// Event kind for mode "trigger": session_idle | after_compression.
        #[serde(default)]
        trigger: Option<String>,
        #[serde(default)]
        queue_timeout_minutes: u64,
        /// Whether agent timer tools may later delete or modify this
        /// user-created timer. Absent means true.
        #[serde(default = "default_allow_agent_edit")]
        allow_agent_edit: bool,
    },
    TimerDelete {
        session_id: String,
        timer_id: String,
    },
    TimerToggle {
        session_id: String,
        timer_id: String,
        enabled: bool,
    },
    TimerUpdate {
        session_id: String,
        timer_id: String,
        prompt: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        after_ms: Option<u64>,
        #[serde(default)]
        at: Option<String>,
        #[serde(default)]
        interval_ms: Option<u64>,
        /// Event kind for mode "trigger": session_idle | after_compression.
        #[serde(default)]
        trigger: Option<String>,
        #[serde(default)]
        queue_timeout_minutes: Option<u64>,
    },
    SessionDelete {
        session_id: String,
    },
    ChatMessageDelete {
        session_id: String,
        turn_id: String,
        role: String,
        role_index: usize,
    },
    ChatSearch {
        query: String,
        session_id: Option<String>,
        limit: Option<usize>,
    },
    FavoritesList,
    FavoriteCreate {
        session_id: String,
        turn_id: String,
    },
    FavoriteDelete {
        favorite_id: String,
    },
    FavoriteCapacityUpdate {
        max_bytes: Option<u64>,
    },
    WorkerRoleCreate {
        session_id: String,
        #[serde(default)]
        role_id: Option<String>,
        name: String,
        description: String,
    },
    WorkerRoleUpdate {
        session_id: String,
        role_id: String,
        name: String,
        description: String,
    },
    WorkerRoleDelete {
        session_id: String,
        role_id: String,
    },
    WorkerRoleGroupCreate {
        session_id: String,
        name: String,
    },
    WorkerRoleGroupUpdate {
        session_id: String,
        group_id: String,
        name: String,
    },
    WorkerRoleGroupDelete {
        session_id: String,
        group_id: String,
    },
    WorkerRoleLibraryReorder {
        session_id: String,
        groups: Vec<WorkerRoleGroup>,
        ungrouped_role_ids: Vec<String>,
    },
    TurnSubmit {
        session_id: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        attachment_ids: Option<Vec<String>>,
        input_kind: Option<String>,
        source_turn_id: Option<String>,
        #[serde(default)]
        role_id: Option<String>,
        #[serde(default)]
        role_ids: Vec<String>,
    },
    TurnSupplement {
        session_id: String,
        text: String,
        #[serde(default)]
        attachment_ids: Option<Vec<String>>,
        #[serde(default)]
        role_id: Option<String>,
        #[serde(default)]
        role_ids: Vec<String>,
    },
    TurnCancel {
        session_id: String,
        #[serde(default)]
        target_command_id: Option<String>,
    },
    MessageQueueUpdate {
        session_id: String,
        queued_command_id: String,
        text: String,
    },
    MessageQueueRemove {
        session_id: String,
        queued_command_id: String,
    },
    MessageQueueReorder {
        session_id: String,
        command_ids: Vec<String>,
    },
    MessageQueueAutoSendSet {
        session_id: String,
        enabled: bool,
    },
    MessageQueueSendNow {
        session_id: String,
        queued_command_id: String,
    },
    AttachmentRemove {
        session_id: String,
        attachment_id: String,
    },
    TurnHistoryPage {
        session_id: String,
        turn_id: String,
        #[serde(default)]
        offset: usize,
        // Older pages do not understand a new direct event. Preserve their
        // existing host_error path unless the caller explicitly opts in.
        #[serde(default)]
        scoped_failure: bool,
    },
    HistoryPage {
        session_id: String,
        before_cursor: Option<String>,
        limit: Option<usize>,
    },
    /// Load one history page ending at `turn_id` so the client can show a
    /// Turn that is older than the restored window (chat-library jump).
    SessionTurnLocate {
        session_id: String,
        turn_id: String,
    },
    ToolRepoSearch {
        session_id: String,
        query: String,
        limit: Option<usize>,
    },
    ToolRepoDetail {
        session_id: String,
        tool_id: String,
    },
    ToolRepoRename {
        session_id: String,
        tool_id: String,
        new_name: String,
    },
    ToolRepoOpenTerminal {
        session_id: String,
        tool_id: String,
    },
    TopicReply {
        session_id: String,
        worker_id: Option<String>,
        topic_name: String,
        request_id: Option<String>,
        decision: String,
        #[serde(default)]
        payload: Value,
    },
    RuntimeUpdate {
        key: String,
        value: String,
    },
    SessionRuntimeUpdate {
        session_id: String,
        key: String,
        value: String,
    },
    SessionReasoningEffortUpdate {
        session_id: String,
        reasoning_effort: String,
    },
    SessionEndpointReasoningEffortUpdate {
        session_id: String,
        endpoint_id: String,
        reasoning_effort: String,
    },
    /// Per-endpoint "allow automatic adjustment" switch for the `reason_effort`
    /// tool. Off by default; on exposes the tool and lets model steps store
    /// the resulting level as the session's own selection.
    SessionEndpointReasoningAutoAdjustUpdate {
        session_id: String,
        endpoint_id: String,
        enabled: bool,
    },
    SessionEndpointMaxInputTokensUpdate {
        session_id: String,
        endpoint_id: String,
        max_input_tokens: Option<u32>,
    },
    /// Per-Agent "include thinking chain in context" switch. The system switch
    /// is only the default: `Some` pins an explicit choice that survives a
    /// restore, `None` drops the pin so the Agent follows the system again.
    SessionIncludeReasoningInContextUpdate {
        session_id: String,
        enabled: Option<bool>,
    },
    SessionSystemPromptGet {
        session_id: String,
    },
    SessionSystemPromptUpdate {
        session_id: String,
        text: String,
        previous: String,
    },
    /// Reads a team's shared system prompt on behalf of `session_id`, which
    /// must currently be a member (the dialog only opens from a member). The
    /// result is delivered only to the requester and never replayed.
    SessionGroupSystemPromptGet {
        session_id: String,
        group_id: String,
    },
    /// Replaces a team's shared system prompt on behalf of `session_id`.
    /// `previous` is the text the client last read (optimistic concurrency,
    /// like the Agent prompt). The requester must still be a member, so a
    /// dialog left open on a team the Agent has left cannot write to it.
    SessionGroupSystemPromptUpdate {
        session_id: String,
        group_id: String,
        text: String,
        previous: String,
    },
    SessionWorkInstructionRefresh {
        session_id: String,
    },
    SessionWorkInstructionSelectionUpdate {
        session_id: String,
        path: String,
        selected: bool,
    },
    SessionUsageReset {
        session_id: String,
    },
    SessionResourceUsageQuery {
        session_id: String,
    },
    ModelEndpointShareExport {
        request_id: String,
        endpoint_id: String,
        basic: bool,
        advanced: bool,
        personal: bool,
    },
    ModelEndpointShareImport {
        request_id: String,
        data: String,
    },
    ModelEndpointUpsert {
        endpoint: Box<ModelEndpointInput>,
    },
    ModelEndpointDelete {
        endpoint_id: String,
    },
    ModelEndpointDeleteMany {
        endpoint_ids: Vec<String>,
    },
    ModelEndpointApply {
        session_id: String,
        endpoint_id: String,
    },
    ModelEndpointChainApply {
        session_id: String,
        endpoint_ids: Vec<String>,
    },
    ModelEndpointAvailabilityRefresh,
    ModelEndpointSecretReveal {
        endpoint_id: String,
    },
    ModelEndpointImportScan {
        #[serde(default)]
        codex_dir: Option<String>,
        #[serde(default)]
        claude_dir: Option<String>,
    },
    ModelEndpointImportApply {
        candidate_ids: Vec<String>,
    },
    McpServerUpsert {
        session_id: String,
        config: McpServerConfig,
    },
    McpServerDelete {
        server_id: String,
    },
    McpSessionToggle {
        session_id: String,
        server_id: String,
        enabled: bool,
    },
    /// Enable the source Session's MCP servers in every other Session of its group.
    McpSessionShareGroup {
        session_id: String,
    },
    /// MEM-level default: whether new and still-following Sessions enable this server.
    McpServerDefaultToggle {
        server_id: String,
        default_enabled: bool,
    },
    McpServerReconnect {
        session_id: String,
        server_id: String,
    },
    McpServerSecretsReveal {
        server_id: String,
    },
    MemSwitch {
        #[serde(alias = "space")]
        path: String,
        #[serde(default)]
        stop_running: bool,
    },
    MemTemporaryRetentionUpdate {
        days: Option<u16>,
        #[serde(default)]
        max_bytes: Option<u64>,
    },
    MemConversationCapacityUpdate {
        max_bytes: Option<u64>,
    },
    MemMailboxCapacityUpdate {
        max_bytes: Option<u64>,
    },
    MemStorageUsageQuery,
    SystemModelToolResultBytesUpdate {
        max_bytes: usize,
    },
    SystemContextCompressThresholdUpdate {
        percent: u8,
    },
    SystemIncludeReasoningInContextUpdate {
        enabled: bool,
    },
    SystemRestorePromptContextOnStartupUpdate {
        enabled: bool,
    },
    SystemResourceCapsUpdate {
        cpu_enabled: bool,
        cpu_percent: f64,
        mem_enabled: bool,
        mem_percent: f64,
    },
    SystemResourceCapsEscalate {
        cpu_enabled: bool,
        cpu_percent: f64,
        mem_enabled: bool,
        mem_percent: f64,
        password: String,
    },
    MemTemporaryItemsList,
    MemTemporaryItemsDelete {
        ids: Vec<String>,
    },
}

impl ClientCommand {
    fn mutation_lane(&self) -> Option<String> {
        match self {
            Self::DefaultSkills { .. }
            | Self::Skills {
                action: SkillAction::Share { .. } | SkillAction::ShareGroup,
                ..
            } => Some("global".to_string()),
            Self::Skills { session_id, .. } => Some(format!("session:{session_id}")),
            Self::TurnHistoryPage { .. }
            | Self::HistoryPage { .. }
            | Self::SessionTurnLocate { .. }
            | Self::ChatSearch { .. }
            | Self::FavoritesList
            | Self::ToolRepoSearch { .. }
            | Self::ToolRepoDetail { .. }
            | Self::MemStorageUsageQuery
            | Self::SessionApiKeyReveal { .. }
            | Self::McpServerSecretsReveal { .. }
            | Self::ModelEndpointSecretReveal { .. }
            | Self::ModelEndpointShareExport { .. }
            | Self::MemTemporaryItemsList
            | Self::SessionTurnsLoad { .. } => None,
            Self::RuntimeUpdate { .. }
            | Self::MemSwitch { .. }
            | Self::MemTemporaryRetentionUpdate { .. }
            | Self::MemConversationCapacityUpdate { .. }
            | Self::MemMailboxCapacityUpdate { .. }
            | Self::SystemModelToolResultBytesUpdate { .. }
            | Self::SystemContextCompressThresholdUpdate { .. }
            | Self::SystemIncludeReasoningInContextUpdate { .. }
            | Self::SystemRestorePromptContextOnStartupUpdate { .. }
            | Self::SystemResourceCapsUpdate { .. }
            | Self::SystemResourceCapsEscalate { .. }
            | Self::MemTemporaryItemsDelete { .. }
            | Self::McpServerDelete { .. }
            | Self::ModelEndpointUpsert { .. }
            | Self::ModelEndpointDelete { .. }
            | Self::ModelEndpointDeleteMany { .. }
            | Self::ModelEndpointImportScan { .. }
            | Self::ModelEndpointImportApply { .. }
            | Self::ModelEndpointShareImport { .. }
            | Self::ModelEndpointAvailabilityRefresh
            | Self::WorkerRoleCreate { .. }
            | Self::WorkerRoleUpdate { .. }
            | Self::WorkerRoleDelete { .. }
            | Self::WorkerRoleGroupCreate { .. }
            | Self::WorkerRoleGroupUpdate { .. }
            | Self::WorkerRoleGroupDelete { .. }
            | Self::WorkerRoleLibraryReorder { .. }
            | Self::SessionFocus { .. } => Some("global".to_string()),
            Self::FavoriteCreate { .. }
            | Self::FavoriteDelete { .. }
            | Self::FavoriteCapacityUpdate { .. } => Some("chat-library".to_string()),
            Self::SessionGroupCreate { .. }
            | Self::SessionGroupUpdate { .. }
            | Self::SessionGroupDelete { .. }
            | Self::SessionGroupsReorder { .. }
            | Self::SessionGroupMove { .. }
            | Self::SessionGroupSystemPromptGet { .. }
            | Self::SessionGroupSystemPromptUpdate { .. }
            | Self::SessionGroupLeadSet { .. }
            | Self::SessionReorder { .. } => Some("session-groups".to_string()),
            Self::SessionCreate {
                group_id: Some(_), ..
            } => Some("session-groups".to_string()),
            Self::SessionCreate { .. } => Some("session:create".to_string()),
            Self::McpServerUpsert { config, .. } => Some(format!("mcp:{}", config.id)),
            Self::McpServerDefaultToggle { server_id, .. } => Some(format!("mcp:{server_id}")),
            Self::SessionRename { session_id, .. }
            | Self::SessionRestartCwdResolve { session_id, .. }
            | Self::SessionApiKeyUpdate { session_id, .. }
            | Self::SessionStop { session_id }
            | Self::SessionClearContext { session_id }
            | Self::SessionRequestContextCompress { session_id }
            | Self::SessionDelete { session_id }
            | Self::ChatMessageDelete { session_id, .. }
            | Self::TurnSubmit { session_id, .. }
            | Self::TurnSupplement { session_id, .. }
            | Self::ChoiceConfirm { session_id, .. }
            | Self::TurnCancel { session_id, .. }
            | Self::MessageQueueUpdate { session_id, .. }
            | Self::MessageQueueRemove { session_id, .. }
            | Self::MessageQueueReorder { session_id, .. }
            | Self::MessageQueueAutoSendSet { session_id, .. }
            | Self::MessageQueueSendNow { session_id, .. }
            | Self::AttachmentRemove { session_id, .. }
            | Self::ToolRepoRename { session_id, .. }
            | Self::ToolRepoOpenTerminal { session_id, .. }
            | Self::TopicReply { session_id, .. }
            | Self::SessionRuntimeUpdate { session_id, .. }
            | Self::SessionReasoningEffortUpdate { session_id, .. }
            | Self::SessionEndpointReasoningEffortUpdate { session_id, .. }
            | Self::SessionEndpointReasoningAutoAdjustUpdate { session_id, .. }
            | Self::SessionEndpointMaxInputTokensUpdate { session_id, .. }
            | Self::SessionIncludeReasoningInContextUpdate { session_id, .. }
            | Self::SessionSystemPromptGet { session_id }
            | Self::SessionSystemPromptUpdate { session_id, .. }
            | Self::SessionWorkInstructionRefresh { session_id }
            | Self::SessionWorkInstructionSelectionUpdate { session_id, .. }
            | Self::SessionUsageReset { session_id }
            | Self::SessionResourceUsageQuery { session_id }
            | Self::ModelEndpointApply { session_id, .. }
            | Self::ModelEndpointChainApply { session_id, .. }
            | Self::McpSessionToggle { session_id, .. }
            | Self::McpSessionShareGroup { session_id }
            | Self::McpServerReconnect { session_id, .. }
            | Self::TimerCreate { session_id, .. }
            | Self::TimerDelete { session_id, .. }
            | Self::TimerToggle { session_id, .. }
            | Self::MailboxClear { session_id }
            | Self::MailboxGet { session_id }
            | Self::TimerUpdate { session_id, .. } => Some(format!("session:{session_id}")),
        }
    }

    fn uses_global_mutation_barrier(&self) -> bool {
        matches!(
            self,
            Self::DefaultSkills { .. }
                | Self::Skills {
                    action: SkillAction::Share { .. } | SkillAction::ShareGroup,
                    ..
                }
                | Self::RuntimeUpdate { .. }
                | Self::MemSwitch { .. }
                | Self::MemTemporaryRetentionUpdate { .. }
                | Self::MemConversationCapacityUpdate { .. }
                | Self::MemMailboxCapacityUpdate { .. }
                | Self::SystemModelToolResultBytesUpdate { .. }
                | Self::SystemContextCompressThresholdUpdate { .. }
                | Self::SystemIncludeReasoningInContextUpdate { .. }
                | Self::SystemRestorePromptContextOnStartupUpdate { .. }
                | Self::SystemResourceCapsUpdate { .. }
                | Self::SystemResourceCapsEscalate { .. }
                | Self::MemTemporaryItemsDelete { .. }
                | Self::McpServerDelete { .. }
                | Self::McpSessionShareGroup { .. }
                | Self::McpServerDefaultToggle { .. }
                | Self::ModelEndpointUpsert { .. }
                | Self::ModelEndpointDelete { .. }
                | Self::ModelEndpointDeleteMany { .. }
                | Self::ModelEndpointImportScan { .. }
                | Self::ModelEndpointImportApply { .. }
                | Self::ModelEndpointShareImport { .. }
                | Self::ModelEndpointAvailabilityRefresh
                | Self::WorkerRoleCreate { .. }
                | Self::WorkerRoleUpdate { .. }
                | Self::WorkerRoleDelete { .. }
                | Self::WorkerRoleGroupCreate { .. }
                | Self::WorkerRoleGroupUpdate { .. }
                | Self::WorkerRoleGroupDelete { .. }
                | Self::WorkerRoleLibraryReorder { .. }
        )
    }

    fn result_is_sensitive(&self) -> bool {
        matches!(
            self,
            Self::DefaultSkills {
                action: DefaultSkillAction::Scan | DefaultSkillAction::Content { .. },
            } | Self::Skills {
                action: SkillAction::Content { .. }
                    | SkillAction::EnabledCount
                    | SkillAction::Scan
                    | SkillAction::Targets { .. },
                ..
            } | Self::SessionSystemPromptGet { .. }
                | Self::SessionSystemPromptUpdate { .. }
                | Self::SessionGroupSystemPromptGet { .. }
                | Self::SessionGroupSystemPromptUpdate { .. }
                | Self::SessionGroupLeadSet { .. }
                | Self::SessionApiKeyReveal { .. }
                | Self::McpServerSecretsReveal { .. }
                | Self::ModelEndpointSecretReveal { .. }
                | Self::ModelEndpointShareExport { .. }
        )
    }

    fn result_is_direct(&self) -> bool {
        matches!(
            self,
            Self::DefaultSkills { .. } | Self::Skills { .. } | Self::ModelEndpointShareImport { .. }
                | Self::SessionSystemPromptGet { .. }
                | Self::SessionSystemPromptUpdate { .. }
                | Self::SessionGroupSystemPromptGet { .. }
                | Self::SessionGroupSystemPromptUpdate { .. }
                | Self::SessionGroupLeadSet { .. }
                | Self::TurnHistoryPage { .. }
                | Self::HistoryPage { .. }
                | Self::SessionTurnLocate { .. }
                // Per-session on-demand turns payload for snapshot-omitted
                // sessions. It is a request/response result like the history
                // pages: without direct delivery the completion drops it and
                // the timeline stays on "content did not load".
                | Self::SessionTurnsLoad { .. }
                | Self::ChatSearch { .. }
                | Self::FavoritesList
                | Self::FavoriteCreate { .. }
                | Self::FavoriteDelete { .. }
                | Self::FavoriteCapacityUpdate { .. }
                | Self::ToolRepoSearch { .. }
                | Self::ToolRepoDetail { .. }
                | Self::SessionApiKeyReveal { .. }
                | Self::McpServerSecretsReveal { .. }
                | Self::ModelEndpointSecretReveal { .. }
                | Self::ModelEndpointShareExport { .. }
                | Self::ModelEndpointImportScan { .. }
                | Self::McpSessionShareGroup { .. }
                | Self::MemTemporaryItemsList
                | Self::MemTemporaryItemsDelete { .. }
                | Self::MemStorageUsageQuery
                | Self::SessionResourceUsageQuery { .. }
        )
    }

    fn waits_for_core_acceptance(&self) -> bool {
        matches!(self, Self::TurnSubmit { .. } | Self::TurnSupplement { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebExitReason {
    HelpRequested,
    VersionRequested,
    CtrlC,
    #[cfg(unix)]
    Sigterm,
    #[cfg(unix)]
    Sighup,
    ParentProcessExited,
    ServerCompleted,
    /// The running executable was replaced by a self upgrade and a
    /// replacement process was spawned; this process must exit.
    RestartRequested,
}

impl WebExitReason {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::HelpRequested => "help_requested",
            Self::VersionRequested => "version_requested",
            Self::CtrlC => "ctrl_c",
            #[cfg(unix)]
            Self::Sigterm => "sigterm",
            #[cfg(unix)]
            Self::Sighup => "sighup",
            Self::ParentProcessExited => "parent_process_exited",
            Self::ServerCompleted => "server_completed",
            Self::RestartRequested => "restart_requested",
        }
    }
}

pub async fn run(
    args: &[String],
    diagnostics: &LifecycleDiagnostics,
    restart: Option<UpgradeRestart>,
) -> Result<(WebExitReason, Option<std::process::Child>), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok((WebExitReason::HelpRequested, None));
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        print_version();
        return Ok((WebExitReason::VersionRequested, None));
    }

    let launch = WebLaunchOptions::parse(args)?;
    // A replacement process spawned by the in-app upgrade must not watch its
    // launcher (the old process exits immediately) and must not reopen a
    // browser tab; it inherits the user's existing browser session.
    let restarted_by_upgrade = restart.is_some();
    agent_core::configure_audit_storage(launch.debug);
    if std::env::var_os("TIMEM_DATA_DIR").is_some() {
        return Err("unsupported_env:TIMEM_DATA_DIR; MEM is the complete workspace".to_string());
    }
    diagnostics.checkpoint("configuration_parsed", serde_json::Value::Null);
    let launch_parent = if restarted_by_upgrade {
        crate::os::LaunchParent::detached()
    } else {
        crate::os::LaunchParent::capture()
    };
    let template = WorkerTemplate::from_environment(&launch)?;
    let agent_api = Arc::new(agent_api::AgentApi::new(launch.agent_api));
    let preferred_web_port = preferred_web_port(&template.initial_space);
    println!("Starting Timem Web and restoring the selected workspace...");
    let token = match restart {
        Some(restart) => restart.token,
        None => launch.public_access.then(generate_token).transpose()?,
    };
    let manager = Arc::new(Mutex::new(CoreSessionWorkerManager::new()));
    let sessions = Arc::new(Mutex::new(BTreeMap::new()));
    let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
    let mut initial_mem = WebMemState::new_with_debug_defaults(
        template.data_dir.clone(),
        template.initial_space.clone(),
        launch.debug,
    )?;
    let instance_path = web_instance_path(&initial_mem);
    let web_instance = match open_web_instance_after_handoff(
        &instance_path,
        INSTANCE_HANDOFF_TIMEOUT,
        INSTANCE_HANDOFF_POLL_INTERVAL,
        INSTANCE_HEALTH_TIMEOUT,
    )
    .await
    {
        Ok(WebInstanceOpenOutcome::Owned(lease)) => lease,
        Ok(WebInstanceOpenOutcome::Existing(info)) => {
            return Err(existing_web_instance_error(&info));
        }
        Err(error) => {
            return Err(friendly_web_instance_error(
                error,
                &template.data_dir,
                &template.initial_space,
            ));
        }
    };
    align_owned_settings(&mut initial_mem, launch.debug)?;
    // Offer a one-shot root repair before the caps apply, so the web URL is
    // only served after the instance's caps are as enforced as the user
    // allowed. Unattended starts skip the prompt and keep degrading loudly.
    crate::resource_caps_prompt::prompt_escalation_and_apply_if_needed();
    apply_instance_resource_caps_from_mem(&initial_mem);
    // Always state the full cap picture at startup, whether or not any
    // dimension needed root; operators should not have to open the WebUI to
    // learn which limits are actually enforced.
    print_instance_resource_caps_summary(&initial_mem);
    // A persisted MEM setting outranks the launch-time default, so a system
    // toggle survives restarts and new Sessions inherit it.
    if let Ok(mut template_settings) = template.settings.lock() {
        template_settings.include_reasoning_in_context =
            initial_mem.settings.include_reasoning_in_context;
    }
    let mem = Arc::new(Mutex::new(initial_mem));
    let diagnostic_root = if launch.debug {
        Some(Arc::new(TemporaryDebugRoot::create()?))
    } else {
        None
    };
    let debug = if launch.debug {
        let statistics_persistence = template.data_dir.join("debug-statistics.json");
        let store = Arc::new(DebugStore::with_root_and_persistence(
            diagnostic_root
                .as_ref()
                .expect("debug launch creates a diagnostic root")
                .clone(),
            Some(statistics_persistence),
        ));
        println!("Timem Web debug directory: {}", store.root().display());
        Some(store)
    } else {
        None
    };
    let runtime_log = if launch.debug {
        RuntimeLog::with_diagnostic_root(
            diagnostic_root
                .as_ref()
                .expect("debug launch creates a diagnostic root")
                .clone(),
        )
    } else {
        RuntimeLog::default()
    };
    if let Some(path) = runtime_log.path() {
        runtime_log.record("process_started", json!({}));
        println!("Timem Web runtime log: {}", path.display());
    }
    let session_view_focus_memory_dir = mem
        .lock()
        .map(|mem| mem.layout.memory_dir())
        .unwrap_or_default();
    let state = AppState {
        token: token.clone().unwrap_or_default(),
        listen_port: std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0)),
        session_restore_in_progress: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        public_access: launch.public_access,
        choices: Default::default(),
        manager,
        template: Arc::new(template),
        mem,
        model_endpoint_imports: Arc::new(Mutex::new(Vec::new())),
        model_endpoint_health: Arc::new(Mutex::new(BTreeMap::new())),
        events: events.clone(),
        agent_name_gate: Default::default(),
        sessions,
        session_view_focus: Arc::new(Mutex::new(load_session_view_focus(
            &session_view_focus_memory_dir,
        ))),
        command_dedup: Arc::new(Mutex::new(CommandDedupCache::default())),
        semantic_delivery: Arc::new(SemanticEventDelivery::new(events.clone())),
        web_instance: Arc::new(Mutex::new(web_instance)),
        web_instance_registration: Arc::new(Mutex::new(None)),
        command_lanes: Arc::new(Mutex::new(HashMap::new())),
        command_global_barrier: Arc::new(RwLock::new(())),
        mem_epoch: Arc::new(RwLock::new(1)),
        agent_api,
        external_access: Default::default(),
        debug,
        runtime_log,
        lifecycle_diagnostics: diagnostics.clone(),
        runtime_started_at: agent_core::local_datetime_label(),
        upgrade: self_upgrade::new_upgrade_runtime(std::env::current_exe().ok()),
        restart_notify: Arc::new(Notify::new()),
        restart_args: Arc::new(args.to_vec()),
        restart_public_token: token.clone(),
        mem_mail_runtime: Arc::new(MemMailRuntime::default()),
        mailbox_state_cache: Arc::new(Mutex::new(HashMap::new())),
        mailbox_send_receipt_watch: Arc::new(Mutex::new(BTreeSet::new())),
        mailbox_mutation: Default::default(),
        mailbox_send_lane_locks: Arc::new(Mutex::new(HashMap::new())),
        resource_samples: Arc::new(session_resource_monitor::ResourceSampleCache::new()),
        file_previews: Arc::new(file_preview::FilePreviewLinks::default()),
    };
    // Best-effort removal of stale upgrade backups (older than one day)
    // left next to the executable by previous self upgrades.
    if let Some(executable) = state.upgrade.executable_path.as_deref() {
        self_upgrade::cleanup_upgrade_leftovers(executable);
    }
    let cleanup_guard = WebRuntimeCleanupGuard::new(&state);

    // Session restore no longer blocks the listener: the web UI gets its first
    // (possibly empty) snapshot immediately while sessions are restored in the
    // background. A fresh Hello with the full snapshot is broadcast once the
    // restore finishes.
    spawn_event_bridge(state.clone());
    spawn_timer_scheduler(state.clone());
    session_resource_monitor::spawn_session_resource_monitor(state.clone());
    session_work_file_monitor::spawn_session_work_file_monitor(state.clone());
    spawn_mailbox_scheduler(state.clone());
    choice::spawn_scheduler(state.clone());
    spawn_conversation_rolling_loop(state.clone());

    // Claim Checking before clients can observe an idle startup snapshot.
    self_upgrade::start_check(&state.upgrade);
    let listener = bind_web_listener(launch.port, launch.public_access, preferred_web_port)
        .await
        .map_err(|error| friendly_bind_error(error, launch.port))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    state
        .listen_port
        .store(port, std::sync::atomic::Ordering::SeqCst);
    // Register signal streams before publishing any readiness milestone so an
    // immediate terminal/service stop cannot fall through to the OS default.
    let shutdown_monitor = crate::os::ShutdownSignalMonitor::capture(launch_parent);
    diagnostics.checkpoint(
        "listener_bound",
        serde_json::json!({
            "port": port,
            "public_access": launch.public_access,
        }),
    );
    let app = build_router(state.clone(), port);
    let local_url = format!("http://127.0.0.1:{port}/");
    let public_url = token
        .as_deref()
        .and_then(|token| public_access_url(launch.public_host.as_deref(), port, token));
    let browser_url = public_url.as_deref().unwrap_or(&local_url).to_string();
    publish_running_instance_info(
        &state,
        port,
        token.as_deref(),
        &browser_url,
        launch.public_access,
        launch_parent,
    )?;
    if let Err(error) = publish_web_instance_registration(&state) {
        eprintln!("[timem_web_instance_registry_warning] {error}");
    }
    if launch.public_access {
        if public_url.is_none() {
            println!(
                "Could not detect a reachable server address. Set TIMEM_PUBLIC_HOST or pass --public-host <host> to get a remote browser URL."
            );
        }
        println!(
            "Public mode is enabled. Remote browser, API, upload, and WebSocket access require the token in the URL; loopback access on this machine needs no token."
        );
        println!("Local access: {local_url}");
    }
    spawn_background_session_restore(state.clone());
    let _ = schedule_selected_session_mcp_refreshes(&state);
    if launch.open_browser && !launch.public_access && !restarted_by_upgrade {
        if should_auto_open_browser() {
            if let Err(error) = open_browser(&local_url) {
                eprintln!("Could not open the browser automatically: {error}");
                eprintln!("Open the final URL below manually.");
            }
        } else {
            println!("[INFO] No local graphical session detected; browser auto-open skipped.");
        }
    }
    println!(
        "The server is bound to {}. Stop with Ctrl+C. Timem Web is ready at",
        web_bind_host(launch.public_access),
    );
    println!(
        "{}",
        highlighted_browser_url(&browser_url, stdout_supports_color())
    );
    // Full MEM scans never run on startup or ordinary history writes. Settings
    // commands may run them explicitly. The fallback checkpoints a tiny cumulative
    // runtime counter every 15 minutes and scans only when due and fully idle.
    // One-time startup sweep: legacy mb-... spool directories that no stored
    // session claims move to their id_... location without waiting for the
    // first UI connect. Claimed names come straight from the stored
    // mailbox.json files, so the identity migration keeps its rename order.
    if let Ok(store) = current_session_store(&state) {
        let claimed = collect_stored_mailbox_names(&store);
        crate::mailbox::migrate_unclaimed_mailbox_dirs(
            &crate::mailbox::mailbox_spool_root(),
            &claimed,
        );
    }
    spawn_idle_temporary_maintenance_loop(state.clone());
    spawn_model_endpoint_health_scanner(state.clone());
    spawn_startup_native_compaction_probes(&state);
    let shutdown_reason = Arc::new(Mutex::new(None));
    let serve_result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(
        shutdown_monitor,
        Arc::clone(&shutdown_reason),
        state.restart_notify.clone(),
        diagnostics.clone(),
    ))
    .await
    .map_err(|error| error.to_string());
    serve_result?;
    diagnostics.event("graceful_shutdown_cleanup_started", serde_json::Value::Null);
    // The server did start and serve; anything failing from here on is a
    // shutdown-phase error. Tag it so the entry point reports it as such
    // instead of "could not start".
    cleanup_guard
        .cleanup()
        .map_err(|error| format!("{SHUTDOWN_PHASE_ERROR_PREFIX}{error}"))?;
    agent_core::resource_caps::cleanup_instance_resource_limits();
    diagnostics.event("graceful_shutdown_completed", serde_json::Value::Null);
    let reason = shutdown_reason
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .unwrap_or(WebExitReason::ServerCompleted);
    let successor = if reason == WebExitReason::RestartRequested {
        Some(self_upgrade::take_successor(&state.upgrade)?)
    } else {
        None
    };
    Ok((reason, successor))
}

pub(crate) struct UpgradeRestart {
    token: Option<String>,
}

pub(crate) fn prepare_restart(
    args: &[String],
    restarted: bool,
    token: Option<String>,
    ready: Option<&std::ffi::OsStr>,
) -> Result<Option<UpgradeRestart>, String> {
    if !restarted {
        return if ready.is_some() {
            Err("upgrade_handoff_missing_parent".into())
        } else {
            Ok(None)
        };
    }
    let launch = WebLaunchOptions::parse(args)?;
    if launch.public_access
        && !token.as_ref().is_some_and(|t| {
            t.len() == ACCESS_TOKEN_BYTES * 2 && t.bytes().all(|b| b.is_ascii_hexdigit())
        })
    {
        return Err("upgrade_handoff_invalid_token".into());
    }
    // Older hosts send only the restart marker and optional public token.
    if let Some(ready) = ready {
        await_upgrade_handoff(ready)?;
    }
    Ok(Some(UpgradeRestart {
        token: token.filter(|_| launch.public_access),
    }))
}

fn await_upgrade_handoff(ready: &std::ffi::OsStr) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut file = std::fs::File::create_new(ready).map_err(|_| "upgrade_ready_create_failed")?;
    writeln!(
        file,
        "{} {}",
        std::process::id(),
        self_upgrade::current_workspace_version()
    )
    .map_err(|_| "upgrade_ready_write_failed")?;
    drop(file);
    let mut signal = [0];
    if std::io::stdin().read_exact(&mut signal).is_err() || signal != [1] {
        return Err("upgrade_handoff_aborted".into());
    }
    Ok(())
}

fn shutdown_trigger_exit_reason(trigger: crate::os::ShutdownTrigger) -> WebExitReason {
    match trigger {
        crate::os::ShutdownTrigger::CtrlC => WebExitReason::CtrlC,
        #[cfg(unix)]
        crate::os::ShutdownTrigger::Sigterm => WebExitReason::Sigterm,
        #[cfg(unix)]
        crate::os::ShutdownTrigger::Sighup => WebExitReason::Sighup,
        crate::os::ShutdownTrigger::ParentProcessExited => WebExitReason::ParentProcessExited,
    }
}

async fn shutdown_signal(
    monitor: crate::os::ShutdownSignalMonitor,
    selected_reason: Arc<Mutex<Option<WebExitReason>>>,
    restart_notify: Arc<Notify>,
    diagnostics: LifecycleDiagnostics,
) {
    let reason = tokio::select! {
        trigger = monitor.detect() => shutdown_trigger_exit_reason(trigger),
        _ = restart_notify.notified() => WebExitReason::RestartRequested,
    };
    diagnostics.event(
        "shutdown_trigger_received",
        serde_json::json!({"reason": reason.label()}),
    );
    *selected_reason
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reason);
}

#[cfg(test)]
fn web_shutdown_signal_names() -> &'static [&'static str] {
    crate::os::shutdown_signal_names()
}

#[cfg(all(test, unix))]
fn launch_parent_has_exited(initial_parent_pid: u32, current_parent_pid: u32) -> bool {
    crate::os::launch_parent_has_exited(initial_parent_pid, current_parent_pid)
}

struct WebRuntimeCleanupGuard {
    state: AppState,
    cleaned: bool,
}

impl WebRuntimeCleanupGuard {
    fn new(state: &AppState) -> Self {
        Self {
            state: state.clone(),
            cleaned: false,
        }
    }

    fn cleanup(mut self) -> Result<(), String> {
        let result = shutdown_web_runtime(&self.state);
        // Mark cleaned regardless of outcome: Drop must never repeat a shutdown
        // that already ran, whether or not it reported an error.
        self.cleaned = true;
        result
    }
}

impl Drop for WebRuntimeCleanupGuard {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        if let Err(error) = shutdown_web_runtime(&self.state) {
            eprintln!("[timem_web_cleanup_error] {error}");
        }
        self.cleaned = true;
    }
}

/// Exports each live worker's dynamic prompt context and atomically persists
/// it next to the session history so a restarted runtime can resume the model
/// context. Called before worker shutdown; the worker answer acts as a barrier
/// so the snapshot always reflects an idle worker.
fn persist_prompt_context_snapshots(
    state: &AppState,
    manager: &CoreSessionWorkerManager,
) -> Result<(), String> {
    let mut first_error = None;
    let worker_states = manager
        .statuses()
        .into_iter()
        .map(|status| (status.identity.worker_id, status.state))
        .collect::<BTreeMap<_, _>>();
    // Match restore's authoritative owner, never BTreeMap worker ordering.
    let owners: Vec<_> = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?
        .iter()
        .map(|(id, session)| (id.clone(), session.primary_worker_id.clone()))
        .collect();
    for (session_id, primary) in owners {
        // A stopped/stopping worker's context was already persisted by its
        // explicit SessionStop. Invalidate-and-export would fail here and
        // destroy that last usable snapshot during unrelated runtime shutdown.
        if worker_states.get(&primary).is_some_and(|state| {
            matches!(
                state,
                CoreSessionWorkerLifecycleState::Stopped
                    | CoreSessionWorkerLifecycleState::Stopping
            )
        }) {
            continue;
        }
        let had_snapshot = current_session_store(state)?
            .prompt_context_path_for_session(&session_id)
            .try_exists()
            .map_err(|error| format!("prompt_context_stat_failed:{error}"))?;
        // Invalidate first: any export/write failure must not retain an older
        // generation. The snapshot is a single-use handoff; a stale one is
        // worse than none because restore would resurrect the wrong context.
        if let Err(error) = remove_prompt_context_snapshot(state, &session_id) {
            first_error.get_or_insert(error);
            continue;
        }
        let Some(handle) = manager.handle(&primary) else {
            if had_snapshot {
                first_error
                    .get_or_insert_with(|| format!("prompt_context_owner_missing:{session_id}"));
            }
            continue;
        };
        match handle.export_dynamic_context() {
            Ok(Ok(snapshot)) => {
                if let Err(error) = write_prompt_context_snapshot(state, &session_id, &snapshot) {
                    first_error.get_or_insert(error);
                }
            }
            // A busy worker cannot answer within the bounded shutdown wait, so
            // its context cannot be exported and the invalidated snapshot stays
            // gone. That is an expected skip during shutdown, not a runtime
            // failure: report it, but do not fail the shutdown (which would
            // surface as a bogus "could not start" on the next launch).
            Ok(Err(error)) | Err(error) if error == "prompt_context_export_timeout" => {
                eprintln!(
                    "[timem_web_warning] prompt_context_export_skipped session_id={session_id:?} reason={error}"
                );
            }
            // Shutdown continues, but the caller receives the persistence failure.
            Ok(Err(error)) | Err(error) => {
                eprintln!(
                    "[timem_web_warning] prompt_context_export_skipped session_id={session_id:?} reason={error}"
                );
                first_error.get_or_insert_with(|| {
                    format!("prompt_context_export_failed:{session_id}:{error}")
                });
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn persist_prompt_context_snapshot_for_session(
    state: &AppState,
    session_id: &str,
    handle: &CoreSessionWorkerHandle,
) -> Result<(), String> {
    remove_prompt_context_snapshot(state, session_id)?;
    match handle.export_dynamic_context() {
        Ok(Ok(snapshot)) => write_prompt_context_snapshot(state, session_id, &snapshot),
        Ok(Err(error)) | Err(error) => {
            Err(format!("prompt_context_export_failed:{session_id}:{error}"))
        }
    }
}

/// Persists the worker context before an explicit SessionStop tears the worker
/// down. A repeated stop is a no-op: the previous stop snapshot is the last
/// usable generation and must not be replaced by a failed export.
fn persist_session_stop_context_snapshot(state: &AppState, session_id: &str) -> Result<(), String> {
    let worker_id = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?
        .get(session_id)
        .map(|session| session.primary_worker_id.clone())
        .ok_or_else(|| "session_not_found".to_string())?;
    if worker_id.is_empty() {
        return Ok(());
    }
    let lifecycle = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?
        .statuses()
        .into_iter()
        .find(|status| status.identity.worker_id == worker_id)
        .map(|status| status.state);
    if !matches!(lifecycle, Some(CoreSessionWorkerLifecycleState::Running)) {
        return Ok(());
    }
    let handle = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?
        .handle(&worker_id)
        .ok_or_else(|| "session_worker_not_found".to_string())?;
    persist_prompt_context_snapshot_for_session(state, session_id, &handle)
}

fn remove_prompt_context_snapshot(state: &AppState, session_id: &str) -> Result<(), String> {
    let path = current_session_store(state)?.prompt_context_path_for_session(session_id);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("prompt_context_remove_failed:{error}")),
    }
}

fn write_prompt_context_snapshot(
    state: &AppState,
    session_id: &str,
    snapshot: &agent_core::DynamicContextSnapshot,
) -> Result<(), String> {
    remove_prompt_context_snapshot(state, session_id)?;
    if snapshot.is_empty() {
        return Ok(());
    }
    let payload = serde_json::to_string(snapshot)
        .map_err(|error| format!("prompt_context_serialize_failed:{error}"))?;
    if payload.len() as u64 > MAX_PROMPT_CONTEXT_SNAPSHOT_BYTES {
        return Err("prompt_context_snapshot_too_large".to_string());
    }
    let store = current_session_store(state)?;
    let path = store.prompt_context_path_for_session(session_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("prompt_context_dir_failed:{error}"))?;
    }
    agent_core::atomic_write_file(&path, payload.as_bytes())
        .map_err(|error| format!("prompt_context_write_failed:{error}"))?;
    Ok(())
}

fn shutdown_web_runtime(state: &AppState) -> Result<(), String> {
    state.external_access.clear();
    state.agent_api.clear_scoped();
    let mut first_error = None;
    match state.web_instance_registration.lock() {
        Ok(mut registration) => {
            registration.take();
        }
        Err(_) => {
            first_error.get_or_insert_with(|| "web_instance_registry_poisoned".to_string());
        }
    }

    match state.manager.lock() {
        Ok(mut manager) => {
            let manager = std::mem::take(&mut *manager);
            if let Err(error) = persist_prompt_context_snapshots(state, &manager) {
                first_error.get_or_insert(error);
            }
            if let Err(error) = manager.shutdown_all_detached() {
                first_error.get_or_insert(error);
            }
        }
        Err(_) => {
            first_error.get_or_insert_with(|| "worker_manager_poisoned".to_string());
        }
    }

    let fallback_memory_dir =
        web_layout_for_space(&state.template.data_dir, &state.template.initial_space).memory_dir();
    let memory_dir = match state.mem.lock() {
        Ok(mut mem) => {
            mem.mcp_runtime.disconnect_all();
            if let Err(error) = checkpoint_temporary_maintenance_runtime(&mut mem, Instant::now()) {
                first_error.get_or_insert(error);
            }
            mem.layout.memory_dir()
        }
        Err(_) => {
            first_error.get_or_insert_with(|| "mem_state_poisoned".to_string());
            fallback_memory_dir
        }
    };

    FileToolJobStore::new(&memory_dir).terminate_owned_running();

    if let Some(debug) = state.debug.as_ref() {
        if let Err(error) = debug.cleanup() {
            first_error.get_or_insert(error);
        }
    }

    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

async fn performance_trace(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
    Json(trace): Json<ClientPerformanceTrace>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !state.runtime_log.enabled() {
        return StatusCode::NO_CONTENT.into_response();
    }
    match state.runtime_log.record_client(
        &trace.stage,
        trace.session_id,
        trace.command_id,
        trace.turn_id,
        trace.elapsed_ms,
        trace.event_count,
    ) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

const MAX_DEBUG_FILE_PREVIEW_BYTES: u64 = 256 * 1024;
/// Native HTML rendering bypasses the escaped-text pipeline, so large prompt
/// dumps (often several hundred KB) still render in the browser directly.
const MAX_DEBUG_HTML_RENDER_BYTES: u64 = 32 * 1024 * 1024;

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
/// Resolves a browse target inside one session's debug directory. The joined
/// path must stay inside that directory; any escape attempt is rejected.
fn resolve_debug_browse_target(root: &Path, sub_path: &str) -> Result<PathBuf, String> {
    let sub_path = sub_path.trim_start_matches('/');
    if sub_path.is_empty() {
        return Ok(root.to_path_buf());
    }
    let target = root.join(sub_path);
    let canonical_root = root
        .canonicalize()
        .map_err(|_| "debug_dir_unavailable".to_string())?;
    let canonical_target = target
        .canonicalize()
        .map_err(|_| "debug_path_not_found".to_string())?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err("debug_path_outside_session".to_string());
    }
    Ok(canonical_target)
}

fn is_html_debug_file(target: &Path, sub_path: &str) -> bool {
    let name = sub_path.rsplit('/').next().unwrap_or(sub_path);
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".html")
        || lower.ends_with(".htm")
        || target
            .extension()
            .map(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
            .unwrap_or(false)
}

fn debug_browse_page(session_id: &str, sub_path: &str, body_html: &str) -> String {
    let style = "font-family:ui-monospace,monospace;margin:1rem;background:#111;color:#ddd";
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Timem debug</title><style>body{{{style}}}a{{color:#7ab7ff;text-decoration:none}}a:hover{{text-decoration:underline}}li{{list-style:none;padding:.15rem 0}}.dir{{color:#ffd479}}pre{{background:#1b1b1b;padding:.75rem;overflow:auto;border-radius:6px}}h1{{font-size:1rem}}.err{{color:#ff7a7a}}</style></head><body><h1>DEBUG: {session}/{path}</h1>{body}</body></html>",
        style = style,
        session = html_escape(session_id),
        path = html_escape(sub_path),
        body = body_html,
    )
}

fn debug_browse_listing(session_id: &str, sub_path: &str, dir: &Path) -> String {
    let mut entries: Vec<(bool, String, u64)> = Vec::new();
    if let Ok(read_dir) = std::fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            entries.push((is_dir, name, size));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut body = String::from("<ul>");
    if !sub_path.is_empty() {
        let parent = sub_path
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        body.push_str(&format!(
            "<li><a href=\"?session_id={session}&path={parent}\">../</a></li>",
            session = html_escape(session_id),
            parent = html_escape(&parent),
        ));
    }
    for (is_dir, name, size) in entries {
        let child = if sub_path.is_empty() {
            name.clone()
        } else {
            format!("{sub_path}/{name}")
        };
        body.push_str(&format!(
            "<li><a class=\"{class}\" href=\"?session_id={session}&path={child}\">{name}</a>{suffix}</li>",
            class = if is_dir { "dir" } else { "" },
            session = html_escape(session_id),
            child = html_escape(&child),
            name = html_escape(&name),
            suffix = if is_dir { "/".to_string() } else { format!(" ({size} bytes)") },
        ));
    }
    body.push_str("</ul>");
    debug_browse_page(session_id, sub_path, &body)
}

fn debug_browse_file(session_id: &str, sub_path: &str, file: &Path) -> String {
    let total_bytes = std::fs::metadata(file).map(|meta| meta.len()).unwrap_or(0);
    // Oversized files still preview their head, cut at a line boundary:
    // dump files append records newest-first, so the head already shows
    // the freshest entries a reader is looking for, and the full file
    // stays one click away through the download link.
    let truncated = total_bytes > MAX_DEBUG_FILE_PREVIEW_BYTES;
    let mut head: Vec<u8> = Vec::new();
    let mut read_failed = false;
    match std::fs::File::open(file) {
        Ok(opened) => {
            let mut limited = std::io::Read::take(opened, MAX_DEBUG_FILE_PREVIEW_BYTES);
            if std::io::Read::read_to_end(&mut limited, &mut head).is_err() {
                read_failed = true;
            }
        }
        Err(_) => read_failed = true,
    }
    let mut cut_note = String::new();
    if truncated {
        cut_note = match head.iter().rposition(|byte| *byte == b'\n') {
            Some(line_end) => {
                head.truncate(line_end + 1);
                " (truncated at a line boundary)".to_string()
            }
            None => " (truncated)".to_string(),
        };
    }
    let body = if read_failed {
        "<p class=\"err\">debug_file_read_failed</p>".to_string()
    } else {
        let notice = if truncated {
            format!(
                "<p class=\"err\">File is {total} bytes; showing the first {shown} bytes{cut}. <a href=\"?session_id={session}&amp;path={path}&amp;download=true\">Download the full file</a>.</p>",
                total = total_bytes,
                shown = head.len(),
                cut = cut_note,
                session = html_escape(session_id),
                path = html_escape(sub_path),
            )
        } else {
            String::new()
        };
        format!(
            "{notice}<pre>{}</pre>",
            html_escape(&String::from_utf8_lossy(&head))
        )
    };
    debug_browse_page(session_id, sub_path, &body)
}

async fn debug_browse(
    State((state, _)): State<(AppState, u16)>,
    Query(query): Query<DebugBrowseQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, query.token.as_deref(), &headers, *connect_info) {
        // A bare 401 reads as "broken page" in the browser. Explain what
        // happened and how to recover (reopen the authenticated WebUI URL).
        return (
            StatusCode::UNAUTHORIZED,
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            )],
            debug_browse_page(
                &query.session_id,
                query.path.as_deref().unwrap_or(""),
                "<p class=\"err\">Authentication failed: the debug view needs the WebUI access token. Reopen the WebUI with the full authenticated URL (including ?token=...) printed at timem startup, then open the DEBUG link again.</p>",
            ),
        )
            .into_response();
    }
    let Some(debug) = state.debug.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            )],
            debug_browse_page(
                &query.session_id,
                "",
                "<p class=\"err\">Debug store is disabled on this instance.</p>",
            ),
        )
            .into_response();
    };
    let root = match debug.session_dir(&query.session_id) {
        Ok(root) => root,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                [(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/html; charset=utf-8"),
                )],
                debug_browse_page(
                    &query.session_id,
                    "",
                    &format!("<p class=\"err\">{}</p>", html_escape(&error)),
                ),
            )
                .into_response();
        }
    };
    let sub_path = query.path.clone().unwrap_or_default();
    // HTML files render natively in the browser instead of the escaped
    // text preview, so debug artifacts (e.g. saved pages) stay usable.
    if let Ok(target) = resolve_debug_browse_target(&root, &sub_path) {
        if query.download {
            if let Ok(bytes) = std::fs::read(&target) {
                let filename = target
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "debug_file".to_string());
                let disposition =
                    HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
                return (
                    StatusCode::OK,
                    [
                        (
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/octet-stream"),
                        ),
                        (header::CONTENT_DISPOSITION, disposition),
                    ],
                    bytes,
                )
                    .into_response();
            }
        }
        if is_html_debug_file(&target, &sub_path) {
            let too_large = std::fs::metadata(&target)
                .map(|meta| meta.len() > MAX_DEBUG_HTML_RENDER_BYTES)
                .unwrap_or(false);
            if !too_large {
                if let Ok(bytes) = std::fs::read(&target) {
                    return debug_html_response(bytes.into());
                }
            }
        }
    }
    let html = match resolve_debug_browse_target(&root, &sub_path) {
        Ok(target) if target.is_dir() => {
            debug_browse_listing(&query.session_id, &sub_path, &target)
        }
        Ok(target) => debug_browse_file(&query.session_id, &sub_path, &target),
        Err(error) => debug_browse_page(
            &query.session_id,
            &sub_path,
            &format!("<p class=\"err\">{}</p>", html_escape(&error)),
        ),
    };
    debug_html_response(html.into())
}

/// Debug browse pages embed inline scripts (auto-refresh, reset button);
/// the default `script-src 'self'` policy would block them.
fn debug_html_response(body: axum::body::Bytes) -> Response {
    let mut response = (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        )],
        body,
    )
        .into_response();
    // Debug pages embed inline scripts (auto-refresh, reset button); set the
    // relaxed policy here so the default security-header middleware keeps it.
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; font-src 'self' data:; form-action 'none'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    response
}
fn client_command_trace_fields(command: &ClientCommand) -> (&'static str, Option<String>) {
    match command {
        ClientCommand::DefaultSkills {
            action: DefaultSkillAction::ApplyAll { .. },
        } => ("default_skills_apply_all", None),
        ClientCommand::TurnSubmit { session_id, .. } => ("turn_submit", Some(session_id.clone())),
        ClientCommand::TurnSupplement { session_id, .. } => {
            ("turn_supplement", Some(session_id.clone()))
        }
        ClientCommand::TurnCancel { session_id, .. } => ("turn_cancel", Some(session_id.clone())),
        ClientCommand::TimerCreate { session_id, .. } => ("timer_create", Some(session_id.clone())),
        ClientCommand::TimerDelete { session_id, .. } => ("timer_delete", Some(session_id.clone())),
        ClientCommand::TimerToggle { session_id, .. } => ("timer_toggle", Some(session_id.clone())),
        ClientCommand::MailboxClear { session_id, .. } => {
            ("mailbox_clear", Some(session_id.clone()))
        }
        ClientCommand::MailboxGet { session_id, .. } => ("mailbox_get", Some(session_id.clone())),
        ClientCommand::TimerUpdate { session_id, .. } => ("timer_update", Some(session_id.clone())),
        _ => ("other", None),
    }
}

async fn debug_reset_statistics(
    State((state, _)): State<(AppState, u16)>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> StatusCode {
    if !authorized_api_request(&state, query.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED;
    }
    let Some(debug) = state.debug.as_ref() else {
        return StatusCode::NOT_FOUND;
    };
    match debug.reset_statistics(&query.session_id) {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

async fn debug_stats_version(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(debug) = state.debug.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Json(json!({ "version": debug.stats_version() })).into_response()
}

async fn upgrade_status(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({
        "phase": self_upgrade::snapshot_phase(&state.upgrade),
        "current_version": self_upgrade::current_workspace_version(),
    }))
    .into_response()
}

async fn upgrade_check(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !self_upgrade::start_check(&state.upgrade) {
        return (StatusCode::CONFLICT, Json(json!({"error":"upgrade_busy"}))).into_response();
    }
    StatusCode::ACCEPTED.into_response()
}

async fn upgrade_apply(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !self_upgrade::start_apply(&state) {
        return (StatusCode::CONFLICT, Json(json!({"error":"upgrade_busy"}))).into_response();
    }
    StatusCode::ACCEPTED.into_response()
}

async fn upgrade_restart(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match self_upgrade::snapshot_phase(&state.upgrade) {
        UpgradePhase::PendingRestart { .. } => {
            state.restart_notify.notify_one();
            StatusCode::ACCEPTED.into_response()
        }
        _ => (
            StatusCode::CONFLICT,
            Json(json!({"error": "restart_requires_pending_upgrade"})),
        )
            .into_response(),
    }
}

/// Apply the instance resource caps recorded in the active space settings.
/// Called after the settings load at startup and after a space switch, so
/// the kernel bound always matches the settings the UI shows.
fn apply_instance_resource_caps_from_mem(mem: &WebMemState) {
    agent_core::resource_caps::configure_instance_resource_caps_from_config(
        agent_core::resource_caps::SystemResourceCapConfig {
            cpu_enabled: mem.settings.system_cpu_cap_enabled,
            cpu_percent: mem.settings.system_cpu_cap_percent,
            mem_enabled: mem.settings.system_mem_cap_enabled,
            mem_percent: mem.settings.system_mem_cap_percent,
        },
    );
}

/// Trim trailing zeros from a fixed-point number ("23.80" -> "23.8").
fn trim_float(value: String) -> String {
    if value.contains('.') {
        value
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        value
    }
}

/// Render the cgroup v2 CPU "quota period" pair (microseconds) in cores.
fn format_cpu_cores(limit: &str) -> Option<String> {
    let mut parts = limit.split_whitespace();
    let quota: f64 = parts.next()?.parse().ok()?;
    let period: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || quota < 0.0 || period <= 0.0 {
        return None;
    }
    let cores = quota / period;
    Some(format!(
        "{} {}",
        trim_float(format!("{:.2}", cores)),
        if (cores - 1.0).abs() < f64::EPSILON {
            "core"
        } else {
            "cores"
        }
    ))
}

/// Render a byte count in MB or GB (1024-based, matching the WebUI).
fn format_memory_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{} GB", trim_float(format!("{:.2}", value / GB)))
    } else if value >= MB {
        format!("{} MB", trim_float(format!("{:.2}", value / MB)))
    } else {
        format!("{bytes} B")
    }
}

/// Memory limits arrive as `high=<bytes>; max=<bytes>` (or a bare byte count
/// in older projections). Keep the labels and humanize each value.
fn format_memory_limit(limit: &str) -> String {
    limit
        .split(';')
        .map(|segment| {
            let segment = segment.trim();
            match segment.split_once('=') {
                Some((key, value)) => match value.trim().parse::<u64>() {
                    Ok(bytes) => format!("{} {}", key.trim(), format_memory_bytes(bytes)),
                    Err(_) => segment.to_string(),
                },
                None => match segment.parse::<u64>() {
                    Ok(bytes) => format_memory_bytes(bytes),
                    Err(_) => segment.to_string(),
                },
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// One startup-log line for one cap dimension. The line always states the
/// configured intent and the kernel outcome, including disabled/unavailable
/// dimensions, so the startup log is a complete picture.
fn cap_summary_line(
    label: &str,
    dimension: &WireResourceCapDimension,
    render_limit: fn(&str) -> String,
) -> String {
    let intent = if dimension.enabled {
        format!("{}%", dimension.percent)
    } else {
        "off".to_string()
    };
    let state = match (
        dimension.kernel.as_str(),
        dimension.limit.as_deref(),
        dimension.reason.as_deref(),
    ) {
        ("applied", Some(limit), _) => format!("applied ({})", render_limit(limit)),
        ("applied", None, _) => "applied".to_string(),
        (kernel, _, Some(reason)) => format!("{kernel} ({reason})"),
        (kernel, _, None) => kernel.to_string(),
    };
    format!("[resource_caps] {label} limit: {intent} {state}")
}

fn resource_caps_summary_lines(caps: &WireResourceCaps) -> Vec<String> {
    vec![
        cap_summary_line("CPU", &caps.cpu, |limit| {
            format_cpu_cores(limit).unwrap_or_else(|| format!("quota period: {limit}"))
        }),
        cap_summary_line("MEM", &caps.mem, format_memory_limit),
    ]
}

fn print_instance_resource_caps_summary(mem: &WebMemState) {
    for line in resource_caps_summary_lines(&resource_caps_projection(&mem.settings)) {
        eprintln!("{line}");
    }
}

/// Password buffer that zeroizes its bytes on drop, so every early-return
/// path wipes the secret instead of leaving it in freed heap memory.
struct ZeroizingPassword(String);

impl ZeroizingPassword {
    fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl Drop for ZeroizingPassword {
    fn drop(&mut self) {
        // Safety: the buffer is dropped immediately after zeroizing, so the
        // (possibly non-UTF-8) transient state is never observable.
        unsafe { self.0.as_mut_vec() }.fill(0);
    }
}

/// Kernel-facing projection of one cap dimension for the WebUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct WireResourceCapDimension {
    enabled: bool,
    percent: f64,
    /// applied | disabled | unavailable | unsupported
    kernel: String,
    /// The platform-native kernel value while applied ("quota period" or
    /// the byte bound), for display.
    limit: Option<String>,
    reason: Option<String>,
    /// Stable machine-readable blocker for locally actionable guidance.
    /// Today: "shared-instance-root" when the login session cgroup is shared
    /// with unrelated processes, which makes memory caps unenforceable until
    /// Timem runs in its own scope.
    blocker: Option<String>,
    /// True when root can make this dimension usable right now.
    escalation_required: bool,
}

/// Kernel-facing projection of both cap dimensions for the WebUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct WireResourceCaps {
    cpu: WireResourceCapDimension,
    mem: WireResourceCapDimension,
    scope: String,
}

fn wire_cap_dimension(
    enabled: bool,
    percent: f64,
    applied: Option<&agent_core::resource_caps::ResourceCapStatus>,
    readiness: &agent_core::resource_caps::ResourceCapReadiness,
) -> WireResourceCapDimension {
    let escalation_required = matches!(
        readiness,
        agent_core::resource_caps::ResourceCapReadiness::NeedsEscalation { .. }
    );
    // A structural readiness verdict is more truthful than the low-level
    // kernel write error that follows from it (for example EACCES on a
    // controller that the kernel cannot enable in a threaded subtree). The
    // apply error stays the fallback when readiness itself is fine.
    let readiness_reason = match readiness {
        agent_core::resource_caps::ResourceCapReadiness::Unavailable { reason } => {
            Some(reason.clone())
        }
        _ => None,
    };
    let blocker = match readiness {
        agent_core::resource_caps::ResourceCapReadiness::Unavailable { reason }
            if reason == agent_core::resource_caps::SHARED_INSTANCE_ROOT_REASON =>
        {
            Some("shared-instance-root".to_string())
        }
        _ => None,
    };
    let (kernel, reason, limit) = match applied {
        Some(agent_core::resource_caps::ResourceCapStatus::Applied { limit }) => {
            ("applied", None, Some(limit.clone()))
        }
        Some(agent_core::resource_caps::ResourceCapStatus::Disabled) => ("disabled", None, None),
        Some(agent_core::resource_caps::ResourceCapStatus::Unsupported) => {
            ("unsupported", None, None)
        }
        Some(agent_core::resource_caps::ResourceCapStatus::Unavailable { reason }) => (
            "unavailable",
            readiness_reason.clone().or_else(|| Some(reason.clone())),
            None,
        ),
        None => (
            "unavailable",
            Some("caps have not been applied yet".to_string()),
            None,
        ),
    };
    WireResourceCapDimension {
        enabled,
        percent,
        kernel: kernel.to_string(),
        limit,
        reason,
        blocker,
        escalation_required,
    }
}

fn resource_caps_projection(settings: &WebMemSettings) -> WireResourceCaps {
    let readiness = agent_core::resource_caps::probe_instance_resource_caps();
    let application = agent_core::resource_caps::instance_resource_caps_application();
    let (cpu_status, mem_status) = match application.as_ref() {
        Some(application) => (Some(&application.cpu), Some(&application.mem)),
        None => (None, None),
    };
    let scope = application
        .as_ref()
        .map(|application| application.scope.clone())
        .filter(|scope| !scope.is_empty())
        .unwrap_or_else(|| readiness.scope.clone());
    WireResourceCaps {
        cpu: wire_cap_dimension(
            settings.system_cpu_cap_enabled,
            settings.system_cpu_cap_percent,
            cpu_status,
            &readiness.cpu,
        ),
        mem: wire_cap_dimension(
            settings.system_mem_cap_enabled,
            settings.system_mem_cap_percent,
            mem_status,
            &readiness.mem,
        ),
        scope,
    }
}

fn build_router(state: AppState, port: u16) -> Router {
    build_browser_router(
        (state, port),
        BrowserRouteHandlers {
            health: get(health),
            snapshot: get(snapshot),
            attach_sessions: get(attach_sessions),
            artifact: get(published_artifact),
            upload: post(upload_file),
            performance_trace: post(performance_trace),
            debug_browse: get(debug_browse),
            file_preview_link: post(file_preview::create_file_preview_link),
            file_preview: get(file_preview::serve_file_preview),
            debug_reset_statistics: post(debug_reset_statistics),
            debug_stats_version: get(debug_stats_version),
            upgrade_status: get(upgrade_status),
            upgrade_check: post(upgrade_check),
            upgrade_apply: post(upgrade_apply),
            upgrade_restart: post(upgrade_restart),
            external_access: get(external_access::get)
                .put(external_access::put)
                .post(external_access::export_connection),
            external_access_recovery: post(external_access::recover),
            external_access_probe: post(external_access::feishu_probe),
            agent_status: get(agent_api::status),
            agent_submit: post(agent_api::submit),
            agent_result: get(agent_api::result),
            agent_recent: get(agent_api::recent),
            websocket: get(websocket),
            static_assets: get(static_asset),
        },
        MAX_UPLOAD_BYTES + 64 * 1024,
        4 * 1024,
        3 * 1024 * 1024,
        external_access_settings_body_limit(),
    )
}

#[derive(Debug, Serialize)]
struct AttachSessionSummary {
    session_id: String,
    display_name: String,
    ordinal: u32,
    state: String,
    working: bool,
    active_turn_id: Option<String>,
    #[serde(serialize_with = "serialize_path_for_user_display")]
    current_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    restart_cwd_decision: Option<RestartCwdDecision>,
    worker_count: usize,
}

fn session_working_for_attach(session: &WebSession) -> bool {
    session.active_turn_id.is_some()
        || session.pending_turn_id.is_some()
        || session.state == "working"
        || session
            .workers
            .iter()
            .any(|worker| worker.state == "working")
}

fn attach_sessions_snapshot(state: &AppState) -> Vec<AttachSessionSummary> {
    let mut sessions: Vec<_> = state
        .sessions
        .lock()
        .map(|sessions| sessions.values().cloned().collect())
        .unwrap_or_default();
    sessions.sort_by(|left, right| {
        left.ordinal
            .cmp(&right.ordinal)
            .then_with(|| left.session_id.cmp(&right.session_id))
    });
    sessions
        .into_iter()
        .map(|session| {
            let working = session_working_for_attach(&session);
            AttachSessionSummary {
                session_id: session.session_id,
                display_name: session.display_name,
                ordinal: session.ordinal,
                state: session.state,
                working,
                active_turn_id: session.active_turn_id,
                current_dir: session.current_dir,
                restart_cwd_decision: session.restart_cwd_decision.clone(),
                worker_count: session.workers.len(),
            }
        })
        .collect()
}

async fn attach_sessions(
    State((state, _)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({ "sessions": attach_sessions_snapshot(&state) })).into_response()
}

#[derive(Deserialize)]
struct ArtifactQuery {
    token: Option<String>,
    session_id: String,
    id: String,
}

async fn published_artifact(
    State((state, _)): State<(AppState, u16)>,
    Query(query): Query<ArtifactQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, query.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !diagram::valid_id(&query.id) || ensure_session_exists(&state, &query.session_id).is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(store) = current_session_store(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    // Return data to the viewer, never an SVG document in the application origin.
    match tokio::task::spawn_blocking(move || store.published_diagram(&query.session_id, &query.id))
        .await
    {
        Ok(Ok(image)) => (
            [
                ("cache-control", "private, no-store"),
                ("x-content-type-options", "nosniff"),
            ],
            Json(image),
        )
            .into_response(),
        Ok(Err("artifact_not_found" | "artifact_session_unavailable")) => {
            StatusCode::NOT_FOUND.into_response()
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn upload_file(
    State((state, _)): State<(AppState, u16)>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
    mut multipart: Multipart,
) -> Response {
    if !authorized_api_request(&state, query.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Err(error) = ensure_restart_cwd_resolved(&state, &query.session_id) {
        return (StatusCode::CONFLICT, Json(json!({ "error": error }))).into_response();
    }
    let result = async {
        let field = multipart
            .next_field()
            .await
            .map_err(|_| "invalid_upload_multipart".to_string())?
            .ok_or_else(|| "upload_file_required".to_string())?;
        if field.name() != Some("file") {
            return Err("upload_file_required".to_string());
        }
        let name = sanitize_upload_name(field.file_name().unwrap_or("upload"))?;
        let bytes = field
            .bytes()
            .await
            .map_err(|_| "upload_read_failed".to_string())?;
        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err("upload_too_large".to_string());
        }
        let attachment = store_upload(&state, &query.session_id, name, bytes.as_ref()).await?;
        publish_semantic(
            &state,
            WireEvent::FileUploaded {
                session_id: query.session_id,
                file: attachment.clone(),
            },
        );
        Ok::<_, String>(attachment)
    }
    .await;
    match result {
        Ok(file) => Json(file).into_response(),
        Err(error) => (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response(),
    }
}

async fn static_asset(
    State((state, _)): State<(AppState, u16)>,
    Query(query): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
    uri: Uri,
) -> Response {
    let token_from_query =
        state.public_access && query.token.as_deref() == Some(state.token.as_str());
    if !authorized_token_or_cookie(&state, query.token.as_deref(), &headers, *connect_info) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"))],
            "Timem Web requires the full authenticated URL printed at startup, including ?token=... .\n",
        )
            .into_response();
    }
    let path = match uri.path() {
        "/" => "/index.html",
        path => path,
    };
    let (asset_path, content_type) = match embedded_web_asset(path) {
        Some(_) => (path, mime_for_path(path)),
        None => ("/index.html", "text/html; charset=utf-8"),
    };
    // Content-hashed build assets are immutable: cache them for a year so
    // reloads reuse the browser cache instead of re-downloading ~1.7MB.
    // The HTML shell must revalidate so a new release is always picked up.
    let cache_control = if asset_path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let accepts_gzip = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|part| part.trim() == "gzip"));
    let body = if accepts_gzip {
        embedded_web_asset_gzip(asset_path).unwrap_or_else(|| {
            embedded_web_asset(asset_path).expect("embedded index asset must exist")
        })
    } else {
        embedded_web_asset(asset_path).expect("embedded index asset must exist")
    };
    let gzip_encoded = accepts_gzip && embedded_web_asset_gzip(asset_path).is_some();
    let mut response = (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static(cache_control),
            ),
            (header::VARY, HeaderValue::from_static("Accept-Encoding")),
        ],
        body,
    )
        .into_response();
    if gzip_encoded {
        response
            .headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        // RFC 9110: content-encoding applies to the selected representation;
        // drop any identity length that no longer matches.
        response.headers_mut().remove(header::CONTENT_LENGTH);
    }
    if token_from_query {
        let port = state.listen_port.load(std::sync::atomic::Ordering::SeqCst);
        if let Ok(cookie) = HeaderValue::from_str(&format!(
            "{}={}; Path=/; SameSite=Strict; HttpOnly; Max-Age=604800",
            web_cookie_name(port),
            state.token
        )) {
            response.headers_mut().insert(header::SET_COOKIE, cookie);
        }
    }
    response
}

fn web_cookie_name(port: u16) -> String {
    format!("timem_web_token_{port}")
}

fn authorized_by_cookie(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(cookie) = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let port = state.listen_port.load(std::sync::atomic::Ordering::SeqCst);
    let namespaced = format!("{}={}", web_cookie_name(port), state.token);
    let legacy = format!("timem_web_token={}", state.token);
    cookie
        .split(';')
        .map(str::trim)
        .any(|part| part == namespaced || part == legacy)
}

fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else if path.ends_with(".woff") {
        "font/woff"
    } else if path.ends_with(".ttf") {
        "font/ttf"
    } else if path.ends_with(".otf") {
        "font/otf"
    } else {
        "application/octet-stream"
    }
}

async fn health(
    State((state, port)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({ "ok": true, "port": port })).into_response()
}

async fn snapshot(
    State((state, port)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(snapshot_for(&state, port)).into_response()
}

async fn websocket(
    ws: WebSocketUpgrade,
    State((state, port)): State<(AppState, u16)>,
    Query(auth): Query<AuthQuery>,
    headers: HeaderMap,
    connect_info: ConnectInfo<SocketAddr>,
) -> Response {
    if !authorized_api_request(&state, auth.token.as_deref(), &headers, *connect_info) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| websocket_delivery::websocket_session(socket, state, port))
}

#[cfg(test)]
fn authorized(state: &AppState, auth: &AuthQuery, headers: &HeaderMap) -> bool {
    // Remote perspective: loopback exemption must not weaken token checks.
    authorized_token_or_cookie(
        state,
        auth.token.as_deref(),
        headers,
        SocketAddr::from(([192, 168, 0, 10], 41000)),
    )
}

fn authorized_token_or_cookie(
    state: &AppState,
    token: Option<&str>,
    headers: &HeaderMap,
    client: SocketAddr,
) -> bool {
    // Public mode trusts same-machine loopback callers exactly like the
    // default loopback-only bind: local access needs no token, so a stale
    // token left in local browser storage must not lock the loopback UI out
    // after the runtime rotates credentials. Remote clients must present the
    // current rotating token (query or cookie).
    if !state.public_access || (client.ip().is_loopback() && host_is_loopback(headers)) {
        return true;
    }
    match token {
        Some(token) => token == state.token,
        None => authorized_by_cookie(state, headers),
    }
}

/// Guards the tokenless loopback exemption against DNS rebinding: a browser
/// page whose domain resolves to 127.0.0.1 would otherwise reach the loopback
/// UI without a token while passing the Origin==Host check. The exemption
/// only applies when the request itself names a loopback host.
fn host_is_loopback(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        // Fail closed when the Host header cannot be inspected.
        return false;
    };
    let host = host.trim();
    let name = if let Some(rest) = host.strip_prefix('[') {
        // IPv6 literal: [::1]:port -> ::1
        rest.split(']').next().unwrap_or(rest)
    } else {
        // IPv4/name literal: strip a trailing numeric port when present.
        match host.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                name
            }
            _ => host,
        }
    };
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn authorized_api_request(
    state: &AppState,
    token: Option<&str>,
    headers: &HeaderMap,
    client: SocketAddr,
) -> bool {
    authorized_token_or_cookie(state, token, headers, client) && request_origin_allowed(headers)
}

fn current_mem_state(state: &AppState) -> Result<WebMemState, String> {
    state
        .mem
        .lock()
        .map(|mem| mem.clone())
        .map_err(|_| "mem_state_poisoned".to_string())
}

fn ensure_session_exists(state: &AppState, session_id: &str) -> Result<(), String> {
    state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .contains_key(session_id)
        .then_some(())
        .ok_or_else(|| "session_not_found".to_string())
}

fn ensure_unique_worker_role_name(
    roles: &[WorkerRole],
    name: &str,
    except_role_id: Option<&str>,
) -> Result<(), String> {
    if roles.iter().any(|role| {
        Some(role.id.as_str()) != except_role_id && role.name.eq_ignore_ascii_case(name)
    }) {
        return Err("worker_role_name_duplicate".to_string());
    }
    Ok(())
}

fn ensure_unique_worker_role_group_name(
    groups: &[WorkerRoleGroup],
    name: &str,
    except_group_id: Option<&str>,
) -> Result<(), String> {
    if groups.iter().any(|group| {
        Some(group.id.as_str()) != except_group_id && group.name.eq_ignore_ascii_case(name)
    }) {
        return Err("worker_role_group_name_duplicate".to_string());
    }
    Ok(())
}

fn ensure_unique_session_group_name(
    groups: &[SessionGroup],
    name: &str,
    except_id: Option<&str>,
) -> Result<(), String> {
    if name.eq_ignore_ascii_case("Unsorted") {
        return Err("session_group_name_reserved".to_string());
    }
    if groups
        .iter()
        .any(|group| Some(group.id.as_str()) != except_id && group.name.eq_ignore_ascii_case(name))
    {
        return Err("session_group_name_duplicate".to_string());
    }
    Ok(())
}

fn mutate_session_groups(
    state: &AppState,
    mutation: impl FnOnce(&mut Vec<SessionGroup>) -> Result<(), String>,
) -> Result<Vec<SessionGroup>, String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut groups = mem.session_groups.clone();
    mutation(&mut groups)?;
    save_session_groups(&mem.layout.memory_dir(), &groups)?;
    mem.session_groups = groups.clone();
    Ok(groups)
}

fn mutate_worker_role_library(
    state: &AppState,
    session_id: &str,
    mutation: impl FnOnce(&mut WorkerRoleLibrary) -> Result<(), String>,
) -> Result<WorkerRoleLibrary, String> {
    ensure_session_exists(state, session_id)?;
    let library = {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let mut library = mem.role_library.clone();
        mutation(&mut library)?;
        save_role_library(&role_library_path(&mem.layout.memory_dir()), &library)?;
        mem.role_library = library.clone();
        library
    };
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    for session in sessions.values_mut() {
        session.roles = library.roles.clone();
    }
    Ok(library)
}

fn resolve_worker_roles(
    state: &AppState,
    session_id: &str,
    role_ids: &[String],
    legacy_role_id: Option<&str>,
) -> Result<Vec<WorkerRole>, String> {
    ensure_session_exists(state, session_id)?;
    let mut requested_ids =
        Vec::with_capacity(role_ids.len() + usize::from(legacy_role_id.is_some()));
    for role_id in role_ids.iter().map(String::as_str).chain(legacy_role_id) {
        if !requested_ids.iter().any(|existing| existing == &role_id) {
            requested_ids.push(role_id);
        }
    }
    let library = current_mem_state(state)?.role_library;
    requested_ids
        .into_iter()
        .map(|role_id| {
            library
                .roles
                .iter()
                .find(|role| role.id == role_id)
                .cloned()
                .ok_or_else(|| "worker_role_not_found".to_string())
        })
        .collect()
}

fn worker_roles_context(roles: &[WorkerRole]) -> Option<String> {
    (!roles.is_empty()).then(|| {
        roles
            .iter()
            .map(|role| agent_core::worker_role_supporting_context(&role.name, &role.description))
            .collect::<Vec<_>>()
            .join("\n\n")
    })
}

fn current_session_store(state: &AppState) -> Result<SessionStore, String> {
    Ok(current_mem_state(state)?.session_store)
}

fn publish_running_instance_info(
    state: &AppState,
    port: u16,
    token: Option<&str>,
    browser_url: &str,
    public_access: bool,
    launch_parent: crate::os::LaunchParent,
) -> Result<(), String> {
    let mut lease = state
        .web_instance
        .lock()
        .map_err(|_| "web_instance_poisoned".to_string())?;
    lease.publish(&WebInstanceInfo {
        pid: std::process::id(),
        launch_parent_pid: launch_parent.pid_u32(),
        port: Some(port),
        token: token.map(str::to_string),
        browser_url: Some(browser_url.to_string()),
        public_access,
        started_at_ms: now_ms(),
    })
}

fn publish_web_instance_registration(state: &AppState) -> Result<(), String> {
    let memory_dir = current_mem_state(state)?.layout.memory_dir();
    let info = state
        .web_instance
        .lock()
        .map_err(|_| "web_instance_poisoned".to_string())?
        .info()
        .clone();
    let registry_dir = agent_core::web_instance_registry_dir()?;
    let registration = WebInstanceRegistration::publish(&registry_dir, &memory_dir, &info)?;
    *state
        .web_instance_registration
        .lock()
        .map_err(|_| "web_instance_registry_poisoned".to_string())? = Some(registration);
    Ok(())
}

fn update_web_instance_registration(state: &AppState, memory_dir: &Path) {
    let result = state
        .web_instance_registration
        .lock()
        .map_err(|_| "web_instance_registry_poisoned".to_string())
        .and_then(|mut registration| match registration.as_mut() {
            Some(registration) => registration.update_memory_dir(memory_dir),
            None => Ok(()),
        });
    if let Err(error) = result {
        eprintln!("[timem_web_instance_registry_warning] {error}");
    }
}

enum WebInstanceOpenOutcome {
    Owned(WebInstanceLease),
    Existing(WebInstanceInfo),
}

async fn open_web_instance_after_handoff(
    instance_path: &Path,
    handoff_timeout: Duration,
    poll_interval: Duration,
    health_timeout: Duration,
) -> Result<WebInstanceOpenOutcome, String> {
    let deadline = Instant::now() + handoff_timeout;
    let mut last_info = None;

    loop {
        match WebInstanceLease::acquire(instance_path) {
            Ok(lease) => return Ok(WebInstanceOpenOutcome::Owned(lease)),
            Err(error) if error == "web_instance_in_use" => {}
            Err(error) => return Err(error),
        }

        if let Some(info) = WebInstanceLease::read_info(instance_path) {
            let launcher_alive = existing_instance_launcher_is_alive(&info);
            if launcher_alive && existing_web_instance_is_healthy(&info, health_timeout).await {
                return Ok(WebInstanceOpenOutcome::Existing(info));
            }
            last_info = Some(info);
        }

        if Instant::now() >= deadline {
            let owner = last_info
                .as_ref()
                .map(|info| format!(" PID {} still owns the workspace lock.", info.pid))
                .unwrap_or_default();
            return Err(format!(
                "The previous Timem Web instance is still holding this workspace lock but is not reachable.{owner} Wait briefly and retry; Timem will take over automatically as soon as that process exits."
            ));
        }

        sleep(poll_interval.min(deadline.saturating_duration_since(Instant::now()))).await;
    }
}

fn existing_instance_launcher_is_alive(info: &WebInstanceInfo) -> bool {
    let Some(parent_pid) = info.launch_parent_pid else {
        // Backward-compatible metadata cannot distinguish launcher state.
        return true;
    };
    agent_core::os::process_may_be_alive(parent_pid)
}

async fn existing_web_instance_is_healthy(
    info: &WebInstanceInfo,
    health_timeout: Duration,
) -> bool {
    let Some(port) = info.port else {
        return false;
    };
    let health_path = if info.public_access {
        let Some(token) = info.token.as_deref() else {
            return false;
        };
        format!("/api/health?token={token}")
    } else {
        "/api/health".to_string()
    };

    timeout(health_timeout, async {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        let request = format!(
            "GET {health_path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream
            .take(MAX_INSTANCE_HEALTH_RESPONSE_BYTES)
            .read_to_end(&mut response)
            .await?;
        Ok::<_, std::io::Error>(response)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .is_some_and(|response| valid_instance_health_response(&response, port))
}

fn valid_instance_health_response(response: &[u8], expected_port: u16) -> bool {
    let Some(header_end) = response.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let headers = &response[..header_end];
    if !headers.starts_with(b"HTTP/1.1 200 ") && !headers.starts_with(b"HTTP/1.0 200 ") {
        return false;
    }
    serde_json::from_slice::<Value>(&response[header_end + 4..])
        .ok()
        .is_some_and(|body| {
            body.get("ok").and_then(Value::as_bool) == Some(true)
                && body.get("port").and_then(Value::as_u64) == Some(u64::from(expected_port))
        })
}

fn existing_web_instance_error(info: &WebInstanceInfo) -> String {
    let mut message = String::from(
        "Another Timem Web instance is already running for this workspace. \
Timem Web instances are never reused; each launch must own its own process and runtime state.",
    );
    message.push_str(&format!("\n\n  PID:  {}", info.pid));
    if let Some(port) = info.port {
        message.push_str(&format!("\n  Port: {port}"));
    }
    if let Some(url) = info.browser_url.as_deref() {
        message.push_str(&format!("\n  URL:  {url}"));
    }
    message.push_str("\n\nStop the existing instance, then run this command again:");
    #[cfg(unix)]
    message.push_str(&format!("\n  kill -TERM {}", info.pid));
    #[cfg(windows)]
    message.push_str(&format!("\n  taskkill /PID {} /T", info.pid));
    message.push_str("\n\nTo run another instance concurrently, select a different --space.");
    message
}

pub(crate) fn friendly_workspace_instance_error(error: String, space: &str) -> String {
    if error != "workspace_already_in_use" {
        return format!("Could not claim the MEM workspace {space}: {error}");
    }

    let space_dir = absolute_path(Path::new(space));
    let lock_path = agent_core::WorkspaceInstanceLock::lock_path(&space_dir);
    let owner = agent_core::WorkspaceInstanceLock::read_owner(&space_dir);
    let mut message = format!(
        "The MEM workspace is already open and actively locked by another Timem process. Closing a terminal or application window does not guarantee that its process has exited.

  MEM:  {}
  Lock: {}",
        space_dir.display(),
        lock_path.display(),
    );

    if let Some(owner) = owner.as_ref() {
        message.push_str(&format!(
            "
  PID:  {}
  Host: {}",
            owner.pid, owner.host
        ));
        let current_identity = agent_core::os::process_identity(owner.pid);
        let identity_matches = owner
            .process_identity
            .as_deref()
            .zip(current_identity.as_deref())
            .is_some_and(|(recorded, current)| recorded == current);
        let status = if identity_matches {
            "running; PID identity matches the lock owner"
        } else if agent_core::os::process_is_definitely_dead(owner.pid) {
            "recorded PID is no longer running, but another process still holds the lock"
        } else {
            "could not safely verify PID identity; inspect it before stopping anything"
        };
        message.push_str(&format!(
            "
  Status: {status}"
        ));

        if owner.host == "timem-web" {
            let instance_path = space_dir.join("web_instance.json");
            if let Some(info) =
                WebInstanceLease::read_info(&instance_path).filter(|info| info.pid == owner.pid)
            {
                if let Some(port) = info.port {
                    message.push_str(&format!(
                        "
  Port: {port}"
                    ));
                }
                if let Some(url) = info.browser_url.as_deref() {
                    message.push_str(&format!(
                        "
  URL:  {url}"
                    ));
                }
            }
        }

        message.push_str(
            "

Inspect the owner before taking action:",
        );
        #[cfg(unix)]
        {
            message.push_str(&format!(
                "
  ps -fp {}
  lsof {}",
                owner.pid,
                lock_path.display(),
            ));
        }
        #[cfg(windows)]
        message.push_str(&format!(
            "
  tasklist /FI \"PID eq {}\"",
            owner.pid
        ));

        message.push_str(
            "

If it is the old Timem process, request a graceful stop, verify that it exited, then retry:",
        );
        #[cfg(unix)]
        message.push_str(&format!(
            "
  kill -TERM {}
  while kill -0 {} 2>/dev/null; do sleep 1; done
  cargo run -p timem -- --public --debug",
            owner.pid, owner.pid,
        ));
        #[cfg(windows)]
        message.push_str(&format!(
            "
  taskkill /PID {} /T
  cargo run -p timem -- --public --debug",
            owner.pid,
        ));
    } else {
        message.push_str(
            "
  PID:  unavailable (the lock owner metadata could not be read)",
        );
        message.push_str(
            "

Find the process that currently holds the lock:",
        );
        #[cfg(unix)]
        message.push_str(&format!(
            "
  lsof {}
  fuser -v {}",
            lock_path.display(),
            lock_path.display(),
        ));
    }

    message.push_str(
        "

Escape route: start with a different MEM without touching the active one:
  cargo run -p timem -- --public --debug --space /absolute/path/to/another-mem

Do not delete the lock file while a process still holds it. The operating system releases the held lock when the owner process exits; then retry the original MEM.",
    );
    message
}

fn friendly_web_instance_error(error: String, data_dir: &std::path::Path, space: &str) -> String {
    if error == "web_instance_in_use" {
        let space_dir = absolute_path(web_layout_for_space(data_dir, space).space_dir());
        format!(
            "Timem Web is already running on this memory space.\n\n  data dir: {}\n  space:    {}\n  location:  {}\n\nOptions:\n  - Use a different MEM: timem --space /absolute/path/to/mem\n  - Or stop the other Timem Web instance first.",
            data_dir.display(),
            space,
            space_dir.display(),
        )
    } else {
        error
    }
}

fn friendly_memory_space_error(error: String, data_dir: &std::path::Path, space: &str) -> String {
    if error == "mem_guard_timeout" {
        let space_dir = absolute_path(web_layout_for_space(data_dir, space).space_dir());
        format!(
            "The selected Timem workspace is still locked by another running operation.\n\n  data dir: {}\n  space:    {}\n  location: {}\n\nTimem automatically recovers locks left by processes that have exited. If this message persists, another Timem process is still using this workspace. Close that process and retry, or start with a different workspace:\n\n  cargo run -p timem -- --space /absolute/path/to/another-mem\n\n`--space` must be an absolute MEM directory path. Do not delete the lock while another Timem process is running.",
            data_dir.display(),
            space,
            space_dir.display(),
        )
    } else {
        friendly_web_instance_error(error, data_dir, space)
    }
}

fn friendly_bind_error(error: String, requested_port: Option<u16>) -> String {
    match (error.as_str(), requested_port) {
        ("requested_port_unavailable", Some(port)) => format!(
            "Port {port} is already in use or cannot be opened. Stop the process using it, choose another port, or let Timem select one automatically:\n\n  cargo run -p timem\n  cargo run -p timem -- --port 18080"
        ),
        (error, _) if error.starts_with("no_available_port_in_range:") => format!(
            "Timem could not open a local web port in the supported range {PORT_START}–{PORT_END}. Check whether local-network access is blocked by a firewall or sandbox, then retry with an explicit port:\n\n  cargo run -p timem -- --port 18080\n\nIf another Timem Web process is running, close it first."
        ),
        _ => error,
    }
}

fn web_instance_path(mem: &WebMemState) -> PathBuf {
    mem.layout.memory_dir().join("web_instance.json")
}

fn session_tool_repo(state: &AppState, session_id: &str) -> Result<SessionToolRepo, String> {
    let mem = current_mem_state(state)?;
    Ok(SessionToolRepo::new(mem.layout.memory_dir(), session_id))
}

fn publish_semantic(state: &AppState, event: WireEvent) -> u64 {
    // The domain mutation is authoritative. Delivery is in-memory, ordered,
    // and best-effort; receiver state can never reject committed business data.
    state
        .semantic_delivery
        .publish_with(event, semantic_event_envelope)
}

fn semantic_event_envelope(event_seq: u64, event: WireEvent) -> WireEvent {
    WireEvent::SemanticEvent {
        event_seq,
        event: Box::new(event),
    }
}

fn publish_core_semantic(state: &AppState, _session_id: &str, event: WireEvent) {
    publish_semantic(state, event);
}

#[cfg(test)]
fn handle_command(
    state: &AppState,
    port: u16,
    command: ClientCommand,
) -> Result<Option<WireEvent>, String> {
    handle_command_with_id(state, port, None, command)
}

fn assistant_speaker_name() -> String {
    "ASSISTANT".to_string()
}

#[cfg(test)]
fn handle_command_with_id(
    state: &AppState,
    port: u16,
    command_id: Option<&str>,
    command: ClientCommand,
) -> Result<Option<WireEvent>, String> {
    handle_command_with_external_access(state, port, command_id, command, None)
}

fn handle_command_with_external_access(
    state: &AppState,
    port: u16,
    command_id: Option<&str>,
    command: ClientCommand,
    external: Option<&agent_api::Access>,
) -> Result<Option<WireEvent>, String> {
    // A progressive restore exposes only a subset of the MEM namespace.
    // Internal empty-MEM bootstrap still needs to create the first Agent.
    if matches!(
        &command,
        ClientCommand::SessionCreate { .. } | ClientCommand::SessionRename { .. }
    ) && state.session_restore_in_progress.load(Ordering::SeqCst)
    {
        return Err("Agents are still restoring; please retry".into());
    }
    match command {
        ClientCommand::DefaultSkills { action } => {
            return skills::handle_defaults(state, command_id, action)
        }
        ClientCommand::Skills { session_id, action } => {
            return skills::handle(state, command_id, session_id, action)
        }
        ClientCommand::SessionCreate {
            display_name,
            workspace_dir,
            group_id,
            model_endpoint_id,
            env,
        } => {
            // The team joined, if any: a pre-existing unled team that receives
            // a new member must choose immediately (not deferred).
            let joined = group_id.clone();
            let session_id = create_session_in_group(
                state,
                display_name,
                workspace_dir,
                group_id,
                model_endpoint_id.as_deref(),
                env,
            )?;
            let session = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?
                .get(&session_id)
                .cloned()
                .ok_or_else(|| "created_session_not_found".to_string())?;
            if let Some(event) = work_instruction_notice_event(state, &session_id) {
                publish_semantic(state, event);
            }
            // A new member changes every teammate's roster and may leave
            // the team without a lead; the new Session's own roster is pushed
            // when its worker binds.
            let teammates = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let group = sessions
                    .get(&session_id)
                    .and_then(|session| session.group_id.clone());
                group
                    .map(|group| {
                        sessions
                            .values()
                            .filter(|peer| {
                                peer.session_id != session_id
                                    && peer.group_id.as_deref() == Some(group.as_str())
                            })
                            .map(|peer| peer.session_id.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let _ = membership_changed(state, &teammates, joined.as_deref());
            let event = WireEvent::SessionCreated {
                session: Box::new(session),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionRestartCwdResolve {
            session_id,
            decision,
        } => {
            resolve_restart_cwd_decision(state, &session_id, &decision)?;
            let session = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?
                .get(&session_id)
                .cloned()
                .ok_or_else(|| "session_not_found".to_string())?;
            let event = WireEvent::SessionRestartCwdResolved {
                session: Box::new(session),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionRename {
            session_id,
            display_name,
        } => {
            let display_name = nonempty_text(display_name, "session display name")?;
            let name_gate = state
                .agent_name_gate
                .lock()
                .map_err(|_| "agent_name_gate_poisoned")?;
            let (primary_worker_id, workers) = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions
                    .get(&session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                ensure_agent_name_available(&sessions, &display_name, Some(&session_id))?;
                (
                    session.primary_worker_id.clone(),
                    session
                        .workers
                        .iter()
                        .map(|worker| (worker.worker_id.clone(), worker.display_name.clone()))
                        .collect::<Vec<_>>(),
                )
            };
            let handles = workers
                .into_iter()
                .map(|(id, name)| {
                    let handle = session_worker_handle(state, &session_id, Some(&id))?;
                    Ok::<_, String>((
                        id == primary_worker_id,
                        handle,
                        if id == primary_worker_id {
                            display_name.clone()
                        } else {
                            name
                        },
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let store = current_session_store(state)?;
            {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions.get_mut(&session_id).ok_or("session_not_found")?;
                let mut stored = stored_session_from_web_session_with_store(&store, session);
                stored.display_name.clone_from(&display_name);
                store.upsert_session(&stored)?;
                // Rename is a queue send, not a wait for a worker callback. Only
                // the primary changes identity; send to it last for rollback.
                let mut handles = handles;
                handles.sort_by_key(|(primary, _, _)| *primary);
                for (_, handle, name) in handles {
                    if let Err(error) = handle
                        .rename_with_assistant_speaker_name(name, Some(assistant_speaker_name()))
                    {
                        stored.display_name.clone_from(&session.display_name);
                        store.upsert_session(&stored)?;
                        return Err(error);
                    }
                }
                session.display_name.clone_from(&display_name);
            }
            drop(name_gate);
            // A roster lists peers by display name, so a rename re-renders
            // every teammate's block (the renamed Session's own block never
            // lists itself and is unchanged).
            let teammates = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let group = sessions
                    .get(&session_id)
                    .and_then(|session| session.group_id.clone());
                group
                    .map(|group| {
                        sessions
                            .values()
                            .filter(|peer| peer.group_id.as_deref() == Some(group.as_str()))
                            .map(|peer| peer.session_id.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let _ = sync_team_rosters(state, &teammates);
            let event = WireEvent::SessionRenamed {
                session_id,
                display_name,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionGroupCreate { name } => {
            let name = normalize_session_group_name(&name)?;
            mutate_session_groups(state, |groups| {
                if groups.len() >= MAX_SESSION_GROUPS {
                    return Err("session_group_limit_reached".to_string());
                }
                ensure_unique_session_group_name(groups, &name, None)?;
                groups.push(SessionGroup {
                    id: unique_web_id("session_group"),
                    name,
                    system_prompt: String::new(),
                    lead_session_id: None,
                    lead_unled_legacy: false,
                });
                Ok(())
            })?;
            let event = WireEvent::SessionGroupsUpdated {
                groups: session_group_summaries(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionGroupUpdate { group_id, name } => {
            let name = normalize_session_group_name(&name)?;
            mutate_session_groups(state, |groups| {
                ensure_unique_session_group_name(groups, &name, Some(&group_id))?;
                let group = groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                    .ok_or_else(|| "session_group_not_found".to_string())?;
                group.name = name;
                Ok(())
            })?;
            // The team name is the first line of every member's roster.
            let members = group_members(state, &group_id);
            let _ = sync_team_rosters(state, &members);
            let event = WireEvent::SessionGroupsUpdated {
                groups: session_group_summaries(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionGroupDelete { group_id } => {
            if !current_mem_state(state)?
                .session_groups
                .iter()
                .any(|group| group.id == group_id)
            {
                return Err("session_group_not_found".to_string());
            }
            {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                if sessions
                    .values()
                    .any(|session| session.group_id.as_deref() == Some(group_id.as_str()))
                {
                    return Err("session_group_not_empty".to_string());
                }
            }
            mutate_session_groups(state, |groups| {
                let before = groups.len();
                groups.retain(|group| group.id != group_id);
                if before == groups.len() {
                    return Err("session_group_not_found".to_string());
                }
                Ok(())
            })?;
            let event = WireEvent::SessionGroupsUpdated {
                groups: session_group_summaries(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionGroupsReorder { groups } => {
            let existing = current_mem_state(state)?.session_groups;
            let existing_ids = existing
                .iter()
                .map(|group| group.id.as_str())
                .collect::<BTreeSet<_>>();
            let supplied_ids = groups
                .iter()
                .map(|group| group.id.as_str())
                .collect::<BTreeSet<_>>();
            if existing_ids != supplied_ids || existing.len() != groups.len() {
                return Err("session_group_reorder_membership_changed".to_string());
            }
            let existing_by_id = existing
                .into_iter()
                .map(|group| (group.id.clone(), group))
                .collect::<BTreeMap<_, _>>();
            if groups
                .iter()
                .any(|group| existing_by_id.get(&group.id) != Some(group))
            {
                return Err("session_group_reorder_content_changed".to_string());
            }
            let _groups = mutate_session_groups(state, |current| {
                *current = groups;
                Ok(())
            })?;
            let event = WireEvent::SessionGroupsUpdated {
                groups: session_group_summaries(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionGroupMove {
            session_id,
            group_id,
        } => {
            // `None` moves the Session out of every team (back to Unsorted).
            // The membership (`group_id`) is the only persisted fact; the
            // roster text is derived from it and re-pushed to every affected
            // worker below, so no second copy of the roster exists anywhere.
            if let Some(group_id) = group_id.as_deref() {
                if !current_mem_state(state)?
                    .session_groups
                    .iter()
                    .any(|group| group.id == group_id)
                {
                    return Err("session_group_not_found".to_string());
                }
            }
            let before = {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                let Some(session) = sessions.get_mut(&session_id) else {
                    return Err("session_not_found".to_string());
                };
                if session.group_id == group_id {
                    drop(sessions);
                    let event = WireEvent::SessionGroupChanged {
                        session_id,
                        group_id,
                    };
                    publish_semantic(state, event.clone());
                    return Ok(Some(event));
                }
                let before = session.group_id.clone();
                session.group_id = group_id.clone();
                // Joining a bucket appends after its last member so the
                // manual order already inside that bucket is untouched.
                let next_ordinal = sessions
                    .values()
                    .filter(|peer| peer.session_id != session_id && peer.group_id == group_id)
                    .map(|peer| peer.ordinal)
                    .max()
                    .map_or(0, |max| max.saturating_add(1));
                sessions.get_mut(&session_id).expect("held").ordinal = next_ordinal;
                before
            };
            // Outside the session lock: the helper takes it itself.
            let targets = team_sync_targets(state, &session_id, before.as_deref());
            persist_web_session(state, &session_id)?;
            membership_changed(state, &targets, group_id.as_deref())?;
            let event = WireEvent::SessionGroupChanged {
                session_id,
                group_id,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionReorder {
            group_id,
            session_ids,
        } => {
            if let Some(group_id) = group_id.as_deref() {
                if !current_mem_state(state)?
                    .session_groups
                    .iter()
                    .any(|group| group.id == group_id)
                {
                    return Err("session_group_not_found".to_string());
                }
            }
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let existing_ids = sessions
                .values()
                .filter(|session| session.group_id == group_id)
                .map(|session| session.session_id.as_str())
                .collect::<BTreeSet<_>>();
            let supplied_ids = session_ids
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>();
            if existing_ids != supplied_ids || existing_ids.len() != session_ids.len() {
                return Err("session_reorder_membership_changed".to_string());
            }
            let mut updated = Vec::with_capacity(session_ids.len());
            for (ordinal, session_id) in session_ids.iter().enumerate() {
                let session = sessions
                    .get(session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                let mut stored = stored_session_from_web_session(state, session);
                stored.ordinal =
                    u32::try_from(ordinal).map_err(|_| "session_ordinal_overflow".to_string())?;
                updated.push(stored);
            }
            let store = current_session_store(state)?;
            for stored in &updated {
                store.upsert_session(stored)?;
            }
            for stored in updated {
                if let Some(session) = sessions.get_mut(&stored.session_id) {
                    session.ordinal = stored.ordinal;
                }
            }
            drop(sessions);
            let event = WireEvent::SessionOrderUpdated {
                group_id,
                session_ids,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SessionApiKeyUpdate {
            session_id,
            api_key,
        } => {
            let runtime_profile = update_session_api_key(state, &session_id, api_key)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionApiKeyReveal { session_id } => {
            return Ok(Some(WireEvent::SessionApiKeyRevealed {
                api_key: session_api_key(state, &session_id)?,
                session_id,
            }));
        }
        ClientCommand::SessionStop { session_id } => {
            // Full stop still tears the worker down, but an explicit Web turn
            // submission will resurrect it. Preserve the dynamic context now:
            // once the worker exits there is no second chance to export it.
            if let Err(error) = persist_session_stop_context_snapshot(state, &session_id) {
                if error != "session_not_found" {
                    state.runtime_log.record(
                        "session_stop_context_snapshot_failed",
                        json!({ "session_id": session_id, "reason": error }),
                    );
                    eprintln!(
                        "[timem_web_warning] session_stop_context_snapshot_failed session_id={session_id:?} reason={error}"
                    );
                }
            }
            {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                session
                    .message_queue
                    .block_continuation(MessageQueueBlockReason::SessionStopped);
            }
            persist_message_queue(state, &session_id)?;
            publish_message_queue(state, &session_id);
            let worker_ids = session_worker_ids(state, &session_id)?;
            let mut manager = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned")?;
            for worker_id in worker_ids {
                manager.request_shutdown(&worker_id)?;
            }
        }
        ClientCommand::SessionClearContext { session_id } => {
            clear_session_prompt_context(state, &session_id)?;
        }
        ClientCommand::SessionRequestContextCompress { session_id } => {
            request_session_context_compress(state, &session_id)?;
        }
        ClientCommand::TimerCreate {
            session_id,
            name,
            prompt,
            mode,
            after_ms,
            at,
            interval_ms,
            trigger,
            queue_timeout_minutes,
            allow_agent_edit,
        } => {
            create_session_timer(
                state,
                &session_id,
                name,
                prompt,
                mode,
                after_ms,
                at,
                interval_ms,
                trigger,
                queue_timeout_minutes,
                allow_agent_edit,
            )?;
        }
        ClientCommand::TimerDelete {
            session_id,
            timer_id,
        } => {
            delete_session_timer(state, &session_id, &timer_id)?;
        }
        ClientCommand::TimerToggle {
            session_id,
            timer_id,
            enabled,
        } => {
            toggle_session_timer(state, &session_id, &timer_id, enabled)?;
        }
        ClientCommand::MailboxClear { session_id } => {
            let _mutation = state
                .mailbox_mutation
                .lock()
                .map_err(|_| "mailbox_mutation_poisoned")?;
            let mut mailbox = load_mailbox_state(state, &session_id)?;
            let self_name = mailbox.mailbox_name.clone();
            let mut retained = Vec::new();
            for entry in mailbox.entries.drain(..) {
                if entry.dir == "out" {
                    if entry.state == "sent" || !entry.notified {
                        retained.push(entry);
                    }
                    continue;
                }
                if entry.state == "read" {
                    // Keep acknowledgement evidence until its receipt is spooled.
                    if !entry.receipt_sent {
                        retained.push(entry);
                    }
                    continue;
                }
                // Human discard is a terminal non-read outcome for the sender.
                // The body stays in the global ledger; only the index is cleared.
                if write_mailbox_receipt(&entry.id, &self_name, &entry.peer, "discarded").is_err() {
                    retained.push(entry);
                }
            }
            mailbox.entries = retained;
            save_mailbox_state(state, &session_id, &mailbox)?;
            publish_semantic(
                state,
                WireEvent::MailboxUpdated {
                    session_id: session_id.clone(),
                    mailbox: mailbox_snapshot(state, &mailbox),
                },
            );
        }
        ClientCommand::MailboxGet { session_id } => {
            let mailbox = load_mailbox_state_syncing_team(state, &session_id)?;
            publish_semantic(
                state,
                WireEvent::MailboxUpdated {
                    session_id: session_id.clone(),
                    mailbox: mailbox_snapshot(state, &mailbox),
                },
            );
        }
        ClientCommand::TimerUpdate {
            session_id,
            timer_id,
            prompt,
            name,
            mode,
            after_ms,
            at,
            interval_ms,
            trigger,
            queue_timeout_minutes,
        } => {
            update_session_timer(
                state,
                &session_id,
                &timer_id,
                &prompt,
                name,
                mode,
                after_ms,
                at,
                interval_ms,
                trigger,
                queue_timeout_minutes,
            )?;
        }
        ClientCommand::SessionDelete { session_id } => {
            let worker_ids = session_worker_ids(state, &session_id)?;
            // Close the Agent's external-connection gate before the first
            // irreversible step (the worker shutdown below): no new listener
            // may land for it from here on, and a listener still starting is
            // killed at its landing. The store deletion further down can
            // fail half-way; the gate does not depend on it.
            state.external_access.remove(&session_id);
            // Capture the departing member's team before it leaves the store
            // so the remaining members' rosters can be re-rendered below.
            let former_teammates = state
                .sessions
                .lock()
                .ok()
                .and_then(|sessions| {
                    let group = sessions.get(&session_id)?.group_id.clone()?;
                    Some(
                        sessions
                            .values()
                            .filter(|peer| {
                                peer.session_id != session_id
                                    && peer.group_id.as_deref() == Some(group.as_str())
                            })
                            .map(|peer| peer.session_id.clone())
                            .collect::<Vec<_>>(),
                    )
                })
                .unwrap_or_default();
            {
                let mut manager = state
                    .manager
                    .lock()
                    .map_err(|_| "worker_manager_poisoned")?;
                for worker_id in worker_ids {
                    manager.shutdown_worker(&worker_id)?;
                }
            }
            current_session_store(state)?.delete_session(&session_id)?;
            choice::remove_session(state, &session_id);
            agent_api::close_turn(state, &session_id, None);
            session_tool_repo(state, &session_id)?.delete_session_data()?;
            state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?
                .remove(&session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            state.external_access.forget_deleting(&session_id);
            if let Ok(path) = mailbox_state_path(state, &session_id) {
                if let Ok(mut cache) = state.mailbox_state_cache.lock() {
                    cache.remove(&path);
                }
            }
            let _ = membership_changed(state, &former_teammates, None);
            let event = WireEvent::SessionDeleted { session_id };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::ChatMessageDelete {
            session_id,
            turn_id,
            role,
            role_index,
        } => {
            delete_chat_message(state, &session_id, &turn_id, &role, role_index)?;
            let event = WireEvent::ChatMessageDeleted {
                session_id,
                turn_id,
                role,
                role_index,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleCreate {
            session_id,
            role_id,
            name,
            description,
        } => {
            let (name, description) = normalize_role_fields(&name, &description)?;
            let role_id = role_id.unwrap_or_else(|| unique_web_id("role"));
            crate::worker_roles::validate_role_id(&role_id)?;
            let library = mutate_worker_role_library(state, &session_id, |library| {
                if library.roles.len() >= MAX_WORKER_ROLES {
                    return Err("worker_role_limit_reached".to_string());
                }
                ensure_unique_worker_role_name(&library.roles, &name, None)?;
                if library.roles.iter().any(|role| role.id == role_id) {
                    return Err("worker_role_id_duplicate".to_string());
                }
                library.roles.push(WorkerRole {
                    id: role_id,
                    name,
                    description,
                });
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleUpdate {
            session_id,
            role_id,
            name,
            description,
        } => {
            let (name, description) = normalize_role_fields(&name, &description)?;
            let library = mutate_worker_role_library(state, &session_id, |library| {
                ensure_unique_worker_role_name(&library.roles, &name, Some(&role_id))?;
                let role = library
                    .roles
                    .iter_mut()
                    .find(|role| role.id == role_id)
                    .ok_or_else(|| "worker_role_not_found".to_string())?;
                role.name = name;
                role.description = description;
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleDelete {
            session_id,
            role_id,
        } => {
            let library = mutate_worker_role_library(state, &session_id, |library| {
                let before = library.roles.len();
                library.roles.retain(|role| role.id != role_id);
                if library.roles.len() == before {
                    return Err("worker_role_not_found".to_string());
                }
                for group in &mut library.groups {
                    group.role_ids.retain(|candidate| candidate != &role_id);
                }
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleGroupCreate { session_id, name } => {
            let name = normalize_group_name(&name)?;
            let library = mutate_worker_role_library(state, &session_id, |library| {
                if library.groups.len() >= MAX_WORKER_ROLE_GROUPS {
                    return Err("worker_role_group_limit_reached".to_string());
                }
                ensure_unique_worker_role_group_name(&library.groups, &name, None)?;
                library.groups.push(WorkerRoleGroup {
                    id: unique_web_id("role_group"),
                    name,
                    role_ids: Vec::new(),
                });
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleGroupUpdate {
            session_id,
            group_id,
            name,
        } => {
            let name = normalize_group_name(&name)?;
            let library = mutate_worker_role_library(state, &session_id, |library| {
                ensure_unique_worker_role_group_name(&library.groups, &name, Some(&group_id))?;
                let group = library
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                    .ok_or_else(|| "worker_role_group_not_found".to_string())?;
                group.name = name;
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleGroupDelete {
            session_id,
            group_id,
        } => {
            let library = mutate_worker_role_library(state, &session_id, |library| {
                let before = library.groups.len();
                library.groups.retain(|group| group.id != group_id);
                if library.groups.len() == before {
                    return Err("worker_role_group_not_found".to_string());
                }
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::WorkerRoleLibraryReorder {
            session_id,
            groups,
            ungrouped_role_ids,
        } => {
            let library = mutate_worker_role_library(state, &session_id, |library| {
                let existing_group_ids = library
                    .groups
                    .iter()
                    .map(|group| group.id.as_str())
                    .collect::<BTreeSet<_>>();
                let supplied_group_ids = groups
                    .iter()
                    .map(|group| group.id.as_str())
                    .collect::<BTreeSet<_>>();
                if existing_group_ids != supplied_group_ids {
                    return Err("worker_role_group_set_mismatch".to_string());
                }
                let role_ids = library
                    .roles
                    .iter()
                    .map(|role| role.id.as_str())
                    .collect::<BTreeSet<_>>();
                let mut ordered_ids = Vec::new();
                for group in &groups {
                    ordered_ids.extend(group.role_ids.iter().cloned());
                }
                ordered_ids.extend(ungrouped_role_ids);
                let supplied_role_ids = ordered_ids
                    .iter()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>();
                if supplied_role_ids != role_ids || supplied_role_ids.len() != ordered_ids.len() {
                    return Err("worker_role_order_invalid".to_string());
                }
                let roles_by_id = library
                    .roles
                    .drain(..)
                    .map(|role| (role.id.clone(), role))
                    .collect::<BTreeMap<_, _>>();
                library.roles = ordered_ids
                    .into_iter()
                    .filter_map(|role_id| roles_by_id.get(&role_id).cloned())
                    .collect();
                library.groups = groups;
                Ok(())
            })?;
            let event = WireEvent::WorkerRoleLibraryUpdated {
                library,
                command_id: command_id.map(str::to_string),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::TurnSubmit {
            session_id,
            text,
            attachment_ids,
            input_kind,
            source_turn_id,
            role_id,
            role_ids,
        } => {
            if let Some(command_id) = command_id {
                if queued_payload_for_command_id(state, &session_id, command_id)?.is_some() {
                    dispatch_next_turn_intent_if_ready(state, &session_id);
                    return Ok(Some(WireEvent::MessageQueueUpdated {
                        session_id: session_id.clone(),
                        message_queue: message_queue_projection(state, &session_id)?,
                    }));
                }
                if let Some(turn) = turn_for_command_id(state, &session_id, command_id)? {
                    // Concurrent external retries can reach this lookup after
                    // HTTP preflight. Never re-drive an existing external Turn.
                    if !command_id.starts_with(agent_api::COMMAND_PREFIX) {
                        redeliver_recorded_turn(
                            state,
                            &session_id,
                            command_id,
                            input_kind.as_deref(),
                            &text,
                            &turn,
                        )?;
                    }
                    return Ok(Some(WireEvent::TurnUpdated { session_id, turn }));
                }
            }
            let turn = if input_kind.as_deref() == Some("toolgen") {
                if role_id.is_some() || !role_ids.is_empty() {
                    return Err("toolgen_worker_role_not_supported".to_string());
                }
                if attachment_ids.is_some() {
                    return Err("toolgen_attachments_not_supported".to_string());
                }
                submit_toolgen_turn(
                    state,
                    &session_id,
                    source_turn_id
                        .as_deref()
                        .ok_or_else(|| "toolgen_source_turn_id_required".to_string())?,
                    (!text.trim().is_empty()).then_some(text),
                    command_id,
                )?
            } else {
                let resume_directly = input_kind.as_deref() == Some("resume_directly");
                let text = if resume_directly {
                    if source_turn_id.is_some() {
                        return Err("resume_directly_source_turn_not_supported".to_string());
                    }
                    if attachment_ids.as_ref().is_some_and(|ids| !ids.is_empty()) {
                        return Err("resume_directly_attachments_not_supported".to_string());
                    }
                    if role_id.is_some() || !role_ids.is_empty() {
                        return Err("resume_directly_worker_role_not_supported".to_string());
                    }
                    if !text.trim().is_empty() {
                        return Err("resume_directly_text_must_be_empty".to_string());
                    }
                    String::new()
                } else {
                    if input_kind.is_some() || source_turn_id.is_some() {
                        return Err("unsupported_turn_input_kind".to_string());
                    }
                    nonempty_text(text, "turn text")?
                };
                if let Some((permit, id)) = external.zip(command_id) {
                    if let Some(turn) =
                        agent_api::submit_scoped(state, &session_id, id, text.clone(), permit)?
                    {
                        return Ok(Some(WireEvent::TurnUpdated { session_id, turn }));
                    }
                }
                let worker_roles =
                    resolve_worker_roles(state, &session_id, &role_ids, role_id.as_deref())?;
                let (turn_in_progress, queue_nonempty) = {
                    let sessions = state
                        .sessions
                        .lock()
                        .map_err(|_| "session_store_poisoned".to_string())?;
                    let session = sessions
                        .get(&session_id)
                        .ok_or_else(|| "session_not_found".to_string())?;
                    (
                        current_turn_id(session).is_some(),
                        !session.message_queue.is_empty(),
                    )
                };
                if turn_in_progress || (queue_nonempty && !resume_directly) {
                    if resume_directly {
                        return Err("resume_directly_requires_idle_session".to_string());
                    }
                    // External Agent requests never join the browser queue: the
                    // caller receives an explicit busy outcome and decides itself.
                    if command_id.is_some_and(|id| id.starts_with(agent_api::COMMAND_PREFIX)) {
                        return Err("session_busy".to_string());
                    }
                    let command_id = command_id
                        .ok_or_else(|| "message_queue_command_id_required".to_string())?;
                    let message_queue = enqueue_next_turn_intent(
                        state,
                        &session_id,
                        command_id,
                        text,
                        attachment_ids.as_deref(),
                        worker_roles,
                        None,
                    )?;
                    return Ok(Some(WireEvent::MessageQueueUpdated {
                        session_id,
                        message_queue,
                    }));
                }
                submit_turn_with_kind_and_scope(
                    state,
                    &session_id,
                    text,
                    attachment_ids.as_deref(),
                    command_id,
                    worker_roles,
                    if resume_directly {
                        "resume_directly"
                    } else {
                        "task"
                    },
                    None,
                    external.is_some(),
                    Vec::new(),
                )?
            };
            return Ok(Some(WireEvent::TurnUpdated { session_id, turn }));
        }
        ClientCommand::MessageQueueUpdate {
            session_id,
            queued_command_id,
            text,
        } => {
            let text = nonempty_text(text, "queued message text")?;
            mutate_message_queue(state, &session_id, |session| {
                session
                    .message_queue
                    .update_payload(&queued_command_id, {
                        let mut payload = session
                            .message_queue
                            .item(&queued_command_id)
                            .ok_or_else(|| "message_queue_item_not_found".to_string())?
                            .payload
                            .clone();
                        payload.text = text;
                        payload
                    })
                    .map_err(message_queue_error)
            })?;
            publish_message_queue(state, &session_id);
            return Ok(Some(WireEvent::MessageQueueUpdated {
                session_id: session_id.clone(),
                message_queue: message_queue_projection(state, &session_id)?,
            }));
        }
        ClientCommand::MessageQueueRemove {
            session_id,
            queued_command_id,
        } => {
            mutate_message_queue(state, &session_id, |session| {
                let removed = session
                    .message_queue
                    .remove(&queued_command_id)
                    .map_err(message_queue_error)?;
                session.attachments.extend(removed.payload.attachments);
                Ok(())
            })?;
            publish_message_queue(state, &session_id);
            return Ok(Some(WireEvent::MessageQueueUpdated {
                session_id: session_id.clone(),
                message_queue: message_queue_projection(state, &session_id)?,
            }));
        }
        ClientCommand::MessageQueueReorder {
            session_id,
            command_ids,
        } => {
            mutate_message_queue(state, &session_id, |session| {
                session
                    .message_queue
                    .reorder(&command_ids)
                    .map_err(message_queue_error)
            })?;
            publish_message_queue(state, &session_id);
            return Ok(Some(WireEvent::MessageQueueUpdated {
                session_id: session_id.clone(),
                message_queue: message_queue_projection(state, &session_id)?,
            }));
        }
        ClientCommand::MessageQueueAutoSendSet {
            session_id,
            enabled,
        } => {
            mutate_message_queue(state, &session_id, |session| {
                session.message_queue.set_auto_send_enabled(enabled);
                Ok(())
            })?;
            publish_message_queue(state, &session_id);
            return Ok(Some(WireEvent::MessageQueueUpdated {
                session_id: session_id.clone(),
                message_queue: message_queue_projection(state, &session_id)?,
            }));
        }
        ClientCommand::MessageQueueSendNow {
            session_id,
            queued_command_id,
        } => {
            send_queued_message_now(state, &session_id, &queued_command_id)?;
            return Ok(Some(WireEvent::MessageQueueUpdated {
                session_id: session_id.clone(),
                message_queue: message_queue_projection(state, &session_id)?,
            }));
        }
        ClientCommand::ChoiceConfirm {
            session_id,
            choice_id,
            selection,
        } => {
            choice::confirm(state, &session_id, &choice_id, selection)?;
        }
        ClientCommand::TurnSupplement {
            session_id,
            text,
            attachment_ids,
            role_id,
            role_ids,
        } => {
            if let Some(command_id) = command_id {
                if let Some(turn) = turn_for_command_id(state, &session_id, command_id)? {
                    return Ok(Some(WireEvent::TurnUpdated { session_id, turn }));
                }
            }
            let text = nonempty_text(text, "supplement")?;
            let started = std::time::Instant::now();
            state.runtime_log.record(
                "supplement_handle_start",
                json!({
                    "session_id": session_id,
                    "command_id": command_id,
                }),
            );
            let turn = append_supplement_or_submit_turn(
                state,
                &session_id,
                text,
                attachment_ids.as_deref(),
                command_id,
                &role_ids,
                role_id.as_deref(),
            )?;
            let append_ms = started.elapsed().as_secs_f64() * 1000.0;
            let event_count = turn.events.len();
            let user_entry_count = turn.user_entries.len();
            let turn_id = turn.turn_id.clone();
            let event = WireEvent::TurnUpdated {
                session_id: session_id.clone(),
                turn,
            };
            let publish_started = std::time::Instant::now();
            publish_semantic(state, event.clone());
            state.runtime_log.record(
                "supplement_published",
                json!({
                    "session_id": session_id,
                    "command_id": command_id,
                    "turn_id": turn_id,
                    "append_ms": append_ms,
                    "publish_ms": publish_started.elapsed().as_secs_f64() * 1000.0,
                    "total_ms": started.elapsed().as_secs_f64() * 1000.0,
                    "event_count": event_count,
                    "user_entry_count": user_entry_count,
                }),
            );
            return Ok(Some(event));
        }
        ClientCommand::TurnCancel {
            session_id,
            target_command_id,
        } => {
            if let Some(target_command_id) = target_command_id.as_deref() {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions
                    .get(&session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                let target_matches_current_turn = current_turn_id(session)
                    .and_then(|turn_id| session.turns.iter().find(|turn| turn.turn_id == turn_id))
                    .is_some_and(|turn| {
                        turn.user_entries
                            .iter()
                            .any(|entry| entry.command_id.as_deref() == Some(target_command_id))
                    });
                if !target_matches_current_turn {
                    return Err("turn_cancel_target_mismatch".to_string());
                }
            }
            if cancel_pending_work_instruction_turn(
                state,
                &session_id,
                target_command_id.as_deref(),
            )? {
                return Ok(None);
            }
            // Host UI projection and Core execution are separate channels.
            // Record and publish the authoritative user-visible state first;
            // Core cancellation then proceeds without participating in rendering.
            primary_worker_handle(state, &session_id)?;
            let projection_update = {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                let turn_id = current_turn_id(session).map(str::to_string);
                let turn_index = turn_id.as_deref().and_then(|turn_id| {
                    session
                        .turns
                        .iter()
                        .position(|turn| turn.turn_id == turn_id)
                });
                match (turn_id, turn_index) {
                    (Some(turn_id), Some(turn_index)) => {
                        let previous_session = session.clone();
                        session.cancelling_turn_id = Some(turn_id);
                        for worker in &mut session.workers {
                            if worker.state == "working" {
                                worker.state = "ready".to_string();
                            }
                        }
                        session.state = aggregate_web_session_state(&session.workers, "ready");
                        let turn = &mut session.turns[turn_index];
                        turn.state = "finished".to_string();
                        turn.completion = Some(json!({ "stop_reason": "CancelledByUser" }));
                        Some((previous_session, session.clone()))
                    }
                    // A Core worker can briefly exist without a Web Turn (for
                    // example in legacy/restored paths). Cancellation remains
                    // a successful idempotent Core operation, but there is no
                    // user-visible Turn projection to manufacture.
                    _ => None,
                }
            };
            if let Some((previous_session, cancelled_session)) = projection_update {
                if let Err(error) = persist_web_session(state, &session_id) {
                    restore_previous_session(state, &session_id, previous_session);
                    return Err(error);
                }
                if let Some(turn_id) = cancelled_session.cancelling_turn_id.as_deref() {
                    choice::cancel_turn(state, &session_id, turn_id);
                    agent_api::close_turn(state, &session_id, Some(turn_id));
                }
                publish_semantic(
                    state,
                    WireEvent::TurnCancelling {
                        session: Box::new(cancelled_session),
                        target_command_id,
                    },
                );
            }
            let cancelled_workers = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned")?
                .cancel_session_turns(&session_id);
            if cancelled_workers == 0 {
                publish_semantic(
                    state,
                    WireEvent::HostError {
                        message: format!("turn_cancel_core_signal_missing:{session_id}"),
                    },
                );
            }
        }
        ClientCommand::AttachmentRemove {
            session_id,
            attachment_id,
        } => {
            remove_pending_attachment(state, &session_id, &attachment_id)?;
            let event = WireEvent::AttachmentRemoved {
                session_id,
                attachment_id,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::ChatSearch {
            query,
            session_id,
            limit,
        } => {
            let (memory_dir, store) = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                (mem.layout.memory_dir(), mem.session_store.clone())
            };
            let hits = ChatLibrary::new(memory_dir).search(
                &store,
                &query,
                session_id.as_deref(),
                limit.unwrap_or(100),
            )?;
            return Ok(Some(WireEvent::ChatSearchResult { query, hits }));
        }
        ClientCommand::FavoritesList => {
            let memory_dir = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .layout
                .memory_dir();
            let library = ChatLibrary::new(memory_dir);
            let favorites = library.list_favorites()?;
            let capacity = library.capacity()?;
            return Ok(Some(WireEvent::FavoritesList {
                favorites,
                capacity,
            }));
        }
        ClientCommand::FavoriteCreate {
            session_id,
            turn_id,
        } => {
            let (memory_dir, store) = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                (mem.layout.memory_dir(), mem.session_store.clone())
            };
            let outcome =
                ChatLibrary::new(memory_dir).create_favorite(&store, &session_id, &turn_id)?;
            return Ok(Some(match outcome {
                CreateFavoriteOutcome::Created {
                    favorite,
                    capacity,
                    nearing_limit,
                } => WireEvent::FavoriteCreated {
                    favorite: *favorite,
                    capacity,
                    nearing_limit,
                },
                CreateFavoriteOutcome::CapacityReached(capacity) => {
                    WireEvent::FavoriteCapacityReached { capacity }
                }
            }));
        }
        ClientCommand::FavoriteDelete { favorite_id } => {
            let memory_dir = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .layout
                .memory_dir();
            ChatLibrary::new(memory_dir).delete_favorite(&favorite_id)?;
            return Ok(Some(WireEvent::FavoriteDeleted { favorite_id }));
        }
        ClientCommand::FavoriteCapacityUpdate { max_bytes } => {
            let memory_dir = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .layout
                .memory_dir();
            let capacity = ChatLibrary::new(memory_dir).update_capacity_limit(max_bytes)?;
            return Ok(Some(WireEvent::FavoriteCapacityUpdated { capacity }));
        }
        ClientCommand::SessionFocus { session_id } => {
            let known = state
                .sessions
                .lock()
                .map(|sessions| sessions.contains_key(&session_id))
                .unwrap_or(false);
            if known {
                if let Ok(mut focus) = state.session_view_focus.lock() {
                    focus.insert(session_id, u64::try_from(now_ms()).unwrap_or(u64::MAX));
                    drop(focus);
                    save_session_view_focus(state);
                }
            }
            return Ok(None);
        }
        ClientCommand::SessionTurnsLoad { session_id } => {
            let (mut turns, active, cancelling) = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?
                .get(&session_id)
                .map(|session| {
                    (
                        session.turns.clone(),
                        session.active_turn_id.clone(),
                        session.cancelling_turn_id.clone(),
                    )
                })
                .unwrap_or_default();
            project_session_turns(&mut turns, active.as_deref(), cancelling.as_deref());
            return Ok(Some(WireEvent::SessionTurns { session_id, turns }));
        }
        ClientCommand::TurnHistoryPage {
            session_id,
            turn_id,
            offset,
            scoped_failure,
        } => {
            use agent_core::session_store::TURN_HISTORY_RECORD_TOO_LARGE;
            let page =
                current_session_store(state)?.read_turn_history_page(&session_id, &turn_id, offset);
            // A permanent size failure belongs only to this request. It must
            // neither reset unrelated commands nor look like a final empty page.
            if scoped_failure && matches!(&page, Err(code) if code == TURN_HISTORY_RECORD_TOO_LARGE)
            {
                return Ok(Some(WireEvent::TurnHistoryPageFailed {
                    session_id,
                    turn_id,
                    offset,
                    code: TURN_HISTORY_RECORD_TOO_LARGE,
                }));
            }
            let (records, next_offset) = page?;
            return Ok(Some(WireEvent::TurnHistoryPage {
                session_id,
                turn_id,
                offset,
                records,
                next_offset,
            }));
        }
        ClientCommand::HistoryPage {
            session_id,
            before_cursor,
            limit,
        } => {
            let page = current_session_store(state)?.read_history_page(
                &session_id,
                before_cursor.as_deref(),
                limit.unwrap_or(200).min(200),
            )?;
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(session) = sessions.get_mut(&session_id) {
                    session.history_before_cursor = page.before_cursor.clone();
                    session.history_has_more = page.has_more;
                }
            }
            return Ok(Some(WireEvent::HistoryPage {
                session_id,
                records: page.records,
                before_cursor: page.before_cursor,
                has_more: page.has_more,
            }));
        }
        ClientCommand::SessionTurnLocate {
            session_id,
            turn_id,
        } => {
            // Same page shape as HistoryPage (records/before_cursor/has_more)
            // so the client merges it through the same prepend path; the
            // window ends at the requested Turn instead of the session tail.
            let page = current_session_store(state)?.read_history_page_ending_at_turn(
                &session_id,
                &turn_id,
                STORED_HISTORY_PAGE_SIZE,
            )?;
            return Ok(Some(match page {
                Some(page) => WireEvent::SessionTurnLocated {
                    session_id,
                    turn_id,
                    found: true,
                    records: page.records,
                    before_cursor: page.before_cursor,
                    has_more: page.has_more,
                },
                None => WireEvent::SessionTurnLocated {
                    session_id,
                    turn_id,
                    found: false,
                    records: Vec::new(),
                    before_cursor: None,
                    has_more: false,
                },
            }));
        }
        ClientCommand::ToolRepoSearch {
            session_id,
            query,
            limit,
        } => {
            let tools =
                session_tool_repo(state, &session_id)?.search(&query, limit.unwrap_or(100))?;
            return Ok(Some(WireEvent::ToolRepoSearchResult {
                session_id,
                query,
                tools,
            }));
        }
        ClientCommand::ToolRepoDetail {
            session_id,
            tool_id,
        } => {
            let detail = session_tool_repo(state, &session_id)?.detail(&tool_id)?;
            return Ok(Some(WireEvent::ToolRepoDetail { session_id, detail }));
        }
        ClientCommand::ToolRepoRename {
            session_id,
            tool_id,
            new_name,
        } => {
            let repo = session_tool_repo(state, &session_id)?;
            repo.rename(&tool_id, &new_name)?;
            let tools = repo.list()?;
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(session) = sessions.get_mut(&session_id) {
                    session.tools = tools.clone();
                }
            }
            let event = WireEvent::ToolRepoUpdated { session_id, tools };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::ToolRepoOpenTerminal {
            session_id,
            tool_id,
        } => {
            let detail = session_tool_repo(state, &session_id)?.detail(&tool_id)?;
            open_directory_in_terminal(Path::new(&detail.summary.path))?;
        }
        ClientCommand::TopicReply {
            session_id,
            worker_id,
            topic_name,
            request_id,
            decision,
            payload,
        } => {
            if topic_name == agent_core::CORE_TOPIC_EXTERNAL_REPLY {
                return Err("private_topic".into());
            }
            let always_allow = decision == "always_allow";
            let decision = match decision.as_str() {
                "accept" | "always_allow" => HostDecision::Accept,
                "decline" => HostDecision::Decline,
                _ => return Err("invalid_topic_reply_decision".to_string()),
            };
            if topic_name == agent_core::endpoint::CONFIRM {
                let Some((id, worker)) = request_id.as_deref().zip(worker_id.as_deref()) else {
                    return Err("endpoint_confirmation_missing_scope".into());
                };
                if always_allow || !is_primary_worker(state, &session_id, worker) {
                    return Err("invalid_endpoint_confirmation".into());
                }
                let pending = {
                    let sessions = state
                        .sessions
                        .lock()
                        .map_err(|_| "session_store_poisoned")?;
                    sessions
                        .get(&session_id)
                        .and_then(|session| {
                            let active = session.active_turn_id.as_deref()?;
                            let turn = session.turns.iter().find(|turn| turn.turn_id == active)?;
                            turn.events.iter().rev().find(|item| {
                                item.source == "core_topic"
                                    && item.payload["worker_id"] == worker
                                    && item.payload["payload"]["request_id"] == id
                                    && matches!(
                                        item.payload["topic"]["name"].as_str(),
                                        Some(
                                            agent_core::endpoint::CONFIRM
                                                | agent_core::endpoint::RESOLVED
                                        )
                                    )
                            })
                        })
                        .is_some_and(|item| {
                            item.payload["topic"]["name"] == agent_core::endpoint::CONFIRM
                        })
                };
                if !pending {
                    return Err("stale_endpoint_confirmation".into());
                }
                let reply = TopicReply::new(session_id.clone(), topic_name, decision, json!({}))
                    .with_request_id(id);
                relay_topic_reply_to_requesting_worker(state, &session_id, Some(worker), reply)?;
                return Ok(None);
            }
            if topic_name == diagram::REVIEW {
                let Some((id, worker)) = request_id.as_deref().zip(worker_id.as_deref()) else {
                    return Err("diagram_reply_missing_scope".into());
                };
                if always_allow || !diagram::valid_reply(decision, &payload) {
                    return Err("invalid_diagram_reply".into());
                }
                let pending = {
                    let sessions = state
                        .sessions
                        .lock()
                        .map_err(|_| "session_store_poisoned")?;
                    sessions
                        .get(&session_id)
                        .and_then(|session| {
                            let active = session.active_turn_id.as_deref()?;
                            session.turns.iter().find(|turn| turn.turn_id == active)
                        })
                        .is_some_and(|turn| {
                            turn.events.iter().rev().any(|item| {
                                item.source == "core_topic"
                                    && item.payload["topic"]["name"] == diagram::REVIEW
                                    && item.payload["worker_id"] == worker
                                    && item.payload["payload"]["request_id"] == id
                            })
                        })
                };
                if !pending {
                    return Err("stale_diagram_reply".into());
                }
                let reply = TopicReply::new(session_id.clone(), topic_name, decision, payload)
                    .with_request_id(id);
                relay_topic_reply_to_requesting_worker(state, &session_id, Some(worker), reply)?;
                // Do not synthesize shell approval history. Only the worker's
                // matching result determines whether a reference is valid.
                return Ok(None);
            }
            let approval_summary = decision_summary(&topic_name, decision, &payload);
            if topic_name == CORE_TOPIC_WORK_INSTRUCTION_LOAD {
                if resolve_work_instruction_decision(
                    state,
                    &session_id,
                    request_id.as_deref(),
                    decision,
                )? {
                    let turn =
                        append_turn_user_entry(state, &session_id, "approval", approval_summary)?;
                    let event = WireEvent::TurnUpdated { session_id, turn };
                    publish_semantic(state, event.clone());
                    return Ok(Some(event));
                }
                return Ok(None);
            }
            if !session_has_active_turn(state, &session_id)? {
                return Ok(None);
            }
            let is_user_approval = topic_name == CORE_TOPIC_USER_APPROVAL_REQUEST;
            let mut reply = TopicReply::new(session_id.clone(), topic_name, decision, payload);
            if let Some(request_id) = request_id {
                reply = reply.with_request_id(request_id);
            }
            if always_allow && is_user_approval {
                reply = reply.with_always_allow();
            }
            relay_topic_reply_to_requesting_worker(
                state,
                &session_id,
                worker_id.as_deref(),
                reply,
            )?;
            if always_allow && is_user_approval {
                switch_session_bash_approval(state, &session_id, BashApprovalMode::Approve)?;
            }
            return match append_turn_user_entry(state, &session_id, "approval", approval_summary) {
                Ok(turn) => {
                    let event = WireEvent::TurnUpdated { session_id, turn };
                    publish_semantic(state, event.clone());
                    Ok(Some(event))
                }
                Err(error) if error == "active_turn_not_found" => Ok(None),
                Err(error) => Err(error),
            };
        }
        ClientCommand::RuntimeUpdate { key, value } => {
            let value = nonempty_text(value, "runtime config value")?;
            let report = update_runtime_setting(state, &key, &value)?;
            let session_env_defaults = state
                .template
                .settings
                .lock()
                .map(|settings| session_env_values(&settings))
                .map_err(|_| "runtime_settings_poisoned".to_string())?;
            publish_semantic(
                state,
                WireEvent::HostConfigUpdated {
                    key: report.key.to_string(),
                    value: report.value.clone(),
                    session_env_defaults,
                },
            );
            // Propagate config change to all active sessions
            let field = runtime_config_field_from_key(&key)?;
            if field == agent_core::RuntimeConfigField::IncludeReasoningInContext {
                propagate_reasoning_default(state, report.value == "on")?;
            } else {
                propagate_runtime_config_to_sessions(state, field, &report.value);
            }
        }
        ClientCommand::SessionRuntimeUpdate {
            session_id,
            key,
            value,
        } => {
            let value = nonempty_text(value, "runtime config value")?;
            let (value, runtime_profile) =
                update_session_runtime_setting(state, &session_id, &key, &value)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeConfigUpdated {
                    session_id,
                    key,
                    value,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionSystemPromptGet { session_id } => {
            let request_id = command_id.ok_or("session_system_prompt_request_id_required")?;
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned")?;
            let session = sessions.get(&session_id).ok_or("session_not_found")?;
            return Ok(Some(WireEvent::SessionSystemPromptResult {
                text: session.user_system_prompt.clone(),
                session_id,
                request_id: request_id.into(),
            }));
        }
        ClientCommand::SessionSystemPromptUpdate {
            session_id,
            text,
            previous,
        } => {
            let request_id = command_id.ok_or("session_system_prompt_request_id_required")?;
            let text = update_session_system_prompt(state, &session_id, text, &previous)?;
            return Ok(Some(WireEvent::SessionSystemPromptResult {
                text,
                session_id,
                request_id: request_id.into(),
            }));
        }
        ClientCommand::SessionGroupSystemPromptGet {
            session_id,
            group_id,
        } => {
            let request_id = command_id.ok_or("session_group_system_prompt_request_id_required")?;
            ensure_session_group_member(state, &session_id, &group_id)?;
            let text = current_mem_state(state)?
                .session_groups
                .iter()
                .find(|group| group.id == group_id)
                .ok_or("session_group_not_found")?
                .system_prompt
                .clone();
            return Ok(Some(WireEvent::SessionGroupSystemPromptResult {
                group_id,
                request_id: request_id.into(),
                text,
            }));
        }
        ClientCommand::SessionGroupLeadSet {
            requester,
            group_id,
            session_id,
            previous,
        } => {
            let request_id = command_id.ok_or("session_group_lead_request_id_required")?;
            set_session_group_lead(
                state,
                &requester,
                &group_id,
                &session_id,
                previous.as_deref(),
            )?;
            return Ok(Some(WireEvent::SessionGroupLeadResult {
                group_id,
                request_id: request_id.into(),
                lead_session_id: session_id,
            }));
        }
        ClientCommand::SessionGroupSystemPromptUpdate {
            session_id,
            group_id,
            text,
            previous,
        } => {
            let request_id = command_id.ok_or("session_group_system_prompt_request_id_required")?;
            ensure_session_group_member(state, &session_id, &group_id)?;
            let text = update_session_group_system_prompt(state, &group_id, text, &previous)?;
            return Ok(Some(WireEvent::SessionGroupSystemPromptResult {
                group_id,
                request_id: request_id.into(),
                text,
            }));
        }
        ClientCommand::SessionWorkInstructionRefresh { session_id } => {
            let work_instruction = refresh_session_work_instruction(state, &session_id)?;
            publish_semantic(
                state,
                WireEvent::SessionWorkInstructionUpdated {
                    session_id,
                    work_instruction,
                },
            );
        }
        ClientCommand::SessionWorkInstructionSelectionUpdate {
            session_id,
            path,
            selected,
        } => {
            let path = nonempty_text(path, "work instruction path")?;
            let work_instruction =
                update_work_instruction_selection(state, &session_id, &path, selected)?;
            // The timeline keeps showing which resident files actually load
            // with the next turn, so a selection change refreshes the notice.
            if let Some(event) = work_instruction_notice_event(state, &session_id) {
                publish_semantic(state, event);
            }
            publish_semantic(
                state,
                WireEvent::SessionWorkInstructionUpdated {
                    session_id,
                    work_instruction,
                },
            );
        }
        ClientCommand::SessionReasoningEffortUpdate {
            session_id,
            reasoning_effort,
        } => {
            let reasoning_effort = nonempty_text(reasoning_effort, "reasoning effort")?;
            let runtime_profile =
                update_session_reasoning_effort(state, &session_id, &reasoning_effort)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionEndpointReasoningEffortUpdate {
            session_id,
            endpoint_id,
            reasoning_effort,
        } => {
            let reasoning_effort = nonempty_text(reasoning_effort, "reasoning effort")?;
            let runtime_profile = update_session_endpoint_reasoning_effort(
                state,
                &session_id,
                &endpoint_id,
                &reasoning_effort,
            )?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionEndpointReasoningAutoAdjustUpdate {
            session_id,
            endpoint_id,
            enabled,
        } => {
            let runtime_profile = update_session_endpoint_reasoning_auto_adjust(
                state,
                &session_id,
                &endpoint_id,
                enabled,
            )?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionEndpointMaxInputTokensUpdate {
            session_id,
            endpoint_id,
            max_input_tokens,
        } => {
            let runtime_profile = update_session_endpoint_max_input_tokens(
                state,
                &session_id,
                &endpoint_id,
                max_input_tokens,
            )?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionIncludeReasoningInContextUpdate {
            session_id,
            enabled,
        } => {
            let runtime_profile =
                update_session_include_reasoning_in_context(state, &session_id, enabled)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::SessionUsageReset { session_id } => {
            let reset_at_ms = now_ms();
            let telemetry = {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                let session = sessions.get_mut(&session_id).ok_or("session_not_found")?;
                session.telemetry_reset_at_ms = Some(reset_at_ms);
                session.model_telemetry.clear_observations();
                session.model_telemetry.projection()
            };
            persist_web_session(state, &session_id)?;
            let event = WireEvent::SessionUsageReset {
                session_id: session_id.clone(),
                reset_at_ms,
            };
            publish_semantic(state, event.clone());
            publish_semantic(
                state,
                WireEvent::SessionModelTelemetryUpdated {
                    session_id,
                    telemetry,
                },
            );
        }
        ClientCommand::SessionResourceUsageQuery { session_id } => {
            ensure_session_exists(state, &session_id)?;
            // Fast path: share the monitor's latest 2s sweep, so every
            // connected browser tab (Insights panel, header chip) reads one
            // kernel-level sample instead of each re-reading cgroupfs and
            // /proc. A cache miss (restore in progress, monitor between
            // sweeps, no accounting scope, or a transient read error) falls
            // back to the direct probe below with unchanged semantics.
            let sweep = state.resource_samples.lookup_sweep(&session_id);
            let (sampled_at_ms, usage, system) = match sweep {
                Some((sampled_at_ms, usage, system)) => (sampled_at_ms, Some(usage), Some(system)),
                _ => {
                    let usage = agent_core::resource_caps::session_resource_usage(&session_id)
                        .map_err(|error| format!("session_resource_usage_failed:{error}"))?;
                    let system = agent_core::resource_caps::system_resource_usage()
                        .map_err(|error| format!("system_resource_usage_failed:{error}"))?;
                    (now_ms(), usage, system)
                }
            };
            let system = system.map(|usage| WebSystemResourceUsage {
                cpu_busy_ticks: usage.cpu_busy_ticks,
                cpu_total_ticks: usage.cpu_total_ticks,
                memory_total_bytes: usage.memory_total_bytes,
                memory_available_bytes: usage.memory_available_bytes,
            });
            return Ok(Some(WireEvent::SessionResourceUsage {
                session_id,
                sampled_at_ms,
                usage: usage.map(|usage| WebSessionResourceUsage {
                    cpu_usage_usec: usage.cpu_usage_usec,
                    cpu_quota_cores: usage.cpu_quota_cores,
                    memory_current_bytes: usage.memory_current_bytes,
                    memory_anon_bytes: usage.memory_anon_bytes,
                    memory_file_bytes: usage.memory_file_bytes,
                    memory_file_mapped_bytes: usage.memory_file_mapped_bytes,
                    memory_peak_bytes: usage.memory_peak_bytes,
                    swap_current_bytes: usage.swap_current_bytes,
                    memory_high_bytes: usage.memory_high_bytes,
                    memory_max_bytes: usage.memory_max_bytes,
                    oom_kill_count: usage.oom_kill_count,
                }),
                system,
            }));
        }
        ClientCommand::ModelEndpointShareExport {
            request_id,
            endpoint_id,
            basic,
            advanced,
            personal,
        } => {
            let endpoint = model_endpoint_config(state, &endpoint_id)?;
            let data = model_endpoint_share::export(&endpoint, basic, advanced, personal)?;
            return Ok(Some(WireEvent::ModelEndpointShareExported {
                request_id,
                data,
            }));
        }
        ClientCommand::ModelEndpointShareImport { request_id, data } => {
            let name = model_endpoint_share::import(state, &data)?;
            publish_semantic(
                state,
                WireEvent::ModelEndpointsUpdated {
                    endpoints: model_endpoint_reports(state)?,
                },
            );
            return Ok(Some(WireEvent::ModelEndpointShareImported {
                request_id,
                name,
            }));
        }
        ClientCommand::ModelEndpointUpsert { endpoint } => {
            let previous_endpoint = endpoint
                .id
                .as_deref()
                .map(|endpoint_id| model_endpoint_config_if_exists(state, endpoint_id))
                .transpose()?
                .flatten();
            let endpoint_id = upsert_model_endpoint(state, *endpoint)?;
            let updated_endpoint = model_endpoint_config(state, &endpoint_id)?;
            let event =
                publish_endpoint_change(state, previous_endpoint.as_ref(), &updated_endpoint)?;
            if native_compaction_probe_due_on_save(&updated_endpoint) {
                spawn_native_compaction_probe(state, &updated_endpoint.id);
            }
            return Ok(Some(event));
        }
        ClientCommand::ModelEndpointDelete { endpoint_id } => {
            delete_model_endpoint(state, &endpoint_id)?;
            prune_deleted_model_endpoint_bindings(state, &BTreeSet::from([endpoint_id.clone()]))?;
            let event = WireEvent::ModelEndpointsUpdated {
                endpoints: model_endpoint_reports(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::ModelEndpointDeleteMany { endpoint_ids } => {
            delete_model_endpoints(state, &endpoint_ids)?;
            prune_deleted_model_endpoint_bindings(
                state,
                &endpoint_ids.iter().cloned().collect::<BTreeSet<_>>(),
            )?;
            let event = WireEvent::ModelEndpointsUpdated {
                endpoints: model_endpoint_reports(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::ModelEndpointApply {
            session_id,
            endpoint_id,
        } => {
            let runtime_profile = apply_model_endpoint(state, &session_id, &endpoint_id)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::ModelEndpointChainApply {
            session_id,
            endpoint_ids,
        } => {
            let runtime_profile = apply_model_endpoint_chain(state, &session_id, &endpoint_ids)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
        ClientCommand::ModelEndpointAvailabilityRefresh => {
            refresh_model_endpoint_availability(state)?;
            return Ok(None);
        }
        ClientCommand::ModelEndpointSecretReveal { endpoint_id } => {
            let secrets = model_endpoint_secrets(state, &endpoint_id)?;
            return Ok(Some(WireEvent::ModelEndpointSecretRevealed {
                endpoint_id,
                api_key: secrets.api_key,
                http_headers: secrets.http_headers,
                request_fields: secrets.request_fields,
                private_ca_pem: secrets.private_ca_pem,
            }));
        }
        ClientCommand::ModelEndpointImportScan {
            codex_dir,
            claude_dir,
        } => {
            let codex_empty = codex_dir
                .as_deref()
                .is_none_or(|value| value.trim().is_empty());
            let claude_empty = claude_dir
                .as_deref()
                .is_none_or(|value| value.trim().is_empty());
            if codex_empty && claude_empty {
                return Err("model_endpoint_import_directory_required".to_string());
            }
            let scan = scan_model_endpoint_imports(
                codex_dir
                    .as_deref()
                    .filter(|value| !value.trim().is_empty()),
                claude_dir
                    .as_deref()
                    .filter(|value| !value.trim().is_empty()),
            )?;
            let candidates = scan
                .candidates
                .iter()
                .map(ModelEndpointImportCandidateReport::from)
                .collect();
            let event = WireEvent::ModelEndpointImportScanned {
                candidates,
                issues: scan.issues,
            };
            let mut imports = state
                .model_endpoint_imports
                .lock()
                .map_err(|_| "model_endpoint_import_state_poisoned".to_string())?;
            *imports = scan.candidates;
            return Ok(Some(event));
        }
        ClientCommand::ModelEndpointImportApply { candidate_ids } => {
            import_model_endpoints(state, &candidate_ids)?;
            let event = WireEvent::ModelEndpointsUpdated {
                endpoints: model_endpoint_reports(state)?,
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpServerUpsert { session_id, config } => {
            let server_id = config.id.clone();
            upsert_mcp_server(state, config)?;
            enable_mcp_for_session(state, &session_id, true, Some(&server_id))?;
            let _ = mark_sessions_using_mcp_server(state, &server_id)?;
            schedule_mcp_server_refresh(state, &server_id)?;
            persist_web_session(state, &session_id)?;
            let event = mcp_updated_event(state, Some(session_id))?;
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpServerDelete { server_id } => {
            delete_mcp_server(state, &server_id)?;
            let event = mcp_updated_event(state, None)?;
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpSessionToggle {
            session_id,
            server_id,
            enabled,
        } => {
            enable_mcp_for_session(state, &session_id, enabled, Some(&server_id))?;
            if enabled {
                schedule_mcp_server_refresh(state, &server_id)?;
            }
            persist_web_session(state, &session_id)?;
            let event = mcp_updated_event(state, Some(session_id))?;
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpServerDefaultToggle {
            server_id,
            default_enabled,
        } => {
            {
                let mut mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut configs = mem.mcp_configs.clone();
                let config = configs
                    .iter_mut()
                    .find(|config| config.id == server_id)
                    .ok_or_else(|| "mcp_server_not_found".to_string())?;
                config.default_enabled = default_enabled;
                mem.mcp_store.save(&configs)?;
                mem.mcp_configs = configs;
            }
            // Sessions that never chose their own set keep following the new default.
            for session_id in apply_default_mcp_to_following_sessions(state)? {
                persist_web_session(state, &session_id)?;
                let event = mcp_updated_event(state, Some(session_id))?;
                publish_semantic(state, event);
            }
            // Everyone needs the new flag; only the definition list changes here.
            let event = WireEvent::McpDefaultsChanged {
                servers: mcp_reports(&current_mem_state(state)?),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpSessionShareGroup { session_id } => {
            let request_id = command_id.ok_or("mcp_request_id_required")?.to_string();
            let added = share_mcp_with_group(state, &session_id)?;
            return Ok(Some(WireEvent::McpGroupShareResult {
                request_id,
                session_id,
                added,
            }));
        }
        ClientCommand::McpServerReconnect {
            session_id,
            server_id,
        } => {
            mark_session_mcp_changed(state, &session_id)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .mcp_runtime
                .disconnect(&server_id);
            schedule_mcp_server_refresh(state, &server_id)?;
            let event = mcp_updated_event(state, Some(session_id))?;
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::McpServerSecretsReveal { server_id } => {
            return Ok(Some(WireEvent::McpServerSecretsRevealed {
                values: mcp_server_secret_values(state, &server_id)?,
                server_id,
            }));
        }
        ClientCommand::MemTemporaryItemsList => {
            let memory_dir = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .layout
                .memory_dir();
            return Ok(Some(WireEvent::MemTemporaryItems {
                items: list_mem_temporary_items_at(&memory_dir)?,
                error: None,
            }));
        }
        ClientCommand::MemTemporaryItemsDelete { ids } => {
            let memory_dir = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .layout
                .memory_dir();
            delete_mem_temporary_items_at(&memory_dir, &ids)?;
            return Ok(Some(WireEvent::MemTemporaryItems {
                items: list_mem_temporary_items_at(&memory_dir)?,
                error: None,
            }));
        }
        ClientCommand::MemTemporaryRetentionUpdate { days, max_bytes } => {
            validate_mem_temporary_retention_days(days)?;
            validate_mem_temporary_capacity_bytes(max_bytes)?;
            let (layout, store, mut settings) = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, temporary_retention_days, days);
                set_explicit!(settings, temporary_capacity_bytes, max_bytes);
                (mem.layout.clone(), mem.session_store.clone(), settings)
            };
            settings.check_current().map_err(mem_settings_error)?;
            // Apply first: a failed cleanup must not persist a setting that the
            // running process did not successfully enforce.
            apply_temporary_retention(&layout, &store, days, max_bytes, now_ms_i64())?;
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: days,
                temporary_capacity_bytes: max_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::MemConversationCapacityUpdate { max_bytes } => {
            validate_mem_conversation_capacity_bytes(max_bytes)?;
            if let Some(total_bytes) = max_bytes {
                let stable_bytes = RollingCapacity::from_total_bytes(total_bytes)
                    .map_err(|_| "mem_conversation_capacity_bytes_invalid".to_string())?
                    .stable_bytes;
                let mailbox_bytes = {
                    let _guard = state
                        .mem_mail_runtime
                        .io_lock
                        .lock()
                        .map_err(|_| "mem_mail_runtime_poisoned")?;
                    mem_mail_storage_usage(state)?.0
                };
                // Shrinking below the Mailbox footprint would leave no shared
                // budget at all and force every piece of history to be pruned.
                if mailbox_bytes > stable_bytes {
                    return Err("mem_conversation_capacity_below_mailbox_usage".to_string());
                }
            }
            let (store, mut settings) = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, conversation_capacity_bytes, max_bytes);
                (mem.session_store.clone(), settings)
            };
            settings.check_current().map_err(mem_settings_error)?;
            apply_conversation_capacity(state, &store, max_bytes)?;
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: max_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::MemMailboxCapacityUpdate { max_bytes } => {
            validate_mem_mailbox_capacity_bytes(max_bytes)?;
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, mailbox_capacity_bytes, max_bytes);
                settings
            };
            let _guard = state
                .mem_mail_runtime
                .io_lock
                .lock()
                .map_err(|_| "mem_mail_runtime_poisoned")?;
            let (usage_bytes, _, _) = mem_mail_storage_usage(state)?;
            if max_bytes.is_some_and(|limit| usage_bytes > limit) {
                return Err("mem_mailbox_capacity_below_usage".to_string());
            }
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::MemStorageUsageQuery => {
            let memory_dir = current_mem_state(state)?.layout.memory_dir();
            let temporary_bytes = mem_temporary_usage_at(&memory_dir)?;
            let favorite_bytes = ChatLibrary::new(&memory_dir).capacity()?.used_bytes;
            let store = current_session_store(state)?;
            let conversation_bytes = conversation_history_usage(&store)?;
            let (dialogue_bytes, process_bytes) = conversation_tier_usage(&store)?;
            let dir = mem_mail_dir(state)?;
            let _guard = state
                .mem_mail_runtime
                .io_lock
                .lock()
                .map_err(|_| "mem_mail_runtime_poisoned")?;
            refresh_mem_mail_usage(state, &dir)?;
            let (mailbox_bytes, mailbox_files, _) = mem_mail_storage_usage(state)?;
            return Ok(Some(WireEvent::MemStorageUsage {
                temporary_bytes,
                conversation_bytes,
                mailbox_bytes,
                mailbox_files,
                favorite_bytes,
                dialogue_bytes,
                process_bytes,
            }));
        }
        ClientCommand::SystemModelToolResultBytesUpdate { max_bytes } => {
            validate_model_tool_result_bytes(max_bytes)?;
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, model_tool_result_bytes, max_bytes);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            update_all_worker_model_tool_result_bytes(state, max_bytes)?;
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: max_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SystemContextCompressThresholdUpdate { percent } => {
            validate_context_compress_threshold_percent(percent)?;
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, context_compress_threshold_percent, percent);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            update_all_worker_context_compress_threshold_percent(state, percent)?;
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SystemIncludeReasoningInContextUpdate { enabled } => {
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, include_reasoning_in_context, enabled);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            // The persisted system setting outranks the launch default so new
            // and restored Sessions inherit it.
            state
                .template
                .settings
                .lock()
                .map_err(|_| "template_settings_poisoned")?
                .include_reasoning_in_context = enabled;
            propagate_reasoning_default(state, enabled)?;
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: enabled,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SystemRestorePromptContextOnStartupUpdate { enabled } => {
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, restore_prompt_context_on_startup, enabled);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: enabled,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SystemResourceCapsUpdate {
            cpu_enabled,
            cpu_percent,
            mem_enabled,
            mem_percent,
        } => {
            current_mem_state(state)?
                .settings
                .check_current()
                .map_err(mem_settings_error)?;
            // Kernel first: if the bound cannot be applied, nothing is saved
            // and the UI reports the error, so the stored setting is always
            // what the kernel enforces.
            agent_core::resource_caps::update_system_resource_caps(
                cpu_enabled,
                cpu_percent,
                mem_enabled,
                mem_percent,
            )
            .map_err(|error| format!("invalid_system_resource_caps:{error}"))?;
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, system_cpu_cap_enabled, cpu_enabled);
                set_explicit!(settings, system_cpu_cap_percent, cpu_percent);
                set_explicit!(settings, system_mem_cap_enabled, mem_enabled);
                set_explicit!(settings, system_mem_cap_percent, mem_percent);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::SystemResourceCapsEscalate {
            cpu_enabled,
            cpu_percent,
            mem_enabled,
            mem_percent,
            password,
        } => {
            // Root repair first (only when the probe says root can help),
            // then the kernel, then persistence: a stored setting must
            // always be what the kernel enforces. The password is zeroized
            // on drop and never logged, echoed, or persisted.
            let password = ZeroizingPassword(password);
            current_mem_state(state)?
                .settings
                .check_current()
                .map_err(mem_settings_error)?;
            let readiness = agent_core::resource_caps::probe_instance_resource_caps();
            let mut actions: Vec<agent_core::resource_caps::ResourceCapEscalationAction> =
                Vec::new();
            for status in [&readiness.cpu, &readiness.mem] {
                if let agent_core::resource_caps::ResourceCapReadiness::NeedsEscalation {
                    actions: plan,
                } = status
                {
                    for action in plan {
                        if !actions.contains(action) {
                            actions.push(action.clone());
                        }
                    }
                }
            }
            if !actions.is_empty() {
                agent_core::resource_caps::apply_resource_cap_escalation_plan(
                    &actions,
                    password.as_bytes(),
                )
                .map_err(|error| format!("invalid_system_resource_caps:{error}"))?;
            }
            agent_core::resource_caps::update_system_resource_caps(
                cpu_enabled,
                cpu_percent,
                mem_enabled,
                mem_percent,
            )
            .map_err(|error| format!("invalid_system_resource_caps:{error}"))?;
            let mut settings = {
                let mem = state
                    .mem
                    .lock()
                    .map_err(|_| "mem_state_poisoned".to_string())?;
                let mut settings = mem.settings.clone();
                set_explicit!(settings, system_cpu_cap_enabled, cpu_enabled);
                set_explicit!(settings, system_cpu_cap_percent, cpu_percent);
                set_explicit!(settings, system_mem_cap_enabled, mem_enabled);
                set_explicit!(settings, system_mem_cap_percent, mem_percent);
                settings
            };
            settings.commit().map_err(mem_settings_error)?;
            state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .settings = settings.clone();
            let event = WireEvent::MemSettingsUpdated {
                temporary_retention_days: settings.temporary_retention_days,
                temporary_capacity_bytes: settings.temporary_capacity_bytes,
                conversation_capacity_bytes: settings.conversation_capacity_bytes,
                mailbox_capacity_bytes: settings.mailbox_capacity_bytes,
                model_tool_result_bytes: settings.model_tool_result_bytes,
                context_compress_threshold_percent: settings.context_compress_threshold_percent,
                include_reasoning_in_context: settings.include_reasoning_in_context,
                restore_prompt_context_on_startup: settings.restore_prompt_context_on_startup,
                system_cpu_cap_percent: settings.system_cpu_cap_percent,
                system_mem_cap_percent: settings.system_mem_cap_percent,
                system_cpu_cap_enabled: settings.system_cpu_cap_enabled,
                system_mem_cap_enabled: settings.system_mem_cap_enabled,
                resource_caps: resource_caps_projection(&settings),
            };
            publish_semantic(state, event.clone());
            return Ok(Some(event));
        }
        ClientCommand::MemSwitch { path, stop_running } => {
            let mut epoch = state
                .mem_epoch
                .write()
                .map_err(|_| "mem_epoch_poisoned".to_string())?;
            switch_mem_space(state, port, &path, stop_running)?;
            *epoch = epoch.saturating_add(1);
            state
                .semantic_delivery
                .broadcast_baseline_with(|event_cursor| WireEvent::Hello {
                    snapshot: snapshot_for(state, port),
                    event_cursor,
                    event_replay_floor: event_cursor,
                });
        }
    }

    Ok(None)
}

fn session_has_live_work_for_mem_switch(session: &WebSession) -> bool {
    session.active_turn_id.is_some()
        || session.pending_turn_id.is_some()
        || session.state == "working"
        || session
            .workers
            .iter()
            .any(|worker| worker.state == "working")
        || !session.pending_unconsumed_supplements.is_empty()
        || session.pending_work_instruction_turn.is_some()
        || !session.message_queue.is_empty()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MemSwitchLiveSession {
    session_id: String,
    turn_id: Option<String>,
}

fn live_sessions_for_mem_switch(state: &AppState) -> Result<Vec<MemSwitchLiveSession>, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    Ok(sessions
        .values()
        .filter(|session| session_has_live_work_for_mem_switch(session))
        .map(|session| MemSwitchLiveSession {
            session_id: session.session_id.clone(),
            turn_id: session
                .active_turn_id
                .as_ref()
                .or(session.pending_turn_id.as_ref())
                .cloned()
                .or_else(|| {
                    session
                        .turns
                        .iter()
                        .rev()
                        .find(|turn| turn.final_answer.is_none() && turn.completion.is_none())
                        .map(|turn| turn.turn_id.clone())
                }),
        })
        .collect())
}

fn interrupt_old_mem_sessions_after_worker_shutdown(
    state: &AppState,
    live_sessions: &[MemSwitchLiveSession],
) -> Result<(), String> {
    let queued_items = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        live_sessions
            .iter()
            .filter_map(|live| {
                sessions.get(&live.session_id).map(|session| {
                    (
                        live.session_id.clone(),
                        session.message_queue.projection().items.clone(),
                    )
                })
            })
            .collect::<Vec<_>>()
    };
    for (session_id, items) in &queued_items {
        for item in items {
            append_interrupted_queued_message_history(state, session_id, item)?;
        }
    }

    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let interrupted_at_ms = now_ms();
        for live in live_sessions {
            let Some(session) = sessions.get_mut(&live.session_id) else {
                continue;
            };
            for worker in &mut session.workers {
                if worker.state == "working" {
                    worker.state = "ready".to_string();
                }
            }
            let target_finished = live.turn_id.as_ref().is_some_and(|turn_id| {
                session.turns.iter().any(|turn| {
                    turn.turn_id == *turn_id
                        && (turn.final_answer.is_some() || turn.completion.is_some())
                })
            });
            if !target_finished {
                if let Some(turn_id) = &live.turn_id {
                    if let Some(turn) = session.turns.iter_mut().find(|turn| {
                        turn.turn_id == *turn_id
                            && turn.final_answer.is_none()
                            && turn.completion.is_none()
                    }) {
                        turn.state = "interrupted".to_string();
                        turn.interrupted_at_ms.get_or_insert(interrupted_at_ms);
                    }
                }
                session.state = "interrupted".to_string();
            } else {
                session.state = aggregate_web_session_state(&session.workers, "ready");
            }

            // A confirmed MEM switch transfers execution ownership to another
            // MEM. Materialize accepted input as interrupted history, then drop
            // every executable queue/dispatch field before the old MEM is left.
            let queued = session.message_queue.projection().items.clone();
            for item in &queued {
                if let Some(turn) = session
                    .turns
                    .iter_mut()
                    .find(|turn| turn.turn_id == item.payload.turn_id)
                {
                    if turn.final_answer.is_none() && turn.completion.is_none() {
                        turn.state = "interrupted".to_string();
                        turn.interrupted_at_ms.get_or_insert(interrupted_at_ms);
                    }
                    continue;
                }
                let (message, turn) = interrupted_turn_from_queued_message(item, interrupted_at_ms);
                session.messages.push(message);
                session.turns.push(turn);
            }
            session
                .messages
                .sort_by_key(|message| message.created_at_ms);
            session.turns.sort_by_key(|turn| turn.created_at_ms);
            session.message_queue = SessionMessageQueue::new(MAX_NEXT_TURN_INTENTS);
            session.active_turn_id = None;
            session.cancelling_turn_id = None;
            session.pending_turn_id = None;
            session.pending_unconsumed_supplements.clear();
            session.pending_work_instruction_turn = None;
        }
    }
    for live in live_sessions {
        persist_message_queue(state, &live.session_id)?;
        persist_web_session(state, &live.session_id)?;
    }
    Ok(())
}

fn switch_mem_space(
    state: &AppState,
    port: u16,
    path: &str,
    stop_running: bool,
) -> Result<WebSnapshot, String> {
    let requested_path = Path::new(path);
    let mut next_mem = if requested_path.is_absolute() {
        WebMemState::from_directory_with_debug_defaults(requested_path, state.debug.is_some())?
    } else {
        validate_web_space_name(path)?;
        let data_root = current_mem_state(state)?.layout.data_root().to_path_buf();
        WebMemState::new_with_debug_defaults(data_root, path.to_string(), state.debug.is_some())?
    };
    let current_path = absolute_path(current_mem_state(state)?.layout.space_dir());
    let next_path = absolute_path(next_mem.layout.space_dir());
    if current_path == next_path {
        return Ok(snapshot_for(state, port));
    }
    let live_sessions = live_sessions_for_mem_switch(state)?;
    if !live_sessions.is_empty() && !stop_running {
        return Err("mem_switch_active_sessions_confirmation_required".to_string());
    }
    let running_instance_info = state
        .web_instance
        .lock()
        .map_err(|_| "web_instance_poisoned".to_string())?
        .info()
        .clone();
    let mut next_web_instance =
        WebInstanceLease::acquire(&web_instance_path(&next_mem)).map_err(|error| {
            friendly_web_instance_error(error, next_mem.layout.data_root(), &next_mem.space)
        })?;
    align_owned_settings(&mut next_mem, state.debug.is_some())?;
    next_web_instance.publish(&running_instance_info)?;
    apply_instance_resource_caps_from_mem(&next_mem);
    let old_manager = {
        let mut manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        for worker_id in manager
            .statuses()
            .into_iter()
            .map(|status| status.identity.worker_id)
            .collect::<Vec<_>>()
        {
            let _ = manager.request_shutdown(&worker_id);
        }
        std::mem::take(&mut *manager)
    };
    let shutdown_result = old_manager.shutdown_all();
    interrupt_old_mem_sessions_after_worker_shutdown(state, &live_sessions)?;
    shutdown_result.map_err(|error| format!("mem_switch_worker_shutdown_failed:{error}"))?;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        state.external_access.clear();
        choice::clear(state);
        state.agent_api.clear_scoped();
        sessions.clear();
    }
    {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let switched_at = Instant::now();
        checkpoint_temporary_maintenance_runtime(&mut mem, switched_at)?;
        next_mem.temporary_maintenance.checkpoint_started_at = switched_at;
        *mem = next_mem;
    }
    state
        .command_dedup
        .lock()
        .map_err(|_| "command_dedup_poisoned".to_string())?
        .clear();
    reset_mem_mail_runtime(state)?;
    {
        let mut lease = state
            .web_instance
            .lock()
            .map_err(|_| "web_instance_poisoned".to_string())?;
        *lease = next_web_instance;
    }
    let switched_memory_dir = current_mem_state(state)?.layout.memory_dir();
    update_web_instance_registration(state, &switched_memory_dir);
    if restore_stored_sessions(state)? == 0 {
        let _ = create_session(state, None, None, BTreeMap::new())?;
    }
    let _ = schedule_selected_session_mcp_refreshes(state);
    Ok(snapshot_for(state, port))
}

fn mcp_reports(mem: &WebMemState) -> Vec<McpServerReport> {
    mem.mcp_configs
        .iter()
        .map(|config| {
            mem.mcp_reports
                .get(&config.id)
                .filter(|report| report.config.same_connection(config))
                .cloned()
                .map(|mut report| {
                    report.config.default_enabled = config.default_enabled;
                    report
                })
                .unwrap_or_else(|| McpServerReport {
                    config: config.clone(),
                    state: if config.enabled {
                        "disconnected"
                    } else {
                        "disabled"
                    }
                    .to_string(),
                    error: None,
                    instructions: None,
                    tools: Vec::new(),
                })
        })
        .map(redact_mcp_report)
        .collect()
}

fn upsert_mcp_server(state: &AppState, mut config: McpServerConfig) -> Result<(), String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    // Only the dedicated default toggle may change the MEM policy. In particular,
    // an older client or a stale editor must not overwrite someone else's toggle.
    config.default_enabled = false;
    if let Some(existing) = mem.mcp_configs.iter().find(|item| item.id == config.id) {
        config.default_enabled = existing.default_enabled;
        merge_redacted_mcp_values(&mut config, existing);
    }
    if let Some(existing) = mem.mcp_configs.iter_mut().find(|item| item.id == config.id) {
        *existing = config;
    } else {
        mem.mcp_configs.push(config);
    }
    mem.mcp_configs.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    mem.mcp_store.save(&mem.mcp_configs)
}

fn redact_mcp_report(mut report: McpServerReport) -> McpServerReport {
    match &mut report.config.transport {
        agent_core::mcp::McpTransportConfig::Stdio { env, .. } => redact_sensitive_map(env),
        agent_core::mcp::McpTransportConfig::StreamableHttp { headers, .. } => {
            redact_sensitive_map(headers)
        }
        agent_core::mcp::McpTransportConfig::Sse { headers, .. } => redact_sensitive_map(headers),
    }
    report
}

fn redact_sensitive_map(values: &mut BTreeMap<String, String>) {
    for (key, value) in values {
        if is_sensitive_mcp_key(key) {
            *value = "****".to_string();
        }
    }
}

fn merge_redacted_mcp_values(config: &mut McpServerConfig, existing: &McpServerConfig) {
    match (&mut config.transport, &existing.transport) {
        (
            agent_core::mcp::McpTransportConfig::Stdio { env, .. },
            agent_core::mcp::McpTransportConfig::Stdio { env: old, .. },
        )
        | (
            agent_core::mcp::McpTransportConfig::StreamableHttp { headers: env, .. },
            agent_core::mcp::McpTransportConfig::StreamableHttp { headers: old, .. },
        )
        | (
            agent_core::mcp::McpTransportConfig::Sse { headers: env, .. },
            agent_core::mcp::McpTransportConfig::Sse { headers: old, .. },
        ) => {
            for (key, value) in env {
                if value == "****" {
                    if let Some(previous) = old.get(key) {
                        *value = previous.clone();
                    }
                }
            }
        }
        _ => {}
    }
}

fn mcp_server_secret_values(
    state: &AppState,
    server_id: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let config = mem
        .mcp_configs
        .iter()
        .find(|config| config.id == server_id)
        .ok_or_else(|| "mcp_server_not_found".to_string())?;
    let values = match &config.transport {
        agent_core::mcp::McpTransportConfig::Stdio { env, .. } => env,
        agent_core::mcp::McpTransportConfig::StreamableHttp { headers, .. }
        | agent_core::mcp::McpTransportConfig::Sse { headers, .. } => headers,
    };
    Ok(values
        .iter()
        .filter(|(key, _)| is_sensitive_mcp_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

fn is_sensitive_mcp_key(key: &str) -> bool {
    let normalized = key.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "AUTH", "CREDENTIAL"]
        .iter()
        .any(|marker| normalized.contains(marker))
}

fn delete_mcp_server(state: &AppState, server_id: &str) -> Result<(), String> {
    let server_id = server_id.trim();
    if server_id.is_empty() {
        return Err("mcp_server_id_required".to_string());
    }
    {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        mem.mcp_runtime.disconnect(server_id);
        mem.mcp_configs.retain(|config| config.id != server_id);
        mem.mcp_reports.remove(server_id);
        mem.mcp_store.save(&mem.mcp_configs)?;
    }
    let session_ids = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let mut changed = Vec::new();
        for session in sessions.values_mut() {
            let before = session.mcp_server_ids.len();
            session.mcp_server_ids.retain(|id| id != server_id);
            if session.mcp_server_ids.len() != before {
                session.mcp_config_revision = session.mcp_config_revision.saturating_add(1);
                changed.push(session.session_id.clone());
            }
        }
        changed
    };
    for session_id in session_ids {
        persist_web_session(state, &session_id)?;
    }
    Ok(())
}

/// Ids of definitions enabled for Sessions that have not chosen their own set.
fn default_mcp_server_ids(state: &AppState) -> Result<Vec<String>, String> {
    let mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut ids: Vec<_> = mem
        .mcp_configs
        .iter()
        .filter(|config| config.enabled && config.default_enabled)
        .map(|config| config.id.clone())
        .collect();
    ids.sort();
    Ok(ids)
}

/// Called under the global mutation barrier. An absent group is not a shared
/// group. A no-op must not turn a follower into a customized Session.
fn share_mcp_with_group(state: &AppState, session_id: &str) -> Result<usize, String> {
    let (group, mut server_ids) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let source = sessions.get(session_id).ok_or("session_not_found")?;
        let Some(group) = source.group_id.clone() else {
            return Ok(0);
        };
        (group, source.mcp_server_ids.clone())
    };
    {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        server_ids.retain(|id| {
            mem.mcp_configs
                .iter()
                .any(|config| config.enabled && &config.id == id)
        });
    }
    if server_ids.is_empty() {
        return Ok(0);
    }
    let changed = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let mut changed = Vec::new();
        for peer in sessions.values_mut() {
            if peer.session_id == session_id || peer.group_id.as_ref() != Some(&group) {
                continue;
            }
            let before = peer.mcp_server_ids.len();
            for id in &server_ids {
                if !peer.mcp_server_ids.contains(id) {
                    peer.mcp_server_ids.push(id.clone());
                }
            }
            if peer.mcp_server_ids.len() != before {
                peer.mcp_server_ids.sort();
                peer.mcp_selection_customized = true;
                peer.mcp_config_revision = peer.mcp_config_revision.saturating_add(1);
                changed.push(peer.session_id.clone());
            }
        }
        changed
    };
    for peer in &changed {
        persist_web_session(state, peer)?;
        publish_semantic(state, mcp_updated_event(state, Some(peer.clone()))?);
    }
    Ok(changed.len())
}

/// A Session that still follows the default must see a changed default on its next
/// turn, so the new set is written into its effective selection.
fn apply_default_mcp_to_following_sessions(state: &AppState) -> Result<Vec<String>, String> {
    let default_ids = default_mcp_server_ids(state)?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let mut changed = Vec::new();
    for session in sessions.values_mut() {
        if session.mcp_selection_customized || session.mcp_server_ids == default_ids {
            continue;
        }
        session.mcp_server_ids = default_ids.clone();
        session.mcp_config_revision = session.mcp_config_revision.saturating_add(1);
        changed.push(session.session_id.clone());
    }
    Ok(changed)
}

fn enable_mcp_for_session(
    state: &AppState,
    session_id: &str,
    enabled: bool,
    server_id: Option<&str>,
) -> Result<(), String> {
    let server_id = server_id.ok_or_else(|| "mcp_server_id_required".to_string())?;
    if !current_mem_state(state)?
        .mcp_configs
        .iter()
        .any(|config| config.id == server_id)
    {
        return Err("mcp_server_not_found".to_string());
    }
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let before = session.mcp_server_ids.clone();
    if enabled {
        if !session.mcp_server_ids.iter().any(|id| id == server_id) {
            session.mcp_server_ids.push(server_id.to_string());
            session.mcp_server_ids.sort();
        }
    } else {
        session.mcp_server_ids.retain(|id| id != server_id);
    }
    if session.mcp_server_ids != before {
        session.mcp_config_revision = session.mcp_config_revision.saturating_add(1);
    }
    // Choosing is what makes a Session independent, even when the choice changes nothing.
    session.mcp_selection_customized = true;
    Ok(())
}

fn mark_session_mcp_changed(state: &AppState, session_id: &str) -> Result<(), String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    session.mcp_config_revision = session.mcp_config_revision.saturating_add(1);
    Ok(())
}

fn mark_sessions_using_mcp_server(
    state: &AppState,
    server_id: &str,
) -> Result<Vec<String>, String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let mut changed = Vec::new();
    for session in sessions.values_mut() {
        if session.mcp_server_ids.iter().any(|id| id == server_id) {
            session.mcp_config_revision = session.mcp_config_revision.saturating_add(1);
            changed.push(session.session_id.clone());
        }
    }
    Ok(changed)
}

fn schedule_mcp_server_refresh(state: &AppState, server_id: &str) -> Result<bool, String> {
    let (runtime, config, space) = {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let config = mem
            .mcp_configs
            .iter()
            .find(|config| config.id == server_id)
            .cloned()
            .ok_or_else(|| "mcp_server_not_found".to_string())?;
        if !config.enabled {
            return Ok(false);
        }
        if mem.mcp_reports.get(server_id).is_some_and(|report| {
            report.config.same_connection(&config) && report.state == "connecting"
        }) {
            return Ok(false);
        }
        mem.mcp_reports.insert(
            server_id.to_string(),
            McpServerReport {
                config: config.clone(),
                state: "connecting".to_string(),
                error: None,
                instructions: None,
                tools: Vec::new(),
            },
        );
        (mem.mcp_runtime.clone(), config, mem.space.clone())
    };
    let state = state.clone();
    std::thread::Builder::new()
        .name(format!("timem-mcp-connect-{}", config.id))
        .spawn(move || {
            let report = match runtime.connect_with_capabilities(&config) {
                Ok(capabilities) => McpServerReport {
                    config: config.clone(),
                    state: "connected".to_string(),
                    error: None,
                    instructions: capabilities.instructions,
                    tools: capabilities.tools,
                },
                Err(error) => McpServerReport {
                    config: config.clone(),
                    state: "error".to_string(),
                    error: Some(error),
                    instructions: None,
                    tools: Vec::new(),
                },
            };
            let connected = report.state == "connected";
            // The report is only accepted while it still describes the current
            // mem state and connection; a config replaced meanwhile is stale.
            let still_current = |mem: &WebMemState| {
                mem.space == space
                    && mem
                        .mcp_configs
                        .iter()
                        .any(|current| current.same_connection(&config))
            };
            if !state.mem.lock().ok().is_some_and(|mem| still_current(&mem)) {
                runtime.disconnect(&config.id);
                return;
            }
            // Mark the sessions before the connected report becomes visible:
            // a connected report means the discovered tools are ready, and
            // every session using this server must already carry the pending
            // revision that applies them. Observers that act on the report
            // would otherwise race the marking and apply a revision that is
            // bumped again right after.
            let session_ids = if connected {
                mark_sessions_using_mcp_server(&state, &config.id).unwrap_or_default()
            } else {
                state
                    .sessions
                    .lock()
                    .ok()
                    .map(|sessions| {
                        sessions
                            .values()
                            .filter(|session| {
                                session.mcp_server_ids.iter().any(|id| id == &config.id)
                            })
                            .map(|session| session.session_id.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let accepted = state.mem.lock().ok().is_some_and(|mut mem| {
                if !still_current(&mem) {
                    return false;
                }
                mem.mcp_reports.insert(config.id.clone(), report);
                true
            });
            if !accepted {
                runtime.disconnect(&config.id);
                return;
            }
            for session_id in session_ids {
                if let Ok(event) = mcp_updated_event(&state, Some(session_id)) {
                    publish_semantic(&state, event);
                }
            }
        })
        .map_err(|error| format!("mcp_refresh_spawn_failed:{error}"))?;
    Ok(true)
}

fn schedule_selected_session_mcp_refreshes(state: &AppState) -> Result<usize, String> {
    let selected = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .values()
        .flat_map(|session| session.mcp_server_ids.iter().cloned())
        .collect::<BTreeSet<_>>();
    let enabled = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .mcp_configs
        .iter()
        .filter(|config| config.enabled && selected.contains(&config.id))
        .map(|config| config.id.clone())
        .collect::<Vec<_>>();
    let mut scheduled = 0usize;
    for server_id in enabled {
        scheduled += usize::from(schedule_mcp_server_refresh(state, &server_id)?);
    }
    Ok(scheduled)
}

fn apply_pending_session_mcp(state: &AppState, session_id: &str) -> Result<bool, String> {
    let pending = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.mcp_config_revision != session.applied_mcp_config_revision
    };
    if pending {
        sync_session_mcp(state, session_id)?;
    }
    Ok(pending)
}

fn sync_session_mcp(state: &AppState, session_id: &str) -> Result<(), String> {
    let (server_ids, worker_ids, target_revision) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        (
            session.mcp_server_ids.clone(),
            session
                .workers
                .iter()
                .map(|worker| worker.worker_id.clone())
                .collect::<Vec<_>>(),
            session.mcp_config_revision,
        )
    };
    let (runtime, configs, cached_reports) = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let configs = mem
            .mcp_configs
            .iter()
            .filter(|config| config.enabled && server_ids.iter().any(|id| id == &config.id))
            .cloned()
            .collect::<Vec<_>>();
        (mem.mcp_runtime.clone(), configs, mem.mcp_reports.clone())
    };
    let mut tools = Vec::<McpTool>::new();
    let mut instructions = BTreeMap::<String, String>::new();
    let mut refresh_ids = Vec::new();
    for config in &configs {
        let cached = cached_reports
            .get(&config.id)
            .filter(|report| report.config.same_connection(config) && report.state == "connected")
            .map(|report| report.tools.clone());
        if let Some(discovered) = cached {
            tools.extend(discovered);
            if let Some(server_instructions) = cached_reports
                .get(&config.id)
                .and_then(|report| report.instructions.as_ref())
            {
                instructions.insert(config.id.clone(), server_instructions.clone());
            }
        } else {
            refresh_ids.push(config.id.clone());
        }
    }
    let base =
        CapabilityRegistry::builtin_with_overlay_dir(state.template.data_dir.join("capabilities"))
            .unwrap_or_else(|_| CapabilityRegistry::builtin());
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?;
    for worker_id in worker_ids {
        if let Some(handle) = manager.handle(&worker_id) {
            handle.update_mcp_with_instructions(
                base.clone(),
                runtime.clone(),
                configs.clone(),
                tools.clone(),
                instructions.clone(),
            )?;
        }
    }
    drop(manager);
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if session.mcp_config_revision == target_revision {
            session.applied_mcp_config_revision = target_revision;
        }
    }
    persist_web_session(state, session_id)?;
    for server_id in refresh_ids {
        let _ = schedule_mcp_server_refresh(state, &server_id)?;
    }
    Ok(())
}

fn mcp_updated_event(state: &AppState, session_id: Option<String>) -> Result<WireEvent, String> {
    let servers = mcp_reports(&current_mem_state(state)?);
    let (enabled_server_ids, mcp_selection_customized) = match session_id.as_deref() {
        Some(session_id) => state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?
            .get(session_id)
            .map(|session| {
                (
                    session.mcp_server_ids.clone(),
                    Some(session.mcp_selection_customized),
                )
            })
            .ok_or_else(|| "session_not_found".to_string())?,
        None => (Vec::new(), None),
    };
    Ok(WireEvent::McpUpdated {
        session_id,
        servers,
        enabled_server_ids,
        mcp_selection_customized,
    })
}

fn ensure_agent_name_available(
    sessions: &BTreeMap<String, WebSession>,
    name: &str,
    except: Option<&str>,
) -> Result<(), String> {
    if sessions.values().any(|s| {
        Some(s.session_id.as_str()) != except
            && s.display_name.trim().eq_ignore_ascii_case(name.trim())
    }) {
        return Err("Agent name already exists".into());
    }
    Ok(())
}

// Input is newest last. Reserve every original name before allocating suffixes,
// so an older Agent called “Build 2” never loses its name to a duplicate “Build”.
fn disambiguate_stored_agent_names(stored: &mut [StoredSession]) {
    let mut used = stored
        .iter()
        .map(|s| s.display_name.trim().to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    let mut next = BTreeMap::new();
    for session in stored.iter_mut().rev() {
        let base = session.display_name.trim();
        let key = base.to_ascii_lowercase();
        let suffix = next.entry(key.clone()).or_insert(1usize);
        if *suffix == 1 {
            *suffix = 2;
            continue;
        }
        while !used.insert(format!("{key} {suffix}")) {
            *suffix += 1;
        }
        session.display_name = format!("{base} {suffix}");
        *suffix += 1;
    }
}

fn next_untitled_session_name<'a>(display_names: impl Iterator<Item = &'a str>) -> String {
    let used = display_names
        .filter_map(|name| name.trim().split_once(' '))
        .filter_map(|(prefix, suffix)| prefix.eq_ignore_ascii_case("Untitled").then_some(suffix))
        .filter_map(|suffix| suffix.parse::<u64>().ok())
        .filter(|number| *number > 0)
        .collect::<BTreeSet<_>>();
    let mut number = 1_u64;
    while used.contains(&number) {
        number = number.saturating_add(1);
    }
    format!("Untitled {number}")
}

fn create_session(
    state: &AppState,
    display_name: Option<String>,
    requested_workspace: Option<String>,
    env_overrides: BTreeMap<String, String>,
) -> Result<String, String> {
    create_session_in_group(
        state,
        display_name,
        requested_workspace,
        None,
        None,
        env_overrides,
    )
}

fn generate_compact_session_id(
    state: &AppState,
    reserved: &BTreeSet<String>,
) -> Result<String, String> {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let store = current_session_store(state)?;
    let spool_root = crate::mailbox::mailbox_spool_root();
    for _ in 0..32 {
        let mut random = [0_u8; 6];
        agent_core::os::fill_secure_random(&mut random)
            .map_err(|error| format!("secure_session_id_generation_failed:{error}"))?;
        let session_id: String = random
            .iter()
            .map(|byte| ALPHABET[*byte as usize % ALPHABET.len()] as char)
            .collect();
        let live_collision = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?
            .contains_key(&session_id);
        if !live_collision
            && !reserved.contains(&session_id)
            && !store.sessions_dir().join(&session_id).exists()
            && !crate::mailbox::mailbox_exists(&spool_root, &format!("id_{session_id}"))
            // Not an input-compat path: until the one-time migration runs,
            // pre-migration spool dirs can still be named mb-{compact}; a
            // freshly minted id must collide with neither form on disk.
            && !crate::mailbox::mailbox_exists(&spool_root, &format!("mb-{session_id}"))
        {
            return Ok(session_id);
        }
    }
    Err("session_id_collision_exhausted".to_string())
}

fn generate_session_id(state: &AppState) -> Result<String, String> {
    generate_compact_session_id(state, &BTreeSet::new())
}

fn create_session_in_group(
    state: &AppState,
    display_name: Option<String>,
    requested_workspace: Option<String>,
    group_id: Option<String>,
    model_endpoint_id: Option<&str>,
    env_overrides: BTreeMap<String, String>,
) -> Result<String, String> {
    if let Some(group_id) = group_id.as_deref() {
        if !current_mem_state(state)?
            .session_groups
            .iter()
            .any(|group| group.id == group_id)
        {
            return Err("session_group_not_found".to_string());
        }
    }
    // Resolve a single saved route before allocating a session or starting its worker.
    // Legacy callers can still supply env overrides instead of a binding.
    if model_endpoint_id.is_some() && !env_overrides.is_empty() {
        return Err("session_endpoint_env_conflict".to_string());
    }
    let endpoint = model_endpoint_id
        .map(|id| model_endpoint_config(state, id))
        .transpose()?;
    let name_gate = state
        .agent_name_gate
        .lock()
        .map_err(|_| "agent_name_gate_poisoned")?;
    let display_name = display_name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty());
    if let Some(name) = display_name.as_deref() {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        ensure_agent_name_available(&sessions, name, None)?;
    }
    let session_id = generate_session_id(state)?;
    let tool_repo = session_tool_repo(state, &session_id)?;
    let current_dir = state
        .template
        .resolve_workspace(requested_workspace.as_deref())?;
    let mut settings = state.template.session_settings(&env_overrides)?;
    if endpoint.is_none() {
        apply_session_sticky_key(&mut settings.config, &session_id);
    }
    let session_env = state.template.session_env(&settings, &env_overrides);
    let mut runtime = WebSessionRuntime {
        model_endpoint_id: None,
        active_model_endpoint_id: None,
        model_endpoint_ids: Vec::new(),
        reasoning_effort_override: None,
        endpoint_reasoning_efforts: BTreeMap::new(),
        endpoint_reasoning_auto_adjust: BTreeMap::new(),
        endpoint_max_input_tokens: BTreeMap::new(),
        settings,
        env: session_env,
        env_overrides,
        forward_compatible_cache: BTreeMap::new(),
    };
    if let Some(endpoint) = endpoint {
        bind_endpoint_to_runtime(&mut runtime, &session_id, &endpoint)?;
        runtime.model_endpoint_ids.push(endpoint.id);
    }
    let max_llm_input_tokens = runtime.settings.config.max_llm_input_tokens;
    let runtime_profile = WebSessionRuntimeProfile::from_runtime(&runtime);
    let global_roles = current_mem_state(state)?.role_library.roles;
    let work_instruction = build_work_instruction_view(
        state,
        &session_id,
        &current_dir,
        runtime.settings.work_instruction_mode,
        None,
    )?;
    // Get the current default before acquiring the Session lock.
    let mcp_server_ids = default_mcp_server_ids(state)?;
    // Snapshot before publication, even if the session never opens its Skill panel.
    current_session_store(state)?
        .skill_library(&session_id, SkillLocations::from_env())?
        .initialize()?;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let ordinal = sessions
            .values()
            .map(|session| session.ordinal)
            .max()
            .map(|value| value.saturating_add(1))
            .unwrap_or(0);
        let (mcp_config_revision, applied_mcp_config_revision) =
            initial_mcp_revisions(&mcp_server_ids);
        let session_display_name = display_name.clone().unwrap_or_else(|| {
            next_untitled_session_name(sessions.values().map(|s| s.display_name.as_str()))
        });
        sessions.insert(
            session_id.clone(),
            WebSession {
                preview_throttle: response_preview::PreviewThrottleState::default(),
                session_id: session_id.clone(),
                user_system_prompt: String::new(),
                external_access: Default::default(),
                file_generation: Default::default(),
                external_input: external_access::ExternalInputProjection {
                    general_api: state.agent_api.enabled(),
                    feishu: external_access::FeishuListeners {
                        listening: 0,
                        total: 0,
                    },
                },
                accepts_external_input: state.agent_api.enabled(),
                created_at_ms: now_ms_i64(),
                omitted_turn_activity_at_ms: None,
                turns_omitted: false,
                group_id,
                display_name: session_display_name,
                ordinal,
                state: "ready".to_string(),
                current_dir: current_dir.display().to_string(),
                restart_cwd_decision: None,
                debug_dir: state
                    .debug
                    .as_ref()
                    .map(|debug| debug.session_dir(&session_id))
                    .transpose()?
                    .map(|path| path.display().to_string()),
                max_llm_input_tokens,
                tools: tool_repo.list()?,
                mcp_server_ids,
                mcp_selection_customized: false,
                mcp_config_revision,
                applied_mcp_config_revision,
                runtime_profile,
                contexts: Vec::new(),
                workers: Vec::new(),
                active_context_id: String::new(),
                primary_worker_id: String::new(),
                attachments: Vec::new(),
                roles: global_roles,
                consumed_attachment_ids: BTreeSet::new(),
                messages: Vec::new(),
                turns: Vec::new(),
                history_before_cursor: None,
                history_has_more: false,
                resume_notice_pending: false,
                active_turn_id: None,
                cancelling_turn_id: None,
                pending_turn_id: None,
                turn_projection: TurnProjectionCache::default(),
                active_memo: None,
                timers: Vec::new(),
                context_cleared_at_ms: None,
                telemetry_reset_at_ms: None,
                model_telemetry: SessionModelTelemetryState::default(),
                previous_memo_for_notice: None,
                message_queue: SessionMessageQueue::new(MAX_NEXT_TURN_INTENTS),
                pending_completion_message_id: None,
                pending_unconsumed_supplements: Vec::new(),
                reported_session_working_worker_count: None,
                restored_context_prompt_tokens: None,
                work_instruction_allowed: None,
                pending_work_instruction_turn: None,
                work_instruction_selection: None,
                work_instruction,
                runtime,
            },
        );
    }
    drop(name_gate);
    if let Err(error) =
        create_context_with_worker(state, &session_id, current_dir, display_name, None, true)
    {
        discard_unpersisted_session(state, &session_id);
        return Err(error);
    }
    if let Err(error) = persist_web_session(state, &session_id) {
        // The Agent was admitted with its name but never reached the disk:
        // leaving it would hold the name with nothing to restore, so it is
        // taken back out whole (workers first, then the row) and the name
        // is free again.
        discard_unpersisted_session(state, &session_id);
        return Err(error);
    }
    Ok(session_id)
}

/// Remove an Agent that was created in this process but never persisted:
/// its workers are shut down and its row dropped. Nothing else can refer
/// to it yet (no timer, mailbox, tool data or external binding), so this
/// is the whole undo of `create_session_in_group`.
fn discard_unpersisted_session(state: &AppState, session_id: &str) {
    if let Ok(worker_ids) = session_worker_ids(state, session_id) {
        if let Ok(mut manager) = state.manager.lock() {
            for worker_id in worker_ids {
                let _ = manager.shutdown_worker(&worker_id);
            }
        }
    }
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.remove(session_id);
    }
}

fn spawn_background_session_restore(state: AppState) {
    std::thread::spawn(move || finish_session_restore(&state));
}

/// The whole restore pass, synchronously: scan the stored Agents, create the
/// default one when there is none, then end the restoring period. A failed
/// scan is fail closed: the period stays on (every creating command is still
/// refused as restoring) because a partial workspace must not be presented
/// as restored, and the scan is retried by the next start. A failed default
/// after a complete scan is diagnosed and the period still ends: the
/// workspace is simply empty, and the user's own `session_create` reports the
/// real failure instead of every command being refused forever with nothing
/// to wait for.
fn finish_session_restore(state: &AppState) {
    let restored_sessions = match restore_stored_sessions_after_runtime_restart(state) {
        Ok(restored) => restored,
        Err(error) => {
            eprintln!(
                "[timem_web_session_restore_error] reason={}",
                friendly_memory_space_error(
                    error,
                    &state.template.data_dir,
                    &state.template.initial_space
                )
            );
            return;
        }
    };
    if restored_sessions == 0 {
        if let Err(error) = create_session(state, None, None, BTreeMap::new()) {
            eprintln!(
                "[timem_web_session_restore_error] default_session_create_failed reason={error}"
            );
        }
    }
    if restored_sessions > 0 {
        external_access::prepare_recovery(state);
    }
    state
        .session_restore_in_progress
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // With the full membership loaded, a lead that is no longer a member (a
    // Session deleted while the Host was down) is cleared before the Hello
    // snapshot and the first rosters carry it. Publish is skipped: the Hello
    // baseline that follows carries the reconciled list.
    if let Err(error) = reconcile_group_leads(state, None) {
        eprintln!("[timem_web_warning] session_groups_lead_reconcile_failed: {error}");
    }
    let port = state.listen_port.load(std::sync::atomic::Ordering::SeqCst);
    state
        .semantic_delivery
        .broadcast_baseline_with(|event_cursor| WireEvent::Hello {
            snapshot: snapshot_for(state, port),
            event_cursor,
            event_replay_floor: event_cursor,
        });
    let _ = schedule_selected_session_mcp_refreshes(state);
}

fn restore_stored_sessions(state: &AppState) -> Result<usize, String> {
    restore_stored_sessions_with_runtime_restart_marker(state, false)
}

fn restore_stored_sessions_after_runtime_restart(state: &AppState) -> Result<usize, String> {
    restore_stored_sessions_with_runtime_restart_marker(state, true)
}

fn needs_session_id_migration(session_id: &str) -> bool {
    let Some(suffix) = session_id.strip_prefix("session_") else {
        return false;
    };
    let mut parts = suffix.split('_');
    matches!(parts.next(), Some(part) if !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
        && matches!(parts.next(), Some(part) if !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
        && parts.next().is_none()
}

fn read_mailbox_name(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| {
            value
                .get("mailbox_name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
}

/// Stores a migrated body without ever overwriting a different mail that
/// happens to have the same legacy id. Returns the id referenced by the index.
fn store_migrated_mem_mail(state: &AppState, mail: &MemMail) -> Result<String, String> {
    let mut candidate = mail.clone();
    for _ in 0..32 {
        let path = mem_mail_path(state, &candidate.id)?;
        if !path.exists() {
            store_mem_mail_with_budget(state, &candidate, false)?;
            return Ok(candidate.id);
        }
        if let Ok(existing) = load_mem_mail(state, &candidate.id) {
            let same_mail_reversed = existing.id == candidate.id
                && existing.msg == candidate.msg
                && existing.created_at_ms == candidate.created_at_ms
                && existing.from == candidate.to
                && existing.to == candidate.from;
            if existing == candidate || same_mail_reversed {
                // Legacy sender/recipient files described the same letter
                // from opposite sides. They must converge on one global id.
                return Ok(candidate.id);
            }
        }
        candidate.id = crate::mailbox::generate_mail_id(
            &candidate.msg,
            candidate.created_at_ms,
            &candidate.to,
        );
    }
    Err("mem_mail_id_collision_exhausted".to_string())
}

fn migrate_mailbox_file(
    state: &AppState,
    path: &Path,
    mailbox_name: &str,
    peer_names: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut mailbox = match std::fs::read(path) {
        Ok(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|_| "mailbox_state_parse_failed".to_string())?;
            parse_mailbox_value(state, &value)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => MailboxState {
            mailbox_name: mailbox_name.to_string(),
            entries: Vec::new(),
        },
        Err(_) => return Err("mailbox_state_read_failed".to_string()),
    };
    mailbox.mailbox_name = mailbox_name.to_string();
    for entry in &mut mailbox.entries {
        if let Some(peer) = peer_names.get(&entry.peer) {
            entry.peer = peer.clone();
        }
        let mut mail = load_mem_mail(state, &entry.id)?;
        // Remap addresses without deriving direction from this entry. Sender
        // and recipient indexes are two views of one global body, so deriving
        // from/to here would make the final body depend on migration order.
        if let Some(from) = peer_names.get(&mail.from) {
            mail.from = from.clone();
        }
        if let Some(to) = peer_names.get(&mail.to) {
            mail.to = to.clone();
        }
        // The body was collision-checked when its legacy index was converted.
        // Address migration must keep that exact id: sender and recipient
        // entries are two views of one global letter, not two new letters.
        let bytes = serde_json::to_vec_pretty(&mail)
            .map_err(|_| "mem_mail_serialize_failed".to_string())?;
        agent_core::atomic_write_file(&mem_mail_path(state, &entry.id)?, &bytes)
            .map_err(|_| "mem_mail_write_failed".to_string())?;
    }
    save_mailbox_state_at(path, &mailbox)
}

fn migrate_spool_envelopes(
    spool_dir: &Path,
    peer_names: &BTreeMap<String, String>,
) -> Result<(), String> {
    for (path, mut mail) in crate::mailbox::scan_mails(spool_dir) {
        let old_from = mail.from.clone();
        let old_to = mail.to.clone();
        if let Some(to) = peer_names.get(&mail.to) {
            mail.to = to.clone();
        }
        if let Some(from) = peer_names.get(&mail.from) {
            mail.from = from.clone();
        }
        if mail.from != old_from || mail.to != old_to {
            crate::mailbox::rewrite_migrated_envelope(&path, &mail)?;
        }
    }
    Ok(())
}

/// One-time, pre-restore conversion of ids minted by older Web Hosts. The
/// complete old->new address map is built before any mailbox is rewritten so
/// both sides of local conversations converge on the same new names.
/// Mailbox names claimed by stored sessions, read straight from their
/// mailbox.json files: cheap reads that let the startup sweep distinguish
/// orphaned legacy directories from directories the identity migration will
/// rename itself.
fn collect_stored_mailbox_names(store: &SessionStore) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(store.sessions_dir()) else {
        return names;
    };
    for entry in entries.flatten() {
        if let Some(name) = read_mailbox_name(&entry.path().join("mailbox.json")) {
            names.insert(name);
        }
    }
    names
}

fn migrate_legacy_session_ids(
    state: &AppState,
    store: &SessionStore,
    stored_sessions: &mut [StoredSession],
) -> Result<(), String> {
    let mut id_map = BTreeMap::new();
    let mut peer_names = BTreeMap::new();
    let mut reserved = BTreeSet::new();
    for stored in stored_sessions.iter() {
        let old_path = store.metadata_path_for_session(&stored.session_id);
        let old_mailbox = read_mailbox_name(&old_path.with_file_name("mailbox.json"));
        if needs_session_id_migration(&stored.session_id) {
            let new_id = generate_compact_session_id(state, &reserved)?;
            reserved.insert(new_id.clone());
            if let Some(old_mailbox) = old_mailbox {
                peer_names.insert(old_mailbox, format!("id_{new_id}"));
            }
            id_map.insert(stored.session_id.clone(), new_id);
        } else if is_compact_session_id(&stored.session_id) {
            let new_name = format!("id_{}", stored.session_id);
            if let Some(old_mailbox) = old_mailbox {
                if old_mailbox != new_name {
                    peer_names.insert(old_mailbox, new_name);
                }
            }
        }
    }
    let mailbox_needs_conversion = |stored: &StoredSession| {
        let path = store
            .metadata_path_for_session(&stored.session_id)
            .with_file_name("mailbox.json");
        let Ok(bytes) = std::fs::read(path) else {
            return is_compact_session_id(&stored.session_id);
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        value.get("entries").is_none()
            || (is_compact_session_id(&stored.session_id)
                && value
                    .get("mailbox_name")
                    .and_then(serde_json::Value::as_str)
                    != Some(format!("id_{}", stored.session_id).as_str()))
    };
    if id_map.is_empty()
        && peer_names.is_empty()
        && !stored_sessions.iter().any(mailbox_needs_conversion)
    {
        return Ok(());
    }

    // Convert every legacy index before rewriting any address. This preserves
    // the original sender/recipient view of shared mail; otherwise whichever
    // session happened to migrate first could make the other side look like a
    // different letter and trigger an unnecessary id redraw.
    for stored in stored_sessions.iter() {
        let path = store
            .metadata_path_for_session(&stored.session_id)
            .with_file_name("mailbox.json");
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| "mailbox_state_parse_failed".to_string())?;
        if value.get("entries").is_some() {
            continue;
        }
        let mailbox = parse_mailbox_value(state, &value)?;
        save_mailbox_state_at(&path, &mailbox)?;
    }

    // Phase 1: move every legacy session and publish its new metadata. Old
    // directories are renamed, not deleted, and a failed metadata write is
    // rolled back before restoration starts.
    for stored in stored_sessions.iter_mut() {
        let Some(new_id) = id_map.get(&stored.session_id).cloned() else {
            continue;
        };
        let old_id = stored.session_id.clone();
        let old_dir = store
            .metadata_path_for_session(&old_id)
            .parent()
            .ok_or_else(|| "session_data_path_invalid".to_string())?
            .to_path_buf();
        let new_dir = store
            .metadata_path_for_session(&new_id)
            .parent()
            .ok_or_else(|| "session_data_path_invalid".to_string())?
            .to_path_buf();
        std::fs::rename(&old_dir, &new_dir).map_err(|error| {
            format!("legacy_session_directory_migration_failed:{old_id}:{error}")
        })?;
        let mut migrated = stored.clone();
        migrated.session_id = new_id.clone();
        migrated.raw_chat_history_path = store
            .history_path_for_session(&new_id)
            .display()
            .to_string();
        if let Err(error) = store.upsert_session(&migrated) {
            let _ = std::fs::rename(&new_dir, &old_dir);
            return Err(error);
        }
        *stored = migrated;
    }

    // Phase 2: only now rewrite indexes/bodies, after all local peers exist at
    // their final ids. Compact-id sessions with an older mailbox are included.
    for stored in stored_sessions.iter() {
        let path = store
            .metadata_path_for_session(&stored.session_id)
            .with_file_name("mailbox.json");
        let compact = is_compact_session_id(&stored.session_id);
        if !compact && !path.is_file() {
            continue;
        }
        let new_name = if compact {
            format!("id_{}", stored.session_id)
        } else {
            read_mailbox_name(&path).ok_or_else(|| "mailbox_name_missing".to_string())?
        };
        migrate_mailbox_file(state, &path, &new_name, &peer_names)?;
    }

    // Preserve pending hand-offs while renaming their mailbox dirs. New names
    // were collision-checked before any directory move.
    let spool_root = crate::mailbox::mailbox_spool_root();
    for (old_name, new_name) in &peer_names {
        if old_name == new_name {
            continue;
        }
        let old_dir = crate::mailbox::mailbox_spool_dir(&spool_root, old_name);
        let new_dir = crate::mailbox::mailbox_spool_dir(&spool_root, new_name);
        if old_dir.is_dir() {
            if new_dir.exists() {
                return Err("legacy_mailbox_spool_target_exists".to_string());
            }
            std::fs::rename(&old_dir, &new_dir)
                .map_err(|_| "legacy_mailbox_spool_migration_failed".to_string())?;
        }
    }
    for stored in stored_sessions.iter() {
        let mailbox_path = store
            .metadata_path_for_session(&stored.session_id)
            .with_file_name("mailbox.json");
        let Some(name) = read_mailbox_name(&mailbox_path) else {
            continue;
        };
        std::fs::create_dir_all(crate::mailbox::mailbox_spool_dir(&spool_root, &name))
            .map_err(|_| "mailbox_spool_create_failed".to_string())?;
        migrate_spool_envelopes(
            &crate::mailbox::mailbox_spool_dir(&spool_root, &name),
            &peer_names,
        )?;
    }
    Ok(())
}

fn restore_stored_sessions_with_runtime_restart_marker(
    state: &AppState,
    record_runtime_restart: bool,
) -> Result<usize, String> {
    let store = current_session_store(state)?;
    let mut stored_sessions = list_stored_sessions_resilient(&store)?;
    migrate_legacy_session_ids(state, &store, &mut stored_sessions)?;
    // One-time spool sweep, strictly after identity migration: a legacy
    // session's acquired address (mb-{compact}) looks identical to a compact
    // session's pre-migration directory, and only the identity pass knows
    // which session claims it. Running the sweep first would strand that
    // session's envelopes in a renamed orphan directory.
    crate::mailbox::migrate_prefixed_mailbox_dirs(&crate::mailbox::mailbox_spool_root());
    // Restore newest sessions first: the user's most relevant page comes back
    // fastest while older sessions continue restoring in the background.
    // The worker queue pops from the end, so sort ascending to pop newest.
    stored_sessions.sort_by(|left, right| {
        left.updated_at_ms
            .cmp(&right.updated_at_ms)
            .then_with(|| left.session_id.cmp(&right.session_id))
    });
    // Restore and publish the single newest session before starting the
    // worker pool. Queue pop order alone cannot guarantee publication order:
    // an older session may finish its disk reads first on another thread.
    // This serial first item makes newest-first visibility deterministic while
    // preserving bounded parallel restore for the remaining sessions.
    disambiguate_stored_agent_names(&mut stored_sessions);
    let newest = stored_sessions.pop();
    let restored = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    if let Some(stored) = newest {
        let session_id = stored.session_id.clone();
        match restore_stored_session(state, stored, record_runtime_restart) {
            Ok(()) => {
                restored.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                publish_restored_session(state, &session_id, true);
            }
            Err(error) => eprintln!(
                "[timem_web_session_restore_error] session_id={session_id:?} reason={error}"
            ),
        }
    }

    // Restore the remaining sessions through a small worker pool (bounded
    // instead of one thread per session, so huge workspaces do not spawn
    // unbounded threads). Each session's history is an independent disk read
    // and shared state is already guarded by mutexes.
    let worker_count = stored_sessions.len().min(SESSION_RESTORE_WORKERS);
    let queue = std::sync::Arc::new((
        std::sync::Mutex::new(stored_sessions),
        std::sync::Condvar::new(),
    ));
    let mut handles = Vec::new();
    for _ in 0..worker_count {
        let state = state.clone();
        let queue = queue.clone();
        let restored = restored.clone();
        handles.push(std::thread::spawn(move || loop {
            let stored = { queue.0.lock().map(|mut q| q.pop()).ok().flatten() };
            let Some(stored) = stored else { return };
            let session_id = stored.session_id.clone();
            match restore_stored_session(&state, stored, record_runtime_restart) {
                Ok(()) => {
                    let first = restored.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                    // Progressive visibility: publish each restored session
                    // immediately so connected clients see the list fill up
                    // (newest first) instead of waiting for the whole
                    // background restore to finish.
                    publish_restored_session(&state, &session_id, first);
                }
                Err(error) => eprintln!(
                    "[timem_web_session_restore_error] session_id={session_id:?} reason={error}"
                ),
            }
        }));
    }
    for handle in handles {
        let _ = handle.join();
    }
    Ok(restored.load(std::sync::atomic::Ordering::SeqCst))
}

fn publish_restored_session(state: &AppState, session_id: &str, first: bool) {
    let session = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(session_id).cloned());
    if let Some(mut session) = session {
        // A final Hello will follow. Keep the landing page readable, but do
        // not broadcast every background timeline twice or bypass diff caps.
        project_session_history(&mut session, !first);
        publish_semantic(
            state,
            WireEvent::SessionCreated {
                session: Box::new(session),
            },
        );
    }
}

fn list_stored_sessions_resilient(store: &SessionStore) -> Result<Vec<StoredSession>, String> {
    let recovery = store.list_sessions_resilient().map_err(|error| {
        format!(
            "Session restore metadata could not be loaded or repaired ({error}). Timem cannot safely update it. Fix permissions or free disk space, inspect {}, and restart.",
            store.sessions_dir().display()
        )
    })?;
    if recovery.repaired() {
        let backups = recovery
            .backup_paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(",");
        eprintln!(
            "[timem_web_warning] session_restore_metadata_corruption_repaired invalid_records={} backups={backups}",
            recovery.invalid_records
        );
    }
    Ok(recovery.sessions)
}

fn quarantine_and_replace_corrupt_state(
    path: &Path,
    replacement: &[u8],
    backup_label: &str,
) -> Result<PathBuf, String> {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let backup = path_with_appended_suffix(path, &format!(".{backup_label}-{suffix}"));
    std::fs::rename(path, &backup)
        .map_err(|error| format!("recoverable_state_quarantine_failed:{error}"))?;
    if let Err(error) = sync_state_parent_directory(path) {
        let _ = std::fs::rename(&backup, path);
        return Err(error);
    }
    let temporary = path_with_appended_suffix(
        path,
        &format!(".recovery-{}-{suffix}.tmp", std::process::id()),
    );
    if let Err(error) =
        write_new_private_synced_file(&temporary, replacement, "recoverable_state_replacement")
    {
        let _ = std::fs::rename(&backup, path);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        let _ = std::fs::rename(&backup, path);
        return Err(format!("recoverable_state_replace_failed:{error}"));
    }
    sync_state_parent_directory(path)?;
    Ok(backup)
}

fn backup_and_replace_corrupt_state(
    path: &Path,
    replacement: &[u8],
    backup_label: &str,
) -> Result<PathBuf, String> {
    let raw =
        std::fs::read(path).map_err(|error| format!("recoverable_state_read_failed:{error}"))?;
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let backup = path_with_appended_suffix(path, &format!(".{backup_label}-{suffix}"));
    write_new_private_synced_file(&backup, &raw, "recoverable_state_backup")?;

    let temporary = path_with_appended_suffix(
        path,
        &format!(".recovery-{}-{suffix}.tmp", std::process::id()),
    );
    write_new_private_synced_file(&temporary, replacement, "recoverable_state_replacement")?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("recoverable_state_replace_failed:{error}"));
    }
    sync_state_parent_directory(path)?;
    Ok(backup)
}

fn path_with_appended_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn write_new_private_synced_file(path: &Path, body: &[u8], label: &str) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("{label}_open_failed:{error}"))?;
    file.write_all(body)
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("{label}_write_failed:{error}"))
}

fn sync_state_parent_directory(_path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    if let Some(parent) = _path.parent() {
        std::fs::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("recoverable_state_dir_sync_failed:{error}"))?;
    }
    Ok(())
}

fn serialize_path_for_user_display<S>(path: &str, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(&windows_verbatim_path_for_user_display(path))
}

/// User-facing display form of a path: hides Windows verbatim prefixes
/// while keeping the rendered text canonicalizable back to the same path.
#[cfg(all(windows, test))]
pub(crate) fn path_for_user_display(path: &std::path::Path) -> String {
    windows_verbatim_path_for_user_display(&path.to_string_lossy())
}

/// Converts canonical Windows drive and UNC paths out of the Win32 verbatim
/// namespace for presentation. Other namespace paths remain untouched because
/// removing their prefix could change their meaning.
fn windows_verbatim_path_for_user_display(path: &str) -> String {
    if let Some(unc_path) = path.strip_prefix(r"\\?\UNC\") {
        if !unc_path.is_empty() {
            return format!(r"\\{}", unc_path);
        }
    }

    if let Some(drive_path) = path.strip_prefix(r"\\?\") {
        let bytes = drive_path.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/')
        {
            return drive_path.to_string();
        }
    }

    path.to_string()
}

fn ensure_restart_cwd_resolved(state: &AppState, session_id: &str) -> Result<(), String> {
    let pending = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .restart_cwd_decision
        .is_some();
    if pending {
        Err("session_restart_cwd_decision_required".to_string())
    } else {
        Ok(())
    }
}

fn resolve_restart_cwd_decision(
    state: &AppState,
    session_id: &str,
    decision: &str,
) -> Result<(), String> {
    let pending = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .restart_cwd_decision
        .clone()
        .ok_or_else(|| "session_restart_cwd_decision_not_pending".to_string())?;

    match decision {
        "keep_session" => {
            if !pending.session_cwd_available {
                return Err("session_restart_cwd_unavailable".to_string());
            }
            state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?
                .restart_cwd_decision = None;
            Ok(())
        }
        "use_runtime" => {
            let worker_ids = {
                let sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                let session = sessions
                    .get(session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                if current_turn_id(session).is_some()
                    || session.pending_turn_id.is_some()
                    || session
                        .workers
                        .iter()
                        .any(|worker| worker.state == "working")
                {
                    return Err("session_restart_cwd_change_requires_idle_session".to_string());
                }
                session
                    .workers
                    .iter()
                    .map(|worker| worker.worker_id.clone())
                    .collect::<Vec<_>>()
            };
            let runtime_cwd = pending.runtime_cwd_path.clone();
            let manager = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned".to_string())?;
            for worker_id in &worker_ids {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())?
                    .change_cwd(runtime_cwd.clone())?;
            }
            drop(manager);
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            let runtime_cwd = pending.runtime_cwd_path.display().to_string();
            for context in &mut session.contexts {
                context.current_dir = runtime_cwd.clone();
            }
            session.current_dir = runtime_cwd;
            session.restart_cwd_decision = None;
            drop(sessions);
            persist_web_session(state, session_id)
        }
        _ => Err("session_restart_cwd_decision_invalid".to_string()),
    }
}

/// Converts Host-accepted queued input into non-executable interrupted history.
///
/// Runtime restart and confirmed MEM switch are execution-ownership boundaries:
/// no command, dispatch grant, or queue item may cross them. Keeping the user
/// entry visible is presentation/history preservation only; it must never be
/// interpreted as permission to recreate or resume a Core Turn.
fn interrupted_turn_from_queued_message(
    item: &timem_session::message_queue::MessageQueueItem<WebNextTurnPayload>,
    interrupted_at_ms: u128,
) -> (WebChatMessage, WebTurn) {
    let payload = &item.payload;
    (
        WebChatMessage {
            id: history_message_id(
                &payload.turn_id,
                payload.created_at_ms as i64,
                "user",
                Some(QUEUED_INTERRUPTED_HISTORY_KIND),
                &payload.text,
            ),
            role: "user".to_string(),
            text: payload.text.clone(),
            created_at_ms: payload.created_at_ms,
            kind: Some(QUEUED_INTERRUPTED_HISTORY_KIND.to_string()),
            completion: None,
        },
        WebTurn {
            preview: None,
            turn_id: payload.turn_id.clone(),
            state: "interrupted".to_string(),
            created_at_ms: payload.created_at_ms,
            interrupted_at_ms: Some(interrupted_at_ms),
            user_entries: vec![WebTurnUserEntry {
                kind: QUEUED_INTERRUPTED_HISTORY_KIND.to_string(),
                text: payload.text.clone(),
                attachments: payload.attachments.clone(),
                created_at_ms: payload.created_at_ms,
                timeline_seq: Some(0),
                command_id: Some(item.command_id.clone()),
                delivery_state: Some(ChatCommandDeliveryState::Recorded),
                worker_roles: payload.worker_roles.clone(),
                mail_card: None,
            }],
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            work_diagrams: WorkDiagrams::default(),
            file_change_state: TurnFileChangeAccumulator::default(),
        },
    )
}

fn append_interrupted_queued_message_history(
    state: &AppState,
    session_id: &str,
    item: &timem_session::message_queue::MessageQueueItem<WebNextTurnPayload>,
) -> Result<(), String> {
    let payload = &item.payload;
    append_chat_history_message(
        state,
        session_id,
        &payload.turn_id,
        "user",
        Some(QUEUED_INTERRUPTED_HISTORY_KIND),
        Some(&item.command_id),
        payload.created_at_ms as i64,
        payload.text.clone(),
    )?;
    append_worker_roles_history(
        state,
        session_id,
        &payload.turn_id,
        payload.created_at_ms as i64,
        &payload.worker_roles,
    )
}

fn restore_stored_session(
    state: &AppState,
    mut stored: StoredSession,
    record_runtime_restart: bool,
) -> Result<(), String> {
    if let Err(error) = agent_core::validate_user_system_prompt(&stored.user_system_prompt) {
        eprintln!("[timem_web_warning] invalid_stored_session_system_prompt: {error}");
        stored.user_system_prompt.clear();
    }
    let stored_current_dir = PathBuf::from(&stored.current_dir);
    let stored_workspace_available = stored_current_dir.is_dir();
    let current_dir = if stored_workspace_available {
        stored_current_dir.clone()
    } else {
        let runtime_current_dir = state.template.current_dir.clone();
        if !runtime_current_dir.is_dir() {
            return Err("stored_session_and_runtime_workspace_not_found".to_string());
        }
        runtime_current_dir
    };
    if record_runtime_restart {
        append_runtime_restart_history_marker(state, &stored.session_id)?;
    }
    // Migrate legacy followers once before exposing them. A broken Skill file must
    // not prevent access to session history or grant fallback permissions.
    if let Err(error) = current_session_store(state)?
        .skill_library(&stored.session_id, SkillLocations::from_env())?
        .initialize()
    {
        eprintln!(
            "[timem_skill_restore_failed] session_id={:?} reason={error}",
            stored.session_id
        );
    }
    let explicit_overrides = stored.env_overrides.clone().unwrap_or_default();
    let stored_env = if stored.env.is_empty() {
        explicit_overrides.clone()
    } else {
        stored.env.clone()
    };
    let forward_compatible_cache =
        forward_compatible_session_cache(&stored_env, &explicit_overrides);
    let cached_env = sanitize_restored_session_env(stored_env, &explicit_overrides);
    let mut settings = state.template.restored_session_settings(&cached_env)?;
    apply_session_sticky_key(&mut settings.config, &stored.session_id);
    let session_env = state.template.session_env(&settings, &cached_env);
    let runtime = WebSessionRuntime {
        model_endpoint_id: stored.model_endpoint_id.clone(),
        active_model_endpoint_id: stored.model_endpoint_id.clone(),
        model_endpoint_ids: stored.model_endpoint_ids.clone(),
        reasoning_effort_override: stored.reasoning_effort_override.clone(),
        endpoint_reasoning_efforts: stored.endpoint_reasoning_efforts.clone(),
        endpoint_reasoning_auto_adjust: stored.endpoint_reasoning_auto_adjust.clone(),
        endpoint_max_input_tokens: stored.endpoint_max_input_tokens.clone(),
        settings,
        env: session_env,
        env_overrides: stored.env_overrides.clone().unwrap_or_default(),
        forward_compatible_cache,
    };
    let max_llm_input_tokens = runtime.settings.config.max_llm_input_tokens;
    let runtime_profile = WebSessionRuntimeProfile::from_runtime(&runtime);
    let tool_repo = session_tool_repo(state, &stored.session_id)?;
    let legacy_roles_path = roles_path_for_history(
        &current_session_store(state)?.history_path_for_session(&stored.session_id),
    )?;
    let legacy_roles = match load_roles(&legacy_roles_path) {
        Ok(roles) => roles,
        Err(error) => {
            eprintln!(
                "[timem_web_warning] worker_roles_restore_failed session_id={:?} reason={error}",
                stored.session_id
            );
            Vec::new()
        }
    };
    let roles = {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let mut changed = false;
        for mut role in legacy_roles {
            if mem
                .role_library
                .roles
                .iter()
                .any(|existing| existing.name.eq_ignore_ascii_case(&role.name))
            {
                continue;
            }
            if mem.role_library.roles.len() >= MAX_WORKER_ROLES {
                break;
            }
            if mem
                .role_library
                .roles
                .iter()
                .any(|existing| existing.id == role.id)
            {
                role.id = unique_web_id("role");
            }
            mem.role_library.roles.push(role);
            changed = true;
        }
        if changed {
            save_role_library(
                &role_library_path(&mem.layout.memory_dir()),
                &mem.role_library,
            )?;
        }
        mem.role_library.roles.clone()
    };
    let history_page = current_session_store(state)?.read_history_page(
        &stored.session_id,
        None,
        SESSION_HISTORY_PAGE_LIMIT,
    )?;
    let history_records = history_page.records;
    let telemetry_reset_at_ms = stored
        .telemetry_reset_at_ms
        .and_then(|value| u128::try_from(value).ok());
    let model_telemetry = match restore_session_model_telemetry(
        &current_session_store(state)?,
        &stored.session_id,
        telemetry_reset_at_ms,
    ) {
        Ok(telemetry) => telemetry,
        Err(error) => {
            state.runtime_log.record(
                "session_model_telemetry_restore_failed",
                json!({
                    "session_id": stored.session_id,
                    "reason": error,
                }),
            );
            eprintln!(
                "[timem_web_warning] session_model_telemetry_restore_failed session_id={:?} reason={error}",
                stored.session_id
            );
            SessionModelTelemetryState::default()
        }
    };
    let messages = restored_messages_from_history_records(&history_records);
    let mut turns = restored_turns_from_history_records(history_records);
    mark_restored_interrupted_turn(
        &mut turns,
        stored.state,
        stored.last_turn_id.as_deref(),
        stored.updated_at_ms.max(0) as u128,
    );
    let tools = tool_repo.list()?;
    let debug_dir = state
        .debug
        .as_ref()
        .map(|debug| debug.session_dir(&stored.session_id))
        .transpose()?
        .map(|path| path.display().to_string());
    // The default can change while a follower is offline. Its stored list is
    // only the last effective selection, not an independent choice.
    let mcp_server_ids = if stored.mcp_selection_customized {
        stored.mcp_server_ids.clone()
    } else {
        default_mcp_server_ids(state)?
    };
    let (mcp_config_revision, applied_mcp_config_revision) = initial_mcp_revisions(&mcp_server_ids);
    let restored_message_queue = load_message_queue_resilient(state, &stored.session_id);
    // A real process restart keeps the queued, never-dispatched user input in
    // the message queue instead of flushing it into chat history: the user
    // decides after the restart whether to send it. `load_message_queue`
    // already clears the live dispatch reservation and the continuation
    // grant, so nothing dispatches automatically across the restart; only an
    // explicit user send (send-now) or a fresh natural completion grant can.
    // Turns already dispatched when the restart hit remain marked
    // interrupted by the restored history itself.
    let message_queue = restored_message_queue;
    // Timers are Host authority persisted beside the session; restore them
    // into the projection so the scheduler resumes firing after restart.
    let timers = load_session_timers(state, &stored.session_id);
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        for session in sessions.values_mut() {
            session.roles = roles.clone();
        }
        let ordinal = stored.ordinal;
        let work_instruction = build_work_instruction_view(
            state,
            &stored.session_id,
            &current_dir,
            runtime.settings.work_instruction_mode,
            stored
                .work_instruction_selected_files
                .as_ref()
                .map(|files| files.iter().cloned().collect::<BTreeSet<String>>())
                .as_ref(),
        )?;
        sessions.insert(
            stored.session_id.clone(),
            WebSession {
                preview_throttle: response_preview::PreviewThrottleState::default(),
                session_id: stored.session_id.clone(),
                user_system_prompt: stored.user_system_prompt.clone(),
                external_access: stored.external_access.clone(),
                file_generation: Default::default(),
                // Cold restore: nothing has a listener until the user
                // reconnects, and the saved bindings count as `total`.
                external_input: external_access::ExternalInputProjection {
                    general_api: external_access::general_enabled(
                        &stored.external_access,
                        state.agent_api.enabled(),
                    ),
                    feishu: external_access::FeishuListeners {
                        listening: 0,
                        total: u32::try_from(stored.external_access.feishu_bindings().len())
                            .unwrap_or(u32::MAX),
                    },
                },
                accepts_external_input: external_access::general_enabled(
                    &stored.external_access,
                    state.agent_api.enabled(),
                ),
                created_at_ms: stored.created_at_ms,
                omitted_turn_activity_at_ms: None,
                turns_omitted: false,
                group_id: stored.group_id.clone(),
                display_name: stored.display_name.clone(),
                ordinal,
                state: match stored.state {
                    StoredSessionState::Error => "error",
                    StoredSessionState::Interrupted => "interrupted",
                    StoredSessionState::Ready => "ready",
                }
                .to_string(),
                current_dir: current_dir.display().to_string(),
                // Restored sessions keep their stored working directory by
                // default: no user-facing cwd gate, and no switch to the
                // runtime directory. When the stored directory no longer
                // exists, keeping it is impossible, so the restored session
                // silently uses the runtime directory that `current_dir`
                // already fell back to above.
                restart_cwd_decision: None,
                debug_dir,
                max_llm_input_tokens,
                tools,
                mcp_server_ids,
                mcp_selection_customized: stored.mcp_selection_customized,
                mcp_config_revision,
                applied_mcp_config_revision,
                runtime_profile,
                contexts: Vec::new(),
                workers: Vec::new(),
                active_context_id: String::new(),
                primary_worker_id: String::new(),
                attachments: Vec::new(),
                roles,
                consumed_attachment_ids: BTreeSet::new(),
                messages,
                turns,
                history_before_cursor: history_page.before_cursor,
                history_has_more: history_page.has_more,
                resume_notice_pending: true,
                active_turn_id: None,
                cancelling_turn_id: None,
                pending_turn_id: None,
                turn_projection: TurnProjectionCache::default(),
                active_memo: None,
                timers,
                context_cleared_at_ms: None,
                telemetry_reset_at_ms,
                model_telemetry,
                previous_memo_for_notice: None,
                message_queue,
                pending_completion_message_id: None,
                pending_unconsumed_supplements: Vec::new(),
                reported_session_working_worker_count: None,
                restored_context_prompt_tokens: None,
                work_instruction_allowed: None,
                pending_work_instruction_turn: None,
                work_instruction_selection: stored
                    .work_instruction_selected_files
                    .as_ref()
                    .map(|files| files.iter().cloned().collect()),
                work_instruction,
                runtime,
            },
        );
    }
    if let Err(error) = persist_message_queue(state, &stored.session_id) {
        eprintln!(
            "[timem_web_warning] message_queue_restore_persist_failed session_id={:?} reason={error}",
            stored.session_id
        );
    }
    create_context_with_worker(
        state,
        &stored.session_id,
        current_dir.clone(),
        Some(stored.display_name.clone()),
        None,
        true,
    )?;
    // A snapshot handoff is best-effort: unreadable/oversized/corrupt data
    // must degrade to a history-only restore instead of blocking the session
    // from being usable at all. Snapshot consumption semantics stay inside
    // restore_prompt_context_snapshot (fail-closed deletion before import).
    if let Err(error) = restore_prompt_context_snapshot(state, &stored.session_id) {
        state.runtime_log.record(
            "session_restore_context_snapshot_failed",
            json!({
                "session_id": stored.session_id,
                "reason": error,
                "action": "history_only_restore",
            }),
        );
        eprintln!(
            "[timem_web_warning] prompt_context_restore_degraded session_id={:?} reason={error}",
            stored.session_id
        );
    }
    persist_restored_session_runtime_cache(state, &stored)?;
    // The snapshot import may have overwritten Core timers with the older
    // snapshot projection; re-project the timers.json authority so Core sees
    // the full live set (user + model timers) for confirmations and the tool.
    {
        let specs: Vec<TimerSpec> = state
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .get(&stored.session_id)
                    .map(|session| {
                        session
                            .timers
                            .iter()
                            .map(|timer| timer.spec.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        if let Ok(handle) = session_worker_handle(state, &stored.session_id, None) {
            let _ = handle.sync_timers(specs);
        }
    }
    // A missing preset stays explicitly bound and fails closed at submission.
    // Do not discard restored history just because an endpoint was deleted.
    let endpoint_id = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .get(&stored.session_id)
            .ok_or("session_not_found")?
            .runtime
            .model_endpoint_id
            .clone()
    };
    if endpoint_id
        .as_deref()
        .map(|id| model_endpoint_config_if_exists(state, id))
        .transpose()?
        .flatten()
        .is_some()
        || endpoint_id.is_none()
    {
        refresh_bound_model_endpoint(state, &stored.session_id)?;
    }

    if !stored_workspace_available {
        state.runtime_log.record(
            "session_restore_workspace_fallback",
            json!({
                "session_id": stored.session_id,
                "reason": "stored_session_workspace_not_found",
                "action": "awaiting_user_switch",
                "previous_workspace": stored_current_dir,
                "runtime_workspace": current_dir,
                "history_preserved": true,
            }),
        );
    }
    Ok(())
}

const QUEUED_INTERRUPTED_HISTORY_KIND: &str = "queued_interrupted";
const RUNTIME_RESTART_HISTORY_KIND: &str = "runtime_restart";
const RUNTIME_RESTART_HISTORY_CONTENT: &str = "Timem Web 已重新启动，以下内容来自新的运行实例";

fn append_history_record(
    state: &AppState,
    session_id: &str,
    record: &ChatHistoryRecord,
) -> Result<(), String> {
    // History appends are the hot path. They never trigger repository/MEM-wide
    // scans; retention and capacity work runs only from explicit Settings
    // commands.
    current_session_store(state)?.append_history_record(session_id, record)
}

fn append_runtime_restart_history_marker(state: &AppState, session_id: &str) -> Result<(), String> {
    let created_at_ms = now_ms_i64();
    append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Message {
            role: ChatHistoryRole::System,
            turn_id: format!("runtime_restart_{created_at_ms}"),
            created_at_ms,
            kind: Some(RUNTIME_RESTART_HISTORY_KIND.to_string()),
            command_id: None,
            delivery_state: None,
            mail_card: None,
            content: RUNTIME_RESTART_HISTORY_CONTENT.to_string(),
        },
    )
}

fn mark_restored_interrupted_turn(
    turns: &mut [WebTurn],
    state: StoredSessionState,
    _last_turn_id: Option<&str>,
    interrupted_at_ms: u128,
) {
    if state != StoredSessionState::Interrupted {
        return;
    }
    // Session interruption is an execution-domain boundary, not a pointer to
    // one privileged Turn. Every non-terminal Turn belonged to the stopped
    // Runtime/MEM and must remain history-only after restore. `last_turn_id` is
    // retained in storage for indexing/compatibility, never as resume authority.
    for turn in turns {
        if turn.final_answer.is_none() && turn.completion.is_none() {
            turn.state = "interrupted".to_string();
            turn.interrupted_at_ms.get_or_insert(interrupted_at_ms);
        }
    }
}

fn persist_restored_session_runtime_cache(
    state: &AppState,
    stored: &StoredSession,
) -> Result<(), String> {
    let (profile, env, env_overrides) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(&stored.session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        (
            StoredSessionProfile {
                model: session.runtime.settings.config.model.clone(),
                api_protocol: session
                    .runtime
                    .settings
                    .config
                    .api_protocol
                    .label()
                    .to_string(),
                response_protocol: session
                    .runtime
                    .settings
                    .config
                    .response_protocol
                    .name()
                    .to_string(),
            },
            session_cached_env_values_with_forward_compatible_cache(&session.runtime),
            session
                .runtime
                .env_overrides
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "TIMEM_API_KEY"
                            | "TIMEM_HTTP_HEADERS"
                            | "TIMEM_REQUEST_FIELDS"
                            | "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"
                            | "TIMEM_PRIVATE_CA_PEM"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    };
    let mut migrated = stored.clone();
    migrated.profile = profile;
    migrated.env = env;
    migrated.env_overrides = Some(env_overrides);
    current_session_store(state)?.upsert_session(&migrated)
}

fn restored_messages_from_history_records(records: &[ChatHistoryRecord]) -> Vec<WebChatMessage> {
    let mut seen_ids = BTreeSet::new();
    records
        .iter()
        .filter(|record| matches!(record, ChatHistoryRecord::Message { .. }))
        .cloned()
        .filter_map(web_message_from_history_record)
        // Identical duplicated records must collapse to one message: client
        // message repositories treat duplicate ids as a fatal error.
        .filter(|message| seen_ids.insert(message.id.clone()))
        .collect()
}

/// Restored history events only feed the compact turn preview UI; the full
/// action result text stays in the raw chat history on disk and reloads via
/// the turn_history_page command when the user expands details. Keep oversized
/// strings out of the initial snapshot so a large session does not turn the
/// hello frame into megabytes on slow remote links.
const RESTORED_EVENT_TEXT_LIMIT_BYTES: usize = 256;
const RESTORED_EVENT_DEPTH_LIMIT: usize = 12;

fn truncate_restored_event_value(mut value: Value, depth: usize) -> Value {
    // A reviewed SVG is answer content, not an action preview. Preserve only
    // its bounded, revalidated source, not arbitrary extra history fields.
    if depth == 0 && value["topic"]["name"] == diagram::RESULT {
        let confirmed = diagram::confirmed_source(&value["payload"]).is_some();
        // Keep the topic envelope even for declined or invalid drafts. A null
        // event would violate the wire contract for every snapshot consumer.
        let diagram = value
            .get_mut("payload")
            .and_then(Value::as_object_mut)
            .and_then(|inner| inner.remove("diagram"));
        let mut projection = truncate_restored_event_value(value, 1);
        if confirmed {
            if let Some(mut diagram) = diagram {
                projection["payload"]["diagram"] = json!({
                    "width":diagram["width"], "height":diagram["height"], "source":diagram["source"].take()
                });
            }
        }
        return projection;
    }
    match value {
        Value::String(text) => {
            if text.len() <= RESTORED_EVENT_TEXT_LIMIT_BYTES {
                Value::String(text)
            } else {
                // Cut on a char boundary at or before the byte limit.
                let cut = text
                    .char_indices()
                    .map(|(idx, _)| idx)
                    .take_while(|idx| *idx <= RESTORED_EVENT_TEXT_LIMIT_BYTES)
                    .last()
                    .unwrap_or(0);
                let mut prefix = String::from(&text[..cut]);
                prefix.push_str("…[truncated]");
                Value::String(prefix)
            }
        }
        Value::Array(items) => {
            if depth >= RESTORED_EVENT_DEPTH_LIMIT {
                return Value::Array(Vec::new());
            }
            Value::Array(
                items
                    .into_iter()
                    .map(|item| truncate_restored_event_value(item, depth + 1))
                    .collect(),
            )
        }
        Value::Object(map) => {
            if depth >= RESTORED_EVENT_DEPTH_LIMIT {
                return Value::Object(serde_json::Map::new());
            }
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                out.insert(key, truncate_restored_event_value(item, depth + 1));
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// Collapsed Thought/Action history items only need the skeleton of an
/// action (name, status, ids, and a short command preview). Full command
/// and result text stays on disk and loads via turn_history_page when the user
/// expands details, so drop everything else from restored core.action
/// events before they enter the initial snapshot.
fn slim_restored_action_event(payload: Value, raw_payload: &Value) -> Value {
    let topic = match payload.get("topic") {
        Some(topic) => topic.clone(),
        None => return payload,
    };
    if topic.get("name").and_then(Value::as_str) != Some("core.action") {
        return payload;
    }
    let attributes = topic.get("attributes").cloned().unwrap_or(Value::Null);
    let pick = |map: &Value, keys: &[&str]| -> serde_json::Map<String, Value> {
        let mut out = serde_json::Map::new();
        if let Some(map) = map.as_object() {
            for key in keys {
                if let Some(value) = map.get(*key) {
                    out.insert(key.to_string(), value.clone());
                }
            }
        }
        out
    };
    let mut slim_attributes = pick(
        &attributes,
        &["name", "action", "action_id", "event", "active"],
    );
    // keep a short command preview for the collapsed chip
    for src in [
        attributes.as_object(),
        payload.get("payload").and_then(|v| v.as_object()),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(cmd) = src
            .get("command")
            .or_else(|| src.get("cmd"))
            .and_then(Value::as_str)
        {
            slim_attributes.insert(
                "command".to_string(),
                Value::String(cmd.chars().take(120).collect()),
            );
            break;
        }
    }
    let mut inner = pick(
        payload.get("payload").unwrap_or(&Value::Null),
        &[
            "action",
            "action_id",
            "event",
            "status",
            "elapsed_ms",
            "pid",
        ],
    );
    if let Some(command) = slim_attributes.get("command") {
        inner.insert("command".to_string(), command.clone());
    }
    // A directory change and a read-only inspection have the same action
    // name. Preserve just the bounded, structured discriminator and target
    // so the preview can distinguish them without fetching raw tool history.
    // Never truncate an input into a different operation or copy extra keys.
    if inner.get("action").and_then(Value::as_str) == Some("self_tool") {
        let input = &payload["payload"]["input"];
        if input.as_object().is_some_and(|fields| {
            fields.iter().all(|(key, value)| {
                matches!(key.as_str(), "type" | "new_path") && value.is_string()
            })
        }) && input == &raw_payload["payload"]["input"]
        {
            inner.insert("input".into(), input.clone());
        }
    }
    // 用户反馈：重启（或刷新）后「本轮文件修改」总结卡整块消失，只剩折叠的
    // Thought/Action——恢复时 core.action 被精简成白名单字段，edits（文件修改证据的
    // 唯一来源）被丢掉了。这里按恢复预算重建一份：文件、op、行数、skip 全留，
    // diff 单独裁剪（通用截断的 256 字节会把 diff 切成碎片）。
    if let Some(edits) = restored_file_edits_payload(raw_payload) {
        inner.insert("edits".to_string(), edits);
    }
    json!({
        "context_id": payload.get("context_id").cloned().unwrap_or(Value::Null),
        "payload": Value::Object(inner),
        "topic": json!({ "name": "core.action", "attributes": Value::Object(slim_attributes) }),
    })
}

const RESTORED_EDITS_LIMIT: usize = 8;
const RESTORED_EDIT_DIFF_BYTES: usize = 8 * 1024;
const RESTORED_EDITS_BYTES: usize = 32 * 1024;

/// Rebuild the bounded file-edit evidence carried by a restored action event.
/// The array is read from the untouched payload because the generic restore
/// truncation collapses every string to 256 bytes, which would shred diffs.
fn restored_file_edits_payload(raw_payload: &Value) -> Option<Value> {
    let entries = raw_payload.get("payload")?.get("edits")?.as_array()?;
    let mut kept = Vec::new();
    let mut used = 2usize; // "[]"
    for entry in entries.iter().take(RESTORED_EDITS_LIMIT) {
        let Some(object) = entry.as_object() else {
            continue;
        };
        let mut copy = object.clone();
        copy.remove("diff");
        if let Some(diff) = object.get("diff").and_then(Value::as_str) {
            let (text, cut) = clamp_restored_diff(diff, RESTORED_EDIT_DIFF_BYTES);
            if cut {
                copy.insert("truncated".to_string(), json!(true));
            }
            copy.insert("diff".to_string(), Value::String(text));
        }
        let len = Value::Object(copy.clone()).to_string().len() + 1;
        if used + len > RESTORED_EDITS_BYTES {
            break;
        }
        used += len;
        kept.push(Value::Object(copy));
    }
    (!kept.is_empty()).then_some(Value::Array(kept))
}

fn clamp_restored_diff(text: &str, limit: usize) -> (String, bool) {
    if text.len() <= limit {
        return (text.to_string(), false);
    }
    // Cut on a char boundary at or before the byte limit.
    let cut = text
        .char_indices()
        .map(|(idx, _)| idx)
        .take_while(|idx| *idx <= limit)
        .last()
        .unwrap_or(0);
    let mut prefix = String::from(&text[..cut]);
    prefix.push_str("…[truncated]");
    (prefix, true)
}

// Restoration appends contiguous sequence numbers in file order. Until the
// final trim there are no previews, gaps or removals, unlike a live WebTurn.
fn next_restored_timeline_seq(turn: &WebTurn) -> u64 {
    (turn.user_entries.len() + turn.events.len()) as u64
}

fn restored_turns_from_history_records(records: Vec<ChatHistoryRecord>) -> Vec<WebTurn> {
    let mut turns = BTreeMap::<String, WebTurn>::new();
    for record in records {
        match record {
            ChatHistoryRecord::Message {
                role,
                turn_id,
                created_at_ms,
                kind,
                command_id,
                delivery_state,
                mail_card,
                content,
            } => {
                if role == ChatHistoryRole::System {
                    continue;
                }
                let turn = turns.entry(turn_id.clone()).or_insert_with(|| WebTurn {
                    preview: None,
                    turn_id: turn_id.clone(),
                    state: "restored".to_string(),
                    created_at_ms: created_at_ms as u128,
                    interrupted_at_ms: None,
                    user_entries: Vec::new(),
                    events: Vec::new(),
                    final_answer: None,
                    completion: None,
                    events_slimmed: false,
                    history_event_count: 0,

                    file_changes: None,
                    work_diagrams: WorkDiagrams::default(),
                    file_change_state: TurnFileChangeAccumulator::default(),
                });
                turn.created_at_ms = turn.created_at_ms.min(created_at_ms as u128);
                // Older builds recorded the work-file notice as a user entry.
                // It is a system annotation, not user input: restore it into
                // the work-stream event chain so both shapes render alike.
                if role == ChatHistoryRole::User
                    && kind.as_deref()
                        == Some(session_work_file_monitor::LEGACY_WORK_FILE_UPDATE_ENTRY_KIND)
                {
                    turn.events.push(WebTurnEvent {
                        event_id: format!("history_event_{turn_id}_{created_at_ms}_work_file"),
                        source: "ui_activity".to_string(),
                        payload: session_work_file_monitor::work_file_notice_payload(),
                        created_at_ms: created_at_ms as u128,
                        timeline_seq: Some(next_restored_timeline_seq(turn)),
                    });
                    continue;
                }
                match role {
                    ChatHistoryRole::User => turn.user_entries.push(WebTurnUserEntry {
                        kind: history_user_entry_kind(kind.as_deref()).to_string(),
                        text: content,
                        attachments: Vec::new(),
                        created_at_ms: created_at_ms as u128,
                        timeline_seq: Some(next_restored_timeline_seq(turn)),
                        command_id,
                        delivery_state,
                        worker_roles: Vec::new(),
                        mail_card,
                    }),
                    ChatHistoryRole::Assistant => {
                        turn.final_answer = Some(content);
                    }
                    ChatHistoryRole::System => {}
                }
            }
            ChatHistoryRecord::Event {
                turn_id,
                created_at_ms,
                kind,
                content: _,
                mut extra,
                ..
            } => {
                if kind == ChatHistoryEventKind::RuntimeNotice
                    && extra.get("notice_type").and_then(Value::as_str)
                        == Some("worker_role_context")
                {
                    let roles = extra
                        .get("worker_roles")
                        .cloned()
                        .and_then(|value| serde_json::from_value::<Vec<WorkerRole>>(value).ok())
                        .or_else(|| {
                            extra
                                .get("worker_role")
                                .cloned()
                                .and_then(|value| serde_json::from_value::<WorkerRole>(value).ok())
                                .map(|role| vec![role])
                        });
                    if let Some(roles) = roles {
                        let entry_created_at_ms = extra
                            .get("user_entry_created_at_ms")
                            .and_then(Value::as_i64)
                            .map(|value| value as u128);
                        let entry = turns.get_mut(&turn_id).and_then(|turn| {
                            let index = match entry_created_at_ms {
                                Some(created_at_ms) => turn
                                    .user_entries
                                    .iter()
                                    .position(|entry| entry.created_at_ms == created_at_ms),
                                None => turn.user_entries.len().checked_sub(1),
                            };
                            index.and_then(|index| turn.user_entries.get_mut(index))
                        });
                        if let Some(entry) = entry {
                            entry.worker_roles = roles;
                        }
                    }
                    continue;
                }
                if kind == ChatHistoryEventKind::CommandDelivery {
                    if let (Some(command_id), Some(delivery_state)) = (
                        extra.get("command_id").and_then(Value::as_str),
                        extra
                            .get("delivery_state")
                            .and_then(|value| serde_json::from_value(value.clone()).ok()),
                    ) {
                        for restored_turn in turns.values_mut() {
                            for entry in &mut restored_turn.user_entries {
                                if entry.command_id.as_deref() == Some(command_id) {
                                    entry.delivery_state = Some(delivery_state);
                                }
                            }
                        }
                    }
                    continue;
                }
                let completion = (kind == ChatHistoryEventKind::Stats)
                    .then(|| extra.get("completion").cloned())
                    .flatten();
                let mut raw_payload = extra
                    .remove("payload")
                    .unwrap_or_else(|| json!({"kind": format!("{kind:?}")}));
                let source = extra
                    .remove("source")
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_else(|| "history".to_string());
                let turn = turns.entry(turn_id.clone()).or_insert_with(|| WebTurn {
                    preview: None,
                    turn_id: turn_id.clone(),
                    state: "restored".to_string(),
                    created_at_ms: created_at_ms as u128,
                    interrupted_at_ms: None,
                    user_entries: Vec::new(),
                    events: Vec::new(),
                    final_answer: None,
                    completion: None,
                    events_slimmed: false,
                    history_event_count: 0,

                    file_changes: None,
                    work_diagrams: WorkDiagrams::default(),
                    file_change_state: TurnFileChangeAccumulator::default(),
                });
                turn.created_at_ms = turn.created_at_ms.min(created_at_ms as u128);
                if let Some(completion) = completion {
                    turn.state = "completed".to_string();
                    turn.completion = Some(completion);
                }
                turn.work_diagrams.observe(&source, &raw_payload);
                turn.file_change_state.observe_payload(&raw_payload);
                // Removing the folded ledger is lossless; do it before the
                // preview comparison so it cannot trigger a history fetch.
                strip_model_response_turn_edits_for_transport(&mut raw_payload);
                turn.events.push(WebTurnEvent {
                    event_id: format!(
                        "history_event_{turn_id}_{created_at_ms}_{}",
                        turn.events.len()
                    ),
                    source,
                    payload: raw_payload,
                    created_at_ms: created_at_ms as u128,
                    timeline_seq: Some(next_restored_timeline_seq(turn)),
                });
            }
        }
    }
    for turn in turns.values_mut() {
        // Record the pre-trim size first: clients use it to avoid eagerly
        // hydrating a turn whose full process would be tens of thousands of
        // rows. The transport window below stays bounded either way.
        turn.history_event_count = turn.events.len();
        // The summary is folded from the complete history above, so trimming
        // the transport window can never shrink the reported file set.
        turn.file_changes = turn.file_change_state.summary_if_any();
        slim_terminal_events(turn);
    }
    let mut restored = turns.into_values().collect::<Vec<_>>();
    restored.sort_by_key(|turn| turn.created_at_ms);
    restored
}

/// FNV-1a 32-bit digest over UTF-8 bytes, hex encoded. Mirrors the TypeScript
/// implementation in interfaces/web/src/view_model.ts so both sides derive the
/// same identity from the same history record.
fn fnv1a32_hex(text: &str) -> String {
    const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
    const FNV_PRIME: u32 = 0x0100_0193;
    let mut hash = FNV_OFFSET_BASIS;
    for byte in text.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:08x}")
}

/// Deterministic identity for a restored history chat message.
///
/// One Core Turn can record the initial task plus same-millisecond supplements
/// (all role "user"); the legacy `history_msg_{turn}_{ms}_{role}` identity
/// collided on those and the duplicate ids crashed client message repositories
/// (whole-page blank). Including kind and a content digest keeps ids
/// deterministic across restarts while separating every distinct entry.
/// Identical duplicated records are deduplicated in
/// `restored_messages_from_history_records`.
fn history_message_id(
    turn_id: &str,
    created_at_ms: i64,
    role: &str,
    kind: Option<&str>,
    content: &str,
) -> String {
    format!(
        "history_msg_{turn_id}_{created_at_ms}_{role}_{}_{}",
        kind.unwrap_or("none"),
        fnv1a32_hex(content)
    )
}

fn web_message_from_history_record(record: ChatHistoryRecord) -> Option<WebChatMessage> {
    match record {
        ChatHistoryRecord::Message {
            role,
            turn_id,
            created_at_ms,
            kind,
            content,
            ..
        } => {
            if role == ChatHistoryRole::User
                && kind.as_deref()
                    == Some(session_work_file_monitor::LEGACY_WORK_FILE_UPDATE_ENTRY_KIND)
            {
                return None;
            }
            let role = match role {
                ChatHistoryRole::User => "user",
                ChatHistoryRole::Assistant => "assistant",
                ChatHistoryRole::System
                    if kind.as_deref() == Some(RUNTIME_RESTART_HISTORY_KIND) =>
                {
                    "system"
                }
                ChatHistoryRole::System => return None,
            };
            Some(WebChatMessage {
                id: history_message_id(&turn_id, created_at_ms, role, kind.as_deref(), &content),
                role: role.to_string(),
                text: content,
                created_at_ms: created_at_ms as u128,
                kind,
                completion: None,
            })
        }
        ChatHistoryRecord::Event { .. } => None,
    }
}

/// Entry kinds the runtime itself produces (mailbox delivery, timer fire,
/// queued interruption, resource observation). Their text must render as a
/// runtime observation, not as a user question.
fn entry_kind_is_system_input(kind: &str) -> bool {
    matches!(
        kind,
        "mailbox" | "mailbox_status" | "timer" | "queued_interrupted" | "choice_timeout"
    ) || kind == session_resource_monitor::RESOURCE_OBSERVATION_ENTRY_KIND
}

fn history_user_entry_kind(kind: Option<&str>) -> &str {
    match kind {
        Some(
            kind @ ("task"
            | "supplement"
            | "approval"
            | "queued_interrupted"
            | "timer"
            | "mailbox"
            | "mailbox_status"
            | "mailbox_out"
            | "mailbox_out_status"
            | "resource_observation"
            | "choice_timeout"
            | agent_api::EXTERNAL_SUPPLEMENT_KIND),
        ) => kind,
        _ => "task",
    }
}

fn next_turn_intents_path(state: &AppState, session_id: &str) -> Result<PathBuf, String> {
    let store = current_session_store(state)?;
    let metadata = store.metadata_path_for_session(session_id);
    metadata
        .parent()
        .map(|parent| parent.join("next_turn_intents.json"))
        .ok_or_else(|| "next_turn_intents_path_invalid".to_string())
}

// ---------------------------------------------------------------------------
// Timers: Host-authoritative scheduled prompts
// ---------------------------------------------------------------------------

fn timers_path(state: &AppState, session_id: &str) -> Result<PathBuf, String> {
    let store = current_session_store(state)?;
    let metadata = store.metadata_path_for_session(session_id);
    metadata
        .parent()
        .map(|parent| parent.join("timers.json"))
        .ok_or_else(|| "timers_path_invalid".to_string())
}

fn persist_timers(state: &AppState, session_id: &str) -> Result<(), String> {
    let timers = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .timers
        .clone();
    let payload = serde_json::to_vec_pretty(&timers)
        .map_err(|error| format!("timers_serialize_failed:{error}"))?;
    let path = timers_path(state, session_id)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("timers_dir_failed:{error}"))?;
    }
    agent_core::atomic_write_file(&path, &payload)
        .map_err(|error| format!("timers_write_failed:{error}"))
}

fn load_session_timers(state: &AppState, session_id: &str) -> Vec<WebTimer> {
    let Ok(path) = timers_path(state, session_id) else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    match serde_json::from_slice::<Vec<WebTimer>>(&bytes) {
        Ok(timers) => timers,
        Err(error) => {
            eprintln!(
                "[timem_web_warning] timers_restore_failed session_id={session_id:?} reason={error}"
            );
            Vec::new()
        }
    }
}

/// Concrete first-fire instant from a spec. The Host owns the clock, so the
/// ISO `at` string is parsed here (chrono), never inside Core.
fn compute_next_fire_ms(spec: &TimerSpec, now_ms_value: u128) -> Result<u64, String> {
    if spec.mode == "trigger" {
        // Trigger timers fire from system events, never from the wall clock.
        // The far-future value keeps the persisted shape intact while making
        // the time-based scheduler a no-op for them.
        return Ok(u64::MAX);
    }
    if let Some(after_ms) = spec.after_ms {
        return (now_ms_value as u64)
            .checked_add(after_ms)
            .ok_or_else(|| "after_ms_invalid".into());
    }
    if let Some(at) = spec.at.as_deref() {
        let parsed = chrono::DateTime::parse_from_rfc3339(at)
            .map_err(|error| format!("at_parse_failed:{error}"))?;
        return Ok(parsed.timestamp_millis().max(0) as u64);
    }
    Err("schedule_invalid".to_string())
}

fn next_free_timer_name(timers: &[WebTimer]) -> String {
    let mut n: u64 = 0;
    loop {
        let candidate = format!("timer{n}");
        if !timers.iter().any(|timer| timer.spec.name == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Core timer topics carry the full authoritative set (user timers were
/// synced into Core beforehand). Replace-all while preserving host-owned
/// metadata (created_at_ms, enabled, fire bookkeeping) for known ids.
///
/// The Host is also authoritative for the spec content (prompt, name,
/// schedule, delivery) of timers it already knows: Core never mutates a known
/// spec in place (the model tool only creates and deletes, and renames onto an
/// existing name are rejected), so a differing Core spec is always a stale
/// projection whose `TimerSync` is still queued behind a turn. Adopting it
/// here would silently revert a user edit made moments ago.
fn merge_session_timers_from_core(
    state: &AppState,
    session_id: &str,
    specs: &[TimerSpec],
    op: &str,
    target: Option<&TimerSpec>,
) -> Result<(), String> {
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let now = now_ms();
        let mut merged: Vec<WebTimer> = Vec::with_capacity(specs.len());
        for spec in specs {
            let web_timer = match session
                .timers
                .iter()
                .find(|timer| timer.spec.timer_id == spec.timer_id)
            {
                // Known id: keep the host spec verbatim; Core reports it only
                // as a possibly stale mirror.
                Some(existing) => existing.clone(),
                None => {
                    let next_fire_ms = match compute_next_fire_ms(spec, now) {
                        Ok(value) => value,
                        Err(error) => {
                            eprintln!(
                                "[timem_web_warning] timer_schedule_unusable session_id={session_id:?} name={:?} reason={error}",
                                spec.name
                            );
                            continue;
                        }
                    };
                    WebTimer {
                        spec: spec.clone(),
                        created_at_ms: now,
                        enabled: true,
                        next_fire_ms,
                        last_fired_ms: None,
                        parked_reason: None,
                    }
                }
            };
            merged.push(web_timer);
        }
        // An explicit agent deletion is the one case where a user timer's
        // absence from Core's set means removal. A timer the user disabled
        // agent changes for is never removed here, even if a stale Core
        // projection reports it missing.
        let deleted_target_id = (op == "deleted")
            .then(|| {
                target
                    .filter(|timer| timer.created_by != "user" || timer.allow_agent_edit)
                    .map(|timer| timer.timer_id.as_str())
            })
            .flatten();
        // Race guard: any other absence means a user timer created while a
        // turn is in flight has not reached Core's projection yet (TimerSync
        // is queued behind the turn). Core is authoritative for model timers
        // only; keep host-side user timers missing from the reported set.
        for timer in &session.timers {
            if timer.spec.created_by == "user"
                && !merged
                    .iter()
                    .any(|candidate| candidate.spec.timer_id == timer.spec.timer_id)
            {
                if Some(timer.spec.timer_id.as_str()) == deleted_target_id {
                    continue;
                }
                merged.push(timer.clone());
            }
        }
        session.timers = merged;
    }
    persist_timers(state, session_id)?;
    publish_timers_updated(state, session_id);
    Ok(())
}

fn publish_timers_updated(state: &AppState, session_id: &str) {
    let timers = state.sessions.lock().ok().and_then(|sessions| {
        sessions
            .get(session_id)
            .map(|session| session.timers.clone())
    });
    if let Some(timers) = timers {
        publish_semantic(
            state,
            WireEvent::TimersUpdated {
                session_id: session_id.to_string(),
                timers,
            },
        );
    }
}

/// Mirrors the core.timer topic render path so user-driven timer changes
/// also leave a chat-visible notice attached to the active turn.
fn publish_timer_topic_notice(state: &AppState, session_id: &str, op: &str) {
    let specs: Vec<TimerSpec> = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions.get(session_id).map(|session| {
                session
                    .timers
                    .iter()
                    .map(|timer| timer.spec.clone())
                    .collect()
            })
        })
        .unwrap_or_default();
    let wire_payload =
        agent_core::host::timer_topic_event(session_id, op, &specs, None).wire_payload();
    let turn_ref = append_active_turn_event(state, session_id, "core_topic", wire_payload.clone());
    publish_core_semantic(
        state,
        session_id,
        WireEvent::CoreTopic {
            session_id: session_id.to_string(),
            turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
            timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
            created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
            turn_event_id: turn_ref.map(|value| value.event_id),
            event: wire_payload,
        },
    );
}

/// Pushes the authoritative timer set into the worker's Core projection.
/// Best-effort: a missing live worker picks the set up via the next topic
/// sync or restart restore.
fn sync_worker_timers(state: &AppState, session_id: &str) {
    let specs: Vec<TimerSpec> = match state.sessions.lock() {
        Ok(sessions) => sessions
            .get(session_id)
            .map(|session| {
                session
                    .timers
                    .iter()
                    .map(|timer| timer.spec.clone())
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => return,
    };
    if let Ok(handle) = session_worker_handle(state, session_id, None) {
        if let Err(error) = handle.sync_timers(specs) {
            state.runtime_log.record(
                "timer_worker_sync_failed",
                json!({"session_id": session_id, "error": error}),
            );
        }
    }
}

/// User-created timers default to allowing agent-side changes; a user may
/// turn it off per timer at creation time.
fn default_allow_agent_edit() -> bool {
    true
}

fn validate_user_timer_input(
    mode: &str,
    after_ms: Option<u64>,
    at: Option<&str>,
    interval_ms: Option<u64>,
    trigger: Option<&str>,
) -> Result<(), String> {
    match mode {
        "once" => {
            if interval_ms.is_some() {
                return Err("interval_requires_repeat".to_string());
            }
        }
        "repeat" => {
            let Some(interval) = interval_ms else {
                return Err("interval_required".to_string());
            };
            if interval == 0 {
                return Err("interval_invalid".to_string());
            }
        }
        "trigger" => {
            // Event-driven timers carry no calendar; the event kind is the
            // whole schedule and must be a known event.
            match trigger {
                Some("session_idle") | Some("after_compression") => {}
                _ => return Err("trigger_invalid".to_string()),
            }
            if after_ms.is_some() || at.is_some() || interval_ms.is_some() {
                return Err("schedule_not_allowed_for_trigger".to_string());
            }
            return Ok(());
        }
        _ => return Err("mode_invalid".to_string()),
    }
    if trigger.is_some() {
        return Err("trigger_requires_trigger_mode".to_string());
    }
    if after_ms.is_some() == at.is_some() {
        return Err("schedule_invalid".to_string());
    }
    if after_ms == Some(0) {
        return Err("after_ms_invalid".to_string());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn create_session_timer(
    state: &AppState,
    session_id: &str,
    name: Option<String>,
    prompt: String,
    mode: Option<String>,
    after_ms: Option<u64>,
    at: Option<String>,
    interval_ms: Option<u64>,
    trigger: Option<String>,
    queue_timeout_minutes: u64,
    allow_agent_edit: bool,
) -> Result<(), String> {
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("prompt_required".to_string());
    }
    let mode = mode.unwrap_or_else(|| "once".to_string());
    let at = at
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let trigger = trigger
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    validate_user_timer_input(
        &mode,
        after_ms,
        at.as_deref(),
        interval_ms,
        trigger.as_deref(),
    )?;
    let now = now_ms();
    let mut spec = TimerSpec {
        timer_id: unique_web_id("timer"),
        name: name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_default(),
        prompt,
        mode,
        after_ms,
        at,
        interval_ms,
        trigger,
        queue_timeout_minutes,
        created_by: "user".to_string(),
        allow_agent_edit,
    };
    let next_fire_ms = compute_next_fire_ms(&spec, now)?;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if !spec.name.is_empty() && session.timers.iter().any(|t| t.spec.name == spec.name) {
            return Err(format!("name_exists:{}", spec.name));
        }
        if session.timers.len() >= agent_core::MAX_TIMERS {
            return Err("timer_limit".to_string());
        }
        if spec.name.is_empty() {
            spec.name = next_free_timer_name(&session.timers);
        }
        session.timers.push(WebTimer {
            spec,
            created_at_ms: now,
            enabled: true,
            next_fire_ms,
            last_fired_ms: None,
            parked_reason: None,
        });
    }
    persist_timers(state, session_id)?;
    sync_worker_timers(state, session_id);
    publish_timer_topic_notice(state, session_id, "created");
    publish_timers_updated(state, session_id);
    Ok(())
}

fn delete_session_timer(state: &AppState, session_id: &str, timer_id: &str) -> Result<(), String> {
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let index = session
            .timers
            .iter()
            .position(|timer| timer.spec.timer_id == timer_id)
            .ok_or_else(|| "timer_not_found".to_string())?;
        session.timers.remove(index);
    }
    persist_timers(state, session_id)?;
    sync_worker_timers(state, session_id);
    publish_timer_topic_notice(state, session_id, "deleted");
    publish_timers_updated(state, session_id);
    Ok(())
}

fn toggle_session_timer(
    state: &AppState,
    session_id: &str,
    timer_id: &str,
    enabled: bool,
) -> Result<(), String> {
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let timer = session
            .timers
            .iter_mut()
            .find(|timer| timer.spec.timer_id == timer_id)
            .ok_or_else(|| "timer_not_found".to_string())?;
        timer.enabled = enabled;
        if enabled {
            // Resuming restarts the relative schedule from now so a timer
            // paused long ago does not fire in a burst on the next tick.
            // Absolute `at` schedules keep their instant (already fixed in
            // wall-clock time); repeat timers restart from the interval.
            let now = now_ms();
            if timer.spec.after_ms.is_some() {
                timer.next_fire_ms = now as u64 + timer.spec.after_ms.unwrap_or(0);
            } else if timer.spec.mode == "repeat" {
                timer.next_fire_ms = now as u64 + timer.spec.interval_ms.unwrap_or(0).max(1000);
            }
            timer.parked_reason = None;
        }
    }
    persist_timers(state, session_id)?;
    publish_timers_updated(state, session_id);
    Ok(())
}

/// Edits keep unspecified fields untouched, so a prompt-only client keeps the
/// old contract. Providing any schedule field (mode/after_ms/at/interval_ms/trigger)
/// replaces the whole schedule: omitted members are cleared, the combined
/// input is validated before anything mutates, and the next fire is
/// recomputed from now. Name and delivery changes never touch the calendar;
/// enabled state and fire history survive every edit. Re-projects into Core
/// so the timer tool view and compression confirmations stay truthful.
#[allow(clippy::too_many_arguments)]
fn update_session_timer(
    state: &AppState,
    session_id: &str,
    timer_id: &str,
    prompt: &str,
    name: Option<String>,
    mode: Option<String>,
    after_ms: Option<u64>,
    at: Option<String>,
    interval_ms: Option<u64>,
    trigger: Option<String>,
    queue_timeout_minutes: Option<u64>,
) -> Result<(), String> {
    edit_session_timer(
        state,
        session_id,
        timer_id,
        None,
        agent_core::timem_aboutme_cli::TimerEdit {
            prompt: Some(prompt.into()),
            name,
            mode,
            after_ms,
            at,
            interval_ms,
            trigger,
            queue_timeout_minutes,
        },
    )
}

fn edit_session_timer(
    state: &AppState,
    session_id: &str,
    timer_id: &str,
    expected: Option<&Value>,
    edit: agent_core::timem_aboutme_cli::TimerEdit,
) -> Result<(), String> {
    let agent_core::timem_aboutme_cli::TimerEdit {
        prompt,
        name,
        mode,
        after_ms,
        at,
        interval_ms,
        trigger,
        queue_timeout_minutes,
    } = edit;
    let prompt = prompt.as_deref().unwrap_or_default();
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("prompt_required".to_string());
    }
    if prompt.len() > 8000 {
        return Err("timer_prompt_too_long".to_string());
    }
    let schedule_update = mode.is_some()
        || after_ms.is_some()
        || at.is_some()
        || interval_ms.is_some()
        || trigger.is_some();
    let at = at
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let trigger = trigger
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        // A renamed timer must not collide with a sibling (itself excluded).
        let desired_name = name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if let Some(new_name) = &desired_name {
            if session
                .timers
                .iter()
                .any(|timer| timer.spec.timer_id != timer_id && timer.spec.name == *new_name)
            {
                return Err(format!("name_exists:{new_name}"));
            }
        }
        let timer = session
            .timers
            .iter_mut()
            .find(|timer| timer.spec.timer_id == timer_id)
            .ok_or_else(|| "timer_not_found".to_string())?;
        // Compare and authorize against the same locked timer that is edited.
        if let Some(expected) = expected {
            if !timer.spec.allow_agent_edit {
                return Err("timer_agent_edit_forbidden".into());
            }
            if &json!(&*timer) != expected {
                return Err("timem_aboutme_state_changed".into());
            }
        }
        let mut candidate = timer.clone();
        let original = timer;
        let timer = &mut candidate;
        let new_mode = mode.unwrap_or_else(|| timer.spec.mode.clone());
        if schedule_update {
            // Validate before mutating so a rejected edit leaves no partial
            // in-memory change behind.
            validate_user_timer_input(
                &new_mode,
                after_ms,
                at.as_deref(),
                interval_ms,
                trigger.as_deref(),
            )?;
        }
        let mut changed = false;
        if timer.spec.prompt != prompt {
            timer.spec.prompt = prompt;
            changed = true;
        }
        if let Some(new_name) = desired_name {
            if timer.spec.name != new_name {
                timer.spec.name = new_name;
                changed = true;
            }
        }
        if let Some(queue_timeout_minutes) = queue_timeout_minutes {
            if timer.spec.queue_timeout_minutes != queue_timeout_minutes {
                timer.spec.queue_timeout_minutes = queue_timeout_minutes;
                changed = true;
            }
        }
        if schedule_update
            && (timer.spec.mode != new_mode
                || timer.spec.after_ms != after_ms
                || timer.spec.at != at
                || timer.spec.interval_ms != interval_ms
                || timer.spec.trigger != trigger)
        {
            timer.spec.mode = new_mode;
            timer.spec.after_ms = after_ms;
            timer.spec.at = at;
            timer.spec.interval_ms = interval_ms;
            timer.spec.trigger = trigger;
            timer.next_fire_ms = compute_next_fire_ms(&timer.spec, now_ms())?;
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        *original = candidate;
    }
    persist_timers(state, session_id)?;
    sync_worker_timers(state, session_id);
    publish_timer_topic_notice(state, session_id, "updated");
    publish_timers_updated(state, session_id);
    Ok(())
}

/// Fires every armed trigger timer matching `trigger` right now. Trigger
/// timers stay armed: the next occurrence of the event fires them again, so
/// only an explicit delete (or session deletion) removes them. A failed
/// delivery parks the timer exactly like the wall-clock scheduler does.
fn fire_trigger_timers(state: &AppState, session_id: &str, trigger: &str) {
    let due: Vec<(String, String, u64)> = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get(session_id) else {
            return;
        };
        session
            .timers
            .iter()
            .filter(|timer| {
                timer.enabled
                    && timer.spec.mode == "trigger"
                    && timer.spec.trigger.as_deref() == Some(trigger)
            })
            .map(|timer| {
                (
                    timer.spec.timer_id.clone(),
                    format!("[timer:{}] {}", timer.spec.name, timer.spec.prompt),
                    timer.spec.queue_timeout_minutes,
                )
            })
            .collect()
    };
    if due.is_empty() {
        return;
    }
    for (timer_id, fire_text, queue_timeout_minutes) in due {
        let delivered = deliver_timer_fire(
            state,
            session_id,
            &timer_id,
            &fire_text,
            queue_timeout_minutes,
        );
        {
            let Ok(mut sessions) = state.sessions.lock() else {
                continue;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                continue;
            };
            let Some(index) = session
                .timers
                .iter()
                .position(|timer| timer.spec.timer_id == timer_id)
            else {
                continue;
            };
            if delivered {
                session.timers[index].last_fired_ms = Some(now_ms());
            } else {
                session.timers[index].enabled = false;
                session.timers[index].parked_reason = Some("delivery_failed".to_string());
            }
        }
        let _ = persist_timers(state, session_id);
        sync_worker_timers(state, session_id);
        publish_timers_updated(state, session_id);
    }
}

/// Fires due timers every TIMER_SCHEDULER_INTERVAL. Idle sessions start a
/// new "timer" turn; busy sessions enqueue the prompt into the next
/// interaction batch. A failed delivery parks the timer (disabled) instead
/// of retry-hammering or silently dropping the prompt.
fn spawn_timer_scheduler(state: AppState) {
    tokio::spawn(async move {
        loop {
            fire_due_timers(&state);
            dispatch_timed_out_queue_intents(&state);
            sleep(TIMER_SCHEDULER_INTERVAL).await;
        }
    });
}

fn fire_due_timers(state: &AppState) {
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    let now = now_ms();
    // (session_id, timer_id, fire_text, queue_timeout_minutes)
    let due: Vec<(String, String, String, u64)> = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        sessions
            .values()
            .filter(|session| !session.workers.is_empty())
            .flat_map(|session| {
                session
                    .timers
                    .iter()
                    .filter(|timer| {
                        timer.enabled
                            && timer.spec.mode != "trigger"
                            && u128::from(timer.next_fire_ms) <= now
                    })
                    .map(|timer| {
                        (
                            session.session_id.clone(),
                            timer.spec.timer_id.clone(),
                            format!("[timer:{}] {}", timer.spec.name, timer.spec.prompt),
                            timer.spec.queue_timeout_minutes,
                        )
                    })
            })
            .collect()
    };
    for (session_id, timer_id, fire_text, queue_timeout_minutes) in due {
        let delivered = deliver_timer_fire(
            state,
            &session_id,
            &timer_id,
            &fire_text,
            queue_timeout_minutes,
        );
        let fired_at = now_ms();
        {
            let Ok(mut sessions) = state.sessions.lock() else {
                continue;
            };
            let Some(session) = sessions.get_mut(&session_id) else {
                continue;
            };
            let Some(index) = session
                .timers
                .iter()
                .position(|timer| timer.spec.timer_id == timer_id)
            else {
                continue;
            };
            session.timers[index].last_fired_ms = Some(fired_at);
            if delivered {
                if session.timers[index].spec.mode == "repeat" {
                    // A small floor avoids a hot loop for tiny intervals.
                    let interval = session.timers[index]
                        .spec
                        .interval_ms
                        .unwrap_or(0)
                        .max(1000);
                    session.timers[index].next_fire_ms = fired_at as u64 + interval;
                } else {
                    session.timers.remove(index);
                }
            } else {
                session.timers[index].enabled = false;
                session.timers[index].parked_reason = Some("delivery_failed".to_string());
            }
        }
        let _ = persist_timers(state, &session_id);
        // A consumed once-timer must leave Core's projection too, or the
        // post-compression confirmation would promise a fire that already
        // happened.
        sync_worker_timers(state, &session_id);
        publish_timers_updated(state, &session_id);
    }
}

/// The timer scheduler is also the wall-clock owner for queued timer prompts.
/// Turn completion normally pumps the queue, but a long-running turn may never
/// produce that boundary. Re-check deadlines every tick so an expired wait cap
/// is honored even while the current turn is still running.
fn dispatch_timed_out_queue_intents(state: &AppState) {
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    let now = now_ms();
    let due = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        sessions
            .values()
            .filter(|session| !session.workers.is_empty())
            .filter_map(|session| {
                let timed_out = session
                    .message_queue
                    .projection()
                    .items
                    .iter()
                    .filter(|item| payload_dispatch_deadline_reached(&item.payload, now))
                    .map(|item| item.command_id.clone())
                    .collect::<Vec<_>>();
                if timed_out.is_empty() {
                    return None;
                }
                Some((
                    session.session_id.clone(),
                    current_turn_id(session).map(str::to_string),
                    timed_out,
                ))
            })
            .collect::<Vec<_>>()
    };
    for (session_id, turn_id, command_ids) in due {
        if turn_id.is_none() {
            // The ordinary pump already prefers timed-out entries over FIFO
            // order; this call is the missing wall-clock trigger while idle.
            dispatch_next_turn_intent_if_ready(state, &session_id);
            continue;
        }
        // `pending_turn_id` is set before Core emits TurnStarted. Only append
        // to a Core-authoritative active turn; otherwise the next tick retries.
        if !session_has_active_turn(state, &session_id).unwrap_or(false) {
            continue;
        }
        for command_id in command_ids {
            if let Err(error) = send_queued_message_now(state, &session_id, &command_id) {
                if !is_transient_queue_timeout_dispatch_error(&error) {
                    state.runtime_log.record(
                        "timer_queue_timeout_dispatch_failed",
                        json!({
                            "session_id": session_id,
                            "command_id": command_id,
                            "error": error,
                        }),
                    );
                }
            }
        }
    }
}

fn is_transient_queue_timeout_dispatch_error(error: &str) -> bool {
    matches!(
        error,
        "message_queue_item_not_found"
            | "message_queue_dispatch_in_progress"
            | "message_queue_supplement_rejected"
    )
}

/// One received mail in a session's mailbox, as surfaced to the WebUI.
/// This remains a wire projection; persisted mail bodies live in `.mem/mail`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WebMailboxMail {
    id: String,
    from: String,
    msg: String,
    created_at_ms: u128,
    #[serde(default = "default_queue_timeout", alias = "max_wait_secs")]
    queue_timeout_secs: i64,
    #[serde(default = "default_mail_kind")]
    kind: String,
    #[serde(default)]
    receipt_for: Option<String>,
    #[serde(default)]
    delivered: bool,
    #[serde(default)]
    read: bool,
    #[serde(default)]
    receipt_sent: bool,
}

fn default_mail_kind() -> String {
    "mail".to_string()
}

/// Outgoing wire projection. The persisted representation is MailboxEntry.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SentMail {
    id: String,
    to: String,
    msg: String,
    created_at_ms: u128,
    status: String,
    #[serde(default = "default_resp_timeout")]
    resp_timeout_secs: i64,
    #[serde(default = "default_true")]
    notified: bool,
    /// Every recipient of a team/multi/reply mail in send order. Empty for
    /// direct mail; `to` is always the first recipient.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recipients: Vec<String>,
}

fn default_resp_timeout() -> i64 {
    agent_core::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS
}

fn default_queue_timeout() -> i64 {
    agent_core::host::MAILBOX_DEFAULT_QUEUE_TIMEOUT_SECS
}

/// The single durable home of a mail body. Both peers in one .mem may refer
/// to the same record; the spool envelope remains only a transient hand-off.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct MemMail {
    id: String,
    from: String,
    to: String,
    msg: String,
    created_at_ms: u128,
    /// All recipients of a team/multi/reply mail (canonical ids, in send
    /// order, sender excluded). Empty for direct and for pre-team bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recipients: Vec<String>,
    /// Delivered without waking (mention policy). Persisted with the body
    /// so the receiving host can present it silently after a restart too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    silent: bool,
}

/// Body-free mailbox index. Incoming states are queued/read; outgoing states
/// are sent/read/timeout/discarded/failed.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MailboxEntry {
    id: String,
    dir: String,
    peer: String,
    created_at_ms: u128,
    state: String,
    #[serde(default)]
    notified: bool,
    #[serde(default)]
    receipt_sent: bool,
    #[serde(default = "default_resp_timeout")]
    resp_timeout_secs: i64,
    /// Every participant of this mail's thread (sender and all recipients),
    /// canonical ids, excluding the reader. Empty for direct mail written
    /// before team mail; `reply` then falls back to the peer alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recipients: Vec<String>,
    /// Incoming group mail only: `"mention"` was delivered silently and is
    /// still waiting for the reader's next request; `None` once presented or
    /// for every mail that woke the reader directly. Absent on old indexes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    silent: Option<bool>,
}

/// Host-authoritative, body-free mailbox index persisted in mailbox.json.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MailboxState {
    mailbox_name: String,
    #[serde(default)]
    entries: Vec<MailboxEntry>,
}

#[derive(Clone)]
struct CachedMailboxState {
    modified: SystemTime,
    len: u64,
    mailbox: MailboxState,
}

/// Snapshot projected to interfaces on mailbox changes.
#[derive(Debug, Clone, Serialize)]
struct MailboxSnapshot {
    mailbox_name: String,
    mails: Vec<WebMailboxMail>,
    sent: Vec<SentMail>,
    unread: usize,
}

const MEM_MAIL_DEFAULT_MAX_BYTES: u64 = 128 * 1024 * 1024;
const MEM_MAIL_DEFAULT_MAX_FILES: u64 = 8192;
const MEM_MAIL_DEFAULT_ORPHAN_GRACE_SECS: u64 = 24 * 60 * 60;
const MEM_MAIL_MAINTENANCE_INTERVAL_MS: u64 = 15 * 60 * 1000;
const MEM_MAIL_CAPACITY_MAINTENANCE_INTERVAL_MS: u64 = 60 * 1000;
const MAILBOX_STATE_CACHE_LIMIT: usize = 256;

fn mem_mail_max_bytes_for(state: &AppState) -> Result<u64, String> {
    if let Some(value) = std::env::var("TIMEM_MAILBOX_MAX_BYTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
    {
        return Ok(value);
    }
    Ok(current_mem_state(state)?
        .settings
        .mailbox_capacity_bytes
        .unwrap_or(u64::MAX))
}

fn mem_mail_max_bytes() -> u64 {
    std::env::var("TIMEM_MAILBOX_MAX_BYTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(MEM_MAIL_DEFAULT_MAX_BYTES)
}

fn mem_mail_max_files() -> u64 {
    std::env::var("TIMEM_MAILBOX_MAX_FILES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(MEM_MAIL_DEFAULT_MAX_FILES)
}

fn mem_mail_orphan_grace_ms() -> u128 {
    std::env::var("TIMEM_MAILBOX_ORPHAN_GRACE_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(|value| (value as u128).saturating_mul(1000))
        .unwrap_or((MEM_MAIL_DEFAULT_ORPHAN_GRACE_SECS as u128) * 1000)
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|value| {
        let value = value.trim();
        value == "1"
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("yes")
            || value.eq_ignore_ascii_case("on")
    })
}

/// Routine maintenance runs on every start and then every fifteen minutes.
/// Its summary is only actionable when files were actually reclaimed; the rest
/// of the time it must stay out of the terminal. Set
/// `TIMEM_MAILBOX_MAINTENANCE_LOG=1` to restore the full per-run summary.
fn mailbox_maintenance_should_log(verbose: bool) -> bool {
    // Orphan reclamation is the routine outcome of the mailbox write/cleanup
    // cadence, not an actionable anomaly: printing a per-run summary every
    // maintenance tick floods the debug UI. Real anomalies keep their own
    // dedicated logs (`mailbox_capacity_backpressure`,
    // `mailbox_maintenance_failed`); operators opt into the full per-run
    // summary via TIMEM_MAILBOX_MAINTENANCE_LOG=1.
    verbose
}

fn reset_mem_mail_runtime(state: &AppState) -> Result<(), String> {
    let _io_guard = state
        .mem_mail_runtime
        .io_lock
        .lock()
        .map_err(|_| "mem_mail_runtime_poisoned")?;
    state
        .mailbox_state_cache
        .lock()
        .map_err(|_| "mailbox_state_cache_poisoned")?
        .clear();
    state
        .mem_mail_runtime
        .usage_root
        .lock()
        .map_err(|_| "mem_mail_runtime_poisoned")?
        .take();
    state
        .mem_mail_runtime
        .usage_initialized
        .store(false, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .usage_bytes
        .store(0, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .usage_files
        .store(0, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .next_maintenance_ms
        .store(0, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .next_capacity_maintenance_ms
        .store(0, Ordering::Relaxed);
    Ok(())
}

fn mem_mail_dir(state: &AppState) -> Result<PathBuf, String> {
    current_session_store(state)?
        .sessions_dir()
        .parent()
        .map(|root| root.join("mail"))
        .ok_or_else(|| "mem_mail_path_invalid".to_string())
}

fn mem_mail_path_in_dir(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("mail_{id}.json"))
}

fn mem_mail_path(state: &AppState, id: &str) -> Result<PathBuf, String> {
    Ok(mem_mail_path_in_dir(&mem_mail_dir(state)?, id))
}

fn mem_mail_exists(state: &AppState, id: &str) -> bool {
    mem_mail_path(state, id)
        .map(|path| path.is_file())
        .unwrap_or(false)
}

fn scan_mem_mail_usage(dir: &Path) -> Result<(u64, u64), String> {
    let mut bytes = 0_u64;
    let mut files = 0_u64;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(_) => return Err("mem_mail_usage_read_failed".to_string()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !name.starts_with("mail_") || !name.ends_with(".json") {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        if !file_type.is_file() {
            return Err("mem_mail_usage_read_failed".to_string());
        }
        let metadata = entry
            .metadata()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        bytes = bytes.saturating_add(metadata.len());
        files = files.saturating_add(1);
    }
    Ok((bytes, files))
}

fn mem_mail_index_usage(state: &AppState) -> Result<u64, String> {
    let sessions_dir = current_session_store(state)?.sessions_dir();
    let entries = match std::fs::read_dir(sessions_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(_) => return Err("mem_mail_index_usage_read_failed".to_string()),
    };
    let mut bytes = 0_u64;
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_index_usage_read_failed".to_string())?;
        if !entry
            .file_type()
            .map_err(|_| "mem_mail_index_usage_read_failed".to_string())?
            .is_dir()
        {
            continue;
        }
        match std::fs::metadata(entry.path().join("mailbox.json")) {
            Ok(metadata) if metadata.is_file() => bytes = bytes.saturating_add(metadata.len()),
            Ok(_) => return Err("mem_mail_index_usage_read_failed".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("mem_mail_index_usage_read_failed".to_string()),
        }
    }
    Ok(bytes)
}

static CONVERSATION_TIER_USAGE_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, (u64, u64)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Splits conversation usage into dialogue bytes (user submissions and
/// assistant final answers) and everything else (the process trail). Scans
/// are cached per file length, so repeated settings opens stay cheap.
fn conversation_tier_usage(store: &SessionStore) -> Result<(u64, u64), String> {
    let sessions = store.list_sessions_resilient()?.sessions;
    let mut total = 0u64;
    let mut dialogue = 0u64;
    for session in &sessions {
        let path = store.history_path_for_session(&session.session_id);
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        let file_len = metadata.len();
        total = total.saturating_add(file_len);
        {
            let cache = CONVERSATION_TIER_USAGE_CACHE
                .lock()
                .map_err(|_| "conversation_tier_usage_cache_poisoned".to_string())?;
            if let Some((cached_len, cached_dialogue)) = cache.get(&path) {
                if *cached_len == file_len {
                    dialogue = dialogue.saturating_add(*cached_dialogue);
                    continue;
                }
            }
        }
        let scanned = scan_dialogue_bytes(&path)
            .map_err(|_| "conversation_tier_usage_scan_failed".to_string())?;
        let mut cache = CONVERSATION_TIER_USAGE_CACHE
            .lock()
            .map_err(|_| "conversation_tier_usage_cache_poisoned".to_string())?;
        cache.insert(path.clone(), (file_len, scanned));
        dialogue = dialogue.saturating_add(scanned);
    }
    Ok((dialogue, total.saturating_sub(dialogue)))
}

fn scan_dialogue_bytes(path: &std::path::Path) -> std::io::Result<u64> {
    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut dialogue = 0u64;
    loop {
        line.clear();
        if std::io::BufRead::read_line(&mut reader, &mut line)? == 0 {
            break;
        }
        if agent_core::session_store::chat_history_line_is_dialogue(line.trim_end()) {
            dialogue = dialogue.saturating_add(line.len() as u64);
        }
    }
    Ok(dialogue)
}

fn mem_mail_storage_usage(state: &AppState) -> Result<(u64, u64, u64), String> {
    let (body_bytes, files) = scan_mem_mail_usage(&mem_mail_dir(state)?)?;
    let index_bytes = mem_mail_index_usage(state)?;
    Ok((body_bytes.saturating_add(index_bytes), files, index_bytes))
}

fn refresh_mem_mail_usage(state: &AppState, dir: &Path) -> Result<(u64, u64), String> {
    let (bytes, files) = scan_mem_mail_usage(dir)?;
    state
        .mem_mail_runtime
        .usage_bytes
        .store(bytes, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .usage_files
        .store(files, Ordering::Relaxed);
    {
        let mut root = state
            .mem_mail_runtime
            .usage_root
            .lock()
            .map_err(|_| "mem_mail_runtime_poisoned")?;
        if root.as_deref() != Some(dir) {
            *root = Some(dir.to_path_buf());
        }
    }
    state
        .mem_mail_runtime
        .usage_initialized
        .store(true, Ordering::Relaxed);
    Ok((bytes, files))
}

fn ensure_mem_mail_usage(state: &AppState, dir: &Path) -> Result<(u64, u64), String> {
    let root_matches = state
        .mem_mail_runtime
        .usage_root
        .lock()
        .map_err(|_| "mem_mail_runtime_poisoned")?
        .as_deref()
        == Some(dir);
    if state
        .mem_mail_runtime
        .usage_initialized
        .load(Ordering::Relaxed)
        && root_matches
    {
        return Ok((
            state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed),
            state.mem_mail_runtime.usage_files.load(Ordering::Relaxed),
        ));
    }
    refresh_mem_mail_usage(state, dir)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct MemMailMaintenanceReport {
    referenced_files: usize,
    orphan_files: usize,
    evicted_files: u64,
    evicted_bytes: u64,
    reclaimed_files: u64,
    reclaimed_bytes: u64,
    usage_files: u64,
    usage_bytes: u64,
}

fn file_modified_ms(metadata: &std::fs::Metadata) -> Result<u128, String> {
    metadata
        .modified()
        .map_err(|_| "mem_mail_usage_read_failed".to_string())?
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .map_err(|_| "mem_mail_usage_read_failed".to_string())
}

fn mem_mail_references(state: &AppState) -> Result<HashSet<String>, String> {
    let sessions_dir = current_session_store(state)?.sessions_dir();
    let entries = match std::fs::read_dir(sessions_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HashSet::new());
        }
        Err(_) => return Err("mem_mail_reference_scan_failed".to_string()),
    };
    let mut references = HashSet::new();
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_reference_scan_failed".to_string())?;
        if !entry
            .file_type()
            .map_err(|_| "mem_mail_reference_scan_failed".to_string())?
            .is_dir()
        {
            continue;
        }
        let path = entry.path().join("mailbox.json");
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("mem_mail_reference_scan_failed".to_string()),
        };
        // A malformed index fails closed: without its references, reclamation
        // cannot prove that a body is unreachable.
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| "mem_mail_reference_parse_failed".to_string())?;
        let Some(mailbox_name) = value.get("mailbox_name").and_then(Value::as_str) else {
            return Err("mem_mail_reference_parse_failed".to_string());
        };
        if mailbox_name.is_empty() {
            return Err("mem_mail_reference_parse_failed".to_string());
        }
        if let Some(entries) = value.get("entries") {
            let entries = entries
                .as_array()
                .ok_or_else(|| "mem_mail_reference_parse_failed".to_string())?;
            for entry in entries {
                let Some(entry) = entry.as_object() else {
                    return Err("mem_mail_reference_parse_failed".to_string());
                };
                let id = entry
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| "mem_mail_reference_parse_failed".to_string())?;
                let direction = entry
                    .get("dir")
                    .and_then(Value::as_str)
                    .filter(|dir| matches!(*dir, "in" | "out"))
                    .ok_or_else(|| "mem_mail_reference_parse_failed".to_string())?;
                for key in ["peer", "state"] {
                    if entry.get(key).and_then(Value::as_str).is_none() {
                        return Err("mem_mail_reference_parse_failed".to_string());
                    }
                }
                if entry.get("created_at_ms").and_then(Value::as_u64).is_none()
                    || entry.get("notified").and_then(Value::as_bool).is_none()
                    || entry.get("receipt_sent").and_then(Value::as_bool).is_none()
                    || entry
                        .get("resp_timeout_secs")
                        .and_then(Value::as_i64)
                        .is_none()
                {
                    return Err("mem_mail_reference_parse_failed".to_string());
                }
                let _ = direction;
                references.insert(id.to_string());
            }
        } else {
            // Startup and lazy migration can overlap maintenance. Legacy
            // indexes still provide authoritative liveness evidence.
            if value.get("mails").is_none() && value.get("sent").is_none() {
                return Err("mem_mail_reference_parse_failed".to_string());
            }
            for key in ["mails", "sent"] {
                let Some(mails) = value.get(key) else {
                    continue;
                };
                let mails = mails
                    .as_array()
                    .ok_or_else(|| "mem_mail_reference_parse_failed".to_string())?;
                for mail in mails {
                    let Some(mail) = mail.as_object() else {
                        return Err("mem_mail_reference_parse_failed".to_string());
                    };
                    let id = mail
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| "mem_mail_reference_parse_failed".to_string())?;
                    let peer_key = if key == "mails" { "from" } else { "to" };
                    if mail.get(peer_key).and_then(Value::as_str).is_none()
                        || mail.get("msg").and_then(Value::as_str).is_none()
                        || mail.get("created_at_ms").and_then(Value::as_u64).is_none()
                    {
                        return Err("mem_mail_reference_parse_failed".to_string());
                    }
                    if key == "mails" && mail.get("kind").and_then(Value::as_str) == Some("receipt")
                    {
                        continue;
                    }
                    references.insert(id.to_string());
                }
            }
        }
    }
    Ok(references)
}

/// Deletes the oldest archived mail blocks (ordered by archive time) until the
/// requested byte and file targets are met, then drops the matching entries
/// from every mailbox index. Unlike orphan reclamation this also evicts blocks
/// that are still referenced: the mailbox budget is rolling, so an old block
/// always yields to a newly arriving one instead of the new mail being refused.
/// Caller holds mem_mail_runtime.io_lock.
fn evict_oldest_mem_mail_locked(
    state: &AppState,
    dir: &Path,
    bytes_to_free: u64,
    files_to_free: u64,
) -> Result<(u64, u64), String> {
    if bytes_to_free == 0 && files_to_free == 0 {
        return Ok((0, 0));
    }
    let references = mem_mail_references(state)?;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(_) => return Err("mem_mail_usage_read_failed".to_string()),
    };
    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !name.starts_with("mail_") || !name.ends_with(".json") {
            continue;
        }
        if !entry
            .file_type()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?
            .is_file()
        {
            continue;
        }
        let id = name
            .strip_prefix("mail_")
            .and_then(|name| name.strip_suffix(".json"))
            .unwrap_or("");
        // Bodies that are not indexed yet are handled by the grace-protected
        // orphan pass; eviction only removes established blocks.
        if id.is_empty() || !references.contains(id) {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        candidates.push((
            file_modified_ms(&metadata)?,
            id.to_string(),
            path,
            metadata.len(),
        ));
    }
    candidates.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut evicted = HashSet::new();
    let mut freed_bytes = 0_u64;
    let mut freed_files = 0_u64;
    for (_, id, path, bytes) in candidates {
        if freed_bytes >= bytes_to_free && freed_files >= files_to_free {
            break;
        }
        std::fs::remove_file(&path).map_err(|_| "mem_mail_reclaim_failed".to_string())?;
        evicted.insert(id);
        freed_bytes = freed_bytes.saturating_add(bytes);
        freed_files = freed_files.saturating_add(1);
    }
    if evicted.is_empty() {
        return Ok((0, 0));
    }
    drop_mem_mail_index_entries(state, &evicted)?;
    if let Ok(mut pending) = state.mem_mail_runtime.evicted_ids.lock() {
        pending.extend(evicted.iter().cloned());
        // The notification set only bridges one tick; bound it defensively so a
        // stopped scheduler cannot grow it without limit.
        if pending.len() > 64 * 1024 {
            pending.clear();
        }
    }
    refresh_mem_mail_usage(state, dir)?;
    state
        .mem_mail_runtime
        .reclaimed_files
        .fetch_add(freed_files, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .reclaimed_bytes
        .fetch_add(freed_bytes, Ordering::Relaxed);
    Ok((freed_bytes, freed_files))
}

/// Drops index entries whose body block has been evicted. Every mailbox index
/// in this MEM is reconciled in one pass so a deleted block cannot stay visible
/// in a session that is not currently ticking.
fn drop_mem_mail_index_entries(state: &AppState, ids: &HashSet<String>) -> Result<(), String> {
    let sessions_dir = current_session_store(state)?.sessions_dir();
    let entries = match std::fs::read_dir(sessions_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("mem_mail_reference_scan_failed".to_string()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_reference_scan_failed".to_string())?;
        if !entry
            .file_type()
            .map_err(|_| "mem_mail_reference_scan_failed".to_string())?
            .is_dir()
        {
            continue;
        }
        let path = entry.path().join("mailbox.json");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("mem_mail_reference_scan_failed".to_string()),
        };
        let mut value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "mem_mail_reference_parse_failed".to_string())?;
        let mut changed = false;
        for key in ["entries", "mails", "sent"] {
            let Some(items) = value.get_mut(key).and_then(Value::as_array_mut) else {
                continue;
            };
            let before = items.len();
            items.retain(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !ids.contains(id))
            });
            changed |= items.len() != before;
        }
        if !changed {
            continue;
        }
        let encoded = serde_json::to_vec_pretty(&value)
            .map_err(|_| "mailbox_state_serialize_failed".to_string())?;
        agent_core::atomic_write_file(&path, &encoded)
            .map_err(|_| "mailbox_state_write_failed".to_string())?;
        if let Ok(mut cache) = state.mailbox_state_cache.lock() {
            cache.remove(&path);
        }
    }
    Ok(())
}

/// Caller holds mem_mail_runtime.io_lock. Reconcile usage from disk on every
/// run so out-of-band file changes cannot make the cached budget drift.
fn maintain_mem_mail_locked(
    state: &AppState,
    dir: &Path,
    now_ms: u128,
) -> Result<MemMailMaintenanceReport, String> {
    let references = mem_mail_references(state)?;
    let mut report = MemMailMaintenanceReport::default();
    let mut candidates = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            refresh_mem_mail_usage(state, dir)?;
            return Ok(report);
        }
        Err(_) => return Err("mem_mail_usage_read_failed".to_string()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !name.starts_with("mail_") || !name.ends_with(".json") {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        if !file_type.is_file() {
            return Err("mem_mail_usage_read_failed".to_string());
        }
        let metadata = entry
            .metadata()
            .map_err(|_| "mem_mail_usage_read_failed".to_string())?;
        report.usage_files = report.usage_files.saturating_add(1);
        report.usage_bytes = report.usage_bytes.saturating_add(metadata.len());
        let id = name
            .strip_prefix("mail_")
            .and_then(|name| name.strip_suffix(".json"))
            .unwrap_or("");
        if references.contains(id) {
            report.referenced_files += 1;
        } else {
            report.orphan_files += 1;
            candidates.push((file_modified_ms(&metadata)?, path, metadata.len()));
        }
    }
    candidates.sort_by_key(|(modified_ms, _, _)| *modified_ms);
    let grace_ms = mem_mail_orphan_grace_ms();
    for (modified_ms, path, bytes) in candidates {
        if now_ms.saturating_sub(modified_ms) < grace_ms {
            continue;
        }
        std::fs::remove_file(path).map_err(|_| "mem_mail_reclaim_failed".to_string())?;
        report.reclaimed_files = report.reclaimed_files.saturating_add(1);
        report.reclaimed_bytes = report.reclaimed_bytes.saturating_add(bytes);
        report.usage_files = report.usage_files.saturating_sub(1);
        report.usage_bytes = report.usage_bytes.saturating_sub(bytes);
    }
    let index_bytes = mem_mail_index_usage(state)?;
    let budget = mem_mail_max_bytes_for(state)?;
    let file_budget = mem_mail_max_files();
    // The index is not evictable, so byte pressure only triggers block
    // eviction when the index alone can still fit under the budget.
    let over_bytes = if index_bytes >= budget {
        0
    } else {
        report
            .usage_bytes
            .saturating_add(index_bytes)
            .saturating_sub(budget)
    };
    let over_files = report.usage_files.saturating_sub(file_budget);
    if over_bytes > 0 || over_files > 0 {
        let (freed_bytes, freed_files) =
            evict_oldest_mem_mail_locked(state, dir, over_bytes, over_files)?;
        report.evicted_files = freed_files;
        report.evicted_bytes = freed_bytes;
        report.reclaimed_files = report.reclaimed_files.saturating_add(freed_files);
        report.reclaimed_bytes = report.reclaimed_bytes.saturating_add(freed_bytes);
        report.usage_files = report.usage_files.saturating_sub(freed_files);
        report.usage_bytes = report.usage_bytes.saturating_sub(freed_bytes);
    }
    refresh_mem_mail_usage(state, dir)?;
    state
        .mem_mail_runtime
        .maintenance_runs
        .fetch_add(1, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .reclaimed_files
        .fetch_add(report.reclaimed_files, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .reclaimed_bytes
        .fetch_add(report.reclaimed_bytes, Ordering::Relaxed);
    Ok(report)
}

/// Drains block ids evicted since the previous mailbox tick so an already
/// loaded mailbox can drop entries whose body block is gone.
fn take_evicted_mem_mail_ids(state: &AppState) -> HashSet<String> {
    state
        .mem_mail_runtime
        .evicted_ids
        .lock()
        .map(|mut pending| std::mem::take(&mut *pending))
        .unwrap_or_default()
}

fn maybe_maintain_mem_mail(state: &AppState, now_ms: u128) {
    let due = state
        .mem_mail_runtime
        .next_maintenance_ms
        .load(Ordering::Relaxed);
    if (now_ms as u64) < due {
        return;
    }
    let Ok(_io_guard) = state.mem_mail_runtime.io_lock.try_lock() else {
        return;
    };
    state.mem_mail_runtime.next_maintenance_ms.store(
        (now_ms as u64).saturating_add(MEM_MAIL_MAINTENANCE_INTERVAL_MS),
        Ordering::Relaxed,
    );
    let Ok(dir) = mem_mail_dir(state) else {
        return;
    };
    let verbose = env_flag("TIMEM_MAILBOX_MAINTENANCE_LOG");
    match maintain_mem_mail_locked(state, &dir, now_ms) {
        Ok(report) if mailbox_maintenance_should_log(verbose) => eprintln!(
            "[timem_web_mailbox_maintenance] maintenance_runs={} referenced_files={} orphan_files={} reclaimed_files={} reclaimed_bytes={} usage_files={} usage_bytes={} budget_files={} budget_bytes={} capacity_rejections={} index_loads={} index_saves={} body_reads={} body_writes={}",
            state.mem_mail_runtime.maintenance_runs.load(Ordering::Relaxed),
            report.referenced_files,
            report.orphan_files,
            report.reclaimed_files,
            report.reclaimed_bytes,
            report.usage_files,
            report.usage_bytes,
            mem_mail_max_files(),
            mem_mail_max_bytes_for(state).unwrap_or(mem_mail_max_bytes()),
            state.mem_mail_runtime.capacity_rejections.load(Ordering::Relaxed),
            state.mem_mail_runtime.index_loads.load(Ordering::Relaxed),
            state.mem_mail_runtime.index_saves.load(Ordering::Relaxed),
            state.mem_mail_runtime.body_reads.load(Ordering::Relaxed),
            state.mem_mail_runtime.body_writes.load(Ordering::Relaxed)
        ),
        Ok(_) => {}
        Err(error) => eprintln!("[timem_web_warning] mailbox_maintenance_failed reason={error}"),
    }
}

fn store_mem_mail_with_budget(
    state: &AppState,
    mail: &MemMail,
    enforce_budget: bool,
) -> Result<(), String> {
    let dir = mem_mail_dir(state)?;
    let _io_guard = state
        .mem_mail_runtime
        .io_lock
        .lock()
        .map_err(|_| "mem_mail_runtime_poisoned")?;
    ensure_mem_mail_usage(state, &dir)?;
    let path = mem_mail_path_in_dir(&dir, &mail.id);
    if path.exists() {
        return match load_mem_mail(state, &mail.id) {
            Ok(mut existing) => {
                // A group spool envelope addresses one member, whereas the shared
                // MEM body may have been stored by a different member first.
                if existing.recipients.len() > 1
                    && existing.recipients.contains(&existing.to)
                    && existing.recipients.contains(&mail.to)
                {
                    existing.to.clone_from(&mail.to);
                }
                if existing == *mail {
                    Ok(())
                } else {
                    Err("mem_mail_id_conflict".to_string())
                }
            }
            _ => Err("mem_mail_id_conflict".to_string()),
        };
    }
    let bytes =
        serde_json::to_vec_pretty(mail).map_err(|_| "mem_mail_serialize_failed".to_string())?;
    let budget = mem_mail_max_bytes_for(state)?;
    let file_budget = mem_mail_max_files();
    let mut usage = state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed);
    let mut files = state.mem_mail_runtime.usage_files.load(Ordering::Relaxed);
    if enforce_budget && (usage.saturating_add(bytes.len() as u64) > budget || files >= file_budget)
    {
        // Do not rescan every session for every rejected envelope while the
        // budget remains full. Fresh bodies are grace-protected until their
        // index is saved; a later pass can reclaim newly orphaned history.
        let now = now_ms();
        let due = state
            .mem_mail_runtime
            .next_capacity_maintenance_ms
            .load(Ordering::Relaxed);
        if (now as u64) >= due {
            state.mem_mail_runtime.next_capacity_maintenance_ms.store(
                (now as u64).saturating_add(MEM_MAIL_CAPACITY_MAINTENANCE_INTERVAL_MS),
                Ordering::Relaxed,
            );
            maintain_mem_mail_locked(state, &dir, now)?;
            usage = state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed);
            files = state.mem_mail_runtime.usage_files.load(Ordering::Relaxed);
        }
    }
    // Mail storage is a transfer channel, not a second copy of conversation
    // history. Judging it against the conversation-history budget let a long
    // running session block every mailbox send while the history that caused
    // the overflow kept growing untouched. The mailbox therefore answers only
    // to its own budget, and exhausting that budget reclaims space instead of
    // refusing the new mail.
    let mailbox_full = |usage: u64, files: u64| -> Result<bool, String> {
        Ok(files >= file_budget
            || usage
                .saturating_add(mem_mail_index_usage(state)?)
                .saturating_add(bytes.len() as u64)
                > budget)
    };
    if enforce_budget && mailbox_full(usage, files)? {
        let _ = maintain_mem_mail_locked(state, &dir, now_ms());
        usage = state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed);
        files = state.mem_mail_runtime.usage_files.load(Ordering::Relaxed);
        if mailbox_full(usage, files)? {
            // Reclaim exactly the room this body needs from the oldest blocks.
            let index_bytes = mem_mail_index_usage(state)?;
            let need_bytes = usage
                .saturating_add(index_bytes)
                .saturating_add(bytes.len() as u64)
                .saturating_sub(budget);
            let need_files = if files >= file_budget {
                files.saturating_sub(file_budget).saturating_add(1)
            } else {
                0
            };
            let _ = evict_oldest_mem_mail_locked(state, &dir, need_bytes, need_files);
            usage = state.mem_mail_runtime.usage_bytes.load(Ordering::Relaxed);
            files = state.mem_mail_runtime.usage_files.load(Ordering::Relaxed);
        }
        if mailbox_full(usage, files)? {
            state
                .mem_mail_runtime
                .capacity_rejections
                .fetch_add(1, Ordering::Relaxed);
            eprintln!(
                "[timem_web_warning] mailbox_capacity_backpressure mail_id={:?} usage_files={} usage_bytes={} requested_bytes={} budget_files={} budget_bytes={}",
                mail.id,
                files,
                usage,
                bytes.len(),
                file_budget,
                budget
            );
            return Err("mem_mail_capacity_exceeded".to_string());
        }
    }
    std::fs::create_dir_all(&dir).map_err(|_| "mem_mail_dir_create_failed".to_string())?;
    agent_core::atomic_write_file(&path, &bytes)
        .map_err(|_| "mem_mail_write_failed".to_string())?;
    state
        .mem_mail_runtime
        .usage_bytes
        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .usage_files
        .fetch_add(1, Ordering::Relaxed);
    state
        .mem_mail_runtime
        .body_writes
        .fetch_add(1, Ordering::Relaxed);
    Ok(())
}

fn store_mem_mail(state: &AppState, mail: &MemMail) -> Result<(), String> {
    store_mem_mail_with_budget(state, mail, true)
}

fn load_mem_mail_from_dir(dir: &Path, id: &str) -> Result<MemMail, String> {
    let bytes = std::fs::read(mem_mail_path_in_dir(dir, id))
        .map_err(|_| "mem_mail_read_failed".to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "mem_mail_parse_failed".to_string())
}

fn load_mem_mail(state: &AppState, id: &str) -> Result<MemMail, String> {
    let mail = load_mem_mail_from_dir(&mem_mail_dir(state)?, id)?;
    state
        .mem_mail_runtime
        .body_reads
        .fetch_add(1, Ordering::Relaxed);
    Ok(mail)
}

fn entry_mem_mail(
    state: &AppState,
    dir: &Path,
    mailbox_name: &str,
    entry: &MailboxEntry,
) -> MemMail {
    load_mem_mail_from_dir(dir, &entry.id)
        .inspect(|_| {
            state
                .mem_mail_runtime
                .body_reads
                .fetch_add(1, Ordering::Relaxed);
        })
        .unwrap_or_else(|_| MemMail {
            id: entry.id.clone(),
            from: if entry.dir == "in" {
                entry.peer.clone()
            } else {
                mailbox_name.to_string()
            },
            to: if entry.dir == "in" {
                mailbox_name.to_string()
            } else {
                entry.peer.clone()
            },
            msg: format!("[mail body unavailable: {}]", entry.id),
            created_at_ms: entry.created_at_ms,
            recipients: entry.recipients.clone(),
            silent: false,
        })
}

fn mailbox_snapshot(state: &AppState, mailbox: &MailboxState) -> MailboxSnapshot {
    let mut mails = Vec::new();
    let mut sent = Vec::new();
    let mut unread = 0;
    let dir = mem_mail_dir(state).unwrap_or_default();
    for entry in &mailbox.entries {
        let mail = entry_mem_mail(state, &dir, &mailbox.mailbox_name, entry);
        if entry.dir == "in" {
            if entry.state != "read" {
                unread += 1;
            }
            mails.push(WebMailboxMail {
                id: entry.id.clone(),
                from: mail.from,
                msg: mail.msg,
                created_at_ms: entry.created_at_ms,
                queue_timeout_secs: default_queue_timeout(),
                kind: default_mail_kind(),
                receipt_for: None,
                delivered: entry.state == "read",
                read: entry.state == "read",
                receipt_sent: entry.receipt_sent,
            });
        } else {
            sent.push(SentMail {
                id: entry.id.clone(),
                to: mail.to,
                msg: mail.msg,
                created_at_ms: entry.created_at_ms,
                status: entry.state.clone(),
                resp_timeout_secs: entry.resp_timeout_secs,
                notified: entry.notified,
                recipients: entry.recipients.clone(),
            });
        }
    }
    MailboxSnapshot {
        mailbox_name: mailbox.mailbox_name.clone(),
        mails,
        sent,
        unread,
    }
}

/// Upper bound for each persisted index direction. Bodies remain in the
/// global mail ledger even after an index entry is pruned.
const MAILBOX_LIST_LIMIT: usize = 200;
const MAILBOX_MAX_MSG_BYTES: usize = 64 * 1024;

fn prune_mailbox_entries(entries: &mut Vec<MailboxEntry>) -> bool {
    let before = entries.len();
    for direction in ["in", "out"] {
        let mut excess = entries
            .iter()
            .filter(|entry| entry.dir == direction)
            .count()
            .saturating_sub(MAILBOX_LIST_LIMIT);
        if excess == 0 {
            continue;
        }
        // Entries are append-ordered, so one retain pass removes the oldest
        // settled history while preserving every pending delivery receipt or
        // terminal notice. No Vec::remove loop and no quadratic shifting.
        entries.retain(|entry| {
            if excess == 0 || entry.dir != direction {
                return true;
            }
            let removable = if direction == "in" {
                entry.state == "read" && entry.receipt_sent
            } else {
                entry.state != "sent" && entry.notified
            };
            if removable {
                excess -= 1;
                false
            } else {
                true
            }
        });
    }
    before != entries.len()
}

fn mailbox_state_path(state: &AppState, session_id: &str) -> Result<PathBuf, String> {
    let store = current_session_store(state)?;
    let metadata = store.metadata_path_for_session(session_id);
    metadata
        .parent()
        .map(|parent| parent.join("mailbox.json"))
        .ok_or_else(|| "mailbox_path_invalid".to_string())
}

/// Persistent work file of a session: lives next to the session metadata
/// in its mem storage and holds the guidance, plans, and progress of
/// durable, complex work assigned to this session.
fn session_work_file_path(state: &AppState, session_id: &str) -> Result<PathBuf, String> {
    let store = current_session_store(state)?;
    let metadata = store.metadata_path_for_session(session_id);
    metadata
        .parent()
        .map(|parent| parent.join("Timem.md"))
        .ok_or_else(|| "session_work_file_path_invalid".to_string())
}

fn is_compact_session_id(session_id: &str) -> bool {
    crate::mailbox::is_compact_mailbox_id(session_id)
}

fn mint_mailbox_name(session_id: &str) -> String {
    if is_compact_session_id(session_id) {
        format!("id_{session_id}")
    } else {
        crate::mailbox::acquire_mailbox_name(&crate::mailbox::mailbox_spool_root())
    }
}

fn migrate_legacy_mailbox_value(
    state: &AppState,
    value: &serde_json::Value,
    mailbox_name: String,
) -> Result<MailboxState, String> {
    let mut entries = Vec::new();
    for mail in value
        .get("mails")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        if mail.get("kind").and_then(serde_json::Value::as_str) == Some("receipt") {
            continue;
        }
        let legacy: WebMailboxMail = serde_json::from_value(mail.clone())
            .map_err(|_| "mailbox_legacy_mail_parse_failed".to_string())?;
        let id = store_migrated_mem_mail(
            state,
            &MemMail {
                id: legacy.id,
                from: legacy.from.clone(),
                to: mailbox_name.clone(),
                msg: legacy.msg,
                created_at_ms: legacy.created_at_ms,
                recipients: Vec::new(),
                silent: false,
            },
        )?;
        entries.push(MailboxEntry {
            id,
            dir: "in".to_string(),
            peer: legacy.from,
            created_at_ms: legacy.created_at_ms,
            state: if legacy.read { "read" } else { "queued" }.to_string(),
            notified: true,
            receipt_sent: legacy.receipt_sent,
            resp_timeout_secs: default_resp_timeout(),
            recipients: Vec::new(),
            silent: None,
        });
    }
    for mail in value
        .get("sent")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let legacy: SentMail = serde_json::from_value(mail.clone())
            .map_err(|_| "mailbox_legacy_sent_parse_failed".to_string())?;
        let id = store_migrated_mem_mail(
            state,
            &MemMail {
                id: legacy.id,
                from: mailbox_name.clone(),
                to: legacy.to.clone(),
                msg: legacy.msg,
                created_at_ms: legacy.created_at_ms,
                recipients: Vec::new(),
                silent: false,
            },
        )?;
        entries.push(MailboxEntry {
            id,
            dir: "out".to_string(),
            peer: legacy.to,
            created_at_ms: legacy.created_at_ms,
            state: legacy.status,
            notified: legacy.notified,
            receipt_sent: true,
            resp_timeout_secs: legacy.resp_timeout_secs,
            recipients: Vec::new(),
            silent: None,
        });
    }
    Ok(MailboxState {
        mailbox_name,
        entries,
    })
}

fn parse_mailbox_value(
    state: &AppState,
    value: &serde_json::Value,
) -> Result<MailboxState, String> {
    let mailbox_name = value
        .get("mailbox_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    if value.get("entries").is_some() {
        serde_json::from_value(value.clone()).map_err(|_| "mailbox_state_parse_failed".to_string())
    } else if value.get("mails").is_some() || value.get("sent").is_some() {
        migrate_legacy_mailbox_value(state, value, mailbox_name)
    } else {
        Err("mailbox_state_parse_failed".to_string())
    }
}

/// Loads the body-free index, migrating legacy envelopes before treating a
/// malformed file as corrupt. The spool remains derived, self-healing state.
fn load_mailbox_state(state: &AppState, session_id: &str) -> Result<MailboxState, String> {
    let path = mailbox_state_path(state, session_id)?;
    if let Ok(metadata) = std::fs::metadata(&path) {
        if let Ok(modified) = metadata.modified() {
            let cached = state
                .mailbox_state_cache
                .lock()
                .ok()
                .and_then(|cache| cache.get(&path).cloned())
                .filter(|cached| cached.modified == modified && cached.len == metadata.len());
            if let Some(cached) = cached {
                let _ = std::fs::create_dir_all(crate::mailbox::mailbox_spool_dir(
                    &crate::mailbox::mailbox_spool_root(),
                    &cached.mailbox.mailbox_name,
                ));
                return Ok(cached.mailbox);
            }
        }
    }
    if let Ok(bytes) = std::fs::read(&path) {
        state
            .mem_mail_runtime
            .index_loads
            .fetch_add(1, Ordering::Relaxed);
        let parsed = serde_json::from_slice::<serde_json::Value>(&bytes)
            .map_err(|_| "mailbox_state_parse_failed".to_string())
            .and_then(|value| parse_mailbox_value(state, &value));
        match parsed {
            Ok(mailbox) => {
                let was_legacy = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .is_some_and(|value| value.get("entries").is_none());
                if was_legacy {
                    save_mailbox_state_at(&path, &mailbox)?;
                }
                let _ = std::fs::create_dir_all(crate::mailbox::mailbox_spool_dir(
                    &crate::mailbox::mailbox_spool_root(),
                    &mailbox.mailbox_name,
                ));
                if mailbox
                    .entries
                    .iter()
                    .any(|entry| entry.dir != "in" && entry.dir != "out")
                {
                    return Err("mailbox_entry_direction_invalid".to_string());
                }
                cache_mailbox_state(state, &path, &mailbox);
                return Ok(mailbox);
            }
            Err(error) => {
                let was_legacy = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .is_some_and(|value| {
                        value.get("entries").is_none()
                            && (value.get("mails").is_some() || value.get("sent").is_some())
                    });
                if was_legacy {
                    return Err(error);
                }
                let backup = path.with_extension("json.corrupt");
                let _ = std::fs::rename(&path, &backup);
                eprintln!(
                    "[timem_web_warning] mailbox_state_corrupt backup={backup:?} reason={error}"
                );
            }
        }
    }
    let mailbox = MailboxState {
        mailbox_name: mint_mailbox_name(session_id),
        entries: Vec::new(),
    };
    std::fs::create_dir_all(crate::mailbox::mailbox_spool_dir(
        &crate::mailbox::mailbox_spool_root(),
        &mailbox.mailbox_name,
    ))
    .map_err(|_| "mailbox_spool_create_failed".to_string())?;
    save_mailbox_state_at(&path, &mailbox)?;
    cache_mailbox_state(state, &path, &mailbox);
    Ok(mailbox)
}

fn cache_mailbox_state(state: &AppState, path: &Path, mailbox: &MailboxState) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    let Ok(modified) = metadata.modified() else {
        return;
    };
    if let Ok(mut cache) = state.mailbox_state_cache.lock() {
        if cache.len() >= MAILBOX_STATE_CACHE_LIMIT && !cache.contains_key(path) {
            if let Some(oldest) = cache.keys().next().cloned() {
                cache.remove(&oldest);
            }
        }
        cache.insert(
            path.to_path_buf(),
            CachedMailboxState {
                modified,
                len: metadata.len(),
                mailbox: mailbox.clone(),
            },
        );
    }
}

fn save_mailbox_state_at(path: &Path, mailbox: &MailboxState) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(mailbox)
        .map_err(|_| "mailbox_state_serialize_failed".to_string())?;
    agent_core::atomic_write_file(path, &bytes)
        .map_err(|_| "mailbox_state_write_failed".to_string())
}

fn save_mailbox_state(
    state: &AppState,
    session_id: &str,
    mailbox: &MailboxState,
) -> Result<(), String> {
    let path = mailbox_state_path(state, session_id)?;
    save_mailbox_state_at(&path, mailbox)?;
    state
        .mem_mail_runtime
        .index_saves
        .fetch_add(1, Ordering::Relaxed);
    cache_mailbox_state(state, &path, mailbox);
    Ok(())
}

fn apply_mailbox_receipt_to_entry(
    sent: &mut MailboxEntry,
    receipt: &crate::mailbox::MailboxMail,
) -> bool {
    let from = crate::mailbox::normalize_mailbox_id(&receipt.from);
    let matches_peer = |peer: &str| crate::mailbox::normalize_mailbox_id(peer) == from;
    let addressed = if sent.recipients.is_empty() {
        matches_peer(&sent.peer)
    } else {
        sent.recipients.iter().any(|peer| matches_peer(peer))
    };
    if !addressed {
        return false;
    }
    let status = receipt.receipt_status.as_deref().unwrap_or("read");
    if !matches!(status, "read" | "timeout" | "discarded" | "failed") {
        return false;
    }
    let should_update = if status == "read" {
        sent.state != "read"
    } else {
        sent.state == "sent"
    };
    if !should_update {
        return false;
    }
    sent.state = status.to_string();
    sent.notified = false;
    true
}

#[cfg(test)]
fn apply_mailbox_receipt(
    mailbox: &mut MailboxState,
    receipt: &crate::mailbox::MailboxMail,
) -> bool {
    let Some(receipt_for) = receipt.receipt_for.as_deref() else {
        return false;
    };
    let Some(sent) = mailbox
        .entries
        .iter_mut()
        .find(|entry| entry.dir == "out" && entry.id == receipt_for)
    else {
        return false;
    };
    apply_mailbox_receipt_to_entry(sent, receipt)
}

/// The recipients a terminal notice names. The sender ledger stores group mail
/// as `first+N`; that is an index label, not an address, so notices name the
/// recorded recipients instead.
fn mailbox_notice_peers(sent: &MailboxEntry) -> String {
    if sent.recipients.is_empty() {
        sent.peer.clone()
    } else {
        sent.recipients.join(", ")
    }
}

fn mailbox_terminal_notice(sent: &MailboxEntry) -> Option<String> {
    if sent.notified || sent.dir != "out" {
        return None;
    }
    let peers = mailbox_notice_peers(sent);
    let text = match sent.state.as_str() {
        "read" if sent.recipients.len() > 1 => format!(
            "[mailbox] 群发邮件 {} 至少有一名收件方已接收；这不是全员回执",
            sent.id
        ),
        "read" => format!("[mailbox] 邮件 {} 已被 {} 读取", sent.id, peers),
        "timeout" => format!("[mailbox] 邮件 {} 未被 {} 读取（已读超时）", sent.id, peers),
        "discarded" => format!("[mailbox] 邮件 {} 被 {} 丢弃（未读取）", sent.id, peers),
        "failed" => format!("[mailbox] 邮件 {} 投递到 {} 失败", sent.id, peers),
        _ => return None,
    };
    Some(text)
}

const MAILBOX_SCHEDULER_INTERVAL: std::time::Duration = std::time::Duration::from_millis(600);

fn spawn_mailbox_scheduler(state: AppState) {
    tokio::spawn(async move {
        loop {
            let tick_state = state.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || mailbox_tick(&tick_state)).await
            {
                eprintln!("[timem_web_warning] mailbox_scheduler_stopped reason={error}");
                break;
            }
            sleep(MAILBOX_SCHEDULER_INTERVAL).await;
        }
    });
}

fn mailbox_receipt(
    mail_id: &str,
    from: &str,
    to: &str,
    status: &str,
) -> crate::mailbox::MailboxMail {
    crate::mailbox::MailboxMail {
        id: format!("receipt_{}_{}", std::process::id(), unique_web_id("mail")),
        from: from.to_string(),
        to: to.to_string(),
        msg: format!("mail {mail_id}: {status}"),
        created_at_ms: now_ms(),
        queue_timeout_secs: 0,
        resp_timeout_secs: -1,
        kind: "receipt".to_string(),
        receipt_for: Some(mail_id.to_string()),
        receipt_status: Some(status.to_string()),
        recipients: Vec::new(),
        silent: false,
    }
}

fn write_mailbox_receipt(mail_id: &str, from: &str, to: &str, status: &str) -> Result<(), String> {
    crate::mailbox::write_mail(
        &crate::mailbox::mailbox_spool_root(),
        &mailbox_receipt(mail_id, from, to, status),
    )
}

fn mailbox_deadline_reached(created_at_ms: u128, timeout_secs: i64, now: u128) -> bool {
    timeout_secs >= 0
        && now.saturating_sub(created_at_ms) >= (timeout_secs as u128).saturating_mul(1000)
}

/// Scans every live session's spool, persists bodies and indexes before
/// unlinking envelopes, then surfaces queued mail and terminal notices.
fn mailbox_tick(state: &AppState) {
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    let now = now_ms();
    maybe_maintain_mem_mail(state, now);
    let targets: Vec<String> = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        sessions
            .values()
            .filter(|session| !session.workers.is_empty())
            .map(|session| session.session_id.clone())
            .collect()
    };
    for session_id in targets {
        let Ok(_mutation) = state.mailbox_mutation.lock() else {
            eprintln!("[timem_web_warning] mailbox_mutation_poisoned");
            return;
        };
        let mut mailbox = match load_mailbox_state(state, &session_id) {
            Ok(mailbox) => mailbox,
            Err(error) => {
                eprintln!(
                    "[timem_web_warning] mailbox_state_load_failed session_id={session_id:?} reason={error}"
                );
                continue;
            }
        };
        let spool_dir = crate::mailbox::mailbox_spool_dir(
            &crate::mailbox::mailbox_spool_root(),
            &mailbox.mailbox_name,
        );
        let mut changed = false;
        let mut intake_paths = Vec::new();
        let mut known_ids: HashSet<String> = mailbox
            .entries
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        let outgoing_ids: HashMap<String, usize> = mailbox
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.dir == "out")
            .map(|(index, entry)| (entry.id.clone(), index))
            .collect();
        for (path, mail) in crate::mailbox::scan_mails(&spool_dir) {
            if crate::mailbox::normalize_mailbox_id(&mail.to)
                != crate::mailbox::normalize_mailbox_id(&mailbox.mailbox_name)
            {
                continue;
            }
            if mail.kind == "mail" && mail.msg.len() > MAILBOX_MAX_MSG_BYTES {
                eprintln!("[timem_web_warning] mailbox_intake_body_over_capacity");
                if crate::mailbox::mailbox_exists(&crate::mailbox::mailbox_spool_root(), &mail.from)
                    && write_mailbox_receipt(
                        &mail.id,
                        &mailbox.mailbox_name,
                        &mail.from,
                        "discarded",
                    )
                    .is_err()
                {
                    continue;
                }
                intake_paths.push(path);
                continue;
            }
            if mail.kind == "receipt" {
                if let Some(index) = mail
                    .receipt_for
                    .as_deref()
                    .and_then(|id| outgoing_ids.get(id).copied())
                {
                    changed |= apply_mailbox_receipt_to_entry(&mut mailbox.entries[index], &mail);
                }
            } else if !known_ids.contains(&mail.id) {
                let stored = store_mem_mail(
                    state,
                    &MemMail {
                        id: mail.id.clone(),
                        from: mail.from.clone(),
                        to: mail.to.clone(),
                        msg: mail.msg,
                        created_at_ms: mail.created_at_ms,
                        recipients: mail.recipients.clone(),
                        silent: mail.silent,
                    },
                );
                if let Err(error) = stored {
                    eprintln!(
                        "[timem_web_warning] mailbox_intake_body_save_failed session_id={session_id:?} mail_id={:?} reason={error}",
                        mail.id
                    );
                    // Keep the envelope: capacity pressure or an I/O failure
                    // must retry later rather than silently dropping mail.
                    continue;
                }
                known_ids.insert(mail.id.clone());
                mailbox.entries.push(MailboxEntry {
                    id: mail.id,
                    dir: "in".to_string(),
                    peer: mail.from.clone(),
                    created_at_ms: mail.created_at_ms,
                    state: "queued".to_string(),
                    notified: true,
                    receipt_sent: false,
                    resp_timeout_secs: default_resp_timeout(),
                    recipients: mail_thread_participants(
                        &mail.from,
                        &mail.recipients,
                        &mailbox.mailbox_name,
                    ),
                    silent: mail.silent.then_some(true),
                });
                changed = true;
            }
            intake_paths.push(path);
        }
        for sent in mailbox
            .entries
            .iter_mut()
            .filter(|entry| entry.dir == "out")
        {
            if sent.state == "sent"
                && mailbox_deadline_reached(sent.created_at_ms, sent.resp_timeout_secs, now)
            {
                sent.state = "timeout".to_string();
                sent.notified = false;
                changed = true;
            }
        }
        changed |= prune_mailbox_entries(&mut mailbox.entries);
        let evicted_ids = take_evicted_mem_mail_ids(state);
        if !evicted_ids.is_empty() {
            let before = mailbox.entries.len();
            mailbox
                .entries
                .retain(|entry| !evicted_ids.contains(&entry.id));
            changed |= mailbox.entries.len() != before;
        }
        if changed {
            if let Err(error) = save_mailbox_state(state, &session_id, &mailbox) {
                eprintln!(
                    "[timem_web_warning] mailbox_state_save_failed session_id={session_id:?} reason={error}"
                );
                continue;
            }
        }
        let intake_changed = changed;
        changed = false;
        for path in intake_paths {
            // Save precedes unlink. A crash replays envelopes and the id set
            // deduplicates intake without duplicate bodies or entries.
            let _ = std::fs::remove_file(path);
        }

        // Deliver in-place, then persist all read transitions before writing
        // any corresponding receipt. This preserves the crash guarantee while
        // requiring only one read-state save for the entire burst.
        let self_name = mailbox.mailbox_name.clone();
        for index in 0..mailbox.entries.len() {
            if mailbox.entries[index].dir != "in" || mailbox.entries[index].state != "queued" {
                continue;
            }
            let entry = &mailbox.entries[index];
            let mail = match load_mem_mail(state, &entry.id) {
                Ok(mail) => mail,
                Err(error) => {
                    eprintln!(
                        "[timem_web_warning] mailbox_delivery_body_load_failed session_id={session_id:?} mail_id={:?} reason={error}",
                        entry.id
                    );
                    continue;
                }
            };
            let prompt = incoming_mail_prompt(&self_name, &mail);
            // A silent group mail stays silent only if this reader is not
            // mentioned; `@id_x` must match the whole token so `id_abc`
            // never wakes `id_abcd`. Mentioned readers are woken normally.
            let silent = mailbox.entries[index].silent == Some(true)
                && !mail_mentions_all(&mail.msg)
                && !mail_mentions_any_form(&mail.msg, &self_name);
            let delivered = if silent {
                primary_worker_handle(state, &session_id)
                    .and_then(|worker| worker.queue_runtime_note(prompt))
                    .is_ok()
            } else {
                deliver_incoming_mail_with_card(
                    state,
                    &session_id,
                    &prompt,
                    &self_name,
                    &mail.from,
                    &mail.id,
                )
                .is_ok()
            };
            if delivered {
                mailbox.entries[index].state = "read".to_string();
                mailbox.entries[index].silent = None;
                changed = true;
            }
        }
        if changed {
            if let Err(error) = save_mailbox_state(state, &session_id, &mailbox) {
                eprintln!(
                    "[timem_web_warning] mailbox_read_state_save_failed session_id={session_id:?} reason={error}"
                );
                // No receipts for these in-memory-only read transitions.
                continue;
            }
        }
        let delivery_changed = changed;
        changed = false;
        for index in 0..mailbox.entries.len() {
            let entry = &mailbox.entries[index];
            if entry.dir != "in" || entry.state != "read" || entry.receipt_sent {
                continue;
            }
            if write_mailbox_receipt(&entry.id, &self_name, &entry.peer, "read").is_ok() {
                mailbox.entries[index].receipt_sent = true;
                changed = true;
            }
        }
        // Mail ids folded into a send action result must not also surface as
        // a terminal notice (double delivery).
        let send_receipt_watched = |mail_id: &str| {
            state
                .mailbox_send_receipt_watch
                .lock()
                .map(|watch| watch.contains(&(session_id.clone(), mail_id.to_string())))
                .unwrap_or(false)
        };
        let notices: Vec<String> = mailbox
            .entries
            .iter()
            .filter(|entry| entry.dir == "out" && entry.state != "sent")
            .filter(|entry| !send_receipt_watched(&entry.id))
            .filter_map(mailbox_terminal_notice)
            .collect();
        if !notices.is_empty()
            && deliver_mailbox_prompt(state, &session_id, &notices.join("\n"), "mailbox_status")
                .is_ok()
        {
            for sent in mailbox
                .entries
                .iter_mut()
                .filter(|entry| entry.dir == "out" && entry.state != "sent" && !entry.notified)
                .filter(|entry| !send_receipt_watched(&entry.id))
            {
                sent.notified = true;
                changed = true;
            }
        }
        changed |= prune_mailbox_entries(&mut mailbox.entries);
        if changed {
            if let Err(error) = save_mailbox_state(state, &session_id, &mailbox) {
                eprintln!(
                    "[timem_web_warning] mailbox_state_save_failed session_id={session_id:?} reason={error}"
                );
                continue;
            }
        }
        if intake_changed || delivery_changed || changed {
            publish_semantic(
                state,
                WireEvent::MailboxUpdated {
                    session_id,
                    mailbox: mailbox_snapshot(state, &mailbox),
                },
            );
        }
    }
}

/// Mailbox delivery mirrors the timer immediate branch: an active turn
/// receives the prompt as a supplement; an idle session starts a fresh turn.
/// Outgoing card for one send the Host just performed. Recipient status comes
/// only from the per-recipient loop (`failed_recipients`) and the spool writes
/// that succeeded; `unresolved_team_members` never yields a card because the
/// whole send was refused before any recipient. `body` is `Some` only when the
/// send topic proved it came from the `mailbox` tool; `emit_content` forwards
/// and pre-`source` events get a card without a body. The entry joins the
/// turn that is active right now or is not shown at all: an out card is never
/// appended to a finished or "most recent" turn.
fn attach_outgoing_mail_card(
    state: &AppState,
    session_id: &str,
    sender_mailbox: &str,
    mail_id: &str,
    recipients: &[String],
    failed_recipients: &[String],
    body: Option<&str>,
) {
    let card = agent_core::session_store::StoredMailCard {
        version: 1,
        direction: agent_core::session_store::StoredMailDirection::Out,
        mail_id: mail_id.to_string(),
        sender: agent_core::session_store::StoredMailParty {
            id: sender_mailbox.to_string(),
            name: state.sessions.lock().ok().and_then(|sessions| {
                sessions
                    .get(session_id)
                    .map(|session| session.display_name.clone())
            }),
            status: agent_core::session_store::StoredMailStatus::Unknown,
        },
        recipients: recipients
            .iter()
            .map(|recipient| {
                let name = local_display_name_by_mailbox(state, recipient);
                agent_core::session_store::StoredMailParty {
                    id: recipient.clone(),
                    name,
                    status: if failed_recipients.contains(recipient) {
                        agent_core::session_store::StoredMailStatus::Failed
                    } else {
                        agent_core::session_store::StoredMailStatus::Accepted
                    },
                }
            })
            .collect(),
    };
    let text = body.unwrap_or_default().to_string();
    let entry_kind = if body.is_some() {
        "mailbox_out"
    } else {
        "mailbox_out_status"
    };
    // Display only: the card is appended to the active turn directly, never
    // queued as a model supplement (the model already wrote this mail). The
    // expected turn id pins it to the turn that was active when the card was
    // built, so a turn that finished in between leaves the card unshown.
    let active_turn_id = state.sessions.lock().ok().and_then(|sessions| {
        sessions
            .get(session_id)
            .and_then(current_turn_id)
            .map(str::to_string)
    });
    let appended = active_turn_id.and_then(|expected| {
        append_turn_user_entry_with_attachments_scoped(
            state,
            session_id,
            TurnUserEntryInput {
                kind: entry_kind,
                text,
                // Display-only card: `Some(&[])` selects no attachment. `None`
                // means "take every pending attachment" and would bind the
                // user's not-yet-sent composer files to the card and clear them.
                attachments: Vec::new(),
                attachment_ids: Some(&[]),
                command_id: None,
                worker_roles: Vec::new(),
                mail_card: Some(card),
            },
            Some(&expected),
        )
        .ok()
    });
    if let Some(turn) = appended {
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.to_string(),
                turn,
            },
        );
    } else {
        state.runtime_log.record(
            "mailbox_out_card_without_active_turn",
            json!({ "session_id": session_id, "mail_id": mail_id }),
        );
    }
}

/// Display name of the local Agent that owns `mailbox_name`, as the Host sees
/// it now. One lock, then at most one cached mailbox-state read per session
/// until the first hit; `None` for a cross-instance or deleted sender so the
/// interface shows the raw id instead of a guess. Never call it while holding
/// the sessions lock.
fn local_display_name_by_mailbox(state: &AppState, mailbox_name: &str) -> Option<String> {
    let bare = crate::mailbox::normalize_mailbox_id(mailbox_name);
    let session_ids: Vec<String> = {
        let sessions = state.sessions.lock().ok()?;
        sessions
            .values()
            .map(|session| session.session_id.clone())
            .collect()
    };
    for session_id in session_ids {
        if load_mailbox_state(state, &session_id)
            .ok()
            .is_some_and(|mailbox| {
                crate::mailbox::normalize_mailbox_id(&mailbox.mailbox_name) == bare
            })
        {
            let sessions = state.sessions.lock().ok()?;
            return sessions
                .get(&session_id)
                .map(|session| session.display_name.clone());
        }
    }
    None
}

/// The card for one incoming mail: the reader (this Agent) is the only
/// recipient whose delivery the Host performed, so it is the only `accepted`
/// party; the sender carries its display name snapshot. Nothing is inferred
/// from the thread list or the body.
fn incoming_mail_card(
    state: &AppState,
    session_id: &str,
    self_name: &str,
    sender_id: &str,
    mail_id: &str,
) -> agent_core::session_store::StoredMailCard {
    let self_display = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| session.display_name.clone())
        })
        .filter(|_| !self_name.is_empty());
    let sender_name = if sender_id.is_empty() {
        None
    } else {
        local_display_name_by_mailbox(state, sender_id)
    };
    agent_core::session_store::StoredMailCard {
        version: 1,
        direction: agent_core::session_store::StoredMailDirection::In,
        mail_id: mail_id.to_string(),
        sender: agent_core::session_store::StoredMailParty {
            id: sender_id.to_string(),
            name: sender_name,
            status: agent_core::session_store::StoredMailStatus::Unknown,
        },
        recipients: vec![agent_core::session_store::StoredMailParty {
            id: self_name.to_string(),
            name: self_display,
            status: agent_core::session_store::StoredMailStatus::Accepted,
        }],
    }
}

/// `deliver_mailbox_prompt` for one incoming mail whose identity the Host
/// holds; the card rides both the fresh-turn entry and the busy-turn
/// supplement, and its history record.
fn deliver_incoming_mail_with_card(
    state: &AppState,
    session_id: &str,
    text: &str,
    self_name: &str,
    sender_id: &str,
    mail_id: &str,
) -> Result<(), String> {
    let card = incoming_mail_card(state, session_id, self_name, sender_id, mail_id);
    let turn_active = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| current_turn_id(session).is_some())
        })
        .unwrap_or(false);
    if turn_active {
        // The busy supplement takes a clone: on refusal (turn just ended,
        // mailbox full) `card` is still owned here and rides the fresh turn.
        // `Some(&[])` never selects the user's pending composer attachments.
        if let Ok(Some(turn)) = try_append_turn_supplement_with_kind_and_mail_card(
            state,
            session_id,
            text.to_string(),
            Some(&[]),
            None,
            Vec::new(),
            "mailbox",
            Some(card.clone()),
        ) {
            publish_semantic(
                state,
                WireEvent::TurnUpdated {
                    session_id: session_id.to_string(),
                    turn,
                },
            );
            return Ok(());
        }
    }
    submit_turn_with_selected_attachments_and_kind_with_mail_card(
        state,
        session_id,
        text.to_string(),
        Some(&[]),
        None,
        Vec::new(),
        "mailbox",
        Some(card),
    )
    .map(|_| ())
}

fn deliver_mailbox_prompt(
    state: &AppState,
    session_id: &str,
    text: &str,
    entry_kind: &str,
) -> Result<(), String> {
    let turn_active = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| current_turn_id(session).is_some())
        })
        .unwrap_or(false);
    if turn_active {
        // Runtime-injected (mail, receipt) never carries the user's pending
        // composer attachments: `None` would mean "take them all".
        if let Ok(Some(turn)) = try_append_turn_supplement_with_kind(
            state,
            session_id,
            text.to_string(),
            Some(&[]),
            None,
            Vec::new(),
            entry_kind,
        ) {
            publish_semantic(
                state,
                WireEvent::TurnUpdated {
                    session_id: session_id.to_string(),
                    turn,
                },
            );
            return Ok(());
        }
    }
    submit_turn_with_selected_attachments_and_kind(
        state,
        session_id,
        text.to_string(),
        Some(&[]),
        None,
        Vec::new(),
        entry_kind,
    )
    .map(|_| ())
}

/// Reads a session's minted mailbox name without side effects: sessions that
/// never touched their mailbox are skipped (lookup must not mint addresses).
fn read_local_mailbox_name(state: &AppState, session_id: &str) -> Option<String> {
    let bytes = std::fs::read(mailbox_state_path(state, session_id).ok()?).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("mailbox_name")?
        .as_str()
        .map(std::string::ToString::to_string)
}

/// Loads the mailbox like `load_mailbox_state` and, when this call minted
/// the address, re-renders the roster of every teammate: the roster lists
/// peers by mailbox id, so a placeholder must not outlive the mint. The
/// minting Session's own worker gets its address through
/// `sync_worker_mailbox_name` on its next request.
fn load_mailbox_state_syncing_team(
    state: &AppState,
    session_id: &str,
) -> Result<MailboxState, String> {
    let before = read_local_mailbox_name(state, session_id);
    let mailbox = load_mailbox_state(state, session_id)?;
    if before.is_none() && mailbox.mailbox_name != "(no mailbox yet)" {
        let teammates = team_sync_targets(state, session_id, None);
        let _ = sync_team_rosters(state, &teammates);
    }
    Ok(mailbox)
}

/// Mirrors the Host-owned mailbox address into the worker so Core can restate
/// it once after a compaction or a context clear. Read-only: a session that
/// never used its mailbox is not minted here.
fn sync_worker_mailbox_name(
    state: &AppState,
    session_id: &str,
    worker: &CoreSessionWorkerHandle,
) -> Result<(), String> {
    let name = read_local_mailbox_name(state, session_id);
    worker.update_mailbox_name(name)
}

/// One peer in a Session's team roster.
pub(crate) struct SessionRosterEntry {
    pub display_name: String,
    pub mailbox: String,
    /// This peer is the team lead.
    pub is_lead: bool,
}

/// The Host-owned team roster for `session_id`: the team name and every
/// other member with its mailbox address. Members that never minted a
/// mailbox are listed with a placeholder so the model does not guess ids.
fn resident_team_for(state: &AppState, session_id: &str) -> Option<(String, bool)> {
    let (group_name, peers, self_is_lead) = {
        let sessions = state.sessions.lock().ok()?;
        let session = sessions.get(session_id)?;
        let group_id = session.group_id.clone()?;
        let (group_name, lead_session_id) = with_session_groups(state, |groups| {
            groups
                .iter()
                .find(|group| group.id == group_id)
                .map(|group| (group.name.clone(), group.lead_session_id.clone()))
        })??;
        let mut peers: Vec<SessionRosterEntry> = sessions
            .values()
            .filter(|peer| {
                peer.session_id != session_id && peer.group_id.as_deref() == Some(group_id.as_str())
            })
            .map(|peer| SessionRosterEntry {
                display_name: peer.display_name.clone(),
                mailbox: read_local_mailbox_name(state, &peer.session_id)
                    .unwrap_or_else(|| "(no mailbox yet)".to_string()),
                is_lead: lead_session_id.as_deref() == Some(peer.session_id.as_str()),
            })
            .collect();
        // The lead sorts first so the roster cap below can never cut it out
        // of a large team; the rest keep their display-name order.
        peers.sort_by(|a, b| {
            b.is_lead
                .cmp(&a.is_lead)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        let self_is_lead = lead_session_id.as_deref() == Some(session_id);
        (group_name, peers, self_is_lead)
    };
    Some((
        render_resident_team(&group_name, &peers, self_is_lead),
        self_is_lead,
    ))
}

/// Pushes the current roster of each listed Session's team into its primary
/// worker. Callers pass the moved Session plus every member of its old and
/// new team; a Session in no team clears the slot. Failures are reported,
/// never fatal: the roster is derived state and the next sync repairs it.
fn sync_team_rosters(state: &AppState, session_ids: &[String]) -> Result<(), String> {
    let mut first_error = None;
    for session_id in session_ids {
        let team = resident_team_for(state, session_id);
        // Membership defines both projections: the roster and the team-wide
        // prompt travel together so a moved member never keeps the old team's
        // prompt.
        let team_prompt = team_prompt_for(state, session_id);
        match primary_worker_handle(state, session_id).and_then(|worker| {
            let (team, self_is_lead) = team.unzip();
            worker.update_session_team(team, self_is_lead)?;
            worker.update_team_system_prompt(team_prompt.unwrap_or_default())
        }) {
            Ok(()) => {}
            Err(error) => {
                // A Session without a bound worker (just created, or being
                // torn down) has no Core to update; its roster arrives when
                // the worker binds. Only a real channel failure is reported.
                if matches!(
                    error.as_str(),
                    "session_not_found" | "session_worker_not_found"
                ) {
                    continue;
                }
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// A membership change (create into a team, move, delete, restore): the
/// lead of every affected team is reconciled first, so no lead that is no
/// longer a member survives into the rosters re-rendered below; then the
/// team list is published (the derived `needs_lead` changes with membership
/// even when no persisted field does), then the rosters. Failures of the
/// lead step are reported, never fatal; the next membership change repairs.
fn membership_changed(
    state: &AppState,
    session_ids: &[String],
    joined: Option<&str>,
) -> Result<(), String> {
    match reconcile_group_leads(state, joined) {
        Ok(_) => {}
        Err(error) => {
            eprintln!("[timem_web_warning] session_groups_lead_reconcile_failed: {error}");
        }
    }
    if let Err(error) = publish_groups_updated(state) {
        eprintln!("[timem_web_warning] session_groups_lead_publish_failed: {error}");
    }
    sync_team_rosters(state, session_ids)
}

/// Members of one team by id, for roster re-rendering after a Host-side
/// membership or team-name change.
fn group_members(state: &AppState, group_id: &str) -> Vec<String> {
    state
        .sessions
        .lock()
        .map(|sessions| {
            sessions
                .values()
                .filter(|peer| peer.group_id.as_deref() == Some(group_id))
                .map(|peer| peer.session_id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Every Session whose roster changes when `session_id` moves from `before`
/// to its current team: the Session itself plus every member of both teams
/// (`None` is Unsorted and has no roster). Must be called before the move
/// is applied only if `before` is passed explicitly; the current team is
/// read from the store.
fn team_sync_targets(state: &AppState, session_id: &str, before: Option<&str>) -> Vec<String> {
    let mut targets = vec![session_id.to_string()];
    if let Ok(sessions) = state.sessions.lock() {
        let after = sessions
            .get(session_id)
            .and_then(|session| session.group_id.clone());
        let affected: Vec<&str> = [before, after.as_deref()].into_iter().flatten().collect();
        if !affected.is_empty() {
            for peer in sessions.values() {
                let group = peer.group_id.as_deref();
                if peer.session_id != session_id
                    && group.is_some()
                    && affected.contains(&group.unwrap_or(""))
                {
                    targets.push(peer.session_id.clone());
                }
            }
        }
    }
    targets.sort();
    targets.dedup();
    targets
}

/// Mirrors this session's persistent work file path into the worker so the
/// Core can restate it after a compaction or a context clear.
fn sync_worker_session_work_file(
    state: &AppState,
    session_id: &str,
    worker: &CoreSessionWorkerHandle,
) -> Result<(), String> {
    let path = session_work_file_path(state, session_id)
        .map(|path| path.display().to_string())
        .ok();
    worker.update_session_work_file(path)
}

/// Resolves a mailbox name to a session of this very instance, if any.
/// Refreshes every Host-owned resident slot of this Session's primary worker
/// right before a model request: mailbox address, work file, and the team
/// roster (Host-rendered, re-read on every call). Called on every path that
/// starts or resumes a Core turn so no request runs with a stale roster.
fn refresh_worker_residents(
    state: &AppState,
    session_id: &str,
) -> Result<CoreSessionWorkerHandle, String> {
    let worker = primary_worker_handle(state, session_id)?;
    sync_worker_mailbox_name(state, session_id, &worker)?;
    sync_worker_session_work_file(state, session_id, &worker)?;
    let _ = sync_team_rosters(state, std::slice::from_ref(&session_id.to_string()));
    Ok(worker)
}

fn find_local_session_by_mailbox(state: &AppState, mailbox_name: &str) -> Option<String> {
    let session_ids: Vec<String> = {
        let sessions = state.sessions.lock().ok()?;
        sessions
            .values()
            .map(|session| session.session_id.clone())
            .collect()
    };
    let bare_recipient = crate::mailbox::normalize_mailbox_id(mailbox_name);
    session_ids.into_iter().find(|session_id| {
        read_local_mailbox_name(state, session_id)
            .map(|name| crate::mailbox::normalize_mailbox_id(&name))
            .as_deref()
            == Some(bare_recipient.as_str())
    })
}

/// The model-visible text of one incoming mail. Group mail names the whole
/// thread so the reader knows who else saw it and whom `reply` reaches.
fn incoming_mail_prompt(self_name: &str, mail: &MemMail) -> String {
    let thread = if mail.recipients.is_empty() {
        String::new()
    } else {
        let others: Vec<&str> = mail
            .recipients
            .iter()
            .map(String::as_str)
            .filter(|r| *r != self_name)
            .collect();
        if others.is_empty() {
            String::new()
        } else {
            format!(" (also sent to: {})", others.join(", "))
        }
    };
    format!("[mailbox] {} 发来 mail{}:\n{}", mail.from, thread, mail.msg)
}

/// In-process delivery for local recipients: no spool envelope or receipt is
/// created. Injection counts as read, matching the cross-instance intake.
/// `silent` is the mention policy: the mail is recorded as read and queued
/// as a runtime note for the reader's next request, but it does not wake an
/// idle Session. A non-silent mail keeps the historical behavior (supplement
/// into an active Turn, otherwise a fresh Turn).
fn deliver_local_mailbox_mail_with_policy(
    state: &AppState,
    recipient_session_id: &str,
    mail: &MemMail,
    silent: bool,
) -> Result<(), String> {
    let mailbox = load_mailbox_state(state, recipient_session_id)
        .map_err(|error| format!("recipient_mailbox_state_load_failed:{error}"))?;
    let self_name = mailbox.mailbox_name.clone();
    let prompt = incoming_mail_prompt(&self_name, mail);
    if silent {
        let worker = primary_worker_handle(state, recipient_session_id)?;
        worker
            .queue_runtime_note(prompt)
            .map_err(|error| format!("recipient_runtime_note_rejected:{error}"))?;
    } else {
        deliver_incoming_mail_with_card(
            state,
            recipient_session_id,
            &prompt,
            &self_name,
            &mail.from,
            &mail.id,
        )?;
    }
    let mailbox = {
        let mut mailbox = mailbox;
        mailbox.entries.push(MailboxEntry {
            id: mail.id.clone(),
            dir: "in".to_string(),
            peer: mail.from.clone(),
            created_at_ms: mail.created_at_ms,
            state: "read".to_string(),
            notified: true,
            receipt_sent: true,
            resp_timeout_secs: default_resp_timeout(),
            recipients: mail_thread_participants(&mail.from, &mail.recipients, &self_name),
            silent: None,
        });
        mailbox
    };
    if let Err(error) = save_mailbox_state(state, recipient_session_id, &mailbox) {
        eprintln!(
            "[timem_web_warning] mailbox_local_intake_save_failed session_id={recipient_session_id:?} reason={error}"
        );
        return Err(format!("recipient_mailbox_state_save_failed:{error}"));
    }
    publish_semantic(
        state,
        WireEvent::MailboxUpdated {
            session_id: recipient_session_id.to_string(),
            mailbox: mailbox_snapshot(state, &mailbox),
        },
    );
    Ok(())
}

/// Thread participants as seen by one reader: the sender plus every other
/// recipient, never the reader itself.
fn mail_thread_participants(from: &str, recipients: &[String], self_name: &str) -> Vec<String> {
    let mut thread = vec![from.to_string()];
    for recipient in recipients {
        if recipient != self_name && !thread.contains(recipient) {
            thread.push(recipient.clone());
        }
    }
    thread
}

fn write_mail_envelope(
    spool_root: &Path,
    mail: &MemMail,
    queue_timeout_secs: i64,
    resp_timeout_secs: i64,
) -> Result<(), String> {
    crate::mailbox::write_mail(
        spool_root,
        &crate::mailbox::MailboxMail {
            id: mail.id.clone(),
            from: mail.from.clone(),
            to: mail.to.clone(),
            msg: mail.msg.clone(),
            created_at_ms: mail.created_at_ms,
            queue_timeout_secs,
            resp_timeout_secs,
            kind: "mail".to_string(),
            receipt_for: None,
            receipt_status: None,
            recipients: mail.recipients.clone(),
            silent: mail.silent,
        },
    )
}

/// Per-recipient view of one group mail: same id and body, `to` is this
/// recipient. The envelope still names every recipient so the receiving
/// host records the whole thread for `reply`.
fn mail_for(recipient: &str, mail: &MemMail) -> MemMail {
    let mut view = mail.clone();
    view.to = recipient.to_string();
    view
}

/// `@id_x` mention of exactly `recipient` (a canonical id, so the match is
/// on the full token; `@id_abc` never matches `id_abcd`).
fn mail_mentions(body: &str, recipient: &str) -> bool {
    body.match_indices('@').any(|(index, _)| {
        let is_token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        let before = body[..index].chars().next_back();
        if before.is_some_and(|c| is_token(c) || c == '@') {
            return false;
        }
        body[index + 1..]
            .strip_prefix(recipient)
            .is_some_and(|rest| !recipient.is_empty() && !rest.chars().next().is_some_and(is_token))
    })
}

/// The same address written either way (`@id_x` or `@x`) names one reader.
fn mail_mentions_any_form(body: &str, address: &str) -> bool {
    mail_mentions(body, address)
        || mail_mentions(body, &crate::mailbox::normalize_mailbox_id(address))
}

/// `@all` wakes every recipient.
fn mail_mentions_all(body: &str) -> bool {
    mail_mentions(body, "all")
}

/// What the Host did with one mailbox send topic; the error (if any) is the
/// reason the tool reports instead of a delivery claim.
struct MailSendOutcome {
    mail_id: String,
    initially_read: bool,
    accepted_count: usize,
    failed_recipients: Vec<String>,
    unresolved_team_members: usize,
    error: Option<String>,
}

fn mailbox_send_refusal(
    state: &AppState,
    session_id: &str,
    sender_mailbox: &MailboxState,
    code: &str,
    reason: &str,
) -> MailSendOutcome {
    let created_at_ms = now_ms();
    let mail_id = crate::mailbox::generate_mail_id(
        &format!("{code}:{session_id}"),
        created_at_ms,
        &sender_mailbox.mailbox_name,
    );
    let mut ledger = sender_mailbox.clone();
    ledger.entries.push(MailboxEntry {
        id: mail_id.clone(),
        dir: "out".to_string(),
        peer: String::new(),
        created_at_ms,
        state: "failed".to_string(),
        notified: false,
        receipt_sent: true,
        resp_timeout_secs: agent_core::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS,
        recipients: Vec::new(),
        silent: None,
    });
    prune_mailbox_entries(&mut ledger.entries);
    if let Err(error) = save_mailbox_state(state, session_id, &ledger) {
        eprintln!(
            "[timem_web_warning] mailbox_sent_ledger_save_failed session_id={session_id:?} reason={error}"
        );
    }
    publish_semantic(
        state,
        WireEvent::MailboxUpdated {
            session_id: session_id.to_string(),
            mailbox: mailbox_snapshot(state, &ledger),
        },
    );
    MailSendOutcome {
        mail_id,
        initially_read: false,
        accepted_count: 0,
        failed_recipients: Vec::new(),
        unresolved_team_members: 0,
        error: Some(reason.to_string()),
    }
}

fn valid_mail_id(value: &str) -> bool {
    value.len() >= 6
        && value.len() <= 64
        && value.starts_with("mail_")
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Post-send wait for a fast read receipt. Configurable so tests can skip
/// the window (`TIMEM_MAILBOX_RECEIPT_WAIT_MS=0`) or shorten it.
fn mailbox_receipt_wait_ms() -> u64 {
    std::env::var("TIMEM_MAILBOX_RECEIPT_WAIT_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(2000)
}

fn handle_mailbox_send_topic(
    state: &AppState,
    session_id: &str,
    payload: &serde_json::Value,
) -> Option<MailSendOutcome> {
    let mutation = state.mailbox_mutation.lock().ok()?;
    // A first send mints the sender's address; teammates list it in their
    // roster, so the mint re-renders theirs before the send proceeds.
    let _ = load_mailbox_state_syncing_team(state, session_id);
    handle_mailbox_send_topic_with_mailbox(state, session_id, payload, mutation)
}

fn handle_mailbox_send_topic_with_mailbox(
    state: &AppState,
    session_id: &str,
    payload: &serde_json::Value,
    mutation: std::sync::MutexGuard<'_, ()>,
) -> Option<MailSendOutcome> {
    // Accept canonical id_ addresses plus legacy mb- and bare ids: normalize
    // first so one id keeps addressing the same session and spool resources.
    let msg = payload["msg"].as_str().unwrap_or("").to_string();
    let queue_timeout_secs = payload["queue_timeout_secs"]
        .as_i64()
        .or_else(|| payload["max_wait_secs"].as_i64())
        .unwrap_or(agent_core::host::MAILBOX_DEFAULT_QUEUE_TIMEOUT_SECS);
    let resp_timeout_secs = payload["resp_timeout_secs"]
        .as_i64()
        .unwrap_or(agent_core::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS);
    if msg.is_empty() {
        return None;
    }
    let audience = payload["audience"].as_str().unwrap_or("direct");
    let wakeup = payload["wakeup"].as_str().unwrap_or("all");
    // Only the `mailbox` tool's send carries a body the model wrote for the
    // recipient; `emit_content` forwards assembled content and an event
    // without the field predates the distinction. Either way: no card body.
    let explicit_tool_body = payload["source"].as_str() == Some("mailbox");
    let Ok(mut sender_mailbox) = load_mailbox_state(state, session_id) else {
        return None;
    };
    // Resolve the audience into canonical recipients. `team` is expanded here
    // because membership is Host-owned; the model never enumerates it.
    let mut unresolved_team_members = 0;
    let recipients: Vec<String> = match audience {
        "team" => {
            let members = state.sessions.lock().ok().and_then(|sessions| {
                let team = sessions.get(session_id)?.group_id.as_deref()?;
                Some(
                    sessions
                        .values()
                        .filter(|peer| {
                            peer.session_id != session_id && peer.group_id.as_deref() == Some(team)
                        })
                        .map(|peer| peer.session_id.clone())
                        .collect::<Vec<_>>(),
                )
            });
            let Some(members) = members else {
                return Some(mailbox_send_refusal(
                    state,
                    session_id,
                    &sender_mailbox,
                    "team_none",
                    "this Agent is not in a team, so there is no one to send to",
                ));
            };
            let mut peers = Vec::new();
            let mut minted = false;
            for member in members {
                let previous = read_local_mailbox_name(state, &member);
                match previous.as_ref().cloned().or_else(|| {
                    load_mailbox_state(state, &member)
                        .ok()
                        .map(|mailbox| mailbox.mailbox_name)
                }) {
                    Some(name) => {
                        minted |= previous.is_none();
                        peers.push(crate::mailbox::canonical_mailbox_id(&name));
                    }
                    None => unresolved_team_members += 1,
                }
            }
            if minted {
                let _ = sync_team_rosters(state, &team_sync_targets(state, session_id, None));
            }
            peers.sort();
            peers.dedup();
            if peers.is_empty() {
                return Some(mailbox_send_refusal(
                    state,
                    session_id,
                    &sender_mailbox,
                    "team_empty",
                    if unresolved_team_members == 0 {
                        "the team has no other member"
                    } else {
                        "no team member mailbox could be opened"
                    },
                ));
            }
            peers
        }
        _ => {
            let mut tos: Vec<String> = payload["recipients"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(single) = payload["to"].as_str() {
                tos.insert(0, single.to_string());
            }
            let mut canon: Vec<String> = Vec::new();
            for to in tos {
                let to = crate::mailbox::canonical_mailbox_id(&to);
                if !to.is_empty() && !canon.contains(&to) {
                    canon.push(to);
                }
            }
            canon
        }
    };
    // A direct send without a usable address is a caller error (no ledger
    // entry, as before). The oversized-body refusal below must still reach
    // the ledger, so `to` is allowed to be empty only on that path.
    let to = recipients.first().cloned().unwrap_or_default();
    // A send without a usable address is a caller error (no ledger entry, as
    // before) unless the body is over capacity: that refusal must still reach
    // the ledger. Every line below uses `to`, never `recipients[0]`.
    if recipients.is_empty() && msg.len() <= MAILBOX_MAX_MSG_BYTES {
        return None;
    }
    let spool_root = crate::mailbox::mailbox_spool_root();
    let mut msg = msg;
    let mut status = "sent";
    let msg_over_capacity = msg.len() > MAILBOX_MAX_MSG_BYTES;
    if msg_over_capacity {
        status = "failed";
        msg = format!("[refused oversized body: {} bytes]", msg.len());
    }

    let created_at_ms = now_ms();
    let mut delivery_failure: Option<String> = None;
    // The mailbox tool generates the id and reports it in its action result.
    // Topic delivery is asynchronous, so the Host must adopt that id instead of
    // minting a second one; otherwise later receipts name an id the model has
    // never seen. Older callers without an id keep the host-generated path.
    let provided_mail_id = payload["mail_id"]
        .as_str()
        .map(str::trim)
        .filter(|value| valid_mail_id(value))
        .map(str::to_string);
    let mut mail_id = provided_mail_id
        .clone()
        .unwrap_or_else(|| crate::mailbox::generate_mail_id(&msg, created_at_ms, &to));
    let mut unique = false;
    for _ in 0..8 {
        let taken = mem_mail_exists(state, &mail_id)
            || sender_mailbox
                .entries
                .iter()
                .any(|entry| entry.id == mail_id)
            || recipients
                .iter()
                .any(|to| crate::mailbox::spool_contains_mail(&spool_root, to, &mail_id));
        if !taken {
            unique = true;
            break;
        }
        if provided_mail_id.is_some() {
            break;
        }
        mail_id = crate::mailbox::generate_mail_id(&msg, created_at_ms, &to);
    }
    if !unique {
        if provided_mail_id.is_none() {
            eprintln!("[timem_web_warning] mailbox_send_failed to={to:?} reason=mail_id_collision");
            return Some(mailbox_send_refusal(
                state,
                session_id,
                &sender_mailbox,
                "id_collision",
                "the Host could not assign a unique mail id",
            ));
        }
        // Keep the caller's id so the failure notice matches the action result;
        // never fabricate a body or spool envelope under a duplicate id.
        status = "failed";
        delivery_failure = Some("the mail id was already taken".to_string());
    }
    // Watch the mail id before any delivery attempt: mailbox_tick must
    // suppress the terminal notice while this handler folds the receipt into
    // the action result.
    let watch_registered = if status == "sent" {
        if let Ok(mut watch) = state.mailbox_send_receipt_watch.lock() {
            watch.insert((session_id.to_string(), mail_id.clone()))
        } else {
            false
        }
    } else {
        false
    };
    // One body, one id, shared by every recipient: a thread stays one mail
    // (visible in `reply`) instead of N private copies.
    let silent = wakeup == "mention" && audience != "direct";
    // The tool body is moved into `MemMail`; capture the card text first so
    // the card never borrows a moved value.
    let card_body = explicit_tool_body.then(|| msg.clone());
    let mail = MemMail {
        id: mail_id.clone(),
        from: sender_mailbox.mailbox_name.clone(),
        to: to.clone(),
        msg,
        created_at_ms,
        recipients: recipients.clone(),
        silent,
    };
    let body_stored = if unique {
        match store_mem_mail(state, &mail) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("[timem_web_warning] mailbox_send_failed to={to:?} reason={error}");
                status = "failed";
                delivery_failure = Some("the mail could not be stored".to_string());
                false
            }
        }
    } else {
        false
    };
    let mut failed_recipients: Vec<String> = Vec::new();
    let mut read_recipients: Vec<String> = Vec::new();
    // True only when the per-recipient delivery loop ran: the out card's
    // per-recipient status is meaningful only for recipients that were tried.
    let mut delivery_attempted = false;
    if !body_stored {
        // Keep a terminal metadata entry so the sending session receives a
        // failure notice; no body or spool envelope is fabricated at capacity.
    } else if status != "sent" {
        // Refused before delivery (oversized body): nothing leaves the Host.
    } else {
        delivery_attempted = true;
        for recipient in &recipients {
            // A self-send would deliver through a second snapshot of this
            // mailbox, then overwrite that incoming entry with the outgoing one.
            if crate::mailbox::normalize_mailbox_id(recipient)
                == crate::mailbox::normalize_mailbox_id(&sender_mailbox.mailbox_name)
            {
                failed_recipients.push(recipient.clone());
                continue;
            }
            let local_recipient = find_local_session_by_mailbox(state, recipient);
            match local_recipient.as_deref() {
                Some(recipient_session_id) => {
                    let mentioned = wakeup == "all"
                        || mail_mentions_any_form(&mail.msg, recipient)
                        || mail_mentions_all(&mail.msg);
                    match deliver_local_mailbox_mail_with_policy(
                        state,
                        recipient_session_id,
                        &mail,
                        silent && !mentioned,
                    ) {
                        // A synchronous local hand-off counts as read only
                        // when the reader was actually woken; a silent
                        // delivery is parked for the reader's next request,
                        // so the sender must not be told it was consumed.
                        Ok(()) => {
                            if !silent || mentioned {
                                read_recipients.push(recipient.clone());
                            }
                        }
                        Err(reason) => {
                            eprintln!(
                                "[timem_web_warning] mailbox_local_delivery_deferred to={recipient:?} mail_id={mail_id:?} reason={reason}"
                            );
                            state.lifecycle_diagnostics.checkpoint(
                                "mailbox_local_delivery_deferred",
                                serde_json::json!({
                                    "to": recipient,
                                    "mail_id": &mail_id,
                                    "reason": &reason,
                                }),
                            );
                            // A deferred local hand-off (active turn ending,
                            // worker not ready, restart cwd decision pending)
                            // leaves the envelope spooled; the recipient's
                            // scheduler retries it instead of losing the mail.
                            if let Err(error) = write_mail_envelope(
                                &spool_root,
                                &mail_for(recipient, &mail),
                                queue_timeout_secs,
                                resp_timeout_secs,
                            ) {
                                eprintln!("[timem_web_warning] mailbox_send_failed to={recipient:?} reason={error}");
                                failed_recipients.push(recipient.clone());
                            }
                        }
                    }
                }
                None => {
                    if !crate::mailbox::mailbox_exists(&spool_root, recipient) {
                        failed_recipients.push(recipient.clone());
                    } else if let Err(error) = write_mail_envelope(
                        &spool_root,
                        &mail_for(recipient, &mail),
                        queue_timeout_secs,
                        resp_timeout_secs,
                    ) {
                        eprintln!("[timem_web_warning] mailbox_send_failed to={recipient:?} reason={error}");
                        failed_recipients.push(recipient.clone());
                    }
                }
            }
        }
        if !failed_recipients.is_empty() && failed_recipients.len() == recipients.len() {
            status = "failed";
            delivery_failure = Some(format!(
                "no recipient could be reached ({})",
                failed_recipients.join(", ")
            ));
        }
        // Ledger state for a multi-recipient mail is the best outcome across
        // recipients: `read` once any local recipient consumed it synchronously.
        if status != "failed" && !read_recipients.is_empty() {
            status = "read";
        }
    }
    let sender_ledger_peer = match recipients.as_slice() {
        [only] => only.clone(),
        [first, rest @ ..] => format!("{first}+{}", rest.len()),
        // Oversized refusal without any recipient: a terminal entry with no
        // peer, still naming the id so the failure notice matches the result.
        [] => String::new(),
    };
    sender_mailbox.entries.push(MailboxEntry {
        id: mail_id.clone(),
        dir: "out".to_string(),
        peer: sender_ledger_peer,
        created_at_ms,
        state: status.to_string(),
        notified: false,
        receipt_sent: true,
        resp_timeout_secs,
        recipients: recipients.clone(),
        silent: None,
    });
    // A card is shown only when at least one recipient was actually attempted.
    // A global refusal (duplicate id, storage failure, oversized body) never
    // reaches the delivery loop, so `failed_recipients` is empty and a card
    // would wrongly show every recipient as Accepted; the failure notice in
    // the ledger and the action result already carries that outcome.
    if delivery_attempted {
        attach_outgoing_mail_card(
            state,
            session_id,
            &sender_mailbox.mailbox_name,
            &mail_id,
            &recipients,
            &failed_recipients,
            card_body.as_deref(),
        );
    }
    if !failed_recipients.is_empty() {
        state.runtime_log.record(
            "mailbox_group_send_partial_failure",
            json!({ "session_id": session_id, "mail_id": mail_id, "failed": failed_recipients }),
        );
    }
    prune_mailbox_entries(&mut sender_mailbox.entries);
    if let Err(error) = save_mailbox_state(state, session_id, &sender_mailbox) {
        eprintln!(
            "[timem_web_warning] mailbox_sent_ledger_save_failed session_id={session_id:?} reason={error}"
        );
    }
    publish_semantic(
        state,
        WireEvent::MailboxUpdated {
            session_id: session_id.to_string(),
            mailbox: mailbox_snapshot(state, &sender_mailbox),
        },
    );
    drop(mutation);
    // Give a fast receiver a moment to consume the mail: fold the read
    // receipt into the action result instead of a separate [mailbox] notice.
    let mut initially_read = false;
    if watch_registered {
        let deadline = std::time::Instant::now() + Duration::from_millis(mailbox_receipt_wait_ms());
        while std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            let Ok(mailbox) = load_mailbox_state(state, session_id) else {
                break;
            };
            match mailbox
                .entries
                .iter()
                .find(|entry| entry.dir == "out" && entry.id == mail_id)
                .map(|entry| entry.state.as_str())
            {
                Some("read") => {
                    initially_read = true;
                    break;
                }
                Some("timeout" | "discarded" | "failed") => break,
                _ => {}
            }
        }
        // Serialize the read/modify/write with scheduler intake, then remove
        // the watch under the same guard so a receipt has only one owner.
        let mutation = state.mailbox_mutation.lock().ok()?;
        if initially_read {
            initially_read = load_mailbox_state(state, session_id)
                .ok()
                .and_then(|mut mailbox| {
                    let entry = mailbox.entries.iter_mut().find(|entry| {
                        entry.dir == "out" && entry.id == mail_id && entry.state == "read"
                    })?;
                    entry.notified = true;
                    save_mailbox_state(state, session_id, &mailbox).ok()
                })
                .is_some();
        }
        if let Ok(mut watch) = state.mailbox_send_receipt_watch.lock() {
            watch.remove(&(session_id.to_string(), mail_id.clone()));
        }
        drop(mutation);
    }
    Some(MailSendOutcome {
        mail_id,
        initially_read,
        accepted_count: if status == "failed" {
            0
        } else {
            recipients.len() - failed_recipients.len()
        },
        failed_recipients,
        unresolved_team_members,
        // The oversized refusal is recorded as `failed` and a [mailbox]
        // notice follows; the action result must not claim a delivery.
        error: if status == "failed" {
            Some(delivery_failure.unwrap_or_else(|| {
                if msg_over_capacity {
                    format!("the body exceeds the mailbox limit of {MAILBOX_MAX_MSG_BYTES} bytes")
                } else {
                    "the mail could not be stored or delivered".to_string()
                }
            }))
        } else {
            None
        },
    })
}

fn deliver_timer_fire(
    state: &AppState,
    session_id: &str,
    timer_id: &str,
    fire_text: &str,
    queue_timeout_minutes: u64,
) -> bool {
    let turn_active = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| current_turn_id(session).is_some())
        })
        .unwrap_or(false);
    if queue_timeout_minutes == 0 {
        // Immediate mode mirrors the user typing right now: an active turn
        // receives the prompt as a supplement; an idle session starts a new
        // turn even when queued messages are still waiting.
        if turn_active {
            match try_append_turn_supplement(
                state,
                session_id,
                fire_text.to_string(),
                // Timer fire is runtime input; pending composer attachments
                // stay with the user's next explicit submit.
                Some(&[]),
                None,
                Vec::new(),
            ) {
                Ok(Some(turn)) => {
                    publish_semantic(
                        state,
                        WireEvent::TurnUpdated {
                            session_id: session_id.to_string(),
                            turn,
                        },
                    );
                    return true;
                }
                // The turn closed between the check and the append: fall
                // through and start a fresh turn below.
                Ok(None) => {}
                Err(error) => {
                    log_timer_fire_failure(state, session_id, timer_id, &error);
                    return enqueue_timer_fire(
                        state,
                        session_id,
                        timer_id,
                        fire_text.to_string(),
                        queue_timeout_minutes,
                    );
                }
            }
        }
        return match submit_turn_with_selected_attachments_and_kind(
            state,
            session_id,
            fire_text.to_string(),
            Some(&[]),
            None,
            Vec::new(),
            "timer",
        ) {
            Ok(_) => true,
            Err(error) => {
                log_timer_fire_failure(state, session_id, timer_id, &error);
                // Never drop or park the fired prompt behind a delivery
                // hiccup; queue delivery is the lossless fallback.
                enqueue_timer_fire(
                    state,
                    session_id,
                    timer_id,
                    fire_text.to_string(),
                    queue_timeout_minutes,
                )
            }
        };
    }
    let idle = !turn_active
        && state
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(session_id)
                    .map(|session| session.message_queue.is_empty())
            })
            .unwrap_or(false);
    if idle {
        return match submit_turn_with_selected_attachments_and_kind(
            state,
            session_id,
            fire_text.to_string(),
            Some(&[]),
            None,
            Vec::new(),
            "timer",
        ) {
            Ok(_) => true,
            Err(error) => {
                // A turn may have started between the idle check and the
                // submit; fall back to enqueue when one is now active.
                let turn_active = state
                    .sessions
                    .lock()
                    .ok()
                    .and_then(|sessions| {
                        sessions
                            .get(session_id)
                            .map(|session| current_turn_id(session).is_some())
                    })
                    .unwrap_or(false);
                if turn_active {
                    enqueue_timer_fire(
                        state,
                        session_id,
                        timer_id,
                        fire_text.to_string(),
                        queue_timeout_minutes,
                    )
                } else {
                    log_timer_fire_failure(state, session_id, timer_id, &error);
                    false
                }
            }
        };
    }
    enqueue_timer_fire(
        state,
        session_id,
        timer_id,
        fire_text.to_string(),
        queue_timeout_minutes,
    )
}

fn enqueue_timer_fire(
    state: &AppState,
    session_id: &str,
    timer_id: &str,
    fire_text: String,
    queue_timeout_minutes: u64,
) -> bool {
    let command_id = unique_web_id("timer_fire");
    // The wait cap is anchored at fire time: once the wall clock passes the
    // deadline the queued entry is dispatched immediately out of order. Even
    // immediate delivery can fall back here when the active turn closes at the
    // append boundary; use fire time as the deadline so the scheduler retries
    // on its next tick instead of waiting for a turn boundary that may never
    // come.
    let deadline =
        now_ms().saturating_add(u128::from(queue_timeout_minutes).saturating_mul(60_000));
    let dispatch_deadline_ms = u64::try_from(deadline).ok();
    match enqueue_next_turn_intent(
        state,
        session_id,
        &command_id,
        fire_text,
        // Queued timer input must not bind the user's pending composer
        // attachments at enqueue time either.
        Some(&[]),
        Vec::new(),
        dispatch_deadline_ms,
    ) {
        Ok(_) => true,
        Err(error) => {
            log_timer_fire_failure(state, session_id, timer_id, &error);
            false
        }
    }
}

fn log_timer_fire_failure(state: &AppState, session_id: &str, timer_id: &str, error: &str) {
    state.runtime_log.record(
        "timer_fire_failed",
        json!({"session_id": session_id, "timer_id": timer_id, "error": error}),
    );
}

fn message_queue_error(error: SessionMessageQueueError) -> String {
    match error {
        SessionMessageQueueError::CapacityReached { .. } => "message_queue_full",
        SessionMessageQueueError::DuplicateCommandId { .. } => "message_queue_duplicate",
        SessionMessageQueueError::UnknownCommandId { .. } => "message_queue_item_not_found",
        SessionMessageQueueError::DispatchInProgress { .. } => "message_queue_dispatch_in_progress",
        SessionMessageQueueError::InvalidOrder => "message_queue_invalid_order",
    }
    .to_string()
}

fn mutate_message_queue<F>(state: &AppState, session_id: &str, mutation: F) -> Result<(), String>
where
    F: FnOnce(&mut WebSession) -> Result<(), String>,
{
    let previous;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        previous = session.clone();
        mutation(session)?;
    }
    if let Err(error) = persist_message_queue(state, session_id)
        .and_then(|()| persist_web_session(state, session_id))
    {
        restore_previous_session(state, session_id, previous);
        let _ = persist_message_queue(state, session_id);
        return Err(error);
    }
    Ok(())
}

fn send_queued_message_now(
    state: &AppState,
    session_id: &str,
    command_id: &str,
) -> Result<(), String> {
    let active = session_has_active_turn(state, session_id)?;
    if !active {
        let item = {
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            let item = session
                .message_queue
                .begin_immediate_dispatch(command_id)
                .map_err(message_queue_error)?
                .clone();
            session.pending_turn_id = Some(item.payload.turn_id.clone());
            item
        };
        persist_message_queue(state, session_id)?;
        publish_message_queue(state, session_id);
        let payload = item.payload.clone();
        // The item is already reserved (`dispatching_command_id`); every
        // failure below must release the reservation, otherwise the queue
        // refuses every later mutation with `DispatchInProgress`.
        let context = match session_context_with_roles(
            state,
            session_id,
            &payload.attachments,
            &payload.worker_roles,
        ) {
            Ok(context) => context,
            Err(error) => {
                reject_queued_dispatch(state, session_id, &item.command_id, &payload.turn_id);
                return Err(error);
            }
        };
        let images = match turn_image_parts_for(state, session_id, &payload.attachments) {
            Ok(images) => images,
            Err(error) => {
                reject_queued_dispatch(state, session_id, &item.command_id, &payload.turn_id);
                return Err(error);
            }
        };
        if let Err(error) = primary_worker_handle(state, session_id)?
            .run_turn_with_command_id_and_images(
                payload.text,
                context,
                Some(item.command_id.clone()),
                images,
            )
        {
            reject_queued_dispatch(state, session_id, &item.command_id, &payload.turn_id);
            return Err(error);
        }
        return Ok(());
    }

    let item = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .get(session_id)
            .and_then(|session| session.message_queue.item(command_id))
            .cloned()
            .ok_or_else(|| "message_queue_item_not_found".to_string())?
    };
    let worker = primary_worker_handle(state, session_id)?;
    let spec = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions[session_id]
            .runtime
            .settings
            .config
            .response_protocol
            .suite()
            .prompt_boundaries()
    };
    let uploaded_context = uploaded_files_context(&item.payload.attachments, spec);
    let role_context = worker_roles_context(&item.payload.worker_roles);
    let image_context = image_attachments_note(&item.payload.attachments);
    let supplement_images = turn_image_parts_for(state, session_id, &item.payload.attachments)?;
    let additional_context = combine_additional_contexts([
        uploaded_context.as_deref(),
        image_context.as_deref(),
        role_context.as_deref(),
    ]);
    let mut appended = None;
    let accepted = worker.try_add_user_supplement_with_context_images_and_command_id_after(
        item.payload.text.clone(),
        additional_context,
        supplement_images,
        Some(item.command_id.clone()),
        || {
            let previous;
            {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                let session = sessions
                    .get_mut(session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                previous = session.clone();
                let removed = session
                    .message_queue
                    .remove(command_id)
                    .map_err(message_queue_error)?;
                drop(sessions);
                match append_turn_user_entry_with_attachments(
                    state,
                    session_id,
                    TurnUserEntryInput {
                        kind: "supplement",
                        text: removed.payload.text,
                        attachments: removed.payload.attachments,
                        attachment_ids: Some(&[]),
                        command_id: Some(command_id),
                        worker_roles: removed.payload.worker_roles,
                        mail_card: None,
                    },
                ) {
                    Ok(turn) => appended = Some(turn),
                    Err(error) => {
                        state
                            .sessions
                            .lock()
                            .map_err(|_| "session_store_poisoned".to_string())?
                            .insert(session_id.to_string(), previous);
                        return Err(error);
                    }
                }
            }
            persist_message_queue(state, session_id)
        },
    )?;
    if !accepted {
        return Err("message_queue_supplement_rejected".to_string());
    }
    publish_message_queue(state, session_id);
    if let Some(turn) = appended {
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.to_string(),
                turn,
            },
        );
    }
    Ok(())
}

fn load_message_queue(
    state: &AppState,
    session_id: &str,
) -> Result<SessionMessageQueue<WebNextTurnPayload>, String> {
    let path = next_turn_intents_path(state, session_id)?;
    if !path.exists() {
        return Ok(SessionMessageQueue::new(MAX_NEXT_TURN_INTENTS));
    }
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("message_queue_metadata_failed:{error}"))?;
    if metadata.len() > MAX_NEXT_TURN_INTENT_FILE_BYTES {
        return Err("message_queue_file_too_large".to_string());
    }
    let raw = std::fs::read(&path).map_err(|error| format!("message_queue_read_failed:{error}"))?;
    if let Ok(mut projection) =
        serde_json::from_slice::<MessageQueueProjection<WebNextTurnPayload>>(&raw)
    {
        if projection.items.len() > MAX_NEXT_TURN_INTENTS {
            return Err("message_queue_shape_invalid".to_string());
        }
        // A process restart preserves the Session-owned FIFO, but never a live
        // dispatch reservation or continuation grant. Those transient fields
        // require facts from the previous Core process and must not redrive it.
        projection.dispatching_command_id = None;
        projection.continuation =
            timem_session::message_queue::MessageQueueContinuation::AwaitingNormalCompletion;
        return Ok(SessionMessageQueue::restore(
            projection,
            MAX_NEXT_TURN_INTENTS,
        ));
    }
    // One-time migration from the former Bridge-owned transport FIFO.
    let legacy: NextTurnIntentQueue<WebNextTurnPayload> = serde_json::from_slice(&raw)
        .map_err(|error| format!("message_queue_parse_failed:{error}"))?;
    // A persisted legacy Bridge FIFO may carry any historical capacity
    // (e.g. 8); only an oversized queue is invalid. A smaller legacy capacity
    // must not orphan previously persisted user intents.
    if legacy.capacity() > MAX_NEXT_TURN_INTENTS || legacy.len() > MAX_NEXT_TURN_INTENTS {
        return Err("message_queue_shape_invalid".to_string());
    }
    let snapshot = legacy.snapshot();
    let projection = MessageQueueProjection {
        revision: snapshot.revision,
        items: snapshot
            .items
            .into_iter()
            .map(|item| timem_session::message_queue::MessageQueueItem {
                command_id: item.command_id,
                enqueue_seq: item.enqueue_seq,
                payload: item.payload,
            })
            .collect(),
        auto_send_enabled: true,
        continuation:
            timem_session::message_queue::MessageQueueContinuation::AwaitingNormalCompletion,
        dispatching_command_id: None,
    };
    Ok(SessionMessageQueue::restore(
        projection,
        MAX_NEXT_TURN_INTENTS,
    ))
}

fn load_message_queue_resilient(
    state: &AppState,
    session_id: &str,
) -> SessionMessageQueue<WebNextTurnPayload> {
    match load_message_queue(state, session_id) {
        Ok(queue) => queue,
        Err(error) => {
            if let Ok(path) = next_turn_intents_path(state, session_id) {
                if path.exists() {
                    let backup =
                        path.with_extension(format!("corrupt-{}", unique_web_id("message-queue")));
                    let _ = std::fs::rename(&path, &backup);
                }
            }
            eprintln!("[timem_web_warning] message_queue_restore_failed session_id={session_id:?} reason={error}");
            SessionMessageQueue::new(MAX_NEXT_TURN_INTENTS)
        }
    }
}

fn persist_message_queue(state: &AppState, session_id: &str) -> Result<(), String> {
    let queue = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .message_queue
        .clone();
    let payload = serde_json::to_vec_pretty(&queue)
        .map_err(|error| format!("message_queue_serialize_failed:{error}"))?;
    if payload.len() as u64 > MAX_NEXT_TURN_INTENT_FILE_BYTES {
        return Err("message_queue_file_too_large".to_string());
    }
    let path = next_turn_intents_path(state, session_id)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("message_queue_dir_failed:{error}"))?;
    }
    agent_core::atomic_write_file(&path, &payload)
        .map_err(|error| format!("message_queue_write_failed:{error}"))
}

fn message_queue_projection(
    state: &AppState,
    session_id: &str,
) -> Result<MessageQueueProjection<WebNextTurnPayload>, String> {
    state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .map(|session| session.message_queue.projection().clone())
        .ok_or_else(|| "session_not_found".to_string())
}

fn publish_message_queue(state: &AppState, session_id: &str) {
    if let Ok(message_queue) = message_queue_projection(state, session_id) {
        publish_semantic(
            state,
            WireEvent::MessageQueueUpdated {
                session_id: session_id.to_string(),
                message_queue,
            },
        );
    }
}

fn queued_payload_for_command_id(
    state: &AppState,
    session_id: &str,
    command_id: &str,
) -> Result<Option<WebNextTurnPayload>, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    Ok(session
        .message_queue
        .item(command_id)
        .map(|item| item.payload.clone()))
}

fn enqueue_next_turn_intent(
    state: &AppState,
    session_id: &str,
    command_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    worker_roles: Vec<WorkerRole>,
    dispatch_deadline_ms: Option<u64>,
) -> Result<MessageQueueProjection<WebNextTurnPayload>, String> {
    if queued_payload_for_command_id(state, session_id, command_id)?.is_some() {
        dispatch_next_turn_intent_if_ready(state, session_id);
        return message_queue_projection(state, session_id);
    }
    let previous_session;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if current_turn_id(session).is_none() && session.message_queue.is_empty() {
            return Err("message_queue_requires_active_or_queued_turn".to_string());
        }
        if session.message_queue.len() >= session.message_queue.capacity() {
            return Err("message_queue_full".to_string());
        }
        previous_session = session.clone();
        let attachments = take_pending_attachments_for_ids(session, attachment_ids)?;
        let payload = WebNextTurnPayload {
            send_after_cancel: session.cancelling_turn_id.is_some()
                && session.message_queue.is_empty(),
            // Web presentation turn id (`web_turn_...`). It is a separate ID
            // domain from the Core lifecycle TurnToken (`turn_...`); the mapping
            // stays host-internal (command_id / pending_turn_id) and is NOT part
            // of the wire protocol, so clients must never compare the two.
            turn_id: unique_web_id("web_turn"),
            created_at_ms: now_ms(),
            text,
            attachments,
            worker_roles,
            dispatch_deadline_ms,
        };
        session
            .message_queue
            .enqueue(command_id.to_string(), payload)
            .map_err(|error| match error {
                SessionMessageQueueError::CapacityReached { .. } => {
                    "message_queue_full".to_string()
                }
                SessionMessageQueueError::DuplicateCommandId { .. } => {
                    "message_queue_duplicate".to_string()
                }
                _ => "message_queue_enqueue_failed".to_string(),
            })?;
    }
    if let Err(error) = persist_message_queue(state, session_id)
        .and_then(|()| persist_web_session(state, session_id))
    {
        restore_previous_session(state, session_id, previous_session);
        let _ = persist_message_queue(state, session_id);
        return Err(error);
    }
    publish_message_queue(state, session_id);
    dispatch_next_turn_intent_if_ready(state, session_id);
    message_queue_projection(state, session_id)
}

fn payload_dispatch_deadline_reached(payload: &WebNextTurnPayload, now: u128) -> bool {
    payload
        .dispatch_deadline_ms
        .is_some_and(|deadline| now >= u128::from(deadline))
}

fn dispatch_next_turn_intent_if_ready(state: &AppState, session_id: &str) {
    let intent = state.sessions.lock().ok().and_then(|mut sessions| {
        let session = sessions.get_mut(session_id)?;
        if current_turn_id(session).is_some() {
            return None;
        }
        let explicit_after_stop = session
            .message_queue
            .projection()
            .items
            .first()
            .filter(|item| item.payload.send_after_cancel)
            .map(|item| item.command_id.clone());
        // A queued timer entry whose queue timeout has expired is delivered
        // immediately, out of queue order: the wait cap beats the order.
        let timed_out = session
            .message_queue
            .projection()
            .items
            .iter()
            .find(|item| payload_dispatch_deadline_reached(&item.payload, now_ms()))
            .map(|item| item.command_id.clone());
        let item = if let Some(command_id) = explicit_after_stop {
            session
                .message_queue
                .begin_immediate_dispatch(&command_id)
                .ok()?
                .clone()
        } else if let Some(command_id) = timed_out {
            session
                .message_queue
                .begin_immediate_dispatch(&command_id)
                .ok()?
                .clone()
        } else {
            session.message_queue.begin_automatic_dispatch()?.clone()
        };
        session.pending_turn_id = Some(item.payload.turn_id.clone());
        Some(item)
    });
    let Some(intent) = intent else {
        return;
    };
    let _ = persist_message_queue(state, session_id);
    publish_message_queue(state, session_id);
    let payload = intent.payload.clone();
    let context = match session_context_with_roles(
        state,
        session_id,
        &payload.attachments,
        &payload.worker_roles,
    ) {
        Ok(context) => context,
        Err(error) => {
            reject_queued_dispatch(state, session_id, &intent.command_id, &payload.turn_id);
            publish_core_semantic(
                state,
                session_id,
                WireEvent::HostError {
                    message: format!("message_queue_context_failed:{error}"),
                },
            );
            return;
        }
    };
    // A queued/automatic/timer dispatch is a model request like any other:
    // the roster and the other resident slots must be current when it starts.
    let worker = match refresh_worker_residents(state, session_id) {
        Ok(worker) => worker,
        Err(error) => {
            reject_queued_dispatch(state, session_id, &intent.command_id, &payload.turn_id);
            publish_core_semantic(
                state,
                session_id,
                WireEvent::HostError {
                    message: format!("message_queue_worker_unavailable:{error}"),
                },
            );
            return;
        }
    };
    if let Err(error) =
        turn_image_parts_for(state, session_id, &payload.attachments).and_then(|images| {
            worker.run_turn_with_command_id_and_images(
                payload.text,
                context,
                Some(intent.command_id.clone()),
                images,
            )
        })
    {
        reject_queued_dispatch(state, session_id, &intent.command_id, &payload.turn_id);
        publish_core_semantic(
            state,
            session_id,
            WireEvent::HostError {
                message: format!("message_queue_core_send_failed:{error}"),
            },
        );
    }
}

fn reject_queued_dispatch(state: &AppState, session_id: &str, command_id: &str, turn_id: &str) {
    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(session) = sessions.get_mut(session_id) {
            if session.pending_turn_id.as_deref() == Some(turn_id) {
                session.pending_turn_id = None;
            }
            session.message_queue.reject_dispatch(command_id);
        }
    }
    let _ = persist_message_queue(state, session_id);
    publish_message_queue(state, session_id);
}

fn update_session_system_prompt(
    state: &AppState,
    session_id: &str,
    text: String,
    previous: &str,
) -> Result<String, String> {
    agent_core::validate_user_system_prompt(&text)?;
    if state.session_restore_in_progress.load(Ordering::SeqCst) {
        return Err("session_system_prompt_restoring".into());
    }
    let text = if text.trim().is_empty() {
        String::new()
    } else {
        text
    };
    let store = current_session_store(state)?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let session = sessions.get_mut(session_id).ok_or("session_not_found")?;
    if session.user_system_prompt != previous {
        return Err("session_system_prompt_conflict".into());
    }
    if session.user_system_prompt == text {
        return Ok(text);
    }
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?;
    let handles = session
        .workers
        .iter()
        .filter_map(|worker| manager.handle(&worker.worker_id))
        .collect::<Vec<_>>();
    drop(manager);
    let mut stored = stored_session_from_web_session_with_store(&store, session);
    stored.user_system_prompt.clone_from(&text);
    store.upsert_session(&stored).map_err(|error| {
        eprintln!("[timem_web_warning] session_system_prompt_persistence_failed: {error}");
        "session_system_prompt_persistence_failed"
    })?;
    session.user_system_prompt.clone_from(&text);
    for handle in handles {
        if let Err(error) = handle.update_user_system_prompt(text.clone()) {
            eprintln!("[timem_web_warning] session_system_prompt_worker_update_failed: {error}");
        }
    }
    Ok(text)
}

/// The requester must be a current member of the team it addresses. The
/// dialog is keyed to the Host's own membership view, so this only fails when
/// a dialog outlived a move or a leave in another window.
fn ensure_session_group_member(
    state: &AppState,
    session_id: &str,
    group_id: &str,
) -> Result<(), String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let member = sessions
        .get(session_id)
        .ok_or("session_not_found")?
        .group_id
        .as_deref()
        == Some(group_id);
    if member {
        Ok(())
    } else {
        Err("session_group_system_prompt_not_member".into())
    }
}

/// Replaces a team's shared system prompt. The store is the authority: the
/// `previous` check, validation and persistence all happen under the MEM
/// lock so two editors of the same team cannot interleave. Every member's
/// bound workers then receive the new projection; a member without a worker
/// picks it up when its worker binds. The prompt itself is persisted, never
/// the projection.
fn update_session_group_system_prompt(
    state: &AppState,
    group_id: &str,
    text: String,
    previous: &str,
) -> Result<String, String> {
    let text = normalize_session_group_system_prompt(&text)?;
    if state.session_restore_in_progress.load(Ordering::SeqCst) {
        return Err("session_group_system_prompt_restoring".into());
    }
    {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let group = mem
            .session_groups
            .iter_mut()
            .find(|group| group.id == group_id)
            .ok_or("session_group_not_found")?;
        if group.system_prompt != previous {
            return Err("session_group_system_prompt_conflict".into());
        }
        if group.system_prompt == text {
            return Ok(text);
        }
        let mut groups = mem.session_groups.clone();
        groups
            .iter_mut()
            .find(|candidate| candidate.id == group_id)
            .expect("group present")
            .system_prompt
            .clone_from(&text);
        save_session_groups(&mem.layout.memory_dir(), &groups)?;
        mem.session_groups = groups;
    };
    // Persisted: project into every member. Failures are reported per worker
    // and repaired by the next roster sync; the next sync also covers members
    // whose worker was not bound yet.
    if let Err(error) = sync_team_rosters(state, &group_members(state, group_id)) {
        eprintln!("[timem_web_warning] session_group_system_prompt_worker_update_failed: {error}");
    }
    let event = WireEvent::SessionGroupsUpdated {
        groups: session_group_summaries(state)?,
    };
    publish_semantic(state, event);
    Ok(text)
}

/// Reads the team list under the MEM lock without cloning the whole MEM
/// state (which carries every team's prompt text).
fn with_session_groups<T>(state: &AppState, read: impl FnOnce(&[SessionGroup]) -> T) -> Option<T> {
    let mem = state.mem.lock().ok()?;
    Some(read(&mem.session_groups))
}

/// The team prompt projected for `session_id`: its team's prompt, or `None`
/// when the Session is in no team.
fn team_prompt_for(state: &AppState, session_id: &str) -> Option<String> {
    let group_id = {
        let sessions = state.sessions.lock().ok()?;
        sessions.get(session_id)?.group_id.clone()?
    };
    with_session_groups(state, |groups| {
        groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.system_prompt.clone())
    })?
}

/// Team identities for a broadcast or snapshot; never the prompt text.
/// `needs_lead` is derived here from current membership: a non-empty team
/// without a lead. While the store is still restoring, membership is not
/// final, so no team is reported as needing a lead yet.
fn session_group_summaries(state: &AppState) -> Result<Vec<SessionGroupSummary>, String> {
    let members: BTreeMap<String, Vec<String>> = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for session in sessions.values() {
            if let Some(group_id) = session.group_id.as_deref() {
                members
                    .entry(group_id.to_string())
                    .or_default()
                    .push(session.session_id.clone());
            }
        }
        members
    };
    let restoring = state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst);
    let mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    Ok(mem
        .session_groups
        .iter()
        .map(|group| {
            let mut summary = SessionGroupSummary::from(group);
            let team_members = members.get(&group.id).map(Vec::as_slice).unwrap_or(&[]);
            // A lead who is not a member is never shown as one, even when the
            // reconcile could not persist its clear: the next membership
            // change retries the write. Outside the restore period only, since
            // a Session not yet loaded is not a departed lead.
            if !restoring
                && summary
                    .lead_session_id
                    .as_deref()
                    .is_some_and(|lead| !team_members.contains(&lead.to_string()))
            {
                summary.lead_session_id = None;
            }
            summary.needs_lead =
                !restoring && summary.lead_session_id.is_none() && !team_members.is_empty();
            summary
        })
        .collect())
}

/// Clears the lead of every team whose lead is no longer a member (the lead
/// was moved out, deleted, or moved to another team) and marks the team as
/// having lost its lead through a membership change, so the choice becomes
/// immediate rather than deferred like a pre-existing team's. A pre-existing
/// unled team that just received a member (`joined`) also loses its deferral:
/// the join is a membership change that left a non-empty team without a lead,
/// and the choice is immediate even when that team is not the one in focus.
/// Idempotent; persists and broadcasts only when something changed. The
/// Session guard is held through the check and the write, with the MEM lock
/// taken inside it (the Session → MEM order every roster path uses), so a
/// lead set on another lane between the membership read and the write can
/// never be cleared by a stale read.
fn reconcile_group_leads(state: &AppState, joined: Option<&str>) -> Result<bool, String> {
    // While the store restores, Sessions not yet loaded look absent; their
    // teams must not lose their lead, and restored members joining their
    // pre-existing team is not a membership change. The restore's own
    // reconcile (after the flag clears) runs this again with the full
    // membership and no `joined`.
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Ok(false);
    }
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let team_of =
        |session_id: &str| -> Option<String> { sessions.get(session_id)?.group_id.clone() };
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut groups = mem.session_groups.clone();
    let mut changed = false;
    for group in groups.iter_mut() {
        if let Some(lead) = group.lead_session_id.clone() {
            if team_of(&lead).as_deref() != Some(group.id.as_str()) {
                // The lead left (moved out, deleted, or moved on): clear at
                // once, and this is a membership-caused gap, not a team that
                // predates leads.
                group.lead_session_id = None;
                group.lead_unled_legacy = false;
                changed = true;
            }
        } else if group.lead_unled_legacy {
            if joined == Some(group.id.as_str()) {
                // A member just joined a pre-existing unled team: the team is
                // non-empty and without a lead because of this join, so the
                // choice is immediate (and applies to this team even when
                // another team is in focus).
                group.lead_unled_legacy = false;
                changed = true;
            } else if !sessions
                .values()
                .any(|session| session.group_id.as_deref() == Some(group.id.as_str()))
            {
                // The last member of a pre-existing unled team left: the team
                // is now empty, and whoever joins next joins a fresh, empty
                // team whose choice is immediate rather than deferred.
                group.lead_unled_legacy = false;
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(false);
    }
    save_session_groups(&mem.layout.memory_dir(), &groups)?;
    mem.session_groups = groups;
    // Released by the caller after this returns; the broadcast must not run
    // under the MEM lock (a snapshot path may take it too).
    Ok(true)
}

/// Publishes the team list after a lead or membership change. Callers hold
/// no lock (the projection takes both locks itself).
fn publish_groups_updated(state: &AppState) -> Result<(), String> {
    let event = WireEvent::SessionGroupsUpdated {
        groups: session_group_summaries(state)?,
    };
    publish_semantic(state, event);
    Ok(())
}

/// The validated lead write. The Session guard is held through the whole
/// check-and-write, and the MEM lock is taken inside it (the Session → MEM
/// order every roster path uses), so no move or delete can land between the
/// membership check and the write. Under the two guards the requester, the
/// chosen lead and `previous` are verified and the write is persisted; a
/// candidate who is not a member (never joined, already left, or deleted)
/// is refused and the current lead stays untouched. The team list is
/// published once, after both guards are released.
fn set_session_group_lead(
    state: &AppState,
    requester: &str,
    group_id: &str,
    session_id: &str,
    previous: Option<&str>,
) -> Result<(), String> {
    if state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err("session_group_lead_restoring".into());
    }
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let is_member = |id: &str| {
        sessions
            .get(id)
            .is_some_and(|session| session.group_id.as_deref() == Some(group_id))
    };
    if !sessions.contains_key(requester) {
        return Err("session_not_found".into());
    }
    if !is_member(requester) || !is_member(session_id) {
        return Err("session_group_lead_not_member".into());
    }
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut groups = mem.session_groups.clone();
    let group = groups
        .iter_mut()
        .find(|group| group.id == group_id)
        .ok_or_else(|| "session_group_not_found".to_string())?;
    if group.lead_session_id.as_deref() != previous {
        return Err("session_group_lead_conflict".to_string());
    }
    if group.lead_session_id.as_deref() == Some(session_id) && !group.lead_unled_legacy {
        return Ok(());
    }
    group.lead_session_id = Some(session_id.to_string());
    group.lead_unled_legacy = false;
    save_session_groups(&mem.layout.memory_dir(), &groups)?;
    mem.session_groups = groups;
    drop(mem);
    drop(sessions);
    // Outside both locks: the projection and the rosters re-read the state.
    publish_groups_updated(state)?;
    let members = group_members(state, group_id);
    sync_team_rosters(state, &members)
}

fn persist_web_session(state: &AppState, session_id: &str) -> Result<(), String> {
    // Keep the Session locked through the write so a concurrent metadata
    // save cannot restore a snapshot taken before a System prompt edit.
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let session = sessions.get(session_id).ok_or("session_not_found")?;
    let store = current_session_store(state)?;
    store.upsert_session(&stored_session_from_web_session_with_store(&store, session))
}

/// Roll a failed mutation back to `previous`, but only for an Agent that
/// still exists: one deleted meanwhile is not resurrected. The Agent's name
/// is not the mutating writer's to restore either — it belongs to the name
/// gate (`create_session_in_group` / `SessionRename`) — so the Agent keeps
/// the name it has now, and a rename that landed during the mutation is not
/// undone into a duplicate.
fn restore_previous_session(state: &AppState, session_id: &str, previous: WebSession) {
    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(current) = sessions.get_mut(session_id) {
            let display_name = std::mem::take(&mut current.display_name);
            *current = previous;
            current.display_name = display_name;
        }
    }
}

fn persist_web_session_candidate(state: &AppState, session: &WebSession) -> Result<(), String> {
    let stored = stored_session_from_web_session(state, session);
    current_session_store(state)?.upsert_session(&stored)
}

fn stored_session_from_web_session(state: &AppState, session: &WebSession) -> StoredSession {
    let store = state
        .mem
        .lock()
        .map(|mem| mem.session_store.clone())
        .unwrap_or_else(|_| SessionStore::new(PathBuf::new()));
    stored_session_from_web_session_with_store(&store, session)
}

fn stored_session_from_web_session_with_store(
    store: &SessionStore,
    session: &WebSession,
) -> StoredSession {
    StoredSession {
        user_system_prompt: session.user_system_prompt.clone(),
        external_access: session.external_access.clone(),
        model_endpoint_id: session.runtime.model_endpoint_id.clone(),
        model_endpoint_ids: session.runtime.model_endpoint_ids.clone(),
        reasoning_effort_override: session.runtime.reasoning_effort_override.clone(),
        endpoint_reasoning_efforts: session.runtime.endpoint_reasoning_efforts.clone(),
        endpoint_reasoning_auto_adjust: session.runtime.endpoint_reasoning_auto_adjust.clone(),
        endpoint_max_input_tokens: session.runtime.endpoint_max_input_tokens.clone(),
        telemetry_reset_at_ms: session
            .telemetry_reset_at_ms
            .and_then(|value| i64::try_from(value).ok()),
        session_id: session.session_id.clone(),
        display_name: session.display_name.clone(),
        created_at_ms: session.created_at_ms,
        updated_at_ms: now_ms_i64(),
        current_dir: session.current_dir.clone(),
        profile: StoredSessionProfile {
            model: session.runtime.settings.config.model.clone(),
            api_protocol: session
                .runtime
                .settings
                .config
                .api_protocol
                .label()
                .to_string(),
            response_protocol: session
                .runtime
                .settings
                .config
                .response_protocol
                .name()
                .to_string(),
        },
        env: session_cached_env_values_with_forward_compatible_cache(&session.runtime),
        env_overrides: Some(
            session
                .runtime
                .env_overrides
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "TIMEM_API_KEY"
                            | "TIMEM_HTTP_HEADERS"
                            | "TIMEM_REQUEST_FIELDS"
                            | "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS"
                            | "TIMEM_PRIVATE_CA_PEM"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        mcp_server_ids: session.mcp_server_ids.clone(),
        mcp_selection_customized: session.mcp_selection_customized,
        state: if session.state == "error" {
            StoredSessionState::Error
        } else if session.active_turn_id.is_some()
            || session.pending_turn_id.is_some()
            || matches!(session.state.as_str(), "working" | "interrupted")
        {
            StoredSessionState::Interrupted
        } else {
            StoredSessionState::Ready
        },
        last_turn_id: session.turns.last().map(|turn| turn.turn_id.clone()),
        raw_chat_history_path: store
            .history_path_for_session(&session.session_id)
            .display()
            .to_string(),
        group_id: session.group_id.clone(),
        ordinal: session.ordinal,
        work_instruction_selected_files: session
            .work_instruction_selection
            .as_ref()
            .map(|selection| selection.iter().cloned().collect()),
    }
}

fn current_turn_id(session: &WebSession) -> Option<&str> {
    session
        .active_turn_id
        .as_deref()
        .or(session.pending_turn_id.as_deref())
}

fn session_has_active_turn(state: &AppState, session_id: &str) -> Result<bool, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    Ok(current_turn_id(session)
        .is_some_and(|turn_id| session.turns.iter().any(|turn| turn.turn_id == turn_id)))
}

fn turn_for_command_id(
    state: &AppState,
    session_id: &str,
    command_id: &str,
) -> Result<Option<WebTurn>, String> {
    Ok(state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .turns
        .iter()
        .find(|turn| {
            turn.user_entries
                .iter()
                .any(|entry| entry.command_id.as_deref() == Some(command_id))
        })
        .cloned())
}

fn redeliver_recorded_turn(
    state: &AppState,
    session_id: &str,
    command_id: &str,
    input_kind: Option<&str>,
    text: &str,
    turn: &WebTurn,
) -> Result<(), String> {
    let Some(entry) = turn
        .user_entries
        .iter()
        .find(|entry| entry.command_id.as_deref() == Some(command_id))
    else {
        return Ok(());
    };
    // A process restart is a hard stop boundary. Restored interrupted turns
    // may be re-delivered for display, but never regain Core execution ownership.
    if turn.state == "interrupted" {
        return Ok(());
    }
    let worker = refresh_worker_residents(state, session_id)?;
    if input_kind == Some("toolgen") {
        let instruction = (!text.trim().is_empty()).then(|| text.trim().to_string());
        worker.run_toolgen_with_command_id(
            ToolGenRequest::new(instruction),
            Some(command_id.to_string()),
        )
    } else {
        let context =
            session_context_with_roles(state, session_id, &entry.attachments, &entry.worker_roles)?;
        let images = turn_image_parts_for(state, session_id, &entry.attachments)?;
        worker.run_turn_with_command_id_and_images(
            entry.text.clone(),
            context,
            Some(command_id.to_string()),
            images,
        )
    }
}

fn append_supplement_or_submit_turn(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    role_ids: &[String],
    legacy_role_id: Option<&str>,
) -> Result<WebTurn, String> {
    let worker_roles = resolve_worker_roles(state, session_id, role_ids, legacy_role_id)?;
    match try_append_turn_supplement(
        state,
        session_id,
        text.clone(),
        attachment_ids,
        command_id,
        worker_roles.clone(),
    )? {
        Some(turn) => Ok(turn),
        None => submit_turn_with_selected_attachments(
            state,
            session_id,
            text,
            attachment_ids,
            command_id,
            worker_roles,
        ),
    }
}

fn try_append_turn_supplement(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
) -> Result<Option<WebTurn>, String> {
    try_append_turn_supplement_with_kind(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        "supplement",
    )
}

fn try_append_turn_supplement_with_kind(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
) -> Result<Option<WebTurn>, String> {
    try_append_turn_supplement_with_kind_and_mail_card(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        None,
    )
}

/// `try_append_turn_supplement_with_kind` for a mailbox entry whose card the
/// Host could prove; the card rides the entry and its history record.
fn try_append_turn_supplement_with_kind_and_mail_card(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<Option<WebTurn>, String> {
    try_append_scoped_turn_supplement(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        None,
        mail_card,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_append_scoped_turn_supplement(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    expected_turn_id: Option<&str>,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<Option<WebTurn>, String> {
    if !session_has_active_turn(state, session_id)? {
        state.runtime_log.record(
            "supplement_no_active_turn",
            json!({
                "session_id": session_id,
                "command_id": command_id,
            }),
        );
        return Ok(None);
    }
    state.runtime_log.record(
        "supplement_active_turn_observed",
        json!({
            "session_id": session_id,
            "command_id": command_id,
        }),
    );
    let worker_handle = refresh_worker_residents(state, session_id)?;
    let selected_attachments = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        pending_attachments_for_ids(session, attachment_ids)?
    };
    let spec = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session
            .runtime
            .settings
            .config
            .response_protocol
            .suite()
            .prompt_boundaries()
    };
    let uploaded_context = uploaded_files_context(&selected_attachments, spec);
    let role_context = worker_roles_context(&worker_roles);
    // Images sent while the model is working reach the model as image parts
    // anchored to this supplement's user block; before this they only rode as
    // a filename and the model had to guess it could not see them.
    let image_context = image_attachments_note(&selected_attachments);
    let supplement_images = turn_image_parts_for(state, session_id, &selected_attachments)?;
    let additional_context = combine_additional_contexts([
        uploaded_context.as_deref(),
        image_context.as_deref(),
        role_context.as_deref(),
    ]);
    let mut appended_turn = None;
    let system_input = entry_kind_is_system_input(entry_kind);
    let before_enqueue = || {
        appended_turn = Some(append_turn_user_entry_with_attachments_scoped(
            state,
            session_id,
            TurnUserEntryInput {
                kind: entry_kind,
                text: text.clone(),
                attachments: Vec::new(),
                attachment_ids,
                command_id,
                worker_roles: worker_roles.clone(),
                mail_card: mail_card.clone(),
            },
            expected_turn_id,
        )?);
        Ok(())
    };
    let accepted = if system_input {
        worker_handle.try_add_system_supplement_with_context_and_command_id_after(
            text.clone(),
            additional_context,
            command_id.map(str::to_string),
            before_enqueue,
        )?
    } else {
        worker_handle.try_add_user_supplement_with_context_images_and_command_id_after(
            text.clone(),
            additional_context,
            supplement_images,
            command_id.map(str::to_string),
            before_enqueue,
        )?
    };
    if !accepted {
        state.runtime_log.record(
            "supplement_core_rejected_closed_turn",
            json!({
                "session_id": session_id,
                "command_id": command_id,
            }),
        );
        settle_closed_primary_turn(state, session_id)?;
        return Ok(None);
    }
    state.runtime_log.record(
        "supplement_core_accepted",
        json!({
            "session_id": session_id,
            "command_id": command_id,
        }),
    );
    Ok(appended_turn)
}

fn settle_closed_primary_turn(state: &AppState, session_id: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    let deadline = started + Duration::from_secs(1);
    let mut loops = 0usize;
    let mut drained_events = 0usize;
    state.runtime_log.record(
        "closed_turn_settle_start",
        json!({ "session_id": session_id }),
    );
    while session_has_active_turn(state, session_id)? {
        loops += 1;
        let events = drain_worker_events(state);
        drained_events += events.len();
        for (event_session_id, context_id, worker_id, event) in events {
            dispatch_mailbox_send_event(state, &event_session_id, &context_id, &worker_id, event);
        }
        if !session_has_active_turn(state, session_id)? {
            break;
        }
        if std::time::Instant::now() >= deadline {
            state.runtime_log.record(
                "closed_turn_settle_timeout",
                json!({
                    "session_id": session_id,
                    "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
                    "loops": loops,
                    "drained_events": drained_events,
                }),
            );
            return Err("closed_turn_settle_timeout".to_string());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    state.runtime_log.record(
        "closed_turn_settle_finish",
        json!({
            "session_id": session_id,
            "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
            "loops": loops,
            "drained_events": drained_events,
        }),
    );
    Ok(())
}

fn create_context_with_worker(
    state: &AppState,
    session_id: &str,
    current_dir: PathBuf,
    display_name: Option<String>,
    parent_worker_id: Option<String>,
    primary: bool,
) -> Result<(String, String), String> {
    let context_id = unique_web_id("context");
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.contexts.push(WebContext {
            context_id: context_id.clone(),
            current_dir: current_dir.display().to_string(),
            worker_ids: Vec::new(),
        });
    }
    match attach_worker_to_session_context(
        state,
        session_id,
        &context_id,
        display_name,
        parent_worker_id,
        primary,
    ) {
        Ok(worker_id) => {
            if primary {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned".to_string())?;
                let session = sessions
                    .get_mut(session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                session.active_context_id = context_id.clone();
                session.current_dir = current_dir.display().to_string();
            }
            Ok((context_id, worker_id))
        }
        Err(error) => {
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(session) = sessions.get_mut(session_id) {
                    session
                        .contexts
                        .retain(|context| context.context_id != context_id);
                }
            }
            Err(error)
        }
    }
}

/// Loads the persisted dynamic prompt context snapshot (if any) and imports
/// it into the session's primary worker so the next turn resumes the previous
/// model context instead of starting from an empty one. A missing, oversized,
/// or corrupt snapshot is not an error: the session simply starts fresh.
fn restore_prompt_context_snapshot(state: &AppState, session_id: &str) -> Result<(), String> {
    restore_prompt_context_snapshot_with_policy(state, session_id, true, true).map(|_| ())
}

/// Restores the snapshot written by an explicit SessionStop into the newly
/// revived worker. Explicit user input is an authoritative resume request, so
/// this path does not require the restart-only MEM opt-in.
fn restore_revived_session_prompt_context(
    state: &AppState,
    session_id: &str,
) -> Result<bool, String> {
    restore_prompt_context_snapshot_with_policy(state, session_id, false, false)
}

fn restore_prompt_context_snapshot_with_policy(
    state: &AppState,
    session_id: &str,
    require_restore_enabled: bool,
    restart_semantics: bool,
) -> Result<bool, String> {
    // MEM-scoped opt-in: shutdown snapshots always stay on disk (they reflect
    // the last exit), but auto-restore after a runtime restart only runs when
    // the user enabled it. Disabling must not consume or delete snapshots.
    if require_restore_enabled {
        let restore_enabled = state
            .mem
            .lock()
            .map(|mem| mem.settings.restore_prompt_context_on_startup)
            .unwrap_or(false);
        if !restore_enabled {
            return Ok(false);
        }
    }
    let store = current_session_store(state)?;
    let path = store.prompt_context_path_for_session(session_id);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("prompt_context_stat_failed:{error}")),
    };
    if metadata.len() > MAX_PROMPT_CONTEXT_SNAPSHOT_BYTES {
        remove_prompt_context_snapshot(state, session_id)?;
        return Err("prompt_context_snapshot_too_large".to_string());
    }
    let payload =
        std::fs::read(&path).map_err(|error| format!("prompt_context_read_failed:{error}"))?;
    // A stop/restart snapshot is a single-use handoff. Consume before importing:
    // a crash after subsequent compaction must never resurrect this generation.
    // Failure to invalidate fails closed, before any worker sees the snapshot.
    remove_prompt_context_snapshot(state, session_id)?;
    let snapshot: agent_core::DynamicContextSnapshot = match serde_json::from_slice(&payload) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!(
                "[timem_web_warning] prompt_context_restore_failed session_id={session_id:?} reason={error}"
            );
            return Ok(false);
        }
    };
    let session = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let worker_id = session
        .get(session_id)
        .map(|session| session.primary_worker_id.clone())
        .ok_or_else(|| "session_not_found".to_string())?;
    drop(session);
    let handle = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?
        .handle(&worker_id)
        .ok_or_else(|| "session_worker_not_found".to_string())?;
    let baseline = snapshot.last_observed_prompt_tokens;
    let previous_memo = snapshot.active_memo.clone();
    handle.import_dynamic_context(snapshot)?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    if let Some(session) = sessions.get_mut(session_id) {
        session.restored_context_prompt_tokens = Some(baseline);
        if restart_semantics {
            // A restart makes the memo inactive by design. The snapshot value
            // is kept as the authoritative "previous active memo" for the
            // resume notice; the WebUI indicator stays hidden until the model
            // recreates the memo.
            session.active_memo = None;
            session.previous_memo_for_notice = previous_memo;
        } else {
            // A stop/revive is an explicit continuation; the imported memo is
            // live again, so expose it instead of pretending it was deleted.
            session.active_memo = previous_memo;
        }
    }
    Ok(true)
}

/// Authoritative context reset: drops the worker's dynamic prompt context and
/// the persisted snapshot so the next turn starts from the tool-owned system
/// prompt only, exactly like a fresh runtime restart.
fn request_session_context_compress(
    state: &AppState,
    session_id: &str,
) -> Result<Option<WireEvent>, String> {
    let handle = session_worker_handle(state, session_id, None)?;
    // Publish the "compacting..." notice immediately so the user sees the
    // request accepted; the completion notice later supersedes it.
    let (estimated_prompt_tokens, force_threshold) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let estimated = session_context_usage_tokens(session);
        (estimated, session.max_llm_input_tokens)
    };
    // Normalize the manual compaction onto the supplement shuttle: a busy
    // worker queues a mailbox marker that forces the next model dispatch
    // after the compact dispatch timeout; an idle worker starts a direct
    // resume turn whose first model request leads with the compaction.
    let busy = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        current_turn_id(session).is_some() || !session.message_queue.is_empty()
    };
    let mut idle_turn = None;
    if busy {
        if !handle.queue_manual_context_compress()? {
            return Err("manual_compact_queue_closed".to_string());
        }
    } else {
        handle.request_manual_context_compress()?;
        idle_turn = Some(submit_turn_with_selected_attachments_and_kind(
            state,
            session_id,
            String::new(),
            // Runtime resume, not a user submit: never drain pending
            // composer attachments (the Web already refuses this combo).
            Some(&[]),
            None,
            Vec::new(),
            "resume_directly",
        )?);
    }
    // Publish the "compacting..." notice only after its host turn exists so
    // the chat has a turn to attach the activity to; the completion notice
    // later supersedes it.
    let notice = context_compress_requested_topic_event(
        session_id,
        estimated_prompt_tokens,
        force_threshold,
        None,
    );
    let wire_payload = notice.wire_payload();
    let turn_ref = append_active_turn_event(state, session_id, "core_topic", wire_payload.clone());
    publish_core_semantic(
        state,
        session_id,
        WireEvent::CoreTopic {
            session_id: session_id.to_string(),
            turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
            timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
            created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
            turn_event_id: turn_ref.map(|value| value.event_id),
            event: wire_payload,
        },
    );
    // Re-read the idle resume turn after the "requested" event append: the
    // pre-append snapshot carries no events and the web timeline filters
    // empty pending turns out, which dropped the visible "compacting" notice.
    let idle_turn = if idle_turn.is_some() {
        state
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                let session = sessions.get(session_id)?;
                let turn_id = current_turn_id(session)?;
                session
                    .turns
                    .iter()
                    .find(|turn| turn.turn_id == turn_id)
                    .cloned()
            })
            .or(idle_turn)
    } else {
        None
    };
    if let Some(turn) = idle_turn {
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.to_string(),
                turn,
            },
        );
    }
    Ok(None)
}

/// Best-effort live context size for the immediate manual-compaction notice.
fn session_context_usage_tokens(session: &WebSession) -> u32 {
    let restored = session.restored_context_prompt_tokens.unwrap_or(0);
    let mut live = 0u32;
    for turn in session.turns.iter().rev() {
        if turn.state == "restored" {
            continue;
        }
        if let Some(completion) = turn.completion.as_ref() {
            if let Some(usage) = completion.get("latest_usage") {
                if let Some(tokens) = usage.get("prompt_tokens").and_then(Value::as_u64) {
                    live = tokens as u32;
                    break;
                }
            }
        }
    }
    live.max(restored)
}

fn clear_session_prompt_context(
    state: &AppState,
    session_id: &str,
) -> Result<Option<WireEvent>, String> {
    {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
    }
    let handle = session_worker_handle(state, session_id, None)?;
    handle.clear_dynamic_context()?;
    let cleared_at_ms = now_ms();
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        if let Some(session) = sessions.get_mut(session_id) {
            session.restored_context_prompt_tokens = None;
            session.context_cleared_at_ms = Some(cleared_at_ms);
        }
    }
    // Drop the persisted snapshot too, or a restart would restore what the
    // user just cleared.
    let store = current_session_store(state)?;
    let path = store.prompt_context_path_for_session(session_id);
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|error| format!("prompt_context_remove_failed:{error}"))?;
    }
    // Clients derive the ctx meter from historical usage events; notify them
    // so the meter resets immediately instead of waiting for the next model
    // response.
    let event = WireEvent::SessionContextCleared {
        session_id: session_id.to_string(),
        cleared_at_ms,
    };
    publish_semantic(state, event.clone());
    Ok(Some(event))
}

fn attach_worker_to_session_context(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    display_name: Option<String>,
    parent_worker_id: Option<String>,
    primary: bool,
) -> Result<String, String> {
    let (runtime, current_dir, mcp_server_ids, user_system_prompt, guidance) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if let Some(parent_worker_id) = parent_worker_id.as_deref() {
            if !session
                .workers
                .iter()
                .any(|worker| worker.worker_id == parent_worker_id)
            {
                return Err("parent_worker_not_in_session".to_string());
            }
        }
        let context = session
            .contexts
            .iter()
            .find(|context| context.context_id == context_id)
            .ok_or_else(|| "session_context_not_found".to_string())?;
        if !context.worker_ids.is_empty() {
            return Err("session_context_worker_exists".to_string());
        }
        (
            session.runtime.clone(),
            PathBuf::from(&context.current_dir),
            session.mcp_server_ids.clone(),
            session.user_system_prompt.clone(),
            external_access::guidance(&session.external_access, state.agent_api.enabled()),
        )
    };

    let mem = current_mem_state(state)?;
    let mut core =
        state
            .template
            .new_core_at(&mem, &current_dir, &runtime.settings, runtime.env.clone())?;
    core.set_user_system_prompt(user_system_prompt.clone())?;
    core.set_external_reply_guidance(guidance);
    core.enable_endpoint_authoring();
    core.bind_diagram_renderer(DIAGRAM_PROGRAM);
    core.bind_skill_library(
        mem.session_store
            .skill_library(session_id, SkillLocations::from_env())?,
    );
    let mcp_configs = mem
        .mcp_configs
        .iter()
        .filter(|config| config.enabled && mcp_server_ids.iter().any(|id| id == &config.id))
        .cloned()
        .collect::<Vec<_>>();
    let mut mcp_tools = Vec::new();
    let mut mcp_instructions = BTreeMap::new();
    for config in &mcp_configs {
        if let Some(report) = mem
            .mcp_reports
            .get(&config.id)
            .filter(|report| report.config.same_connection(config) && report.state == "connected")
        {
            mcp_tools.extend(report.tools.clone());
            if let Some(instructions) = report.instructions.as_ref() {
                mcp_instructions.insert(config.id.clone(), instructions.clone());
            }
        }
    }
    let base =
        CapabilityRegistry::builtin_with_overlay_dir(state.template.data_dir.join("capabilities"))
            .unwrap_or_else(|_| CapabilityRegistry::builtin());
    core.configure_mcp_with_instructions(
        base,
        mem.mcp_runtime.clone(),
        mcp_configs,
        mcp_tools,
        mcp_instructions,
    )?;
    let workspace = state
        .template
        .workspace_at(&mem, &current_dir, runtime.env.clone());
    let worker_id = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?
        .spawn_worker_in_session_with_separate_late_supplement_turn(
            core,
            runtime.settings.config,
            workspace,
            session_id.to_string(),
            context_id.to_string(),
            display_name,
            parent_worker_id,
            Some(assistant_speaker_name()),
        )?;
    let identity = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?
        .statuses()
        .into_iter()
        .find(|status| status.identity.worker_id == worker_id)
        .map(|status| status.identity)
        .ok_or_else(|| "created_worker_not_found".to_string())?;

    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    // Read both projections while the sessions lock is held, then release it
    // before touching the manager: `team_prompt_for` re-locks `sessions`, so
    // calling it here would deadlock the Mutex, and holding it across a worker
    // call would block every other Session. The team prompt is initialised
    // unconditionally on every bind, not only when the Agent's own prompt
    // changed, so a rebuilt worker never starts without its team's prompt.
    let user_system_prompt_now = session.user_system_prompt.clone();
    let team_prompt_now = {
        let group_id = session.group_id.clone();
        match group_id {
            Some(group_id) => current_mem_state(state)
                .ok()
                .and_then(|mem| {
                    mem.session_groups
                        .into_iter()
                        .find(|group| group.id == group_id)
                        .map(|group| group.system_prompt)
                })
                .unwrap_or_default(),
            None => String::new(),
        }
    };
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?;
    let handle = manager
        .handle(&worker_id)
        .ok_or("created_worker_not_found")?;
    if user_system_prompt_now != user_system_prompt {
        handle.update_user_system_prompt(user_system_prompt_now)?;
    }
    handle.update_team_system_prompt(team_prompt_now)?;
    drop(manager);
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let context = session
        .contexts
        .iter_mut()
        .find(|context| context.context_id == context_id)
        .ok_or_else(|| "session_context_not_found".to_string())?;
    context.worker_ids.push(worker_id.clone());
    session.workers.push(WebWorker {
        worker_id: worker_id.clone(),
        context_id: context_id.to_string(),
        display_name: identity.display_name.clone(),
        ordinal: identity.ordinal,
        state: "ready".to_string(),
        parent_worker_id: identity.parent_worker_id,
    });
    if primary {
        // A replacement Worker must never reclaim the Agent’s previous name.
        session.primary_worker_id = worker_id.clone();
    }
    Ok(worker_id)
}

#[cfg(test)]
fn submit_turn(state: &AppState, session_id: &str, text: String) -> Result<WebTurn, String> {
    submit_turn_with_command_id(state, session_id, text, None)
}

#[cfg(test)]
fn submit_turn_with_command_id(
    state: &AppState,
    session_id: &str,
    text: String,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    submit_turn_with_selected_attachments(state, session_id, text, None, command_id, Vec::new())
}

fn submit_turn_with_selected_attachments(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
) -> Result<WebTurn, String> {
    submit_turn_with_selected_attachments_and_kind(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        "task",
    )
}

fn submit_turn_with_selected_attachments_and_kind(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
) -> Result<WebTurn, String> {
    submit_turn_with_selected_attachments_and_kind_with_mail_card(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        None,
    )
}

/// `submit_turn_with_selected_attachments_and_kind` for a mailbox entry whose
/// card the Host could prove; the card rides the first user entry and its
/// history record.
fn submit_turn_with_selected_attachments_and_kind_with_mail_card(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<WebTurn, String> {
    submit_turn_with_kind_and_scope_with_mail_card(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        None,
        false,
        Vec::new(),
        mail_card,
    )
}

/// Idle-path entry for an external request (Agent API / chat gateway) that
/// arrived while no Turn was active. `attachments` are Host-native files the
/// caller already stored (decoded, bounded, lifecycle owned by the caller);
/// they ride the turn entry directly and never enter the Session's pending
/// (Web upload picker) pool. Admission, work-instruction approval and every
/// other gate are the shared ones in `submit_turn_with_kind_and_scope`.
fn submit_turn_with_external_key(
    state: &AppState,
    session_id: &str,
    text: String,
    command_id: &str,
    key: &str,
    attachments: Vec<WebAttachment>,
) -> Result<WebTurn, String> {
    submit_turn_with_kind_and_scope(
        state,
        session_id,
        text,
        Some(&[]),
        Some(command_id),
        Vec::new(),
        agent_api::EXTERNAL_SUPPLEMENT_KIND,
        Some(key),
        false,
        attachments,
    )
}

#[allow(clippy::too_many_arguments)]
fn submit_turn_with_kind_and_scope(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    external_key: Option<&str>,
    legacy_external: bool,
    native_attachments: Vec<WebAttachment>,
) -> Result<WebTurn, String> {
    submit_turn_with_kind_and_scope_with_mail_card(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        external_key,
        legacy_external,
        native_attachments,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn submit_turn_with_kind_and_scope_with_mail_card(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    external_key: Option<&str>,
    legacy_external: bool,
    // Host-native files of an external request (already stored by the
    // caller). They ride the entry directly, bypass the pending (Web
    // upload picker) pool, and are never refilled on rollback.
    native_attachments: Vec<WebAttachment>,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<WebTurn, String> {
    validate_session_model_service_config(state, session_id)?;
    // Only an explicit user Turn revives a fully stopped Session. Timer,
    // mailbox and other Host-generated system turns keep the pre-existing
    // fallback behavior: a stopped Session must not be woken implicitly.
    if !entry_kind_is_system_input(entry_kind) {
        ensure_session_primary_worker(state, session_id)?;
    }
    apply_pending_session_mcp(state, session_id)?;
    let request = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if session.runtime.settings.work_instruction_mode == WorkInstructionLoadMode::Ask
            && session.work_instruction_allowed.is_none()
        {
            work_instruction_load_request_selected(
                Path::new(&session.current_dir),
                work_instruction_home().as_deref(),
                session.work_instruction_selection.as_ref(),
            )
        } else {
            None
        }
    };
    let turn = start_web_turn_with_native_attachments(
        state,
        session_id,
        &text,
        attachment_ids,
        command_id,
        worker_roles.clone(),
        entry_kind,
        native_attachments,
        mail_card,
    )?;
    let start = || -> Result<(), String> {
        // Publish the authoritative turn before allowing Core to emit activity for
        // it. Otherwise a fast worker event can overtake the direct command reply.
        publish_semantic(
            state,
            WireEvent::TurnUpdated {
                session_id: session_id.to_string(),
                turn: turn.clone(),
            },
        );
        // Binding can fail after persistence. Observers must already have
        // the matching entry when they receive the failure completion.
        if let Some(key) = external_key {
            agent_api::bind_turn(state, session_id, &turn.turn_id, key)?;
        }
        if let Some(request) = request {
            let attachments = turn.user_entries[0].attachments.clone();
            let event = HostDecisionRequest::WorkInstructionLoad(request).topic_event(session_id);
            let request_id = event.payload["request_id"]
                .as_str()
                .ok_or_else(|| "work_instruction_request_id_missing".to_string())?
                .to_string();
            {
                let mut sessions = state
                    .sessions
                    .lock()
                    .map_err(|_| "session_store_poisoned")?;
                let session = sessions
                    .get_mut(session_id)
                    .ok_or_else(|| "session_not_found".to_string())?;
                // Waiting for a Host decision is not evidence of Core execution.
                session.pending_work_instruction_turn = Some(PendingWorkInstructionTurn {
                    turn_id: turn.turn_id.clone(),
                    request_id: request_id.clone(),
                    text,
                    attachments,
                    command_id: command_id.map(str::to_string),
                    worker_roles,
                    external_key: external_key.map(str::to_owned),
                    legacy_external,
                    direct_resume: entry_kind == "resume_directly",
                    entry_kind: entry_kind.to_string(),
                });
            }
            let wire_payload = event.wire_payload();
            let turn_ref =
                append_active_turn_event(state, session_id, "core_topic", wire_payload.clone());
            publish_semantic(
                state,
                WireEvent::CoreTopic {
                    session_id: session_id.to_string(),
                    turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
                    timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
                    created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
                    turn_event_id: turn_ref.map(|value| value.event_id),
                    event: wire_payload,
                },
            );
            let timeout_state = state.clone();
            let timeout_session = session_id.to_string();
            tokio::spawn(async move {
                sleep(WORK_INSTRUCTION_DECISION_TIMEOUT).await;
                if resolve_work_instruction_decision(
                    &timeout_state,
                    &timeout_session,
                    Some(&request_id),
                    HostDecision::Decline,
                )
                .unwrap_or(false)
                {
                    if let Ok((context_id, worker_id)) =
                        primary_worker_scope(&timeout_state, &timeout_session)
                    {
                        emit_worker_activity(
                            &timeout_state,
                            &timeout_session,
                            &context_id,
                            &worker_id,
                            json!({ "kind": "work_instruction_request_timeout" }),
                        );
                    }
                }
            });
            return Ok(());
        }
        let attachments = turn.user_entries[0].attachments.clone();
        state.runtime_log.record(
            "turn_core_enqueue_start",
            json!({
                "session_id": session_id,
                "turn_id": turn.turn_id,
                "command_id": command_id,
            }),
        );
        let enqueue_started = std::time::Instant::now();
        let worker = refresh_worker_residents(state, session_id)?;
        let additional_context =
            session_context_with_roles(state, session_id, &attachments, &worker_roles)?;
        let enqueue_result = if let Some(key) = external_key {
            (|| {
                // The requester's attachments, if any, are the entry's own files:
                // their listing names them as external (never "by the user"), and
                // their images anchor to the request's own RUNTIME block in Core.
                // The shared `additional_context` above is deliberately not used:
                // it describes the user's uploads and worker roles for a user entry.
                let external_context = external_files_context(
                    &attachments,
                    &session_prompt_boundaries(state, session_id)?,
                );
                let external_images = turn_image_parts_for(state, session_id, &attachments)?;
                let mut supplement = agent_core::UserSupplement::runtime(text, external_context)
                    .with_images(external_images);
                supplement.external_request_id = Some(key.to_string());
                worker.run_external_request_turn_with_revocation_tokens(
                    vec![(supplement, command_id.map(str::to_owned))],
                    &[agent_api::revocation_token(state, session_id, key)?],
                )
            })()
        } else if legacy_external {
            worker.run_system_turn_with_command_id(
                format!("{}\n{text}", agent_core::EXTERNAL_LEGACY_REQUEST_FRAME),
                additional_context,
                command_id.map(str::to_owned),
            )
        } else if entry_kind == "resume_directly" {
            worker.resume_turn_directly_with_command_id(
                additional_context,
                command_id.map(str::to_string),
            )
        } else if entry_kind_is_system_input(entry_kind) {
            worker.run_system_turn_with_command_id(
                text,
                additional_context,
                command_id.map(str::to_string),
            )
        } else {
            turn_image_parts_for(state, session_id, &attachments).and_then(|images| {
                worker.run_turn_with_command_id_and_images(
                    text,
                    additional_context,
                    command_id.map(str::to_string),
                    images,
                )
            })
        };
        if let Err(error) = enqueue_result {
            if external_key.is_none() {
                rollback_web_turn(state, session_id, &turn.turn_id, attachments);
            }
            return Err(error);
        }
        state.runtime_log.record(
            "turn_core_enqueue_finish",
            json!({
                "session_id": session_id,
                "turn_id": turn.turn_id,
                "command_id": command_id,
                "elapsed_ms": enqueue_started.elapsed().as_secs_f64() * 1000.0,
            }),
        );
        Ok(())
    };
    let result = start();
    if result.is_err() && external_key.is_some() {
        finish_failed_scoped_start(state, session_id, &turn.turn_id);
    }
    result.map(|()| turn)
}

fn pre_dispatch_completion(reason: &str) -> Value {
    json!({
        "stats": {
            "llm_calls": 0,
            "repair_calls": 0,
            "tool_calls": 0,
            "mem_reads": 0,
            "mem_writes": 0,
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "total_tokens": 0,
            "cached_tokens": 0,
            "cache_created_tokens": 0,
            "shrunk_tokens": 0,
        },
        "latest_usage": Value::Null,
        "elapsed_ms": 0,
        "repair_issue": Value::Null,
        "stop_reason": reason,
        "toolgen_retrospect": Value::Null,
    })
}

// This Host reservation is already durable and may have been seen by a
// concurrent retry. Preserve the entry and close it without inventing a Core run.
fn finish_failed_scoped_start(state: &AppState, session_id: &str, turn_id: &str) {
    let completion = pre_dispatch_completion("ModelError");
    {
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get_mut(session_id) else {
            return;
        };
        if session.pending_turn_id.as_deref() != Some(turn_id) || session.active_turn_id.is_some() {
            return;
        }
        let Some(turn) = session.turns.iter_mut().find(|t| t.turn_id == turn_id) else {
            return;
        };
        turn.state = "finished".into();
        turn.completion = Some(completion.clone());
        session.pending_turn_id = None;
        if session.cancelling_turn_id.as_deref() == Some(turn_id) {
            session.cancelling_turn_id = None;
        }
        if session
            .pending_work_instruction_turn
            .as_ref()
            .is_some_and(|p| p.turn_id == turn_id)
        {
            session.pending_work_instruction_turn = None;
        }
        session.state = aggregate_web_session_state(&session.workers, "ready");
        agent_api::close_turn(state, session_id, Some(turn_id));
    }
    let record = ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: turn_id.into(),
        created_at_ms: now_ms_i64(),
        kind: ChatHistoryEventKind::Stats,
        content: "External request could not start.".into(),
        extra: BTreeMap::from([("completion".into(), completion.clone())]),
    };
    let history = append_history_record(state, session_id, &record);
    let snapshot = persist_web_session(state, session_id);
    if history.is_err() || snapshot.is_err() {
        state.runtime_log.record("external_start_failure_persist_failed",json!({"session_id":session_id,"turn_id":turn_id,"history_failed":history.is_err(),"snapshot_failed":snapshot.is_err()}));
    }
    publish_core_semantic(
        state,
        session_id,
        WireEvent::TurnFinished {
            session_id: session_id.into(),
            turn_id: Some(turn_id.into()),
            outcome: json!({"text":"", "message_id":Value::Null,"completion":completion}),
        },
    );
}

fn cancel_pending_work_instruction_turn(
    state: &AppState,
    session_id: &str,
    target_command_id: Option<&str>,
) -> Result<bool, String> {
    let completion = pre_dispatch_completion("CancelledByUser");
    let turn_id = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let Some(pending) = session.pending_work_instruction_turn.as_ref() else {
            return Ok(false);
        };
        if target_command_id.is_some() && pending.command_id.as_deref() != target_command_id {
            return Err("turn_cancel_target_mismatch".to_string());
        }
        let turn_id = session
            .pending_turn_id
            .clone()
            .ok_or_else(|| "pending_turn_missing".to_string())?;
        let turn = session
            .turns
            .iter_mut()
            .find(|turn| turn.turn_id == turn_id)
            .ok_or_else(|| "pending_turn_not_found".to_string())?;
        turn.state = "finished".to_string();
        turn.completion = Some(completion.clone());
        session.pending_work_instruction_turn = None;
        session.pending_turn_id = None;
        session.active_turn_id = None;
        session.cancelling_turn_id = None;
        session.state = aggregate_web_session_state(&session.workers, "ready");
        agent_api::close_turn(state, session_id, Some(&turn_id));
        turn_id
    };
    let mut extra = BTreeMap::new();
    extra.insert("completion".to_string(), completion.clone());
    append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: turn_id.clone(),
            created_at_ms: now_ms_i64(),
            kind: ChatHistoryEventKind::Stats,
            content: "Turn completed.".to_string(),
            extra,
        },
    )?;
    persist_web_session(state, session_id)?;
    publish_core_semantic(
        state,
        session_id,
        WireEvent::TurnFinished {
            session_id: session_id.to_string(),
            turn_id: Some(turn_id),
            outcome: json!({ "text": "", "message_id": Value::Null, "completion": completion }),
        },
    );
    Ok(true)
}

fn resolve_work_instruction_decision(
    state: &AppState,
    session_id: &str,
    request_id: Option<&str>,
    decision: HostDecision,
) -> Result<bool, String> {
    let pending = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let Some(pending) = session.pending_work_instruction_turn.as_ref() else {
            return Ok(false);
        };
        if request_id != Some(pending.request_id.as_str()) {
            return Err("topic_reply_request_id_mismatch".to_string());
        }
        session.work_instruction_allowed = Some(decision.as_bool());
        session.pending_work_instruction_turn.take()
    };
    let Some(pending) = pending else {
        return Ok(false);
    };
    if decision.as_bool() {
        if let Some(event) = work_instruction_notice_event(state, session_id) {
            publish_semantic(state, event);
        }
    }
    if let Some(key) = pending.external_key {
        // Ask reserves the Web turn before the worker has accepted it. Every
        // pre-dispatch failure must compensate exactly that reservation.
        let enqueue = (|| {
            if !agent_api::can_start(state, session_id, &key) {
                return Err("external_access_disabled".into());
            }
            let worker = refresh_worker_residents(state, session_id)?;
            let context = external_files_context(
                &pending.attachments,
                &session_prompt_boundaries(state, session_id)?,
            );
            let images = turn_image_parts_for(state, session_id, &pending.attachments)?;
            let token = agent_api::revocation_token(state, session_id, &key)?;
            let mut supplement =
                agent_core::UserSupplement::runtime(pending.text, context).with_images(images);
            supplement.external_request_id = Some(key.clone());
            worker.run_external_request_turn_with_revocation_tokens(
                vec![(supplement, pending.command_id)],
                &[token],
            )
        })();
        if let Err(error) = enqueue {
            finish_failed_scoped_start(state, session_id, &pending.turn_id);
            return Err(error);
        }
        return Ok(true);
    }
    let worker = refresh_worker_residents(state, session_id)?;
    let additional_context = session_context_with_roles(
        state,
        session_id,
        &pending.attachments,
        &pending.worker_roles,
    )?;
    if pending.legacy_external {
        worker.run_system_turn_with_command_id(
            format!(
                "{}\n{}",
                agent_core::EXTERNAL_LEGACY_REQUEST_FRAME,
                pending.text
            ),
            additional_context,
            pending.command_id,
        )?;
    } else if pending.direct_resume {
        worker.resume_turn_directly_with_command_id(additional_context, pending.command_id)?;
    } else if entry_kind_is_system_input(&pending.entry_kind) {
        worker.run_system_turn_with_command_id(
            pending.text,
            additional_context,
            pending.command_id,
        )?;
    } else {
        let images = turn_image_parts_for(state, session_id, &pending.attachments)?;
        worker.run_turn_with_command_id_and_images(
            pending.text,
            additional_context,
            pending.command_id,
            images,
        )?;
    }
    Ok(true)
}

fn update_all_worker_context_compress_threshold_percent(
    state: &AppState,
    percent: u8,
) -> Result<(), String> {
    let worker_ids = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .values()
        .flat_map(|session| {
            session
                .workers
                .iter()
                .map(|worker| worker.worker_id.clone())
        })
        .collect::<Vec<_>>();
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?;
    for worker_id in worker_ids {
        if let Some(handle) = manager.handle(&worker_id) {
            match handle.update_context_compress_threshold_percent(percent) {
                Ok(()) => {}
                Err(error) if error == "core_session_worker_stopped" => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn propagate_reasoning_default(state: &AppState, enabled: bool) -> Result<(), String> {
    update_all_worker_include_reasoning_in_context(state, enabled)?;
    // Unpinned Agents follow the system default immediately; a pinned
    // Agent keeps its own choice and its projection stays as is.
    for (session_id, runtime_profile) in follow_system_include_reasoning(state, enabled)? {
        publish_semantic(
            state,
            WireEvent::SessionRuntimeUpdated {
                session_id,
                runtime_profile,
            },
        );
    }
    Ok(())
}

fn update_all_worker_include_reasoning_in_context(
    state: &AppState,
    enabled: bool,
) -> Result<(), String> {
    let worker_ids = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .values()
        // The system switch is only the default: an Agent that pinned its own
        // choice keeps it.
        .filter(|session| {
            !session
                .runtime
                .env_overrides
                .contains_key("TIMEM_INCLUDE_REASONING_IN_CONTEXT")
        })
        .flat_map(|session| {
            session
                .workers
                .iter()
                .map(|worker| worker.worker_id.clone())
        })
        .collect::<Vec<_>>();
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?;
    let value = if enabled { "on" } else { "off" }.to_string();
    for worker_id in worker_ids {
        if let Some(handle) = manager.handle(&worker_id) {
            match handle.update_runtime_config(
                agent_core::RuntimeConfigField::IncludeReasoningInContext,
                value.clone(),
            ) {
                Ok(()) => {}
                Err(error) if error == "core_session_worker_stopped" => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn update_all_worker_model_tool_result_bytes(
    state: &AppState,
    max_bytes: usize,
) -> Result<(), String> {
    let worker_ids = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .values()
        .flat_map(|session| {
            session
                .workers
                .iter()
                .map(|worker| worker.worker_id.clone())
        })
        .collect::<Vec<_>>();
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned".to_string())?;
    for worker_id in worker_ids {
        if let Some(handle) = manager.handle(&worker_id) {
            match handle.update_model_tool_result_bytes(max_bytes) {
                Ok(()) => {}
                Err(error) if error == "core_session_worker_stopped" => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Ensures a user-initiated Turn has a live primary worker. Stopped workers
/// are intentionally retained in the manager so diagnostics can still see
/// their final state; they are not usable for execution and must be replaced
/// before a new Turn can be admitted.
fn ensure_session_primary_worker(state: &AppState, session_id: &str) -> Result<(), String> {
    let worker_id = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?
        .get(session_id)
        .map(|session| session.primary_worker_id.clone())
        .ok_or_else(|| "session_not_found".to_string())?;
    let lifecycle = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?
        .statuses()
        .into_iter()
        .find(|status| status.identity.worker_id == worker_id)
        .map(|status| status.state);
    if matches!(lifecycle, Some(CoreSessionWorkerLifecycleState::Running)) {
        return Ok(());
    }
    revive_session_primary_worker(state, session_id)
}

/// Replaces a missing/stopped primary worker in the same context. Session
/// history, roles, timers, cwd and runtime profile stay Host-owned; only the
/// execution worker is new. A context snapshot captured by SessionStop is
/// imported before the next Turn, preserving the model's dynamic context.
fn revive_session_primary_worker(state: &AppState, session_id: &str) -> Result<(), String> {
    let (old_worker_id, context_id, display_name, parent_worker_id, current_dir, context_exists) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let old_worker_id = session.primary_worker_id.clone();
        let old_worker = session
            .workers
            .iter()
            .find(|worker| worker.worker_id == old_worker_id)
            .cloned();
        let context_id = old_worker
            .as_ref()
            .map(|worker| worker.context_id.clone())
            .filter(|context_id| !context_id.is_empty())
            .or_else(|| {
                (!session.active_context_id.is_empty()).then(|| session.active_context_id.clone())
            })
            .unwrap_or_default();
        let context_exists = !context_id.is_empty()
            && session
                .contexts
                .iter()
                .any(|context| context.context_id == context_id);
        let display_name = old_worker
            .as_ref()
            .map(|worker| worker.display_name.clone());
        let parent_worker_id = old_worker
            .as_ref()
            .and_then(|worker| worker.parent_worker_id.clone());
        let current_dir = if session.current_dir.trim().is_empty() {
            state.template.current_dir.clone()
        } else {
            PathBuf::from(&session.current_dir)
        };
        (
            old_worker_id,
            context_id,
            display_name,
            parent_worker_id,
            current_dir,
            context_exists,
        )
    };

    if !old_worker_id.is_empty() {
        let shutdown_error = {
            let mut manager = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned")?;
            if manager.handle(&old_worker_id).is_some() {
                manager.shutdown_worker(&old_worker_id).err()
            } else {
                None
            }
        };
        if let Some(error) = shutdown_error {
            state.runtime_log.record(
                "session_worker_revival_old_shutdown_failed",
                json!({
                    "session_id": session_id,
                    "worker_id": old_worker_id,
                    "reason": error,
                }),
            );
            eprintln!(
                "[timem_web_warning] session_worker_revival_old_shutdown_failed session_id={session_id:?} worker_id={old_worker_id:?} reason={error}"
            );
        }
    }

    // Remove the stale projection before spawning. Otherwise the manager's
    // new worker and the dead worker would both be visible to the WebUI.
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session
            .workers
            .retain(|worker| worker.worker_id != old_worker_id);
        if !context_id.is_empty() {
            if let Some(context) = session
                .contexts
                .iter_mut()
                .find(|context| context.context_id == context_id)
            {
                context
                    .worker_ids
                    .retain(|worker_id| worker_id != &old_worker_id);
            }
        }
        if session.primary_worker_id == old_worker_id {
            session.primary_worker_id.clear();
        }
        session.state = aggregate_web_session_state(&session.workers, "ready");
    }

    let new_context_id = if context_exists {
        attach_worker_to_session_context(
            state,
            session_id,
            &context_id,
            display_name,
            parent_worker_id,
            true,
        )?;
        context_id
    } else {
        create_context_with_worker(
            state,
            session_id,
            current_dir,
            display_name,
            parent_worker_id,
            true,
        )?
        .0
    };

    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.active_context_id = new_context_id.clone();
        session.state = aggregate_web_session_state(&session.workers, "ready");
    }

    let restored = match restore_revived_session_prompt_context(state, session_id) {
        Ok(restored) => restored,
        Err(error) => {
            state.runtime_log.record(
                "session_worker_revival_context_restore_failed",
                json!({
                    "session_id": session_id,
                    "reason": error,
                }),
            );
            eprintln!(
                "[timem_web_warning] session_worker_revival_context_restore_failed session_id={session_id:?} reason={error}"
            );
            false
        }
    };
    if !restored {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        if let Some(session) = sessions.get_mut(session_id) {
            session.resume_notice_pending = true;
            if session.previous_memo_for_notice.is_none() {
                session.previous_memo_for_notice = session.active_memo.take();
            }
            session.state = aggregate_web_session_state(&session.workers, "ready");
        }
    }

    sync_worker_timers(state, session_id);
    let session_snapshot = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?
        .get(session_id)
        .cloned()
        .ok_or_else(|| "session_not_found".to_string())?;
    persist_web_session(state, session_id)?;
    publish_semantic(
        state,
        WireEvent::SessionUpdated {
            session: Box::new(session_snapshot),
        },
    );
    state.runtime_log.record(
        "session_worker_revived",
        json!({
            "session_id": session_id,
            "old_worker_id": old_worker_id,
            "context_id": new_context_id,
            "context_restored": restored,
        }),
    );
    Ok(())
}

fn primary_worker_handle(
    state: &AppState,
    session_id: &str,
) -> Result<CoreSessionWorkerHandle, String> {
    session_worker_handle(state, session_id, None)
}

fn session_worker_handle(
    state: &AppState,
    session_id: &str,
    requested_worker_id: Option<&str>,
) -> Result<CoreSessionWorkerHandle, String> {
    let worker_id = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let worker_id = requested_worker_id.unwrap_or(&session.primary_worker_id);
        if !session
            .workers
            .iter()
            .any(|worker| worker.worker_id == worker_id)
        {
            return Err("session_worker_scope_mismatch".to_string());
        }
        worker_id.to_string()
    };
    state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?
        .handle(&worker_id)
        .ok_or_else(|| "session_worker_not_found".to_string())
}

fn switch_session_bash_approval(
    state: &AppState,
    session_id: &str,
    mode: BashApprovalMode,
) -> Result<(), String> {
    // Update session runtime settings
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.runtime.settings.bash_approval_mode = mode;
        session.runtime.env.insert(
            "TIMEM_BASH_APPROVAL".to_string(),
            agent_core::bash_approval_mode_label(mode).to_string(),
        );
        session.runtime_profile.bash_approval =
            agent_core::bash_approval_mode_label(mode).to_string();
    }
    // Notify all workers in the session
    let worker_ids = session_worker_ids(state, session_id)?;
    let manager = state
        .manager
        .lock()
        .map_err(|_| "worker_manager_poisoned")?;
    for worker_id in &worker_ids {
        if let Some(handle) = manager.handle(worker_id) {
            let _ = handle.update_bash_approval(mode);
        }
    }
    drop(manager);
    persist_web_session(state, session_id)
}

fn normalize_model_endpoint_input(
    existing: Option<&ModelEndpointConfig>,
    mut input: ModelEndpointInput,
) -> Result<ModelEndpointConfig, String> {
    let model = nonempty_text(input.model, "model endpoint model")?;
    // A preset id survives only while it still names the model being saved;
    // the editor keeps the id when the user types another model name.
    input.catalog_id = agent_core::model_catalog::consistent_id(
        input.catalog_id.as_deref(),
        input.requirements.version,
        input.requirements.provider.as_deref(),
        &model,
    );
    let name = nonempty_text(input.name, "model endpoint name")?;
    let api_protocol = nonempty_text(input.api_protocol, "model endpoint api protocol")?;
    let response_protocol =
        nonempty_text(input.response_protocol, "model endpoint response protocol")?;
    let base_url = nonempty_text(input.base_url, "model endpoint base url")?;
    let api_key = input.api_key.unwrap_or_else(|| {
        existing
            .map(|item| item.api_key.clone())
            .unwrap_or_default()
    });
    if !api_key.is_empty() {
        validate_api_key(&api_key)
            .map_err(|error| format!("invalid_model_endpoint_api_key:{error}"))?;
    }
    let mut http_headers = input.http_headers;
    if let Some(existing) = existing {
        for (name, value) in &mut http_headers {
            if value == "****" {
                if let Some(previous) = existing.http_headers.get(name) {
                    *value = previous.clone();
                }
            }
        }
    }
    agent_core::validate_model_http_headers(&http_headers)
        .map_err(|error| format!("invalid_model_endpoint_headers:{error}"))?;
    let mut request_fields = input.request_fields;
    if let Some(existing) = existing {
        for (name, value) in &mut request_fields {
            if value == &Value::String("****".to_string()) {
                if let Some(previous) = existing.request_fields.get(name) {
                    *value = previous.clone();
                }
            }
        }
    }
    agent_core::validate_model_request_fields(&request_fields)
        .map_err(|error| format!("invalid_model_endpoint_request_fields:{error}"))?;
    let private_ca_pem = input.private_ca_pem.unwrap_or_else(|| {
        existing
            .map(|item| item.private_ca_pem.clone())
            .unwrap_or_default()
    });
    if !private_ca_pem.is_empty() {
        agent_core::validate_model_private_ca_pem(&private_ca_pem)
            .map_err(|error| format!("invalid_model_endpoint_private_ca:{error}"))?;
    }
    if input.stream
        && !matches!(
            api_protocol.as_str(),
            "openai-compatible" | "openai-responses"
        )
    {
        return Err("model_endpoint_stream_requires_openai_compatible".to_string());
    }
    let reasoning_effort = input
        .reasoning_effort
        .clone()
        .filter(|value| !value.trim().is_empty());
    if let Some(effort) = &reasoning_effort {
        if api_protocol == "anthropic" {
            return Err("model_endpoint_reasoning_effort_requires_openai_protocol".to_string());
        }
        let mut options = agent_core::OpenAiCompatibleOptions::default();
        agent_core::apply_openai_compatible_env_value(
            &mut options,
            "TIMEM_REASONING_EFFORT",
            effort,
        )
        .map_err(|error| format!("invalid_model_endpoint_reasoning_effort:{error:?}"))?;
    }
    let max_llm_input_tokens = input.max_llm_input_tokens;
    let max_llm_output_tokens = input.max_llm_output_tokens;
    if max_llm_input_tokens == 0 {
        return Err("invalid_model_endpoint_max_input_tokens".to_string());
    }
    if max_llm_output_tokens < 512 {
        return Err("invalid_model_endpoint_max_output_tokens".to_string());
    }
    if let Some(id) = input
        .catalog_id
        .as_ref()
        .filter(|_| input.requirements.version == 0)
    {
        agent_core::model_catalog::validate(
            id,
            &model,
            &api_protocol,
            reasoning_effort.as_deref(),
            max_llm_input_tokens,
            max_llm_output_tokens,
        )?;
    }
    let max_input_value = max_llm_input_tokens.to_string();
    let max_output_value = max_llm_output_tokens.to_string();
    let mut settings = testable_endpoint_validation_settings();
    for (key, value) in [
        ("TIMEM_MODEL", model.as_str()),
        ("TIMEM_API_PROTOCOL", api_protocol.as_str()),
        ("TIMEM_RESPONSE_PROTOCOL", response_protocol.as_str()),
        ("TIMEM_BASE_URL", base_url.as_str()),
        ("TIMEM_MAX_LLM_INPUT", max_input_value.as_str()),
        ("TIMEM_MAX_LLM_OUTPUT", max_output_value.as_str()),
    ] {
        let field = runtime_config_field_from_key(key)?;
        apply_runtime_config_value(
            &mut settings.config,
            &mut settings.bash_approval_mode,
            &mut settings.work_instruction_mode,
            &mut settings.include_reasoning_in_context,
            field,
            value,
        )
        .map_err(|error| format!("invalid_model_endpoint:{error:?}"))?;
    }
    settings.config.openai_compatible.catalog_id = input.catalog_id.clone();
    settings.config.openai_compatible.requirements = input.requirements.clone();
    settings.config.http_headers = http_headers.clone();
    settings.config.request_fields = request_fields.clone();
    settings.config.openai_compatible.reasoning_effort = reasoning_effort.clone();
    agent_core::model_requirements::validate_config(&settings.config)?;
    let endpoint_id = existing
        .map(|item| item.id.clone())
        .or(input.id)
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| unique_web_id("endpoint"));
    let function_calling = input.function_calling || api_protocol == "openai-responses";
    // The probe result belongs to one identity; a changed protocol, gateway or
    // model leaves the capability unknown until the next probe.
    let native_compaction_observation = existing
        .and_then(|item| item.native_compaction_observation.clone())
        .filter(|observation| {
            observation.identity
                == agent_core::native_compaction_identity_parts(&api_protocol, &base_url, &model)
        });
    let mut endpoint = ModelEndpointConfig {
        catalog_id: input.catalog_id,
        requirements: input.requirements,
        id: endpoint_id,
        name,
        model,
        api_protocol,
        response_protocol,
        base_url,
        max_llm_input_tokens,
        max_llm_output_tokens,
        stream: input.stream,
        api_key,
        http_headers,
        request_fields,
        allow_cross_origin_redirects: input.allow_cross_origin_redirects,
        private_ca_pem,
        reasoning_effort,
        function_calling,
        capability_probe: None,
        native_compaction: input.native_compaction,
        native_compaction_observation,
    };
    settings.config.interaction.native_tools_supported =
        model_endpoint_native_tools_knowledge(&endpoint);
    settings.config.interaction.capability_probe_endpoint_id = settings
        .config
        .interaction
        .native_tools_supported
        .is_none()
        .then(|| endpoint.id.clone());
    let capability_identity = agent_core::capability_probe_identity(&settings.config);
    endpoint.capability_probe = existing
        .and_then(|item| item.capability_probe.clone())
        .filter(|record| capability_identity.as_ref() == Some(&record.identity));
    Ok(endpoint)
}

fn testable_endpoint_validation_settings() -> RuntimeSettings {
    RuntimeSettings {
        config: ModelServiceConfig {
            interaction: Default::default(),
            model: "model".to_string(),
            base_url: "http://127.0.0.1".to_string(),
            api_key: String::new(),
            http_headers: Default::default(),
            request_fields: Default::default(),
            timeout_secs: 60,
            max_llm_output_tokens: 4_096,
            max_llm_input_tokens: 32_000,
            api_protocol: agent_core::ApiProtocol::OpenAiCompatible,
            response_protocol: ResponseProtocolKind::Xml,
            openai_compatible: agent_core::OpenAiCompatibleOptions::default(),
            http_transport: Default::default(),
        },
        bash_approval_mode: BashApprovalMode::Ask,
        work_instruction_mode: WorkInstructionLoadMode::Silent,
        include_reasoning_in_context: false,
        max_rounds: 50,
    }
}

fn model_endpoint_reports(state: &AppState) -> Result<Vec<ModelEndpointReport>, String> {
    let mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let health = state
        .model_endpoint_health
        .lock()
        .map_err(|_| "model_endpoint_health_poisoned".to_string())?;
    Ok(mem
        .model_endpoints
        .iter()
        .map(|endpoint| {
            let mut report = ModelEndpointReport::from(endpoint);
            if let Some(health_state) = health.get(&endpoint.id) {
                report.rate_limited_since_ms = health_state.rate_limited_since_ms;
                report.probing = health_state.probing;
            }
            report
        })
        .collect())
}

fn publish_endpoint_change(
    state: &AppState,
    previous_endpoint: Option<&ModelEndpointConfig>,
    updated_endpoint: &ModelEndpointConfig,
) -> Result<WireEvent, String> {
    let event = WireEvent::ModelEndpointsUpdated {
        endpoints: model_endpoint_reports(state)?,
    };
    publish_semantic(state, event.clone());
    if let Some(previous_endpoint) = previous_endpoint {
        for (session_id, runtime_profile) in
            sync_endpoint_runtime_fields(state, previous_endpoint, updated_endpoint)?
        {
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
    }
    Ok(event)
}

fn upsert_model_endpoint(state: &AppState, input: ModelEndpointInput) -> Result<String, String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let existing_index = input
        .id
        .as_ref()
        .and_then(|id| mem.model_endpoints.iter().position(|item| item.id == *id));
    let endpoint = normalize_model_endpoint_input(
        existing_index.map(|index| &mem.model_endpoints[index]),
        input,
    )?;
    if mem
        .model_endpoints
        .iter()
        .enumerate()
        .any(|(index, item)| Some(index) != existing_index && item.name == endpoint.name)
    {
        return Err("model_endpoint_name_conflict".to_string());
    }
    let endpoint_id = endpoint.id.clone();
    store_normalized_endpoint(&mut mem, existing_index, endpoint)?;
    Ok(endpoint_id)
}

fn store_normalized_endpoint(
    mem: &mut WebMemState,
    existing_index: Option<usize>,
    endpoint: ModelEndpointConfig,
) -> Result<(), String> {
    let mut next = mem.model_endpoints.clone();
    if let Some(index) = existing_index {
        next[index] = endpoint;
    } else {
        next.push(endpoint);
    }
    next.sort_by(|left, right| left.name.cmp(&right.name));
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    Ok(())
}

fn unique_import_name(base: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    for ordinal in 2u32.. {
        let candidate = format!("{base} {ordinal}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("the ordinal space cannot be exhausted before u32 overflow")
}

fn import_model_endpoints(
    state: &AppState,
    candidate_ids: &[String],
) -> Result<Vec<String>, String> {
    if candidate_ids.is_empty() {
        return Err("model_endpoint_import_selection_empty".to_string());
    }
    if candidate_ids.len() > MAX_MODEL_ENDPOINT_IMPORT_CANDIDATES {
        return Err("model_endpoint_import_selection_too_large".to_string());
    }
    let mut requested: Vec<String> = Vec::with_capacity(candidate_ids.len());
    for id in candidate_ids {
        let id = id.trim();
        if id.is_empty() {
            return Err("model_endpoint_import_candidate_id_empty".to_string());
        }
        if !requested.iter().any(|item| item == id) {
            requested.push(id.to_string());
        }
    }
    // Hold the pending-import lock through the apply so a concurrent scan
    // cannot replace the user-confirmed candidate set mid-import.
    let mut imports = state
        .model_endpoint_imports
        .lock()
        .map_err(|_| "model_endpoint_import_state_poisoned".to_string())?;
    let mut selected = Vec::new();
    let mut remaining = Vec::new();
    for candidate in imports.iter() {
        if requested.iter().any(|id| id == &candidate.id) {
            selected.push(candidate.clone());
        } else {
            remaining.push(candidate.clone());
        }
    }
    for id in &requested {
        if !selected.iter().any(|candidate| &candidate.id == id) {
            return Err(format!("model_endpoint_import_candidate_not_found:{id}"));
        }
    }
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut taken: BTreeSet<String> = mem
        .model_endpoints
        .iter()
        .map(|endpoint| endpoint.name.clone())
        .collect();
    let mut next = mem.model_endpoints.clone();
    let mut endpoint_ids = Vec::with_capacity(selected.len());
    for candidate in &selected {
        let name = unique_import_name(&candidate.name, &taken);
        taken.insert(name.clone());
        let api_key = if candidate.api_key.is_empty() {
            None
        } else {
            Some(candidate.api_key.clone())
        };
        let endpoint = normalize_model_endpoint_input(
            None,
            ModelEndpointInput {
                catalog_id: None,
                requirements: Default::default(),
                id: None,
                name,
                model: candidate.model.clone(),
                api_protocol: candidate.api_protocol.clone(),
                response_protocol: candidate.response_protocol.clone(),
                base_url: candidate.base_url.clone(),
                max_llm_input_tokens: candidate.max_llm_input_tokens,
                max_llm_output_tokens: candidate.max_llm_output_tokens,
                stream: candidate.stream,
                api_key,
                reasoning_effort: candidate.reasoning_effort.clone(),
                function_calling: true,
                native_compaction: true,
                http_headers: candidate.http_headers.clone(),
                request_fields: candidate.request_fields.clone(),
                allow_cross_origin_redirects: false,
                private_ca_pem: None,
            },
        )?;
        endpoint_ids.push(endpoint.id.clone());
        next.push(endpoint);
    }
    next.sort_by(|left, right| left.name.cmp(&right.name));
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    *imports = remaining;
    Ok(endpoint_ids)
}

fn model_endpoint_config_if_exists(
    state: &AppState,
    endpoint_id: &str,
) -> Result<Option<ModelEndpointConfig>, String> {
    Ok(state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .model_endpoints
        .iter()
        .find(|item| item.id == endpoint_id)
        .cloned())
}

fn model_endpoint_config(
    state: &AppState,
    endpoint_id: &str,
) -> Result<ModelEndpointConfig, String> {
    state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .model_endpoints
        .iter()
        .find(|item| item.id == endpoint_id)
        .cloned()
        .ok_or_else(|| "model_endpoint_not_found".to_string())
}

fn session_uses_model_endpoint(session: &WebSession, endpoint: &ModelEndpointConfig) -> bool {
    let config = &session.runtime.settings.config;
    let mut expected_reasoning = endpoint.reasoning_effort.clone();
    if let Some(reasoning_override) = session.runtime.reasoning_effort_override.as_deref() {
        let mut expected = config.clone();
        if project_endpoint_onto_config(&mut expected, endpoint).is_ok()
            && supported_reasoning_levels(&expected)
                .iter()
                .any(|level| level == reasoning_override)
        {
            expected_reasoning = Some(reasoning_override.to_string());
        }
    }
    config.model == endpoint.model
        && config.openai_compatible.catalog_id == endpoint.catalog_id
        && config.openai_compatible.requirements == endpoint.requirements
        && config.api_protocol.label() == endpoint.api_protocol
        && config.response_protocol.name() == endpoint.response_protocol
        && config.base_url == endpoint.base_url
        && config.max_llm_input_tokens == endpoint.max_llm_input_tokens
        && config.max_llm_output_tokens == endpoint.max_llm_output_tokens
        && config.openai_compatible.stream == endpoint.stream
        && config.openai_compatible.enable_thinking.is_none()
        && config.openai_compatible.reasoning_effort == expected_reasoning
        && config.api_key == endpoint.api_key
        && {
            let mut expected_headers = endpoint.http_headers.clone();
            apply_session_sticky_key_to_headers(&mut expected_headers, &session.session_id);
            config.http_headers == expected_headers
        }
        && config.request_fields == endpoint.request_fields
        && config.http_transport.allow_cross_origin_redirects
            == endpoint.allow_cross_origin_redirects
        && config.http_transport.private_ca_pem.as_deref()
            == (!endpoint.private_ca_pem.is_empty()).then_some(endpoint.private_ca_pem.as_str())
}

fn sync_endpoint_runtime_fields(
    state: &AppState,
    previous: &ModelEndpointConfig,
    updated: &ModelEndpointConfig,
) -> Result<Vec<(String, WebSessionRuntimeProfile)>, String> {
    let other_endpoints = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        mem.model_endpoints
            .iter()
            .filter(|endpoint| endpoint.id != previous.id)
            .cloned()
            .collect::<Vec<_>>()
    };
    let session_bindings = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .iter()
            .filter(|(_, session)| {
                session.runtime.model_endpoint_id.as_deref() == Some(previous.id.as_str())
                    || session.runtime.model_endpoint_ids.contains(&previous.id)
                    || (session.runtime.model_endpoint_id.is_none()
                        && session_uses_model_endpoint(session, previous)
                        && !other_endpoints
                            .iter()
                            .any(|endpoint| session_uses_model_endpoint(session, endpoint)))
            })
            .map(|(id, session)| (id.clone(), session.runtime.model_endpoint_ids.clone()))
            .collect::<Vec<_>>()
    };
    let mut updates = Vec::new();
    for (session_id, chain) in session_bindings {
        // Editing an endpoint must never collapse or otherwise rewrite the
        // user's chain. Busy Sessions take the durable-only path; idle Workers
        // receive a full fresh chain snapshot.
        let runtime_profile = if chain.is_empty() {
            apply_model_endpoint(state, &session_id, &updated.id)?
        } else {
            apply_model_endpoint_chain(state, &session_id, &chain)?
        };
        updates.push((session_id, runtime_profile));
    }
    Ok(updates)
}

// Resolve and publish the latest binding snapshot. A running worker applies
// it best-effort immediately before its next model API request.
fn refresh_bound_model_endpoint(state: &AppState, session_id: &str) -> Result<(), String> {
    let unbound = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .get(session_id)
            .ok_or("session_not_found")?
            .runtime
            .model_endpoint_id
            .is_none()
            && sessions
                .get(session_id)
                .is_some_and(|session| session.runtime.active_model_endpoint_id.is_none())
    };
    let mut migrated = false;
    if unbound {
        // Legacy migration requires a unique complete match, including secrets.
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get_mut(session_id).ok_or("session_not_found")?;
        let mut matches = mem
            .model_endpoints
            .iter()
            .filter(|endpoint| session_uses_model_endpoint(session, endpoint));
        let first = matches.next().map(|endpoint| endpoint.id.clone());
        if first.is_some() && matches.next().is_none() {
            session.runtime.model_endpoint_id = first;
            session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
            migrated = true;
        }
    }
    let id = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .get(session_id)
            .ok_or("session_not_found")?
            .runtime
            .model_endpoint_id
            .clone()
    };
    let chain = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        session.runtime.model_endpoint_ids.clone()
    };
    if !chain.is_empty() {
        // The primary equality check cannot observe edits to standby entries:
        // their configs live only in the Worker failover snapshot. Rebuild the
        // complete chain whenever the binding is refreshed.
        let runtime_profile = apply_model_endpoint_chain(state, session_id, &chain)?;
        publish_semantic(
            state,
            WireEvent::SessionRuntimeUpdated {
                session_id: session_id.to_string(),
                runtime_profile,
            },
        );
        return Ok(());
    }
    if id.is_none() {
        let needs_unbind = {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            sessions
                .get(session_id)
                .is_some_and(|session| session.runtime.active_model_endpoint_id.is_some())
        };
        if needs_unbind {
            let runtime_profile = unbind_session_model_endpoint(state, session_id)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id: session_id.to_string(),
                    runtime_profile,
                },
            );
        }
    }
    if let Some(id) = id {
        if migrated {
            persist_web_session(state, session_id)?;
        }
        let endpoint = model_endpoint_config(state, &id)?;
        let matches = {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions.get(session_id).ok_or("session_not_found")?;
            session_uses_model_endpoint(session, &endpoint)
                && model_endpoint_capability_projection_matches(
                    &session.runtime.settings.config,
                    &endpoint,
                )
        };
        if !matches || migrated {
            let runtime_profile = apply_model_endpoint(state, session_id, &id)?;
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id: session_id.to_string(),
                    runtime_profile,
                },
            );
        }
    }
    Ok(())
}

fn delete_model_endpoint(state: &AppState, endpoint_id: &str) -> Result<(), String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let mut next = mem.model_endpoints.clone();
    let before = next.len();
    next.retain(|item| item.id != endpoint_id);
    if next.len() == before {
        return Err("model_endpoint_not_found".to_string());
    }
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    Ok(())
}

fn delete_model_endpoints(state: &AppState, endpoint_ids: &[String]) -> Result<(), String> {
    if endpoint_ids.is_empty() || endpoint_ids.len() > MAX_MODEL_ENDPOINT_DELETE_IDS {
        return Err("model_endpoint_delete_selection_invalid".to_string());
    }
    let selected = endpoint_ids.iter().collect::<BTreeSet<_>>();
    if selected.len() != endpoint_ids.len() {
        return Err("model_endpoint_delete_selection_invalid".to_string());
    }
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    if selected.iter().any(|endpoint_id| {
        !mem.model_endpoints
            .iter()
            .any(|endpoint| endpoint.id == **endpoint_id)
    }) {
        return Err("model_endpoint_not_found".to_string());
    }
    let mut retained = Vec::with_capacity(mem.model_endpoints.len() - selected.len());
    for endpoint in &mem.model_endpoints {
        if !selected.contains(&endpoint.id) {
            retained.push(endpoint.clone());
        }
    }
    save_model_endpoints(&mem.layout.memory_dir(), &retained)?;
    mem.model_endpoints = retained;
    Ok(())
}

struct ModelEndpointSecrets {
    api_key: String,
    http_headers: BTreeMap<String, String>,
    request_fields: BTreeMap<String, Value>,
    private_ca_pem: String,
}

fn model_endpoint_secrets(
    state: &AppState,
    endpoint_id: &str,
) -> Result<ModelEndpointSecrets, String> {
    state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .model_endpoints
        .iter()
        .find(|item| item.id == endpoint_id)
        .map(|item| ModelEndpointSecrets {
            api_key: item.api_key.clone(),
            http_headers: item.http_headers.clone(),
            request_fields: item.request_fields.clone(),
            private_ca_pem: item.private_ca_pem.clone(),
        })
        .ok_or_else(|| "model_endpoint_not_found".to_string())
}

fn normalized_endpoint_base_url(value: &str) -> &str {
    value.trim().trim_end_matches('/')
}

fn model_endpoint_native_tools_knowledge(endpoint: &ModelEndpointConfig) -> Option<bool> {
    if endpoint.api_protocol == "openai-responses" {
        return Some(true);
    }
    if !endpoint.function_calling {
        return Some(false);
    }
    let template = endpoint.catalog_id.as_deref().and_then(|id| {
        agent_core::model_catalog::models()
            .iter()
            .find(|model| model.id == id)
    })?;
    let protocol = template
        .protocols
        .iter()
        .find(|protocol| protocol.protocol == endpoint.api_protocol)?;
    let provider = endpoint
        .requirements
        .provider
        .as_deref()
        .unwrap_or(template.provider.as_str());
    if endpoint.model != template.model
        || provider != template.provider
        || normalized_endpoint_base_url(&endpoint.base_url)
            != normalized_endpoint_base_url(&protocol.base_url)
    {
        return None;
    }
    match protocol.function_calling {
        agent_core::model_catalog::FunctionCallingSupport::Supported
        | agent_core::model_catalog::FunctionCallingSupport::Conditional => Some(true),
        agent_core::model_catalog::FunctionCallingSupport::Unsupported
        | agent_core::model_catalog::FunctionCallingSupport::Unknown => None,
    }
}

/// Whether the catalog documents this endpoint's model as taking image
/// input: `Some(false)` only when the entry the endpoint names (by catalog
/// id) matches the endpoint's model and provider and does not list `image`
/// among its input modalities. The base URL is not part of the match: the
/// capability is the model's, and a local proxy to the same model has the
/// same one. `None` for anything the catalog does not say (a model it does
/// not name is never assumed text-only, and never assumed to see).
fn model_endpoint_images_knowledge(endpoint: &ModelEndpointConfig) -> Option<bool> {
    let template = endpoint.catalog_id.as_deref().and_then(|id| {
        agent_core::model_catalog::models()
            .iter()
            .find(|model| model.id == id)
    })?;
    let provider = endpoint
        .requirements
        .provider
        .as_deref()
        .unwrap_or(template.provider.as_str());
    if endpoint.model != template.model || provider != template.provider {
        return None;
    }
    Some(template.input_modalities.iter().any(|m| m == "image"))
}

/// Whether images may enter this Agent's model as image parts: what the
/// catalog documents for the Agent's bound endpoint, and yes when nothing
/// is documented (a model the catalog does not name is not guessed at).
fn session_takes_images(state: &AppState, session_id: &str) -> bool {
    let endpoint_id = {
        let Ok(sessions) = state.sessions.lock() else {
            return true;
        };
        sessions
            .get(session_id)
            .and_then(|session| session.runtime.model_endpoint_id.clone())
    };
    let Some(endpoint_id) = endpoint_id else {
        return true;
    };
    let Ok(mem) = state.mem.lock() else {
        return true;
    };
    mem.model_endpoints
        .iter()
        .find(|endpoint| endpoint.id == endpoint_id)
        .and_then(model_endpoint_images_knowledge)
        .unwrap_or(true)
}

fn project_model_endpoint_capability(
    config: &mut ModelServiceConfig,
    endpoint: &ModelEndpointConfig,
) {
    let knowledge = model_endpoint_native_tools_knowledge(endpoint);
    config.interaction.native_tools_supported = knowledge;
    config.interaction.model_endpoint_id = Some(endpoint.id.clone());
    config.interaction.capability_probe_endpoint_id =
        knowledge.is_none().then(|| endpoint.id.clone());
    let identity = agent_core::capability_probe_identity(config);
    config.interaction.persisted_capability_probe = knowledge
        .is_none()
        .then(|| endpoint.capability_probe.clone())
        .flatten()
        .filter(|record| identity.as_ref() == Some(&record.identity));
}

fn model_endpoint_capability_projection_matches(
    config: &ModelServiceConfig,
    endpoint: &ModelEndpointConfig,
) -> bool {
    let mut expected = config.clone();
    project_model_endpoint_capability(&mut expected, endpoint);
    config.interaction.native_tools_supported == expected.interaction.native_tools_supported
        && config.interaction.capability_probe_endpoint_id
            == expected.interaction.capability_probe_endpoint_id
        && config.interaction.persisted_capability_probe
            == expected.interaction.persisted_capability_probe
}

fn project_endpoint_onto_config(
    config: &mut ModelServiceConfig,
    endpoint: &ModelEndpointConfig,
) -> Result<(), String> {
    config.model = endpoint.model.clone();
    config.api_protocol = agent_core::parse_api_protocol(&endpoint.api_protocol)?;
    config.response_protocol = ResponseProtocolKind::from_name(&endpoint.response_protocol);
    config.base_url = endpoint.base_url.clone();
    config.max_llm_input_tokens = endpoint.max_llm_input_tokens;
    config.max_llm_output_tokens = endpoint.max_llm_output_tokens;
    config.openai_compatible.catalog_id = endpoint.catalog_id.clone();
    config.openai_compatible.requirements = endpoint.requirements.clone();
    config.openai_compatible.enable_thinking = None;
    config.openai_compatible.reasoning_effort = endpoint.reasoning_effort.clone();
    config.openai_compatible.stream = endpoint.stream;
    config.api_key = endpoint.api_key.clone();
    config.http_headers = endpoint.http_headers.clone();
    config.request_fields = endpoint.request_fields.clone();
    config.http_transport = agent_core::ModelHttpTransportOptions {
        allow_cross_origin_redirects: endpoint.allow_cross_origin_redirects,
        private_ca_pem: (!endpoint.private_ca_pem.is_empty())
            .then_some(endpoint.private_ca_pem.clone()),
    };
    project_model_endpoint_capability(config, endpoint);
    config.interaction.native_compaction.enabled = endpoint.native_compaction;
    let native_compaction_identity = agent_core::native_compaction_identity(config);
    config.interaction.native_compaction.observation = endpoint
        .native_compaction_observation
        .clone()
        .filter(|observation| observation.identity == native_compaction_identity);
    Ok(())
}

fn session_sticky_key(session_id: &str) -> String {
    format!("timem-{session_id}")
}

fn apply_session_sticky_key_to_headers(headers: &mut BTreeMap<String, String>, session_id: &str) {
    let Some(name) = headers
        .keys()
        .find(|name| name.eq_ignore_ascii_case(SESSION_STICKY_HEADER))
        .cloned()
    else {
        return;
    };
    headers.insert(name, session_sticky_key(session_id));
}

fn apply_session_sticky_key(config: &mut ModelServiceConfig, session_id: &str) {
    apply_session_sticky_key_to_headers(&mut config.http_headers, session_id);
}

fn supported_reasoning_levels(config: &ModelServiceConfig) -> Vec<String> {
    if let Some(levels) = &config.openai_compatible.requirements.allowed_reasoning {
        return levels.clone();
    }
    agent_core::model_requirements::capabilities(config)
        .map(|model| model.efforts.clone())
        .unwrap_or_default()
}

/// Effective per-endpoint "allow automatic adjustment" switch. The map only
/// records explicit opt-outs, so an absent entry (new session, legacy session,
/// newly bound endpoint) means on.
fn endpoint_reasoning_auto_adjust_enabled(map: &BTreeMap<String, bool>, endpoint_id: &str) -> bool {
    map.get(endpoint_id).copied().unwrap_or(true)
}

/// Projects the user's per-endpoint "allow automatic adjustment" switch onto
/// the live config so Core can decide whether the `reason_effort` tool is
/// offered for this turn. Absent means on.
fn apply_session_reasoning_auto_adjust(config: &mut ModelServiceConfig, enabled: Option<bool>) {
    config.interaction.reasoning_auto_adjust = enabled.unwrap_or(true);
}

fn apply_session_reasoning_override(
    config: &mut ModelServiceConfig,
    reasoning_effort_override: Option<&str>,
) {
    let Some(effort) = reasoning_effort_override else {
        return;
    };
    if supported_reasoning_levels(config)
        .iter()
        .any(|level| level == effort)
    {
        config.openai_compatible.enable_thinking = None;
        config.openai_compatible.reasoning_effort = Some(effort.to_string());
    }
}

/// Effective session reasoning selection for one endpoint: the per-endpoint
/// override wins, then falls back to the session-wide choice.
fn session_endpoint_reasoning_override<'a>(
    runtime: &'a WebSessionRuntime,
    endpoint_id: &str,
) -> Option<&'a str> {
    runtime
        .endpoint_reasoning_efforts
        .get(endpoint_id)
        .map(String::as_str)
        .or(runtime.reasoning_effort_override.as_deref())
}

/// Per-endpoint session input-token window; keeps the projected endpoint
/// default when no session override exists.
fn apply_session_endpoint_input_override(
    config: &mut ModelServiceConfig,
    runtime: &WebSessionRuntime,
    endpoint_id: &str,
) {
    if let Some(tokens) = runtime.endpoint_max_input_tokens.get(endpoint_id) {
        config.max_llm_input_tokens = *tokens;
    }
}

fn bind_endpoint_to_runtime(
    runtime: &mut WebSessionRuntime,
    session_id: &str,
    endpoint: &ModelEndpointConfig,
) -> Result<(), String> {
    project_endpoint_onto_config(&mut runtime.settings.config, endpoint)?;
    apply_session_sticky_key(&mut runtime.settings.config, session_id);
    if let Some(tokens) = runtime.endpoint_max_input_tokens.get(&endpoint.id) {
        runtime.settings.config.max_llm_input_tokens = *tokens;
    }
    let reasoning_override =
        session_endpoint_reasoning_override(runtime, &endpoint.id).map(str::to_string);
    apply_session_reasoning_override(&mut runtime.settings.config, reasoning_override.as_deref());
    apply_session_reasoning_auto_adjust(
        &mut runtime.settings.config,
        runtime
            .endpoint_reasoning_auto_adjust
            .get(&endpoint.id)
            .copied(),
    );

    runtime.model_endpoint_id = Some(endpoint.id.clone());
    runtime.active_model_endpoint_id = Some(endpoint.id.clone());
    let endpoint_env = session_cached_env_values(&runtime.settings);
    for key in ENDPOINT_OWNED_ENV_KEYS {
        if let Some(value) = endpoint_env.get(key) {
            runtime.env_overrides.insert(key.to_string(), value.clone());
        }
    }
    runtime.env.extend(endpoint_env);
    // A downgraded Host may have retained transport values it did not own.
    // They must not override the newly selected endpoint on save.
    for key in CACHED_MODEL_HTTP_TRANSPORT_ENV_KEYS {
        runtime.forward_compatible_cache.remove(*key);
    }
    Ok(())
}

fn model_endpoint_session_candidate(
    session: &WebSession,
    endpoint: &ModelEndpointConfig,
) -> Result<WebSession, String> {
    let mut candidate = session.clone();
    bind_endpoint_to_runtime(&mut candidate.runtime, &candidate.session_id, endpoint)?;
    candidate.max_llm_input_tokens = candidate.runtime.settings.config.max_llm_input_tokens;
    candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);
    Ok(candidate)
}

#[derive(Clone)]
struct WorkerModelServiceRoute {
    config: ModelServiceConfig,
    failover: Vec<ModelServiceConfig>,
}

fn worker_model_service_route_for_session(
    state: &AppState,
    session: &WebSession,
) -> Result<WorkerModelServiceRoute, String> {
    let mut config = session.runtime.settings.config.clone();
    apply_session_sticky_key(&mut config, &session.session_id);
    let active_endpoint_id = config.interaction.model_endpoint_id.as_deref();
    let endpoints = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?
        .model_endpoints
        .clone();
    let mut failover = Vec::new();
    for endpoint_id in &session.runtime.model_endpoint_ids {
        if active_endpoint_id == Some(endpoint_id.as_str()) {
            continue;
        }
        // A stored chain can reference an endpoint deleted after it was set.
        // A vanished standby must not poison the whole route: skip it so the
        // active config keeps working and failover stays available.
        let Some(endpoint) = endpoints
            .iter()
            .find(|endpoint| endpoint.id == *endpoint_id)
        else {
            continue;
        };
        let mut fallback = config.clone();
        project_endpoint_onto_config(&mut fallback, endpoint)?;
        apply_session_sticky_key(&mut fallback, &session.session_id);
        apply_session_endpoint_input_override(&mut fallback, &session.runtime, endpoint_id);
        apply_session_reasoning_override(
            &mut fallback,
            session_endpoint_reasoning_override(&session.runtime, endpoint_id),
        );
        apply_session_reasoning_auto_adjust(
            &mut fallback,
            session
                .runtime
                .endpoint_reasoning_auto_adjust
                .get(endpoint_id)
                .copied(),
        );
        failover.push(fallback);
    }
    Ok(WorkerModelServiceRoute { config, failover })
}

fn rollback_worker_model_service_configs(
    handles: &[timem_session::CoreSessionWorkerHandle],
    route: &WorkerModelServiceRoute,
) -> Result<(), String> {
    let mut first_error = None;
    for handle in handles.iter().rev() {
        if let Err(error) = handle.replace_model_service_config_with_failover(
            route.config.clone(),
            route.failover.clone(),
        ) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn endpoint_apply_error_with_rollback(
    handles: &[timem_session::CoreSessionWorkerHandle],
    previous: &WorkerModelServiceRoute,
    error: String,
) -> String {
    match rollback_worker_model_service_configs(handles, previous) {
        Ok(()) => error,
        Err(rollback) => format!("model_endpoint_apply_rollback_failed:{error}:{rollback}"),
    }
}

fn commit_model_endpoint_candidate(
    state: &AppState,
    session_id: &str,
    mut candidate: WebSession,
    previous_route: WorkerModelServiceRoute,
    handles: &[timem_session::CoreSessionWorkerHandle],
) -> Result<WebSessionRuntimeProfile, String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let Some(session) = sessions.get_mut(session_id) else {
        return Err(endpoint_apply_error_with_rollback(
            handles,
            &previous_route,
            "session_not_found".to_string(),
        ));
    };
    candidate.external_input = session.external_input;
    candidate.accepts_external_input = session.accepts_external_input;
    candidate
        .external_access
        .clone_from(&session.external_access);
    candidate
        .user_system_prompt
        .clone_from(&session.user_system_prompt);
    if let Err(error) = persist_web_session_candidate(state, &candidate) {
        return Err(endpoint_apply_error_with_rollback(
            handles,
            &previous_route,
            error,
        ));
    }
    let profile = candidate.runtime_profile.clone();
    session.runtime = candidate.runtime;
    session.max_llm_input_tokens = candidate.max_llm_input_tokens;
    session.runtime_profile = profile.clone();
    Ok(profile)
}

fn apply_model_endpoint(
    state: &AppState,
    session_id: &str,
    endpoint_id: &str,
) -> Result<WebSessionRuntimeProfile, String> {
    let chain = vec![endpoint_id.to_string()];
    apply_model_endpoint_chain(state, session_id, &chain)
}

fn endpoint_in_rate_limit_cooldown(health: &ModelEndpointHealthState, now: u128) -> bool {
    health.rate_limited_since_ms.is_some_and(|since| {
        now.saturating_sub(since) < MODEL_ENDPOINT_RATE_LIMIT_COOLDOWN.as_millis()
    })
}

/// Whether the automatic scanner should re-probe this endpoint now. The
/// cadence is anchored on the last completed probe as well as the rate-limit
/// age, so a probe that ends in a transport error is retried on the same
/// bounded interval instead of on every scan tick.
fn endpoint_due_for_auto_probe(entry: &ModelEndpointHealthState, now: u128) -> bool {
    if entry.probing {
        return false;
    }
    let threshold = MODEL_ENDPOINT_AUTO_PROBE_AFTER.as_millis();
    let Some(since) = entry.rate_limited_since_ms else {
        return false;
    };
    now.saturating_sub(since) >= threshold
        && entry
            .last_probe_ms
            .is_none_or(|last| now.saturating_sub(last) >= threshold)
}

/// First chain entry that exists and is outside its rate-limit cooldown.
/// When every entry is cooling down, the first existing entry is returned so
/// the turn still attempts the user's first preference (and surfaces its
/// error) instead of failing without a model call.
fn first_available_chain_endpoint<'a>(
    chain: &[String],
    endpoints: &'a [ModelEndpointConfig],
    health: &BTreeMap<String, ModelEndpointHealthState>,
    now: u128,
) -> Option<&'a ModelEndpointConfig> {
    let mut first_existing = None;
    let mut first_available = None;
    for endpoint in chain
        .iter()
        .filter_map(|id| endpoints.iter().find(|candidate| candidate.id == *id))
    {
        if first_existing.is_none() {
            first_existing = Some(endpoint);
        }
        let cooled_down = health
            .get(&endpoint.id)
            .is_none_or(|state| !endpoint_in_rate_limit_cooldown(state, now));
        if first_available.is_none() && cooled_down {
            first_available = Some(endpoint);
        }
    }
    first_available.or(first_existing)
}

fn apply_model_endpoint_chain(
    state: &AppState,
    session_id: &str,
    endpoint_ids: &[String],
) -> Result<WebSessionRuntimeProfile, String> {
    apply_model_endpoint_candidate(state, session_id, endpoint_ids, |_| Ok(()))
}

/// Shared apply path. `prepare` may adjust the cloned session's per-endpoint
/// overrides before the route is bound, so the override the user approved and
/// the route that is activated are projected, applied and persisted from one
/// candidate: there is no "switch first, tune later" window.
fn apply_model_endpoint_candidate(
    state: &AppState,
    session_id: &str,
    endpoint_ids: &[String],
    prepare: impl FnOnce(&mut WebSession) -> Result<(), String>,
) -> Result<WebSessionRuntimeProfile, String> {
    if endpoint_ids.is_empty() {
        return unbind_session_model_endpoint(state, session_id);
    }
    if endpoint_ids.len() > MAX_MODEL_ENDPOINT_CHAIN
        || endpoint_ids.iter().collect::<BTreeSet<_>>().len() != endpoint_ids.len()
    {
        return Err("model_endpoint_chain_invalid".to_string());
    }
    // Stored chains can reference endpoints that were deleted after the
    // session persisted them. Prune stale references so a deleted standby
    // cannot wedge every later submission, and persist the surviving chain so
    // the session self-heals. Fail closed only when nothing resolves.
    let (pruned_ids, endpoints) = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        let mut pruned_ids = Vec::with_capacity(endpoint_ids.len());
        let mut endpoints = Vec::with_capacity(endpoint_ids.len());
        for endpoint_id in endpoint_ids {
            if let Some(endpoint) = mem
                .model_endpoints
                .iter()
                .find(|item| &item.id == endpoint_id)
            {
                pruned_ids.push(endpoint_id.clone());
                endpoints.push(endpoint.clone());
            }
        }
        (pruned_ids, endpoints)
    };
    if endpoints.is_empty() {
        return Err("model_endpoint_not_found".to_string());
    }
    let active = {
        let health = state
            .model_endpoint_health
            .lock()
            .map_err(|_| "model_endpoint_health_poisoned".to_string())?;
        let Some(active) =
            first_available_chain_endpoint(&pruned_ids, &endpoints, &health, now_ms())
        else {
            return Err("model_endpoint_not_found".to_string());
        };
        active.clone()
    };
    let (mut candidate, previous_route, base_config) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        // One clone: the per-endpoint overrides are adjusted on it, then the
        // route is bound in place, so the override the user approved and the
        // route that is activated are projected, applied and persisted from
        // one candidate. No "switch first, tune later" window, no second
        // clone of the session history.
        let mut candidate = session.clone();
        prepare(&mut candidate)?;
        bind_endpoint_to_runtime(&mut candidate.runtime, &candidate.session_id, &active)?;
        candidate.max_llm_input_tokens = candidate.runtime.settings.config.max_llm_input_tokens;
        candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);
        (
            candidate,
            worker_model_service_route_for_session(state, session)?,
            session.runtime.settings.config.clone(),
        )
    };
    candidate.runtime.model_endpoint_ids = pruned_ids;
    candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);
    let mut failover = Vec::new();
    for endpoint in &endpoints {
        if endpoint.id == active.id {
            continue;
        }
        let mut config = base_config.clone();
        project_endpoint_onto_config(&mut config, endpoint)?;
        apply_session_sticky_key(&mut config, &candidate.session_id);
        apply_session_endpoint_input_override(&mut config, &candidate.runtime, &endpoint.id);
        apply_session_reasoning_override(
            &mut config,
            session_endpoint_reasoning_override(&candidate.runtime, &endpoint.id),
        );
        apply_session_reasoning_auto_adjust(
            &mut config,
            candidate
                .runtime
                .endpoint_reasoning_auto_adjust
                .get(&endpoint.id)
                .copied(),
        );
        failover.push(config);
    }

    let worker_ids = session_worker_ids(state, session_id)?;
    let handles = {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        worker_ids
            .iter()
            .map(|worker_id| {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut applied = Vec::new();
    for handle in &handles {
        if let Err(error) = handle.replace_model_service_config_with_failover(
            candidate.runtime.settings.config.clone(),
            failover.clone(),
        ) {
            return Err(endpoint_apply_error_with_rollback(
                &applied,
                &previous_route,
                error,
            ));
        }
        applied.push(handle.clone());
    }
    commit_model_endpoint_candidate(state, session_id, candidate, previous_route, &applied)
}

fn update_session_reasoning_effort(
    state: &AppState,
    session_id: &str,
    reasoning_effort: &str,
) -> Result<WebSessionRuntimeProfile, String> {
    let (mut candidate, previous_route, active_endpoint) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        let active_endpoint_id = session
            .runtime
            .active_model_endpoint_id
            .as_deref()
            .or(session.runtime.model_endpoint_id.as_deref())
            .ok_or("session_model_endpoint_not_bound")?;
        let endpoint = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?
            .model_endpoints
            .iter()
            .find(|endpoint| endpoint.id == active_endpoint_id)
            .cloned()
            .ok_or("model_endpoint_not_found")?;
        (
            session.clone(),
            worker_model_service_route_for_session(state, session)?,
            endpoint,
        )
    };

    let mut active_config = candidate.runtime.settings.config.clone();
    project_endpoint_onto_config(&mut active_config, &active_endpoint)?;
    apply_session_sticky_key(&mut active_config, session_id);
    // An empty selection means "follow the model default": drop the session
    // override instead of validating it as a concrete level. Re-projecting
    // above already restored the endpoint's own reasoning configuration.
    let clear_override = reasoning_effort.trim().is_empty();
    if !clear_override
        && !supported_reasoning_levels(&active_config)
            .iter()
            .any(|level| level == reasoning_effort)
    {
        return Err("session_reasoning_effort_unsupported".to_string());
    }
    candidate.runtime.reasoning_effort_override = if clear_override {
        None
    } else {
        Some(reasoning_effort.to_string())
    };
    apply_session_reasoning_override(
        &mut active_config,
        session_endpoint_reasoning_override(&candidate.runtime, &active_endpoint.id),
    );
    candidate.runtime.settings.config = active_config;
    candidate
        .runtime
        .env
        .extend(session_cached_env_values(&candidate.runtime.settings));
    candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);
    let next_route = worker_model_service_route_for_session(state, &candidate)?;

    let worker_ids = session_worker_ids(state, session_id)?;
    let handles = {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        worker_ids
            .iter()
            .map(|worker_id| {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut applied = Vec::new();
    for handle in &handles {
        if let Err(error) = handle.replace_model_service_config_with_failover(
            next_route.config.clone(),
            next_route.failover.clone(),
        ) {
            return Err(endpoint_apply_error_with_rollback(
                &applied,
                &previous_route,
                error,
            ));
        }
        applied.push(handle.clone());
    }
    commit_model_endpoint_candidate(state, session_id, candidate, previous_route, &applied)
}

/// Shared apply path for per-endpoint session overrides: refreshes the live
/// route of the targeted endpoint when it is active and persists the updated
/// runtime. The override must target an endpoint in the session chain.
fn update_session_endpoint_override(
    state: &AppState,
    session_id: &str,
    endpoint_id: &str,
    mutate: impl FnOnce(&mut WebSession) -> Result<(), String>,
) -> Result<WebSessionRuntimeProfile, String> {
    let endpoint_id = endpoint_id.to_string();
    let (mut candidate, previous_route, active_endpoint) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        if !session.runtime.model_endpoint_ids.contains(&endpoint_id) {
            return Err("session_model_endpoint_not_in_chain".to_string());
        }
        let active_id = session
            .runtime
            .active_model_endpoint_id
            .as_deref()
            .or(session.runtime.model_endpoint_id.as_deref())
            .ok_or("session_model_endpoint_not_bound")?;
        let endpoint = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?
            .model_endpoints
            .iter()
            .find(|endpoint| endpoint.id == active_id)
            .cloned()
            .ok_or("model_endpoint_not_found")?;
        (
            session.clone(),
            worker_model_service_route_for_session(state, session)?,
            endpoint,
        )
    };

    mutate(&mut candidate)?;

    // Re-project the live config when the override targets the active route so
    // the change takes effect before the next model API request.
    let active_id = candidate
        .runtime
        .active_model_endpoint_id
        .as_deref()
        .or(candidate.runtime.model_endpoint_id.as_deref());
    if active_id == Some(endpoint_id.as_str()) {
        let mut active_config = candidate.runtime.settings.config.clone();
        project_endpoint_onto_config(&mut active_config, &active_endpoint)?;
        apply_session_sticky_key(&mut active_config, session_id);
        apply_session_endpoint_input_override(&mut active_config, &candidate.runtime, &endpoint_id);
        apply_session_reasoning_override(
            &mut active_config,
            session_endpoint_reasoning_override(&candidate.runtime, &endpoint_id),
        );
        apply_session_reasoning_auto_adjust(
            &mut active_config,
            candidate
                .runtime
                .endpoint_reasoning_auto_adjust
                .get(&endpoint_id)
                .copied(),
        );
        candidate.runtime.settings.config = active_config;
        candidate
            .runtime
            .env
            .extend(session_cached_env_values(&candidate.runtime.settings));
    }
    candidate.max_llm_input_tokens = candidate.runtime.settings.config.max_llm_input_tokens;
    candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);
    let next_route = worker_model_service_route_for_session(state, &candidate)?;

    let worker_ids = session_worker_ids(state, session_id)?;
    let handles = {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        worker_ids
            .iter()
            .map(|worker_id| {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut applied = Vec::new();
    for handle in &handles {
        if let Err(error) = handle.replace_model_service_config_with_failover(
            next_route.config.clone(),
            next_route.failover.clone(),
        ) {
            return Err(endpoint_apply_error_with_rollback(
                &applied,
                &previous_route,
                error,
            ));
        }
        applied.push(handle.clone());
    }
    commit_model_endpoint_candidate(state, session_id, candidate, previous_route, &applied)
}

/// Per-endpoint session reasoning effort. An empty selection clears the
/// per-endpoint override so the endpoint falls back to the session-wide
/// choice, mirroring `update_session_reasoning_effort`.
fn update_session_endpoint_reasoning_effort(
    state: &AppState,
    session_id: &str,
    endpoint_id: &str,
    reasoning_effort: &str,
) -> Result<WebSessionRuntimeProfile, String> {
    let effort = reasoning_effort.trim().to_string();
    let endpoint_id_owned = endpoint_id.to_string();
    update_session_endpoint_override(state, session_id, endpoint_id, |candidate| {
        let clear_override = effort.is_empty();
        if !clear_override {
            // Validate against a freshly projected config for this endpoint.
            let endpoint = state
                .mem
                .lock()
                .map_err(|_| "mem_state_poisoned".to_string())?
                .model_endpoints
                .iter()
                .find(|endpoint| endpoint.id == endpoint_id_owned.as_str())
                .cloned()
                .ok_or("model_endpoint_not_found")?;
            let mut projected = candidate.runtime.settings.config.clone();
            project_endpoint_onto_config(&mut projected, &endpoint)?;
            if !supported_reasoning_levels(&projected).contains(&effort) {
                return Err("session_reasoning_effort_unsupported".to_string());
            }
        }
        let runtime = &mut candidate.runtime;
        if runtime
            .active_model_endpoint_id
            .as_ref()
            .or(runtime.model_endpoint_id.as_ref())
            == Some(&endpoint_id_owned)
        {
            let revision = &mut runtime
                .settings
                .config
                .interaction
                .reasoning_selection_revision;
            *revision = revision
                .checked_add(1)
                .ok_or("reasoning_selection_revision_exhausted")?;
        }
        if clear_override {
            candidate
                .runtime
                .endpoint_reasoning_efforts
                .remove(&endpoint_id_owned);
        } else {
            candidate
                .runtime
                .endpoint_reasoning_efforts
                .insert(endpoint_id_owned, effort.clone());
        }
        Ok(())
    })
}

/// Per-endpoint "allow automatic adjustment" switch. Absent means on, so the
/// map only keeps explicit opt-outs; turning it on removes the entry.
fn update_session_endpoint_reasoning_auto_adjust(
    state: &AppState,
    session_id: &str,
    endpoint_id: &str,
    enabled: bool,
) -> Result<WebSessionRuntimeProfile, String> {
    let endpoint_id_owned = endpoint_id.to_string();
    update_session_endpoint_override(state, session_id, endpoint_id, |candidate| {
        if enabled {
            candidate
                .runtime
                .endpoint_reasoning_auto_adjust
                .remove(&endpoint_id_owned);
        } else {
            candidate
                .runtime
                .endpoint_reasoning_auto_adjust
                .insert(endpoint_id_owned, false);
        }
        Ok(())
    })
}

/// Per-endpoint session input-token window. `None` clears the override so the
/// endpoint falls back to its configured default.
fn update_session_endpoint_max_input_tokens(
    state: &AppState,
    session_id: &str,
    endpoint_id: &str,
    max_input_tokens: Option<u32>,
) -> Result<WebSessionRuntimeProfile, String> {
    if max_input_tokens == Some(0) {
        return Err("session_max_input_tokens_invalid".to_string());
    }
    let endpoint_id_owned = endpoint_id.to_string();
    update_session_endpoint_override(state, session_id, endpoint_id, |candidate| {
        match max_input_tokens {
            Some(tokens) => {
                candidate
                    .runtime
                    .endpoint_max_input_tokens
                    .insert(endpoint_id_owned, tokens);
            }
            None => {
                candidate
                    .runtime
                    .endpoint_max_input_tokens
                    .remove(&endpoint_id_owned);
            }
        }
        Ok(())
    })
}

/// Applies the per-Agent "include thinking chain in context" choice to its
/// runtime state. `Some` pins an explicit override (which restore keeps);
/// `None` drops the pin so the Agent inherits `inherited`, the system switch.
fn apply_session_include_reasoning(
    runtime: &mut WebSessionRuntime,
    choice: Option<bool>,
    inherited: bool,
) -> bool {
    let enabled = choice.unwrap_or(inherited);
    let value = if enabled { "on" } else { "off" }.to_string();
    runtime.settings.include_reasoning_in_context = enabled;
    match choice {
        Some(_) => {
            runtime.env_overrides.insert(
                "TIMEM_INCLUDE_REASONING_IN_CONTEXT".to_string(),
                value.clone(),
            );
        }
        None => {
            runtime
                .env_overrides
                .remove("TIMEM_INCLUDE_REASONING_IN_CONTEXT");
        }
    }
    runtime
        .env
        .insert("TIMEM_INCLUDE_REASONING_IN_CONTEXT".to_string(), value);
    enabled
}

fn update_session_include_reasoning_in_context(
    state: &AppState,
    session_id: &str,
    enabled: Option<bool>,
) -> Result<WebSessionRuntimeProfile, String> {
    let inherited = state
        .template
        .settings
        .lock()
        .map_err(|_| "template_settings_poisoned".to_string())?
        .include_reasoning_in_context;
    let value = if enabled.unwrap_or(inherited) {
        "on"
    } else {
        "off"
    }
    .to_string();
    let worker_ids = session_worker_ids(state, session_id)?;
    {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        for worker_id in &worker_ids {
            manager
                .handle(worker_id)
                .ok_or_else(|| "session_worker_not_found".to_string())?
                .update_runtime_config(
                    agent_core::RuntimeConfigField::IncludeReasoningInContext,
                    value.clone(),
                )?;
        }
    }
    let runtime_profile = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        apply_session_include_reasoning(&mut session.runtime, enabled, inherited);
        session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
        session.runtime_profile.clone()
    };
    persist_web_session(state, session_id)?;
    Ok(runtime_profile)
}

/// Refreshes every Agent that did not pin its own thinking-in-context choice
/// so its projection matches the live Core after the system switch changed.
fn follow_system_include_reasoning(
    state: &AppState,
    enabled: bool,
) -> Result<Vec<(String, WebSessionRuntimeProfile)>, String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let mut updated = Vec::new();
    for (session_id, session) in sessions.iter_mut() {
        if session
            .runtime
            .env_overrides
            .contains_key("TIMEM_INCLUDE_REASONING_IN_CONTEXT")
            || session.runtime_profile.include_reasoning_in_context == enabled
        {
            continue;
        }
        apply_session_include_reasoning(&mut session.runtime, None, enabled);
        session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
        updated.push((session_id.clone(), session.runtime_profile.clone()));
    }
    Ok(updated)
}

/// Removes any endpoint binding and restores the template default
/// model-service configuration for the Session.
fn unbind_session_model_endpoint(
    state: &AppState,
    session_id: &str,
) -> Result<WebSessionRuntimeProfile, String> {
    let (previous_route, mut candidate, overrides) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions.get(session_id).ok_or("session_not_found")?;
        (
            worker_model_service_route_for_session(state, session)?,
            session.clone(),
            session.runtime.env_overrides.clone(),
        )
    };
    let mut filtered_overrides = overrides;
    for key in ENDPOINT_OWNED_ENV_KEYS {
        filtered_overrides.remove(key);
    }
    let mut settings = state.template.session_settings(&filtered_overrides)?;
    apply_session_sticky_key(&mut settings.config, session_id);
    let session_env = state.template.session_env(&settings, &filtered_overrides);
    candidate.runtime.settings = settings;
    candidate.runtime.env = session_env;
    candidate.runtime.env_overrides = filtered_overrides;
    for key in CACHED_MODEL_HTTP_TRANSPORT_ENV_KEYS {
        candidate.runtime.forward_compatible_cache.remove(*key);
    }
    candidate.runtime.model_endpoint_id = None;
    candidate.runtime.active_model_endpoint_id = None;
    candidate.runtime.model_endpoint_ids = Vec::new();
    candidate.max_llm_input_tokens = candidate.runtime.settings.config.max_llm_input_tokens;
    candidate.runtime_profile = WebSessionRuntimeProfile::from_runtime(&candidate.runtime);

    let worker_ids = session_worker_ids(state, session_id)?;
    let handles = {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        worker_ids
            .iter()
            .map(|worker_id| {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut applied = Vec::new();
    for handle in &handles {
        if let Err(error) =
            handle.replace_model_service_config(candidate.runtime.settings.config.clone())
        {
            return Err(endpoint_apply_error_with_rollback(
                &applied,
                &previous_route,
                error,
            ));
        }
        applied.push(handle.clone());
    }
    commit_model_endpoint_candidate(state, session_id, candidate, previous_route, &applied)
}

fn mark_endpoint_rate_limited(state: &AppState, endpoint_id: &str, now: u128) -> bool {
    match state.model_endpoint_health.lock() {
        Ok(mut health) => {
            let entry = health.entry(endpoint_id.to_string()).or_default();
            let changed = entry.rate_limited_since_ms != Some(now);
            entry.rate_limited_since_ms = Some(now);
            entry.probing = false;
            changed
        }
        Err(_) => false,
    }
}

/// Probes one endpoint. Ok(true) = available, Ok(false) = rate-limited,
/// Err = other transport error (availability judgement unchanged).
/// Responses endpoints only: the trigger is a Responses input item type. An
/// endpoint without a key cannot answer a probe.
fn native_compaction_probe_applicable(endpoint: &ModelEndpointConfig) -> bool {
    endpoint.api_protocol == "openai-responses" && !endpoint.api_key.is_empty()
}

fn native_compaction_observation_is_current(endpoint: &ModelEndpointConfig) -> bool {
    endpoint
        .native_compaction_observation
        .as_ref()
        .is_some_and(|observation| {
            observation.identity
                == agent_core::native_compaction_identity_parts(
                    &endpoint.api_protocol,
                    &endpoint.base_url,
                    &endpoint.model,
                )
        })
}

/// Saving re-asks endpoints that are unknown or answered "unsupported": the
/// gateway may have gained the capability since the last probe.
fn native_compaction_probe_due_on_save(endpoint: &ModelEndpointConfig) -> bool {
    native_compaction_probe_applicable(endpoint)
        && endpoint
            .native_compaction_observation
            .as_ref()
            .is_none_or(|observation| {
                !native_compaction_observation_is_current(endpoint) || !observation.supported
            })
}

/// A restart re-asks only unknown endpoints; a recorded "unsupported" stands
/// until the user saves the endpoint again.
fn native_compaction_probe_due_at_startup(endpoint: &ModelEndpointConfig) -> bool {
    native_compaction_probe_applicable(endpoint)
        && endpoint
            .native_compaction_observation
            .as_ref()
            .is_none_or(|_| !native_compaction_observation_is_current(endpoint))
}

/// Probes whether the endpoint folds a tiny window into an opaque compaction
/// item. `Err` leaves the capability unknown (transport trouble, protocol
/// rejected); the answer is only remembered for the identity that gave it.
fn probe_model_endpoint_native_compaction(
    endpoint: &ModelEndpointConfig,
    base_config: &ModelServiceConfig,
) -> Result<agent_core::NativeCompactionObservation, String> {
    let mut config = base_config.clone();
    project_endpoint_onto_config(&mut config, endpoint)?;
    let identity = agent_core::native_compaction_identity(&config);
    let http_request = agent_core::prepare_native_compaction_probe_request(&config)?;
    let mut client = HttpModelClient::default();
    let audit_file = std::env::temp_dir().join(format!(
        "timem_model_endpoint_compaction_probe_{}.jsonl",
        endpoint.id
    ));
    match client.native_compact(&config, &http_request, &audit_file, &mut || false) {
        Ok(_) => Ok(agent_core::NativeCompactionObservation {
            identity,
            supported: true,
            reason: "compaction_item_observed".to_string(),
        }),
        Err(agent_core::NativeCompactionFailure::Unsupported(reason)) => {
            Ok(agent_core::NativeCompactionObservation {
                identity,
                supported: false,
                reason,
            })
        }
        Err(agent_core::NativeCompactionFailure::Transient(reason)) => Err(reason),
    }
}

/// Stores or clears a probe result for the endpoint as long as its identity is
/// unchanged. A stale record (endpoint edited meanwhile) is ignored.
fn persist_native_compaction_observation(
    state: &AppState,
    endpoint_id: &str,
    observation: agent_core::NativeCompactionObservation,
) -> Result<(), String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let Some(index) = mem
        .model_endpoints
        .iter()
        .position(|endpoint| endpoint.id == endpoint_id)
    else {
        return Ok(());
    };
    if !native_compaction_probe_applicable(&mem.model_endpoints[index])
        || observation.identity
            != agent_core::native_compaction_identity_parts(
                &mem.model_endpoints[index].api_protocol,
                &mem.model_endpoints[index].base_url,
                &mem.model_endpoints[index].model,
            )
    {
        return Ok(());
    }
    if mem.model_endpoints[index]
        .native_compaction_observation
        .as_ref()
        == Some(&observation)
    {
        return Ok(());
    }
    let mut next = mem.model_endpoints.clone();
    next[index].native_compaction_observation = Some(observation);
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    Ok(())
}

/// Clears a stored observation (Core observed success after an "unsupported"
/// record, so the record no longer holds). A stale or missing record is a no-op.
fn clear_native_compaction_observation(state: &AppState, endpoint_id: &str) -> Result<(), String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let Some(index) = mem
        .model_endpoints
        .iter()
        .position(|endpoint| endpoint.id == endpoint_id)
    else {
        return Ok(());
    };
    if mem.model_endpoints[index]
        .native_compaction_observation
        .is_none()
    {
        return Ok(());
    }
    let mut next = mem.model_endpoints.clone();
    next[index].native_compaction_observation = None;
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    Ok(())
}

/// Probes one endpoint synchronously, persists the answer, re-broadcasts the
/// endpoint reports and lets bound Sessions pick the result up.
fn run_native_compaction_probe(state: &AppState, endpoint_id: &str) {
    let prepared = model_endpoint_config_if_exists(state, endpoint_id)
        .ok()
        .flatten()
        .and_then(|endpoint| {
            state
                .template
                .settings
                .lock()
                .ok()
                .map(|settings| (endpoint, settings.config.clone()))
        });
    let Some((endpoint, base_config)) = prepared else {
        return;
    };
    match probe_model_endpoint_native_compaction(&endpoint, &base_config) {
        Ok(observation) => {
            if persist_native_compaction_observation(state, endpoint_id, observation).is_err() {
                return;
            }
            if let Ok(updated) = model_endpoint_reports(state) {
                publish_semantic(
                    state,
                    WireEvent::ModelEndpointsUpdated { endpoints: updated },
                );
            }
            refresh_sessions_bound_to_endpoints(state, &[endpoint_id.to_string()]);
        }
        Err(error) => state.runtime_log.record(
            "native_compaction_probe_failed",
            json!({ "endpoint_id": endpoint_id, "error": error }),
        ),
    }
}

/// Probes one endpoint on a dedicated thread so a slow gateway never blocks
/// the command that triggered the probe.
fn spawn_native_compaction_probe(state: &AppState, endpoint_id: &str) {
    let state = state.clone();
    let endpoint_id = endpoint_id.to_string();
    let _ = std::thread::Builder::new()
        .name("timem-native-compaction-probe".to_string())
        .spawn(move || run_native_compaction_probe(&state, &endpoint_id));
}

/// Probes Responses endpoints whose capability is still unknown, sequentially
/// so a restart never bursts every gateway at once.
fn spawn_startup_native_compaction_probes(state: &AppState) {
    let endpoint_ids = state
        .mem
        .lock()
        .map(|mem| {
            mem.model_endpoints
                .iter()
                .filter(|endpoint| native_compaction_probe_due_at_startup(endpoint))
                .map(|endpoint| endpoint.id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if endpoint_ids.is_empty() {
        return;
    }
    let state = state.clone();
    let _ = std::thread::Builder::new()
        .name("timem-native-compaction-probe".to_string())
        .spawn(move || {
            for endpoint_id in endpoint_ids {
                run_native_compaction_probe(&state, &endpoint_id);
            }
        });
}

fn probe_model_endpoint(
    endpoint: &ModelEndpointConfig,
    base_config: &ModelServiceConfig,
) -> Result<bool, String> {
    let mut config = base_config.clone();
    project_endpoint_onto_config(&mut config, endpoint)?;
    let mut client = HttpModelClient::default();
    let request = agent_core::negotiation::model_availability_probe_request();
    let audit_file =
        std::env::temp_dir().join(format!("timem_model_endpoint_probe_{}.jsonl", endpoint.id));
    match client.call_model_interaction(&config, &request, &audit_file, &mut || false) {
        Ok(_) => Ok(true),
        Err(error) => {
            if is_model_rate_limited_error(&error) {
                Ok(false)
            } else {
                Err(error)
            }
        }
    }
}

fn apply_model_endpoint_probe_result(
    state: &AppState,
    endpoint_id: &str,
    result: Result<bool, String>,
) {
    let now = now_ms();
    if let Ok(mut health) = state.model_endpoint_health.lock() {
        let entry = health.entry(endpoint_id.to_string()).or_default();
        entry.probing = false;
        entry.last_probe_ms = Some(now);
        match result {
            Ok(true) => entry.rate_limited_since_ms = None,
            Ok(false) => entry.rate_limited_since_ms = Some(now),
            Err(_) => {}
        }
    }
}

/// Commits one probe result and immediately re-resolves Sessions bound to the
/// endpoint. A recovered higher-priority entry therefore switches back before
/// the remaining probes finish; transport errors leave the availability
/// judgement unchanged and need no re-selection.
fn commit_model_endpoint_probe_result(
    state: &AppState,
    endpoint_id: &str,
    result: Result<bool, String>,
) {
    let availability_changed = result.is_ok();
    apply_model_endpoint_probe_result(state, endpoint_id, result);
    if availability_changed {
        refresh_sessions_bound_to_endpoints(state, &[endpoint_id.to_string()]);
    }
}

fn refresh_sessions_bound_to_endpoints(state: &AppState, endpoint_ids: &[String]) {
    let session_ids = state
        .sessions
        .lock()
        .ok()
        .map(|sessions| {
            sessions
                .iter()
                .filter(|(_, session)| {
                    session
                        .runtime
                        .model_endpoint_ids
                        .iter()
                        .any(|id| endpoint_ids.contains(id))
                })
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for session_id in session_ids {
        if let Err(error) = refresh_bound_model_endpoint(state, &session_id) {
            eprintln!(
                "[timem_web_debug_error] session_id={session_id:?} reason=model_endpoint_refresh_failed:{error}"
            );
        }
    }
}

/// Marks every endpoint as probing, broadcasts, and probes them
/// sequentially on a dedicated thread. Completion re-broadcasts the merged
/// availability report and refreshes bound Sessions.
fn refresh_model_endpoint_availability(state: &AppState) -> Result<(), String> {
    let endpoints = {
        let mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        mem.model_endpoints.clone()
    };
    {
        let mut health = state
            .model_endpoint_health
            .lock()
            .map_err(|_| "model_endpoint_health_poisoned".to_string())?;
        for endpoint in &endpoints {
            health.entry(endpoint.id.clone()).or_default().probing = true;
        }
    }
    publish_semantic(
        state,
        WireEvent::ModelEndpointsUpdated {
            endpoints: model_endpoint_reports(state)?,
        },
    );
    let state = state.clone();
    std::thread::Builder::new()
        .name("timem-model-endpoint-probe".to_string())
        .spawn(move || {
            let base_config = state
                .template
                .settings
                .lock()
                .map(|settings| settings.config.clone())
                .ok();
            for endpoint in &endpoints {
                let result = base_config
                    .as_ref()
                    .ok_or_else(|| "template_settings_poisoned".to_string())
                    .and_then(|base| probe_model_endpoint(endpoint, base));
                commit_model_endpoint_probe_result(&state, &endpoint.id, result);
                if let Ok(updated) = model_endpoint_reports(&state) {
                    publish_semantic(
                        &state,
                        WireEvent::ModelEndpointsUpdated { endpoints: updated },
                    );
                }
            }
        })
        .map_err(|_| "model_endpoint_probe_spawn_failed".to_string())?;
    Ok(())
}

/// Periodically re-probes endpoints that have stayed rate-limited long past
/// the auto-probe threshold so recovered endpoints return to rotation.
fn spawn_model_endpoint_health_scanner(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("timem-model-endpoint-health".to_string())
        .spawn(move || loop {
            std::thread::sleep(MODEL_ENDPOINT_HEALTH_SCAN_INTERVAL);
            let candidate_ids = state
                .model_endpoint_health
                .lock()
                .ok()
                .map(|health| {
                    let now = now_ms();
                    health
                        .iter()
                        .filter(|(_, entry)| endpoint_due_for_auto_probe(entry, now))
                        .map(|(id, _)| id.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if candidate_ids.is_empty() {
                continue;
            }
            {
                let Ok(mut health) = state.model_endpoint_health.lock() else {
                    continue;
                };
                for id in &candidate_ids {
                    health.entry(id.clone()).or_default().probing = true;
                }
            }
            if let Ok(updated) = model_endpoint_reports(&state) {
                publish_semantic(
                    &state,
                    WireEvent::ModelEndpointsUpdated { endpoints: updated },
                );
            }
            let base_config = state
                .template
                .settings
                .lock()
                .ok()
                .map(|settings| settings.config.clone());
            for endpoint_id in &candidate_ids {
                let endpoint = match model_endpoint_config_if_exists(&state, endpoint_id) {
                    Ok(Some(endpoint)) => endpoint,
                    Ok(None) => {
                        apply_model_endpoint_probe_result(&state, endpoint_id, Ok(true));
                        continue;
                    }
                    Err(_) => continue,
                };
                let result = base_config
                    .as_ref()
                    .ok_or_else(|| "template_settings_poisoned".to_string())
                    .and_then(|base| probe_model_endpoint(&endpoint, base));
                commit_model_endpoint_probe_result(&state, endpoint_id, result);
                if let Ok(updated) = model_endpoint_reports(&state) {
                    publish_semantic(
                        &state,
                        WireEvent::ModelEndpointsUpdated { endpoints: updated },
                    );
                }
            }
        });
}

/// Removes deleted endpoint ids from every bound Session chain and re-applies
/// the remaining chain (or unbinds when the chain empties).
fn prune_deleted_model_endpoint_bindings(
    state: &AppState,
    deleted: &BTreeSet<String>,
) -> Result<(), String> {
    let affected = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        sessions
            .iter()
            .filter(|(_, session)| {
                session
                    .runtime
                    .model_endpoint_ids
                    .iter()
                    .any(|id| deleted.contains(id))
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>()
    };
    for session_id in affected {
        let remaining = {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            sessions
                .get(&session_id)
                .map(|session| {
                    session
                        .runtime
                        .model_endpoint_ids
                        .iter()
                        .filter(|id| !deleted.contains(*id))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        // Best-effort: a busy Session keeps its durable-only binding update
        // path, and the next turn boundary reconciles the worker chain.
        let profile = if remaining.is_empty() {
            unbind_session_model_endpoint(state, &session_id).ok()
        } else {
            apply_model_endpoint_chain(state, &session_id, &remaining).ok()
        };
        if let Some(runtime_profile) = profile {
            publish_semantic(
                state,
                WireEvent::SessionRuntimeUpdated {
                    session_id,
                    runtime_profile,
                },
            );
        }
    }
    Ok(())
}

fn update_session_api_key(
    state: &AppState,
    session_id: &str,
    api_key: String,
) -> Result<WebSessionRuntimeProfile, String> {
    if api_key.len() > 8 * 1024 {
        return Err("session_api_key_too_large".to_string());
    }
    if !api_key.is_empty() {
        validate_api_key(&api_key).map_err(|error| format!("invalid_session_api_key:{error}"))?;
    }
    if session_has_active_turn(state, session_id)? {
        return Err("session_api_key_update_while_working".to_string());
    }

    let worker_ids = session_worker_ids(state, session_id)?;
    {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        for worker_id in &worker_ids {
            manager
                .handle(worker_id)
                .ok_or_else(|| "session_worker_not_found".to_string())?
                .update_api_key(api_key.clone())?;
        }
    }

    let runtime_profile = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.runtime.settings.config.api_key = api_key.clone();
        session
            .runtime
            .env
            .insert("TIMEM_API_KEY".to_string(), api_key);
        session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
        session.runtime_profile.clone()
    };
    persist_web_session(state, session_id)?;
    Ok(runtime_profile)
}

fn session_api_key(state: &AppState, session_id: &str) -> Result<String, String> {
    state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .map(|session| session.runtime.settings.config.api_key.clone())
        .ok_or_else(|| "session_not_found".to_string())
}

fn update_session_runtime_setting(
    state: &AppState,
    session_id: &str,
    key: &str,
    value: &str,
) -> Result<(String, WebSessionRuntimeProfile), String> {
    if key == "TIMEM_MAX_ROUNDS" {
        let max_rounds = parse_round_budget(value)?;
        let normalized_value = round_budget_value(max_rounds);
        let worker_ids = session_worker_ids(state, session_id)?;
        {
            let manager = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned".to_string())?;
            for worker_id in &worker_ids {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())?
                    .update_max_rounds(max_rounds)?;
            }
        }
        let runtime_profile = {
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            session.runtime.settings.max_rounds = max_rounds;
            session
                .runtime
                .env
                .insert(key.to_string(), normalized_value.clone());
            session
                .runtime
                .env_overrides
                .insert(key.to_string(), normalized_value.clone());
            session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
            session.runtime_profile.clone()
        };
        persist_web_session(state, session_id)?;
        return Ok((normalized_value, runtime_profile));
    }
    const OPENAI_COMPATIBLE_KEYS: [&str; 6] = [
        "TIMEM_MODEL_CATALOG_ID",
        "TIMEM_MODEL_REQUIREMENTS",
        "TIMEM_ENABLE_THINKING",
        "TIMEM_REASONING_EFFORT",
        "TIMEM_STREAM",
        "TIMEM_OPENAI_CACHE_MODE",
    ];
    if OPENAI_COMPATIBLE_KEYS.contains(&key) {
        let worker_ids = session_worker_ids(state, session_id)?;
        let mut settings = {
            let sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            sessions
                .get(session_id)
                .ok_or_else(|| "session_not_found".to_string())?
                .runtime
                .settings
                .clone()
        };
        agent_core::apply_openai_compatible_env_value(
            &mut settings.config.openai_compatible,
            key,
            value,
        )?;
        let normalized_value = session_cached_env_values(&settings)
            .get(key)
            .cloned()
            .ok_or_else(|| "missing_session_runtime_config_value".to_string())?;
        {
            let manager = state
                .manager
                .lock()
                .map_err(|_| "worker_manager_poisoned".to_string())?;
            for worker_id in &worker_ids {
                manager
                    .handle(worker_id)
                    .ok_or_else(|| "session_worker_not_found".to_string())?
                    .update_openai_compatible_config(key.to_string(), normalized_value.clone())?;
            }
        }
        let runtime_profile = {
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            session.runtime.settings = settings;
            session
                .runtime
                .env
                .extend(session_cached_env_values(&session.runtime.settings));
            session
                .runtime
                .env_overrides
                .insert(key.to_string(), normalized_value.clone());
            session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
            session.runtime_profile.clone()
        };
        persist_web_session(state, session_id)?;
        return Ok((normalized_value, runtime_profile));
    }
    let field = runtime_config_field_from_key(key)?;
    let worker_ids = session_worker_ids(state, session_id)?;
    let mut settings = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.runtime.settings.clone()
    };
    let effect = apply_runtime_config_value(
        &mut settings.config,
        &mut settings.bash_approval_mode,
        &mut settings.work_instruction_mode,
        &mut settings.include_reasoning_in_context,
        field,
        value,
    )
    .map_err(|error| format!("invalid_session_runtime_config:{error:?}"))?;
    let report = agent_core::runtime_config_apply_report(
        &settings.config,
        settings.bash_approval_mode,
        settings.work_instruction_mode,
        settings.include_reasoning_in_context,
        field,
        effect,
    );

    {
        let manager = state
            .manager
            .lock()
            .map_err(|_| "worker_manager_poisoned".to_string())?;
        for worker_id in &worker_ids {
            manager
                .handle(worker_id)
                .ok_or_else(|| "session_worker_not_found".to_string())?
                .update_runtime_config(field, report.value.clone())?;
        }
    }

    let runtime_profile = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        session.runtime.settings = settings;
        session
            .runtime
            .env
            .extend(session_cached_env_values(&session.runtime.settings));
        if field == agent_core::RuntimeConfigField::IncludeReasoningInContext {
            // An explicit per-Agent choice outranks the system default and
            // survives a restore like any other explicit override.
            session
                .runtime
                .env_overrides
                .insert(key.to_string(), report.value.clone());
        }
        session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
        session.max_llm_input_tokens = session.runtime.settings.config.max_llm_input_tokens;
        if field == agent_core::RuntimeConfigField::WorkInstructions {
            session.work_instruction = build_work_instruction_view(
                state,
                session_id,
                Path::new(&session.current_dir),
                session.runtime.settings.work_instruction_mode,
                session.work_instruction_selection.as_ref(),
            )?;
        }
        session.runtime_profile.clone()
    };
    persist_web_session(state, session_id)?;
    Ok((report.value, runtime_profile))
}

fn propagate_runtime_config_to_sessions(
    state: &AppState,
    field: agent_core::RuntimeConfigField,
    value: &str,
) {
    // Collect all session IDs and their worker IDs
    let session_worker_pairs: Vec<(String, Vec<String>)> = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        sessions
            .iter()
            .map(|(sid, session)| {
                let worker_ids: Vec<String> = session
                    .workers
                    .iter()
                    .map(|w| w.worker_id.clone())
                    .collect();
                (sid.clone(), worker_ids)
            })
            .collect()
    };

    // Update each session's runtime settings
    {
        let Ok(mut sessions) = state.sessions.lock() else {
            return;
        };
        for (sid, _) in &session_worker_pairs {
            if let Some(session) = sessions.get_mut(sid.as_str()) {
                let settings = &mut session.runtime.settings;
                let _ = agent_core::apply_runtime_config_value(
                    &mut settings.config,
                    &mut settings.bash_approval_mode,
                    &mut settings.work_instruction_mode,
                    &mut settings.include_reasoning_in_context,
                    field,
                    value,
                );
                // Update the runtime_profile for UI display
                session.runtime_profile = WebSessionRuntimeProfile::from_runtime(&session.runtime);
                session
                    .runtime
                    .env
                    .extend(session_cached_env_values(&session.runtime.settings));
            }
        }
    }

    // Notify all workers
    let Ok(manager) = state.manager.lock() else {
        return;
    };
    for (_, worker_ids) in &session_worker_pairs {
        for worker_id in worker_ids {
            if let Some(handle) = manager.handle(worker_id) {
                let _ = handle.update_runtime_config(field, value.to_string());
            }
        }
    }
    drop(manager);
    for (session_id, _) in &session_worker_pairs {
        let _ = persist_web_session(state, session_id);
    }
}

fn relay_topic_reply_to_requesting_worker(
    state: &AppState,
    session_id: &str,
    requesting_worker_id: Option<&str>,
    reply: TopicReply,
) -> Result<(), String> {
    // The browser has one user-facing conversation per Session. worker_id is
    // only the return address used to relay that visible decision to the worker
    // whose core request is waiting.
    session_worker_handle(state, session_id, requesting_worker_id)?.reply_to_request(reply)
}

fn primary_worker_scope(state: &AppState, session_id: &str) -> Result<(String, String), String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let worker = session
        .workers
        .iter()
        .find(|worker| worker.worker_id == session.primary_worker_id)
        .ok_or_else(|| "session_primary_worker_not_found".to_string())?;
    Ok((worker.context_id.clone(), worker.worker_id.clone()))
}

fn session_worker_ids(state: &AppState, session_id: &str) -> Result<Vec<String>, String> {
    state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .map(|session| {
            session
                .workers
                .iter()
                .map(|worker| worker.worker_id.clone())
                .collect()
        })
        .ok_or_else(|| "session_not_found".to_string())
}

fn append_message(
    state: &AppState,
    session_id: &str,
    role: &str,
    text: String,
) -> Result<String, String> {
    let message = WebChatMessage {
        id: unique_web_id(&format!("msg_{role}")),
        role: role.to_string(),
        text,
        created_at_ms: now_ms(),
        kind: None,
        completion: None,
    };
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned")?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let message_id = message.id.clone();
    let turn_id = current_turn_id(session).map(str::to_string);
    let role_for_history = message.role.clone();
    let text_for_history = message.text.clone();
    let created_at_ms = message.created_at_ms as i64;
    session.messages.push(message);
    if session.messages.len() > MAX_SESSION_MESSAGES {
        let excess = session.messages.len() - MAX_SESSION_MESSAGES;
        session.messages.drain(..excess);
    }
    drop(sessions);
    if let Some(turn_id) = turn_id {
        append_chat_history_message(
            state,
            session_id,
            &turn_id,
            &role_for_history,
            None,
            None,
            created_at_ms,
            text_for_history,
        )?;
    }
    Ok(message_id)
}

fn delete_chat_message(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    role: &str,
    role_index: usize,
) -> Result<(), String> {
    let history_role = match role {
        "user" => ChatHistoryRole::User,
        "assistant" if role_index == 0 => ChatHistoryRole::Assistant,
        "assistant" => return Err("assistant_message_index_invalid".to_string()),
        _ => return Err("chat_message_role_invalid".to_string()),
    };
    let (content, created_at_ms) = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if session.active_turn_id.as_deref() == Some(turn_id) {
            return Err("active_turn_message_delete_not_allowed".to_string());
        }
        let turn = session
            .turns
            .iter()
            .find(|turn| turn.turn_id == turn_id)
            .ok_or_else(|| "turn_not_found".to_string())?;
        match history_role {
            ChatHistoryRole::User => turn
                .user_entries
                .get(role_index)
                .map(|entry| (entry.text.clone(), entry.created_at_ms))
                .ok_or_else(|| "chat_message_not_found".to_string())?,
            ChatHistoryRole::Assistant => turn
                .final_answer
                .as_ref()
                .map(|answer| (answer.clone(), turn.created_at_ms))
                .ok_or_else(|| "chat_message_not_found".to_string())?,
            ChatHistoryRole::System => return Err("chat_message_role_invalid".to_string()),
        }
    };

    current_session_store(state)?.delete_history_message(
        session_id,
        turn_id,
        history_role,
        role_index,
    )?;

    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let turn = session
            .turns
            .iter_mut()
            .find(|turn| turn.turn_id == turn_id)
            .ok_or_else(|| "turn_not_found".to_string())?;
        match history_role {
            ChatHistoryRole::User => {
                if role_index >= turn.user_entries.len() {
                    return Err("chat_message_not_found".to_string());
                }
                turn.user_entries.remove(role_index);
            }
            ChatHistoryRole::Assistant => turn.final_answer = None,
            ChatHistoryRole::System => return Err("chat_message_role_invalid".to_string()),
        }
        remove_closest_chat_message(&mut session.messages, role, &content, created_at_ms);
    }
    persist_web_session(state, session_id)?;
    Ok(())
}

fn remove_closest_chat_message(
    messages: &mut Vec<WebChatMessage>,
    role: &str,
    content: &str,
    created_at_ms: u128,
) {
    let candidate = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == role && message.text == content)
        .min_by_key(|(_, message)| message.created_at_ms.abs_diff(created_at_ms))
        .map(|(index, _)| index);
    if let Some(index) = candidate {
        messages.remove(index);
    }
}

#[cfg(test)]
fn start_web_turn(state: &AppState, session_id: &str, text: &str) -> Result<WebTurn, String> {
    let turn = start_web_turn_with_command_id(state, session_id, text, None)?;
    let worker_id = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .map(|session| session.primary_worker_id.clone())
        .ok_or_else(|| "session_not_found".to_string())?;

    // This helper represents a turn already entered by Core. Production
    // submission paths remain pending until the real TurnStarted event.
    activate_core_started_turn(state, session_id, &worker_id, None);
    state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .and_then(|session| {
            session
                .turns
                .iter()
                .find(|candidate| candidate.turn_id == turn.turn_id)
                .cloned()
        })
        .ok_or_else(|| "turn_not_found".to_string())
}

#[cfg(test)]
fn start_web_turn_with_command_id(
    state: &AppState,
    session_id: &str,
    text: &str,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    start_web_turn_with_selected_attachments_and_roles(
        state,
        session_id,
        text,
        None,
        command_id,
        Vec::new(),
        "task",
    )
}

#[cfg(test)]
fn start_web_turn_with_selected_attachments(
    state: &AppState,
    session_id: &str,
    text: &str,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    start_web_turn_with_selected_attachments_and_roles(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        Vec::new(),
        "task",
    )
}

#[cfg(test)]
fn start_web_turn_with_selected_attachments_and_roles(
    state: &AppState,
    session_id: &str,
    text: &str,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
) -> Result<WebTurn, String> {
    start_web_turn_with_native_attachments(
        state,
        session_id,
        text,
        attachment_ids,
        command_id,
        worker_roles,
        entry_kind,
        Vec::new(),
        None,
    )
}

/// `native_attachments` (Host-stored files of an external request) ride the
/// entry directly: they are neither taken from nor recorded against the
/// Session's pending (Web upload picker) pool, so the user's picker is
/// untouched and the files never become re-sendable user uploads.
#[allow(clippy::too_many_arguments)]
fn start_web_turn_with_native_attachments(
    state: &AppState,
    session_id: &str,
    text: &str,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    entry_kind: &str,
    native_attachments: Vec<WebAttachment>,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<WebTurn, String> {
    ensure_restart_cwd_resolved(state, session_id)?;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    if current_turn_id(session).is_some() {
        return Err("turn_already_active_use_supplement".to_string());
    }
    // Host state must not expose a turn that failed its durable write. Keep a
    // complete pre-mutation image because this mutation also consumes pending
    // attachments and may evict bounded turn/message history.
    let previous_session = session.clone();
    let attachments = if native_attachments.is_empty() {
        take_pending_attachments_for_ids(session, attachment_ids)?
    } else {
        native_attachments
    };
    let turn = WebTurn {
        preview: None,
        turn_id: unique_web_id("web_turn"),
        state: "pending".to_string(),
        created_at_ms: now_ms(),
        interrupted_at_ms: None,
        user_entries: vec![WebTurnUserEntry {
            kind: entry_kind.to_string(),
            text: text.to_string(),
            attachments,
            created_at_ms: now_ms(),
            timeline_seq: Some(0),
            command_id: command_id.map(str::to_string),
            delivery_state: command_id.map(|_| ChatCommandDeliveryState::Recorded),
            worker_roles,
            // The history write below needs the card too; the entry owns a
            // clone so both paths persist the same identity.
            mail_card: mail_card.clone(),
        }],
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        work_diagrams: WorkDiagrams::default(),
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    session.pending_turn_id = Some(turn.turn_id.clone());
    session.turns.push(turn.clone());
    if session.turns.len() > MAX_SESSION_TURNS {
        let excess = session.turns.len() - MAX_SESSION_TURNS;
        session.turns.drain(..excess);
    }
    session.messages.push(WebChatMessage {
        id: unique_web_id("msg_user"),
        role: "user".to_string(),
        text: text.to_string(),
        created_at_ms: now_ms(),
        kind: None,
        completion: None,
    });
    if session.messages.len() > MAX_SESSION_MESSAGES {
        let excess = session.messages.len() - MAX_SESSION_MESSAGES;
        session.messages.drain(..excess);
    }
    let turn_id = turn.turn_id.clone();
    let created_at_ms = turn.created_at_ms as i64;
    drop(sessions);
    let persist_result = append_chat_history_message_with_card(
        state,
        session_id,
        &turn_id,
        "user",
        Some(entry_kind),
        command_id,
        created_at_ms,
        text.to_string(),
        mail_card,
    )
    .and_then(|()| {
        append_worker_roles_history(
            state,
            session_id,
            &turn_id,
            created_at_ms,
            &turn.user_entries[0].worker_roles,
        )
    })
    .and_then(|()| persist_web_session(state, session_id));
    if let Err(error) = persist_result {
        restore_previous_session(state, session_id, previous_session);
        return Err(error);
    }
    Ok(turn)
}

fn submit_toolgen_turn(
    state: &AppState,
    session_id: &str,
    source_turn_id: &str,
    user_instruction: Option<String>,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    ensure_restart_cwd_resolved(state, session_id)?;
    validate_session_model_service_config(state, session_id)?;
    {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if current_turn_id(session).is_some() {
            return Err("turn_already_active".to_string());
        }
        let turn = session
            .turns
            .iter()
            .find(|turn| turn.turn_id == source_turn_id)
            .cloned()
            .ok_or_else(|| "toolgen_source_turn_not_found".to_string())?;
        if turn.state == "working" || turn.completion.is_none() {
            return Err("toolgen_source_turn_not_completed".to_string());
        }
        if turn.final_answer.as_deref().unwrap_or("").trim().is_empty() {
            return Err("toolgen_source_final_answer_missing".to_string());
        }
    }
    let user_instruction = user_instruction
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    ensure_session_primary_worker(state, session_id)?;
    apply_pending_session_mcp(state, session_id)?;
    let turn = start_web_toolgen_turn(
        state,
        session_id,
        source_turn_id,
        user_instruction.as_deref(),
        command_id,
    )?;
    publish_semantic(
        state,
        WireEvent::TurnUpdated {
            session_id: session_id.to_string(),
            turn: turn.clone(),
        },
    );
    let request = ToolGenRequest::new(user_instruction);
    if let Err(error) = primary_worker_handle(state, session_id)?
        .run_toolgen_with_command_id(request, command_id.map(str::to_string))
    {
        rollback_web_turn(state, session_id, &turn.turn_id, Vec::new());
        return Err(error);
    }
    Ok(turn)
}

fn validate_session_model_service_config(state: &AppState, session_id: &str) -> Result<(), String> {
    refresh_bound_model_endpoint(state, session_id)?;
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let api_key = &session.runtime.settings.config.api_key;
    if api_key.is_empty() {
        return Ok(());
    }
    validate_api_key(api_key)
        .map_err(|error| format!("session_model_service_config_incomplete:{error}"))
}

fn start_web_toolgen_turn(
    state: &AppState,
    session_id: &str,
    source_turn_id: &str,
    user_instruction: Option<&str>,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    let created_at_ms = now_ms();
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    if current_turn_id(session).is_some() {
        return Err("turn_already_active".to_string());
    }
    let user_entries = user_instruction
        .map(|text| {
            vec![WebTurnUserEntry {
                kind: "toolgen_instruction".to_string(),
                text: text.to_string(),
                attachments: Vec::new(),
                created_at_ms,
                timeline_seq: Some(0),
                command_id: command_id.map(str::to_string),
                delivery_state: command_id.map(|_| ChatCommandDeliveryState::Recorded),
                worker_roles: Vec::new(),
                mail_card: None,
            }]
        })
        .unwrap_or_default();
    let turn = WebTurn {
        preview: None,
        turn_id: unique_web_id("web_toolgen_turn"),
        state: "pending".to_string(),
        created_at_ms,
        interrupted_at_ms: None,
        user_entries,
        events: Vec::new(),
        final_answer: None,
        completion: None,
        events_slimmed: false,
        history_event_count: 0,

        file_changes: None,
        work_diagrams: WorkDiagrams::default(),
        file_change_state: TurnFileChangeAccumulator::default(),
    };
    session.pending_turn_id = Some(turn.turn_id.clone());
    session.pending_completion_message_id = None;
    session.turns.push(turn.clone());
    if session.turns.len() > MAX_SESSION_TURNS {
        let excess = session.turns.len() - MAX_SESSION_TURNS;
        session.turns.drain(..excess);
    }
    drop(sessions);

    if let Some(text) = user_instruction {
        append_chat_history_message(
            state,
            session_id,
            &turn.turn_id,
            "user",
            Some("toolgen_instruction"),
            command_id,
            created_at_ms as i64,
            text.to_string(),
        )?;
    }
    let mut extra = BTreeMap::new();
    extra.insert(
        "source_turn_id".to_string(),
        Value::String(source_turn_id.to_string()),
    );
    append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: turn.turn_id.clone(),
            created_at_ms: created_at_ms as i64,
            kind: ChatHistoryEventKind::RuntimeNotice,
            content: "ToolGen requested for a completed turn.".to_string(),
            extra,
        },
    )?;
    persist_web_session(state, session_id)?;
    Ok(turn)
}

fn append_turn_user_entry(
    state: &AppState,
    session_id: &str,
    kind: &str,
    text: String,
) -> Result<WebTurn, String> {
    append_turn_user_entry_with_attachments(
        state,
        session_id,
        TurnUserEntryInput {
            kind,
            text,
            attachments: Vec::new(),
            attachment_ids: Some(&[]),
            command_id: None,
            worker_roles: Vec::new(),
            mail_card: None,
        },
    )
}

#[cfg(test)]
fn append_turn_supplement_with_pending_attachments(
    state: &AppState,
    session_id: &str,
    text: String,
    command_id: Option<&str>,
) -> Result<WebTurn, String> {
    append_turn_supplement_with_selected_attachments(
        state,
        session_id,
        text,
        None,
        command_id,
        Vec::new(),
        "supplement",
    )
}

#[cfg(test)]
fn append_turn_supplement_with_selected_attachments(
    state: &AppState,
    session_id: &str,
    text: String,
    attachment_ids: Option<&[String]>,
    command_id: Option<&str>,
    worker_roles: Vec<WorkerRole>,
    kind: &str,
) -> Result<WebTurn, String> {
    append_turn_user_entry_with_attachments(
        state,
        session_id,
        TurnUserEntryInput {
            kind,
            text,
            attachments: Vec::new(),
            attachment_ids,
            command_id,
            worker_roles,
            mail_card: None,
        },
    )
}

struct TurnUserEntryInput<'a> {
    kind: &'a str,
    text: String,
    attachments: Vec<WebAttachment>,
    attachment_ids: Option<&'a [String]>,
    command_id: Option<&'a str>,
    worker_roles: Vec<WorkerRole>,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
}

fn append_turn_user_entry_with_attachments(
    state: &AppState,
    session_id: &str,
    input: TurnUserEntryInput<'_>,
) -> Result<WebTurn, String> {
    append_turn_user_entry_with_attachments_scoped(state, session_id, input, None)
}

fn append_turn_user_entry_with_attachments_scoped(
    state: &AppState,
    session_id: &str,
    input: TurnUserEntryInput<'_>,
    expected_turn_id: Option<&str>,
) -> Result<WebTurn, String> {
    let TurnUserEntryInput {
        kind,
        text,
        attachments,
        attachment_ids,
        command_id,
        worker_roles,
        mail_card,
    } = input;
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let previous_session = session.clone();
    let active_turn_id = current_turn_id(session)
        .map(str::to_string)
        .ok_or_else(|| "active_turn_not_found".to_string())?;
    if expected_turn_id.is_some_and(|id| id != active_turn_id) {
        return Err("choice_turn_changed".to_string());
    }
    if !session
        .turns
        .iter()
        .any(|turn| turn.turn_id == active_turn_id)
    {
        return Err("active_turn_not_found".to_string());
    }
    let attachments = if attachments.is_empty() {
        take_pending_attachments_for_ids(session, attachment_ids)?
    } else {
        attachments
    };
    let turn = session
        .turns
        .iter_mut()
        .find(|turn| turn.turn_id == active_turn_id)
        .expect("active turn existence checked before attachment consumption");
    let timeline_seq = next_turn_timeline_seq(turn);
    turn.user_entries.push(WebTurnUserEntry {
        kind: kind.to_string(),
        text,
        attachments,
        created_at_ms: now_ms(),
        timeline_seq: Some(timeline_seq),
        command_id: command_id.map(str::to_string),
        delivery_state: command_id.map(|_| ChatCommandDeliveryState::Recorded),
        worker_roles,
        mail_card,
    });
    if turn.user_entries.len() > MAX_TURN_USER_ENTRIES {
        let excess = turn.user_entries.len() - MAX_TURN_USER_ENTRIES;
        let protected = turn.user_entries.iter().position(|entry| {
            entry.kind == agent_api::EXTERNAL_SUPPLEMENT_KIND
                || entry
                    .command_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with(agent_api::COMMAND_PREFIX))
        });
        if let Some(protected) = protected.filter(|index| *index < excess) {
            turn.user_entries.drain(protected + 1..excess + 1);
            turn.user_entries.drain(..protected);
        } else {
            turn.user_entries.drain(..excess);
        }
    }
    let turn_snapshot = turn.clone();
    let created_at_ms = turn_snapshot
        .user_entries
        .last()
        .map(|entry| entry.created_at_ms as i64)
        .unwrap_or_else(now_ms_i64);
    let last_entry = turn_snapshot.user_entries.last().cloned();
    let content = last_entry
        .as_ref()
        .map(|entry| entry.text.clone())
        .unwrap_or_default();
    let history_kind = last_entry.as_ref().map(|entry| entry.kind.as_str());
    let worker_roles = last_entry
        .as_ref()
        .map(|entry| entry.worker_roles.clone())
        .unwrap_or_default();
    let history_mail_card = last_entry
        .as_ref()
        .and_then(|entry| entry.mail_card.clone());
    drop(sessions);
    let persist_result = append_chat_history_message_with_card(
        state,
        session_id,
        &active_turn_id,
        "user",
        history_kind,
        last_entry
            .as_ref()
            .and_then(|entry| entry.command_id.as_deref()),
        created_at_ms,
        content,
        history_mail_card,
    )
    .and_then(|()| {
        append_worker_roles_history(
            state,
            session_id,
            &active_turn_id,
            created_at_ms,
            &worker_roles,
        )
    })
    .and_then(|()| persist_web_session(state, session_id));
    if let Err(error) = persist_result {
        restore_previous_session(state, session_id, previous_session);
        return Err(error);
    }
    Ok(turn_snapshot)
}

fn rollback_web_turn(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    attachments: Vec<WebAttachment>,
) {
    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(session) = sessions.get_mut(session_id) {
            session.turns.retain(|turn| turn.turn_id != turn_id);
            if session.active_turn_id.as_deref() == Some(turn_id) {
                session.active_turn_id = None;
            }
            if session.pending_turn_id.as_deref() == Some(turn_id) {
                session.pending_turn_id = None;
            }
            if session.cancelling_turn_id.as_deref() == Some(turn_id) {
                session.cancelling_turn_id = None;
            }
            session.state = aggregate_web_session_state(&session.workers, &session.state);
            session.attachments.splice(0..0, attachments);
        }
    }
}

struct ActiveTurnEventRef {
    turn_id: String,
    event_id: String,
    timeline_seq: u64,
    created_at_ms: u128,
}

fn append_active_turn_event(
    state: &AppState,
    session_id: &str,
    source: &str,
    payload: Value,
) -> Option<ActiveTurnEventRef> {
    append_turn_event(state, session_id, None, source, payload)
}

fn core_topic_target_turn_id(
    state: &AppState,
    session_id: &str,
    payload: &Value,
) -> Option<String> {
    let sessions = state.sessions.lock().ok()?;
    let session = sessions.get(session_id)?;
    if let Some(turn_id) = payload["payload"]["turn_id"].as_str() {
        if session.turns.iter().any(|turn| turn.turn_id == turn_id) {
            return Some(turn_id.to_string());
        }
    }
    if payload["topic"]["name"].as_str() != Some(CORE_TOPIC_ACTION)
        || payload["payload"]["event"].as_str() != Some("finish")
    {
        return None;
    }
    let action_id = payload["payload"]["action_id"].as_str()?.trim();
    if action_id.is_empty() {
        return None;
    }
    session.turns.iter().rev().find_map(|turn| {
        turn.events.iter().rev().find_map(|event| {
            (event.source == "core_topic"
                && event.payload["topic"]["name"].as_str() == Some(CORE_TOPIC_ACTION)
                && event.payload["payload"]["action_id"].as_str() == Some(action_id))
            .then(|| turn.turn_id.clone())
        })
    })
}

fn append_turn_event(
    state: &AppState,
    session_id: &str,
    target_turn_id: Option<&str>,
    source: &str,
    payload: Value,
) -> Option<ActiveTurnEventRef> {
    let mut sessions = state.sessions.lock().ok()?;
    let session = sessions.get_mut(session_id)?;
    let active_turn_id = target_turn_id
        .map(str::to_string)
        .or_else(|| current_turn_id(session).map(str::to_string))?;
    let turn = session
        .turns
        .iter_mut()
        .find(|turn| turn.turn_id == active_turn_id)?;
    let event_id = unique_web_id("turn_event");
    let is_model_response = payload["topic"]["name"].as_str() == Some(CORE_TOPIC_MODEL_RESPONSE);
    let timeline_seq = if is_model_response {
        turn.preview
            .as_ref()
            .and_then(|preview| preview.get("timeline_seq"))
            .and_then(Value::as_u64)
            .unwrap_or_else(|| next_turn_timeline_seq(turn))
    } else {
        next_turn_timeline_seq(turn)
    };
    let created_at_ms = now_ms();
    // Fold both summaries before the event window is trimmed for transport.
    turn.work_diagrams.observe(source, &payload);
    if turn.file_change_state.observe_payload(&payload) {
        turn.file_changes = turn.file_change_state.summary_if_any();
    }
    let diagram_topic = payload["topic"]["name"].as_str();
    if diagram_topic == Some(diagram::RESULT) {
        turn.events.retain(|item| {
            !(item.payload["topic"]["name"] == diagram::REVIEW
                && item.payload["payload"]["request_id"] == payload["payload"]["request_id"])
        });
    }
    let is_transient_action_output = is_transient_action_output_event(&payload)
        || diagram_topic == Some(diagram::REVIEW)
        || (diagram_topic == Some(diagram::RESULT) && payload["payload"]["status"] != "confirmed");
    let history_event =
        (!is_transient_action_output).then(|| (created_at_ms as i64, payload.clone()));
    let mut event_payload = payload;
    strip_model_response_turn_edits_for_transport(&mut event_payload);
    turn.events.push(WebTurnEvent {
        event_id: event_id.clone(),
        source: source.to_string(),
        payload: event_payload,
        created_at_ms,
        timeline_seq: Some(timeline_seq),
    });
    // Bound the Host copy too, including transient output. History below uses
    // the original payload, independent of the live projection window.
    trim_turn_events(&mut turn.events, LIVE_TURN_EVENT_LIMIT);
    // Mid-run `core.action` "output" snapshots are live-only projection
    // events (capped per action): the authoritative finish event carries the
    // final bounded preview into history, so streaming updates stay transient.
    let turn_id = active_turn_id.clone();
    drop(sessions);
    if let Some((created_at_ms, payload)) = history_event {
        append_chat_history_event(
            state,
            session_id,
            &turn_id,
            created_at_ms,
            chat_history_kind_for_source(source, &payload),
            source,
            payload,
        );
    }
    Some(ActiveTurnEventRef {
        turn_id: active_turn_id,
        event_id,
        timeline_seq,
        created_at_ms,
    })
}

/// The one-time net diff on the final model response is stored in the session
/// log for restore, but the live event only needs the `file_changes` summary.
fn strip_model_response_turn_edits_for_transport(payload: &mut Value) {
    if payload
        .get("topic")
        .and_then(|topic| topic.get("name"))
        .and_then(Value::as_str)
        != Some(CORE_TOPIC_MODEL_RESPONSE)
    {
        return;
    }
    if let Some(inner) = payload.get_mut("payload").and_then(Value::as_object_mut) {
        inner.remove("turn_edits");
    }
}

#[allow(clippy::too_many_arguments)]
/// True for the live-only mid-run `core.action` "output" projection events.
fn is_transient_action_output_event(payload: &Value) -> bool {
    payload
        .get("topic")
        .and_then(|topic| topic.get("name"))
        .and_then(Value::as_str)
        == Some(CORE_TOPIC_ACTION)
        && payload
            .get("payload")
            .and_then(|inner| inner.get("event"))
            .and_then(Value::as_str)
            == Some("output")
}

fn append_chat_history_message(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    role: &str,
    kind: Option<&str>,
    command_id: Option<&str>,
    created_at_ms: i64,
    content: String,
) -> Result<(), String> {
    append_chat_history_message_with_card(
        state,
        session_id,
        turn_id,
        role,
        kind,
        command_id,
        created_at_ms,
        content,
        None,
    )
}

/// `append_chat_history_message` for a user entry that renders a mail; the
/// card is persisted on the same record as the body so reload and reconnect
/// draw the same card as the live event.
fn append_chat_history_message_with_card(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    role: &str,
    kind: Option<&str>,
    command_id: Option<&str>,
    created_at_ms: i64,
    content: String,
    mail_card: Option<agent_core::session_store::StoredMailCard>,
) -> Result<(), String> {
    let role = match role {
        "user" => ChatHistoryRole::User,
        "assistant" => ChatHistoryRole::Assistant,
        "system" => ChatHistoryRole::System,
        _ => ChatHistoryRole::System,
    };
    append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Message {
            role,
            turn_id: turn_id.to_string(),
            created_at_ms,
            kind: kind.map(ToString::to_string),
            command_id: command_id.map(str::to_string),
            delivery_state: command_id.map(|_| ChatCommandDeliveryState::Recorded),
            mail_card,
            content,
        },
    )
}

fn append_chat_history_event(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    created_at_ms: i64,
    kind: ChatHistoryEventKind,
    source: &str,
    payload: Value,
) {
    let content = history_event_content(source, &payload);
    let mut extra = BTreeMap::new();
    extra.insert("source".to_string(), Value::String(source.to_string()));
    extra.insert("payload".to_string(), payload);
    let _ = append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: turn_id.to_string(),
            created_at_ms,
            kind,
            content,
            extra,
        },
    );
}

fn append_worker_roles_history(
    state: &AppState,
    session_id: &str,
    turn_id: &str,
    created_at_ms: i64,
    worker_roles: &[WorkerRole],
) -> Result<(), String> {
    if worker_roles.is_empty() {
        return Ok(());
    }
    let mut extra = BTreeMap::new();
    extra.insert(
        "notice_type".to_string(),
        Value::String("worker_role_context".to_string()),
    );
    extra.insert(
        "worker_roles".to_string(),
        serde_json::to_value(worker_roles)
            .map_err(|_| "worker_role_history_serialize_failed".to_string())?,
    );
    extra.insert(
        "user_entry_created_at_ms".to_string(),
        Value::from(created_at_ms),
    );
    append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id: turn_id.to_string(),
            created_at_ms,
            kind: ChatHistoryEventKind::RuntimeNotice,
            content: format!(
                "Worker roles applied: {}",
                worker_roles
                    .iter()
                    .map(|role| role.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            extra,
        },
    )
}

fn chat_history_kind_for_source(source: &str, payload: &Value) -> ChatHistoryEventKind {
    if source == "core_topic" {
        let topic_name = payload
            .get("topic")
            .and_then(|topic| topic.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if topic_name == CORE_TOPIC_ACTION {
            return ChatHistoryEventKind::Action;
        }
        if topic_name == CORE_TOPIC_MODEL_REPAIR {
            return ChatHistoryEventKind::Repair;
        }
        if topic_name == CORE_TOPIC_CONTEXT_COMPRESS {
            return ChatHistoryEventKind::ContextCompress;
        }
        if topic_name == CORE_TOPIC_MODEL_RESPONSE {
            return ChatHistoryEventKind::Progress;
        }
    }
    ChatHistoryEventKind::RuntimeNotice
}

fn history_event_content(source: &str, payload: &Value) -> String {
    if payload["topic"]["name"] == diagram::RESULT {
        return format!("{source}: confirmed diagram");
    }
    let compact = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    format!("{source}: {}", compact_text_for_history(&compact, 2_000))
}

fn compact_text_for_history(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = text.chars().take(max_chars).collect::<String>();
    out.push('…');
    out
}

fn decision_summary(topic_name: &str, decision: HostDecision, payload: &Value) -> String {
    let choice = if decision.as_bool() {
        "Accepted"
    } else {
        "Declined"
    };
    let detail = payload
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match detail {
        Some(detail) => format!("{choice}: {detail}"),
        None => format!("{choice}: {topic_name}"),
    }
}

#[cfg(test)]
fn session_context(
    state: &AppState,
    session_id: &str,
    attachments: &[WebAttachment],
) -> Result<Option<String>, String> {
    session_context_with_roles(state, session_id, attachments, &[])
}

fn work_instruction_home() -> Option<PathBuf> {
    agent_core::work_instruction_home_from_env()
}

/// Whether resident instructions are loaded for this session right now.
fn work_instruction_mode_allows(mode: WorkInstructionLoadMode, allowed: Option<bool>) -> bool {
    match mode {
        WorkInstructionLoadMode::Silent => true,
        WorkInstructionLoadMode::Ask => allowed == Some(true),
        WorkInstructionLoadMode::Off => false,
    }
}

/// Slots survive compaction by themselves. Refresh from disk here too:
/// the active turn can span hours without another turn-start context. Copy the
/// selection first; filesystem reads must not hold the Session registry lock.
fn refresh_resident_instructions_after_compaction(state: &AppState, session_id: &str) {
    let selection = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get(session_id) else {
            return;
        };
        work_instruction_mode_allows(
            session.runtime.settings.work_instruction_mode,
            session.work_instruction_allowed,
        )
        .then(|| {
            (
                session.current_dir.clone(),
                session.work_instruction_selection.clone(),
            )
        })
    };
    let instructions = selection.and_then(|(dir, selected)| {
        work_instruction_resident_context(Path::new(&dir), selected.as_ref())
    });
    let work_file = match session_work_file_context(state, session_id) {
        Ok(context) => context,
        Err(error) => {
            eprintln!("[timem_work_file_warning] {error}");
            None
        }
    };
    let Some(context) = combine_additional_contexts([
        instructions.as_ref().map(|(_, value)| value.as_str()),
        work_file.as_deref(),
    ]) else {
        return;
    };
    let Ok(worker_handle) = primary_worker_handle(state, session_id) else {
        return;
    };
    match worker_handle.refresh_resident_work(context) {
        Ok(true) => state.runtime_log.record(
            "work_instruction_refreshed_after_compaction",
            json!({ "session_id": session_id }),
        ),
        Ok(false) => {}
        Err(error) => state.runtime_log.record(
            "work_instruction_refresh_after_compaction_failed",
            json!({ "session_id": session_id, "error": error }),
        ),
    }
}

/// Compaction replaces the block that listed the files the user attached to
/// the running turn, so the model loses the paths it needs for `readfile`
/// and the note that explains the image parts. The turn's own record keeps
/// every attachment, so re-list them once per completed compaction through the
/// same runtime shuttle as the instruction refresh. Images are not re-sent
/// here: Core still carries the turn's image parts on every request and
/// labels them when their anchor was compacted away.
fn refresh_turn_attachments_after_compaction(state: &AppState, session_id: &str) {
    let context = {
        let Ok(sessions) = state.sessions.lock() else {
            return;
        };
        let Some(session) = sessions.get(session_id) else {
            return;
        };
        let Some(turn_id) = current_turn_id(session) else {
            return;
        };
        let Some(turn) = session.turns.iter().find(|turn| turn.turn_id == turn_id) else {
            return;
        };
        let mut attachments: Vec<WebAttachment> = Vec::new();
        for entry in &turn.user_entries {
            // Never reclassify external files as local uploads or re-list
            // revoked paths. Their image lifetime belongs to Core's token.
            if entry.kind == agent_api::EXTERNAL_SUPPLEMENT_KIND {
                continue;
            }
            for file in &entry.attachments {
                if !attachments.iter().any(|known| known.id == file.id) {
                    attachments.push(file.clone());
                }
            }
        }
        if attachments.is_empty() {
            return;
        }
        let spec = session
            .runtime
            .settings
            .config
            .response_protocol
            .suite()
            .prompt_boundaries();
        let mut parts = Vec::new();
        if let Some(listing) = uploaded_files_context(&attachments, spec) {
            parts.push(listing);
        }
        if let Some(note) = image_attachments_note(&attachments) {
            parts.push(format!("{}\n{}", spec.runtime_heading_line(), note));
        }
        parts.push(format!(
            "{}\nContext compaction finished; the file list above was re-sent because the block that carried it was compacted away. Paths are unchanged.",
            spec.runtime_heading_line()
        ));
        Some(parts.join("\n\n"))
    };
    let Some(context) = context else {
        return;
    };
    let Ok(worker_handle) = primary_worker_handle(state, session_id) else {
        return;
    };
    match worker_handle.try_add_system_supplement_with_context_and_command_id_after(
        "Context compaction finished; the user's uploaded files for this turn are re-listed below."
            .to_string(),
        Some(context),
        None,
        || Ok(()),
    ) {
        Ok(true) => state.runtime_log.record(
            "turn_attachments_refreshed_after_compaction",
            json!({ "session_id": session_id }),
        ),
        Ok(false) => {}
        Err(error) => state.runtime_log.record(
            "turn_attachments_refresh_after_compaction_failed",
            json!({ "session_id": session_id, "error": error }),
        ),
    }
}

/// Resident instruction context for a supporting context, with its load
/// status. `Loaded` yields the block (partial read failures are named inside
/// it); `Failed` yields the unavailable marker so the model sees why the block
/// is missing and Core keeps the last accepted anchor; `NotFound` yields
/// nothing (an explicit removal).
fn work_instruction_resident_context(
    work_dir: &Path,
    selection: Option<&BTreeSet<String>>,
) -> Option<(WorkInstructionLoadStatus, String)> {
    let report = work_instruction_load_report_selected(
        work_dir,
        work_instruction_home().as_deref(),
        selection,
    );
    match report.status {
        WorkInstructionLoadStatus::Loaded => report.context.map(|context| (report.status, context)),
        WorkInstructionLoadStatus::Failed => Some((
            report.status,
            agent_core::work_instructions_unavailable_note(
                report.error.as_deref().unwrap_or("unknown"),
            ),
        )),
        WorkInstructionLoadStatus::NotFound => None,
    }
}

/// Best-effort file size for display; a missing or unreadable file counts as 0
/// so the resident-context projection never fails on stat errors.
fn file_size_bytes(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

/// Rebuilds the resident-instruction candidate projection for one session.
/// Discovery runs against the current filesystem so the picker always offers
/// files that exist right now; the selection filters which entries load.
fn build_work_instruction_view(
    state: &AppState,
    session_id: &str,
    work_dir: &Path,
    mode: WorkInstructionLoadMode,
    selection: Option<&BTreeSet<String>>,
) -> Result<WebWorkInstructionView, String> {
    let home = work_instruction_home();
    let candidates = discover_work_instruction_candidates(work_dir, home.as_deref());
    let files = candidates
        .iter()
        .map(|candidate| {
            let selected = selection
                .map(|set| set.contains(&candidate.path.display().to_string()))
                .unwrap_or(true);
            WebWorkInstructionFileView {
                path: candidate.path.display().to_string(),
                filename: candidate.filename.clone(),
                directory: candidate
                    .path
                    .parent()
                    .map(|parent| parent.display().to_string())
                    .unwrap_or_default(),
                source: candidate.source.label().to_string(),
                selected,
                size_bytes: file_size_bytes(&candidate.path),
            }
        })
        .collect();
    let session_work_file = session_work_file_path(state, session_id)?;
    Ok(WebWorkInstructionView {
        mode: agent_core::work_instruction_mode_label(mode).to_string(),
        files,
        session_work_file_size_bytes: file_size_bytes(&session_work_file),
        session_work_file: session_work_file.display().to_string(),
    })
}

/// Recomputes and stores the cached resident-instruction projection.
fn refresh_session_work_instruction(
    state: &AppState,
    session_id: &str,
) -> Result<WebWorkInstructionView, String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get_mut(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    let view = build_work_instruction_view(
        state,
        session_id,
        Path::new(&session.current_dir),
        session.runtime.settings.work_instruction_mode,
        session.work_instruction_selection.as_ref(),
    )?;
    session.work_instruction = view.clone();
    Ok(view)
}

/// Applies one selection patch (check/uncheck) on top of the current
/// effective selection, validated against freshly discovered candidates.
/// Unknown paths fail closed; the effective selection always stays a subset
/// of the current candidate set.
fn update_work_instruction_selection(
    state: &AppState,
    session_id: &str,
    requested_path: &str,
    selected: bool,
) -> Result<WebWorkInstructionView, String> {
    let home = work_instruction_home();
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let candidates =
            discover_work_instruction_candidates(Path::new(&session.current_dir), home.as_deref());
        let candidate = candidates
            .iter()
            .find(|candidate| candidate.path.display().to_string() == requested_path)
            .ok_or_else(|| "work_instruction_selection_invalid".to_string())?;
        let mut next = session
            .work_instruction_selection
            .clone()
            .unwrap_or_else(|| {
                candidates
                    .iter()
                    .map(|candidate| candidate.path.display().to_string())
                    .collect()
            });
        if selected {
            next.insert(candidate.path.display().to_string());
        } else {
            next.remove(&candidate.path.display().to_string());
        }
        session.work_instruction_selection = Some(next);
    }
    let view = refresh_session_work_instruction(state, session_id)?;
    persist_web_session(state, session_id)?;
    Ok(view)
}

/// Pointer to this session's persistent work file plus its bounded current
/// content: durable, complex work assigned to this session records its
/// guidance, plans, and progress there, so a compaction or a context clear
/// can re-anchor the work from it. The injected content is capped so a
/// runaway work file cannot inflate every prompt.
fn session_work_file_context(state: &AppState, session_id: &str) -> Result<Option<String>, String> {
    const SESSION_WORK_FILE_CONTEXT_CONTENT_LIMIT: usize = 16 * 1024;
    let path = session_work_file_path(state, session_id)?;
    let pointer = format!(
        "Session work file: {}. You SHOULD update/condense this file iteratively and keep only valid info, to maintain your long-task ability, avoid deviating from user's goal or other requirement, etc. This file MUST be focused on active, up-to-date task, and avoid piling up old legacy content.",
        path.display()
    );
    // Content injection is best-effort: a missing or unreadable work file
    // still leaves the pointer line. Core replaces the complete work-file slot.
    let body = match std::fs::read_to_string(&path) {
        Ok(content) if !content.trim().is_empty() => {
            let mut content = content.trim().to_string();
            if content.len() > SESSION_WORK_FILE_CONTEXT_CONTENT_LIMIT {
                let mut end = SESSION_WORK_FILE_CONTEXT_CONTENT_LIMIT;
                while end > 0 && !content.is_char_boundary(end) {
                    end -= 1;
                }
                content.truncate(end);
                content.push_str("\n... [truncated]");
            }
            format!(
                "\n\n[BEGIN SESSION INSTRUCTION file=\"{}\"]\n{}\n[END SESSION INSTRUCTION]",
                path.display(),
                content
            )
        }
        _ => String::new(),
    };
    Ok(Some(format!("{pointer}{body}")))
}

fn session_context_with_roles(
    state: &AppState,
    session_id: &str,
    attachments: &[WebAttachment],
    worker_roles: &[WorkerRole],
) -> Result<Option<String>, String> {
    let session = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned")?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        let mut session = session.clone();
        if session.resume_notice_pending {
            if let Some(stored) = sessions.get_mut(session_id) {
                stored.resume_notice_pending = false;
            }
            session.resume_notice_pending = true;
        }
        session
    };
    let current_dir = session.current_dir;
    let spec = session
        .runtime
        .settings
        .config
        .response_protocol
        .suite()
        .prompt_boundaries();
    let resume_notice = if session.resume_notice_pending {
        let history_path = current_session_store(state)?.history_path_for_session(session_id);
        Some(
            SessionResumeNotice {
                history_path: history_path.clone(),
                current_dir: PathBuf::from(&current_dir),
                restarted_at: state.runtime_started_at.clone(),
                // A restart makes the memo inactive by design. Prefer the
                // snapshot-saved memo (survives chat-log deletion); fall back
                // to a history scan when no snapshot memo exists.
                previous_active_memo: session
                    .previous_memo_for_notice
                    .clone()
                    .or_else(|| previous_active_memo_from_history(&history_path)),
            }
            .render(),
        )
    } else {
        None
    };
    let tool_repo = session_tool_repo(state, session_id)?;
    let tool_repo_hint = if tool_repo.list()?.is_empty() {
        None
    } else {
        Some(format!(
            "Previously accumulated reusable scripts are available at: {}\nThe tool directories have semantic names. When one may help with the current task, inspect the directory and run the script's --help through {} as needed.",
            tool_repo.root().display(),
            agent_core::os::local_shell_tool_name()
        ))
    };
    // Silent mode (or an approved Ask) loads the resident instructions. A
    // load failure is never silent: the marker reaches the model and tells
    // Core this is not a removal, so the last accepted block stays anchored
    // until refreshed. Off / unapproved Ask are explicit removals.
    let instructions = work_instruction_mode_allows(
        session.runtime.settings.work_instruction_mode,
        session.work_instruction_allowed,
    )
    .then(|| {
        work_instruction_resident_context(
            Path::new(&current_dir),
            session.work_instruction_selection.as_ref(),
        )
    })
    .flatten()
    .map(|(_, context)| context);
    let uploaded_files = uploaded_files_context(attachments, spec);
    let image_note = image_attachments_note(attachments);
    let worker_roles = worker_roles_context(worker_roles);
    let session_work_file = session_work_file_context(state, session_id)?;
    Ok(combine_additional_contexts([
        resume_notice.as_deref(),
        instructions.as_deref(),
        session_work_file.as_deref(),
        uploaded_files.as_deref(),
        image_note.as_deref(),
        worker_roles.as_deref(),
        tool_repo_hint.as_deref(),
    ]))
}

/// Scans the raw chat history tail for the latest core.memo topic state.
/// Returns the memo text when the session ended with an active memo.
fn previous_active_memo_from_history(history_path: &std::path::Path) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(history_path).ok()?;
    // A session interleaves many memo create/update/delete events with long
    // work histories. The memo state is the LAST core.memo event in file
    // order, so stream once and keep only that state: O(1) memory and immune
    // to a tail window missing an early still-active memo.
    let mut last: Option<Option<String>> = None;
    for line in std::io::BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        // Cheap textual pre-filter: only core.memo lines reach the parser.
        if !line.contains("core.memo") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // History event content carries a "core_topic: {json}" style prefix.
        let content = value.get("content").and_then(Value::as_str).unwrap_or("");
        let Some(json_start) = content.find('{') else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<Value>(&content[json_start..]) else {
            continue;
        };
        // Only the core.memo topic carries the memo state. core.action
        // events also expose an unrelated "active" flag; never match those.
        if payload
            .get("topic")
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            != Some("core.memo")
        {
            continue;
        }
        let text = payload
            .get("payload")
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let active = payload
            .get("payload")
            .and_then(|p| p.get("active"))
            .and_then(Value::as_bool);
        last = Some(match (active, text) {
            (Some(true), Some(text)) if !text.is_empty() => Some(text),
            _ => None,
        });
    }
    last.flatten()
}

/// The Session's prompt boundary spec (protocol-derived headings), read
/// under the session lock. Used for host-authored context blocks.
fn session_prompt_boundaries(
    state: &AppState,
    session_id: &str,
) -> Result<agent_core::response_protocol::PromptBoundarySpec, String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?;
    let session = sessions
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?;
    Ok(*session
        .runtime
        .settings
        .config
        .response_protocol
        .suite()
        .prompt_boundaries())
}

/// Files attached to an external request (Agent API / chat gateway). They are
/// the requester's, not the user's: the listing says so explicitly so the
/// model never attributes them to the local user, and it never claims a
/// platform capability beyond "a file arrived".
fn external_files_context(
    attachments: &[WebAttachment],
    spec: &agent_core::response_protocol::PromptBoundarySpec,
) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    Some(format!(
        "{}\nFiles attached to the external request (not uploaded by the local user):\n{}",
        spec.runtime_heading_line(),
        attachments
            .iter()
            .map(|file| format!("- {} ({})", file.name, file.path))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

fn uploaded_files_context(
    attachments: &[WebAttachment],
    spec: &agent_core::response_protocol::PromptBoundarySpec,
) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    Some(format!(
        "{}\nFiles explicitly uploaded by the user for this session:\n{}",
        spec.runtime_heading_line(),
        attachments
            .iter()
            .map(|file| format!("- {} ({})", file.name, file.path))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

const MAX_IMAGE_ATTACHMENT_BYTES: usize = 8 * 1024 * 1024;
const MAX_TURN_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TURN_IMAGES: usize = 8;

fn image_media_type(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// Image note for a message that carries images: names the files and tells the
/// model their visual content arrives as image parts of the same request.
fn image_attachments_note(attachments: &[WebAttachment]) -> Option<String> {
    let names = attachments
        .iter()
        .filter(|file| image_media_type(&file.name).is_some())
        .map(|file| file.name.as_str())
        .collect::<Vec<_>>();
    if names.is_empty() {
        None
    } else {
        Some(format!(
            "The user attached image file(s) to this message: {}. Their visual content is delivered as image parts of this request.",
            names.join(", ")
        ))
    }
}

/// Load image attachments of one turn as model image parts. Fail closed on
/// oversized or unreadable images instead of silently dropping them; only
/// bounded raster formats become vision input, other files keep their
/// text-path listing. Callers must invoke this once per turn start.
/// The image parts of a turn's attachments, or none when the Agent's model
/// is documented as text-only (the images stay as files in the attachments
/// context, named and readable, never dropped and never sent as images).
fn turn_image_parts_for(
    state: &AppState,
    session_id: &str,
    attachments: &[WebAttachment],
) -> Result<Vec<agent_core::ModelImagePart>, String> {
    // Nothing to decide for a message without images: no lock is taken.
    if attachments.is_empty()
        || !attachments
            .iter()
            .any(|a| image_media_type(&a.name).is_some())
    {
        return turn_image_parts(attachments);
    }
    if !session_takes_images(state, session_id) {
        return Ok(Vec::new());
    }
    turn_image_parts(attachments)
}

fn turn_image_parts(
    attachments: &[WebAttachment],
) -> Result<Vec<agent_core::ModelImagePart>, String> {
    use base64::Engine as _;
    let mut parts = Vec::new();
    let mut total_bytes = 0usize;
    for attachment in attachments {
        let Some(media_type) = image_media_type(&attachment.name) else {
            continue;
        };
        if parts.len() >= MAX_TURN_IMAGES {
            return Err("turn_image_limit_reached".to_string());
        }
        if attachment.bytes > MAX_IMAGE_ATTACHMENT_BYTES {
            return Err("image_attachment_too_large".to_string());
        }
        total_bytes += attachment.bytes;
        if total_bytes > MAX_TURN_IMAGE_BYTES {
            return Err("turn_image_bytes_limit_reached".to_string());
        }
        let bytes = std::fs::read(&attachment.path)
            .map_err(|_| "image_attachment_unreadable".to_string())?;
        parts.push(agent_core::ModelImagePart::new(
            media_type,
            base64::engine::general_purpose::STANDARD.encode(bytes),
        ));
    }
    Ok(parts)
}

fn sanitize_upload_name(name: &str) -> Result<String, String> {
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err("invalid_upload_name".to_string());
    }
    let normalized = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if normalized.is_empty() {
        Err("invalid_upload_name".to_string())
    } else {
        Ok(normalized.chars().take(160).collect())
    }
}

fn sanitize_upload_session_component(session_id: &str) -> Result<&str, String> {
    let valid = !session_id.is_empty()
        && session_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'));
    if valid {
        Ok(session_id)
    } else {
        Err("invalid_upload_session_id".to_string())
    }
}

fn write_native_upload(
    state: &AppState,
    session_id: &str,
    name: String,
    bytes: &[u8],
) -> Result<WebAttachment, String> {
    use std::io::Write;
    let session_dir = sanitize_upload_session_component(session_id)?;
    let id = unique_web_id("upload");
    let base_dir = state
        .template
        .data_dir
        .join("web_uploads")
        .join(session_dir);
    std::fs::create_dir_all(&base_dir).map_err(|_| "upload_directory_create_failed".to_string())?;
    let path = base_dir.join(format!("{id}_{name}"));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&path).map_err(|_| "upload_create_failed")?;
    if out.write_all(bytes).is_err() {
        drop(out);
        remove_native_upload(&path);
        return Err("upload_write_failed".into());
    }
    let file = WebAttachment {
        id,
        name,
        path: path.display().to_string(),
        bytes: bytes.len(),
    };
    Ok(file)
}
fn remove_native_upload(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            eprintln!("upload cleanup failed: {:?}", error.kind());
        }
    }
}
async fn store_upload(
    state: &AppState,
    session_id: &str,
    name: String,
    bytes: &[u8],
) -> Result<WebAttachment, String> {
    let session_uploads = state
        .sessions
        .lock()
        .map_err(|_| "session_store_poisoned".to_string())?
        .get(session_id)
        .ok_or_else(|| "session_not_found".to_string())?
        .attachments
        .len();
    if session_uploads >= MAX_SESSION_UPLOADS {
        return Err("session_upload_limit_reached".to_string());
    }
    let bytes = bytes.to_vec();
    let worker = state.clone();
    let id = session_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let state = &worker;
        let session_id = id.as_str();
        let file = write_native_upload(state, session_id, name, &bytes)?;
        let commit = (|| {
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "session_not_found".to_string())?;
            if session.attachments.len() >= MAX_SESSION_UPLOADS {
                return Err("session_upload_limit_reached".to_string());
            }
            session.attachments.push(file.clone());
            Ok(())
        })();
        if commit.is_err() {
            remove_native_upload(Path::new(&file.path));
        }
        commit.map(|()| file)
    })
    .await
    .map_err(|_| "upload_worker_failed".to_string())?
}

fn pending_attachments_for_ids(
    session: &WebSession,
    attachment_ids: Option<&[String]>,
) -> Result<Vec<WebAttachment>, String> {
    let Some(attachment_ids) = attachment_ids else {
        return Ok(session.attachments.clone());
    };
    let mut seen = BTreeSet::new();
    let mut selected = Vec::with_capacity(attachment_ids.len());
    for attachment_id in attachment_ids {
        if !seen.insert(attachment_id.as_str()) {
            return Err("duplicate_attachment_id".to_string());
        }
        let attachment = session
            .attachments
            .iter()
            .find(|attachment| attachment.id == *attachment_id)
            .cloned()
            .ok_or_else(|| "pending_attachment_not_found".to_string())?;
        selected.push(attachment);
    }
    Ok(selected)
}

fn take_pending_attachments_for_ids(
    session: &mut WebSession,
    attachment_ids: Option<&[String]>,
) -> Result<Vec<WebAttachment>, String> {
    let selected = pending_attachments_for_ids(session, attachment_ids)?;
    if attachment_ids.is_none() {
        session.attachments.clear();
    } else {
        let selected_ids = selected
            .iter()
            .map(|attachment| attachment.id.as_str())
            .collect::<BTreeSet<_>>();
        session
            .attachments
            .retain(|attachment| !selected_ids.contains(attachment.id.as_str()));
    }
    session
        .consumed_attachment_ids
        .extend(selected.iter().map(|attachment| attachment.id.clone()));
    Ok(selected)
}

fn remove_pending_attachment(
    state: &AppState,
    session_id: &str,
    attachment_id: &str,
) -> Result<(), String> {
    let (position, attachment) = {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if session.consumed_attachment_ids.contains(attachment_id) {
            return Ok(());
        }
        let position = session
            .attachments
            .iter()
            .position(|attachment| attachment.id == attachment_id)
            .ok_or_else(|| "pending_attachment_not_found".to_string())?;
        (position, session.attachments.remove(position))
    };

    match std::fs::remove_file(&attachment.path) {
        Ok(()) => {
            mark_attachment_consumed(state, session_id, attachment_id);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            mark_attachment_consumed(state, session_id, attachment_id);
            Ok(())
        }
        Err(_) => {
            let mut sessions = state
                .sessions
                .lock()
                .map_err(|_| "session_store_poisoned".to_string())?;
            if let Some(session) = sessions.get_mut(session_id) {
                let restore_at = position.min(session.attachments.len());
                session.attachments.insert(restore_at, attachment);
            }
            Err("attachment_remove_failed".to_string())
        }
    }
}

fn mark_attachment_consumed(state: &AppState, session_id: &str, attachment_id: &str) {
    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(session) = sessions.get_mut(session_id) {
            session
                .consumed_attachment_ids
                .insert(attachment_id.to_string());
        }
    }
}

fn work_instruction_notice_event(state: &AppState, session_id: &str) -> Option<WireEvent> {
    let (current_dir, selection) = {
        let sessions = state.sessions.lock().ok()?;
        let session = sessions.get(session_id)?;
        work_instruction_mode_allows(
            session.runtime.settings.work_instruction_mode,
            session.work_instruction_allowed,
        )
        .then(|| {
            (
                PathBuf::from(&session.current_dir),
                session.work_instruction_selection.clone(),
            )
        })?
    };
    let report = work_instruction_load_report_selected(
        &current_dir,
        work_instruction_home().as_deref(),
        selection.as_ref(),
    );
    if report.file_names.is_empty() && report.error.is_none() {
        return None;
    }
    let event = agent_core::work_instruction_load_topic_event(session_id, &report);
    let wire_payload = event.wire_payload();
    let turn_ref = append_active_turn_event(state, session_id, "core_topic", wire_payload.clone());
    Some(WireEvent::CoreTopic {
        session_id: session_id.to_string(),
        turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
        timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
        created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
        turn_event_id: turn_ref.map(|value| value.event_id),
        event: wire_payload,
    })
}

/// True when every topic carried by the event is a mailbox send handshake.
/// Workers emit one topic per event, so this covers every send; mixed events
/// keep the synchronous bridge path.
fn event_is_mailbox_send(event: &CoreSessionWorkerEvent) -> bool {
    match event {
        CoreSessionWorkerEvent::Topics(topics) => {
            !topics.is_empty()
                && topics
                    .iter()
                    .all(|topic| topic.topic.name == CORE_TOPIC_MAILBOX)
        }
        _ => false,
    }
}

/// Mailbox send waits synchronously for the fast-read receipt window (up to
/// TIMEM_MAILBOX_RECEIPT_WAIT_MS). Running that wait inside the event bridge
/// would let one session's wait delay every other session's bridging, so
/// mailbox-send events are dispatched off the loop: cross-session waits run
/// in parallel, same-session waits stay serialized on a per-session lane
/// (they share one mailbox state file). The reply is relayed inside the
/// dispatched task; without a tokio runtime (tests) the call falls back to
/// the synchronous path.
fn dispatch_mailbox_send_event(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
    event: CoreSessionWorkerEvent,
) {
    if !event_is_mailbox_send(&event) {
        handle_scoped_worker_event(state, session_id, context_id, worker_id, event);
        return;
    }
    let lane = {
        let Ok(mut lanes) = state.mailbox_send_lane_locks.lock() else {
            handle_scoped_worker_event(state, session_id, context_id, worker_id, event);
            return;
        };
        lanes
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(std::sync::Mutex::new(())))
            .clone()
    };
    let state = state.clone();
    let session_id = session_id.to_string();
    let context_id = context_id.to_string();
    let worker_id = worker_id.to_string();
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn_blocking(move || {
                let _lane = lane.lock();
                handle_scoped_worker_event(&state, &session_id, &context_id, &worker_id, event);
            });
        }
        Err(_) => {
            let _lane = lane.lock();
            handle_scoped_worker_event(&state, &session_id, &context_id, &worker_id, event);
        }
    }
}

fn spawn_event_bridge(state: AppState) {
    tokio::spawn(async move {
        loop {
            let pending = drain_worker_events(&state);
            for (session_id, context_id, worker_id, event) in pending {
                dispatch_mailbox_send_event(&state, &session_id, &context_id, &worker_id, event);
            }
            response_preview::flush_due_previews(&state);
            sleep(EVENT_POLL_INTERVAL).await;
        }
    });
}

fn drain_worker_events(state: &AppState) -> Vec<(String, String, String, CoreSessionWorkerEvent)> {
    let workers = match state.sessions.lock() {
        Ok(sessions) => sessions
            .values()
            .flat_map(|session| {
                session.workers.iter().map(|worker| {
                    (
                        session.session_id.clone(),
                        worker.context_id.clone(),
                        worker.worker_id.clone(),
                    )
                })
            })
            .collect::<Vec<_>>(),
        Err(_) => return Vec::new(),
    };
    let Ok(mut manager) = state.manager.lock() else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for (session_id, context_id, worker_id) in workers {
        while let Some(event) = manager.try_recv_event(&worker_id) {
            events.push((
                session_id.clone(),
                context_id.clone(),
                worker_id.clone(),
                event,
            ));
        }
    }
    events
}

fn emit_worker_activity(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
    mut event: Value,
) -> Option<ActiveTurnEventRef> {
    event["session_id"] = json!(session_id);
    event["context_id"] = json!(context_id);
    event["worker_id"] = json!(worker_id);
    let turn_ref = append_active_turn_event(state, session_id, "worker_activity", event.clone());
    publish_core_semantic(
        state,
        session_id,
        WireEvent::WorkerActivity {
            session_id: session_id.to_string(),
            context_id: context_id.to_string(),
            worker_id: worker_id.to_string(),
            turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
            timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
            created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
            turn_event_id: turn_ref.as_ref().map(|value| value.event_id.clone()),
            event,
        },
    );
    turn_ref
}

fn mark_core_command_accepted(state: &AppState, session_id: &str, command_id: &str) {
    let queued = state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| session.message_queue.item(command_id).is_some())
        })
        .unwrap_or(false);
    if queued {
        match finish_command_dedup(
            state,
            command_id,
            CommandDedupState::Committed {
                serialized_event: None,
                event: None,
            },
        ) {
            Ok(()) => {
                let _ =
                    state
                        .events
                        .send(command_ack(command_id, CommandAckStatus::Committed, None));
            }
            Err(error) => {
                let _ = state.events.send(command_ack(
                    command_id,
                    CommandAckStatus::Accepted,
                    Some(format!("command_terminal_persist_pending:{error}")),
                ));
            }
        }
        return;
    }
    let turn_id = state.sessions.lock().ok().and_then(|mut sessions| {
        let session = sessions.get_mut(session_id)?;
        for turn in &mut session.turns {
            if let Some(entry) = turn
                .user_entries
                .iter_mut()
                .find(|entry| entry.command_id.as_deref() == Some(command_id))
            {
                entry.delivery_state = Some(ChatCommandDeliveryState::CoreAccepted);
                return Some(turn.turn_id.clone());
            }
        }
        None
    });
    let Some(turn_id) = turn_id else {
        publish_core_semantic(
            state,
            session_id,
            WireEvent::HostError {
                message: format!("core_command_acceptance_without_intent:{command_id}"),
            },
        );
        return;
    };

    let mut extra = BTreeMap::new();
    extra.insert("command_id".to_string(), json!(command_id));
    extra.insert("delivery_state".to_string(), json!("core_accepted"));
    let persist_result = append_history_record(
        state,
        session_id,
        &ChatHistoryRecord::Event {
            role: ChatHistoryRole::System,
            turn_id,
            created_at_ms: now_ms_i64(),
            kind: ChatHistoryEventKind::CommandDelivery,
            content: "Core accepted command.".to_string(),
            extra,
        },
    )
    .and_then(|()| persist_web_session(state, session_id));
    if let Err(error) = persist_result {
        let _ = state.events.send(command_ack(
            command_id,
            CommandAckStatus::Accepted,
            Some(format!("core_acceptance_persist_pending:{error}")),
        ));
        return;
    }
    match finish_command_dedup(
        state,
        command_id,
        CommandDedupState::Committed {
            serialized_event: None,
            event: None,
        },
    ) {
        Ok(()) => {
            let _ = state
                .events
                .send(command_ack(command_id, CommandAckStatus::Committed, None));
        }
        Err(error) => {
            let _ = state.events.send(command_ack(
                command_id,
                CommandAckStatus::Accepted,
                Some(format!("command_terminal_persist_pending:{error}")),
            ));
        }
    }
}

fn activate_core_started_turn(
    state: &AppState,
    session_id: &str,
    worker_id: &str,
    command_id: Option<&str>,
) -> Option<(WebTurn, Option<WebNextTurnPayload>)> {
    let mut sessions = state.sessions.lock().ok()?;
    let session = sessions.get_mut(session_id)?;
    let mut materialized_payload = None;

    let turn_id = if let Some(command_id) = command_id {
        if let Some(item) = session.message_queue.item(command_id).cloned() {
            if session
                .message_queue
                .projection()
                .dispatching_command_id
                .as_deref()
                != Some(command_id)
            {
                return None;
            }
            let payload = item.payload;
            // Consume time, not enqueue time: the chat timeline must reflect
            // the real dispatch order after queue reordering, not the order in
            // which messages were originally typed into the queue.
            let consumed_at_ms = now_ms();
            let turn = WebTurn {
                preview: None,
                turn_id: payload.turn_id.clone(),
                state: "pending".to_string(),
                created_at_ms: consumed_at_ms,
                interrupted_at_ms: None,
                user_entries: vec![WebTurnUserEntry {
                    kind: "task".to_string(),
                    text: payload.text.clone(),
                    attachments: payload.attachments.clone(),
                    created_at_ms: consumed_at_ms,
                    timeline_seq: Some(0),
                    command_id: Some(command_id.to_string()),
                    delivery_state: Some(ChatCommandDeliveryState::CoreAccepted),
                    worker_roles: payload.worker_roles.clone(),
                    mail_card: None,
                }],
                events: Vec::new(),
                final_answer: None,
                completion: None,
                events_slimmed: false,
                history_event_count: 0,

                file_changes: None,
                work_diagrams: WorkDiagrams::default(),
                file_change_state: TurnFileChangeAccumulator::default(),
            };
            session.turns.push(turn);
            if session.turns.len() > MAX_SESSION_TURNS {
                let excess = session.turns.len() - MAX_SESSION_TURNS;
                session.turns.drain(..excess);
            }
            session.messages.push(WebChatMessage {
                id: unique_web_id("msg_user"),
                role: "user".to_string(),
                text: payload.text.clone(),
                created_at_ms: consumed_at_ms,
                kind: None,
                completion: None,
            });
            if session.messages.len() > MAX_SESSION_MESSAGES {
                let excess = session.messages.len() - MAX_SESSION_MESSAGES;
                session.messages.drain(..excess);
            }
            session.message_queue.confirm_turn_started(command_id)?;
            materialized_payload = Some(payload.clone());
            payload.turn_id
        } else {
            let pending_turn_id = session.pending_turn_id.as_deref()?;
            let pending_turn = session
                .turns
                .iter()
                .find(|turn| turn.turn_id == pending_turn_id)?;
            let matches_command = pending_turn
                .user_entries
                .iter()
                .any(|entry| entry.command_id.as_deref() == Some(command_id));
            let host_cancelled = session.cancelling_turn_id.as_deref() == Some(pending_turn_id);
            (matches_command
                && (host_cancelled
                    || (pending_turn.final_answer.is_none() && pending_turn.completion.is_none())))
            .then(|| pending_turn.turn_id.clone())?
        }
    } else {
        session
            .pending_turn_id
            .clone()
            .or_else(|| session.active_turn_id.clone())?
    };

    let turn_index = session
        .turns
        .iter()
        .position(|turn| turn.turn_id == turn_id)?;
    if session.pending_turn_id.as_deref() == Some(turn_id.as_str()) {
        session.pending_turn_id = None;
    }
    session.active_turn_id = Some(turn_id.clone());
    let cancelling = session.cancelling_turn_id.as_deref() == Some(turn_id.as_str());
    let terminal = session.turns[turn_index].state == "finished"
        || session.turns[turn_index].completion.is_some();
    if !cancelling && !terminal {
        session.state = "working".to_string();
    }
    session.reported_session_working_worker_count = None;
    if !terminal {
        session.turns[turn_index].state = "working".to_string();
    }
    if let Some(worker) = session
        .workers
        .iter_mut()
        .find(|worker| worker.worker_id == worker_id)
    {
        if !cancelling && !terminal {
            worker.state = "working".to_string();
        }
    }
    Some((session.turns[turn_index].clone(), materialized_payload))
}

fn persist_capability_probe_event(
    state: &AppState,
    session_id: &str,
    identity: &agent_core::CapabilityProbeIdentity,
    record: Option<agent_core::PersistedCapabilityProbe>,
) -> Result<(), String> {
    let session_snapshot = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let Some(session) = sessions.get(session_id) else {
            return Ok(());
        };
        if session.runtime.model_endpoint_id.as_deref() != Some(identity.endpoint_id.as_str())
            || agent_core::capability_probe_identity(&session.runtime.settings.config).as_ref()
                != Some(identity)
        {
            return Ok(());
        }
        session.clone()
    };
    if record
        .as_ref()
        .is_some_and(|value| &value.identity != identity)
    {
        return Ok(());
    }

    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let Some(index) = mem
        .model_endpoints
        .iter()
        .position(|endpoint| endpoint.id == identity.endpoint_id)
    else {
        return Ok(());
    };
    let current_endpoint_identity =
        model_endpoint_session_candidate(&session_snapshot, &mem.model_endpoints[index])
            .ok()
            .and_then(|candidate| {
                agent_core::capability_probe_identity(&candidate.runtime.settings.config)
            });
    if current_endpoint_identity.as_ref() != Some(identity) {
        return Ok(());
    }
    if mem.model_endpoints[index].capability_probe == record {
        return Ok(());
    }
    let mut next = mem.model_endpoints.clone();
    next[index].capability_probe = record;
    save_model_endpoints(&mem.layout.memory_dir(), &next)?;
    mem.model_endpoints = next;
    Ok(())
}

fn handle_scoped_worker_event(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
    event: CoreSessionWorkerEvent,
) {
    match event {
        CoreSessionWorkerEvent::EndpointCommand {
            command,
            reply,
            expires,
            cancelled,
        } => {
            endpoint_authoring::dispatch(
                state, session_id, worker_id, command, reply, expires, cancelled,
            );
        }
        CoreSessionWorkerEvent::CommandAccepted { command_id } => {
            mark_core_command_accepted(state, session_id, &command_id);
        }
        CoreSessionWorkerEvent::TurnStarted { command_id } => {
            state.runtime_log.record(
                "core_turn_started_consumed",
                json!({
                    "session_id": session_id,
                    "context_id": context_id,
                    "worker_id": worker_id,
                    "command_id": command_id,
                }),
            );
            if let Some((turn, materialized_payload)) =
                activate_core_started_turn(state, session_id, worker_id, command_id.as_deref())
            {
                if let (Some(command_id), Some(payload)) =
                    (command_id.as_deref(), materialized_payload.as_ref())
                {
                    // Chat history is also ordered by timestamp on restore, so it
                    // must record the consume time that activate_core_started_turn
                    // used, not the original enqueue time.
                    let consumed_at_ms = turn.created_at_ms as i64;
                    let _ = persist_message_queue(state, session_id)
                        .and_then(|()| {
                            append_chat_history_message(
                                state,
                                session_id,
                                &payload.turn_id,
                                "user",
                                Some("task"),
                                Some(command_id),
                                consumed_at_ms,
                                payload.text.clone(),
                            )
                        })
                        .and_then(|()| {
                            append_worker_roles_history(
                                state,
                                session_id,
                                &payload.turn_id,
                                consumed_at_ms,
                                &payload.worker_roles,
                            )
                        })
                        .and_then(|()| persist_web_session(state, session_id));
                    publish_message_queue(state, session_id);
                }
                publish_core_semantic(
                    state,
                    session_id,
                    WireEvent::TurnStarted {
                        session_id: session_id.to_string(),
                        context_id: context_id.to_string(),
                        worker_id: worker_id.to_string(),
                        turn,
                    },
                );
            }
        }
        CoreSessionWorkerEvent::TurnProjection(projection) => {
            if !is_primary_worker(state, session_id, worker_id) {
                emit_worker_activity(
                    state,
                    session_id,
                    context_id,
                    worker_id,
                    json!({ "kind": "subworker_turn_projection", "projection": projection }),
                );
                return;
            }
            let applied = state.sessions.lock().ok().and_then(|mut sessions| {
                let session = sessions.get_mut(session_id)?;
                match session.turn_projection.apply(projection) {
                    ProjectionApplyResult::Applied { .. } => {
                        let versioned = session.turn_projection.current()?;
                        session.state = match &versioned.projection {
                            TurnProjection::Active(_) => "working",
                            TurnProjection::Finished(finished) => {
                                match &finished.outcome {
                                    agent_core::TurnProjectionOutcome::Completed => {
                                        session.message_queue.grant_after_normal_completion();
                                    }
                                    agent_core::TurnProjectionOutcome::Cancelled => {
                                        session.message_queue.block_continuation(
                                            MessageQueueBlockReason::UserCancelled,
                                        );
                                    }
                                    agent_core::TurnProjectionOutcome::Failed { .. } => {
                                        session.message_queue.block_continuation(
                                            MessageQueueBlockReason::TurnFailed,
                                        );
                                    }
                                    agent_core::TurnProjectionOutcome::Interrupted { .. } => {
                                        session.message_queue.block_continuation(
                                            MessageQueueBlockReason::TurnInterrupted,
                                        );
                                    }
                                }
                                "ready"
                            }
                        }
                        .to_string();
                        Some(versioned)
                    }
                    ProjectionApplyResult::Duplicate { .. }
                    | ProjectionApplyResult::IgnoredStale { .. } => None,
                }
            });
            if let Some(projection) = applied {
                let finished = matches!(projection.projection, TurnProjection::Finished(_));
                publish_core_semantic(
                    state,
                    session_id,
                    WireEvent::TurnProjection {
                        session_id: session_id.to_string(),
                        projection,
                    },
                );
                if finished {
                    let _ = persist_message_queue(state, session_id);
                    publish_message_queue(state, session_id);
                    dispatch_next_turn_intent_if_ready(state, session_id);
                }
            }
        }
        CoreSessionWorkerEvent::Topics(events) => {
            for event in events {
                if event.topic.name == agent_core::host::CORE_TOPIC_CHOICE {
                    choice::post_topic(state, session_id, context_id, worker_id, event);
                    continue;
                }
                // The session's primary context compression just completed:
                // this is the after_compression trigger boundary. Subworker
                // contexts compress independently and must not fire it.
                if event.topic.name == CORE_TOPIC_CONTEXT_COMPRESS
                    && event.payload.get("phase").and_then(Value::as_str) == Some("completed")
                    && is_primary_worker(state, session_id, worker_id)
                {
                    fire_trigger_timers(state, session_id, "after_compression");
                    refresh_resident_instructions_after_compaction(state, session_id);
                    refresh_turn_attachments_after_compaction(state, session_id);
                }
                if event.topic.name == CORE_TOPIC_MODEL_REPAIR {
                    if let Some(issue) = event.payload.get("issue").and_then(Value::as_str) {
                        if let Some(debug) = state.debug.as_ref() {
                            if let Err(error) = debug.record_repair(session_id, worker_id, issue) {
                                eprintln!("[timem_web_debug_error] session_id={session_id:?} reason={error}");
                            }
                        }
                    }
                }
                if event.topic.name == CORE_TOPIC_MODEL_ENDPOINT_FAILOVER {
                    if event.payload.get("phase").and_then(Value::as_str) == Some("switched")
                        && is_primary_worker(state, session_id, worker_id)
                    {
                        if let Some(endpoint_id) =
                            event.payload.get("endpoint_id").and_then(Value::as_str)
                        {
                            let profile = state.sessions.lock().ok().and_then(|mut sessions| {
                                let session = sessions.get_mut(session_id)?;
                                session.runtime.active_model_endpoint_id =
                                    Some(endpoint_id.to_string());
                                session.runtime_profile.active_model_endpoint_id =
                                    Some(endpoint_id.to_string());
                                Some(session.runtime_profile.clone())
                            });
                            if let Some(runtime_profile) = profile {
                                publish_semantic(
                                    state,
                                    WireEvent::SessionRuntimeUpdated {
                                        session_id: session_id.to_string(),
                                        runtime_profile,
                                    },
                                );
                            }
                        }
                    }
                    let endpoint_id = event
                        .payload
                        .get("endpoint_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            let model = event.payload.get("model").and_then(Value::as_str)?;
                            let base_url = event.payload.get("base_url").and_then(Value::as_str)?;
                            state
                                .mem
                                .lock()
                                .ok()?
                                .model_endpoints
                                .iter()
                                .find(|endpoint| {
                                    endpoint.model == model && endpoint.base_url == base_url
                                })
                                .map(|endpoint| endpoint.id.clone())
                        });
                    if event.payload.get("phase").and_then(Value::as_str) == Some("switching") {
                        if let Some(endpoint_id) = endpoint_id {
                            // Only rate-limit failures mark the cooldown state;
                            // transient system errors switch without cooling the
                            // endpoint out of future chains.
                            let rate_limit_switch = event
                                .payload
                                .get("error")
                                .and_then(Value::as_str)
                                .is_some_and(is_model_rate_limited_error);
                            if rate_limit_switch
                                && mark_endpoint_rate_limited(state, &endpoint_id, now_ms())
                            {
                                if let Ok(endpoints) = model_endpoint_reports(state) {
                                    publish_semantic(
                                        state,
                                        WireEvent::ModelEndpointsUpdated { endpoints },
                                    );
                                }
                            }
                        }
                    }
                }
                if event.topic.name == CORE_TOPIC_RUNTIME_ROOT_REPAIR_HELP {
                    if let Some(debug) = state.debug.as_ref() {
                        if let Err(error) =
                            debug.record_runtime_root_repair_help(session_id, worker_id)
                        {
                            eprintln!(
                                "[timem_web_debug_error] session_id={session_id:?} reason={error}"
                            );
                        }
                    }
                }
                if event.topic.name == CORE_TOPIC_ACTION
                    && event.payload.get("event").and_then(Value::as_str) == Some("finish")
                {
                    if let Some(debug) = state.debug.as_ref() {
                        let cpu_time = if event
                            .payload
                            .get("cpu_time_available")
                            .and_then(Value::as_bool)
                            == Some(true)
                        {
                            event
                                .payload
                                .get("cpu_time_ns")
                                .and_then(Value::as_u64)
                                .map(Duration::from_nanos)
                        } else {
                            None
                        };
                        if let Err(error) = debug.record_action_cpu(session_id, worker_id, cpu_time)
                        {
                            eprintln!(
                                "[timem_web_debug_error] session_id={session_id:?} reason={error}"
                            );
                        }
                    }
                }
                let toolgen_scoped = event.payload.get("runtime_phase").and_then(Value::as_str)
                    == Some("toolgen")
                    || event.topic.name == CORE_TOPIC_TOOLGEN;
                // A worker event queue is bound to one session. Never allow an
                // inconsistent payload to update or leak into another session's UI.
                if event.session_id != session_id
                    || event.context_id.as_deref() != Some(context_id)
                    || event.worker_id.as_deref() != Some(worker_id)
                {
                    emit_worker_activity(
                        state,
                        session_id,
                        context_id,
                        worker_id,
                        json!({
                            "kind": "topic_scope_mismatch",
                            "expected_session_id": session_id,
                            "expected_context_id": context_id,
                            "expected_worker_id": worker_id,
                            "received_session_id": event.session_id,
                            "received_context_id": event.context_id,
                            "received_worker_id": event.worker_id,
                        }),
                    );
                    continue;
                }
                response_preview::flush_pending(state, session_id);
                if event.topic.name == agent_core::CORE_TOPIC_EXTERNAL_REPLY {
                    agent_api::record_topic(state, session_id, context_id, worker_id, event);
                    continue;
                }
                // The Host's sanitized registration notice is the public
                // projection for this tool; raw action events may carry reply text.
                if event.topic.name == CORE_TOPIC_ACTION
                    && event.payload["action"].as_str() == Some("external_reply")
                {
                    continue;
                }
                if event.topic.name == "core.model.preview" {
                    if !toolgen_scoped {
                        response_preview::publish(state, session_id, worker_id, &event);
                    }
                    continue;
                }
                let mut wire_payload = event.wire_payload();
                if !toolgen_scoped {
                    if let Some(cwd) = event
                        .payload
                        .get("context_state")
                        .and_then(|value| value.get("cwd"))
                        .and_then(Value::as_str)
                    {
                        if let Ok(mut sessions) = state.sessions.lock() {
                            if let Some(session) = sessions.get_mut(session_id) {
                                if let Some(context) = session
                                    .contexts
                                    .iter_mut()
                                    .find(|context| context.context_id == context_id)
                                {
                                    context.current_dir = cwd.to_string();
                                }
                                if session.active_context_id == context_id {
                                    session.current_dir = cwd.to_string();
                                }
                            }
                        }
                        let _ = persist_web_session(state, session_id);
                    }
                }
                if let Some(response) = event.as_model_response() {
                    let reported_session_count = event
                        .payload
                        .get("global")
                        .and_then(|global| global.get("session_working_worker_count"))
                        .and_then(Value::as_u64)
                        .map(|count| count as usize);

                    if let Some(reported_session_count) = reported_session_count {
                        if let Ok(mut sessions) = state.sessions.lock() {
                            if let Some(session) = sessions.get_mut(session_id) {
                                session.reported_session_working_worker_count =
                                    Some(reported_session_count);
                            }
                        }
                    }
                    if !response.final_answer.is_empty()
                        && !toolgen_scoped
                        && is_primary_worker(state, session_id, worker_id)
                    {
                        if let Ok(message_id) =
                            append_message(state, session_id, "assistant", response.final_answer)
                        {
                            wire_payload["payload"]["ui_message_id"] = Value::String(message_id);
                            if let Ok(mut sessions) = state.sessions.lock() {
                                if let Some(session) = sessions.get_mut(session_id) {
                                    session.pending_completion_message_id = wire_payload["payload"]
                                        ["ui_message_id"]
                                        .as_str()
                                        .map(str::to_string);
                                    if let Some(active_turn_id) = session.active_turn_id.as_deref()
                                    {
                                        if let Some(turn) = session
                                            .turns
                                            .iter_mut()
                                            .find(|turn| turn.turn_id == active_turn_id)
                                        {
                                            turn.final_answer = Some(
                                                wire_payload["payload"]["final_answer"]
                                                    .as_str()
                                                    .unwrap_or_default()
                                                    .to_string(),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !toolgen_scoped {
                        set_worker_state(
                            state,
                            session_id,
                            worker_id,
                            if response.continue_work {
                                "working"
                            } else {
                                "ready"
                            },
                        );
                    }
                }
                if event.topic.name == agent_core::CORE_TOPIC_MEMO {
                    // The `op` field (created/updated/deleted/stops_finish)
                    // rides the core_topic turn event below for chat
                    // rendering. `stops_finish` is an informational
                    // memo-finish-guard notice: the authoritative memo state
                    // is unchanged, so skip the session projection update.
                    if event.payload.get("op").and_then(Value::as_str) != Some("stops_finish") {
                        let memo_text = event
                            .payload
                            .get("text")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        if let Ok(mut sessions) = state.sessions.lock() {
                            if let Some(session) = sessions.get_mut(session_id) {
                                session.active_memo = memo_text.clone();
                            }
                        }
                        let _ = persist_web_session(state, session_id);
                        publish_semantic(
                            state,
                            WireEvent::SessionMemoUpdated {
                                session_id: session_id.to_string(),
                                memo_text,
                            },
                        );
                    }
                }
                if event.topic.name == CORE_TOPIC_TIMER {
                    // Core timer topics carry the full authoritative timer
                    // set (model tool created/deleted). Replace the session
                    // projection while preserving host scheduling metadata.
                    if let Ok(topic_timers) =
                        serde_json::from_value::<Vec<TimerSpec>>(event.payload["timers"].clone())
                    {
                        let op = event
                            .payload
                            .get("op")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let target = event
                            .payload
                            .get("target")
                            .cloned()
                            .and_then(|value| serde_json::from_value::<TimerSpec>(value).ok());
                        let _ = merge_session_timers_from_core(
                            state,
                            session_id,
                            &topic_timers,
                            op,
                            target.as_ref(),
                        );
                    }
                }
                if event.topic.name == CORE_TOPIC_MAILBOX {
                    let sent = handle_mailbox_send_topic(state, session_id, &event.payload);
                    if let (Some(request_id), Some(outcome)) = (event.request_id(), sent) {
                        let reply = TopicReply::new(
                            session_id.to_string(),
                            event.topic.name.clone(),
                            HostDecision::Accept,
                            json!({
                                "mail_id": outcome.mail_id,
                                "initially_read": outcome.initially_read,
                                "accepted_count": outcome.accepted_count,
                                "failed_recipients": outcome.failed_recipients,
                                "unresolved_team_members": outcome.unresolved_team_members,
                                "error": outcome.error,
                            }),
                        )
                        .with_request_id(request_id);
                        let _ = relay_topic_reply_to_requesting_worker(
                            state,
                            session_id,
                            Some(worker_id),
                            reply,
                        );
                    }
                }
                if event.topic.name == CORE_TOPIC_TOOLGEN {
                    if let Ok(repo) = session_tool_repo(state, session_id) {
                        if let Ok(tools) = repo.list() {
                            if let Ok(mut sessions) = state.sessions.lock() {
                                if let Some(session) = sessions.get_mut(session_id) {
                                    session.tools = tools.clone();
                                }
                            }
                            publish_core_semantic(
                                state,
                                session_id,
                                WireEvent::ToolRepoUpdated {
                                    session_id: session_id.to_string(),
                                    tools,
                                },
                            );
                        }
                    }
                }
                if let Some(lifecycle) = event.as_lifecycle() {
                    if let Ok(mut sessions) = state.sessions.lock() {
                        if let Some(session) = sessions.get_mut(session_id) {
                            if let Some(worker) = lifecycle.worker {
                                if let Some(stored_worker) = session
                                    .workers
                                    .iter_mut()
                                    .find(|stored| stored.worker_id == worker_id)
                                {
                                    stored_worker.display_name = worker.display_name.clone();
                                }
                            }
                            session.max_llm_input_tokens = lifecycle.max_llm_input_tokens;
                        }
                    }
                    set_worker_state(state, session_id, worker_id, "ready");
                }
                let turn_ref = if event.topic.name == agent_core::CORE_TOPIC_LIFECYCLE {
                    None
                } else {
                    let target_turn_id =
                        core_topic_target_turn_id(state, session_id, &wire_payload);
                    append_turn_event(
                        state,
                        session_id,
                        target_turn_id.as_deref(),
                        "core_topic",
                        wire_payload.clone(),
                    )
                };
                publish_core_semantic(
                    state,
                    session_id,
                    WireEvent::CoreTopic {
                        session_id: session_id.to_string(),
                        turn_id: turn_ref.as_ref().map(|value| value.turn_id.clone()),
                        timeline_seq: turn_ref.as_ref().map(|value| value.timeline_seq),
                        created_at_ms: turn_ref.as_ref().map(|value| value.created_at_ms),
                        turn_event_id: turn_ref.map(|value| value.event_id),
                        event: wire_payload,
                    },
                );
            }
        }
        CoreSessionWorkerEvent::NativeCompactionObservationPersistence {
            endpoint_id,
            observation,
        } => {
            let persisted = match &observation {
                Some(observation) => {
                    persist_native_compaction_observation(state, &endpoint_id, observation.clone())
                }
                None => clear_native_compaction_observation(state, &endpoint_id),
            };
            match persisted {
                Ok(()) => {
                    if let Ok(updated) = model_endpoint_reports(state) {
                        publish_semantic(
                            state,
                            WireEvent::ModelEndpointsUpdated { endpoints: updated },
                        );
                    }
                }
                Err(error) => state.runtime_log.record(
                    "native_compaction_observation_persistence_failed",
                    json!({
                        "session_id": session_id,
                        "context_id": context_id,
                        "worker_id": worker_id,
                        "endpoint_id": endpoint_id,
                        "error": error,
                    }),
                ),
            }
        }
        CoreSessionWorkerEvent::CapabilityProbePersistence { identity, record } => {
            if let Err(error) = persist_capability_probe_event(state, session_id, &identity, record)
            {
                state.runtime_log.record(
                    "capability_probe_persistence_failed",
                    json!({
                        "session_id": session_id,
                        "context_id": context_id,
                        "worker_id": worker_id,
                        "endpoint_id": identity.endpoint_id,
                        "error": error,
                    }),
                );
            }
        }
        CoreSessionWorkerEvent::ModelRequest {
            round,
            emitted_at_ms,
            prompt,
            interaction_profile,
            interaction_request,
            api_payload,
        } => {
            let consumed_at_ms = now_ms();
            let event_delay_ms = consumed_at_ms.saturating_sub(emitted_at_ms);
            let api_payload_bytes = api_payload
                .as_deref()
                .and_then(|payload| serde_json::to_vec(payload).ok())
                .map(|payload| payload.len());
            state.runtime_log.record(
                "core_model_request_consumed",
                json!({
                    "session_id": session_id,
                    "context_id": context_id,
                    "worker_id": worker_id,
                    "round": round,
                    "emitted_at_ms": emitted_at_ms,
                    "event_delay_ms": event_delay_ms,
                    "prompt_bytes": prompt.len(),
                    "api_payload_bytes": api_payload_bytes,
                }),
            );
            if let Some(debug) = state.debug.as_ref() {
                if let Some(profile) = interaction_profile.as_ref() {
                    if let Err(error) =
                        debug.record_interaction_profile(session_id, worker_id, profile)
                    {
                        eprintln!(
                            "[timem_web_debug_error] session_id={session_id:?} reason={error}"
                        );
                    }
                }
                match debug.record_prompt(
                    session_id,
                    worker_id,
                    round,
                    &prompt,
                    interaction_request.as_deref(),
                    api_payload.as_deref(),
                ) {
                    Ok(metrics) => state.runtime_log.record(
                        "debug_prompt_persisted",
                        json!({
                            "session_id": session_id,
                            "context_id": context_id,
                            "worker_id": worker_id,
                            "round": round,
                            "request_sequence": metrics.request_sequence,
                            "event_delay_ms": event_delay_ms,
                            "state_ms": metrics.state_ms,
                            "prompt_render_write_ms": metrics.prompt_render_write_ms,
                            "statistics_render_write_ms": metrics.statistics_render_write_ms,
                            "record_total_ms": metrics.total_ms,
                            "emitted_to_persisted_ms": now_ms().saturating_sub(emitted_at_ms),
                        }),
                    ),
                    Err(error) => {
                        eprintln!(
                            "[timem_web_debug_error] session_id={session_id:?} reason={error}"
                        );
                        state.runtime_log.record(
                            "debug_prompt_persist_failed",
                            json!({
                                "session_id": session_id,
                                "context_id": context_id,
                                "worker_id": worker_id,
                                "round": round,
                                "event_delay_ms": event_delay_ms,
                                "reason": error,
                            }),
                        );
                    }
                }
            }
            set_worker_state(state, session_id, worker_id, "working");
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({
                    "kind": "model_request",
                    "round": round,
                    "reasoning_enabled": api_payload
                        .as_deref()
                        .is_some_and(agent_core::model_api::request_uses_reasoning)
                }),
            );
        }
        CoreSessionWorkerEvent::ReasoningUpgrade(upgrade) => {
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({"kind":"reasoning_upgrade", "from":upgrade.from, "to":upgrade.to}),
            );
        }
        CoreSessionWorkerEvent::ModelRequestCompleted {
            round,
            latency,
            ttft,
        } => {
            if let Some(debug) = state.debug.as_ref() {
                if let Err(error) =
                    debug.record_llm_latency(session_id, worker_id, round, latency, ttft)
                {
                    eprintln!("[timem_web_debug_error] session_id={session_id:?} reason={error}");
                }
            }
            let turn_ref = emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({
                    "kind": "model_request_completed",
                    "round": round,
                    "latency_ms": latency.as_millis(),
                    "ttft_ms": ttft.map(|value| value.as_millis()),
                }),
            );
            if let Some(turn_ref) = turn_ref {
                if let Ok(mut sessions) = state.sessions.lock() {
                    if let Some(session) = sessions.get_mut(session_id) {
                        session.model_telemetry.observe_model_request_completed(
                            &turn_ref.turn_id,
                            context_id,
                            worker_id,
                            round,
                            latency,
                            ttft,
                        );
                    }
                }
            }
        }
        CoreSessionWorkerEvent::ModelResponseParsed { tool_count } => {
            if let Some(debug) = state.debug.as_ref() {
                if let Err(error) =
                    debug.record_tools_per_response(session_id, worker_id, tool_count)
                {
                    eprintln!("[timem_web_debug_error] session_id={session_id:?} reason={error}");
                }
            }
        }
        CoreSessionWorkerEvent::ModelResponse {
            round,
            usage,
            content,
            reasoning,
            reasoning_truncated,
            tool_calls,
            truncated,
            runtime_phase,
            composition,
        } => {
            if let Some(debug) = state.debug.as_ref() {
                if let Err(error) = debug.record_llm_response(
                    session_id,
                    worker_id,
                    round,
                    crate::debug_session::DebugLlmResponse {
                        usage: &usage,
                        content: &content,
                        reasoning: &reasoning,
                        reasoning_truncated,
                        tool_calls: &tool_calls,
                        truncated,
                    },
                ) {
                    eprintln!("[timem_web_debug_error] session_id={session_id:?} reason={error}");
                }
            }
            let turn_ref = emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({
                    "kind": "model_response",
                    "round": round,
                    "usage": usage,
                    "runtime_phase": runtime_phase,
                    // Display-only split of this request's exact prompt_tokens.
                    "context_composition": composition
                        .as_ref()
                        .and_then(|composition| context_composition::anchor(composition, usage.prompt_tokens)),
                }),
            );
            if let Some(turn_ref) = turn_ref {
                let telemetry = state.sessions.lock().ok().and_then(|mut sessions| {
                    let session = sessions.get_mut(session_id)?;
                    if !session.model_telemetry.observe_model_response(
                        &turn_ref.turn_id,
                        context_id,
                        worker_id,
                        round,
                        turn_ref.created_at_ms,
                        session.telemetry_reset_at_ms,
                        &usage,
                    ) {
                        return None;
                    }
                    Some(session.model_telemetry.projection())
                });
                if let Some(telemetry) = telemetry {
                    publish_semantic(
                        state,
                        WireEvent::SessionModelTelemetryUpdated {
                            session_id: session_id.to_string(),
                            telemetry,
                        },
                    );
                }
            }
        }
        CoreSessionWorkerEvent::ModelRetry {
            attempt,
            max_attempts,
            delay,
            error,
        } => {
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({ "kind": "model_retry", "attempt": attempt, "max_attempts": max_attempts, "delay_ms": delay.as_millis(), "error": error }),
            );
        }
        CoreSessionWorkerEvent::ModelError { error } => {
            if let Some(debug) = state.debug.as_ref() {
                if let Err(debug_error) = debug.record_model_failure(session_id, worker_id) {
                    eprintln!(
                        "[timem_web_debug_error] session_id={session_id:?} reason={debug_error}"
                    );
                }
            }
            set_worker_state(state, session_id, worker_id, "error");
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({ "kind": "model_error", "error": error }),
            );
        }
        CoreSessionWorkerEvent::UnconsumedSupplements { supplements } => {
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(session) = sessions.get_mut(session_id) {
                    session
                        .pending_unconsumed_supplements
                        .extend(supplements.clone());
                }
            }
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({ "kind": "unconsumed_supplements", "supplements": supplements }),
            );
        }
        CoreSessionWorkerEvent::TurnFinished { outcome } => {
            set_worker_state(state, session_id, worker_id, "ready");
            if !is_primary_worker(state, session_id, worker_id) {
                emit_worker_activity(
                    state,
                    session_id,
                    context_id,
                    worker_id,
                    json!({ "kind": "subworker_turn_finished", "text": outcome.text }),
                );
                return;
            }
            // A supplement recorded while the turn was finishing was never
            // consumed. Natural exhaustion AND a `task_finished` stop are both
            // clean completions, so the pending user input must start a new
            // turn instead of being silently stranded in `recorded` state.
            // Stopped/error turns stay fail-closed: the user drives recovery.
            let should_resubmit_unconsumed_supplements = matches!(
                outcome.stop_reason,
                None | Some(agent_core::TurnStopReason::TurnFinished)
            );
            // A stopped turn does not emit a final model-response topic after the
            // worker guard is released. The last reported count therefore still
            // includes this primary worker. Remove that stale primary contribution
            // before deriving the authoritative session state.
            let stopped_while_primary_was_active = outcome.stop_reason.is_some();
            let completion = json!({
                "stats": outcome.stats,
                "latest_usage": outcome.latest_usage,
                "elapsed_ms": outcome.elapsed.as_millis(),
                "repair_issue": outcome.repair_issue,
                "stop_reason": outcome.stop_reason.map(|reason| format!("{reason:?}")),
                "toolgen_retrospect": outcome.toolgen_retrospect,
            });
            // The task_finished summary rides on outcome.text as the
            // authoritative final answer. Persist it as an Assistant history
            // record when no completion message was recorded yet, so a Host
            // restart or attach snapshot can restore the final answer.
            let existing_completion_message_id = state.sessions.lock().ok().and_then(|sessions| {
                sessions
                    .get(session_id)
                    .and_then(|session| session.pending_completion_message_id.clone())
            });
            let finished_by_task_summary =
                outcome.stop_reason == Some(agent_core::TurnStopReason::TurnFinished);
            let summary_message_id = if finished_by_task_summary
                && !outcome.text.is_empty()
                && existing_completion_message_id.is_none()
            {
                append_message(state, session_id, "assistant", outcome.text.clone()).ok()
            } else {
                None
            };
            let mut terminal_outcome = json!({
                "text": outcome.text,
                "completion": completion,
                "work_diagrams": null,
            });
            let (message_id, turn_id) = if let Ok(mut sessions) = state.sessions.lock() {
                sessions
                    .get_mut(session_id)
                    .map(|session| {
                        let turn_id = session
                            .active_turn_id
                            .take()
                            .or_else(|| session.pending_turn_id.take());
                        session.pending_turn_id = None;
                        session.cancelling_turn_id = None;
                        if let Some(active_turn_id) = turn_id.as_deref() {
                            // Invalidate picks before an idle session becomes visible to dispatch.
                            if !should_resubmit_unconsumed_supplements {
                                choice::cancel_turn(state, session_id, active_turn_id);
                            }
                            if let Some(turn) = session
                                .turns
                                .iter_mut()
                                .find(|turn| turn.turn_id == active_turn_id)
                            {
                                turn.state = "finished".to_string();
                                turn.completion = Some(completion.clone());
                                if !turn.work_diagrams.is_empty() {
                                    terminal_outcome["work_diagrams"] = json!(&turn.work_diagrams);
                                }
                                // Live clients may receive no further snapshot. Send the folded
                                // projection even when a revert left an explicit empty edit list.
                                if let Some(changes) = &turn.file_changes {
                                    terminal_outcome["file_changes"] = json!(changes);
                                }
                            }
                        }
                        let reported_session_working = session
                            .reported_session_working_worker_count
                            .take()
                            .map(|count| {
                                count.saturating_sub(usize::from(stopped_while_primary_was_active))
                            });
                        if reported_session_working.unwrap_or(0) == 0 {
                            for worker in &mut session.workers {
                                if worker.state == "working" {
                                    worker.state = "ready".to_string();
                                }
                            }
                        }
                        session.state =
                            if session.workers.iter().any(|worker| worker.state == "error") {
                                "error"
                            } else if session
                                .workers
                                .iter()
                                .all(|worker| worker.state == "stopped")
                            {
                                "stopped"
                            } else if reported_session_working.unwrap_or(0) > 0
                                || session
                                    .workers
                                    .iter()
                                    .any(|worker| worker.state == "working")
                            {
                                "working"
                            } else {
                                "ready"
                            }
                            .to_string();
                        if let Some(summary_id) = summary_message_id.as_deref() {
                            session.pending_completion_message_id = Some(summary_id.to_string());
                            if let Some(active_turn_id) = turn_id.as_deref() {
                                if let Some(turn) = session
                                    .turns
                                    .iter_mut()
                                    .find(|turn| turn.turn_id == active_turn_id)
                                {
                                    turn.final_answer = Some(outcome.text.clone());
                                }
                            }
                        }
                        let message_id =
                            session
                                .pending_completion_message_id
                                .take()
                                .and_then(|message_id| {
                                    session
                                        .messages
                                        .iter_mut()
                                        .find(|message| message.id == message_id)
                                        .map(|message| {
                                            message.completion = Some(completion.clone());
                                            message.id.clone()
                                        })
                                });
                        (message_id, turn_id)
                    })
                    .unwrap_or_default()
            } else {
                Default::default()
            };
            if let Some(turn_id) = turn_id.as_deref() {
                let mut extra = BTreeMap::new();
                extra.insert("completion".to_string(), completion.clone());
                let _ = append_history_record(
                    state,
                    session_id,
                    &ChatHistoryRecord::Event {
                        role: ChatHistoryRole::System,
                        turn_id: turn_id.to_string(),
                        created_at_ms: now_ms_i64(),
                        kind: ChatHistoryEventKind::Stats,
                        content: "Turn completed.".to_string(),
                        extra,
                    },
                );
            }
            let _ = persist_web_session(state, session_id);
            let finished_external_turn = turn_id.clone();
            terminal_outcome["message_id"] = json!(message_id);
            publish_core_semantic(
                state,
                session_id,
                WireEvent::TurnFinished {
                    session_id: session_id.to_string(),
                    turn_id,
                    outcome: terminal_outcome,
                },
            );
            // Accepted-but-unconsumed supplements belong to the just-finished
            // turn's terminal handoff and have priority over ordinary queued
            // next-turn intents. Resubmit them first; on success the new active
            // turn makes the queue dispatch below a no-op. If resubmission fails,
            // keep the ordinary queue blocked so it cannot overtake the user's
            // higher-priority follow-up.
            let priority_handoff_ready = !should_resubmit_unconsumed_supplements
                || resubmit_unconsumed_supplements(state, session_id, context_id, worker_id);
            if let Some(finished_turn) = finished_external_turn.as_deref() {
                agent_api::close_turn(state, session_id, Some(finished_turn));
            }
            if priority_handoff_ready {
                dispatch_next_turn_intent_if_ready(state, session_id);
            }
            // The model ended the turn through task_finished: this is the
            // session_idle trigger boundary. Fires nothing unless an armed
            // session_idle trigger timer exists; delivery rides the normal
            // timer path (new turn when idle, supplement when a queued intent
            // already opened the next turn).
            if finished_by_task_summary {
                fire_trigger_timers(state, session_id, "session_idle");
            }
        }
        CoreSessionWorkerEvent::WorkerStopped => {
            set_worker_state(state, session_id, worker_id, "stopped");
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({ "kind": "worker_stopped" }),
            );
        }
    }
}

fn resubmit_unconsumed_supplements(
    state: &AppState,
    session_id: &str,
    context_id: &str,
    worker_id: &str,
) -> bool {
    let mut supplements = state
        .sessions
        .lock()
        .ok()
        .and_then(|mut sessions| {
            sessions
                .get_mut(session_id)
                .map(|session| std::mem::take(&mut session.pending_unconsumed_supplements))
        })
        .unwrap_or_default();
    // A settings change must see either the old turn or the whole rebound
    // batch. Use the same admission barrier as POST, before any session lock.
    let _admission = if supplements.iter().any(|s| s.external_request_id.is_some()) {
        match state.command_global_barrier.read() {
            Ok(guard) => Some(guard),
            Err(_) => {
                state
                    .runtime_log
                    .record("external_handoff_barrier_poisoned", json!({}));
                supplements.retain(|item| item.external_request_id.is_none());
                None
            }
        }
    } else {
        None
    };
    supplements.retain(|item| {
        item.external_request_id
            .as_deref()
            .is_none_or(|key| agent_api::can_handoff(state, session_id, key))
    });
    if supplements.is_empty() {
        return true;
    }
    let text = supplements
        .iter()
        .filter(|item| item.external_request_id.is_none())
        .map(|supplement| supplement.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let result = submit_unconsumed_supplement_handoff(state, session_id, &supplements);
    drop(_admission);
    match result {
        Ok(turn) => {
            publish_core_semantic(
                state,
                session_id,
                WireEvent::TurnUpdated {
                    session_id: session_id.to_string(),
                    turn,
                },
            );
            true
        }
        Err(error) => {
            if let Ok(mut sessions) = state.sessions.lock() {
                if let Some(session) = sessions.get_mut(session_id) {
                    let mut retained = supplements
                        .into_iter()
                        .filter(|item| item.external_request_id.is_none())
                        .collect::<Vec<_>>();
                    retained.append(&mut session.pending_unconsumed_supplements);
                    session.pending_unconsumed_supplements = retained;
                }
            }
            emit_worker_activity(
                state,
                session_id,
                context_id,
                worker_id,
                json!({
                    "kind": "unconsumed_supplements_resubmit_failed",
                    "error": error,
                    "text": text,
                }),
            );
            false
        }
    }
}

fn submit_unconsumed_supplement_handoff(
    state: &AppState,
    session_id: &str,
    supplements: &[timem_session::UnconsumedSupplement],
) -> Result<WebTurn, String> {
    let compact = supplements.iter().any(|item| item.manual_context_compress);
    if compact {
        primary_worker_handle(state, session_id)?.request_manual_context_compress()?;
        if supplements.iter().all(|item| item.manual_context_compress) {
            return submit_turn_with_selected_attachments_and_kind(
                state,
                session_id,
                String::new(),
                Some(&[]),
                None,
                Vec::new(),
                "resume_directly",
            );
        }
    }
    let text_supplements = supplements
        .iter()
        .filter(|item| !item.manual_context_compress)
        .cloned()
        .collect::<Vec<_>>();
    let supplements = text_supplements.as_slice();
    // A handoff replay must keep the runtime origin: mailbox deliveries and
    // timer fires queued as system supplements would otherwise downgrade into
    // user questions (## USER plus a user timestamp) when the Host re-submits
    // them after the finishing turn. A batch mixed with real user input stays
    // on the user channel.
    let system_handoff =
        !supplements.is_empty() && supplements.iter().all(|supplement| supplement.system_input);
    validate_session_model_service_config(state, session_id)?;
    apply_pending_session_mcp(state, session_id)?;
    let previous_session;
    let turn;
    {
        let mut sessions = state
            .sessions
            .lock()
            .map_err(|_| "session_store_poisoned".to_string())?;
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| "session_not_found".to_string())?;
        if current_turn_id(session).is_some() {
            return Err("turn_already_active_use_supplement".to_string());
        }
        previous_session = session.clone();
        let created_at_ms = now_ms();
        let mut user_entries = Vec::with_capacity(supplements.len());
        for (index, supplement) in supplements.iter().enumerate() {
            let original = supplement.command_id.as_deref().and_then(|command_id| {
                session.turns.iter().rev().find_map(|candidate| {
                    candidate
                        .user_entries
                        .iter()
                        .rev()
                        .find(|entry| entry.command_id.as_deref() == Some(command_id))
                        .cloned()
                })
            });
            user_entries.push(WebTurnUserEntry {
                kind: if supplement.external_request_id.is_some() {
                    agent_api::EXTERNAL_SUPPLEMENT_KIND.to_string()
                } else if system_handoff {
                    "mailbox".to_string()
                } else if index == 0 {
                    "task".to_string()
                } else {
                    "supplement".to_string()
                },
                text: supplement.text.clone(),
                attachments: original
                    .as_ref()
                    .map(|entry| entry.attachments.clone())
                    .unwrap_or_default(),
                created_at_ms,
                timeline_seq: Some(index as u64),
                command_id: supplement.command_id.clone(),
                delivery_state: Some(ChatCommandDeliveryState::CoreAccepted),
                worker_roles: original.map(|entry| entry.worker_roles).unwrap_or_default(),
                mail_card: None,
            });
        }
        turn = WebTurn {
            preview: None,
            turn_id: unique_web_id("web_turn"),
            state: "pending".to_string(),
            created_at_ms,
            interrupted_at_ms: None,
            user_entries,
            events: Vec::new(),
            final_answer: None,
            completion: None,
            events_slimmed: false,
            history_event_count: 0,

            file_changes: None,
            work_diagrams: WorkDiagrams::default(),
            file_change_state: TurnFileChangeAccumulator::default(),
        };
        session.pending_turn_id = Some(turn.turn_id.clone());
        session.turns.push(turn.clone());
        if session.turns.len() > MAX_SESSION_TURNS {
            let excess = session.turns.len() - MAX_SESSION_TURNS;
            session.turns.drain(..excess);
        }
        session.messages.push(WebChatMessage {
            id: unique_web_id("msg_user"),
            role: "user".to_string(),
            text: supplements
                .iter()
                .map(|supplement| supplement.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            created_at_ms,
            kind: if system_handoff {
                Some("mailbox".to_string())
            } else {
                None
            },
            completion: None,
        });
    }

    let persist_result = turn
        .user_entries
        .iter()
        .try_for_each(|entry| {
            append_chat_history_message(
                state,
                session_id,
                &turn.turn_id,
                "user",
                Some(&entry.kind),
                entry.command_id.as_deref(),
                entry.created_at_ms as i64,
                entry.text.clone(),
            )
            .and_then(|()| {
                append_worker_roles_history(
                    state,
                    session_id,
                    &turn.turn_id,
                    entry.created_at_ms as i64,
                    &entry.worker_roles,
                )
            })
        })
        .and_then(|()| persist_web_session(state, session_id));
    if let Err(error) = persist_result {
        restore_previous_session(state, session_id, previous_session);
        return Err(error);
    }

    // External request entries keep their own (native) files on the entry
    // they were recorded on; the user's uploads and worker roles come from the
    // user's entries only.
    let attachments = turn
        .user_entries
        .iter()
        .filter(|entry| entry.kind != agent_api::EXTERNAL_SUPPLEMENT_KIND)
        .flat_map(|entry| entry.attachments.iter().cloned())
        .collect::<Vec<_>>();
    let roles = turn
        .user_entries
        .iter()
        .flat_map(|entry| entry.worker_roles.iter().cloned())
        .collect::<Vec<_>>();
    let host_context = session_context_with_roles(state, session_id, &attachments, &roles)?;
    let returned_context = combine_additional_contexts(
        supplements
            .iter()
            .filter(|supplement| supplement.external_request_id.is_none())
            .filter_map(|supplement| supplement.additional_context.as_deref())
            .map(Some),
    );
    let additional_context =
        combine_additional_contexts([host_context.as_deref(), returned_context.as_deref()]);
    let input = supplements
        .iter()
        .filter(|item| item.external_request_id.is_none())
        .map(|supplement| supplement.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    // A replayed external request keeps exactly the files its own entry
    // recorded, matched by command id: listed as external (never "by the
    // user"), images anchored to the request's RUNTIME block. Aggregating
    // every external entry's files would hand one requester another
    // requester's pictures.
    let boundaries = session_prompt_boundaries(state, session_id)?;
    let entry_files_for = |item: &timem_session::UnconsumedSupplement| -> Result<
        (
            Option<String>,
            Vec<agent_core::ModelImagePart>,
        ),
        String,
    > {
        let Some(command_id) = item.command_id.as_deref() else {
            return Ok((None, Vec::new()));
        };
        let files: Vec<WebAttachment> = turn
            .user_entries
            .iter()
            .filter(|entry| {
                entry.kind == agent_api::EXTERNAL_SUPPLEMENT_KIND
                    && entry.command_id.as_deref() == Some(command_id)
            })
            .flat_map(|entry| entry.attachments.iter().cloned())
            .collect();
        if files.is_empty() {
            return Ok((None, Vec::new()));
        }
        Ok((
            external_files_context(&files, &boundaries),
            turn_image_parts_for(state, session_id, &files)?,
        ))
    };
    // Mailbox/timer handoffs start a real model request (often the first one
    // after a teammate changed), so the resident slots are refreshed first.
    let enqueue = refresh_worker_residents(state, session_id).and_then(|worker| {
        let external = supplements
            .iter()
            .filter(|item| item.external_request_id.is_some())
            .map(|item| {
                // The request's own context (if Core returned one) wins; the
                // entry's file listing is only a fallback.
                let (files_context, images) = entry_files_for(item)?;
                let mut supplement = agent_core::UserSupplement::runtime(
                    &item.text,
                    item.additional_context.clone().or(files_context),
                )
                .with_images(images);
                supplement.external_request_id = item.external_request_id.clone();
                Ok((supplement, None))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut tokens = Vec::with_capacity(external.len());
        for item in supplements
            .iter()
            .filter_map(|item| item.external_request_id.as_deref())
        {
            agent_api::bind_turn(state, session_id, &turn.turn_id, item)?;
            tokens.push(agent_api::revocation_token(state, session_id, item)?);
        }
        if !external.is_empty() {
            if input.is_empty() {
                worker.run_external_request_turn_with_revocation_tokens(external, &tokens)
            } else {
                worker.run_turn_batch_with_supplements_images_and_revocation_tokens(
                    input,
                    additional_context,
                    None,
                    external,
                    turn_image_parts_for(state, session_id, &attachments)?,
                    &tokens,
                )
            }
        } else if system_handoff {
            // Runtime-originated supplements replay through the system turn
            // channel so they still render under ## RUNTIME, never as a user
            // question. Mailbox/timer handoffs carry no images.
            worker.run_system_turn_with_command_id(input, additional_context, None)
        } else {
            turn_image_parts_for(state, session_id, &attachments).and_then(|images| {
                // The original command IDs were already accepted by Core when
                // the supplements entered the finishing turn. Preserve them on
                // the Web entries, but use an internal handoff (no external
                // command ID) for this new Core turn so deduplication cannot
                // suppress it.
                worker.run_turn_with_command_id_and_images(input, additional_context, None, images)
            })
        }
    });
    if let Err(error) = enqueue {
        agent_api::close_turn(state, session_id, Some(&turn.turn_id));
        restore_previous_session(state, session_id, previous_session);
        let _ = persist_web_session(state, session_id);
        return Err(error);
    }
    Ok(turn)
}

fn is_primary_worker(state: &AppState, session_id: &str, worker_id: &str) -> bool {
    state
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|session| session.primary_worker_id == worker_id)
        })
        .unwrap_or(false)
}

fn aggregate_web_session_state(workers: &[WebWorker], fallback: &str) -> String {
    if workers.iter().any(|worker| worker.state == "working") {
        "working"
    } else if workers.iter().any(|worker| worker.state == "error") {
        "error"
    } else if !workers.is_empty() && workers.iter().all(|worker| worker.state == "stopped") {
        "stopped"
    } else if fallback == "interrupted" {
        "interrupted"
    } else {
        "ready"
    }
    .to_string()
}

fn set_worker_state(state: &AppState, session_id: &str, worker_id: &str, worker_state: &str) {
    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(session) = sessions.get_mut(session_id) {
            if worker_state == "working" && session.cancelling_turn_id.is_some() {
                return;
            }
            if let Some(worker) = session
                .workers
                .iter_mut()
                .find(|worker| worker.worker_id == worker_id)
            {
                worker.state = worker_state.to_string();
            }
            session.state = aggregate_web_session_state(&session.workers, &session.state);
        }
    }
}

/// Restored turns and terminal snapshot turns ship a bounded event window.
/// The window only feeds the collapsed Thought/Action preview: the turn's file
/// changes travel as their own projection (`WebTurn::file_changes`), folded from
/// the complete history before this trim, so dropping old events can never
/// shrink the reported file set.
const RESTORED_TURN_EVENT_LIMIT: usize = 40;

const LIVE_TURN_EVENT_LIMIT: usize = 2000;

/// Keep diagram evidence inside the window, then the newest remaining rows.
fn trim_turn_events(events: &mut Vec<WebTurnEvent>, limit: usize) -> bool {
    let excess = events.len().saturating_sub(limit);
    if excess == 0 {
        return false;
    }
    let mut protected = diagram::MAX_PUBLICATIONS;
    let mut drop_count = excess;
    events.retain(|item| {
        if drop_count == 0 {
            return true;
        }
        if protected > 0
            && (item.payload["topic"]["name"] == diagram::PUBLISHED
                || (item.payload["topic"]["name"] == diagram::RESULT
                    && item.payload["payload"]["status"] == "confirmed"))
        {
            protected -= 1;
            return true;
        }
        drop_count -= 1;
        false
    });
    true
}

/// A turn's file-change summary is what the client draws as file rows, and a
/// reader looks at one expanded diff at a time. Restored turns already bound
/// each event's diff, but the folded summary did not: one generated bundle or
/// JSON dump diff can reach a megabyte, and the hello frame ships every turn of
/// every session. Oversized diffs therefore degrade to the static "diff too
/// large" row instead of inflating the connect payload.
const SNAPSHOT_FILE_CHANGE_DIFF_BYTES: usize = 32 * 1024;

/// `turn_edits` rows are the ledger's authoritative net evidence. The host
/// folds them into `WebTurn::file_changes` the moment they arrive (and again
/// from raw history on restore), so the snapshot copy is pure duplication — and
/// every mid-turn action event carries the whole cumulative ledger, which makes
/// that duplication the dominant cost of a long turn's snapshot.
fn strip_snapshot_turn_edits(payload: &mut Value) {
    let topic = payload
        .get("topic")
        .and_then(|topic| topic.get("name"))
        .and_then(Value::as_str);
    if topic != Some(CORE_TOPIC_ACTION) && topic != Some(CORE_TOPIC_MODEL_RESPONSE) {
        return;
    }
    if let Some(inner) = payload.get_mut("payload").and_then(Value::as_object_mut) {
        inner.remove("turn_edits");
    }
}

/// Snapshot-only trim of data that exists for the live wire alone: the
/// duplicated ledger rows and full-size diffs. It runs on the session clone
/// taken by `snapshot_for`, so live delivery and the in-memory turn keep full
/// fidelity.
fn slim_turn_for_snapshot_transport(turn: &mut WebTurn) {
    for event in turn.events.iter_mut() {
        strip_snapshot_turn_edits(&mut event.payload);
    }
    let Some(summary) = turn.file_changes.as_mut() else {
        return;
    };
    for edit in summary.edits.iter_mut() {
        let Some(diff) = edit.diff.as_ref() else {
            continue;
        };
        if diff.len() > SNAPSHOT_FILE_CHANGE_DIFF_BYTES {
            edit.diff = None;
            edit.truncated = true;
        }
    }
}

/// All evidence has already been folded. Select the bounded window (including
/// protected diagram events) *before* cloning or walking any JSON for preview.
fn slim_terminal_events(turn: &mut WebTurn) {
    turn.events_slimmed |= trim_turn_events(&mut turn.events, RESTORED_TURN_EVENT_LIMIT);
    for event in &mut turn.events {
        let payload = slim_restored_action_event(
            truncate_restored_event_value(event.payload.clone(), 0),
            &event.payload,
        );
        turn.events_slimmed |= payload != event.payload;
        event.payload = payload;
    }
}

/// Only project a detached session. An active/cancelling turn retains its
/// stream; the live-only ledger and oversized diffs never ship in a snapshot.
fn project_session_turns(turns: &mut [WebTurn], active: Option<&str>, cancelling: Option<&str>) {
    for turn in turns {
        let id = Some(turn.turn_id.as_str());
        if id != active && id != cancelling && turn.state != "working" {
            slim_terminal_events(turn);
        }
        slim_turn_for_snapshot_transport(turn);
    }
}

fn omit_session_turns(session: &mut WebSession) {
    session.omitted_turn_activity_at_ms = session.turns.last().map(|turn| {
        let entries = turn.user_entries.iter().map(|entry| entry.created_at_ms);
        let events = turn
            .events
            .iter()
            .filter(|event| event.source != "ui_activity")
            .map(|event| event.created_at_ms);
        entries
            .chain(events)
            .chain(turn.interrupted_at_ms)
            .max()
            .unwrap_or_default()
            .max(turn.created_at_ms)
    });
    session.turns = Vec::new();
    session.turns_omitted = true;
}

/// Both the progress event and a client connecting mid-restore use this
/// projection. Keep messages, activity and cursors; a click on a background
/// row can request its turns immediately, even before the final Hello.
fn project_session_history(session: &mut WebSession, defer_background: bool) {
    if defer_background
        && !session.turns.is_empty()
        && session.state != "working"
        && session.active_turn_id.is_none()
        && session.cancelling_turn_id.is_none()
    {
        omit_session_turns(session);
        return;
    }
    project_session_turns(
        &mut session.turns,
        session.active_turn_id.as_deref(),
        session.cancelling_turn_id.as_deref(),
    );
}

fn snapshot_for(state: &AppState, port: u16) -> WebSnapshot {
    // Sample before cloning so a partial baseline can never claim that the
    // restore is complete if the last worker finishes during projection.
    let restoring = state
        .session_restore_in_progress
        .load(std::sync::atomic::Ordering::SeqCst);
    let mut sessions: Vec<_> = state
        .sessions
        .lock()
        .map(|sessions| sessions.values().cloned().collect())
        .unwrap_or_default();
    // LRU 排序（用户反馈）：view-focus / 最后 turn 活动新到旧，同刻按新会话优先。
    // 正在工作的会话优先于 LRU（用户反馈）：刷新后多个会话并行工作时，用户
    // 最可能切过去看的就是它们；若按 LRU 让当前选中的会话先吃掉预算，其他
    // 活跃会话的 turns 会被省略，切换时只能按需拉取，而拉取又会被 Hello/
    // 事件重放占满的 socket 背压拒绝，表现为"切过去没有内容"。
    let view_focus = state
        .session_view_focus
        .lock()
        .map(|focus| focus.clone())
        .unwrap_or_default();
    sessions.sort_by(|left, right| {
        let left_working = left.state == "working";
        let right_working = right.state == "working";
        right_working
            .cmp(&left_working)
            .then_with(|| {
                session_view_recency(&view_focus, right)
                    .cmp(&session_view_recency(&view_focus, left))
            })
            .then_with(|| right.ordinal.cmp(&left.ordinal))
    });
    // 8MB turns 预算：LRU 头号会话始终完整携带（落地视图可用），其余在预算内
    // 依次携带；超限会话置空 turns 并标记 `turns_omitted`，选中时按需拉取。
    // 用户反馈："一旦超限后面全省略"会让排在大会话后面的小会话也被截掉，
    // 明明装得下却要点击后再加载。现在每个会话独立判断装不装得下：装得下就装，
    // 预算总量不变。
    let mut turns_budget_bytes = 0usize;
    for (index, session) in sessions.iter_mut().enumerate() {
        project_session_history(session, restoring && index != 0);
        if session.turns_omitted {
            continue;
        }
        let turns_bytes = serde_json::to_vec(&session.turns)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX);
        // 预算尚未使用时会话总能装下（保证头号会话落地视图可用）；之后逐个判断，
        // 装不下的会话只省略自己，不再连累其后的会话。
        let within_budget = turns_budget_bytes == 0
            || turns_budget_bytes.saturating_add(turns_bytes) <= SNAPSHOT_TURNS_BUDGET_BYTES;
        if within_budget {
            turns_budget_bytes = turns_budget_bytes.saturating_add(turns_bytes);
        } else {
            omit_session_turns(session);
        }
    }
    let runtime_options = state
        .template
        .settings
        .lock()
        .map(|settings| {
            runtime_config_menu_report(
                &settings.config,
                settings.bash_approval_mode,
                settings.work_instruction_mode,
                settings.include_reasoning_in_context,
            )
            .items
            .into_iter()
            .map(|item| WebRuntimeOption {
                key: item.key.to_string(),
                value: item.value,
                applies_to: "new_sessions",
            })
            .chain(std::iter::once(WebRuntimeOption {
                key: "TIMEM_MAX_ROUNDS".to_string(),
                value: round_budget_value(settings.max_rounds),
                applies_to: "new_sessions",
            }))
            .collect()
        })
        .unwrap_or_default();
    let session_env_defaults = state
        .template
        .settings
        .lock()
        .map(|settings| session_env_values(&settings))
        .unwrap_or_default();
    let workspace_dirs = web_workspace_dirs(&state.template);
    let mem = current_mem_state(state)
        .map(|mem| mem.info())
        .unwrap_or_else(|_| WebMemInfo {
            space: "unknown".to_string(),
            data_dir: String::new(),
            space_dir: String::new(),
            memory_dir: String::new(),
            temporary_retention_days: default_mem_temporary_retention_days(),
            temporary_capacity_bytes: Some(if state.debug.is_some() {
                MEM_CAPACITY_512_MB
            } else {
                MEM_CAPACITY_128_MB
            }),
            conversation_capacity_bytes: Some(MEM_CAPACITY_128_MB),
            mailbox_capacity_bytes: default_mem_mailbox_capacity_bytes(),
            model_tool_result_bytes: default_model_tool_result_bytes(),
            system_cpu_cap_percent: agent_core::resource_caps::DEFAULT_SYSTEM_CPU_CAP_PERCENT,
            system_mem_cap_percent: agent_core::resource_caps::DEFAULT_SYSTEM_MEM_CAP_PERCENT,
            system_cpu_cap_enabled: true,
            system_mem_cap_enabled: true,
            resource_caps: resource_caps_projection(&WebMemSettings::default()),
            context_compress_threshold_percent: default_context_compress_threshold_percent(),
            include_reasoning_in_context: default_include_reasoning_in_context(),
            restore_prompt_context_on_startup: default_restore_prompt_context_on_startup(),
        });
    let role_library = state
        .mem
        .lock()
        .map(|mem| mem.role_library.clone())
        .unwrap_or_default();
    // The same projection as every `session_groups_updated` broadcast, so a
    // reconnecting client never derives a different lead state from the
    // snapshot than the live events carry.
    let session_groups = session_group_summaries(state).unwrap_or_default();
    WebSnapshot {
        choices: choice::snapshot(state),
        server: ServerInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol_version: 1,
            supports_skill_count: true,
            supports_session_system_prompt: true,
            supports_default_skills: true,
            supports_session_create_endpoint: true,
            supports_external_access: true,
            supports_turn_history_page_failure: true,
            port,
            bind_host: web_bind_host(state.public_access).to_string(),
            public_access: state.public_access,
            debug_mode: state.debug.is_some(),
            performance_trace: state.runtime_log.enabled(),
            restoring,
            mem,
            runtime_options,
            session_env_defaults,
            workspace_dirs,
            mcp_servers: current_mem_state(state)
                .map(|mem| mcp_reports(&mem))
                .unwrap_or_default(),
            model_catalog: agent_core::model_catalog::models().to_vec(),
            model_providers: agent_core::model_catalog::PROVIDERS.to_vec(),
            model_endpoints: model_endpoint_reports(state).unwrap_or_default(),
        },
        sessions,
        role_library,
        session_groups,
    }
}

fn validate_web_space_name(space: &str) -> Result<(), String> {
    let trimmed = space.trim();
    if trimmed.is_empty() {
        return Err("mem_space_empty".to_string());
    }
    if trimmed != space || trimmed.len() > 128 {
        return Err("mem_space_invalid".to_string());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("mem_space_invalid".to_string());
    }
    if trimmed.contains("..")
        || Path::new(trimmed).is_absolute()
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err("mem_space_must_be_name_not_path".to_string());
    }
    Ok(())
}

fn web_layout_for_space(data_dir: &Path, space: &str) -> RuntimeDataLayout {
    if Path::new(space).is_absolute() {
        RuntimeDataLayout::from_memory_dir(data_dir, PathBuf::from(space))
    } else {
        RuntimeDataLayout::new(data_dir, space.to_string())
    }
}

fn validate_web_mem_directory(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("mem_path_empty".to_string());
    }
    if !path.is_absolute() {
        return Err("mem_path_must_be_absolute".to_string());
    }
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::CurDir | std::path::Component::ParentDir
        )
    }) {
        return Err("mem_path_invalid".to_string());
    }
    if path.as_os_str().to_string_lossy().len() > 4096 {
        return Err("mem_path_invalid".to_string());
    }
    Ok(path.to_path_buf())
}

fn web_workspace_dirs(template: &WorkerTemplate) -> Vec<String> {
    template
        .workspace_dirs
        .iter()
        .chain(std::iter::once(&template.current_dir))
        .map(|path| path.display().to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn update_runtime_setting(
    state: &AppState,
    key: &str,
    value: &str,
) -> Result<agent_core::RuntimeConfigApplyReport, String> {
    let field = runtime_config_field_from_key(key)?;
    let mut settings = state
        .template
        .settings
        .lock()
        .map_err(|_| "runtime_settings_poisoned")?;
    let RuntimeSettings {
        config,
        bash_approval_mode,
        work_instruction_mode,
        include_reasoning_in_context,
        ..
    } = &mut *settings;
    let effect = apply_runtime_config_value(
        config,
        bash_approval_mode,
        work_instruction_mode,
        include_reasoning_in_context,
        field,
        value,
    )
    .map_err(|error| format!("invalid_runtime_config:{error:?}"))?;
    Ok(agent_core::runtime_config_apply_report(
        config,
        *bash_approval_mode,
        *work_instruction_mode,
        *include_reasoning_in_context,
        field,
        effect,
    ))
}

fn runtime_config_field_from_key(key: &str) -> Result<agent_core::RuntimeConfigField, String> {
    Ok(match key {
        "TIMEM_MODEL" => agent_core::RuntimeConfigField::Model,
        "TIMEM_API_PROTOCOL" => agent_core::RuntimeConfigField::ApiProtocol,
        "TIMEM_RESPONSE_PROTOCOL" => agent_core::RuntimeConfigField::ResponseProtocol,
        "TIMEM_BASE_URL" => agent_core::RuntimeConfigField::BaseUrl,
        "TIMEM_MAX_LLM_INPUT" => agent_core::RuntimeConfigField::MaxInput,
        "TIMEM_MAX_LLM_OUTPUT" => agent_core::RuntimeConfigField::MaxOutput,
        "TIMEM_BASH_APPROVAL" => agent_core::RuntimeConfigField::BashApproval,
        "TIMEM_WORK_INSTRUCTIONS" => agent_core::RuntimeConfigField::WorkInstructions,
        "TIMEM_INCLUDE_REASONING_IN_CONTEXT" => {
            agent_core::RuntimeConfigField::IncludeReasoningInContext
        }
        _ => return Err("unsupported_runtime_config_key".to_string()),
    })
}

impl WorkerTemplate {
    fn from_environment(launch: &WebLaunchOptions) -> Result<Self, String> {
        let mut env = std::env::vars().collect::<HashMap<_, _>>();
        for key in RETIRED_SESSION_ENV_KEYS {
            env.remove(*key);
        }
        let configured_space = launch
            .space
            .as_deref()
            .or_else(|| env.get("TIMEM_SPACE").map(String::as_str));
        let space = resolve_memory_dir(configured_space)?.display().to_string();
        let data_dir = PathBuf::from(&space);
        let reminder_tips_config =
            agent_core::load_reminder_tips_config(&agent_core::default_config_root());
        let memory_dir = PathBuf::from(&space);
        create_memory_dir(&memory_dir)?;
        let session_store = SessionStore::new(&memory_dir);
        if let Ok(sessions) = session_store.list_sessions() {
            if let Some(stored) = sessions.into_iter().find(|session| {
                !session.session_id.trim().is_empty() && Path::new(&session.current_dir).is_dir()
            }) {
                let explicit_overrides = stored.env_overrides.unwrap_or_default();
                let cached_env = sanitize_restored_session_env(
                    if stored.env.is_empty() {
                        explicit_overrides.clone()
                    } else {
                        stored.env
                    },
                    &explicit_overrides,
                );
                env.extend(cached_env);
            }
        }
        let config = model_service_config_for_web_launch(launch, &env)?;
        let response_protocol = launch
            .response_protocol
            .as_deref()
            .or_else(|| env.get("TIMEM_RESPONSE_PROTOCOL").map(String::as_str))
            .map(ResponseProtocolKind::from_name)
            .unwrap_or_default();
        let current_dir = std::env::current_dir().map_err(|error| error.to_string())?;
        let workspace_dirs =
            load_workspace_dirs_from_path(&agent_core::workspace_config_file(&data_dir))
                .into_iter()
                .map(PathBuf::from)
                .collect();
        Ok(Self {
            settings: Arc::new(Mutex::new(RuntimeSettings {
                config: ModelServiceConfig {
                    response_protocol,
                    ..config
                },
                bash_approval_mode: agent_core::bash_approval_mode_from_sources(
                    launch.bash_approval.as_deref(),
                    &env,
                ),
                work_instruction_mode: work_instruction_mode_from_sources(
                    launch.work_instructions.as_deref(),
                    &env,
                ),
                include_reasoning_in_context: launch
                    .include_reasoning_in_context
                    .as_deref()
                    .or_else(|| {
                        env.get("TIMEM_INCLUDE_REASONING_IN_CONTEXT")
                            .map(String::as_str)
                    })
                    .map(|value| {
                        matches!(
                            value.trim().to_ascii_lowercase().as_str(),
                            "on" | "true" | "1" | "enabled"
                        )
                    })
                    .unwrap_or(true),
                max_rounds: env
                    .get("TIMEM_MAX_ROUNDS")
                    .and_then(|value| parse_round_budget(value).ok())
                    .unwrap_or(agent_core::UNLIMITED_ROUND_BUDGET),
            })),
            data_dir,
            initial_space: space,
            env: env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            current_dir,
            workspace_dirs,
            reminder_tips_config,
        })
    }

    fn new_core_at(
        &self,
        mem: &WebMemState,
        current_dir: &Path,
        settings: &RuntimeSettings,
        session_env: BTreeMap<String, String>,
    ) -> Result<AgentCore, String> {
        let memory_dir = mem.layout.memory_dir();
        let audit_file = mem.layout.api_audit_file();
        std::fs::create_dir_all(&memory_dir).map_err(|error| error.to_string())?;
        let mut core = AgentCore::new_with_interface_preferences(
            STATIC_PROMPT,
            settings.config.core_profile(),
            &memory_dir,
            InterfacePreferences::markdown().with_choice_support(true),
        );
        core.change_prompt_cwd(current_dir.display().to_string())?;
        core.set_response_protocol(settings.config.response_protocol);
        core.set_model_tool_result_bytes(mem.settings.model_tool_result_bytes)?;
        core.set_context_compress_threshold_percent(
            mem.settings.context_compress_threshold_percent,
        )?;
        core.configure_runtime_from_host(
            &settings.config,
            settings.bash_approval_mode,
            settings.include_reasoning_in_context,
        );
        core.set_max_rounds(settings.max_rounds);
        core.set_reminder_tips_config(self.reminder_tips_config.clone());
        core.configure_self_tool_runtime(
            session_env,
            SelfToolPaths {
                space_dir: absolute_path(memory_dir.parent().unwrap_or(&memory_dir)),
                memory_dir: absolute_path(&memory_dir),
                memory_file: absolute_path(memory_dir.join("memory.jsonl")),
                scratch_file: absolute_path(memory_dir.join("scratch_notes.jsonl")),
                api_audit_file: absolute_path(&audit_file),
                action_audit_file: absolute_path(audit_file.with_file_name("action_audit.json")),
                config_paths: vec![
                    (
                        "model_endpoints_file".to_string(),
                        absolute_path(model_endpoints_path(&memory_dir))
                            .display()
                            .to_string(),
                    ),
                    (
                        "model_endpoints_readme".to_string(),
                        absolute_path(model_endpoints_readme_path(&memory_dir))
                            .display()
                            .to_string(),
                    ),
                ],
            },
        );
        if let Ok(registry) =
            CapabilityRegistry::builtin_with_overlay_dir(self.data_dir.join("capabilities"))
        {
            core.set_capability_registry(registry);
        }
        Ok(core)
    }

    fn workspace_at(
        &self,
        mem: &WebMemState,
        current_dir: &Path,
        session_env: BTreeMap<String, String>,
    ) -> CoreSessionWorkerWorkspace {
        let mut workspace = CoreSessionWorkerWorkspace::new(
            self.data_dir.clone(),
            mem.layout.api_audit_file(),
            "timem_web",
            "user_local_machine",
        );
        workspace.current_dir = Some(current_dir.to_path_buf());
        workspace.env = session_env;
        workspace.workspace_dirs = self.workspace_dirs.clone();
        workspace
    }

    fn session_settings(
        &self,
        env_overrides: &BTreeMap<String, String>,
    ) -> Result<RuntimeSettings, String> {
        self.session_settings_with_transport_cache(env_overrides, false)
    }

    fn restored_session_settings(
        &self,
        cached_env: &BTreeMap<String, String>,
    ) -> Result<RuntimeSettings, String> {
        self.session_settings_with_transport_cache(cached_env, true)
    }

    fn session_settings_with_transport_cache(
        &self,
        env_overrides: &BTreeMap<String, String>,
        allow_transport_cache: bool,
    ) -> Result<RuntimeSettings, String> {
        let mut settings = self
            .settings
            .lock()
            .map_err(|_| "runtime_settings_poisoned")?
            .clone();
        // A missing binding in legacy persisted sessions means custom, not
        // inheritance from the host's current model configuration.
        if allow_transport_cache && !env_overrides.contains_key("TIMEM_MODEL_CATALOG_ID") {
            settings.config.openai_compatible.catalog_id = None;
        }
        if allow_transport_cache && !env_overrides.contains_key("TIMEM_MODEL_REQUIREMENTS") {
            settings.config.openai_compatible.requirements = Default::default();
        }
        for (key, value) in env_overrides {
            let trusted_transport_key = allow_transport_cache
                && CACHED_MODEL_HTTP_TRANSPORT_ENV_KEYS.contains(&key.as_str());
            if value.trim().is_empty()
                && key != "TIMEM_API_KEY"
                && key != "TIMEM_MODEL_CATALOG_ID"
                && key != "TIMEM_MODEL_REQUIREMENTS"
                && key != "TIMEM_ENABLE_THINKING"
                && key != "TIMEM_REASONING_EFFORT"
                && !(trusted_transport_key && key == "TIMEM_PRIVATE_CA_PEM")
            {
                return Err(format!("empty_session_env_value:{key}"));
            }
            if !SESSION_ENV_KEYS.contains(&key.as_str()) && !trusted_transport_key {
                return Err(format!("unsupported_session_env_key:{key}"));
            }
        }

        if let Some(base_url) = env_overrides.get("TIMEM_BASE_URL") {
            apply_session_runtime_field(
                &mut settings,
                agent_core::RuntimeConfigField::BaseUrl,
                base_url,
            )?;
        }
        for key in [
            "TIMEM_MODEL",
            "TIMEM_API_PROTOCOL",
            "TIMEM_MAX_LLM_INPUT",
            "TIMEM_MAX_LLM_OUTPUT",
            "TIMEM_BASH_APPROVAL",
            "TIMEM_WORK_INSTRUCTIONS",
            "TIMEM_INCLUDE_REASONING_IN_CONTEXT",
        ] {
            if let Some(value) = env_overrides.get(key) {
                apply_session_runtime_field(
                    &mut settings,
                    runtime_config_field_from_key(key)?,
                    value,
                )?;
            }
        }
        if let Some(value) = env_overrides.get("TIMEM_MAX_ROUNDS") {
            settings.max_rounds = parse_round_budget(value)?;
        }
        if let Some(base_url) = env_overrides.get("TIMEM_BASE_URL") {
            apply_session_runtime_field(
                &mut settings,
                agent_core::RuntimeConfigField::BaseUrl,
                base_url,
            )?;
        }
        if let Some(value) = env_overrides.get("TIMEM_TIMEOUT") {
            settings.config.timeout_secs = value
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| "invalid_session_timeout".to_string())?;
        }
        if let Some(value) = env_overrides.get("TIMEM_RESPONSE_PROTOCOL") {
            settings.config.response_protocol = match value.trim().to_ascii_lowercase().as_str() {
                "json" => ResponseProtocolKind::Json,
                "xml" => ResponseProtocolKind::Xml,
                _ => return Err("invalid_session_response_protocol".to_string()),
            };
        }
        if let Some(value) = env_overrides.get("TIMEM_API_KEY") {
            if value.is_empty() {
                settings.config.api_key.clear();
            } else {
                validate_api_key(value).map_err(|_| "invalid_session_api_key".to_string())?;
                settings.config.api_key = value.clone();
            }
        }
        if let Some(value) = env_overrides.get("TIMEM_HTTP_HEADERS") {
            let headers = serde_json::from_str::<BTreeMap<String, String>>(value)
                .map_err(|_| "invalid_session_http_headers".to_string())?;
            agent_core::validate_model_http_headers(&headers)
                .map_err(|_| "invalid_session_http_headers".to_string())?;
            settings.config.http_headers = headers;
        }
        if let Some(value) = env_overrides.get("TIMEM_REQUEST_FIELDS") {
            let fields = serde_json::from_str::<BTreeMap<String, Value>>(value)
                .map_err(|_| "invalid_session_request_fields".to_string())?;
            agent_core::validate_model_request_fields(&fields)
                .map_err(|_| "invalid_session_request_fields".to_string())?;
            settings.config.request_fields = fields;
        }
        if let Some(value) = env_overrides.get("TIMEM_TOOL_CALL_MODE") {
            settings.config.interaction.tool_call_mode = agent_core::parse_tool_call_mode(value)?;
        }
        if let Some(value) = env_overrides.get("TIMEM_PARALLEL_TOOL_CALLS") {
            settings.config.interaction.parallel_tool_calls =
                agent_core::parse_parallel_tool_calls(value)?;
        }
        if allow_transport_cache {
            if let Some(value) = env_overrides.get("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS") {
                settings.config.http_transport.allow_cross_origin_redirects =
                    parse_cached_bool("TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS", value)?;
            }
            if let Some(value) = env_overrides.get("TIMEM_PRIVATE_CA_PEM") {
                settings.config.http_transport.private_ca_pem = if value.trim().is_empty() {
                    None
                } else {
                    agent_core::validate_model_private_ca_pem(value)
                        .map_err(|error| format!("invalid_cached_model_private_ca:{error}"))?;
                    Some(value.clone())
                };
            }
        }
        for key in [
            "TIMEM_MODEL_CATALOG_ID",
            "TIMEM_MODEL_REQUIREMENTS",
            "TIMEM_ENABLE_THINKING",
            "TIMEM_REASONING_EFFORT",
            "TIMEM_STREAM",
            "TIMEM_OPENAI_CACHE_MODE",
        ] {
            if let Some(value) = env_overrides.get(key) {
                agent_core::apply_openai_compatible_env_value(
                    &mut settings.config.openai_compatible,
                    key,
                    value,
                )?;
            }
        }
        Ok(settings)
    }

    fn session_env(
        &self,
        settings: &RuntimeSettings,
        env_overrides: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let mut env = self.env.clone();
        env.extend(env_overrides.clone());
        env.insert("TIMEM_MODEL".to_string(), settings.config.model.clone());
        env.insert(
            "TIMEM_API_PROTOCOL".to_string(),
            settings.config.api_protocol.label().to_string(),
        );
        env.insert(
            "TIMEM_RESPONSE_PROTOCOL".to_string(),
            settings.config.response_protocol.name().to_string(),
        );
        env.insert(
            "TIMEM_BASE_URL".to_string(),
            settings.config.base_url.clone(),
        );
        env.insert(
            "TIMEM_TIMEOUT".to_string(),
            settings.config.timeout_secs.to_string(),
        );
        env.insert(
            "TIMEM_MAX_LLM_INPUT".to_string(),
            settings.config.max_llm_input_tokens.to_string(),
        );
        env.insert(
            "TIMEM_MAX_LLM_OUTPUT".to_string(),
            settings.config.max_llm_output_tokens.to_string(),
        );
        env.insert(
            "TIMEM_MAX_ROUNDS".to_string(),
            round_budget_value(settings.max_rounds),
        );
        env.insert("TIMEM_API_KEY".to_string(), settings.config.api_key.clone());
        env.insert(
            "TIMEM_TOOL_CALL_MODE".to_string(),
            settings
                .config
                .interaction
                .tool_call_mode
                .label()
                .to_string(),
        );
        env.insert(
            "TIMEM_PARALLEL_TOOL_CALLS".to_string(),
            settings
                .config
                .interaction
                .parallel_tool_calls
                .label()
                .to_string(),
        );
        env.insert(
            "TIMEM_ENABLE_THINKING".to_string(),
            settings
                .config
                .openai_compatible
                .enable_thinking
                .map(|v| v.to_string())
                .unwrap_or_default(),
        );
        env.insert(
            "TIMEM_MODEL_CATALOG_ID".to_string(),
            settings
                .config
                .openai_compatible
                .catalog_id
                .clone()
                .unwrap_or_default(),
        );
        env.insert(
            "TIMEM_MODEL_REQUIREMENTS".to_string(),
            serde_json::to_string(&settings.config.openai_compatible.requirements)
                .expect("requirements serialize"),
        );
        env.insert(
            "TIMEM_REASONING_EFFORT".to_string(),
            settings
                .config
                .openai_compatible
                .reasoning_effort
                .clone()
                .unwrap_or_default(),
        );
        env.insert(
            "TIMEM_STREAM".to_string(),
            settings.config.openai_compatible.stream.to_string(),
        );
        env.insert(
            "TIMEM_OPENAI_CACHE_MODE".to_string(),
            settings
                .config
                .openai_compatible
                .cache_mode
                .label()
                .to_string(),
        );
        env
    }

    fn resolve_workspace(&self, requested: Option<&str>) -> Result<PathBuf, String> {
        let selected = match requested {
            Some(path) => {
                let path = Path::new(path);
                if !path.is_absolute() {
                    return Err("workspace_must_be_absolute".to_string());
                }
                std::fs::canonicalize(path).map_err(|_| "workspace_not_found".to_string())?
            }
            None => std::fs::canonicalize(&self.current_dir)
                .map_err(|_| "workspace_not_found".to_string())?,
        };
        if !selected.is_dir() {
            return Err("workspace_not_directory".to_string());
        }
        Ok(selected)
    }
}

fn model_service_config_for_web_launch(
    launch: &WebLaunchOptions,
    env: &HashMap<String, String>,
) -> Result<ModelServiceConfig, String> {
    model_service_config_from_sources_allow_missing_api_key(&launch.model_service_source(), env)
}

const CACHED_MODEL_HTTP_TRANSPORT_ENV_KEYS: &[&str] =
    &["TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS", "TIMEM_PRIVATE_CA_PEM"];

const SESSION_ENV_KEYS: &[&str] = &[
    "TIMEM_MODEL",
    "TIMEM_API_PROTOCOL",
    "TIMEM_RESPONSE_PROTOCOL",
    "TIMEM_BASE_URL",
    "TIMEM_API_KEY",
    "TIMEM_HTTP_HEADERS",
    "TIMEM_REQUEST_FIELDS",
    "TIMEM_TIMEOUT",
    "TIMEM_MAX_LLM_INPUT",
    "TIMEM_MAX_LLM_OUTPUT",
    "TIMEM_MAX_ROUNDS",
    "TIMEM_BASH_APPROVAL",
    "TIMEM_WORK_INSTRUCTIONS",
    "TIMEM_INCLUDE_REASONING_IN_CONTEXT",
    "TIMEM_MODEL_CATALOG_ID",
    "TIMEM_MODEL_REQUIREMENTS",
    "TIMEM_ENABLE_THINKING",
    "TIMEM_REASONING_EFFORT",
    "TIMEM_STREAM",
    "TIMEM_OPENAI_CACHE_MODE",
    "TIMEM_TOOL_CALL_MODE",
    "TIMEM_PARALLEL_TOOL_CALLS",
];

fn parse_cached_bool(key: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("invalid_cached_session_env:{key}")),
    }
}

fn parse_round_budget(value: &str) -> Result<u32, String> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("unlimited") {
        return Ok(agent_core::UNLIMITED_ROUND_BUDGET);
    }
    value
        .parse::<u32>()
        .ok()
        .filter(|rounds| (1..=10_000).contains(rounds))
        .ok_or_else(|| "invalid_session_max_rounds".to_string())
}

fn round_budget_value(max_rounds: u32) -> String {
    if max_rounds == agent_core::UNLIMITED_ROUND_BUDGET {
        "unlimited".to_string()
    } else {
        max_rounds.to_string()
    }
}

const RETIRED_SESSION_ENV_KEYS: &[&str] = &["TIMEM_GATEWAY_PROVIDER"];
// Cached effective values, not per-Session choices: the template supplies the
// current host default on restore. `TIMEM_INCLUDE_REASONING_IN_CONTEXT` mirrors
// the system switch, which promises that restored Sessions inherit its current
// state rather than the value cached when the Session last saved.
const DERIVED_INTERACTION_ENV_KEYS: &[&str] = &[
    "TIMEM_TOOL_CALL_MODE",
    "TIMEM_PARALLEL_TOOL_CALLS",
    "TIMEM_INCLUDE_REASONING_IN_CONTEXT",
];
// Newer hosts may persist these as effective runtime cache fields. They are not
// user-editable Session environment overrides, and older hosts cannot apply
// their transport semantics. Ignore them only when they came from the cached
// effective environment so a downgrade does not make the whole Session vanish.
const FORWARD_COMPATIBLE_SESSION_CACHE_KEYS: &[&str] =
    &["TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS", "TIMEM_PRIVATE_CA_PEM"];

fn forward_compatible_session_cache(
    env: &BTreeMap<String, String>,
    explicit_overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    FORWARD_COMPATIBLE_SESSION_CACHE_KEYS
        .iter()
        .filter(|key| !explicit_overrides.contains_key(**key))
        .filter_map(|key| {
            env.get(*key)
                .map(|value| ((*key).to_string(), value.clone()))
        })
        .collect()
}

fn sanitize_restored_session_env(
    mut env: BTreeMap<String, String>,
    explicit_overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    for key in RETIRED_SESSION_ENV_KEYS {
        env.remove(*key);
    }
    // These values were briefly persisted from an accidental Web-only inline
    // default. Treat effective cached values as derived configuration and keep
    // only explicit per-Session overrides. The template supplies the current
    // host default (`auto` for a normal Web launch).
    for key in DERIVED_INTERACTION_ENV_KEYS {
        if !explicit_overrides.contains_key(*key) {
            env.remove(*key);
        }
    }
    for key in FORWARD_COMPATIBLE_SESSION_CACHE_KEYS {
        if !explicit_overrides.contains_key(*key) {
            env.remove(*key);
        }
    }
    env
}

fn apply_session_runtime_field(
    settings: &mut RuntimeSettings,
    field: agent_core::RuntimeConfigField,
    value: &str,
) -> Result<(), String> {
    apply_runtime_config_value(
        &mut settings.config,
        &mut settings.bash_approval_mode,
        &mut settings.work_instruction_mode,
        &mut settings.include_reasoning_in_context,
        field,
        value,
    )
    .map(|_| ())
    .map_err(|error| format!("invalid_session_env:{error:?}"))
}

impl WebSessionRuntimeProfile {
    fn from_runtime(runtime: &WebSessionRuntime) -> Self {
        let mut profile = Self::from_settings(&runtime.settings);
        profile.model_endpoint_id = runtime.model_endpoint_id.clone();
        profile.active_model_endpoint_id = runtime.active_model_endpoint_id.clone();
        profile.model_endpoint_ids = runtime.model_endpoint_ids.clone();
        profile.endpoint_reasoning_efforts = runtime.endpoint_reasoning_efforts.clone();
        profile.endpoint_reasoning_auto_adjust = runtime.endpoint_reasoning_auto_adjust.clone();
        profile.endpoint_max_input_tokens = runtime.endpoint_max_input_tokens.clone();
        profile.include_reasoning_in_context_overridden = runtime
            .env_overrides
            .contains_key("TIMEM_INCLUDE_REASONING_IN_CONTEXT");
        profile
    }

    fn from_settings(settings: &RuntimeSettings) -> Self {
        Self {
            reasoning_selection_revision: settings.config.interaction.reasoning_selection_revision,
            model_endpoint_id: None,
            active_model_endpoint_id: None,
            model_endpoint_ids: Vec::new(),
            endpoint_reasoning_efforts: BTreeMap::new(),
            endpoint_reasoning_auto_adjust: BTreeMap::new(),
            endpoint_max_input_tokens: BTreeMap::new(),
            reasoning_effort: settings.config.openai_compatible.reasoning_effort.clone(),
            model: settings.config.model.clone(),
            api_protocol: settings.config.api_protocol.label().to_string(),
            response_protocol: settings.config.response_protocol.name().to_string(),
            base_url: settings.config.base_url.clone(),
            timeout_secs: settings.config.timeout_secs,
            max_llm_input_tokens: settings.config.max_llm_input_tokens,
            max_llm_output_tokens: settings.config.max_llm_output_tokens,
            stream: settings.config.openai_compatible.stream,
            max_rounds: round_budget_value(settings.max_rounds),
            bash_approval: agent_core::bash_approval_mode_label(settings.bash_approval_mode)
                .to_string(),
            work_instructions: agent_core::work_instruction_mode_label(
                settings.work_instruction_mode,
            )
            .to_string(),
            include_reasoning_in_context: settings.include_reasoning_in_context,
            include_reasoning_in_context_overridden: false,
            api_key_configured: !settings.config.api_key.is_empty(),
        }
    }
}

fn session_env_values(settings: &RuntimeSettings) -> BTreeMap<String, String> {
    let mut env = BTreeMap::from([
        ("TIMEM_MODEL".to_string(), settings.config.model.clone()),
        (
            "TIMEM_API_PROTOCOL".to_string(),
            settings.config.api_protocol.label().to_string(),
        ),
        (
            "TIMEM_RESPONSE_PROTOCOL".to_string(),
            settings.config.response_protocol.name().to_string(),
        ),
        (
            "TIMEM_BASE_URL".to_string(),
            settings.config.base_url.clone(),
        ),
        (
            "TIMEM_TIMEOUT".to_string(),
            settings.config.timeout_secs.to_string(),
        ),
        (
            "TIMEM_MAX_LLM_INPUT".to_string(),
            settings.config.max_llm_input_tokens.to_string(),
        ),
        (
            "TIMEM_MAX_LLM_OUTPUT".to_string(),
            settings.config.max_llm_output_tokens.to_string(),
        ),
        (
            "TIMEM_MAX_ROUNDS".to_string(),
            round_budget_value(settings.max_rounds),
        ),
        (
            "TIMEM_BASH_APPROVAL".to_string(),
            agent_core::bash_approval_mode_label(settings.bash_approval_mode).to_string(),
        ),
        (
            "TIMEM_WORK_INSTRUCTIONS".to_string(),
            agent_core::work_instruction_mode_label(settings.work_instruction_mode).to_string(),
        ),
        (
            "TIMEM_INCLUDE_REASONING_IN_CONTEXT".to_string(),
            if settings.include_reasoning_in_context {
                "on".to_string()
            } else {
                "off".to_string()
            },
        ),
        (
            "TIMEM_TOOL_CALL_MODE".to_string(),
            settings
                .config
                .interaction
                .tool_call_mode
                .label()
                .to_string(),
        ),
        (
            "TIMEM_PARALLEL_TOOL_CALLS".to_string(),
            settings
                .config
                .interaction
                .parallel_tool_calls
                .label()
                .to_string(),
        ),
    ]);
    env.insert(
        "TIMEM_ENABLE_THINKING".to_string(),
        settings
            .config
            .openai_compatible
            .enable_thinking
            .map(|v| v.to_string())
            .unwrap_or_default(),
    );
    env.insert(
        "TIMEM_MODEL_CATALOG_ID".to_string(),
        settings
            .config
            .openai_compatible
            .catalog_id
            .clone()
            .unwrap_or_default(),
    );
    env.insert(
        "TIMEM_MODEL_REQUIREMENTS".to_string(),
        serde_json::to_string(&settings.config.openai_compatible.requirements)
            .expect("requirements serialize"),
    );
    env.insert(
        "TIMEM_REASONING_EFFORT".to_string(),
        settings
            .config
            .openai_compatible
            .reasoning_effort
            .clone()
            .unwrap_or_default(),
    );
    env.insert(
        "TIMEM_STREAM".to_string(),
        settings.config.openai_compatible.stream.to_string(),
    );
    env.insert(
        "TIMEM_OPENAI_CACHE_MODE".to_string(),
        settings
            .config
            .openai_compatible
            .cache_mode
            .label()
            .to_string(),
    );
    env
}

fn session_cached_env_values(settings: &RuntimeSettings) -> BTreeMap<String, String> {
    let mut env = session_env_values(settings);
    env.insert("TIMEM_API_KEY".to_string(), settings.config.api_key.clone());
    env.insert(
        "TIMEM_HTTP_HEADERS".to_string(),
        serde_json::to_string(&settings.config.http_headers).unwrap_or_else(|_| "{}".to_string()),
    );
    env.insert(
        "TIMEM_REQUEST_FIELDS".to_string(),
        serde_json::to_string(&settings.config.request_fields).unwrap_or_else(|_| "{}".to_string()),
    );
    env.insert(
        "TIMEM_ALLOW_CROSS_ORIGIN_REDIRECTS".to_string(),
        settings
            .config
            .http_transport
            .allow_cross_origin_redirects
            .to_string(),
    );
    env.insert(
        "TIMEM_PRIVATE_CA_PEM".to_string(),
        settings
            .config
            .http_transport
            .private_ca_pem
            .clone()
            .unwrap_or_default(),
    );
    env
}

fn session_cached_env_values_with_forward_compatible_cache(
    runtime: &WebSessionRuntime,
) -> BTreeMap<String, String> {
    let mut env = session_cached_env_values(&runtime.settings);
    env.extend(runtime.forward_compatible_cache.clone());
    env
}

#[derive(Debug)]
struct WebLaunchOptions {
    port: Option<u16>,
    public_access: bool,
    public_host: Option<String>,
    space: Option<String>,
    api_protocol: Option<String>,
    response_protocol: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    timeout_secs: Option<u64>,
    max_llm_input_tokens: Option<u32>,
    max_llm_output_tokens: Option<u32>,
    bash_approval: Option<String>,
    work_instructions: Option<String>,
    include_reasoning_in_context: Option<String>,
    debug: bool,
    open_browser: bool,
    agent_api: bool,
}

impl Default for WebLaunchOptions {
    fn default() -> Self {
        Self {
            port: None,
            public_access: false,
            public_host: None,
            space: None,
            api_protocol: None,
            response_protocol: None,
            api_key: None,
            model: None,
            base_url: None,
            timeout_secs: None,
            max_llm_input_tokens: None,
            max_llm_output_tokens: None,
            bash_approval: None,
            work_instructions: None,
            include_reasoning_in_context: None,
            debug: false,
            open_browser: true,
            agent_api: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebPreflight {
    Help,
    Version,
    Run,
}

pub(crate) fn preflight_web_args(args: &[String]) -> Result<WebPreflight, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(WebPreflight::Help);
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        return Ok(WebPreflight::Version);
    }
    WebLaunchOptions::parse_syntax(args)?;
    Ok(WebPreflight::Run)
}

impl WebLaunchOptions {
    fn parse(args: &[String]) -> Result<Self, String> {
        let options = Self::parse_syntax(args)?;
        options.validate()?;
        Ok(options)
    }

    fn parse_syntax(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut index = 0;
        while index < args.len() {
            let key = &args[index];
            let value = args.get(index + 1).cloned();
            let mut string = |slot: &mut Option<String>| -> Result<(), String> {
                *slot = Some(
                    value
                        .clone()
                        .ok_or_else(|| format!("missing_value:{key}"))?,
                );
                index += 2;
                Ok(())
            };
            match key.as_str() {
                "--port" => {
                    options.port = Some(
                        value
                            .ok_or_else(|| "missing_value:--port".to_string())?
                            .parse()
                            .map_err(|_| "invalid_port".to_string())?,
                    );
                    index += 2;
                }
                "--public" => {
                    options.public_access = true;
                    index += 1;
                }
                "--public-host" => string(&mut options.public_host)?,
                "--agent-api" => {
                    options.agent_api = true;
                    index += 1;
                }
                "--space" => string(&mut options.space)?,
                argument if argument.starts_with("--space=") => {
                    options.space = Some(argument["--space=".len()..].to_string());
                    index += 1;
                }
                "--api-protocol" => string(&mut options.api_protocol)?,
                "--response-protocol" => string(&mut options.response_protocol)?,
                "--api-key" => string(&mut options.api_key)?,
                "--model" => string(&mut options.model)?,
                "--base-url" => string(&mut options.base_url)?,
                "--bash-approval" => string(&mut options.bash_approval)?,
                "--work-instructions" => string(&mut options.work_instructions)?,
                "--include-reasoning-in-context" => {
                    string(&mut options.include_reasoning_in_context)?
                }
                "--debug" => {
                    options.debug = true;
                    index += 1;
                }
                "--no-open" => {
                    options.open_browser = false;
                    index += 1;
                }
                argument if argument == "--data-dir" || argument.starts_with("--data-dir=") => {
                    return Err(
                        "unsupported_option:--data-dir; MEM is the complete workspace".to_string(),
                    );
                }
                "--timeout" => {
                    options.timeout_secs = Some(
                        value
                            .ok_or_else(|| "missing_value:--timeout".to_string())?
                            .parse()
                            .map_err(|_| "invalid_timeout".to_string())?,
                    );
                    index += 2;
                }
                "--max-llm-input" => {
                    options.max_llm_input_tokens = Some(
                        value
                            .as_deref()
                            .ok_or_else(|| "missing_value:--max-llm-input".to_string())
                            .and_then(|value| {
                                agent_core::parse_token_count(value)
                                    .ok_or_else(|| "invalid_max_llm_input".to_string())
                            })?,
                    );
                    index += 2;
                }
                "--max-llm-output" => {
                    options.max_llm_output_tokens = Some(
                        value
                            .as_deref()
                            .ok_or_else(|| "missing_value:--max-llm-output".to_string())
                            .and_then(|value| {
                                agent_core::parse_token_count(value)
                                    .ok_or_else(|| "invalid_max_llm_output".to_string())
                            })?,
                    );
                    index += 2;
                }
                unknown if unknown.starts_with('-') => {
                    return Err(format!("unknown_option:{unknown}"))
                }
                _ => index += 1,
            }
        }
        Ok(options)
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(port) = self.port {
            if !(PORT_START..=PORT_END).contains(&port) {
                return Err(format!(
                    "port_out_of_range:{port}; expected {PORT_START}..={PORT_END}"
                ));
            }
        }
        Ok(())
    }

    fn model_service_source(&self) -> ModelServiceConfigSource {
        ModelServiceConfigSource {
            tool_call_mode: None,
            parallel_tool_calls: None,
            api_protocol: self.api_protocol.clone(),
            api_key: self.api_key.clone(),
            http_headers: None,
            request_fields: None,
            allow_cross_origin_redirects: None,
            private_ca_pem: None,
            model: self.model.clone(),
            base_url: self.base_url.clone(),
            timeout_secs: self.timeout_secs,
            max_llm_output_tokens: self.max_llm_output_tokens,
            max_llm_input_tokens: self.max_llm_input_tokens,
            enable_thinking: None,
            reasoning_effort: None,
            stream: None,
            openai_cache_mode: None,
            local_api_key: agent_core::LocalLLMKeyFile::load(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../key"),
            )
            .ok()
            .map(|key| key.api_key),
        }
    }
}

fn uses_system_default_mem(memory_dir: &str) -> bool {
    default_memory_dir().is_ok_and(|default| Path::new(memory_dir) == default)
}

/// 每个 MEM 自己的首选端口。浏览器按 `scheme://host:port` 隔离 localStorage 与
/// cookie，自动端口每次漂移会让折叠、外观、草稿等界面偏好在重启后像是被重置；
/// 因此非默认 MEM 也用由空间路径决定的稳定端口（被占用时仍回落到扫描顺序）。
fn per_mem_preferred_port(memory_dir: &str) -> u16 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in memory_dir.trim_end_matches('/').as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let span = u64::from(PORT_END - PORT_START + 1);
    PORT_START + (hash % span) as u16
}

fn preferred_web_port(memory_dir: &str) -> u16 {
    if uses_system_default_mem(memory_dir) {
        DEFAULT_MEM_PREFERRED_PORT
    } else {
        per_mem_preferred_port(memory_dir)
    }
}

fn automatic_web_port_candidates(preferred_port: u16, offset: u16) -> Vec<u16> {
    let port_count = PORT_END - PORT_START + 1;
    let mut ports = Vec::with_capacity(usize::from(port_count));
    ports.push(preferred_port);
    ports.extend(
        (0..port_count)
            .map(|index| PORT_START + ((offset + index) % port_count))
            .filter(|port| *port != preferred_port),
    );
    ports
}

async fn bind_web_listener(
    requested_port: Option<u16>,
    public_access: bool,
    preferred_port: u16,
) -> Result<TcpListener, String> {
    let explicitly_requested = requested_port.is_some();
    let ports = match requested_port {
        Some(port) => vec![port],
        None => {
            let port_count = PORT_END - PORT_START + 1;
            let offset = (now_ms() % u128::from(port_count)) as u16;
            automatic_web_port_candidates(preferred_port, offset)
        }
    };
    let bind_ip = if public_access {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    for port in ports {
        let address = SocketAddr::new(IpAddr::V4(bind_ip), port);
        if let Ok(listener) = TcpListener::bind(address).await {
            return Ok(listener);
        }
    }
    if explicitly_requested {
        Err("requested_port_unavailable".to_string())
    } else {
        Err(format!(
            "no_available_port_in_range:{PORT_START}..={PORT_END}"
        ))
    }
}

fn web_bind_host(public_access: bool) -> &'static str {
    if public_access {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    }
}

fn absolute_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn now_ms_i64() -> i64 {
    now_ms() as i64
}

fn unique_web_id(prefix: &str) -> String {
    let sequence = NEXT_WEB_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{}", now_ms(), sequence)
}

const ACCESS_TOKEN_BYTES: usize = 8;

fn generate_token() -> Result<String, String> {
    let mut bytes = [0_u8; ACCESS_TOKEN_BYTES];
    agent_core::os::fill_secure_random(&mut bytes)
        .map_err(|error| format!("secure_access_token_generation_failed:{error}"))?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{byte:02x}");
    }
    Ok(token)
}

fn nonempty_text(text: String, label: &str) -> Result<String, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        Err(format!("empty_{label}"))
    } else {
        Ok(text)
    }
}

const ANSI_BOLD_BRIGHT_CYAN: &str = "\x1b[1;96m";
const ANSI_RESET: &str = "\x1b[0m";

fn stdout_supports_color() -> bool {
    std::io::stdout().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("TERM").as_deref() != Some(std::ffi::OsStr::new("dumb"))
}

fn highlighted_browser_url(browser_url: &str, use_color: bool) -> String {
    if use_color {
        format!("{ANSI_BOLD_BRIGHT_CYAN}{browser_url}{ANSI_RESET}")
    } else {
        browser_url.to_string()
    }
}

pub(crate) fn print_version() {
    println!("Timem Web {}", env!("CARGO_PKG_VERSION"));
}

fn print_help() {
    println!("Timem Web\n\nUsage: timem [options]\n       timem diagram --help       built-in diagram Skill CLI\n       timem feishu --help        bundled Feishu gateway\n\nOptions:\n  --port <n>                   web port in {PORT_START}..={PORT_END}; default MEM prefers {DEFAULT_MEM_PREFERRED_PORT}\n  --public                     bind to 0.0.0.0; remote access requires the token, loopback access needs none\n  --public-host <host>         advertised browser host; env TIMEM_PUBLIC_HOST; auto-detected when omitted\n  --no-open                    do not open the browser automatically\n  --agent-api                  expose /api/agent/v1 for external Agents (same access rules as the WebUI)\n  --space <absolute-path>      MEM directory; default under the user home\n  --api-protocol <protocol>    model API wire protocol\n  --response-protocol <name>   model response protocol\n  --model <name>               model\n  --api-key <key>              API key (environment is safer)\n  --base-url <url>             model API base URL\n  --timeout <seconds>          model inactivity base; grows with input, cap 300s\n  --max-llm-input <n>          input context limit\n  --max-llm-output <n>         output limit\n  --bash-approval <mode>       ask|approve\n  --work-instructions <mode>   silent|ask|off\n  --include-reasoning-in-context <mode>  replay model reasoning into the context: on|off (default on)\n  --debug                      keep up to 512 MiB of audit data for debugging\n  -V, --version                print version and exit\n  -h, --help                   print this help and exit\n");
}

fn public_access_url(configured_host: Option<&str>, port: u16, token: &str) -> Option<String> {
    let configured_host = match configured_host {
        Some(host) => {
            let host = host.trim();
            validate_public_host(host)?;
            Some(host.to_string())
        }
        None => std::env::var("TIMEM_PUBLIC_HOST")
            .ok()
            .map(|host| host.trim().to_string())
            .filter(|host| !host.is_empty()),
    };
    let host = configured_host.or_else(detect_advertised_host)?;
    validate_public_host(&host)?;
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    Some(format!("http://{host}:{port}/?token={token}"))
}

fn validate_public_host(host: &str) -> Option<()> {
    let host = host.trim();
    if host.is_empty() || host.len() > 253 {
        return None;
    }
    if host.chars().any(|ch| {
        ch.is_ascii_control()
            || ch.is_ascii_whitespace()
            || matches!(ch, '/' | '\\' | '?' | '#' | '@')
    }) {
        return None;
    }
    Some(())
}

fn detect_advertised_host() -> Option<String> {
    // UDP connect selects the local route without sending application data.
    // This avoids shelling out to platform-specific interface tools.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    if ip.is_unspecified() || ip.is_loopback() {
        None
    } else {
        Some(ip.to_string())
    }
}

#[cfg(test)]
#[path = "../tests/unit/web_host_tests.rs"]
mod tests;
