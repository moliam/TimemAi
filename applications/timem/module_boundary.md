# Timem Application Boundary

`applications/timem` is the product composition root. Its Cargo package and binary are both
named `timem`; no `timem_web` Cargo package or physical top-level `timem_web/` root exists.
The application assembles Core, Bridges, and Interfaces; its current binary combines
local-first Web hosting with Shell entry points. It binds a loopback HTTP/WebSocket
server by default, allows an explicit authenticated `--public` bind, owns
browser authentication and bounded live command delivery, maps browser commands to
Session/Core worker handles, and projects the UI-neutral authoritative
Core Turn contract for a reconnectable browser. Its Pod/projection layer is not
a second agent runtime and is not required by synchronous or in-process Interfaces.

Before changing this module, read `docs/turn-state-projection-architecture.md` for the shared Core, Bridge, Interface, and lifecycle boundary.

**Start here:** [`src/main.rs`](src/main.rs) dispatches modes;
[`src/server/websocket_delivery.rs`](src/server/websocket_delivery.rs) adapts live Web
commands after Bridge framing. For a Host projection regression, start with
`cargo test --locked -p timem --lib browser_reconnect_snapshot_preserves_live_core_working_state`.
For installed CLI or packaging changes, also verify the built executable outside the source tree.

It may contain:

The product Web host is split by internal responsibility under `src/server/`:

- `command_lane.rs` owns the process-local FIFO ticket primitive used to serialize accepted
  mutations per scope. It has no Session/Turn semantics and advances tickets through an RAII guard.
- `command_dedup.rs` owns bounded process-local command correlation records, including in-flight
  retention, terminal-record eviction, capacity exhaustion, and explicit reservation removal. It is
  not a durable command ledger and does not infer Session/Turn lifecycle.
- `desktop_launch.rs` owns direct, shell-free browser and terminal process launching plus the
  local graphical-session auto-open check. It does not own Web or Agent lifecycle decisions.
- `websocket_delivery.rs` owns authenticated browser command delivery after generic WebSocket
  framing.
- `feishu_cli.rs` starts the bundled Feishu gateway with local Python; it is a separate CLI mode, not a Host or an owner of Turn state. The bundled gateway may acknowledge a validated Feishu question with a bounded best-effort reaction on the original message; this is not Host admission and never gates request delivery. The Host never runs that gateway: a managed binding is served by `feishu_link.rs` inside the Host, and the Python gateway has no managed mode and never holds a Host credential.
- `agent_api.rs` owns the opt-in HTTP adapter for external conversations: Web
  Host access policy, bounded submissions and waits, and narrow Session/Turn
  views. It reuses Host admission and Core execution. The private, bounded in-memory reply projection binds opaque keys to authorized source, MEM, Agent, primary Worker and Turn; it is not a durable ledger.
- `external_access.rs` owns the authenticated, per-Agent settings projection and bounded managed Feishu bindings; `feishu_process.rs` verifies the selected bot identity and owns the local child process primitives (resolve, probe, profiles, the consumer child). `feishu_link.rs` owns one Host task per managed binding: it spawns the `lark-cli event consume` child, filters and deduplicates the event stream, submits each admitted message through `agent_api.rs` like the Web does, reads the scoped request's replies in the task, and sends them with a short-lived `lark-cli im +messages-reply`. Like the manual gateway, the link puts one best-effort receipt reaction (`lark-cli im reactions create`, at most two in flight, 3 s each) on the original message: for private non-command requests before admission; for group requests only after successful admission. It never gates delivery; a skipped or failed reaction is only logged. A managed binding holds no bearer and no Host credential: the task calls `agent_api.rs` directly with the binding's `Key`, and `allows_key` is the only admission rule. The link supplies the verified bot and event location as request context, never as reply-routing authority. Neither owns Turn semantics or changes Host exposure. The sidebar gets the Host's per-channel projection `external_input: { general_api, feishu: { listening, total } }` on every session snapshot and on `session_external_input_changed`: `general_api` is the effective General API flag, `feishu.listening` counts this Agent's bindings under the live epoch that serve a live connection right now (a consumer that printed the exact ready marker `[event] ready event_key=im.message.receive_v1` — any other ready key ends the start at once as `feishu_gateway_event_mismatch` — and has not exited; a connection down for an in-place restore keeps its row but is not counted until its replacement is up), `feishu.total` counts every saved binding, connected or not. The single `accepts_external_input` bit stays for older clients and is exactly `general_api || listening > 0`. The projection is recomputed only where the inputs change (settings PUT, adoption, `retire_link`, the restore's down and up, cold restore) under MEM → sessions → table with the epoch the caller holds; the restore republishes through `Runtime::publish` under the same order. A consumer that ended before its adoption is never adopted (`Err(feishu_gateway_exited)`, no row, no reconnect intent): the ready marker is not a registration. The task's first read waits at a registration gate until the adoption has claimed it, inserted the row and woken it; before that it only peeks at the stream once without consuming (EOF seen there marks the gate ended, so a late adoption refuses), and an event delivered right after the ready marker waits and is then served once — never refused as \"not a binding\" and dropped. After the adoption, an end of stream goes through the in-place restore as before. Listening means the local subscription process and its stream are up; it says nothing about Feishu cloud reachability, and silence is never read as a disconnect. No Host tick polls profiles.
- Managed Feishu scope is saved authority (Core `FeishuScope`), not inferred from chat names, frontend state or a consumer process. Private behavior stays unchanged; an optional group leg admits only approved human + a group whose exact chat ID is in the saved set (one or several, never a wildcard) + structured bot @ + text. Group status/outputs and rejected events have no external effects; admitted replies use only the scoped request key and original message/thread. Explicit bounded group metadata discovery and exact-ID proof belong to the Host/CLI adapter (`feishu_process::verify_groups`: one fresh, bounded, time-limited walk of the bot's joined list; nonmembership only when the walk reached the end, anything cut short is "unavailable"), never the client's list or names, and never the Bridge. Scope edits compare canonical ID sets: adding IDs needs the per-binding confirmation and the proof, narrowing/clearing/reordering need neither; the proof is per changed binding (≤4 per save), not per group. A persisted authority change immediately removes the old row, request permits and recovery offers under existing settings/admission locks, and requires explicit reconnect without a Host/Agent restart; an order-only save keeps the listener. Every settings-PUT refusal is one code-only line in the bounded runtime log (`external_access_put`). Outbound CLI spawn is gated under the same table lock by exact link instance; old waiters cannot read a successor link's scoped result.
- One Agent may hold several managed Feishu bindings next to General API access. The binding table is keyed by `(Agent, local profile)`; a scoped request names exactly one binding by that key under the epoch it was admitted in, and a binding admits only while its link is live (`allows_key`). No bearer is issued or validated: the link task calls `agent_api.rs` in-process. Core's `ExternalAccessSettings` keeps the first binding in the legacy single fields every Host understands and lists the rest in `feishu_bindings`, bounded by serialized bytes rather than a count. `general_enabled` is three-state on every PUT: a bool is explicit, `null` inherits the Host default (saved as unset), omission keeps the saved value. A Web client that sends the whole list (`feishu_profiles`) may add or remove any binding; a legacy client that sends only `feishu_profile` is refused (`409`) when more than one binding is saved, never allowed to drop the others silently. Admission re-checks, after the CLI await and after the child starts: MEM epoch, the saved settings still naming the profile with the same App ID, the same App ID not bound under another Agent (`feishu_app_in_use`) or another profile of the same Agent (`feishu_duplicate_binding`), and at most 16 running children Host-wide; a child that fails adoption is killed. A link is a Host task, not a bearer: `Access::for_binding` carries the binding's `Key` and the request is admitted only while `allows_key` holds, so a revoked or exited binding admits nothing by construction. Saving keeps the verified App ID of every profile that stays in the list and resolves only new ones; a kept profile that now resolves to another App ID is refused (`409 feishu_profile_mismatch`) instead of silently changing identity, so a profile that went offline cannot be used to drop a binding implicitly. Scoped requests share one Host-wide bound (256) with Core's answerable keys; there is no per-turn quota, and revoking a binding tells only the owning worker of each closed request to forget it, outside every lock; Core marks keys the Host closed so a supplement still queued cannot register them; a key already registered is forgotten without a mark, and each mark is consumed when its supplement drains, so the mark list holds only keys still waiting to drain (never the turn's history) and a request admitted after any number of revocations stays answerable. Revocations reach the worker in batches of at most the admission bound of distinct keys, at most sixteen waiting for a boundary, one notification per call. Revoking one binding revokes only that binding's scoped requests (matched by key) and stops only its task and child; the other bindings, the General API and their requests are untouched. Each binding reports its own running/error state in the projection. A managed binding has no attachment switch of its own: the saved binding that admits a caller's text admits its supported files too (`agent_api.rs` `files_allowed_by`), because the user approved the connection as a whole. When a consumer's stream ends or the child exits, its own task notices (`run_loop` ends) and first restores the connection in place while the user's approval stands (`serve`): the connection was adopted in this process and its profile is still in `feishu_reconnect`. It reaps the child (kills the group and waits; a child it cannot end is never overlapped), republishes the projection so the row shows `feishu_gateway_exited` at once, waits a bounded backoff (eight entries, 1 s to 60 s, the budget reset only by a replacement that served a minute), and starts the next child through the same `spawn_ready` a first start uses (identity, no other consumer, ready marker), with the gate read under MEM→sessions→table before the spawn and again after the ready marker: same epoch, not deleting, the binding still saved with that App ID, the reconnect intent still kept, the row still this task's link, admission counted around its own row (its App ID and place stay taken while it is down). While it is down, `allows_key` is false (no new event is admitted), the replies of requests already admitted still record (`Access::allows_in_flight`: the row still stands), and nothing is followed or started for outbound delivery (the identity is not proven again until the replacement is up). Pending jobs stay in the existing bounded delivery lanes until the exact link is running again or retired; no send already started can be recalled. A reason only the user can settle (profile gone or changed, sign-in lost, another consumer on the stream, CLI contract changed, row taken away) ends the task with that reason; the eighth failed attempt retires as `feishu_reconnect_exhausted`. A dropped row, a changed identity, a deleted Agent, a MEM switch or a Host exit never restart anything: across processes, reconnecting is only asked for and is the user's explicit action. When the task ends it retires the row itself (`retire_link` with its reason, under MEM→sessions→bindings): the entry leaves the binding table, so the App ID is free for any other binding (`identity_conflict` counts only rows with a link) and the projection reports the reason. A start that fails records its reason in a separate failure table (bounded Host-wide, oldest first) that never holds an App ID or capacity. The Agent's `accepts_external_input` is recomputed from its other bindings and General API, not cleared. The settings PUT route takes a body bound derived from the binding byte budget (twice the budget plus framing), so a long saved list can always be saved again.
- A plain settings save never starts a listener: a binding the user adds, and one whose child exited, both show as saved and not running, and the user connects it with the panel's **Connect** action. An opt-in save (`save_and_connect:true`, advertised as `feishu_save_and_connect_supported`) is the one exception and is still the same verified start: before any proof or write the Host derives the save's start targets (a profile the list adds, or a retained binding whose requested scope changes; never an unchanged one, never more than four — `feishu_connect_limit`), pins each to the App ID the client saw (`expected_app_ids`: missing is `feishu_app_id_expected`, a different one `feishu_profile_mismatch`), and after the persist starts exactly those through `activate` with the settled authority; a failed start stays saved with its code on the row, for the panel's **Connect** retry. The accepted save is owned by a Host task that holds the update permit from the persist through the last activation, so a client that leaves mid-save cancels nothing (`external_access_put: ok_detached`); the response is the ordinary projection, one `external_access_connect` line per start. That action, and the startup offer after restore, open the same list: `claim_recovery` computes the startable rows live (saved with an App ID and without a running child; up to 4096 rows, one per binding, one more row refuses the whole list; Agents with only General API access are listed read-only with their own effective flag), resolves each row's identity outside every lock and shows the verified App ID and the signed-in user (name, or a short id). A Start revalidates the ticket, MEM epoch and unchanged saved binding, then re-resolves: a profile that now names another App or another signed-in user is refused (`feishu_profile_mismatch`) and nothing lands. The row stays in the claim so a failed start can be retried; a running binding is not offered again. Deleting an Agent closes its gate (`Runtime.deleting`) before the first irreversible step: no new child is spawned for it, a child still starting is killed at its landing (the task aborts and the link drops), and its rows, failures and claim entries go with it. No settings rewrite by any of these paths.
- Managed Feishu attachments are decoded by `feishu_link.rs` from the authorized event or the exact message in the CLI response. Per-resource download bounds and storage stay in the Host; the General HTTP MIME/size policy is independent. `agent_api.rs` owns staged file lifetime: a request stays unbound until admitted, and a busy supplement binds inside the Core mailbox's before-enqueue callback, before recording the user entry. Closing a specific turn cannot release an unbound request; closing the whole Agent can.
- `src/mailbox.rs` owns the shared local spool format and atomic no-overwrite
  publication. Separate Web Hosts share it only under a common HOME and use
  separate MEMs. The owning Host serializes mailbox index updates and does not
  hold that guard while waiting for a read receipt. If a local fresh Turn
  cannot resolve any bound endpoint (`model_endpoint_not_found`), fail that
  recipient immediately without spooling. This is not transient backpressure.
  Other recipients, busy supplements, retriable handoffs, and cross-Host
  envelopes retain their ordinary delivery and receipt semantics.
- `mem_maintenance.rs` owns bounded memory-space maintenance. `align_owned_settings` is the registration point for fixed MEM settings on Web Host startup and space switch. Only re-read and commit after acquiring the target lease; read-only construction must not migrate. Use Core `FixedSettings`, not per-field missing-key branches.
- `server.rs` remains the parent composition module while further behavior-preserving extraction is
  performed incrementally. New code should enter the narrowest existing submodule rather than
  rebuilding these responsibilities in the parent.
- Agent names have two domains that never block each other, and the Host is the only authority.
  An independent Agent's name is unique among the independent Agents of one MEM namespace; a
  team member's name (`<role>-<index>`, given by the Host when the member is created or when a
  pre-roles team is mapped) is unique inside its own team only, so two teams may each have a
  `Worker-1`, and neither an independent Agent nor another team's member is ever renamed or
  refused because of a member's name. Create and rename of an independent Agent take the
  `agent_name_gate` (serialize name writers only; the session table is not held across creation
  I/O) and refuse a name another independent Agent holds after trimming, compared
  ASCII-case-insensitively, with one stable error (`Agent name already exists`); a conflict
  returns before anything is inserted, so no row, worker or persisted record remains. An unnamed
  create takes the lowest free `Untitled N` over the same comparison, so an explicit `untitled 2`
  holds that slot. Deleting an Agent releases its name. A member is never renamed by a command:
  its name belongs to the team's manifest, so the gate is consulted for a member only when the
  team command creates one (`ensure_agent_name_available_in` scoped to the team). While a
  progressive restore is in progress, create and rename are refused (`Agents are still restoring;
  please retry`) because only a subset of the namespace is visible; the empty-MEM bootstrap calls
  `create_session` directly and is not subject to that gate. The restoring period ends only after
  the scan completed (`finish_session_restore`): a failed scan is fail closed — the period stays
  on, nothing is announced, and the next start scans again; a complete scan whose default Agent
  cannot be created is diagnosed and still ends the period with an empty workspace, so the user's
  own create reports the real failure instead of being refused forever. Legacy duplicates on disk
  are disambiguated once at restore (`disambiguate_stored_agent_names`), among independent Agents
  only: the newest keeps the name, older ones get ` 2`, ` 3`, … skipping slots other independent
  Agents already hold, and the result is persisted, so a second restart is stable. A replacement
  Worker never rewrites its Agent's name (`attach_worker_to_session_context` ignores
  `display_name`): the name belongs to the Agent row, not to the worker. Rollback of any failed
  mutation (`restore_previous_session`) restores the mutation's snapshot only for an Agent that
  still exists and keeps the name it has now — the name is the gate's, not the mutation's — so a
  concurrent rename is never undone into a duplicate and a deleted Agent is never resurrected. An
  Agent whose persistence fails after admission is discarded whole (`discard_unpersisted_session`:
  workers shut down, row removed), releasing its name. The shell mode is outside this rule: it
  owns one fixed Agent (`shell_default` / `ShellSession`) and never renames or creates another.

- `src/server/file_preview/` is the read-only workspace preview component. `detect.rs` only chooses a view from
  extension/type and never widens access; `reader.rs` owns the page shell and source view; `code.rs` shares
  syntect highlighting; `markdown.rs`, `csv.rs` and `html.rs` are rich views behind the same ticket,
  path and render slots. HTML is parsed and allowlisted, never served directly; only its reader CSP accepts
  Host-generated data images. `html_images.rs` may read bounded regular PNG/JPEG/SVG descendants of the
  canonical document parent within the existing authorized roots, without following links. This does not
  extend the ticket to another HTTP resource. `html_art.rs` produces bounded SVG raster output without
  resource resolvers and uses Core's bundled Mermaid renderer without publication. Renderers do not touch
  tickets, routing or the network; HTML document limits fall back to source, individual image/diagram
  failures to alt text or inline diagram source.

- `src/scope_isolation.rs` owns the startup-only decision to re-exec the current process into a
  private systemd user scope before any process-wide state is initialized. It never manages other
  processes, and a failed relocation falls back to the current scope with a visible warning.

- Product HTTP lifecycle, local port selection, explicit public-bind policy, per-process access
  tokens, authenticated product handlers, snapshot construction, and mapping decoded browser
  commands to Session/Core operations. Fixed HTTP/WebSocket paths and method placement, request
  bounds, static fallback routing, generic WebSocket framing, bounded JSON wire I/O, same-origin
  validation, and browser-safe transport headers live in `bridges/http_websocket`. The Application
  injects handlers and state into that route composition; it must not recreate the route table.
- Target-specific host-process lifecycle adapters under `src/os/`: Unix owns
  SIGINT/SIGTERM/SIGHUP streams and parent-shell detection; Windows owns
  Ctrl+C monitoring and PID-reuse-safe launcher-process detection through the
  Core Platform process APIs. Shared Web lifecycle semantics remain in
  `server.rs`.
- Platform-backed secure random generation and diagnostic file leases. Web owns
  access-token and single-instance policy, while `core/platform` owns OS random,
  permissions, sharing, and lock primitives.
- Session worker orchestration and browser-facing snapshots. Preserve the
  original `created_at_ms` across metadata saves, even with no turns. When
  hello omits turns for size, project `omitted_turn_activity_at_ms` from the
  latest turn's timestamps. This is distinct from the view-focus LRU used for
  transport priority. Neither field determines execution or manual ordering.
- HTTP/WebSocket Bridge projection delivery that converts Core projection changes into
  revisioned, self-sufficient browser snapshots/updates while preserving Core
  Turn identity, input admission, activity, and immutable outcome exactly. The
  Bridge may add transport metadata but may not reinterpret lifecycle.
- Web-specific one-shot command correlation, bounded process-local command
  deduplication, bounded NextTurnIntent FIFO, projection revision, event
  sequence, reconnect baseline, and MEM barrier.
  These are reusable adapter patterns for future asynchronous Interfaces, but they
  are not Core business state and must not be required by a direct Shell/native
  binding.
- Per-session runtime-profile collection and safe projection. The host copies
  global defaults when a Session is created, keeps secrets server-side, and
  gives every context/worker belonging to that Session the same profile. The
  effective allowlisted runtime environment is cached in the core Session
  store and updated immediately after supported runtime configuration changes;
  explicit launch options retain precedence. Browser snapshots and topics must
  use the redacted projection and never include the cached API key. The host
  does not reinterpret model API or response protocol semantics.
- Model service-incomplete startup for browser configurability. The host may hold an
  empty API key while serving the UI and restoring history, but it must validate
  the selected Session before creating a user turn or ToolGen turn. This Web
  draft state must not weaken Shell startup or model service-call validation.
- Static asset serving and browser transport backpressure/reconnect behavior.
  Browser commands enter a bounded, ordered queue and execute on the blocking
  pool; filesystem/session work must never stop the WebSocket loop from
  forwarding core topics. Queue overflow is rejected explicitly rather than
  growing memory without bound.
- Bounded live mutation handling. Browser mutations may carry a correlation
  `command_id`; the Host keeps only a fixed-capacity process-local dedup cache
  and returns correlated `accepted`, `committed`, or `rejected`
  acknowledgements on the live connection. Terminal records may be evicted;
  if every slot is still accepted, new IDs are explicitly rejected rather than
  growing memory. The Host does not create a per-command ledger or
  `web_command_dedup.json`. Same-Session mutations are FIFO across sockets,
  independent Sessions may execute in parallel, and global mutations exclude
  Session mutations through the global barrier. Workers must enter their FIFO
  lane **before** acquiring either side of that barrier. Different sockets can
  reach a worker out of ticket order; a waiting ticket must not exclude its
  predecessor. Recheck the MEM epoch under the barrier before dispatch.
- Ordered semantic event delivery. After authoritative state is persisted,
  mutations and Core topics enter one in-memory linearization point that assigns
  `event_seq` and broadcasts the envelope without filesystem I/O. WebSocket
  handlers subscribe before taking a snapshot; every `hello` establishes a new
  snapshot baseline. A sequence gap or broadcast lag reloads a full snapshot
  instead of replaying disk history. Request-scoped queries, acknowledgements,
  validation errors, and secret reveals remain direct. A permanently oversized
  history record returns `turn_history_page_failed` with the request coordinates
  for opted-in clients; older callers retain their original error contract. Memory-space switching
  changes Session state and the per-MEM Web instance lease under one epoch
  barrier, resets the bounded process-local dedup cache, and prevents old
  accepted work from executing in the new space.
- Restart progress and partial snapshots keep the first timeline available.
  Background rows can defer turns with `turns_omitted`, preserving messages,
  activity hints and the direct `session_turns_load` path. The final Hello
  reinstates the normal working-first/LRU budget. Fold the complete history
  into turn evidence before selecting and projecting the bounded event tail.
- Per-session browser upload storage and attachment metadata. Uploaded bytes
  remain host-local; the host only contributes their paths as session context.
- Atomic, single-use persistence of Core-owned dynamic prompt-context snapshots
  during graceful runtime handoff. The Host stores/restores the opaque compound
  snapshot and consumes it before import so a crash cannot replay an old
  generation. Core defines whether a snapshot is empty; the Host must not drop
  Native exchanges, memo state, or pending notices by inspecting text deltas.
  A worker that cannot answer within the bounded shutdown wait is reported as
  an expected skip and never fails the shutdown; its invalidated snapshot is
  not resurrected. Errors raised after the server has served carry
  `SHUTDOWN_PHASE_ERROR_PREFIX` and are reported as shutdown errors, not as
  startup failures.
- Memory-space-scoped Worker Role library ownership. Roles and Role groups are
  shared by every Session in the active memory space, persisted atomically
  outside individual Session directories, and projected into snapshots and
  Session views. Role/group mutations and ordering are global mutations.
  During restore, legacy per-Session `worker_roles.json` arrays are merged by
  case-insensitive name; distinct ID collisions receive new IDs. Turn history
  continues to store immutable Role snapshots so past prompts remain readable.
- MEM-owned System settings such as the validated per-tool model-visible result budget. The Host persists the exact allowed value, projects it in snapshots/events, applies it to new Core workers, and queues updates for existing workers without moving the actual result-envelope gate out of Core.
- Host-only settings and UI command validation.
- `timem self` dispatches before Host startup. Live reads project only safe fields; writes recheck the reviewed snapshot under the private command barrier. A child cannot select its MEM or rebind its caller. Endpoint switches can name a target the Host resolves; see [the endpoint adapter](#endpoint-authoring-adapter) for when a separate confirmation is required.
- `main.rs` dispatches `timem diagram` to the compiled Skill CLI before starting any Host or acquiring a MEM lock. The product ships one executable; no PATH lookup, script installation or additional service. Standalone help works without a Session; operations require a live foreground capability.
- Build embeds the local diagram worker as a trusted renderer program for AgentCore. Host correlates automatic `core.diagram.review` render-probe replies (only `confirmed`/`render_failed`, never a user decision or always-allow) to active worker requests; the Session waits at most `RENDER_PROBE_TIMEOUT` so a shell or disconnected browser cannot park the worker. The draft probe and result are transient. `GET /api/artifact` authenticates the request, checks the Session and reads only a published artifact via Core off the async executor. Return JSON, never active HTML or SVG.
- `server/skills.rs` adapts authenticated Skill commands to Session operations, resolves current Host Sessions and returns previews/target excerpts only to the requester. Built-in and user defaults are addressed without a Session. Initialize independent Skill selections before Session publication, including legacy restore. Default mutations use the global barrier after restore. `apply_all` and `reload_apply` resolve bounded authoritative current-MEM targets, never a page or a client list. Reload uses the global mutation barrier and refuses during restore; only active eligible recipients are considered. A reload preview is request-only and not replayed. Reload broadcasts `skills_changed` only for committed updates; the primary worker also maps the private actual-load drift topic to current-Session invalidation. Neither event sends Skill content or starts work. `share_group` resolves the source Session's group members on the Host (same group id, ungrouped → none), merges into every member under the global barrier, and broadcasts `skills_changed` only to members that may have changed; the report carries counts only.
- MCP configuration projection and Session enablement routing. Server
  definitions are persisted in the active mem, secrets remain server-side and
  are redacted in browser snapshots, and each Session carries its own enabled
  server-id set. Each definition also carries a MEM-level `default_enabled`
  flag (separate from `enabled`, which gates whether the definition can be
  used at all). A Session created after the default layer records
  `mcp_selection_customized=false` and follows the default; its first own
  toggle (including turning the last server off) makes it independent. Stored
  files without the field are legacy Sessions that keep their list and are
  never rewritten. Default toggles run under the global barrier, rewrite only
  following Sessions, and are announced with `mcp_defaults_changed`; never
  reuse `mcp_updated` for this, because clients prune ids on that event.
  `mcp_session_share_group` unions the source Session's enabled ids into each
  other member of the same explicit group. Only actual additions make a peer
  independent. Send only the count (including zero) to the requester as a
  correlated `mcp_group_share_result`; broadcast the new selection and ownership
  together via `mcp_updated`. The default flag never invalidates the connection
  cache. UI changes advance a Session-local desired revision. Worker
  creation, Session restore, and new-turn submission must not wait on external
  MCP I/O: they apply only an exact connected tool cache and schedule missing
  discovery on a deduplicated background task. Successful discovery advances a
  new desired revision for the following new-turn boundary; failure updates
  connection status without blocking agent work. The current Agent's `timem
  self mcp` add/toggle is a separate scoped path: it checks the live primary
  Core Turn and original local submission, revalidates the private preview,
  persists the selection and publishes the committed change without a separate
  configuration confirmation. New definitions are not defaults for other
  Agents. After commit the Host may stage an exact connected snapshot for Core
  to use at the next model request, without marking the pending new-Turn
  sync consumed. The Host does not parse MCP tool arguments or execute MCP
  tool calls itself. `timem self skill toggle` uses the same local Turn scope
  and publishes only a committed ordinary Skill change. Endpoint and timer
  confirmation rules are unchanged.
- `server/work_diagrams.rs` preserves the order of `core.diagram.published` IDs
  and inline diagrams. Protect up to twelve publications (or legacy confirmations)
  inside the event tail. Collect direct closed diagram fences only from public
  intermediate model Markdown before history preview trimming. The ordered,
  bounded `work_diagrams` projection travels on the Turn and terminal outcome.
  It stores no separate history, grants no permission to render SVG, and
  does not parse private reasoning, tools or final answers.
- Fold file changes before trimming events. Deliver the bounded `file_changes`
  on both the Turn snapshot and its terminal outcome, including an empty `edits`
  list after a revert. Completion does not require a final model response topic.
- Session-scoped ToolGen commands and ToolRepo projections. The Web host may
  start ToolGen manually for an exact completed turn, attach optional user
  guidance, list/search/detail/rename tools, and request opening a validated
  tool directory in a terminal. It must route these operations by Session and
  forward `core.toolgen` lifecycle data without moving repository validation or
  retrospective model logic out of `agent_core`.

A Web Session is the configuration ownership boundary and contains explicit
`contexts[]` and `workers[]` registries. All workers in the Session inherit its
server-side environment/profile. A Context owns prompt/workspace state such as
cwd and references its workers. A Worker belongs to exactly one Session and one
Context, may reference a parent worker, and owns one core execution loop. The
current Web UI creates one default Context and primary Worker, while the host
creation path can attach child workers to new contexts without moving profile
ownership down to a worker. A different Session may use a different profile.
One Context currently has exactly one worker; subtask concurrency is created as
a new Context plus a new Worker so mutable prompt state cannot fork silently.
Session credentials are server-owned. Web may replace or clear the API key for
an idle Session, persist it in the owner-protected core Session index, and
update every worker before the next turn. Browser snapshots and broadcast
topics expose only `api_key_configured`; they must never serialize the key.
Credential mutation during an active turn is rejected.
An authenticated browser may explicitly reveal a Session API key or sensitive
MCP map values for editing. Such plaintext is a direct reply to the requesting
WebSocket only: it must not enter broadcast events, snapshots, prompt context,
history, activity, or audit. The browser must discard the reply after closing
the editor, changing Session/mem, reconnecting, or saving.

The custom System prompt is persisted with Session metadata and projected to
that Session’s current and newly created Workers. The editor reads and saves
with requester-only results (no snapshot or replay payload); the Host rejects
a save if its previously read text no longer matches.

A team (`SessionGroup`) carries a team-wide System prompt. The on-disk record
(`session_groups.rs::StoredSessionGroup`) holds the text; the wire shape
(`SessionGroupSummary`) is identity plus `has_system_prompt` only, so
snapshots, `session_groups_updated` broadcasts and replays never carry any
team's text, and a prompt arriving inside a generic group command is ignored.
Only `session_group_system_prompt_get/update` read or write it: requester-only
direct results, `previous` optimistic concurrency checked under the MEM lock,
Core validation (size, boundary markers) with no silent truncation. After a
save the Host re-projects through `sync_team_rosters`, which pushes both the
roster and the team prompt to every listed member's primary worker; every
membership change (move, rename, delete, bind, restore) already goes through
it, so a moved member never keeps the old team's prompt.

The roster block (`session_teams.rs::render_resident_team`) is the team name
and every active member as `role-index (mailbox)`, the reading Session's own
line marked `(you)` so each `Worker-N` knows which one it is, and nothing
else: no lead mark, no collaboration sentence, no guide name. `resident_team_for`
returns the roster with a separate, Host-validated self-membership: an active
confirmed built-in role or a confirmed member of a team-defined role.
`sync_team_rosters` sends both to Core via `SessionTeamUpdated { team, membership }`.
Unknown, unconfirmed, or absent self membership gives no role guidance, even
if an existing roster can still be shown. Core owns the wording: the unchanged
four-role introduction precedes the roster; the runtime guidance slot begins
with lead guidance, common member guidance plus a built-in specialization,
or common guidance alone for a custom member. No private role or Agent
records are retrieved for this guidance, and no permissions change. Custom
duties are still roster data. The existing mailbox reminder policy and the
separate stored built-in role prompt are unchanged. Team guidance does not
use an About Me guide or require the skill's configuration path.
The external-reception pointer is Core's as well
(`EXTERNAL_RECEPTION_GUIDE_POINTER`), rendered from the Host's channel
projection; the Host never edits resident slots from messages.

Core topic routing is keyed by the cross-language scope tuple
`session_id/context_id/worker_id` plus the authoritative Core `TurnToken`.
Session-level commands currently target the primary worker. A child worker
finishing must not finish the primary chat turn. Session lifecycle state comes
from the Core Turn projection; the Host must not derive it from worker counts,
topic arrival order, or whichever worker event arrived last. The session
snapshot serializes the same bounded, versioned Core projection used for live
delivery, even when its timeline is omitted. Stop routing discards queued non-stopping active updates so they cannot restore
a working state during cancellation; Core still publishes Stop and terminal.

Only the primary worker has a user-facing chat channel. Child-worker free talk,
actions, and requests are rendered inside the primary Session turn. For a
request that needs a user decision, `worker_id` is a private routing return
address: the host records the approval in the primary chat flow and relays the
structured `TopicReply` to the requesting child worker. It must not create a
second child-worker chat surface or send every reply to the primary worker.
Creating a child worker is an internal implementation choice for a subtask; it
must not emit `session_created`, add a sidebar Session, or otherwise ask the
user to manage runtime scheduling topology.

Task cancellation is Session-wide: the host forwards the user's Stop action to
every current worker so internal subtasks cannot outlive the cancelled primary
task. A later user turn is submitted only to the primary worker; old child
workers are not resumed or broadcast the new input.

Ordinary Send during an Active Turn is always a separate next-turn intent. Only
an explicit supplement command may target the current `TurnToken`. Core may
accept it into pending input, but only a sealed, already-sent `PromptCut` proves
that the current Turn consumed it. On terminal commit, the Pod atomically takes
over every accepted-but-unconsumed task command, including its attachments, as
a next-turn intent under the same command ownership rather than dropping it,
asking the browser to issue a second command, or appending it after the final
answer. Per Session, these intents form a bounded FIFO ordered by Host `enqueue_seq`
and deduplicated by `command_id`; only its head may enter Core. The Host
atomically persists the Session-owned FIFO. A Host/Core process restart is a
hard execution boundary: queued items and the user's auto-send preference remain
visible, but any in-flight dispatch reservation and continuation grant are
cleared. Startup must not automatically redrive a queued item or call Core from
an old interrupted Turn record; later execution requires a new authoritative
continuation grant or an explicit queue command. Each dispatched intent receives
a fresh token and starts at model round one. Decision replies,
ToolGen guidance, and settings mutations retain their own typed commands and
must never be silently converted as late supplements.

A mail supplement still queued when its busy Turn finishes is re-submitted by the Host as its own Turn (`submit_unconsumed_supplement_handoff`) with the typed `mail_card` copied from `UnconsumedSupplement` onto `WebTurnUserEntry` and persisted through `append_chat_history_message_with_card`, so the replayed entry keeps the same sender and recipients as the live delivery. The card is never inferred from the body text, matched by `command_id` or kept in a side ledger. In a batch mixed with real user input the batch stays on the user channel (`WebChatMessage` kind unset, entries keep `task`/`supplement` and their order), except that an entry whose supplement is a system input carrying a typed card gets the `mailbox` kind, because the Interface renders a mail card only for that kind; a card-less system supplement (timer fire) is not promoted.

It must not contain:

- A second Turn lifecycle state machine. The Host/Pod may manage command delivery,
  MEM barriers, projection revisions, snapshots, and timeline assembly, but only
  Core may create/stop/finish the authoritative Active Turn. Transport caches,
  command queues, event channels, and pending ownership collections must remain
  hard-bounded; exhaustion is an explicit error, never silent growth.
- Web-only lifecycle semantics that another host would have to duplicate. If a
  rule decides whether a Turn exists, accepts input, stops, finishes, or owns an
  outcome, it belongs in Core. This module only adapts that rule to reliable Web
  delivery and browser-facing projection.
- Model API wire formatting or HTTP execution, prompt assembly, memory semantics,
  tool argument parsing, MCP protocol execution, or other tool execution.
- React layout, CSS, browser state reducers, or user-facing visual policy. Those
  belong in `interfaces/web`.
- Natural-language reinterpretation of core topics. UI receives semantic topic
  payloads and decides presentation.


## Dependency direction

- This application may depend inward on `core/*`, `bridges/*`, and `interfaces/*` to assemble a product.
- Core, Bridges, and Interfaces must never depend back on `applications/timem`.
- Product wiring belongs here; reusable synchronous Rust access belongs in
  `bridges/in_process`, and reconnectable HTTP/WebSocket transport belongs in
  `bridges/http_websocket`.
- Do not recreate a `timem_web` Cargo package or top-level `timem_web/` directory. Command
  compatibility, when required, belongs only in installer-created `timem-web` links or shims.
- Do not create placeholder desktop or FFI modules. Add `interfaces/desktop`,
  `applications/timem_desktop`, `bridges/native_ffi`, or `bridges/ipc` only with a real consumer and
  implemented behavior. A same-process Rust desktop Interface should use `bridges/in_process`; a
  cross-language same-process client may justify `native_ffi`; a separate process may justify IPC.

### Model endpoint binding

Hosts advertising `supports_session_create_endpoint` accept an optional
`session_create.model_endpoint_id`. Resolve it in the current MEM before creating
the Session. Its one-entry chain must be effective for the first worker, stored
Session and `session_created` projection. Reject unknown IDs and combinations
with nonempty `env`; when the ID is omitted, preserve Host defaults and legacy
`env` handling. Clients never need the saved endpoint secrets to bind it.

The Host projects the Session's durable model endpoint ID, not a browser-inferred
configuration match. An explicit Agent chain edit reserves worker delivery,
then replaces Session metadata, then publishes the complete route to the
Worker. A rejected save never exposes the candidate. If replacement is visible
but directory sync fails, the Host activates the committed route and reports a
durability warning with a recovery action. A healthy request is not interrupted;
Core can adopt a newly eligible route within the same round after a quota error.
An explicit choice that changes the first member also marks one shared, one-shot
attempt intent on that primary config only; no standby, durable binding, catalog
refresh, availability probe, or standby-only edit creates or renews it. It stays
with the first choice across refreshes until a real model dispatch consumes it.
Before dispatch, a newer committed batch (same first with new settings, another
choice, unbind, or deletion) supersedes an unspent pick. Background refreshes
carry the route generation they observed and are discarded if a newer commit won;
they cannot roll back a manual choice. Retry and cooldown filtering remain Core's
policy; a transient failure must not exhaust standbys or revive a quota-exhausted
route through an ordinary refresh.
Shared catalog edits do not bind an unbound Agent. Deleted endpoints fail closed.
Legacy migration requires a unique full configuration match, including
secrets and reasoning policy. The Host also persists the endpoint's Function calling preference
and any Core-produced negative capability probe. A probe record is injected, replaced, or cleared
only when its complete secret-free Core identity matches the currently bound endpoint, protocol,
normalized base URL, model, and relevant reasoning options. Persistence must validate both the
Session runtime snapshot that emitted the event and, while holding the MEM lock, an identity rebuilt
from the current durable endpoint. A late event is discarded if either identity has drifted, so an
endpoint edit cannot be overwritten by an older probe result. The per-endpoint
"allow automatic adjustment" switch (`StoredSession.endpoint_reasoning_auto_adjust`,
which only records explicit opt-outs: absent = on) is projected onto the live config as
`InteractionConfig.reasoning_auto_adjust` next to the session reasoning override,
and is sent as `session_endpoint_reasoning_auto_adjust_update`. Only explicit selections use `update_session_endpoint_reasoning_effort`.
The Host resolves compatible endpoint-specific pins before the legacy Agent
preference, then the shared endpoint policy. Empty effort clears the pin.
Input limits must fit the selected catalog model and output reservation;
incompatible saved preferences are retained but skipped. A preference edit
refreshes the route batch without changing the active member or the durable
first choice. A worker lifecycle sample cannot replace a bound input limit.
Each active-endpoint selection advances the runtime-only selection revision,
even if the default is unchanged. Core projects temporary `reason_effort`
changes on the active Turn, not into stored preferences or a second Host cache.
A committed failover batch has a separate runtime-only monotonic revision.
Only a primary worker's `switched` for that batch and a member of that route
may select a standby. Keep bounded display/effort views (no keys or request
fields) of those configs for the profile and `self get`. Do not re-read a
mutable shared definition to decide the live model. A switch never reorders
or persists the preference chain. Image admission for later supplements uses
the same active route’s catalog facts. Changing the active auto-adjust switch
invalidates the previous selection projection just like manual selection.
The Host may project exact catalog
knowledge or an unknown value into Core, but it must not classify provider failures or invent a
capability result.

### Embedded Web build artifacts

`build.rs` embeds the tracked `interfaces/web/dist` assets. Generated source must
resolve original assets with compile-time `CARGO_MANIFEST_DIR`, not absolute paths
from the worktree that ran the build script. Precompressed gzip files belong under
Cargo `OUT_DIR/web-gzip` and are referenced through compile-time `OUT_DIR`; they
must not depend on system temporary files surviving until a later compilation.
`tests/embedded_assets_tests.rs` guards these paths and verifies the embedded HTML
and its gzip representation against the current dist.

### Prompt-context restart handoff

A shutdown prompt snapshot is a bounded, single-use handoff, not a durable live
checkpoint. Restore invalidates the file before importing it; abrupt termination
then resumes without dynamic context rather than resurrecting pre-compaction
history. Raw chat history is unaffected. Graceful shutdown exports only the
Session's registered primary worker (the same owner used by restore), invalidates
any previous snapshot before export, and reports export/write failures. Missing,
oversized, or failed replacement snapshots must never silently reuse older state.

### 模型白名单接入
Web host 持久化接入点 catalog_id，公开 Core 的 model_catalog 投影，保存时调用 Core 准入检查，并向会话配置传递绑定。界面负责展示、交互和提前提示，不作为约束的唯一执行点。


### Endpoint authoring adapter

`server/endpoint_authoring.rs` handles the private Worker event for the selected built-in timem-aboutme skill. It resolves the live MEM under the command mutation barrier, accepts only the active primary Worker, and runs the same endpoint normalization, store, report and binding refresh as the settings command. Read operations redact secrets; revision checks run again after single-use confirmation. AI saves never run deployment commands or invoke the save-time availability probe. `Command::ToggleSkill` is the ordinary-Skill write of the same channel: the preview `cwd` must equal the Host-owned session cwd and the previewed `path`/`enabled` must still match the live self catalog, otherwise `skill_stale`; the write then goes through the same `skills::execute` authority as the Skill panel (builtins stay `skill_builtin_managed`), publishes `SkillsChanged`, and reports `effective: next_turn`.

The private `self endpoint use … --agent <mailbox-id>` preview resolves only
an exact local mailbox identity, not a display name. The authenticated actor
cannot choose its own identity or role. The Host derives the relation from
live team manifests and returns the target's current route and candidate
reasoning state together. Self and a verified same-team built-in Admin act
directly; other active identities require the existing one-time approval.
The write rechecks both identities and memberships, the target's route and
the candidate revision and override under the mutation barrier. It reuses the
normal atomic single-route commit and runtime projection, without starting a
Turn or delivering mail to the target.

### Endpoint Base64 sharing adapter

`server/model_endpoint_share.rs` owns the versioned `timem.endpoint` v1 wire
adapter, category filtering and bounded Base64 parsing (256 KiB). It reuses the
existing Host endpoint store and Core-backed configuration validation rather
than introducing browser-side persistence or model policy. Imports always add a
new ID, resolve name collisions and persist under one memory lock before
publishing the redacted endpoint projection. Missing basic configuration is a
fragment, not a valid new endpoint. API keys, headers and private CA are exported
only on explicit personal-category selection. Custom fields and URLs can also
contain secrets; Base64 is encoding, not encryption. Export responses are direct
to the requesting authenticated socket, excluded from semantic replay and
command-result caches. No payload is written to command tracing.

The Host retains a rolling 2,000-event window per live Web turn, including
transient output. Published diagram evidence shares that budget. Trimming
follows summary folding and never replaces history persistence or changes
Core state. Detached terminal snapshots retain the smaller 40-event window.

### Web Host self-upgrade

`server/self_upgrade.rs` owns one process-local operation. Before binding, the Host
claims Checking and schedules a read-only release lookup. Explicit check/apply
requests reuse the same gate (202 claimed, 409 busy). Only authenticated apply
can install; it verifies the archive digest and staged executable, then starts
the replacement with the original launch flags and bound port. The child
consumes restart credentials before starting threads, validates public access,
and reports its PID and version before opening MEM. A failed launch or handshake
restores the backup and leaves the old listener active; rollback errors are explicit.
`pending_restart` is transient: the Host signals `restart_notify` without a second
click. After graceful shutdown, `lib.rs` drops the runtime and workspace lock
before releasing the waiting child. A later bind or MEM failure is not covered
by automatic rollback. The old `/restart` route remains gated on pending restart.

### General HTTP file input

Explicit General access and a separate default-off file grant are both required. The Host binds a request to the current in-memory grant before reading its body, revalidates it at admission and stages bounded PNG or UTF-8 files outside local drafts. It passes each image with its request revocation handle to Session. Closing a turn removes staged files. Managed requests cannot attach files; file replies are not supported.
