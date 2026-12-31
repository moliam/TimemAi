export type ChatMessage = {
  /** UI timestamp fallback, not Host activity. */
  local_timestamp?: true;
  id: string;
  role: "user" | "assistant" | "system";
  text: string;
  created_at_ms: number;
  kind?: string;
  completion?: TurnCompletion;
};

let clientIdSequence = 0;

export function clientId(prefix = "client") {
  const randomUuid = globalThis.crypto?.randomUUID;
  if (typeof randomUuid === "function") {
    return `${prefix}-${randomUuid.call(globalThis.crypto)}`;
  }

  const random = new Uint32Array(2);
  if (globalThis.crypto?.getRandomValues) {
    globalThis.crypto.getRandomValues(random);
  } else {
    random[0] = Math.floor(Math.random() * 0x1_0000_0000);
    random[1] = Math.floor(Math.random() * 0x1_0000_0000);
  }
  clientIdSequence = (clientIdSequence + 1) >>> 0;
  return `${prefix}-${Date.now().toString(36)}-${random[0].toString(36)}${random[1].toString(36)}-${clientIdSequence.toString(36)}`;
}

/** User-facing part of the context window (Host-folded; internal slot ids never cross the wire). */
export type ContextPart =
  | "system_prompt"
  /** Prompt-side catalog text plus, in native mode, the wire `tools` array. */
  | "tool_descriptions"
  /** Instruction files (AGENTS.md / CLAUDE.md) and the Session work file. */
  | "work_guidance"
  | "user_prompt"
  | "team"
  /** Host-resident scaffolding: reply guidance, compaction restatement, scopes, restart. */
  | "runtime"
  | "skill_descriptions"
  | "mcp"
  | "thinking"
  | "interaction";

export type ContextPartTokens = {
  part: ContextPart;
  /** Estimated tokens of this part inside the request's exact prompt. */
  tokens: number;
  /** Share of the exact prompt in thousandths (0..=1000), rounded per part. */
  permille: number;
};

/** Display-only split of one request's exact `prompt_tokens`; the parts always sum to it. */
export type ContextComposition = {
  prompt_tokens: number;
  parts: ContextPartTokens[];
};

export type UsageStats = {
  llm_calls?: number;
  repair_calls?: number;
  tool_calls?: number;
  mem_reads?: number;
  mem_writes?: number;
  prompt_tokens?: number;
  completion_tokens?: number;
  reasoning_tokens?: number;
  total_tokens?: number;
  cached_tokens?: number;
  cache_created_tokens?: number;
  shrunk_tokens?: number;
};

export type TurnCompletion = {
  stats?: UsageStats;
  latest_usage?: UsageStats | null;
  elapsed_ms?: number;
  /** Host wall-clock moment the Turn finished (the same `now` the Host
   * persisted with the Turn's stats record). Absent on records written before
   * it existed; the client never substitutes a local time. */
  finished_at_ms?: number | null;
  repair_issue?: string | null;
  stop_reason?: string | null;
  toolgen_retrospect?: string | null;
};

export type ToolSummary = {
  tool_id: string;
  name: string;
  tool_type: string;
  language: string;
  synopsis: string;
  entrypoint: string;
  path: string;
  updated_at_ms: number;
  status: "ready" | string;
};

export type ToolDetail = {
  summary: ToolSummary;
  readme: string;
  files: Array<{ path: string; bytes: number }>;
};

export type WorkerRole = { id: string; name: string; description: string };
export type WorkerRoleGroup = { id: string; name: string; role_ids: string[] };
export type WorkerRoleLibrary = {
  roles: WorkerRole[];
  groups: WorkerRoleGroup[];
};
/** The Host's team roles. The display name is the Host's (`<role>-<index>`
 * in the product's wording); the client renders it and never offers to
 * change it, the role or the team. */
export type ProjectedRole = TeamRole | `custom:${string}`;
export type CustomRole = { id: string; name: string; duty: string };
export type CreateRole = Omit<CustomRole, "id"> & { count: number; guidance?: string };
export type TeamRole = "admin" | "aesthetic" | "worker" | "quality";

/** A team's member as the Host projects it. `role` and `index` are absent
 * on a team from before roles until the user confirms them. An archived
 * member keeps its row and its history but takes no input. */
export type SessionGroupMember = {
  session_id: string;
  display_name: string;
  role?: ProjectedRole;
  /** The Host's label for `role` at projection time. For a team-defined
   * role it is the current name, or the name the role had when it was
   * removed (archived rows keep it); the client renders this first and only
   * falls back to `roles[]`. */
  role_name?: string;
  index?: number;
  archived: boolean;
};

/** Why the Host admits no input for a Session. The client only renders it:
 * it never decides that a Session is blocked from its own view. */
export type InputBlockedReason = "team_migration_required" | "archived";

/** A team as listed to clients: identity, roster and the storage version.
 * The team prompt is read and written only through the
 * `session_group_system_prompt_*` commands, so list broadcasts, snapshots
 * and replays never carry it.
 *
 * `version` is what the Host loaded: `2` is a team with roles; `1` is a
 * team from before roles, `migration_required` until the user confirms
 * every member's role in one step (`session_group_roles_confirm`). Nothing
 * in such a team works or may be edited meanwhile, and the client must ask,
 * team by team in the Host's order, with no "later". Its `members` carry the
 * original names and no role; `lead_session_id` of such a team is only the
 * preselection for the admin. A Host that projects `version` keeps the lead
 * fields of older Hosts at their empty value. */
export type SessionGroup = {
  id: string;
  name: string;
  has_system_prompt?: boolean;
  version?: 1 | 2 | 3;
  roles?: CustomRole[];
  migration_required?: boolean;
  members?: SessionGroupMember[];
  legacy?: boolean;
  lead_session_id?: string;
  needs_lead?: boolean;
  lead_unled_legacy?: boolean;
};

export type TurnToken = {
  session_id: string;
  /** Core lifecycle turn id (`turn_...`), NOT comparable to WebTurn.turn_id
   * (`web_turn_...`). The host keeps the mapping internally only; never match
   * this field against WebTurn.turn_id in the client. */
  turn_id: string;
  epoch: number;
};

export type TurnActivity =
  | { kind: "running" }
  | { kind: "waiting_model"; round: number; rate_limited?: true }
  | { kind: "waiting_user" }
  | { kind: "running_tools" };

export type TurnProjectionOutcome =
  | { kind: "completed" }
  | { kind: "cancelled" }
  | { kind: "failed"; code: string }
  | { kind: "interrupted"; code: string };

export type TurnProjection =
  | {
      state: "active";
      token: TurnToken;
      stop_requested: boolean;
      input_admission: "open" | "closed";
      activity: TurnActivity;
      reasoning?: {
        endpoint_id: string;
        effort: string;
        selection_revision: number;
        /** Only Core can attribute the effective request level to a model adjustment. */
        model_adjusted?: boolean;
      };
    }
  | {
      state: "finished";
      token: TurnToken;
      outcome: TurnProjectionOutcome;
    };

export type VersionedTurnProjection = {
  revision: number;
  projection: TurnProjection;
};

export type MessageQueueBlockReason =
  "user_cancelled" | "turn_failed" | "turn_interrupted" | "session_stopped";

export type MessageQueueContinuation =
  | { state: "awaiting_normal_completion" }
  | { state: "granted" }
  | { state: "blocked"; reason: MessageQueueBlockReason };

export type MessageQueuePayload = {
  turn_id: string;
  created_at_ms: number;
  text: string;
  attachments: Attachment[];
  worker_roles: WorkerRole[];
  /** Timer-fired entries: wall-clock queue-wait deadline. */
  dispatch_deadline_ms?: number | null;
};

export type MessageQueueProjection = {
  revision: number;
  items: Array<{
    command_id: string;
    enqueue_seq: number;
    payload: MessageQueuePayload;
  }>;
  auto_send_enabled: boolean;
  continuation: MessageQueueContinuation;
  dispatching_command_id?: string | null;
};

/** Host-computed whole-history model telemetry for Session Insights. */
export type SessionModelTelemetryProjection = {
  tokens_per_second?: number;
  ttft_mean_seconds?: number;
  ttft_std_dev_seconds?: number;
  samples: number;
  pulse: {
    tokens_per_second: number[];
    ttft_seconds: number[];
    cache_hit_percent: number[];
  };
};

/** Host-computed external input, per channel. `feishu.listening` counts the
 * bindings whose consumer confirmed its subscription and has not exited;
 * `feishu.total` counts every saved binding, connected or not. Older Hosts
 * omit the whole object: the client then shows no channel mark (the single
 * `accepts_external_input` bit names no channel, and unknown is not
 * listening). */
export type ExternalInputProjection = {
  general_api: boolean;
  feishu: { listening: number; total: number };
};

export type Session = {
  session_id: string;
  /** Any channel admits a request; kept for older Hosts and older clients. */
  accepts_external_input?: boolean;
  external_input?: ExternalInputProjection;
  /** Host creation time; older Hosts may omit it. */
  created_at_ms?: number;
  /** Latest turn activity when the hello budget omits turns. Not view focus. */
  omitted_turn_activity_at_ms?: number;
  display_name: string;
  group_id?: string | null;
  /** The Host's team facts for a member (older Hosts omit them). Archived
   * members keep their history read-only and take no input. */
  team_role?: ProjectedRole;
  team_index?: number;
  archived?: boolean;
  /** Why the Host admits no input for this Session (older Hosts omit it);
   * the client renders the block and never decides it. */
  input_blocked_reason?: InputBlockedReason;
  ordinal: number;
  state: "ready" | "working" | "interrupted" | "error" | "stopped" | string;
  current_dir: string;
  restart_cwd_decision?: {
    runtime_cwd: string;
    session_cwd: string;
    session_cwd_available: boolean;
  } | null;
  debug_dir?: string | null;
  max_llm_input_tokens: number;
  restored_context_prompt_tokens?: number | null;
  tools: ToolSummary[];
  mcp_server_ids: string[];
  /** False while this Session still follows the MEM default MCP selection. */
  mcp_selection_customized?: boolean;
  runtime_profile?: {
    model_endpoint_id?: string | null;
    /** Host-observed route for the current request; pending snapshots apply before the next model API request. */
    active_model_endpoint_id?: string | null;
    model_endpoint_ids?: string[];
    reasoning_selection_revision?: number;
    /** Legacy Agent-wide preference, not the effective effort of the live route. */
    reasoning_effort_override?: string | null;
    /** Per-endpoint session reasoning selections keyed by endpoint id. */
    endpoint_reasoning_efforts?: Record<string, string>;
    /** Per-endpoint "allow automatic adjustment" opt-outs; absent means on. */
    endpoint_reasoning_auto_adjust?: Record<string, boolean>;
    /** Per-endpoint session input-token window overrides keyed by endpoint id. */
    endpoint_max_input_tokens?: Record<string, number>;
    reasoning_effort?: string | null;
    model: string;
    api_protocol: string;
    response_protocol: string;
    base_url: string;
    timeout_secs: number;
    max_llm_input_tokens: number;
    max_llm_output_tokens: number;
    stream: boolean;
    max_rounds: string;
    work_instructions: "silent" | "off";
    include_reasoning_in_context: boolean;
    /** True when the Agent pins its own choice; absent/false means it follows
     * the system switch. */
    include_reasoning_in_context_overridden?: boolean;
    api_key_configured: boolean;
  };
  /** Host projection of the resident instruction file picker. */
  work_instruction?: {
    mode: string;
    files: {
      path: string;
      filename: string;
      directory: string;
      source: "project" | "global";
      selected: boolean;
      /** Bytes on disk at projection time; absent on older Hosts. */
      size_bytes?: number;
    }[];
    session_work_file: string;
    /** Bytes of the always-resident work file; absent on older Hosts. */
    session_work_file_size_bytes?: number;
  };
  contexts: SessionContext[];
  workers: SessionWorker[];
  active_context_id: string;
  primary_worker_id: string;
  attachments: Attachment[];
  roles: WorkerRole[];
  messages: ChatMessage[];
  turns: WebTurn[];
  /** Background restore or the Hello budget deferred the timeline to session_turns_load. */
  turns_omitted?: boolean;
  history_before_cursor?: string | null;
  history_has_more?: boolean;
  active_turn_id?: string | null;
  /** Current Turn after the Host accepted cancellation. */
  cancelling_turn_id?: string | null;
  /** Durable Host intent recorded before Core emits TurnStarted. */
  pending_turn_id?: string | null;
  /** Exact Core lifecycle projection plus HTTP/WebSocket delivery revision. */
  turn_projection?: VersionedTurnProjection | null;
  /** Authoritative Session-owned future-message queue. */
  message_queue: MessageQueueProjection;
  /** Active long-task memo text from the core.memo topic. */
  active_memo?: string | null;
  /** Host-authoritative scheduled timers (user + model created). */
  timers?: TimerInfo[];
  /** Wall-clock ms of the latest explicit context clear. */
  context_cleared_at_ms?: number | null;
  telemetry_reset_at_ms?: number | null;
  /** Host-computed whole-history model telemetry; absent on older Hosts. */
  model_telemetry?: SessionModelTelemetryProjection | null;
};

/** Flattened host timer projection (Core TimerSpec + host scheduling state). */
export type TimerInfo = {
  timer_id: string;
  name: string;
  prompt: string;
  mode: "once" | "repeat" | "trigger" | string;
  /** Event that fires a mode "trigger" timer; absent for time-based modes. */
  trigger?: "session_idle" | "after_compression" | string | null;
  after_ms?: number | null;
  at?: string | null;
  interval_ms?: number | null;
  /** Minutes a fired prompt may wait in the session queue when busy; 0 delivers immediately. */
  queue_timeout_minutes?: number;
  /** Whether agent timer tools may delete or modify this timer. */
  allow_agent_edit?: boolean;
  created_by: "user" | "model" | string;
  created_at_ms: number;
  enabled: boolean;
  next_fire_ms: number;
  last_fired_ms?: number | null;
  /** Why the runtime parked (auto-disabled) this timer; absent when user-paused. */
  parked_reason?: string | null;
};

/** One received mail in a session's mailbox (receipts included). */
export type MailboxMailInfo = {
  id: string;
  from: string;
  msg: string;
  created_at_ms: number;
  /** Seconds before a forced delivery attempt; -1 waits indefinitely. */
  queue_timeout_secs?: number;
  /** "mail" is a received letter; "receipt" acknowledges sent mail. */
  kind?: string;
  /** For receipts: the id of the original sent mail being acknowledged. */
  receipt_for?: string | null;
  delivered: boolean;
  read: boolean;
  /** True once the read receipt reached the sender's spool. */
  receipt_sent?: boolean;
  /** Other recipients of this thread (team/multi/reply mail); the reader is excluded. */
  recipients?: string[];
};

/** One outgoing mail in the session's sent ledger. */
export type MailboxSentInfo = {
  id: string;
  to: string;
  msg: string;
  created_at_ms: number;
  status: "failed" | "sent" | "read" | "timeout" | "discarded" | string;
  /** Sender-side deadline for the read receipt; -1 waits indefinitely. */
  resp_timeout_secs?: number;
  /** True once the terminal transition was surfaced to the sending AI. */
  notified?: boolean;
  /** Every recipient of a team/multi/reply mail in send order; `to` is the first. */
  recipients?: string[];
};

/** Host-authoritative mailbox snapshot for one session. */
export type MailboxSnapshotInfo = {
  mailbox_name: string;
  mails: MailboxMailInfo[];
  sent: MailboxSentInfo[];
  unread: number;
};

export type McpTransport =
  | {
      type: "stdio";
      command: string;
      args: string[];
      env: Record<string, string>;
    }
  | { type: "streamable_http"; url: string; headers: Record<string, string> }
  | { type: "sse"; url: string; headers: Record<string, string> };

export type McpServerConfig = {
  id: string;
  name: string;
  enabled: boolean;
  /** MEM default: new and still-following Sessions enable this server. */
  default_enabled?: boolean;
  transport: McpTransport;
  request_timeout_ms: number;
};

export type McpTool = {
  server_id: string;
  server_name: string;
  name: string;
  action_name: string;
  description: string;
  input_schema: unknown;
};
export type McpServerReport = {
  config: McpServerConfig;
  state: string;
  error?: string | null;
  tools: McpTool[];
};

export type SessionContext = {
  context_id: string;
  current_dir: string;
  worker_ids: string[];
};

export type SessionWorker = {
  worker_id: string;
  context_id: string;
  display_name: string;
  group_id?: string | null;
  ordinal: number;
  state: "ready" | "working" | "error" | "stopped" | string;
  parent_worker_id?: string | null;
};

export type ResponsePreview = {
  attempt: number;
  round?: number;
  timeline_seq?: number;
  revision: number;
  thinking_words?: number;
  /** Bounded newest-reasoning tail carried by preview frames. */
  thinking_tail?: string;
  thinking_truncated?: boolean;
  thinking_elapsed_ms?: number | null;
  ttft_ms?: number | null;
  reasoning_tokens?: number | null;
  stream_phase?: "thinking" | "responding" | null;
  interruption?: string | null;
  response?: {
    attempt: number;
    revision: number;
    /** Cumulative text; present only on the base frame of an attempt. */
    text?: string;
    status: "streaming" | "intermediate" | "final";
    /** Appended slice, present on every frame after the base. */
    text_delta?: string;
    /** UTF-16 offset in the local copy that `text_delta` continues from. */
    text_base_len?: number;
  } | null;
};

export type WebTurn = {
  preview?: ResponsePreview | null;
  turn_id: string;
  state: string;
  created_at_ms: number;
  interrupted_at_ms?: number | null;
  user_entries: WebTurnUserEntry[];
  events: WebTurnEvent[];
  /** Host flag: restored events were slimmed to previews (256-byte strings,
   * action skeletons, snapshot tail). Clients fetch full detail via
   * turn_history_page instead of rendering `…[truncated]` previews. */
  events_slimmed?: boolean;
  /** Pre-trim event count for restored turns; absent/0 on live turns. */
  history_event_count?: number;
  /** Host-folded begin-to-end file changes of this turn. Authoritative: the
   * event list is a trimmed transport window and must not be re-aggregated. */
  capability_changes?: WebCapabilityChanges;
  file_changes?: WebTurnFileChanges | null;
  /** Published IDs and inline work diagrams in display order before history trimming. */
  work_diagrams?: WebWorkDiagrams | null;
  final_answer?: string | null;
  completion?: TurnCompletion | null;
};

export type WebWorkDiagrams = {
  items: ({ language: "mermaid" | "timem-svg"; source: string; artifact_id?: never }
    | { artifact_id: string; language?: never; source?: never })[];
  truncated: boolean;
};

export type WebTurnFileChange = {
  path: string;
  op: string;
  diff?: string | null;
  added_lines?: number;
  removed_lines?: number;
  truncated?: boolean;
  skip_reason?: string | null;
  size_bytes?: number | null;
};

export type WebCapabilityChanges = {
  total: number;
  items: Array<{
    kind: "skill" | "mcp";
    name: string;
    action: "added" | "enabled" | "disabled";
  }>;
};

export type WebTurnFileChanges = {
  edits: WebTurnFileChange[];
  overflow_count?: number;
};


export type MailParty = { id: string; name?: string | null };
export type MailCard = {
  version: 1;
  mail_id: string;
  direction: "in" | "out";
  sender: MailParty;
  recipients: (MailParty & { status: "accepted" | "failed" | "unknown" })[];
  /** The Host sets this only on the incoming mail that opened its Turn; absent
   * for mid-turn mail, outgoing cards and every older record. */
  opened_turn?: true;
};

export type WebTurnUserEntry = {
  mail_card?: MailCard;
  command_id?: string;
  kind: "task" | "supplement" | "approval" | string;
  text: string;
  attachments?: Attachment[];
  worker_roles?: WorkerRole[];
  /** Legacy history compatibility. */ worker_role?: WorkerRole;
  created_at_ms: number;
  timeline_seq?: number;
};
export type WebTurnEvent = {
  /** UI timestamp fallback, not Host activity. */
  local_timestamp?: true;
  event_id: string;
  source: "core_topic" | "worker_activity" | string;
  payload: Record<string, unknown>;
  created_at_ms: number;
  timeline_seq?: number;
};

export type Attachment = {
  id: string;
  name: string;
  path: string;
  bytes: number;
};

export type ChatHistoryRecord =
  | {
      type: "message";
      role: "user" | "assistant" | "system";
      turn_id: string;
      created_at_ms: number;
      content: string;
      kind?: WebTurnUserEntry["kind"];
      /** Present on records the Host wrote for a typed command; evidence of
       * what was sent, never re-derived by the client. */
      command_id?: string;
      /** The structured identity of the mail this record renders, as the Host
       * stored it at delivery time; absent on records written before it. */
      mail_card?: MailCard;
    }
  | {
      type: "event";
      role: "user" | "assistant" | "system";
      turn_id: string;
      created_at_ms: number;
      kind: string;
      content: string;
      [key: string]: unknown;
    };

export type CoreTopicEvent = {
  session_id: string;
  context_id?: string | null;
  worker_id?: string | null;
  topic: { name: string; attributes?: Record<string, unknown> };
  state: { name: string; timeout_ms?: number };
  payload: Record<string, unknown>;
};

/** UI projection of a run_bash repeat configuration (bounded attempts). */
export type BashRepeatPresentation = {
  max_attempts: number;
  interval_ms: number;
  /** Single-key until condition object as the model provided it, when present. */
  until?: Record<string, unknown>;
};

export type Activity = {
  artifactId?: string;
  id: string;
  sessionId: string;
  /** For `user_supplement`: the full user entry (text, attachments, roles)
   * so the work stream renders the same header/body as the user frame. */
  userEntry?: WebTurnUserEntry;
  /** Its position among the Turn's user entries, so the echo and the bubble
   * agree on which of the two owns a rendered receipt. */
  userEntryRoleIndex?: number;
  tone: "thinking" | "action" | "notice" | "warning" | "error";
  title: string;
  detail?: string;
  diagnostic?: string;
  code?: string;
  code_language?: string;
  tool_name?: string;
  tool_status?: string;
  tool_mode?: string;
  memory_search?: import("./tool_presentation").MemorySearchPresentation;
  self_tool?: import("./tool_presentation").SelfToolPresentation;
  readfile?: import("./tool_presentation").ReadFilePresentation;
  run_bash_edit?: import("./tool_presentation").RunBashEditPresentation;
  edits?: import("./tool_presentation").FileEditsPresentation;
  timer?: import("./tool_presentation").TimerPresentation;
  memo?: import("./tool_presentation").MemoPresentation;
  /** Built-in system-tool banner identity (timer, memo, mail, memory, compression). */
  banner?: import("./tool_presentation").BuiltInToolBanner;
  /** Redacted structured input for built-in tool banners (parameter disclosure). */
  tool_input?: Record<string, unknown>;
  mailbox?: import("./tool_presentation").MailboxPresentation;
  wait_event?: import("./tool_presentation").WaitEventPresentation;
  elapsed_ms?: number;
  /** Bytes of the tool's own result output injected into the next prompt (runtime metadata excluded). */
  tool_output_bytes?: number;
  /** Bounded tail of the tool's own result for the read-only preview box.
   * Live while the action runs (core.action "output" events, capped per
   * action); the finish event carries the final tail. Transient UI state. */
  result_preview?: string;
  timeout_ms?: number;
  /** Repeat mode (run_bash/run_powershell): bounded attempts and stop condition. */
  repeat?: BashRepeatPresentation | null;
  /** Legacy polling records only (pre-repeat `loop_cmd` history rendering). */
  loop_timeout_ms?: number;
  /** Legacy polling records only (pre-repeat `loop_cmd` history rendering). */
  interval_ms?: number;
  pid?: number;
  execution_started?: boolean;
  execution_order?: number;
  settled_order?: number;
  kind?:
    | "context_compress"
    | "toolgen"
    | "free_talk"
    | "published_diagram"
    | "external_reply_notice"
    | "user_supplement"
    | "memo_notice"
    | "work_file_notice"
    | "reasoning_notice"
    | "model_service_issue";
  externalReply?: { channel: "feishu" | "http"; phase: "progress" | "final" };
  toolgen_phase?: string;
  compact_phase?: "requested" | "completed" | "provider_fallback";
  /** Why the provider-native strategy was skipped (phase provider_fallback). */
  fallback_reason?: string;
  estimated_prompt_tokens?: number;
  before_tokens?: number;
  after_tokens?: number;
  text_before_tokens?: number;
  text_after_tokens?: number;
  native_before_tokens?: number;
  native_after_tokens?: number;
  createdAt: number;
  timelineSeq?: number;
};

export type Decision = {
  event: CoreTopicEvent;
  turnId?: string;
  title: string;
  detail: string;
};

export type ModelEndpoint = {
  requirements?: import("./model_endpoints").EndpointRequirements;
  catalog_id?: string | null;
  id: string;
  name: string;
  model: string;
  api_protocol: string;
  response_protocol: string;
  base_url: string;
  max_llm_input_tokens: number;
  max_llm_output_tokens: number;
  stream: boolean;
  function_calling: boolean;
  /** User preference; only meaningful once native_compaction_observation.supported. */
  native_compaction?: boolean;
  /** Host-filtered to the endpoint's current identity; absent when unknown. */
  native_compaction_observation?: { identity: string; supported: boolean; reason: string } | null;
  api_key_configured: boolean;
  http_headers: Record<string, string>;
  request_fields: Record<string, unknown>;
  allow_cross_origin_redirects: boolean;
  private_ca_configured: boolean;
  reasoning_effort?: string | null;
  rate_limited_since_ms?: number | null;
  probing?: boolean;
};

export type ModelEndpointImportCandidate = {
  id: string;
  source: string;
  name: string;
  model: string;
  api_protocol: string;
  response_protocol: string;
  base_url: string;
  max_llm_input_tokens: number;
  max_llm_output_tokens: number;
  stream: boolean;
  api_key_configured: boolean;
  reasoning_effort?: string | null;
};

export type MemTemporaryItem = {
  id: string;
  path: string;
  kind: "shell_job" | "temporary_file" | string;
  bytes: number;
  modified_at_ms: number;
  deletable?: boolean;
  delete_reason?: string;
};

export type ChatSearchHit = {
  source_key: string;
  session_id: string;
  session_display_name: string;
  turn_id: string;
  role: "user" | "assistant";
  content: string;
  created_at_ms: number;
  favorite_id?: string | null;
};

export type ChatLibraryCapacity = {
  used_bytes: number;
  limit_bytes?: number | null;
  used_percent?: number | null;
};

export type ChatFavorite = {
  id: string;
  source_key: string;
  session_id: string;
  session_display_name: string;
  turn_id: string;
  content_snapshot: string;
  title: string;
  source_created_at_ms: number;
  created_at_ms: number;
  updated_at_ms: number;
  version: number;
  deleted?: boolean;
};

export type ResourceCapKernelStatus =
  | "applied"
  | "disabled"
  | "unavailable"
  | "unsupported";

export type ResourceCapDimension = {
  enabled: boolean;
  percent: number;
  kernel: ResourceCapKernelStatus;
  limit: string | null;
  reason: string | null;
  escalation_required: boolean;
};

export type ResourceCapsProjection = {
  cpu: ResourceCapDimension;
  mem: ResourceCapDimension;
  scope: string;
};

/// Read-only resource sample for the Session Insights dashboard. Absent
/// dimensions mean the current platform cannot account for them; the UI must
/// render an unavailable state instead of zero.
export type SessionResourceUsage = {
  cpu_usage_usec?: number;
  cpu_quota_cores?: number;
  memory_current_bytes?: number;
  memory_anon_bytes?: number;
  memory_file_bytes?: number;
  memory_file_mapped_bytes?: number;
  memory_peak_bytes?: number;
  swap_current_bytes?: number;
  memory_high_bytes?: number;
  memory_max_bytes?: number;
  oom_kill_count: number;
};

/// Machine-wide counters sampled with the Session resource query. CPU values
/// are cumulative ticks; the dashboard derives utilization from two samples.
export type SystemResourceUsage = {
  cpu_busy_ticks?: number;
  cpu_total_ticks?: number;
  memory_total_bytes?: number;
  memory_available_bytes?: number;
};

export type MemStorageUsage = {
  temporary_bytes: number;
  conversation_bytes: number;
  mailbox_bytes: number;
  mailbox_files: number;
  favorite_bytes: number;
  dialogue_bytes: number;
  process_bytes: number;
};

export type ModelToolResultBytes = 8192 | 10240 | 16384 | 20480 | 30720;
export type ContextCompressThresholdPercent = 80 | 85 | 90 | 95 | 100;

export type MemDiagnosticKind =
  | "session_record" | "session_index" | "session_groups" | "mem_settings"
  | "temporary_maintenance" | "model_endpoints" | "mcp_config" | "role_library"
  | "message_queue";

/** One workspace under the data dir as the Host judged it: `healthy` is the
 * Host's verdict (dir present, key files parse), `reason` its stable code. */
export type MemSpaceInfo = {
  path: string;
  name: string;
  /** The reset confirmation name for this space when it is the Host's own. */
  mem_reset_confirm_name?: string;
  healthy: boolean;
  reason: string | null;
  current: boolean;
};

export type MemDiagnosticItem = {
  kind: MemDiagnosticKind | string;
  file: string;
  backup_path: string | null;
  message: string;
};

export type Snapshot = {
  server: {
    version: string;
    protocol_version: number;
    supports_skill_count?: boolean;
    supports_skill_reload?: boolean;
    supports_skill_refresh?: boolean;
    supports_skill_share_repair?: boolean;
    supports_session_system_prompt?: boolean;
    supports_default_skills?: boolean;
    supports_session_create_endpoint?: boolean;
    supports_external_access?: boolean;
    supports_turn_history_page_failure?: boolean;
    port: number;
    bind_host: string;
    public_access: boolean;
    debug_mode: boolean;
    performance_trace: boolean;
    restoring?: boolean;
    /** The Host's own verdict on its persisted data: `degraded` means at least
        one file was quarantined and defaults took over. The client renders it
        and never judges files itself. */
    mem_status?: "ok" | "degraded";
    /** Every file the Host quarantined on this start, also in the `ok` state
        (endpoint, MCP, role-library and single-record isolation). Empty or
        absent when nothing was quarantined. Paths are the user's own and may
        be shown and copied; `message` is already redacted by the Host. */
    mem_diagnostic?: MemDiagnosticItem[];
    /** The exact text a `mem_reset` must echo back: the Host's own
        `memory_dir.file_name()`, verbatim (a POSIX name may hold `\`). The
        client shows and compares it and never derives it from a path;
        absent on an older Host, where a reset is refused fail-closed. */
    mem_reset_confirm_name?: string;
    mem: {
      space: string;
      data_dir: string;
      space_dir: string;
      memory_dir: string;
      temporary_retention_days: 1 | 5 | 10 | null;
      temporary_capacity_bytes: number | null;
      conversation_capacity_bytes: number | null;
      mailbox_capacity_bytes: number | null;
      model_tool_result_bytes: ModelToolResultBytes;
      context_compress_threshold_percent: ContextCompressThresholdPercent;
      include_reasoning_in_context: boolean;
      restore_prompt_context_on_startup: boolean;
      system_cpu_cap_percent: number;
      system_mem_cap_percent: number;
      system_cpu_cap_enabled: boolean;
      system_mem_cap_enabled: boolean;
      resource_caps: ResourceCapsProjection;
    };
    startup_notices?: string[];
    runtime_options: Array<{
      key: string;
      value: string;
      applies_to: "new_sessions" | string;
    }>;
    session_env_defaults: Record<string, string>;
    workspace_dirs: string[];
    mcp_servers: McpServerReport[];
    model_catalog?: import("./model_endpoints").CatalogModel[];
    model_providers?: import("./model_endpoints").ProviderSpec[];
    model_endpoints: ModelEndpoint[];
  };
  sessions: Session[];
  role_library: WorkerRoleLibrary;
  session_groups: SessionGroup[];
  // Open and archived Agent questions awaiting the user's pick (optional: older Hosts omit it).
  choices?: Choice[];
};

export type ChoiceState = "pending" | "answered" | "timed_out" | "cancelled";
export type Choice = {
  id: string;
  session_id: string;
  turn_id: string;
  question: string;
  options: string[];
  deadline_ms: number | null;
  state: ChoiceState;
  // Where the card renders: inside the work area (before the final answer) or
  // after it. Older Hosts omit it; the default is "working".
  placement?: "working" | "final";
  // Host projection of the answer once terminal; absent while pending.
  answer?: { option_index?: number; custom_text?: string };
};

export type SkillAction =
  | { op: "reload_preview"; id: string }
  | { op: "reload_apply"; previous_id: string; id: string; scope: "all_consumers" | "current_agent" }
  | { op: "enabled_count" }
  | { op: "scan" }
  | { op: "content"; id: string }
  | { op: "add_directory" | "remove_directory"; path: string }
  | { op: "toggle"; id: string; enabled: boolean }
  | { op: "forget"; name: string }
  | { op: "targets"; offset: number }
  | { op: "share"; target_session_id: string; repair_stale?: boolean }
  | { op: "share_group"; repair_stale?: boolean }
  | { op: "refresh" };

export type DefaultSkillAction =
  | Extract<SkillAction, { op: "scan" | "content" | "toggle" | "forget" }>
  | { op: "apply_all"; revision: string };

export type SkillEntry = {
  name: string; description: string; id: string; path: string; enabled: boolean;
};
export type SkillDirectory = {
  path: string; scope: "project" | "user" | "custom" | "builtin"; entries: SkillEntry[];
  skipped: number; limited: boolean; unavailable: boolean;
};
export type SkillInactiveStatus =
  | { kind: "changed"; current_id: string }
  | { kind: "invalid" }
  | { kind: "unavailable" };
export type SkillProvenance = "proven" | "unproven";
export type SkillInactive = { reload_eligible?: boolean; name: string; root: string; path: string; status: SkillInactiveStatus; provenance: SkillProvenance };
export type SkillCatalog = {
  follows_defaults?: boolean; default_revision?: string; directories: SkillDirectory[]; inactive: string[];
  inactive_details?: SkillInactive[]; disabled: string[];
};
export type SkillMergeReport = { directories_added: number; choices_added: number; kept: number; skipped: number; repaired?: number };
export type SkillResult =
  | { kind: "applied_all"; report: { updated: number; unchanged: number; failed: number } }
  | { kind: "enabled_count"; count: number; inactive_count?: number }
  | { kind: "reload_preview"; previous_id: string; id: string; path: string; text: string }
  | { kind: "reload_applied"; report: { updated: number; unchanged: number; failed: number } }
  | { kind: "catalog"; catalog: SkillCatalog }
  | { kind: "content"; path: string; text: string }
  | { kind: "targets"; offset: number; total: number;
      targets: { session_id: string; display_name: string; question: string }[] }
  | { kind: "shared"; target_session_id: string; report: SkillMergeReport }
  | { kind: "shared_group"; target_sessions: number; report: SkillMergeReport }
  | { kind: "changed" }
  | { kind: "refreshed"; catalog: SkillCatalog; recovered: string[] };

export type WireEvent =
  | { type: "session_system_prompt_result"; session_id: string; request_id: string; text: string }
  | { type: "session_group_system_prompt_result"; group_id: string; request_id: string; text: string }
  /** Result of `session_group_lead_set`; the authoritative team list arrives
   * separately as `session_groups_updated`. */
  | { type: "session_group_lead_result"; group_id: string; request_id: string; lead_session_id: string }
  /** Result of `session_group_create` once the team, its admin and the
   * requested members are on disk: the admin is where the client enters. */
  | { type: "session_group_created"; group_id: string; admin_session_id: string; request_id: string }
  /** Result of `session_group_member_update`; the authoritative roster
   * arrives separately as `session_groups_updated`. */
  // `notified` is absent when the admin was woken (and from a Host that does
  // not report it); `false` means the roster changed but the admin was not.
  | { type: "session_group_member_result"; group_id: string; request_id: string; notified?: false }
  /** Result of `session_group_roles_confirm`: the team now has roles and
   * works again; the members carry the names the Host gave them, and the
   * authoritative roster arrives separately as `session_groups_updated`. */
  | {
      type: "session_group_roles_confirmed";
      group_id: string;
      request_id: string;
      /** The mapping was committed, but this many members failed to start a
       * worker this time (they start again on the next Host restart). */
      members_not_started?: number;
    }
  | { type: "default_skill_result"; request_id: string; result: SkillResult }
  | { type: "default_skills_changed"; sessions_changed?: boolean; template_changed?: boolean }
  | { type: "skill_result"; session_id: string; request_id: string; result: SkillResult }
  | { type: "skills_changed"; session_id: string }
  | {
      type: "hello";
      snapshot: Snapshot;
      event_cursor?: number;
      event_replay_floor?: number;
    }
  | { type: "semantic_event"; event_seq: number; event: WireEvent }
  | {
      type: "command_ack";
      command_id: string;
      status: "accepted" | "committed" | "rejected";
      error?: string;
    }
  | { type: "session_created"; session: Session }
  | { type: "session_updated"; session: Session }
  | {
      type: "session_external_input_changed";
      session_id: string;
      accepts_external_input: boolean;
      external_input?: ExternalInputProjection;
    }
  | { type: "session_renamed"; session_id: string; display_name: string }
  | {
      type: "session_memo_updated";
      session_id: string;
      memo_text: string | null;
    }
  | {
      type: "timers_updated";
      session_id: string;
      timers: TimerInfo[];
    }
  | {
      type: "mailbox_updated";
      session_id: string;
      mailbox: MailboxSnapshotInfo;
    }
  | {
      type: "session_context_cleared";
      session_id: string;
      cleared_at_ms: number;
    }
  | {
      type: "session_usage_reset";
      session_id: string;
      reset_at_ms: number;
    }
  | {
      type: "session_model_telemetry_updated";
      session_id: string;
      telemetry: SessionModelTelemetryProjection;
    }
  | { type: "session_restart_cwd_resolved"; session: Session }
  | { type: "session_deleted"; session_id: string }
  | { type: "session_groups_updated"; groups: SessionGroup[] }
  /** A member was archived: its Session stays listed with `archived`, takes
   * no input and keeps its history. */
  | { type: "session_archived"; session_id: string; group_id: string }
  | {
      type: "session_order_updated";
      group_id?: string | null;
      session_ids: string[];
    }
  | {
      type: "session_group_changed";
      session_id: string;
      group_id?: string | null;
    }
  | { type: "worker_roles_updated"; session_id: string; roles: WorkerRole[] }
  | {
      type: "worker_role_library_updated";
      library: WorkerRoleLibrary;
      command_id?: string;
    }
  | {
      type: "chat_message_deleted";
      session_id: string;
      turn_id: string;
      role: "user" | "assistant";
      role_index: number;
    }
  | { type: "chat_search_result"; query: string; hits: ChatSearchHit[] }
  | {
      type: "favorites_list";
      favorites: ChatFavorite[];
      capacity: ChatLibraryCapacity;
    }
  | {
      type: "favorite_created";
      favorite: ChatFavorite;
      capacity: ChatLibraryCapacity;
      nearing_limit: boolean;
    }
  | { type: "favorite_capacity_reached"; capacity: ChatLibraryCapacity }
  | { type: "favorite_capacity_updated"; capacity: ChatLibraryCapacity }
  | { type: "favorite_deleted"; favorite_id: string }
  | {
      type: "session_runtime_updated";
      session_id: string;
      runtime_profile: NonNullable<Session["runtime_profile"]>;
    }
  | {
      type: "session_runtime_config_updated";
      session_id: string;
      key: string;
      value: string;
      runtime_profile: NonNullable<Session["runtime_profile"]>;
    }
  | {
      type: "session_work_instruction_updated";
      session_id: string;
      work_instruction: NonNullable<Session["work_instruction"]>;
    }
  | { type: "session_api_key_revealed"; session_id: string; api_key: string }
  | {
      type: "core_topic";
      turn_id?: string | null;
      turn_event_id?: string | null;
      timeline_seq?: number | null;
      created_at_ms?: number | null;
      event: CoreTopicEvent;
    }
  | {
      type: "worker_activity";
      session_id: string;
      context_id: string;
      worker_id: string;
      turn_id?: string | null;
      turn_event_id?: string | null;
      timeline_seq?: number | null;
      created_at_ms?: number | null;
      event: Record<string, unknown>;
    }
  | {
      type: "turn_finished";
      session_id: string;
      turn_id?: string | null;
      /** Host wall-clock moment the Turn finished; null/absent on an older
       * Host. Same value as the persisted stats record's `created_at_ms`. */
      created_at_ms?: number | null;
      outcome: {
        text?: string;
        message_id?: string | null;
        completion?: TurnCompletion;
        work_diagrams?: WebWorkDiagrams | null;
        capability_changes?: WebCapabilityChanges;
        file_changes?: WebTurnFileChanges;
      };
    }
  | {
      type: "turn_projection";
      session_id: string;
      projection: VersionedTurnProjection;
    }
  | {
      type: "turn_cancelling";
      session: Session;
      target_command_id?: string | null;
    }
  | {
      type: "turn_started";
      session_id: string;
      context_id: string;
      worker_id: string;
      turn: WebTurn;
    }
  | { type: "turn_updated"; session_id: string; turn: WebTurn }
  | { type: "choice_updated"; choice: Choice }
  | {
      type: "message_queue_updated";
      session_id: string;
      message_queue: MessageQueueProjection;
    }
  | { type: "host_error"; message: string }
  | {
      type: "runtime_notice";
      session_id: string;
      level: "notice" | "warning" | "error" | string;
      title: string;
      message: string;
    }
  | {
      type: "host_config_updated";
      key: string;
      value: string;
      session_env_defaults: Record<string, string>;
    }
  | {
      type: "mem_settings_updated";
      temporary_retention_days: 1 | 5 | 10 | null;
      temporary_capacity_bytes: number | null;
      conversation_capacity_bytes: number | null;
      mailbox_capacity_bytes: number | null;
      model_tool_result_bytes: ModelToolResultBytes;
      context_compress_threshold_percent: ContextCompressThresholdPercent;
      include_reasoning_in_context: boolean;
      restore_prompt_context_on_startup: boolean;
      system_cpu_cap_percent: number;
      system_mem_cap_percent: number;
      system_cpu_cap_enabled: boolean;
      system_mem_cap_enabled: boolean;
      resource_caps: ResourceCapsProjection;
    }
  | ({ type: "mem_storage_usage" } & MemStorageUsage)
  | {
      type: "session_resource_usage";
      session_id: string;
      sampled_at_ms: number;
      usage: SessionResourceUsage | null;
      system?: SystemResourceUsage | null;
    }
  | { type: "mem_temporary_items"; items: MemTemporaryItem[]; error?: string }
  | { type: "mem_spaces_listed"; spaces: MemSpaceInfo[]; error?: string }
  | { type: "file_uploaded"; session_id: string; file: Attachment }
  | { type: "attachment_removed"; session_id: string; attachment_id: string }
  | {
      type: "turn_history_page_failed";
      session_id: string;
      turn_id: string;
      offset: number;
      code: "turn_history_record_too_large";
    }
  | {
      type: "turn_history_page";
      session_id: string;
      turn_id: string;
      offset: number;
      records: ChatHistoryRecord[];
      next_offset: number | null;
    }
  | {
      type: "session_turns";
      session_id: string;
      turns: WebTurn[];
    }
  | {
      type: "history_page";
      session_id: string;
      records: ChatHistoryRecord[];
      before_cursor?: string | null;
      has_more: boolean;
    }
  | {
      type: "session_turn_located";
      session_id: string;
      /** The requested Turn id, echoed for request matching. */
      turn_id: string;
      /** `false` when the session has no record of that Turn (deleted/rotated). */
      found: boolean;
      records: ChatHistoryRecord[];
      before_cursor?: string | null;
      has_more: boolean;
    }
  | { type: "tool_repo_updated"; session_id: string; tools: ToolSummary[] }
  | {
      type: "tool_repo_search_result";
      session_id: string;
      query: string;
      tools: ToolSummary[];
    }
  | { type: "tool_repo_detail"; session_id: string; detail: ToolDetail }
  | {
      type: "mcp_updated";
      mcp_selection_customized?: boolean;
      session_id?: string | null;
      servers: McpServerReport[];
      enabled_server_ids: string[];
    }
  | { type: "mcp_group_share_result"; request_id: string; session_id: string; added: number }
  /** MEM default flags changed. Session selections arrive in their own mcp_updated events. */
  | { type: "mcp_defaults_changed"; servers: McpServerReport[] }
  | {
      type: "mcp_server_secrets_revealed";
      server_id: string;
      values: Record<string, string>;
    }
  | { type: "model_endpoint_share_exported"; request_id: string; data: string }
  | { type: "model_endpoint_share_imported"; request_id: string; name: string }
  | { type: "model_endpoints_updated"; endpoints: ModelEndpoint[] }
  | {
      type: "model_endpoint_import_scanned";
      candidates: ModelEndpointImportCandidate[];
      issues: string[];
    }
  | {
      type: "model_endpoint_secret_revealed";
      endpoint_id: string;
      api_key: string;
      http_headers: Record<string, string>;
      request_fields: Record<string, unknown>;
      private_ca_pem: string;
    };

export type TeamCreatePrompts = {
  team_system?: string;
  roles?: Partial<Record<TeamRole, { user_system?: string; role_system?: string }>>;
};
export type ClientCommand =
  | { type: "session_system_prompt_get"; session_id: string }
  | { type: "session_system_prompt_update"; session_id: string; text: string; previous: string }
  | { type: "session_group_system_prompt_get"; session_id: string; group_id: string }
  | { type: "session_group_system_prompt_update"; session_id: string; group_id: string; text: string; previous: string }
  /** Sets the lead of a team to `session_id`, on behalf of the member
   * `requester` (the Agent through whose dialog the choice was made).
   * `previous` is the lead the client last read (absent = none): a stale
   * value is refused with `session_group_lead_conflict`. A non-empty team's
   * lead is never cleared from the client; only the Host clears it when the
   * lead leaves. */
  | { type: "session_group_lead_set"; requester: string; group_id: string; session_id: string; previous?: string }
  /** Confirms the roles of a team from before roles, in one step: every
   * member exactly once, exactly one admin, no one else, no archived
   * member. The Host names the members, stores version 2 and unfreezes the
   * team atomically. `version` is the version the client read; a window that
   * confirmed first makes the Host answer `session_group_roles_conflict`,
   * and the client asks again from the fresh projection. An empty team is
   * confirmed with an empty `mapping` and `create_admin` (the Host builds
   * `管理员-1` in the same step), or deleted. */
  | {
      type: "session_group_roles_confirm";
      group_id: string;
      mapping: Array<{ session_id: string; role: TeamRole }>;
      version: 1;
      create_admin?: boolean;
    }
  /** One edit of a team's roster, atomic on the Host: adds whole members by
   * role (the Host creates and names them) and archives the listed members.
   * `add.admin` is only for a legacy team without one. Never sends a
   * member that is not on the roster the client last read. */
  /** Team-defined role definitions are edited in the same atomic submission
   * as the roster: the Host applies create, then update, then role remove.
   * `update`/`remove` name roles that exist before this submission and
   * never the ones created in it; `add.custom` likewise. A role with active
   * members cannot be removed. The Host generates role ids; a `create` entry
   * carries no id. */
  | {
      type: "session_group_member_update";
      group_id: string;
      add?: Partial<Record<TeamRole, number>> & { custom?: Record<string, number> };
      remove?: string[];
      roles?: {
        create?: CreateRole[];
        update?: Array<{ id: string; name?: string; duty?: string }>;
        remove?: string[];
      };
    }
  | { type: "default_skills"; action: DefaultSkillAction }
  | { type: "skills"; session_id: string; action: SkillAction }
  | {
      type: "session_create";
      display_name?: string;
      workspace_dir?: string;
      group_id?: string | null;
      model_endpoint_id?: string;
      env?: Record<string, string>;
    }
  | { type: "session_rename"; session_id: string; display_name: string }
  /** Creates the team with its one admin and the requested members in one
   * step; the admin is fixed and not a field. The result names the admin. */
  /** System prompts to initialise the created members with (this creation
   * only; never applied to later additions). Empty strings are omitted, a role
   * whose count is 0 is omitted, and an all-empty `prompts` is omitted; the
   * Host validates every field and refuses the whole creation otherwise. */
  | { type: "session_group_create"; roles?: CreateRole[]; name: string; members?: Partial<Record<Exclude<TeamRole, "admin">, number>>; prompts?: TeamCreatePrompts;
    /** The initial working directory of every member created now (the admin
     * too), each persisted on its own Session and changed later per Agent.
     * Omitted = the Host's default directory, as before (the client omits
     * the field for an empty draft and never sends a blank string; the Host
     * refuses one). Otherwise the Host validates it like a single Agent's
     * `workspace_dir` and refuses the whole creation. */ workspace_dir?: string }
  | { type: "session_group_update"; group_id: string; name: string }
  | { type: "session_group_delete"; group_id: string }
  | { type: "session_groups_reorder"; groups: SessionGroup[] }
  | {
      type: "session_reorder";
      group_id?: string | null;
      session_ids: string[];
    }
  | { type: "session_group_move"; session_id: string; group_id?: string | null }
  | { type: "session_api_key_update"; session_id: string; api_key: string }
  | { type: "session_api_key_reveal"; session_id: string }
  | { type: "session_stop"; session_id: string }
  | { type: "session_clear_context"; session_id: string }
  | { type: "session_request_context_compress"; session_id: string }
  | { type: "session_delete"; session_id: string }
  | {
      type: "chat_message_delete";
      session_id: string;
      turn_id: string;
      role: "user" | "assistant";
      role_index: number;
    }
  | { type: "chat_search"; query: string; session_id?: string; limit?: number }
  | { type: "favorites_list" }
  | { type: "favorite_create"; session_id: string; turn_id: string }
  | { type: "favorite_delete"; favorite_id: string }
  | { type: "favorite_capacity_update"; max_bytes?: number | null }
  | {
      type: "worker_role_create";
      session_id: string;
      role_id?: string;
      name: string;
      description: string;
    }
  | {
      type: "worker_role_update";
      session_id: string;
      role_id: string;
      name: string;
      description: string;
    }
  | { type: "worker_role_delete"; session_id: string; role_id: string }
  | { type: "worker_role_group_create"; session_id: string; name: string }
  | {
      type: "worker_role_group_update";
      session_id: string;
      group_id: string;
      name: string;
    }
  | { type: "worker_role_group_delete"; session_id: string; group_id: string }
  | {
      type: "worker_role_library_reorder";
      session_id: string;
      groups: WorkerRoleGroup[];
      ungrouped_role_ids: string[];
    }
  | {
      type: "choice_confirm";
      session_id: string;
      choice_id: string;
      option_index?: number;
      custom_text?: string;
    }
  | {
      type: "turn_submit";
      session_id: string;
      text: string;
      attachment_ids?: string[];
      role_ids?: string[];
      input_kind?: "toolgen" | "resume_directly";
      source_turn_id?: string;
    }
  | {
      type: "turn_supplement";
      session_id: string;
      text: string;
      attachment_ids?: string[];
      role_ids?: string[];
    }
  | {
      type: "session_restart_cwd_resolve";
      session_id: string;
      decision: "use_runtime" | "keep_session";
    }
  | { type: "turn_cancel"; session_id: string; target_command_id?: string }
  | {
      type: "message_queue_update";
      session_id: string;
      queued_command_id: string;
      text: string;
    }
  | {
      type: "message_queue_remove";
      session_id: string;
      queued_command_id: string;
    }
  | {
      type: "message_queue_reorder";
      session_id: string;
      command_ids: string[];
    }
  | {
      type: "message_queue_auto_send_set";
      session_id: string;
      enabled: boolean;
    }
  | {
      type: "message_queue_send_now";
      session_id: string;
      queued_command_id: string;
    }
  | { type: "attachment_remove"; session_id: string; attachment_id: string }
  | {
      type: "turn_history_page";
      session_id: string;
      turn_id: string;
      offset: number;
      scoped_failure?: boolean;
    }
  | { type: "session_focus"; session_id: string }
  | { type: "session_turns_load"; session_id: string }
  /** One history page ending at `turn_id` (chat-library jump to a Turn older
   * than the restored window). Response: `session_turn_located`. */
  | { type: "session_turn_locate"; session_id: string; turn_id: string }
  | {
      type: "history_page";
      session_id: string;
      before_cursor?: string | null;
      /** Maximum complete tasks (turns), not JSONL records. */ limit?: number;
    }
  | {
      type: "tool_repo_search";
      session_id: string;
      query: string;
      limit?: number;
    }
  | { type: "tool_repo_detail"; session_id: string; tool_id: string }
  | {
      type: "tool_repo_rename";
      session_id: string;
      tool_id: string;
      new_name: string;
    }
  | { type: "tool_repo_open_terminal"; session_id: string; tool_id: string }
  | { type: "runtime_update"; key: string; value: string }
  | {
      type: "session_runtime_update";
      session_id: string;
      key: string;
      value: string;
    }
  | {
      /** Per-Agent thinking-chain switch: `true`/`false` pins an explicit
       * choice that survives a restore, `null` follows the system switch. */
      type: "session_include_reasoning_in_context_update";
      session_id: string;
      enabled: boolean | null;
    }
  | { type: "session_work_instruction_refresh"; session_id: string }
  | {
      type: "session_work_instruction_selection_update";
      session_id: string;
      path: string;
      selected: boolean;
    }
  | {
      type: "session_reasoning_effort_update";
      session_id: string;
      reasoning_effort: string;
    }
  | {
      type: "session_endpoint_reasoning_effort_update";
      session_id: string;
      endpoint_id: string;
      reasoning_effort: string;
    }
  | {
      type: "session_endpoint_reasoning_auto_adjust_update";
      session_id: string;
      endpoint_id: string;
      enabled: boolean;
    }
  | {
      type: "session_endpoint_max_input_tokens_update";
      session_id: string;
      endpoint_id: string;
      max_input_tokens: number | null;
    }
  | { type: "session_usage_reset"; session_id: string }
  | { type: "session_resource_usage_query"; session_id: string }
  | {
      type: "model_endpoint_upsert";
      endpoint: {
        id?: string;
        name: string;
        model: string;
        api_protocol: string;
        response_protocol: string;
        base_url: string;
        max_llm_input_tokens: number;
        max_llm_output_tokens: number;
        stream: boolean;
        function_calling: boolean;
        native_compaction?: boolean;
        api_key?: string;
        http_headers: Record<string, string>;
        request_fields: Record<string, unknown>;
        allow_cross_origin_redirects: boolean;
        private_ca_pem?: string;
        requirements?: import("./model_endpoints").EndpointRequirements;
  catalog_id?: string | null;
        reasoning_effort?: string | null;
      };
  }
  | { type: "model_endpoint_delete"; endpoint_id: string }
  | { type: "model_endpoint_delete_many"; endpoint_ids: string[] }
  | { type: "model_endpoint_apply"; session_id: string; endpoint_id: string }
  | { type: "model_endpoint_chain_apply"; session_id: string; endpoint_ids: string[] }
  | { type: "model_endpoint_availability_refresh" }
  | {
      type: "model_endpoint_import_scan";
      codex_dir?: string | null;
      claude_dir?: string | null;
    }
  | {
      type: "model_endpoint_import_apply";
      candidate_ids: string[];
    }
  | { type: "model_endpoint_share_export"; request_id: string; endpoint_id: string; basic: boolean; advanced: boolean; personal: boolean }
  | { type: "model_endpoint_share_import"; request_id: string; data: string }
  | { type: "model_endpoint_secret_reveal"; endpoint_id: string }
  | {
      type: "timer_create";
      session_id: string;
      prompt: string;
      name?: string;
      mode?: "once" | "repeat" | "trigger";
      /** Event for mode "trigger": session_idle | after_compression. */
      trigger?: "session_idle" | "after_compression";
      after_ms?: number;
      at?: string;
      interval_ms?: number;
      queue_timeout_minutes?: number;
      /** Allow agent timer tools to delete or modify this timer; defaults to true. */
      allow_agent_edit?: boolean;
    }
  | { type: "timer_delete"; session_id: string; timer_id: string }
  | {
      type: "timer_toggle";
      session_id: string;
      timer_id: string;
      enabled: boolean;
    }
  | { type: "mailbox_get"; session_id: string }
  | { type: "mailbox_clear"; session_id: string }
  | {
      type: "timer_update";
      session_id: string;
      timer_id: string;
      prompt: string;
      name?: string;
      mode?: "once" | "repeat" | "trigger";
      /** Event for mode "trigger": session_idle | after_compression. Providing any schedule field (mode/trigger/after_ms/at/interval_ms) replaces the whole schedule. */
      trigger?: "session_idle" | "after_compression";
      after_ms?: number | null;
      at?: string | null;
      interval_ms?: number | null;
      queue_timeout_minutes?: number;
    }
  | { type: "mcp_server_upsert"; session_id: string; config: McpServerConfig }
  | { type: "mcp_server_delete"; server_id: string }
  | {
      type: "mcp_session_toggle";
      session_id: string;
      server_id: string;
      enabled: boolean;
    }
  | { type: "mcp_server_reconnect"; session_id: string; server_id: string }
  | { type: "mcp_server_default_toggle"; server_id: string; default_enabled: boolean }
  | { type: "mcp_session_share_group"; session_id: string }
  | { type: "mcp_server_secrets_reveal"; server_id: string }
  | { type: "mem_switch"; path: string; stop_running: boolean }
  /** Resets the current workspace: the Host renames it as a backup and
      restarts with an empty one. `confirm` is the workspace folder name
      (`basename(memory_dir)`) exactly as shown; the Host validates it again
      (`mem_reset_confirm_mismatch`) and refuses while work runs unless
      `stop_running` is set (`mem_switch_active_sessions_confirmation_required`). */
  | { type: "mem_reset"; confirm: string; stop_running?: boolean }
  /** Lists every workspace under the Host's data dir; unhealthy ones are
      listed too so the user can switch into one to rescue it. */
  | { type: "mem_spaces_list" }
  | {
      type: "mem_temporary_retention_update";
      days: 1 | 5 | 10 | null;
      max_bytes: number | null;
    }
  | { type: "mem_conversation_capacity_update"; max_bytes: number | null }
  | { type: "mem_mailbox_capacity_update"; max_bytes: number | null }
  | { type: "mem_storage_usage_query" }
  | { type: "system_model_tool_result_bytes_update"; max_bytes: ModelToolResultBytes }
  | {
      type: "system_context_compress_threshold_update";
      percent: ContextCompressThresholdPercent;
    }
  | { type: "system_include_reasoning_in_context_update"; enabled: boolean }
  | {
      type: "system_resource_caps_update";
      cpu_enabled: boolean;
      cpu_percent: number;
      mem_enabled: boolean;
      mem_percent: number;
    }
  | {
      type: "system_resource_caps_escalate";
      cpu_enabled: boolean;
      cpu_percent: number;
      mem_enabled: boolean;
      mem_percent: number;
      password: string;
    }
  | { type: "system_restore_prompt_context_on_startup_update"; enabled: boolean }
  | { type: "mem_temporary_items_list" }
  | { type: "mem_temporary_items_delete"; ids: string[] }
  | {
      type: "topic_reply";
      session_id: string;
      worker_id?: string;
      topic_name: string;
      request_id?: string;
      decision: "accept" | "decline";
      payload?: Record<string, unknown>;
    };

export type CommandWithId = ClientCommand & { command_id: string };
