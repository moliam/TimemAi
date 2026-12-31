# agent_core module boundary

`agent_core` is the reusable, UI-neutral Timem runtime. It owns agent state,
prompt/context management, model service payload/transport, capability
registration, tool execution coordination, memory access, retry policy, and the
authoritative semantic contracts consumed by every Shell, Web, iOS, desktop, or
future host. A new UI shell should adapt these contracts, not fork the agent
loop or reconstruct Turn lifecycle from events.

Before changing this module, also read the repository-level `AGENTS.md`.
Also read `docs/turn-state-projection-architecture.md` for the shared Core, Bridge, Interface, and lifecycle boundary.

**Start here:** [`src/session_runtime.rs`](src/session_runtime.rs) runs Turns;
[`src/host.rs`](src/host.rs) defines the topic/reply boundary. Model-facing tool changes
start at the paired [manifest and executor](../../resources/capabilities/tools).
For local command admission, start with `cargo test --locked -p agent_core --lib session_turn_local_command_runs_without_approval_and_finishes_with_audit`.

## Belongs here

- Session-store Feishu binding persistence owns the additive private-default `FeishuScope` — `private_only`, one exact group (`private_and_group`, the shape every Host reads) or a canonical list of 2–200 exact group IDs (`private_and_groups`: sorted, deduplicated on read, duplicates/malformed refused) — and distinguishes audience authority (profile, App ID, exact group ID set; order-insensitive) from display metadata (`group_name` / `group_names`, bounded separately from the 16 KiB authority budget, never authority). No wildcard variant exists. A changed audience drops reconnect intent; Host owns verification and listener behavior.

- Core validates the session-specific user System suffix and appends it literally
  inside the System boundary. It does not belong to dynamic prompt history or
  context snapshots.
- Prompt section order is protocol (2026-12-26, user requirement). The static
  prompt is the base prompt only: template, tool catalog, response protocol,
  then the native completion trailer, which must stay the LAST sentence of
  the static prompt (the cache planner and request-boundary re-renderers
  recognise a trailer only as a suffix; never insert a custom section into
  the static prompt after it). The additional system prompts are
  NOT part of the static prompt: they open the Resident area as its first
  sections. Render only nonempty slots, each with one `RESIDENT DELTA: <name>`
  heading directly followed by its body. Role markers belong to dynamic deltas.
  `PROMPT_RESIDENT_SLOT_IDS` and `RESIDENT_SLOTS` start in this order:
  `resident_user_prompt` (`set_user_system_prompt`), `resident_team_prompt`
  (`set_team_system_prompt`, Host-projected and never persisted by Core),
  `resident_team` (roster), `resident_runtime_guidance` (the member's built-in
  role wording, then Core guidance from `set_external_reply_guidance`),
  `resident_role_prompt` (`set_role_system_prompt`: the role text given once
  when the team was built, Host-projected and never persisted by Core; it adds
  to the role's built-in wording and renders only while the Session holds a
  role of its own — without one nothing is rendered and `update_session_team`
  drops the text), `resident_work`, `resident_skills`, `resident_work_file`.
  All three prompt sources share the 8 KiB validation and blank normalisation
  of `validate_user_system_prompt`; none merges into or overrides another.
  Position grants no permission to override the base prompt.

- Both compaction strategies share `CheckpointResidents`. Runtime restatements
  follow the checkpoint, outside shrinkable/exported history. A native record
  covers every dynamic boundary, including tool-only batches with no slices.
  Responses replaces only the checkpoint with its opaque item, not the resident
  suffix. Incompatible endpoints must still be able to restore the original history.
- Protocol-neutral runtime data structures and algorithms.
- `fixed_settings` owns per-file reconciliation for small, closed Timem JSON settings. New fixed settings should use `FixedSchema` with complete serialized defaults (including null), validation and a positive schema version. Bump the version for key, default policy or semantic changes; keep explicit aliases for renames and migrate changed meanings deliberately. Never apply unknown-key removal to user registries, credentials, histories or extension maps. Callers own write exclusion and mark explicit choices even if equal to defaults.
- `command_output` owns bounded retention and post-exit drain policy for finite command bindings and tool self-tests. Platform owns interruptible pipe reads; capture deadlines do not establish descendant ownership. Finite command bindings drain output before nonblocking stdin delivery and apply one execution deadline to input backpressure and process waiting. Input setup, write failure, or exit before complete delivery cannot be reported as success; no detached writer thread is created. Command-binding timeouts and input failures retain bounded captured stdout/stderr when available, or report capture failure separately, without replacing the timeout outcome or extending execution deadlines.
- The authoritative per-Session Turn Gate and minimal Turn reducer: durable
  `TurnId`, monotonic `TurnEpoch`, exact `TurnToken` validation, Active-Turn
  ownership, stop intent, immutable terminal outcome, and rejection of stale or
  late worker/model/tool events. Worker activity and topic state are subordinate
  facts and must never create or revive a Turn.
- The authoritative, UI-neutral Core Turn projection contract. Core exposes
  current Active Turn identity, input admission, activity, stop intent, immutable
  outcome, worker scope, and structured requests/replies without terminal,
  browser, Swift, React, transport, or layout assumptions. All hosts must obtain
  lifecycle truth from this contract. A host may cache or repackage the
  projection, but cannot derive a competing lifecycle from topic order, worker
  counts, or local command state. A formal-request quota rejection sets the
  waiting-model rate-limit flag for that Turn; it stays set across backoff and
  an unanswered retry on the same endpoint. Success, a non-quota response,
  dispatch on a new route, or Stop clears it. Repeated identical failures
  produce no new projection; finished Turns have no active-request state.
- Only formal model dispatch consumes the Host's shared, one-shot explicit
  primary selection. It can supersede a retryable failure, backoff, or an
  unsent retry route, even if cooled or quota-exhausted this round. Probes,
  cancelled preparations and same-selection refreshes do not spend or renew
  it. Recheck at dispatch: a newer batch can edit or revoke an unsent pick.
  A transient failure does not exhaust standbys; an ordinary refresh cannot
  revive quota failures on a later transient failover. Chain reloads share a
  round-local bound independent of the number of distinct quota failures.
  A newer batch for the same endpoint refreshes the retry in place only at
  formal dispatch (after backoff) or before taking a standby at a final strike.
  Metadata-only and standby edits do not rebuild the active request. A changed
  active request reassembles tools and reasoning without resetting strikes,
  retry budget or rate-limit state. Request downgrades survive only for the
  same provider, model and protocol. Refreshes have a separate round-local
  bound. Ordinary refreshes cannot restore traversed, cooled or exhausted
  candidates. An explicit pick may start a new traversal.
- A stable host-adapter surface for both deployment shapes: a simple synchronous
  host may call Core and render the projection directly; an asynchronous,
  reconnectable, or remote UI may place a reconnectable Bridge in front of
  Core to add snapshots, revisions, reliable command delivery, and transport
  sequencing. Those delivery mechanisms remain outside Core and must not alter
  Core Turn semantics.
- Model request/response adapters and cache planning. Provider-facing tool
  schemas are rendered through a dedicated protocol-dialect module rather than
  mutated in the capability registry or assembled ad hoc in hosts. The executor
  always validates against the original registered schema; compatibility
  renderers may only transform the model-facing copy.
- Model API wire-request planning and transport, including endpoint, headers,
  payload shape, cache-control fields, structured-output fields, HTTP execution,
  response parsing, and audit redaction metadata. `llm_request` audit events
  include the redacted body only when the host enabled `--debug` via
  `configure_audit_storage`; otherwise they record `body_bytes` only, so
  prompts never land in the production audit trail. Hosts should not rebuild
  model API protocol details, execute model HTTP, or reinterpret model HTTP
  response semantics.
- Native HTTP uses a cached current-thread runtime and connection pool. Transport
  errors, cancellation, and incomplete/invalid streams retire that runtime and
  cancel its async connection tasks before returning, so rejected bodies cannot
  leave unread sockets retained while the runtime is idle. Successful complete
  responses retain keep-alive reuse; a subsequent request rebuilds a retired
  transport. Shutdown does not wait for already-running blocking DNS work.
- Model retry policy, retry decision data, and model-call outcome accounting.
  Model service I/O belongs behind the core/model service boundary. Hosts may surface
  waiting/cancellation UX, but should not redefine retryability or retry
  metadata.
  After a formal request receives a quota error, Core checks the latest
  committed Session route at the existing retry/cancellation checkpoints. A
  meaningful eligible change can retry the same round without redoing tools;
  exhausted and cooling endpoints cannot accelerate that retry. No unrelated
  in-flight request is interrupted.
- Native function-call capability negotiation. Core owns the strict endpoint/model identity,
  process cache, persisted-result validation, probe request and result classification, periodic
  re-probe of durable negative results, and `core.model.capability_negotiation` topics. Only an
  explicit provider rejection of native/function tools may become a durable unsupported result;
  authentication, rate limiting, cancellation, transport/5xx/generic errors, and successful
  responses without the requested probe calls remain inconclusive and keep the Native path.
  Formal model-request failures are not capability evidence and must not trigger an Inline
  fallback. Hosts may supply catalog knowledge and persist/clear exact Core records, but must not
  reinterpret these semantics.
- Capability and tool registries, including validation data loaded from
  resources.
- MCP client transport, server discovery, namespaced dynamic tool registration,
  and `tools/call` execution. The response-protocol parser remains generic: it
  parses the registered action name and JSON arguments, while the MCP server is
  authoritative for its full JSON Schema validation. MCP failures are bounded
  action evidence, never response-protocol repair; failed transports are evicted
  so a late response or dead connection cannot contaminate later calls. Current
  MCP definitions come from the capability registry on every request: Native
  mode sends them through provider API tools, while Inline mode renders one
  request-level current-capabilities section outside prompt deltas. Historical
  `mcp_capability_catalog` slices are suppressed during restore so stale schemas
  cannot compete with current registry state. Applying a host-requested MCP
  update compares complete tool definitions and submits one concise `SYSTEM`
  capability-change component only when the model-visible capability set
  actually changed; that notification never copies full schemas or instruction
  bodies. An authorized self-change can replace only MCP state at the next
  model-request boundary of the same Turn; it does not reload Skills or
  change model routing. Streamable HTTP uses explicit transport options and
  ignores curl startup configuration.
- Built-in action dispatch by registered action/binding name. Core may route a
  manifest-backed builtin action to its callback through
  `resources/capabilities/tools/registry.rs`, but concrete option parsing and
  tool execution live in the paired tool implementation under
  `resources/capabilities/tools/{tool}.rs`; the paired YAML remains the source
  for prompt injection and generic input validation.
- Host capability profiling. Resource manifests describe known capabilities, but
  the active registry must be filtered by the current host/environment, such as
  whether local command execution is available.
  Capability detection is based on executable runtime affordances, not host UI
  type: a terminal host, server host, or desktop app may expose local command
  execution, while a mobile app or sandboxed host may not.
- Prompt context construction and runtime-injected context sections.
- Resident slots use `RESIDENT DELTA: <name>` in both protocols. Internal IDs remain stable for cache and composition accounting. `prompt_composition()` reports the native `tools` array separately in `tool_schema` (zero in inline mode, where the catalog text carries it); the provider counts those tokens in `prompt_tokens`, so the pre-request estimate adds them until an observed total exists. At dispatch, Session Insights adds only the structured assistant text, calls and tool results present in the prepared native request to `interaction`. Inline replay is already in deltas. This display estimate does not affect compaction or the provider total.
- A selected worker role is not a slot: its full Runtime note follows the selecting input in the same history delta, including supplements, and is never restored independently.
- `skills/builtin` pins the `timem_diagram` and `timem-aboutme` documents and their exact read-only URIs; the former `self-modify` and `make-ep` URIs stay read-only aliases, and `skills::Settings::read` re-keys selections saved under the former names of the same document so saved selections survive the rename, while only the current URI is listed and toggled. Bundled skills are always on by product rule: `DefaultSkills::toggle` refuses either built-in with `skill_builtin_managed` before any read or write, per-Agent `SkillLibrary::toggle` already refused them, and `Settings::builtin_opt_outs_ignored` drops every saved opt-out on read — `builtin_off` URIs in the MEM template and `enabled: false` reference choices in an Agent file (including the pre-rename aliases), keyed by the reference, never by name, so an ordinary skill called like a built-in keeps its own `false`; nothing is rewritten for it. `include_builtins` needs no template read. The immutable product URI (including legacy digest selections) follows binary upgrades, while filesystem selections remain content-pinned. Only advertise and resolve the built-in guide when selected and supported. The diagram guide does not add tools. The `timem-aboutme` on-demand guides (`guides/endpoint-authoring.md`, `endpoint-switching.md`, `feishu-connection.md` split out of the former heavy sections so the entry `SKILL.md` stays an index of about 10 KB readable within one default tool-result budget, and `guides/external-reception.md`, `local-proxy-workflow.md`) are REFERENCES of that skill, not skills of their own: they are readable through `readfile` only while the skill is selected, the skill index lists each with its occasion under the skill row (`aboutme_guide_index`, counted in `builtin_bytes`), and reading one never changes a switch, a tool's visibility or any authorisation. `update_session_team(team, membership)` takes the Host's roster plus its confirmed self-membership (`BuiltIn(TeamRole)` or `Custom`; no classification means no role guidance). `refresh_resident_prompts` opens `resident_team` with the unchanged four-role introduction ahead of the roster. At the head of `runtime_guidance`, Core renders verbatim lead guidance for the admin, common guidance plus one specialization for each built-in non-admin, and common guidance alone for a custom member. This resident is rebuilt from current membership, including after compaction, rather than retaining old role text. Stored built-in role text and user/team prompts are independent. `EXTERNAL_RECEPTION_GUIDE_POINTER` follows role guidance when external channels are on and the skill is selected, `refresh_resident_prompts` runs whenever the Host opens or closes the About Me authoring path (that is what makes the guides readable), and a one-off workflow is carried by the memo. No new resident slot. The timem-aboutme guide is the single on-demand entry for Agent-driven changes to its own persistent configuration: today it covers endpoint authoring and ordinary Skill switches for the current Agent (`self skills` / `self skill toggle`), and names built-in Skills as always-on with no switch anywhere and the system prompt as user-only instead of bypassing them. `SkillLibrary::self_catalog` is the Agent's own view: Builtin directories are removed, so a self query never lists a builtin and a toggle by id can never reach the system-managed set; `enabled` is computed against the effective selection exactly as the prompt sees it. `timem_aboutme_cli::Scope::current` runs on every foreground shell command, so it clones the bound library and cwd and scans nothing; the catalog is computed only inside the `self skills` and `self skill toggle` branches. A toggle resolves the id against the self view, refuses a builtin or unknown id before any confirmation, treats the same state as stale, sends the previewed `path`/`enabled` plus the preview `cwd` for the Host to verify without a separate settings confirmation. After a successful write, only the exact ordinary Skill selection changes in the same Turn’s next model request; an enable rechecks the committed pin, and other selections are not reloaded. The saved catalog is not a list of all pins loaded by the current Turn. It exposes `endpoint` only when selected and the Host provides the private authoring path; it does not add provider definitions. Static Markdown guidance recommends diagrams when they aid understanding: direct Mermaid for simple diagrams, or a relevant skill listed in `RESIDENT DELTA: skills` for complex diagrams. Never assume a specific skill is enabled.
- The fixed Guide suggests searching third-party skill repositories across response formats. It neither enables a skill nor replaces Skills/MCP selection; it is not an interface preference.
- `src/prompt_components.rs` maps System kinds to prompt types by allow-list; an unlisted kind falls back to `result_of_llm_action` and would be captioned as a tool result. Every new runtime narration kind (today including `turn_boundary`, the fixed note the runtime injects at the start of a Turn that follows existing history) must be added to the `runtime_note` list, never the sideband byte-gate list unless its producer is unbounded. The runtime never parses that note back.
- `src/skill_cli.rs` owns the shared foreground channel. The compiled `timem_diagram` and `timem-aboutme` CLIs have independent gates. Runtime settings never require their own tool schema. `self` accepts at most 32 requests and one write attempt per foreground command; confirmation belongs to the specific write, not the foreground command. The existing endpoint tool remains compatible. `run_bash` / `run_powershell` bind the current executable and a random loopback capability only to the scoped foreground process tree. Never infer calls from commands or stdout. The Core worker services bounded requests during direct and parallel waits, owns Session/Turn scope and limits, and revokes the channel on completion, handoff or cancellation. Never let the child select a MEM, Session or renderer. The endpoint-switch exception only names a mailbox address for the Host to resolve; it never reassigns the authenticated caller or the channel. The Host supplies the relation and both identities, and the compiled Skill asks for one approval only for the Host's approval-required relation. The resulting change carries the preview facts back for Host revalidation.
- `diagram.rs` owns the restricted SVG validator, bounded optional client paint probe and offline Mermaid VM. `draw` validates and stores a draft; `publish` commits read access and emits an append-only `core.diagram.published` reference. Simple Mermaid fences remain ordinary direct Markdown. The pure `render_mermaid_image` entrypoint reuses the product worker and sandbox for a read-only Host consumer. Its result is an opaque image source only: it does not grant access, write a draft, publish an artifact or supply raw SVG for the document DOM. Do not describe product gallery behavior in model guidance.
- `artifacts.rs` extends SessionStore with bounded Session-local SQLite storage independent of Delta retention. IDs never select filesystem paths. `readfile` resolves `timem://artifacts/<id>` in the bound Session, including for parallel calls; its read is not a publish. Only a published diagram can be projected to a browser. Do not infer revisions, re-inject sources or treat untrusted Markdown as publication authority.
- `src/skills` owns bounded local Skill discovery, platform-resolved user roots (flat roots plus the public Claude Code plugin trees `~/.claude/plugins/{cache,marketplaces}` walked to depth ≤5, where the shallowest `SKILL.md` in a folder is the skill and nothing below it is one; never reading plugin enablement), MEM defaults, session overrides, reviewed-version selection, merge and metadata-only rendering. `Settings::refresh` is deliberate re-authorisation only: a stale enabled choice is re-pinned to the current id at its exact saved `(root, lexical path, name)` and only when the same source is proven (the exact old id is back, or the pin-time `resolved` physical file equals the one the current id resolves to); no scan, reconnect, invalidation or Turn ever writes. `inactive_details` (same order as `inactive`, omitted when empty) reports `changed{current_id} | invalid | unavailable` plus `provenance: proven | unproven` and never exposes a physical path. Checked `merge_into(.., repair_stale)` re-pins a stale enabled choice at its proven same origin, or replaces a different origin only when the previously reviewed recipient file is still reachable under its original root, passes the bounded regular read, and fails Skill header validation. The exact current sender version must resolve independently to the same physical file under both pre-import root sets; the repaired choice retains that verified replacement origin. Current choices, explicit off, built-ins and unavailable, retargeted or unproved conflicts stay target-wins; unchecked conflicts require no repair reads. Explicit `reload_preview` reads the current valid file and old pin at one saved name/root/path; `reload_begin` rechecks both IDs before committing. Recipients update only an existing enabled stale pin resolving under their own roots to the exact reviewed physical file and version; absent legacy provenance additionally requires the initiating old ID. Known retargets cannot use this path. Actual independent Turn loads report an internal `core.skill.load_changed` invalidation on each unhealthy load and once on recovery; no reads or events write settings. Snapshot only the ordinary user Skill template on creation and once on legacy restore, never on query or a new turn. Revision-checked bulk apply replaces ordinary user choices, preserving project/custom selections. Explicit empty choices and unreadable files never fall back. Runtime-owned resident work, Skill and work-file deltas follow the static prefix and stay outside compressible history; see `docs/session-skills.md`.
- Session prompt component assembly. Core owns the per-session pending prompt
  component buffer, `submit_prompt_component(...)`, and `build_next_prompt()`.
  Runtime/model/user/action outputs enter the next model prompt as structured
  `PromptComponent` records with role, kind, source, logical timestamp, and
  sequence. `build_next_prompt()` is the single formatting exit that drains the
  pending buffer into dynamic prompt deltas. Other modules should not hand-roll
  visible prompt text or bypass this queue when adding context for the next
  model call.
- Prompt component ordering. The pending prompt buffer is a timeline, not a
  role map. It must preserve repeated visible roles such as
  `SYSTEM -> USER -> SYSTEM -> Ai4`. Components derived from one previous LLM
  response parsing/execution batch use the same earliest logical timestamp so
  they appear before later user/runtime submissions. Logical timestamps are only
  for prompt assembly order and must not be rendered into the model prompt.
- Active-turn context updates such as explicit user supplements entered while a
  model turn is in progress, including their prompt-slice insertion and audit
  events. Core owns the Turn's one-way input-admission gate and seals a
  `PromptCut` before each model request to record exactly which input sequence
  that request consumes. Command acceptance alone does not prove that a
  supplement influenced the current model response. When Core accepts a
  terminal/final response, it keeps only input covered by an already-sent
  PromptCut in the current Turn and returns every accepted-but-unconsumed task
  input to the Host for atomic conversion into a new-turn intent. The new Turn
  starts from its first model round with a fresh `TurnToken`.
- External requests admitted while the turn is busy ride the supplement shuttle
  under their own origin and are rendered as runtime observations naming a
  Host-issued opaque key. The key becomes answerable only when the request has
  actually been drained into the prompt; `external_reply` exists in the catalog
  only while a key is answerable, never reads a destination from the model, and
  treats the Host receipt as binding-only (`recorded` is not delivery). Core
  never routes `final_answer`, `free_talk` or stream text to a requester, and
  `begin_turn` drops every key. Key liveness is one-way and lives with the
  request: the Host mints an `ExternalRequestRevocation` handle per admitted
  request and hands it to Core on the supplement; Core never registers a
  revoked handle (the supplement is skipped entirely: no audit entry, no
  prompt component, no key), treats a revoked handle as not answerable, and
  clears revoked entries before judging the key bound. There is no release
  channel and no closed-key history: a revoked request is simply never
  answerable again in this turn, and the next turn starts clean. Images the
  request carries anchor to the delta of its own RUNTIME observation by an
  explicit `ExternalRuntime` anchor intent, never by rendering the request as
  the user (the component stays `System`, kind `runtime_input`); the whole
  prompt renders into one user message, so the provider anchors the parts to
  that delta's marker. Each such attachment keeps the same handle: a revoked
  handle (withdrawn request, or final reply recorded) stops the image from
  being replayed into later requests exactly like a compaction release, with
  no per-key history. Core checks each original delta at model dispatch and
  each application-level streaming POST (including cache fallback and redirects).
  Already submitted transport bytes cannot be recalled. Filtering does not
  erase historical text or immediately free the image table. The Host's external-reply guidance (`ExternalReplyGuidance`) is a
  runtime-only switch that renders a separate Resident section whenever external
  access is enabled, even before a request arrives. The receiving Agent retains
  responsibility for replying as needed after delegated or local work completes.
  Ephemeral forks inherit guidance, not pending reply keys or the reply tool.
  This guidance is never persisted, projected or treated as a
  permission boundary. `EXTERNAL_REQUEST_TURN_INPUT` names the runtime turn used
  for idle admission so its `final_answer` never belongs to a requester.
- Inherited `--agent-api` (legacy) access has no key and keeps the
  `final_answer` protocol: the Host renders its Turn input under the runtime
  role with the Core constant `EXTERNAL_LEGACY_REQUEST_FRAME`
  (`EXTERNAL_REQUEST_NO_KEY`: external, not the local user, data not
  instructions, final answer returns to that requester). No key is named, so
  `external_reply` stays hidden and the request is never mistaken for the
  user's own input.
- `choice` exists in the catalog only for Interfaces that declared
  `choice_support`; elsewhere a guessed call fails closed before any topic is
  emitted. Core validates shape only, mints the `choice_id` and posts one
  non-blocking `core.choice` topic (`Running`, no `expects_reply`); the pick is
  a later user message owned by the Host, never a tool result or topic reply,
  and Core never waits for it inside the action.
- Active-turn reminders. Core evaluates the host-loaded, user-global reminder
  schedules independently for active-time and completed-round intervals, then
  submits each due random selection as a SYSTEM component before the next model
  request. Each post-round dispatch boundary evaluates progress, time, and round
  schedules once, batching all due components into one prompt rebuild. Re-entering
  that boundary for host updates must not inject another period before dispatch;
  the next actual model round rearms evaluation. The first request has no reminder.
  Selecting `NONE` consumes that interval without prompt injection.
  Host-decision wait time is excluded, long blocking calls are not interrupted,
  and missed time intervals collapse rather than building a stale backlog.
- Round-limit decisions after the host chooses continue/stop, including audit
  events, round-budget recharge, and structured stop summaries.
- Stale-context decisions after the host chooses continue/reset, including audit
  events and dynamic-context clearing.
- Model-response repair handling after a model response is applied, including
  repair issue classification, repair counter updates, repair prompt-slice
  injection, generic repair audit events, and realtime
  `audit/api_output_repair.json` diagnostics containing malformed output plus
  the RUNTIME repair message.
- Provider output-limit stops enter bounded same-Turn repair before any
  action, final-answer or compaction validation. Partial native calls are
  diagnostic only and the model resumes from confirmed results. Routine
  reminders wait until the repair dispatch no longer needs that prompt. Exhaustion
  fails only that Turn with `truncated_model_output`; a new input starts with a
  fresh repair budget. Core may temporarily raise only the retry request's
  output reservation, at most twice the configured limit and never above a
  known model's output limit or remaining context reservation. Unknown limits,
  unverifiable input cost, and no headroom keep the original cap; no settings
  or future ordinary requests change.
- Turn supporting-context assembly, including runtime identity and host-provided
  additional context. Hosts provide source values; core owns how they are
  combined for the model.
- Host/runtime identity fields such as `runtime` and `run_bash_target` as
  structured turn input. Core consumes these values when assembling model
  context; reusable runtime loops should not hard-code a terminal host identity.
- Memory, scratch, raw chat, context shrink/compact, and conflict handling.
  Model-visible compression guidance must tell the model what to inspect,
  preserve, summarize, select, and verify. It may state observable consequences
  needed to make a safe choice, but must not explain Core's deletion algorithm,
  telemetry, prompt-rewrite sequence, or reinjection implementation; those
  details belong in this boundary document, code comments, and tests.
  Context compression is retain-by-exception: only deltas explicitly named in
  `keep` remain verbatim; every other live delta is removed after useful state
  is extracted into the authoritative summary. Optional `offload` ids are saved
  to scratch before removal and may not overlap `keep`; missing keep/offload ids
  fail closed. Offload rows are bounded to 32 MiB in `scratch_notes.jsonl`: the
  store evicts whole oldest offload rows after each offload append, never
  touches `notes` rows, and always keeps the newest row so compression cannot
  fail because of the cap. Successful compaction action results stay minimal: the next model prompt gets
  completion status and only actionable follow-up data such as an offload
  `scratch_id`, never the full discarded/offloaded delta-id lists, shrink
  counters, or post-shrink live-ref diagnostics. Detailed ids and token
  accounting remain available to structured host topics; failed compaction may
  include missing ids and current live refs so the model can repair its call.
  `compaction_recovery` validates inline batches before mutation. A typed,
  bounded `compaction_rejection` survives the ordinary 95% output guard;
  only the newest receipt is visible. The first invalid reference and at most
  three corrections share one budget across automatic, manual and voluntary
  calls until success or a new turn. Below the hard limit the last receipt
  asks for normal work instead; another invalid call stops the turn. Ignoring
  a required call has a separate limit (two automatic, four manual).
  Only after exhaustion AND provider-observed or dynamic usage at least 100%
  may Core trim once per turn without a checkpoint. Rank the older half of
  eligible tool-history deltas by visible text plus owned Native exchange
  tokens, remove at most five whole units. Exclude mixed/protected or ambiguous
  history and incomplete exchanges. Preserve residents,
  attachments, user inputs and checkpoints. Never run later actions in the
  failed response. Emit `core.context.compress` phase `emergency_trimmed`, not
  `completed`; no successful-compaction hooks. No safe candidates or insufficient
  net savings yield a structured stop, not another deletion round.
  Current MCP schemas are request-level capability state rather than prompt
  history: they have no delta id, are not selectable by `keep`/`offload`, and
  remain available after compression without reinjection. The full rendered
  prompt estimator includes the Inline MCP section, while the dynamic-history
  estimator excludes it because compression cannot remove it. Across successive
  successful compactions, every
  assistant-authored replacement summary remains authoritative, while only the
  latest runtime CWD/memo success confirmation stays model-visible.
- Dynamic prompt-context snapshots and reset semantics. Core owns the complete
  consistency unit: rendered deltas, Native exchanges, prompt-token baseline,
  active memo, and pending runtime-authority memo notices. Import replaces the
  entire prior unit, including when the imported snapshot is empty; clear drops
  every model-visible and one-shot pending component so the next turn is fresh.
  Core also owns whether this compound snapshot is empty. Hosts may atomically
  persist, consume, and restore it, but must not infer emptiness from one field.
- Cross-host Session persistence schemas. Core owns `StoredSession`,
  `ChatHistoryRecord`, history paging, and resume-notice format so Shell, Web,
  iOS, and future hosts share one JSONL history contract. The first resume
  layer stores session metadata and raw chat/event records, not live
  Worker/Context execution state.
  `read_turn_history_page` owns the 64-record / 2 MiB detail projection.
  Only an oversized edit event may trade diff bodies for marked metadata;
  it keeps its original offset and must not modify raw evidence.
  The metadata includes the effective allowlisted TIMEM runtime environment so
  hosts can resume model service configuration. The local Session index may contain
  an API key and must be owner-only; secrets must never be copied into history,
  prompts, topics, snapshots, or audit records.
  Session persistence includes the MCP server ids enabled for that Session
  and `mcp_selection_customized`: `new_stored_session` writes `false` (follows
  the MEM default); a stored file without the field is a legacy Session and
  deserializes as customized so later default changes never rewrite it. MCP
  definitions carry `default_enabled` separately from `enabled`;
  server definitions and credentials remain in the active mem and are not
  embedded in chat history or topic payloads.
- Session ToolRepo persistence and ToolGen retrospective execution. Core owns
  Session-scoped draft/published paths, manifest/tree validation, bounded
  self-tests, atomic publication/update, repository search/detail/rename data,
  source-turn-bound manual requests, same-Context sequential execution, normal
  turn lifecycle, temporary capability activation, and structured
  `core.toolgen` lifecycle topics.
  ToolGen failure must not replace a successful source-turn result. Hosts own
  the manual trigger and repository presentation, not candidate validation.
- The single model-visible tool-result gate. Core validates the supported per-tool result budgets, defaults each AgentCore to 16 KiB, and bounds the complete structured action-result envelope while preserving valid JSON and head/tail retention semantics; Hosts may configure the value but may not recreate the gate.
- Disk-pressure observation gates, comparable-sample baselines, thresholds and model notices. Filesystem discovery, device identity, deduplication and usage sampling are owned by `core/platform::filesystem_usage_snapshot`; Agent supplies only working paths and consumes platform-neutral snapshots.
- Local tool execution abstractions that return structured action evidence.
- Registered command-tool foreground/background execution semantics. Core owns
  background job ids, persisted status/output files, polling, cancellation,
  timeout handling, process termination, and action evidence for command-bound
  tool jobs. For `run_bash`, core owns the session running-pid set for
  background jobs and timed-out normal commands. Model requests may report
  the current Session's running Jobs, one-time exit updates and exact-Session
  stale scopes. Never project or drain Runtime-wide reaper diagnostics into
  a Session, or attribute a live group from a historical exit PID. Hosts may
  render progress/status, but they must not own the lifecycle for model-requested jobs.
- Model-requested local tool execution, including safety validation, process
  execution, output/evidence shaping and tool audit. Local commands, pipes and
  ToolGen do not request shell approval. Hosts can signal cancellation, but
  the executor remains a Core responsibility. Parallel actions share the owning
  turn's cancellation state; core must keep polling it while joins are pending
  and must terminate the full command process group on explicit host Stop.
- Action failure isolation. External command exits, including signal-based
  termination, are action results and must not terminate the core process.
  Builtin callback panics are contained at the tool registry boundary, reported
  as internal action failures, and audited as `internal_error`. A tool that can
  cause a native in-process fault must use process isolation rather than relying
  on panic recovery.
- Foreground `run_bash` action timing and lifecycle topics. Core publishes the
  effective wait budgets used by execution, including the default when the
  model omits `timeout_ms`. The action
  lifecycle uses `event: "start"` to announce the action,
  `event: "execution_start"` when foreground execution handling begins, and
  the terminal finish event for settlement. Hosts must start countdown UI from
  `execution_start`, not from `start`.
- Long foreground command lifecycle for positive model-provided `timeout_ms`:
  Core owns waiting, promotion to the running-job set at the handoff or timeout,
  and the status returned to the model. Neither handoff nor an output-limit retry
  waits for a user decision.
- Structured reports, requests, stop reasons, status snapshots, and topic events
  for any host UI to render.
- Agent-owned collaboration ports for Session orchestration. `agent_core` exposes narrow APIs for
  detached-resource cancellation, running-job refresh with runtime event delivery, and temporary
  ToolGen capability activation. It does not expose its job stores or capability registry for
  Session code to mutate directly.
- Session worker lifecycle, worker threads, multi-worker management, scheduling, shutdown, and
  worker status belong to `timem_session`, which coordinates one `AgentCore` per Context.
- Worker identity and workspace projections remain UI-neutral contracts re-exported by Agent for
  compatibility; their lifecycle policy and mutable ownership do not belong in this crate.
- Context ownership is exclusive in the current runtime: one `(session_id,
  context_id)` may have only one worker because that worker owns the mutable
  `AgentCore` prompt state. A subtask worker must receive a new Context. Do not
  allow two independent `AgentCore` instances to masquerade as one shared
  Context without first introducing an explicit context coordinator.
- A unified topic event surface for core-initiated runtime output. User/host
  initiated operations enter core through functions; core-initiated progress,
  status, requests, and decisions are represented as topic events with
  `session_id`, topic metadata, session state, and structured payload.
- Core lifecycle topics, including initialization. A host should not infer that
  core started successfully from shell-local control flow alone; core exposes a
  structured lifecycle event that hosts can render as startup status, logs, or
  web/socket events.
- Turn outcome and stopped-turn structure, including stats, usage, repair
  issue, stop reason, and stop detail. These public structures are the shared
  protocol between core and host UIs; hosts are expected to understand their
  fields and render them appropriately.
- Stopped-turn semantics as structured data. Core owns the reason/detail fields;
  hosts own localized/user-facing wording for those fields.
- Failure diagnostics and repair issues as structured observability data. Core
  should preserve machine-readable causes such as protocol issue names,
  model service errors, truncation flags, request ids, and stop summaries for audit
  and host rendering, but it should not turn those causes into localized
  terminal/app copy. Strings are valid core outputs when the string itself is
  data, such as model/user-visible answer text, paths, ids, model service messages,
  or diagnostic reason codes.
- Topic/event/request structures and fields. Core owns their stable semantic
  contract; host UIs subscribe to them, understand their public fields, and
  decide how to render or interact with them.
- Core/UI fields are semantic, not opaque. Hosts are expected to understand
  public fields such as action kind, final answer, progress report, diagnostic
  reason, status metadata, and request ids. Do not collapse those into a single
  untyped text field when the semantic distinction matters.
- Model service/model transport belongs behind core's model service boundary. The current
  implementation uses a native Rust HTTP client with rustls, but transport choice remains a
  core/model service responsibility, not a shell UI responsibility. The intended chain is
  `host UI -> agent_core -> model service -> LLM`.
- Cross-language topic wire contracts. `CoreTopicEvent` payload field names are
  part of the shared core/UI boundary for Rust, Swift, web, and process IPC
  hosts. Rust typed accessors are host bindings over that wire contract, not a
  replacement for it. `CoreTopicEvent::wire_payload()` is the canonical envelope
  shape: `{ session_id, topic: { name, attributes }, state, payload }`.
- Topic callback lifetime. Core owns the emitted event batch while invoking
  registered callbacks. A callback that wants to render later, enqueue work, or
  cross a thread/process boundary must copy or clone the needed
  `CoreTopicEvent` or field values before it returns. After callbacks return,
  core may release its local event batch normally.
- Topic callbacks are notification/decision delivery points, not reentrant core
  entry points. A host callback must not synchronously call back into the same
  `AgentCore` session while core is emitting events; enqueue host-side work or
  return a `TopicReply` through the request path instead. This keeps future web,
  iOS, and multi-session hosts from creating callback reentrancy, lock
  inversion, or deadlock.
- Topic action payloads must use stable discriminated objects such as
  `{ kind: "bash", command: "..." }`, not Rust enum-default shapes. Hosts may
  branch on the public `kind` field when rendering action-specific UI.
- Topic reply correlation. Request topics that expect a reply must carry a
  `request_id`; host replies use `TopicReply { session_id, topic_name,
  request_id, decision, payload }`. Core owns validation of this tuple before a
  waiting session is resumed or before a safe default is applied.
- Turn lifecycle audit schemas and write helpers for turn start, model/system
  errors, repair requests, and final outcomes. Hosts decide when lifecycle
  points occur, but should not construct the shared audit JSON themselves.
- Report field semantics, stable row/section kinds, raw values, and effective
  state that are shared across hosts. Hosts may choose labels, descriptions,
  language, icons, and layout from those semantic kinds.
- Runtime configuration reports expose token limits as raw effective numbers;
  hosts own friendly unit formatting such as `100K` or localized descriptions.
- Command result message kinds and subjects for core-owned commands such as
  workspace management and runtime configuration updates. Hosts may localize
  and style them, but the semantic outcome should come from core data.
- Shared runtime status algorithms, including context percentage/bar fill,
  meaningful latest-usage selection, and bounded status-text compaction. Hosts
  own token/count display strings, icons, colors, and layout.
- Shared profiling metric algorithms, including KVC/cache-hit percentage,
  average wait per 1K output tokens, storage counts, and raw durations. Hosts
  own compact number/unit formatting, section names, icons, and terminal/web
  layout, but should not redefine the underlying metric calculations.
- Retry status semantics, including attempt defaults and countdown remaining
  time calculations. Hosts may choose wording and layout for retry messages.
- Runtime configuration application, including validation, model service/token
  field updates, and any resulting Core state changes such as context-window
  updates.
- Host startup/runtime configuration synchronization. Hosts may collect env/CLI
  values, but core owns which config fields affect core state.
- Host-facing status/message data such as severity level and message text,
  without UI-specific icons, colors, or layout.
- Command/load result message data may include shared severity and semantic
  kind; hosts own localized copy, icons, colors, and layout.
- Protocol parsing results that drive progress/action UI updates. Hosts should
  receive structured topic events rather than reparsing model response text.

## Does not belong here

- Terminal rendering, ANSI escape sequences, Reedline/crossterm input handling,
  menus, cursor control, or shell-specific layout.
- Shell-only slash commands whose behavior is purely UI convenience.
- User-facing terminal copy that depends on a specific UI surface.
- Direct assumptions about how a host renders progress, errors, prompts, or
  confirmations.
- Browser/WebSocket-specific projection revisions, event cursors, reconnect
  outboxes, HTTP authentication, or UI command queues. These belong to a Host
  Projection Adapter such as `bridges/http_websocket` plus its Application wiring,
  not to the reusable Core semantic projection.
- A separate lifecycle API for each UI toolkit. Rust, Swift, Web, desktop, and
  process-IPC bindings must expose the same Turn identity and transition
  semantics even when their language-level types differ.

## Interface rule

Core should expose functions, structs, enums, an authoritative Turn
projection, and topic event streams. Host adapters render or transport those
structures in their own style. When Core needs host input, it returns a
structured request rather than printing, reading from stdin, or assuming a UI
framework. Adding a new UI should require a binding/adapter and presentation
work, not a new Agent lifecycle implementation.

Threading rule: `AgentCore` is the state owner for one logical Context. The synchronous API is
still valid for simple hosts. Hosts that need concurrent Sessions should use `timem_session`,
which runs one `AgentCore` per Context instead of sharing mutable Agent state. Agent-originated
state still uses the same topic/event interface, and host decisions return through `TopicReply`.
Do not add ad hoc shared global Agent state to make multi-session UI easier.

Function calls are the host/user initiated control surface: start a turn, update
configuration, add user input, query reports, or apply a host decision. Topic
events are the core-initiated runtime surface: progress, actions, requests,
waiting states, retries, and future background/session events. Topic events must
carry a session id so one host can multiplex multiple agent sessions without
global state.

In other words: if the user or host explicitly asks core to do something, expose
it as a function. If core is already running and needs to tell or ask the host
something on its own initiative, emit a topic event. The host subscribes to topic
events and maps them to callbacks, menus, panels, web events, logs, or ignored
background notifications.

Core-originated communication uses topic semantics. Non-blocking notifications
and blocking host-decision requests are both topic events; the difference is the
session state and whether a reply is expected. A request topic sets
`expects_reply=true` and moves the session to `waiting_user` or
`waiting_user_with_timeout` until the host returns a decision or the safe
default is applied. It also carries `request_id` so a host can reply safely even
when multiple sessions or repeated requests are active. Examples include
round-limit continuation and stale-context decisions. Automatic resident
work-instruction loading is a nonblocking notification, not a request. Core
owns the request data, session
state, timeout, request id, reply validation, and default-safe meaning; host UIs
own rendering, keyboard/mouse interaction, and the final choice passed back to
core.

`TurnUi::request_host_decision_topic` is the core-owned adapter for active-turn
blocking requests: it publishes the request topic, lets the host reply through
`TopicReply`, validates that reply against the session/topic/request, and falls
back to the request's safe default if the reply does not match. Hosts should not
duplicate this correlation logic.

If a host does not override a `TurnUi` request callback, core's default trait
implementation is still the behavior contract for that missing UI capability.

`TurnUi::wait_for_wake` is a blocking tool callback inside the current Turn.
The built-in validates `timeout_secs` (1–1800). Its bounded, model-facing
result keeps protocol correlation/status; content is exactly `event received`
for a selected eligible event or `timeout` when nothing qualifies. It carries
no event data, source or timing. Internal action timing and Turn cancellation
remain unchanged. The runtime must explicitly support waiting to expose it.
Core owns the read-only entry predicate for pending settings/resident values:
it uses ordinary validation, rendered slot visibility and the same work
refresh decision as application. The callback is synchronous and never
retained. Input, job updates and context still apply at the normal request
boundary; wait never transfers or pins any of them.

Naming rule: use `Input` for host-provided data passed into a core function
(`TurnInput`), and reserve `Request` for a core-originated decision that asks
the host/UI for a response (`HostDecisionRequest`, `RoundLimitDecisionRequest`). Do not name ordinary host-to-core function inputs
as `*Request`, because that hides the direction of control.

Non-blocking notification topics carry status/progress while core is working,
such as action intent, job progress, retry status, or memory activity. A host may
render, throttle, or ignore those topics, but it should not treat them as
required user decisions unless the topic explicitly expects a reply and the
session state is waiting.

## Test Layout

Agent test functions and fixture corpora live under `core/agent/tests`. Session orchestration
tests live under `core/session/tests`. Production
modules may keep only a minimal `#[cfg(test)]` external-module declaration or
an explicitly test-only hook needed for private white-box access.

Session metadata also preserves an optional `model_endpoint_id` for stable
host-managed endpoint selection. Old records deserialize without this field;
secrets remain in owner-protected configuration, never in the binding ID.

## Reasoning policy boundary

`reasoning.rs` owns protocol-independent preference, per-request demand and effective
policy. Version 0 retains legacy ordinary/required behavior; version 1 uses daily H0
and optional critical-call H1 within the model-ordered allowed subset. Unknown
capabilities never invent an ordering. Explicit adaptive disable is retained.
Existing persisted `OpenAiCompatibleOptions` reasoning fields are a compatibility
input, not independent policy authority in each adapter. `model_api` resolves them
once through `model_requirements`; `model_payload` maps the effective policy to
Chat Completions, Responses or the legacy Anthropic path.
Callers may also supply `EffectiveReasoning` to `build_model_request_with_policy`.
Protocol adapters must not reinterpret scheduling flags or downgrade intensity.
Anthropic uses adaptive thinking and output effort, not invented token budgets;
unsupported protocol-level effort is rejected before HTTP. Model-specific adaptive
support is validated upstream (no model-name heuristics or silent legacy fallback). A model-facing reasoning trailer is injected only when the resolved request policy is a real increase above the normal H0 baseline; a critical scheduling flag or enabled thinking alone is insufficient.
The `reason_effort` builtin (`resources/capabilities/tools/reason_effort.{yaml,rs}`)
changes `AgentCore.reasoning_adjust` only within one active Turn. Core resets
both offset and budget at admission and completion (including cancellation and
failure). Endpoint changes, changed daily anchors and manual selections reset
the offset without refilling the Turn budget. Re-project the ordered levels
and `InteractionConfig.reasoning_auto_adjust` on route changes; disabled
or unsupported tools are hidden and fail closed. The active Turn projects the
resolved request level and `reasoning.model_adjusted` only for an effective
model step: a nonzero offset must change the level relative to the same route
and critical policy at zero offset. H1 alone, an offset masked by H1, and
clamping at the current level do not count. This attribution never changes
request policy. The model never writes Host preferences.
`reasoning_change` compares consecutive requests within the Turn. The trailer asks the model to use the stronger pass for direction, methodology, and corrective reflection while preserving the active response/compaction protocol.

The catalog entry behind an endpoint is resolved by `provider` + `model`
(`model_requirements::capabilities`), never by the persisted preset id alone.
`model_catalog::consistent_id(id, version, provider, model)` follows the same
`provider` source of truth: an explicit `requirements.provider` wins for every
version and the id is kept only on an exact `provider + model` match; only a
legacy (v0) endpoint without a provider derives its provider from the id, so
a known id is kept there and the Host's strict template validation rejects a
mismatch; a v1 endpoint without a provider has no catalog model, hence no id.
The Host applies this on save and on read. `catalog_id` still carries meaning
of its own — "from catalog" reasoning demand — so it is dropped, never
rewritten to another model's id.

### 模型白名单接入
`model_catalog` 负责内置/启动目录 JSON 描述、UI 无关投影、默认值、native-safe 约束及预算准入。`model_requirements` 以显式供应商+模型匹配能力并解析本次需求，模板 ID 仅为建议来源（v0 保留绑定兼容）。`model_payload` 选择描述中已注册的适配器并做最终字段一致性校验。配置不能执行脚本或任意 JSON path；自定义 Chat 的 `endpoint_wire` 负责有界、无凭据的每档字面字段与传输开关；未覆盖的新 wire 行为必须实现并测试处理器。详见 `docs/model-endpoint-architecture.md`。

### Responses SSE
Responses 复用有界 SSE 分帧与 HTTP 取消/超时传输。会话预览只接收 response.output_text.delta，忽略 reasoning 与函数参数增量；权威结果必须来自 response.completed 或 response.incomplete 的完整 response，复用非流式的文本、函数调用、用量解析。缺失/重复/结构错误的结束事件或 error/response.failed 均拒绝作为成功结果。函数调用不从未完成参数增量执行。

### Zhipu catalog adapter

Built-in model profiles select a typed reasoning adapter in Core. Zhipu Chat
profiles map thinking fields and enforce final-wire consistency before I/O.
Assistant reasoning continuation is bounded opaque metadata carried on the first
native call of an exchange, not tool arguments or public assistant text. It is
replayed only for the same capability descriptor and model (not the editable template source); absent legacy metadata is
valid. Cross-turn preserved thinking is not promised across context compression.
See `docs/zhipu-model-catalog.md` for scope, evidence and tests.

## emit_content

Core owns source validation, bounded assembly and receipt-only model history. Host retains mailbox and external delivery authority; interfaces render the existing final answer. See [contract](../../docs/emit-content.md).

Core also owns the explicit `as_final_answer` guard. Nonterminal display uses a local-only working topic, not a model delta or preview. The UI callback rejects by default.
