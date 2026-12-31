# Changelog

## [Unreleased]

### Fixed

- Keep the Agent's reasoning and input limits separate for each endpoint. The header and endpoint list distinguish following the default from a fixed choice. Clearing a choice restores inheritance, and changing a standby no longer selects it or copies another endpoint's settings. In-flight calls keep their original settings; subsequent retries use the updated defaults.
- An explicit change of an Agent's first model endpoint is tried on the next real model request, including after a 503 retry or while cooling, without interrupting a healthy response, replaying tools, or bypassing Stop. Same-preference refreshes, standby edits, and stale background probes do not consume or overwrite the choice; ordinary quota and transient backoff policies stay in force.
- Show the actual failover route in the session profile and `self get`. Mark temporary reasoning changes only when a model adjustment affected the request, not for ordinary fallback or critical requests.
- Report a missing model endpoint when a local mail recipient cannot start, rather than claiming delivery and waiting for a read timeout.

## [3.1.1] - 2026-12-21

### Added

- Web: edit a custom system prompt from the session toolbar. It applies only to
  that session and can be cleared by saving an empty value.

- Session-level Skills: discovery, review-before-enable, on-demand `readfile`
  loading, same-group sharing, and a resident index that survives compaction
  without injecting bodies into the system prompt.
- Unified default Skill/MCP settings. New Sessions snapshot the Skill template
  at creation; MCP selection follows the MEM default until customized.
  `apply_all` is a confirmed, revision-checked one-shot.
- Mermaid click-to-zoom, drag, and fit; per-turn diagram and file-change
  summaries delivered without a snapshot refresh; `readfile` reads Session
  artifacts by ID (`timem://artifacts/<id>`).
- Session sidebar sorts by recent activity in 45-minute buckets, shows group
  and Session ID on hover, and new Sessions pick a group and a recently used
  directory.
- Source installers select a compatible Rust toolchain automatically; source
  builds require Rust and Cargo 1.89.0 or newer and prefetch only the native
  target.
- OpenAI catalog adds GPT-6.2 Sol and GPT-6.3 Astra templates.

### Changed

- Markdown guidance recommends diagrams when they aid understanding: simple
  `mermaid` fences directly, or a relevant skill from `resident_skills` for
  complex expression; nothing is assumed about a specific skill being enabled.
- Session Insights telemetry is projected by the Host from the complete
  retained history rather than the visible event window.
- Builtin tool calls render as compact banners; tool rows expand in place with
  one duration column; user supplements match the user message style.
- Fixed system guidance and the Skill index are smaller; prompt resource
  warnings join the ordinary RUNTIME history.

### Fixed

- Diagram store opens through a symlinked MEM root instead of failing with
  `artifact_store_failure`.
- Diagram loading and release no longer shift chat layout while scrolling.
- New Sessions bind the model endpoint before the first Worker starts; file
  preview waits for a free slot instead of returning 503.
- Context compaction stops retrying invalid requests and shrinks history safely
  when the window is exhausted; scratch offload is bounded and non-debug audit
  omits request bodies.
- Installer, packaging, and uninstall flows manage the built-in diagram guide
  consistently.
- Windows test build: the diagram symlink test no longer declares an unused
  variable on non-Unix targets; the Session Insights browser acceptance
  matches the `σ` in the TTFT summary; the Skill fixture canonicalizes its
  temp directory without the Windows `\\?\` prefix.
- A long mailbox or timer body delivered mid-Turn no longer widens the
  work-stream card past the page: the supplement line keeps a single column
  and the body clamps to one line with the expand toggle.
- `timem diagram draw` strips leading UTF-8 BOMs from stdin, so a Windows
  PowerShell whose `$OutputEncoding` emits one (or several, when a profile
  setting stacks on a command-level one) no longer leaks them into the
  published Mermaid/SVG source; the CLI test pipes a double-BOM source on
  Unix and pins `$OutputEncoding` on Windows.
- The Web frame event queue drains bursts through a read cursor instead of
  `shift()`, so a 50k-event burst no longer moves ~n²/2 items on the main
  thread (performance guard: 160 ms → 8 ms locally; 2.6 s on a slow CI
  runner exceeded the 1.5 s budget).
- A diagram whose visibility debounce fires after the block was already
  scrolled past the viewport no longer spins up a Mermaid worker; the
  debounce now confirms the block still has a visible pixel before
  activating (a slow frame loop can deliver the observer's `false` after
  the 80 ms).

### Tests

- Browser acceptance: Session Skills (`skills-product.mjs`), stream preview
  diagram scenario, Session Insights Host telemetry, file-change summary.
- Install logic: toolchain selection with an outdated default, an installed
  compatible release, and an empty rustup home (`install-msrv` CI job).

## [3.1.0] - 2026-12-14

### Added

- Favorites library: the chat library opens favorites as a two-level view —
  read the favorite's Markdown snapshot, return, or jump back to the owning
  chat context (including turns outside the restore window and deleted
  sessions).
- Web session loading: snapshots ship the working session first under a
  per-session turns budget; omitted turns load on demand through
  `session_turns_load` (`turns_omitted` + `session_focus` view hint); the
  active session persists per device.
- Large WebSocket frames (>= 64 KiB) are sent as gzip binary frames with a
  `GZ1\n` prefix and decoded by the browser's native `DecompressionStream`.
- Streaming preview text travels as wire deltas (`text_delta` +
  `text_base_len`, UTF-16 offsets) with a fresh `text` baseline on
  attempt/status changes.
- Image attachments survive context compression: the model decides per content
  id whether to keep an image (`keep_attachments`, default release); kept
  images re-anchor at a stable slot after the summary; mid-turn screenshot
  supplements reach the model as image parts; the first turn's images anchor
  to the user message instead of the system prompt.
- Resident instructions: `AGENTS.md` / `CLAUDE.md` are discovered from ancestor
  directories and the Claude/Codex homes, selectable per file, named in the
  prompt header, and anchored across compaction; unreadable files surface
  structured load errors.
- Timers split into four narrow tools (`timer_after`, `timer_every`,
  `timer_on`, `timer_cancel`); `timer_on` fires on `session_idle` or
  `after_compression` events; user-created timers carry `allow_agent_edit`.
- Turn-level file-change summary derived from a first-touch ledger; per-file
  diffs up to 1 MiB retained in turn summaries; edit declarations with zero
  real files treated as empty; file-edit snapshots staged on disk for large
  files.
- Model error classification by vendor business code and HTTP status; model
  request timeouts adapt to input size and record the effective timeout;
  endpoint token speed statistics in Debug.
- Work-stream and chat UI: folded work stream, inline tool pill following the
  nearest remark, file-edit op pills, turn file-change summary card, command
  line banner, clickable address/file chips, grouped settings center.

### Changed

- `run_bash` / `run_powershell` model contract narrowed to `cmd`/`command`,
  `timeout_ms`, `background`, `tail_out`, and `edit`; the former `loop_cmd`
  polling and `repeat`/`interval_ms`/`until` parameters are rejected as
  undefined parameters and waits use shell loops.
- Prompt governance: the native daily trailer moves into the static system
  prompt, RUNTIME entries are documented as silent runtime notes, user
  supplements append a runtime reminder of the previous final answer, and the
  MCP tool summary is deduplicated per tool set.
- Settings: per-endpoint reasoning strength is chosen from the header popover;
  each MEM uses a stable preferred port derived from its space path so the
  origin (and browser-local settings) survive restarts.
- Web UI: session-scoped sticky key header, single-direction follow scroll,
  scroll-anchored tool folding, and bounded rendering for very large turns.
- Markdown: bare URLs stop at full-width/Unicode punctuation; bold ending in
  punctuation followed by text and adjacent triple-star italic fragments no
  longer leak markers.

### Fixed

- Session Insights keeps counting an in-progress turn's token flow, LLM, and
  tool calls after the statistics reset boundary.
- Omitted-turn loading: `session_turns_load` results are delivered directly;
  rejected loads retry; loading shows a placeholder instead of an empty or
  stopped session; a re-activated session keeps following the tail.
- Tool pill lead backtracking no longer duplicates an earlier remark/thought.
- Deleting an endpoint no longer leaves a dangling endpoint chain reference
  that permanently wedges session submission.
- WebUI submission always sends the visible composer text on Enter.
- A stopped primary worker is revived on the next web turn.
- Mid-turn supplement contexts are additive and no longer clear compaction
  anchors; a failed send-now context no longer wedges the queue.
- Native tool names are sanitized on replay.
- Background commands no longer steal the terminal foreground process group
  (restoring Ctrl+C in the terminal).
- Long injected instructions are no longer broken by prompt slice rendering;
  large-file diff evidence no longer degrades or false-positives; unchanged
  diff rows no longer duplicate line numbers.
- File-modification evidence survives reloads and long-turn restarts.
- Upgrade rollback backups are aged by the timestamp embedded in the backup
  filename instead of the inherited file mtime.

### Tests

- Browser acceptance: favorites turn jump, omitted-turn loading, stream
  preview determinism, composer input timing, and tool-pill lead layout.
- Cross-platform CI: macOS/Linux/Windows compile and clippy fixes for
  platform-gated test code (`PermissionsExt`, ptsname, TIOCSCTTY casts) and
  slow-runner timing budgets.

### Performance

- WebUI hello snapshots ship working sessions first, fit each session into a
  turns budget, and keep duplicated ledger rows and megabyte diffs out of the
  snapshot.
- Large WebSocket frames are gzip-compressed; streaming preview frames are wire
  deltas instead of repeated full text.
- Large turns render with bounded DOM and lazy diff parsing; composer typing is
  isolated from full timeline layout.

## [3.0.2] - 2026-11-09

### Added

- Chain-of-thought context replay: native tool-call turns uniformly carry
  reasoning back into the prompt (`model_reasoning` role mapping), and
  non-streaming responses synthesize a reasoning delta from the full JSON
  body (OpenAI-compatible `reasoning_content` and Anthropic thinking blocks).
  Providers that reject `reasoning_content` degrade dynamically and the
  refusal is remembered for the session. Settings gains a menuconfig-style
  surface with a chain-of-thought toggle (enabled by default).
- Queued timer badge with a live countdown; a queued prompt whose timeout
  expires enters the current conversation immediately.
- `run_bash` accepts `command` as an alias of the `cmd` parameter.

### Changed

- Prompt-context governance rework: precise per-delta visibility filtering
  and compression re-injection; the session work file injection wording now
  describes iterative update/condense semantics.
- Protocol: chain-of-thought segments carry a distinct heading
  (`## ASSISTANT (thinking)` / `<ASSISTANT kind="thinking">`) separated from
  the final reply, and Markdown assistant section headings are standardized
  to protocol role names. Consumers that parse assistant sections must
  recognize the thinking heading.
- The Host publishes settled previews immediately: `final`, `intermediate`,
  and thinking frames bypass the 150 ms broadcast throttle and flush in
  order, so the working trailer and star attribution reflect real
  model/local-work state without lag.
- Debug browse renders large-file previews with a header truncation notice
  instead of refusing the request.

### Fixed

- Long-session compaction retries on every turn while the provider-reported
  usage or the dynamic estimate exceeds the prompt budget, so observed
  over-budget prompts can no longer ride a stale compressed-context latch.
- Global title tooltips survive scroll bursts and streaming re-renders:
  scroll re-anchors the tip under the pointer via the active element's live
  rect, and pointermove re-activates hints when a re-render replaces the
  hovered node.
- The web session stream suppresses a provisional answer preview whose text
  repeats already-retained narration; mailbox detail rows stay visible;
  markdown tables and plain-text fences wrap instead of overflowing; the
  upgrade panel no longer doubles the `v` in version labels.
- `run_bash` safety scanning no longer flags `&` inside a heredoc body when
  whitespace precedes the delimiter, and the CLI preflight rejects unknown
  web options before any workspace side effect.
- Session Insights merges resource sampling into one pipeline and refreshes
  the statistics page on probe completion.

### Tests

- Endpoint acceptance hardening for platform symmetry: catalog e2e gains
  Chrome discovery, import/share e2e covers macOS Chrome, and the browser
  WS fixture handles 64-bit frame lengths.
- Browser acceptances gain slow-runner budgets: stream preview determinism
  (network-outage abortive resets, settled-preview flush) and runner-adaptive
  assertions for the tool self-test entrypoint.
- Chain-of-thought guards: exactly-once cross-turn attachment, refusal-probe
  exact matching, and context persistence across turns.
- The global title tooltip scroll survival is covered by a real-Chrome
  acceptance; `run_bash` alias and heredoc scanning have regression guards.

## [3.0.1] - 2026-11-08

### Fixed

- Long-session context compaction now fails closed. When the
  provider-reported prompt token usage or the dynamic compressible estimate
  reaches the full `max_llm_input_tokens` budget, the compaction requirement
  is re-raised on every turn, bypassing the exhausted-latch suppression.
  Previously a chars/4 estimate drift on non-English content could grow the
  prompt past the budget while one exhausted quality follow-up permanently
  suppressed the automatic compaction, leaving every further request failing
  against the model.

### Tests

- Regression coverage: the compaction requirement survives the exhausted
  follow-up latch when the provider-reported usage is over budget, and
  Chinese content whose local chars/4 estimate stays below the budget still
  triggers compaction once the provider reports an over-budget prompt.
- Browser acceptance hardening for slow runners: session-insights samples
  the light-theme hover only after the cross-fade settles; the sticky
  composer assertion tolerates 1.5px of subpixel scroll rounding; the tool
  self-test entrypoint budget covers nested PowerShell cold starts (30s);
  the streaming network-outage scenario resets the connection abortively on
  every attempt so the network-error interruption stays observable.

## [3.0.0] - 2026-11-07

### Added

- aarch64-unknown-linux-gnu joins the prebuilt release matrix as a fifth
  target. Linux builds (x86_64 and aarch64) are produced with cargo-zigbuild
  against a glibc 2.31 baseline (Ubuntu 20.04 LTS or newer), and the packaged
  README-ASSETS documents the Linux requirements (glibc 2.31+, bash) per
  target while the macOS/Windows packages stay free of the Linux section.
- The system prompt carries an instance containment note when the runtime
  runs inside a governed cgroup/job facility, asking spawned work to stay in
  the managed process tree so governance and diagnostics keep working.
- Thinking gets an inline window with a display toggle; debug dumps record
  thought content and keep the most recent 50 model responses.
- Settings -> System -> "Show answers as they arrive" gains a nested sub-setting
  "Collapse interim conversation after the task finishes" (default off). Off
  keeps the interim conversation and tool rows expanded beside the final answer
  after the task ends and across reloads; on restores the classic fold into the
  collapsed Thought/Action frame. The choice is browser-local and toggling it
  applies immediately in both directions.

- In-app self upgrade in Settings -> System: check for a new release, download
  the official prebuilt archive with a live progress bar, verify the sha256
  sidecar, stage and `--help`-validate the new binary, replace the running
  executable (atomic rename on Unix, rename-then-move on Windows), and finish
  with a Chrome-style restart button. MEM workspaces, sessions, credentials,
  and user configuration are never touched; a failed upgrade leaves the
  current binary untouched.
- Upgrade restart hands the workspace over to a replacement process: the old
  process spawns the replaced executable on the same port (token preserved),
  exits gracefully, and the browser reconnects to the replacement.
- `tar.gz` release archives for Windows alongside the zip, giving the in-app
  updater one uniform archive format on every supported platform.

### Fixed

- Multi-session streaming benchmark fixtures no longer crash on 64 KiB
  WebSocket frames: every hand-written frame encoder (multi-session-cpu,
  memo tooltip, image attachment, tool presentation) implements the 64-bit
  extended-length branch, and the multi-session benchmark carries
  regression budgets (zero page errors, long tasks, main-thread time)
  enforced by the performance guard.
- Browser acceptance scripts discover Chrome through CHROME_BIN and a
  platform candidate list that includes the macOS application path instead
  of hard-coded Linux paths. catalog-endpoint-e2e additionally repairs its
  stale assertion chain (Chrome discovery, template-switch URL semantics
  aligned with the user-owned address retention design, effort option
  count, property-based value assertions, and budget-scoped selectors for
  the context-window custom field) and now passes end to end.
- Model transport test fixtures no longer trust ambient proxy environment
  variables; the dedicated proxy smoke keeps production proxy discovery.
- Admission-time runtime notes (process scopes, config notices, state
  reminders, memory prechecks) are committed before the user entry that
  closes its delta, so a first message after a restart is no longer
  sandwiched between runtime notices.
- Native mode renders the built-in tool catalog as tool names only; full
  parameter schemas arrive through the API tool parameters, with the
  inline (no-tools) mode keeping the complete catalog.
- The timer queue-timeout field is usable again (a checkbox CSS class was
  forcing it into a 13px square).
- Mailbox single-line rows no longer stretch the layout horizontally;
  long previews ellipsize and expand in place, and bodies wrap.
- The Stop interruption banner is no longer dropped by preview throttling.
- Clearing context reports connection errors instead of failing silently.
- The endpoint collapse control shows the active endpoint name on hover.
- run_bash returns a cmd alias hint when `command` is used, and raw_chat
  retrieval fallback keeps only user entries.
- Comment-only SSE streams are no longer treated as response bodies.
- Rate-limit switching consumes the latest endpoint route before retrying.
- Context application deduplicates work and back-pressures command sends;
  background shell jobs are bounded to 32 concurrent.
- Timer merges no longer overwrite user edits with stale Core projections.
- Context reduction trailers state the trigger first and match the
  runtime's actual reinjection checklist.
- macOS gating tests scope their platform locks locally and no longer race
  on HOME; Session Insights memory shows the real working set versus
  reclaimable cache.
- Thinking tail cleanup, blank-thought rendering, header control
  centering, and light-theme popover contrast fixes.

### Performance

- Statistics page and Session Insights polling dropped to a lower CPU
  profile while keeping the sampling cadence for pinned dashboards.

- `scripts/package_release_assets.sh` resolves a relative output directory
  before archiving from inside its staging directory; release backfills no
  longer fail with `tar: Failed to open` on a relative `dist-assets` path.


## [2.5.0] - 2026-10-18

### Added

- Session timers end to end: a `timer` built-in tool with authoritative host
  scheduling, Web timer panel (create/toggle/delete with confirmation, prompt
  clamp/expand/inline edit, fired-entry tinting and badges), terminal action
  rendering, and user-language lifecycle rows.
- Browser-local persistence of unsent composer drafts per Session.
- A warning when the active endpoint cannot read image attachments, derived from
  documented input modalities exposed by the capability catalog, covering queued
  attachments and both themes/widths.
- Tool result size on action finish plus compact pipe-delimited size and elapsed
  metadata on tool rows.
- Opt-in restore of the last shutdown's dynamic prompt context on startup, with
  graceful degradation to history-only restore when the snapshot is unusable.

### Changed

- Composer keystrokes stay local behind a throttled write-through, so heavy
  history no longer rerenders the whole thread per key; submitting inside the
  throttle window still sends the complete live text.
- System settings merge tool-result length and context-compression threshold
  into one aligned card with dropdowns; Session list and chat header are denser.
- Applying an endpoint catalog template keeps user-entered values; interruption
  copy is localized.

### Fixed

- `raw_chat` history search now reports real timestamps for
  `turn_<millis>_<sequence>` ids, restores newest-first ordering, honors
  after/before windows, and no longer lets a busier sibling session crowd out a
  scoped session's records.
- A command child that exits without reading stdin is reported by its own exit
  status instead of a spurious `command_input_failed` under scheduler jitter.
- `task_finished` summaries stream as an optimistic preview so answers appear
  while the turn closes; repair and error notices are explicit and visible in
  the stream UI, and the action-result heading is reserved for real tool
  results.
- Browser acceptance gates are portable across remote runner hardware: startup
  budget raised to 30s and the typing median ceiling to 120ms with unchanged
  structural regression guards.

### Compatibility

- Timer prompts are the work assignment for the fired run; clients must render
  timer lifecycle from host projections rather than inferring state locally.
- See [2.5.0 release notes](docs/release-notes-v2.5.0.md) for highlights,
  upgrade guidance, and platform boundaries.

## [2.4.0] - 2026-10-09

### Added

- Configurable, persisted context-compression thresholds and manual Web context
  compression with live status; complete prompt-context restore and safer
  supplement handoff.
- Multi-instance `timem attach`, selectable streaming terminal Sessions, and
  interactive working-directory recovery.
- Endpoint-sharing controls, persistent native-tool capability negotiation,
  provider-aware protocol admission, and runtime resource observations.

### Performance

- Immutable caching and precompressed gzip for hashed Web assets; lazy-loaded
  Markdown plugins and progressive newest-first Session restoration.
- Bounded runtime observation, debug/history, terminal, and endpoint-sharing hot
  paths; ordered browser event batching with suspended-frame fallback.
- Healthy native HTTP connection reuse with failed-transport retirement.

### Fixed

- Command stdin backpressure now shares the execution deadline with process
  waiting; concurrent output draining, partial-write handling, EOF, and bounded
  failure diagnostics prevent deadlocks and false success.
- Bounded post-exit output capture, macOS process-group liveness/cancellation,
  safe filesystem sampling, and cross-platform process lifecycle regressions.
- Restored history identity collisions and stalled browser outline geometry.

### Removed

- Standalone Terminal-Bench evaluation tooling from the product repository;
  product regression tests and performance gates are retained.

### Compatibility

- macOS cleanup is conditional on descendants remaining in the managed process
  group; deliberately escaped processes are outside that guarantee.
- Context-tool integrations must use the current `context_compress` schema.
- See [2.4.0 release notes](docs/release-notes-v2.4.0.md) for the full highlights,
  upgrade guidance, and platform boundaries.

## [2.3.3] - 2026-09-29

### Added

- Manual context compaction from the WebUI ctx menu: works mid-turn via a
  mailbox marker with a 10s dispatch timeout, or a direct-resume turn when
  idle; manual trailer wording persists across retries until success, with
  live compacting/pending UI states.

### Changed

- Stream working trailer shows the model request count and a waiting-model
  indicator; running tool rows show live per-second elapsed.
- Memo notices report "updated" when an existing memo is replaced.

### Fixed

- Parse stringified string-list arguments as JSON so brackets never leak
  into first-touch reminder paths.


## [2.3.2] - 2026-09-28

### Added

- Emit a `core.context.compress` `phase=requested` topic when the forced
  shrink threshold is crossed; the WebUI shows a live compacting notice with
  an indeterminate meter, and the completed notice includes percent-off.

### Changed

- A `task_finished` turn resubmits unconsumed user supplements as a new
  turn instead of stranding them; stopped/error turns stay fail-closed.
- The live stream retains every dynamic activity until the authoritative
  turn end; collapsed tool-run groups show a bare xN count without verdicts.
- Memo notices drop the icon chip background and distinguish agent-deleted
  vs runtime-force-deleted wording.

### Fixed

- Compile `tungstenite` on all targets so `timem attach` builds on Windows.
- Canonicalize first-touch note test expectations for macOS/Windows paths.
- Gate the timing-sensitive supplement dispatch-timeout test to unix and
  relax the shutdown-detach timing bound for CI jitter.


## [2.3.1] - 2026-09-28

### Added

- Challenge a same-turn memo delete followed by `task_finished` once before
  accepting the finish, with goal-semantics wording.

### Changed

- Replace the memo finish guard's post-deletion block with a one-shot
  re-verify trailer on the next request; attach it on every prompt build
  path before the response protocol trailer, and drop per-round memo
  restating.
- Fuse the memo pin into the working indicator arc; the memo tooltip now
  renders via a portal with fixed positioning and viewport-adaptive
  placement so it is never clipped or covered.
- Count native exchanges in the periodic reasoning review threshold;
  maintain message element counts incrementally at write sites.
- Refresh the debug statistics page in place to keep the browser find bar
  open.


## [2.3.0] - 2026-09-27

### Added

- Add the `task_finished` tool (renamed from `turn_finished`); plain text no
  longer ends a turn, and the sub_answer interim tool is removed.
- Add the `memo` tool with a runtime-held long-task reminder, a `core.memo`
  topic, a WebUI memo indicator with hover content, and a finish guard that
  intercepts premature task_finished calls while a memo is active.
- Persist the active memo beside the prompt-context snapshot; after a restart
  it goes inactive by design and the resume notice tells the model to recreate
  it if necessary.
- Make `timem attach` a full interactive client: session selector, live
  streaming, supplement submission, decision replies, cancel and stop
  commands, and theme-matched prompts.
- Ship a self-describing model endpoint store with import from codex and
  claude CLI configs, batch deletion, and custom max-context options.
- Add first-touch readfile path reminders and edited-file tracking.
- Show a dim elapsed-time label with hour/day tiers beside the stream working
  trailer dot.
- Browse the debug directory in a new tab; render HTML debug files natively.

### Changed

- Render the task_finished summary as the turn's authoritative final answer in
  the Web answer area and attach.
- Reset the context meter immediately when the working context is cleared, with
  a compact clear action at the end of the ctx line.
- Apply endpoint reasoning effort only to critical model requests; add an Off
  option.
- Align the context_compress checklist with the runtime prompt.

### Fixed

- Publish turn_updated after sub-answers land so attach always renders them.
- Order the chat message stream by creation time.
- Keep attach from stalling silently on >16MiB hello snapshots; surface
  recoverable socket errors.
- Make the memo indicator chip theme-neutral and open its tooltip away from
  the sidebar.
- Relax model-endpoint input token limit validation and show save errors.

## [Unreleased]

- Built-in `timem-aboutme` (formerly `self-modify` and `make-ep`) is the on-demand entry for Agent-driven changes to its own configuration and lets Web Agents create or edit live model endpoints from deployment docs, with one-time confirmation and declarative custom Chat reasoning and continuation settings.

### Changed

- Built-in Skills (`timem_diagram`, `timem-aboutme`) are now system settings:
  the Agent-level panel shows them as system on/off instead of per-Agent
  switches, and a system change applies from each Agent's next turn on.
  Upgrading from a pre-system-settings MEM keeps the explicit opt-outs it can
  prove: a legacy list that omitted `timem_diagram` stays off, but
  `timem-aboutme` (shipped later than most legacy lists) turns on when the
  old file has no row for it, since such a file cannot record a decision about
  a Skill that did not exist yet. A user who had turned the guide off under
  its former name `self-modify` and wants it off again turns it off once in
  the system Skill settings; the explicit new-format list is never rewritten
  by the migration.

### Fixed

- A user stop issued while provider-native context compaction was in flight no
  longer gets swallowed: the transport's cancel poll only observes the flag,
  the compaction attempt ends the turn as `CancelledByUser` instead of falling
  back to the model-driven path, and no further model request is made.
- Ctrl+C shutdown no longer fails with `prompt_context_export_failed:<session>:
  prompt_context_export_timeout` when a session is still mid-model-call. The
  bounded export wait is reported as an expected skip instead of failing the
  shutdown (the single-use snapshot rule is unchanged: a context that cannot be
  exported is not resurrected), and post-serve errors are reported as
  `Timem Web shut down with errors.` rather than `could not start`.
- The Session sidebar's "move to team" dropdown no longer has its clicks
  swallowed by the next Session row: the sortable row wrapper is always
  transformed (one stacking context per row), so the row with an open menu is
  now lifted above its sibling rows.
- Source installers now check both Rust and Cargo before fetching dependencies.
  They reuse a compatible toolchain or provision Rust 1.89.0 with rustup without
  switching an existing default. Fetch only requests native dependencies.

### Added

- Shipped example template for the Kivy llm-gateway (example host) model
  `kivy-deepseek-v4_1-flash-1214` under `docs/examples/catalog/`, loaded via
  `TIMEM_MODEL_CATALOG_DIR` with no Rust change: its Chat Completions wire is
  the plain top-level `reasoning_effort` enum, so it rides the generic `openai`
  provider with the existing `enum_body_field` handler (the same binding the
  bundled GPT Chat templates use). `required` tool_choice stays unsupported,
  limits are live-probed (1,048,576 context; 384,000 max output), and the
  endpoint defaults to a 28K context length via `max_input_tokens`.
- Prebuilt release assets: publishing a Release now builds and uploads
  `timem-vX.Y.Z-<target>` archives (Windows x64 zip; macOS Apple Silicon/Intel
  and Linux x64 tar.gz) with `.sha256` sidecars through the new
  `Release assets` workflow and `scripts/package_release_assets.sh`.
- One-command networked upgraders `upgrade.sh` and `upgrade-online.ps1`:
  resolve the latest Release for the current platform, verify the checksum,
  stop Timem (Windows), back up and atomically replace the installed
  executable, and roll back automatically when the post-install check fails.

- Track first-touched readfile paths per prompt context and inject a one-time
  module-boundary reminder for a newly touched directory and a module-function
  reminder for a newly touched file. Context compaction resets the tracking so
  post-compaction reads trigger the reminders again.

## [2.2.0] - 2026-09-15

### Added

- Localize the Web interface in Chinese and English.
- Support pasting screenshots into the composer for visual question answering.
- Bind Sessions to stable model endpoint IDs across restarts and edits.
- Introduce structured `user resume directly` prompt entries.
- Materialize never-dispatched Web queue input as `queued_interrupted`
  interrupted history after a runtime restart or confirmed MEM switch so it is
  never resumed as a task.

### Changed

- Reveal stream responses incrementally with a retained live thought and
  layout-stable tool archiving.
- Fold retired stream tool rows under the collapsed Tools control with a
  static running dot and a compact elapsed label.
- Render tool results in a beta display mode with a compact live rhythm.
- Show working Sessions with a chat-synced breathing dot in the sidebar.
- Refine response trailers and tool prompt guidance.
- Include a bounded original command in the Shell STILL RUNNING table.

### Fixed

- Classify response-header send failures as retryable network errors.
- Pin the Chrome acceptance suite to `prefers-reduced-motion: no-preference` so animation assertions no longer inherit the host OS accessibility setting.
- Stabilize stream tool handoff, audit SSE failures, answer outline refresh,
  and tool collapse timing.

## [2.1.0] - 2026-09-04

### Added

- Add Web Session groups, sortable navigation, a permanent Unsorted group, and
  a refined responsive layout with a docked composer for long conversations.
- Add platform-native command tools: Bash on macOS/Linux and PowerShell on
  Windows, with native lifecycle, pipeline, and CI coverage.
- Add configurable Claude/Codex external skill discovery and enable tool
  discovery by default in the Web interface.
- Add one-line installation and update commands for macOS, Linux, and Windows.
  Online installs use formal GitHub Releases, clean temporary source, preserve
  user data, and show concise mode-aware run and update guidance.

### Changed

- Harden model HTTP transport with same-origin redirect policy, protected
  credentials on cross-origin redirects, per-endpoint private CA support,
  bounded request/response handling, and richer redacted diagnostics.
- Unify confirmed Session continuation and runtime identity delivery so resumed
  work keeps the intended Worker and Session context.
- Strengthen Shell job lifecycle and memory scoping so completion events are
  ordered and refreshed at the model-request boundary.

### Fixed

- Retry transient model disconnects and temporary local-address exhaustion
  instead of treating them as permanent failures.
- Fix Windows MEM lock handoff races, stale Web transport-cache overwrite, and
  audit-retention recovery from stale manifests.
- Keep the Web composer and sidebar controls reachable across long output and
  constrained viewport sizes.
- Fix one-line installer execution through standard input and prevent online
  installs from exposing temporary paths or obsolete Git-based update advice.

## [2.0.0] - 2026-08-31

### Added

- Add a repository-level `AGENTS.md` development constitution covering durable
  architecture, coding-quality, testing, performance, compatibility,
  documentation, and delivery requirements.
- Add `core/platform` as the `timem_platform` crate, with a public platform API,
  shared Unix primitives, target-gated macOS/Linux implementations, and migrated
  behavioral tests.
- Add a semantic-layout architecture guard with negative fixture tests proving
  that legacy directories, reverse dependencies, and escaped process primitives
  are rejected.

### Fixed

- Move ordinary next-task delivery from the browser-local completion loop into a
  bounded Host-owned FIFO. Multiple tasks submitted during active work now keep
  running in order in the same live runtime even if the browser locks, disconnects,
  refreshes, or closes; legacy local rows migrate in order, while explicit pause
  remains respected. Stop still preserves queued next tasks, and a runtime process
  restart remains the hard Stop boundary that discards persisted next-turn intent.

### Changed

- Remove the transitional `timem_web` Cargo package identity. The unified Application package
  and executable are now both `timem`; Cargo commands use `-p timem`, while installers may
  retain `timem-web` only as a symlink or forwarding command shim.
- Complete the runtime-root migration by moving the former top-level `timem_web/`
  source tree to `applications/timem/`, then unifying its Cargo package and binary as
  `timem` while making the Application a product composition
  root rather than an architectural dependency layer.
- Route the Shell's synchronous Turn access through the reusable
  `bridges/in_process` boundary, which now depends on `core/session` and
  `core/ui_contract` instead of directly on Agent. The Bridge is the shared path
  for all same-process Rust Interfaces; desktop, FFI, and IPC modules remain
  absent until a real consumer and executable tests exist.
- Update the repository README, development constitution, architecture diagrams,
  module boundaries, test strategy/handbook, semantic-layout migration record,
  scripts, CI, installers, and local documentation links to the completed layout.
- Move the terminal Interface to `interfaces/shell` and the browser Interface to
  `interfaces/web` while preserving the reusable `timem_shell` package contract and using
  `timem` for the unified Application package.
- Deliver one real `timem` executable: Web launches by default and `timem --shell`
  launches the terminal Interface. Installers migrate old independent binaries in
  place and retain `timem-web` only as a symlink or forwarding compatibility shim.
- Update build, install, CI, documentation, Web evidence-matrix, dependency-license,
  and performance gates to use the semantic project layout. License validation
  now fails closed if no dependency packages are actually scanned.

## [1.3.0] - 2026-08-30

### Added

- Add a Linux/macOS runtime disk-I/O gate that measures only the fully started Timem process tree across idle and real model/action work, fails above 500,000 B/s average combined reads and writes, and uploads a JSON report from CI.

- Add Web performance tracing under the existing `--debug` switch in the shared PID diagnostic directory with command-correlated browser/server stages, fixed 20 MiB in-place wrapping, browser hot-path microbenchmarks, and a reproducible diagnosis guide.

### Changed

- Render Web Chat sub-answers newest-first inside an independent compact disclosure matching Thought/Action, with a restrained green-tinted answer surface. When the final answer arrives, Chat and Thought/Action automatically collapse once and remain under explicit user control afterward.

- Replace the Web Thought/Action process panel shadow with a fine theme-aware border while retaining progressive top/bottom scroll-edge fades.

- Reworked Web Session switching around a two-entry LRU of presentation-only
  timeline panes. Warm A/B switching now reuses parsed Markdown and mounted Turn
  DOM without duplicating composer or queue side effects; inactive panes freeze
  their last visible snapshot, completed Turns retain stable layout containment,
  and navigation geometry work is coalesced to one pass per animation frame.

- Replaced the durable Web semantic-event replay journal with an in-memory,
  linearized delivery stream. Connected event publication no longer performs
  journal reads, rewrites, or fsyncs; reconnects, sequence gaps, and lag recover
  from a full authoritative snapshot. Browser command durability, deduplication,
  Core delivery state, restart recovery, per-MEM process ownership, and
  multi-tab convergence remain intact.

### Fixed

- Keep MEM-wide maintenance out of ordinary work: history and audit appends no longer trigger scans. The fallback reconciliation becomes due after six hours of cumulative Timem runtime across restarts, checkpoints only a tiny per-MEM state every 15 minutes, runs only while all Sessions are idle, and serializes against browser mutations. A 16 MiB audit-segment rollover may add one lightweight maintenance hint without scanning. Settings policy saves remain immediate, while the Top temporary-file scan occurs only when the user opens Memory settings or presses Refresh.

- Bound high-frequency persistence work by replacing whole-file action-audit rewrites, API-audit directory scans, chat-history index rebuilds, and unbounded tool-job output reads with per-Turn bounded snapshots, manifest-backed incremental segments, length-validated history indexes/retention summaries, and UTF-8-safe output tails. Legacy audit/history layouts migrate under lock with recoverable state rebuilds; action-audit upgrades merge old single-document, per-Turn, active-checkpoint, and segmented sources idempotently by Turn id, preserve unreadable legacy files, and delete a legacy source only after its valid records are committed. The architecture now defines scanning as a migration, recovery, explicit-maintenance, or threshold-reclamation operation only.

- Store large API-audit JSONL data in physical 16 MiB slices with validated per-slice time/count summaries. Audit appends now touch only the active slice, capacity cleanup deletes complete oldest slices, age retention deletes fully expired slices and rewrites only cutoff-crossing slices, and ordinary chat-history appends no longer wake the global temporary-retention worker. Legacy single JSONL files migrate once by sequential slicing instead of being repeatedly parsed and rewritten.

- Keep long-chat scrolling stable without giving up warm Session switching.
  Variable-height Turn cards no longer use intrinsic-height `content-visibility`;
  ordinary chat scroll frames derive user-message and Markdown-outline state
  from cached offsets instead of scanning DOM geometry; outline collision
  updates use visibility/intersection invalidation; hidden or distant cached
  answers do not retain active scroll listeners. Content, size, outline, and
  Session-activation changes still trigger bounded geometry refreshes so scroll
  position restoration, message navigation, current-section tracking, and
  outline avoidance remain accurate.

- Refine the Web long-answer Markdown outline: its collapsed control is now a compact bookmark-only tab placed clear of the left sidebar, its disclosure arrow and drawer styling are more precise, and the user-message bubble navigation dynamically preserves distance from the reading column while degrading through no, partial, and full outline overlap only as horizontal space becomes constrained.
- Keep large Web chat-search result sets in a bounded scroll area and prevent result rows from shrinking into unreadable stripes.
- Recover provider `length`/`max_tokens` responses whose native tool arguments end mid-JSON: retain the received response and argument fragment in the repair context, then request one smaller complete step and continue iteratively instead of surfacing `invalid_tool_call ... EOF` or expanding the output limit first.
- Keep Web Session Worker disclosure behind the host `--debug` option so normal launches do not expose an unfinished capability; debug launches retain the attached Worker hierarchy panel. Session names start at the left edge, and hover/focus controls remain on the right.
- Reduce Web Session-list row height and vertical padding for a denser sidebar
  while preserving status indicators, disclosure controls, and touch behavior.
- Speed up Web Memory settings temporary-data discovery by filtering directory
  entries before reading file metadata, retaining only the largest 100
  candidates during traversal, and reusing the result when reopening the same
  MEM instead of automatically rescanning it each time.
- Fixed Web Markdown math normalization so multiline `\[...\]` and custom
  display formulas remain isolated block-math nodes instead of swallowing the
  following Markdown, and number-leading inline formulas such as `\(2P\)`
  are no longer mistaken for currency. Display formulas also receive adaptive
  vertical breathing room so multiline fractions, boxes, and aligned equations
  render at their natural height without clipping.
- Make local `timem-web` launches use only the loopback port without an access token; `--public` continues to require a rotating token for browser, API, upload, and WebSocket access.

- Render Web polling actions as a dedicated `Poll` activity with a clock icon, live `mm:ss` elapsed time, and the polled command on a second line.

- Clarify polling exit-code semantics while preserving the standard Bash result
  structure: `status` describes the polling lifecycle and `exit_code` is the
  last `loop_cmd` exit code; a waited task's own exit code must be read from its
  status file, wait result, or remote API.

- Let non-empty `TIMEM_*` process environment values loaded with `source env`
  override restored Shell Session configuration, while keeping command-line
  options highest priority and retaining cached values when the process
  environment only contains an empty value.

## [1.2.0] - 2026-08-26

### Highlights

- Added adaptive provider-native tool calling for OpenAI-compatible Chat,
  OpenAI Responses, and Anthropic APIs. The default `auto` mode probes support,
  preserves ordered tool-call/result history, supports negotiated parallel
  calls, and falls back to the existing inline XML/JSON protocol when needed.
- Added a durable MEM-wide Role library for reusable working methodologies.
  Roles can be created, edited, grouped, reordered, and combined per message so
  users can assign specialized ways of working across Sessions and tasks.

### Changed

- Refined the Web composer and Session navigation: Session names are smaller,
  cwd is shown only below the composer text area, and a subtle divider separates
  the text area from the cwd/actions row.
- Polished the sidebar brand alignment, moved Session worker disclosure into
  the left gutter on row hover, and made expanded worker names use a fixed-width
  hierarchy rail so deep parent/child nesting no longer consumes the name area.
  Worker labels remain normal weight, and endpoint model summaries use the
  shared model glyph.
- Added a centralized `agent_core::os` abstraction with initial macOS and Linux
  implementations for host/version detection, shell paths, default config
  directories, browser and terminal launch commands, and process-group
  lifecycle operations. The model-facing `run_bash` description now dynamically
  includes the detected host OS and `/bin/bash` versions.

### Fixed

- Stream large model request bodies through curl stdin instead of embedding them
  in curl configuration lines, removing the approximately 100 KiB failure mode
  for long multi-turn contexts while preserving cancellation and inactivity
  timeout behavior.

### Removed

- Removed unused capability `output_schema` declarations and parser state.
  Tool manifests now describe fresh model submissions with `input_schema` and
  describe executor-owned evidence with `prompt_result`.

## [1.1.3] - 2026-08-15

### Added

- Use the existing Timem logo as the browser tab icon in both development and
  the production Web bundle embedded in `timem-web`.

## [1.1.2] - 2026-08-14

### Fixed

- Install release binaries by atomic replacement so rerunning `./install.sh`
  while `timem-web` is active does not leave the installed macOS executable
  terminating immediately with `SIGKILL`.
- Keep `timem-web` startable when recoverable replay, command-dedup, MCP, or
  Session-index state is malformed. The original bytes are retained in private
  diagnostic backups before a safe cache reset or valid-record repair.
- Reuse an authenticated URL across repeated page opens for the lifetime of one
  Host, and continuously verify clean shutdown plus immediate restart in CI.
- Run performance thresholds against optimized release binaries and
  synchronize process-cancellation tests on actual child startup so public
  macOS and Linux CI results do not depend on shared-runner scheduling speed.

All notable changes to TimemAi are tracked here. This project follows a
pragmatic Keep a Changelog style: newest changes first, with release sections
for tagged versions and an `Unreleased` section for work not yet tagged.

## [1.1.1] - 2026-08-14

### Fixed

- Serialized Session index read-modify-write operations across threads and
  processes, and replaced the index atomically after a durable write. Concurrent
  Web Sessions can no longer observe a truncated JSONL index or overwrite one
  another's Session record.

## [1.1.0] - 2026-08-14

### Added

- Added durable, correlated browser command delivery with stable command IDs,
  explicit accepted/committed/rejected acknowledgements, reconnect replay, and
  per-Session ordering across browser tabs and sockets.
- Added a sequenced semantic event journal with cursor replay, bounded
  compaction, snapshot fallback for expired cursors, crash-tail repair, and
  isolated concurrent restore batches for multiple working Sessions.
- Added durable queued-message editing, deletion, reordering, immediate send,
  automatic next-message dispatch, and cross-tab synchronization without
  persisting API keys or MCP secrets.

### Changed

- Made Timem Web the recommended interface: install, run `timem-web`, then
  click the current model name to configure the selected Session's API key,
  model, protocol, and Base URL in the browser.
- Tightened the Web content-security policy, bounded recovered browser storage
  and long-running event journals, and kept the production Rust build free of
  warnings.

### Fixed

- Closed races around final answers, late supplements, cancellation, queue
  mutation, Session deletion, mem switching, command acknowledgement loss,
  reconnect gaps, and multi-Session startup recovery.
- Prevented raw and sequenced authoritative events from being reduced twice,
  and preserved accepted user work across WebSocket disconnects and Host
  restarts.

## [1.0.4] - 2026-08-13

### Fixed

- Unified the Rust workspace, embedded Web host, and frontend package version
  metadata so every Timem Web release reports one authoritative version.
- Added a release gate that rejects mismatched Cargo, Cargo.lock, and frontend
  package versions before tests or packaging begin.

## [1.0.3] - 2026-08-13

- New environments now store runtime data under hidden `.timem_data/` by
  default, while unconfigured installations with an existing legacy `data/`
  directory continue using it for upgrade compatibility.

- Stabilized long-session scrolling by removing competing viewport auto-scroll controllers and disabling native anchoring on the managed conversation viewport.

- Improved final-answer Markdown readability with theme-specific semantic colors for inline code and syntax highlighting; key formatted-text color pairs are now guarded by WCAG AA contrast tests.
### Added

- Added Session-scoped MCP tool management for local stdio, Streamable HTTP,
  and legacy SSE servers. Enabled tools enter the same prompt, validation,
  execution, topic, and audit pipeline as built-in capabilities.
- Added Web configuration for replacing or clearing an idle Session's API key.
  Opening settings loads an existing value through an authenticated,
  request-scoped reply and displays it masked by default; the eye control
  toggles visibility without putting credentials in snapshots, broadcasts,
  prompts, or audit.

### Changed

- Replaced model-facing XML action JSON/CDATA payloads with XML-native
  `<actions>`, explicit `<parallel>` groups, tool-id elements, and
  schema-typed argument attributes/children. Tool prompts now expose concise
  nested types without JSON-specific wording; runtime conversion covers
  nullable/union values, tuples, dynamic object fields, large integers, XML
  entities, and literal CDATA. Invalid batches execute nothing, unsafe XML
  constructs are rejected, and action trees have explicit depth/size bounds.
  The runtime retains legacy parsing for existing Session context while new
  prompts teach only the native form.
- Reduced decorative emoji in ordinary model headings, status updates, test
  results, and confirmations while retaining semantically useful emoji.
- Kept Web startup, Session restore, and unrelated agent work independent from
  unavailable MCP servers by moving discovery to bounded background work.
- Kept long conversations and event bursts responsive with an ordered bounded
  browser-command queue, frame-budgeted event delivery, and bounded visible
  turn rendering.
- Cached effective runtime settings with each Session while preserving explicit
  command-line overrides.
- Simplified model-service settings around model, API protocol, and base URL;
  raised the default output budget from `10K` to `20K`; and kept unrelated
  unsaved field drafts intact when one setting is applied.
- Refined the Web settings, cwd, and MCP controls with standard settings and
  secret-visibility icons, quieter workspace context, and clearer action spacing.
- Moved context usage beside the active model as a short progress meter with
  compact `percent/limit` text, and removed the separate diagnostic Activity
  panel while retaining semantic task events and visible host errors.
- Removed the separate service identity/configuration dimension. Web, Shell,
  Session persistence, topics, audit, and profiling now identify model calls
  directly by model, API protocol, and endpoint, and display the model name
  without internal routing prefixes in Web
  headers, Session navigation, and Shell startup/thinking/final status lines.

### Security

- Restricted persisted Session credentials to owner-only storage and kept API
  keys, MCP headers, and MCP environment secrets out of browser projections,
  prompts, topics, and audit output.
- Kept API-key and MCP-secret reveal replies scoped to the requesting
  authenticated WebSocket and cleared browser-held plaintext on panel close,
  Session change, reconnect, mem switch, or save.

## [1.0.2] - 2026-07-24

### Fixed

- Kept Web tool details open by default so active and completed Bash/tool
  commands do not collapse themselves while a task is running.
- Fixed Web session creation defaults so Runtime Settings changes are applied
  to newly created sessions, and dialog-level runtime overrides are reflected
  in the created Session's runtime profile.
- Canonicalized the default Web workspace before validation to avoid registered
  workspace mismatches on equivalent paths.

## [1.0.1] - 2026-07-22

### Fixed

- Fixed Web Thought/Action tool rows so expandable Bash/tool entries no longer
  render a blank chevron-only line or duplicate collapse controls before the
  command detail.
- Increased the live Web working/ToolGen heading size and blue activity pulse
  so an active task is easier to notice than completed work stream rows.

### Fixed

- Public Web startup now prints a directly usable host URL instead of the
  `<server-ip>` placeholder, supports `TIMEM_PUBLIC_HOST`/`--public-host` for
  multi-interface deployments, and skips opening a browser on the server.

### Added

- Added manual per-Session ToolGen preservation. A ToolGen button on each
  completed task can open an optional-guidance dialog, then run a bounded
  temporary Context against that exact source turn to create or update one or
  more runtime-validated reusable scripts. The original final answer remains
  unchanged on success or failure. The composer opens a default ToolRepo side
  panel and shows its count inside the control; ToolRepo supports code search,
  sorting, file tree, README, rename and terminal-open operations.

- Added a local authenticated `timem-web` host with an assistant-ui conversation
  surface, multiple isolated sessions, file attachments, runtime settings,
  GFM Markdown rendering, syntax-highlighted copyable code blocks, completion
  telemetry, context-compaction activity, and persistent theme/font/text-size
  appearance controls.
- Added Web handling for concurrent host-decision topics and 30-second optional
  AGENTS/CLAUDE loading decisions without blocking other sessions.
- Added task-level Web turn envelopes: the original task, mid-turn supplements,
  and approvals remain together; model/runtime work streams in a bounded process
  frame; final Markdown and token/time telemetry are delivered separately below.
- Added live per-session cwd display in Web navigation and above the composer;
  successful `self_tool cwd/chg_cwd` actions update both locations immediately.
- Added per-session context usage above the Web conversation, live current-task
  and latest-call token usage inside the working frame, and authoritative final
  task token/time telemetry for both successful and non-answer turn endings.
- Added per-session runtime profiles for Web sessions. A new session can select
  its model, API/response protocol, endpoint, token limits, approval
  policy, and process-local API key without changing existing sessions or
  exposing API keys in browser snapshots and topics.
- Added explicit Session/Context/Worker ownership for the Web host. Sessions
  own shared runtime profiles, contexts own workspace state, workers carry
  parent linkage and scoped topic identities, and aggregate state remains
  correct when a child worker finishes before its primary worker.
- Added Session-wide task cancellation with primary-only continuation: Stop
  cancels all internal workers, while the next user turn is sent only to the
  primary worker.
- Working-turn input now uses the normal send icon and a concise `继续输入…`
  placeholder while preserving supplement routing inside the host protocol.
- The Web conversation surface now follows assistant-ui's low-distraction chat
  composition: process updates are visually subordinate, all tool calls use
  compact borderless expandable rows, final telemetry is quiet inline text,
  and long workspace paths retain their useful trailing components.
- Default Web sessions are named `Session0`, `Session1`, and so on. Each Session
  can expand in the sidebar to show its scoped `ID0`-style workers and live
  worker states without exposing or changing routing identifiers.

### Changed

- Production CI now installs locked frontend dependencies, runs Web reducer and
  rendering tests, rebuilds the embedded frontend, and builds both CLI and Web
  release binaries on Linux and macOS.
- Install and uninstall scripts now manage both `timem` and `timem-web`.

### Fixed

- Long Web conversations now retain bounded client state while progressively
  mounting only the latest task window. New user tasks stay visible after the
  window starts evicting old DOM nodes, earlier-history loading preserves the
  reader's visual anchor, and overflowing process frames follow new events only
  while the reader remains near the bottom.
- New Web sessions now receive an explicit creation response instead of relying
  on lifecycle timing, disconnected sends no longer create local ghost turns,
  and decision requests render inside their owning session's chat flow so
  concurrent agents cannot overwrite or obscure one another.
- Web turn events now carry stable ids for reconnect-safe deduplication, retain
  bounded per-turn history under burst load, and use `Compact` as the user-facing
  label for context-reduction token statistics.
- Local Web responses now include CSP, no-referrer, and nosniff headers; browser
  command size, upload size/name, workspace selection, and numeric launch
  options fail closed at their host boundaries.
- Web action start/finish topics now coalesce into one lifecycle row, so a
  completed final answer cannot retain a stale `run_bash · running` entry.
- Web activity rendering no longer invents completion/reasoning captions,
  duplicates activity titles, or exposes internal model request/response and
  work-instruction bookkeeping as conversation content.
- Task frames no longer repeat `You` or the active Session name above the user
  message, process stream, and final answer; their existing visual treatment
  already communicates ownership.
- The Session drawer button is now hidden on desktop, where the Session sidebar
  is already visible, and appears only on mobile layouts where it opens the
  off-canvas navigation.
- The chat header no longer repeats the `SESSION` label and active Session name;
  it retains only a subdued model identifier.
- Uploaded files now behave as pending composer attachments: they can be removed
  before sending, long names remain inspectable without breaking the composer,
  the next submitted task consumes them into a compact user-message file row,
  and later turns do not receive stale upload context.

## [1.0.0] - 2026-07-21

Timem 1.0 is the first release with the browser host treated as a first-class
product surface. The terminal and browser hosts share one local-first agent
core, memory/session store, capability system, model transport, and structured
topic protocol.

### Highlights

- Added the authenticated `timem-web` browser workspace built on assistant-ui.
- Added isolated multi-session Web use with per-session model service profiles,
  persistent history, paged restore, mem switching, and cross-host resume.
- Added live Web rendering for Thought/Action work, tool lifecycle, inline
  decisions, supplements, cancellation, runtime disconnects, context compact,
  attachments, Markdown/code output, and final token/time telemetry.
- Added responsive desktop/mobile layout, appearance settings, keyboard and
  accessibility behavior, and bounded rendering for long conversations/output.
- Kept the terminal host as a supported first-class interface using the same
  core and persisted session data.

### Release Quality

- Rust host/core and Web frontend tests pass locally.
- Web frontend production assets are rebuilt and embedded into `timem-web`.
- CI covers Linux/macOS builds, Web tests/build, capability/protocol checks,
  session isolation, resume, cancellation pressure, and performance guards.
- Manual release smoke remains required for Safari, Firefox, iTerm2,
  Terminal.app, tmux, SSH, clean-machine installation, and live-model use.

## [0.9.10] - 2026-07-12

### Fixed

- Rust test functions and fixture corpora now live under each crate's `tests`
  directory instead of being embedded in production implementation files. CI
  rejects new `#[test]` functions under `src` or capability tool sources.

- XML protocol repair now inspects malformed root structure and returns a
  branch-matched correction skeleton. Content placed before `<response>`, such
  as a stray `<free_talk>`, receives an explicit instruction to move every tag
  inside the single root; realtime repair audit records the same guidance.
- XML repair classification is guarded by a 30-case raw-response corpus.
  Consecutive top-level `<response>` documents are rejected as trailing root
  content, while XML examples inside final-answer text remain opaque data.
- Builtin tool callback panics are now contained at the capability registry
  boundary and returned as audited internal action failures instead of
  unwinding through the Timem process.
- `run_bash` and command-backed capabilities now report Unix signal termination
  explicitly. A child command that receives SIGSEGV no longer appears as an
  ordinary `Exit code: -1`, and the current session remains usable.
- Action results are now budgeted before their prompt Delta is committed. If a
  sudden result would push estimated input beyond 95% of
  `TIMEM_MAX_LLM_INPUT`, the large output is omitted and a bounded SYSTEM note
  asks the model to narrow the action or compact context.
- Explicit local `E2BIG` and model service input/context-too-large failures now
  remove the most recent action-result Delta once, append a compact SYSTEM
  recovery note, and continue the same turn instead of immediately stopping or
  retrying forever. The recovery is recorded in the API audit.
- Model request JSON is streamed to `curl` through stdin instead of being
  placed in the process argument list, preventing large prompts from failing
  locally with `Argument list too long (os error 7)` before any HTTP request.
- Model transport now drains stdout and stderr concurrently while retaining
  cancellation polling, avoiding pipe backpressure on unusually large model API
  responses or error bodies.
- SIGINT handler registration now uses an explicit function-pointer conversion,
  eliminating the newer Rust `function_casts_as_integer` warning on Linux while
  preserving macOS behavior.

## [0.9.9] - 2026-07-11

### Added

- Added unified `core.model.response` topic events carrying model status,
  free talk, progress, final-answer metadata, and global working-worker count
  for shell/native/web host rendering.
- Added session-worker runtime state that atomically tracks active worker turns
  across concurrent workers and publishes the count in model-response topics.
- Added runtime `/config` control for `TIMEM_WORK_INSTRUCTIONS` so
  AGENTS/CLAUDE loading can be switched between `silent`, `ask`, and `off`.
- Added audit sidecar JSONL rollover for large API audit files to avoid
  rewriting large JSON audit documents on every event.
- Added streaming JSONL entry counting for `/prof` storage metrics so large
  memory/scratch files are not loaded fully into memory.
- Added `scripts/performance_guard.sh` and CI coverage for large prompt render,
  topic fan-out, and long Thought / Action panel rendering hot paths.

### Changed
- Improved `self_tool` prompt description to remind the model to use `chg_cwd` instead of repeating `cd` in every `run_bash` command, reducing redundant output.
- Default response protocol changed from JSON to XML.
- Consolidated core protocol and shell runtime into agent_core.
- Reorganized capability tools into resources/capabilities/tools/.
- Renamed working action section to working_still_action.
- Renamed foreground bash mode to normal mode.
- Successful assistant responses are now replayed into the next prompt delta as
  raw model output by default; the previous extracted free_talk/final-answer
  replay remains available through `AssistantReplayMode::ExtractedFields`.

- The Thought / Action panel now renders model `free_talk` and progress from a
  single model-response topic before action rows, keeping UI updates coherent.
- Direct shell turns now mark `working_worker_count` as `1` while work
  continues and `0` when the current turn is finished, matching the multi-worker
  topic semantics.
- Startup notices are grouped into a startup status block, and runtime command
  help is routed through `/help`.
- Agent core now caches the fully expanded static prompt and refreshes it only
  when response protocol or capability registry changes.

### Fixed
- Concrete JSON, Markdown, and XML protocol examples are now executed by
  their matching runtime parser in tests, so prompt examples cannot silently
  drift beyond executable runtime behavior.
- Tracked shell jobs (background and timeout) now execute under `/bin/bash -lc` instead of `/bin/sh -lc`, matching normal `run_bash` execution semantics and enabling bash-specific syntax such as heredoc with backticks.
- Heredoc delimiters (e.g. `<<'EOF'`) in tracked background and timeout jobs are now preserved correctly; the runtime no longer wraps the command in a shell wrapper that would corrupt multi-line heredoc syntax.
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Malformed model responses that require protocol repair no longer publish a
  model-response topic from the invalid response before the repair round.
- Observation panel row trimming avoids front-removal loops on long wrapped
  content.
- Model responses with more than two actions now publish observation metadata
  for every action the core will execute, so the UI does not hide later actions.
- Repeated `思考中...` updates now use idempotent transient rendering and do not
  show duplicate `x2` status for a single active turn.
- Startup config tables now keep long env keys such as
  `TIMEM_WORK_INSTRUCTIONS` on one row instead of splitting a trailing
  character into a separate line.
- XML response parsing now ignores protocol-looking tags inside CDATA action
  strings, so valid action args containing examples such as `<status>` or
  `<working_still_action>` are kept as data instead of parsed as control tags.
- XML response parsing now uses a protocol-specific tag scanner for the small
  `<response>` vocabulary. `final_answer`, `free_talk`, and context compact
  `summary` are extracted as raw text and are not scanned for nested protocol
  tags.
- XML response prompt guidance now uses a single strict System Response Protocol
  section, including explicit stream order, mutually exclusive state branches,
  CDATA action JSON, and a final `Protocol Loaded` marker.
- XML response parsing now accepts a whole response wrapped in a documentation
  ```xml fence while still parsing the inner `<response>` through the same
  protocol scanner, and rejects XML replies that mix multiple state branches.
- XML `<action_json>` now passes the extracted JSON text directly to the JSON
  parser and requires a top-level workflow array; old `{ "action": ..., "args":
  ... }` and `{ "order": ..., "actions": ... }` objects are rejected for repair.
- Cross-protocol response tests now assert full action-group structure, not
  only flattened action order, for complex valid JSON/Markdown/XML responses.

- Finished background and timeout job exit updates now include exit status code and
  final output, so the model receives the complete job result without a separate
  follow-up command.
- Tracked shell jobs are reaped by a shared ShellJobWatcher thread using
  Child::try_wait instead of per-pid kill -0 polling, preventing zombie processes
  and improving reliability on macOS and Linux.

## [0.8.1] - 2026-07-03

### Added

- Auto-wrap bare array of action objects as `next_actions` in model response parsing, improving tolerance for non-envelope responses.
- Expanded envelope detection and added Markdown fence stripping for model responses.

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Replaced private fixture data with synthetic test names in core tests to pass `test_contract_check`.
- Applied `cargo fmt` to resolve formatting diffs in CI.

## [0.8.0] - 2026-07-03

### Added

- Added tail-aware KV-cache planning for growing prompt deltas, with replay
  tests that simulate service-side cache matching and guard against the old
  low-hit-rate strategy.
- Added CI coverage for KV-cache replay quality gates and openai-compatible
  cache marker generation.

### Changed
- Default response protocol changed from JSON to XML.
- Consolidated core protocol and shell runtime into agent_core.
- Reorganized capability tools into resources/capabilities/tools/.
- Renamed working action section to working_still_action.
- Renamed foreground bash mode to normal mode.

- Refined the model-facing response envelope wording and regenerated the
  expanded static prompt snapshot.
- Documented the KV-cache tail planning algorithm and replay evidence in the
  architecture and optimization notes.

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Stabilized Thought / Action panel rendering when ANSI color sequences are
  present, preventing visible-width miscalculation during long command/status
  redraws.

## [0.7.1] - 2026-07-03

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Removed Markdown fenced code blocks from the model-facing static prompt,
  response schema summary, and generated tool action examples. This reduces
  the chance that models copy Markdown fences into protocol responses.
- Updated the expanded static prompt snapshot and regression tests to guard
  against reintroducing prompt fences.

## [0.7.0] - 2026-07-03

### Changed
- Default response protocol changed from JSON to XML.
- Consolidated core protocol and shell runtime into agent_core.
- Reorganized capability tools into resources/capabilities/tools/.
- Renamed working action section to working_still_action.
- Renamed foreground bash mode to normal mode.

- Runtime static prompt source now uses `resources/static_v1.md`, a Markdown
  prompt with explicit injection placeholders for response schema, tool catalog,
  and skill headers.
- Capability tool manifests now use JSON Schema style `input_schema` and
  `output_schema` blocks as the executor-facing IDL for `capmgr` inspection and
  generic runtime validation, while prompt rendering derives a concise Markdown
  capability guide from the same manifests.
- Action parsing is now generic over `action` / `intent` / JSON-object `args`
  and no longer extracts concrete tool options in the top-level parser.
  Tool-specific options and validation live in the manifest-backed executor
  boundary, and unknown legacy action names are rejected instead of silently
  bridged.
- Host-adapter boundaries are documented and tested: `agent_core` stays free of
  terminal UI dependencies and keeps C ABI entry points for future iOS/Web
  integrations, while `agent_core` owns model transport behavior.
- Prompt segment rendering now lives in `agent_core::prompt_render`, keeping
  static prompt enrichment and visible delta/slice rendering behind a single
  module boundary.
- A generated read-only static prompt snapshot documents the fully expanded
  `prompt_0` after schema and capability injection; CI checks that it stays
  current.
- Model-facing tool catalog is now a concise natural-language capability guide
  instead of a verbose JSON Schema dump; runtime validation still uses the full
  manifest schemas internally.
- The release-quality skill is now an optional capability overlay example
  instead of a built-in skill compiled into `agent_core`.
- Added a built-in `self_tool` capability for Timem self-inspection:
  non-secret runtime env read/write, memory/audit path reporting, and software
  about/version/process metadata. Memory path env variables such as
  `TIMEM_DATA_DIR` and `TIMEM_SPACE` are protected as startup-only settings.
- Added focused core scenario replay tests for coding inspection, memory QA,
  Timem self QA/env update, and file-writing output workflows.
- Added session-level regression tests for incremental KV-cache prompt planning
  and profiler cached-token accounting.

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Clarified `status:"finished"` protocol semantics in the model prompt and
  schema summary: a finished response closes the current model/action loop, so
  models should use it only with a complete final answer.
- Transient model-service/network failures now retry up to five times with a
  user-visible status line before failing the turn.
- Protocol repair slices now include a focused window around the malformed
  model output, so the model can repair the concrete error without copying an
  oversized response into context.
- Thinking and final status lines now show repair round overhead as
  `⇌N (⚠M)` when protocol repair consumed model calls.
- Protocol repair requests now write structured `model_repair_request` audit
  events with issue, usage, truncation, and repair-count metadata, and also
  append realtime diagnostics to `audit/api_output_repair.json` with the
  malformed assistant response plus the SYSTEM repair message shown to the
  model.
- API payload audit now stores a structured `api_audit.json` document with a
  `version` field and `events` array, while chat-history readers still accept
  legacy JSONL audit files.
- Responses that prematurely combine `status:"finished"` / `final_answer`
  with evidence-gathering `next_actions` are now downgraded to working:
  runtime discards the premature final answer, executes the actions, and asks
  the next model round to answer only from action results.

## [0.6.0] - 2026-07-01

### Added

- Model response protocol now uses `free_talk` plus `continue`.
  Progress can be shown in the Thought/Action panel while actions continue,
  and `continue:false` marks the final user-facing summary.
- Guarded finalize allows `continue:false` plus a final `expect` check to skip
  an extra model round only after runtime-controlled verification passes.
- Unified model-facing memory protocol: `memmgr` now covers durable memory,
  raw chat history, scratch memory, and prompt-context shrink through
  `type`/`op` fields.
- Session-runtime integration tests for `memmgr` durable lookup, scratch
  context offload, and forced context shrink.
- Multi-turn replay integration test covering normal replies, malformed model
  response recovery, durable memory retrieve, scratch context offload, forced
  shrink, audit writes, and observation rendering in one scripted story.
- GitHub Actions CI that runs the same production gate as local development:
  script syntax checks, install logic, contract checks, sensitive scan,
  formatting, full Rust tests, edge regression, release build, real TTY smoke,
  and whitespace checks.
- Thinking status now shows model round count, total token usage, current
  context utilization bar, and latest request token deltas in a compact
  multi-line layout.

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Observation panel wraps long intent/action lines instead of truncating them.
- Observation panel renders action details as child rows under the user-facing
  intent, using tree prefixes for Bash and memory/context activity.
- Observation panel hides model-private `thought` content while still showing
  user-facing action intent and Bash commands.
- Model responses wrapped in prose or fenced JSON are parsed for observation
  events when the embedded response envelope is valid.
- Paste recovery no longer reports an untouched `[ pasted N lines ]` marker as
  edited when stale preserved paste records exist from an earlier return-to-edit
  flow.
- Paste recovery Note menu treats Esc as cancel for the current input activity.
- Final response status now uses a concise `ctx[N%]` context label instead of
  mixing current-turn deltas into the completed turn summary.

### Changed
- Default response protocol changed from JSON to XML.
- Consolidated core protocol and shell runtime into agent_core.
- Reorganized capability tools into resources/capabilities/tools/.
- Renamed working action section to working_still_action.
- Renamed foreground bash mode to normal mode.

- Static prompt exposes `memmgr` as the canonical memory/context management
  interface instead of separate memory, chat, scratch, and shrink action names.
- Architecture and feature/test management docs now describe the `memmgr`
  protocol and session-level coverage.
- Default maximum agent interaction rounds increased from 20 to 50; continuing
  after the round limit recharges the task to 50 rounds.

## [0.5.2] - 2026-06-30

### Changed
- Default response protocol changed from JSON to XML.
- Consolidated core protocol and shell runtime into agent_core.
- Reorganized capability tools into resources/capabilities/tools/.
- Renamed working action section to working_still_action.
- Renamed foreground bash mode to normal mode.

- Clarified Ctrl+C and Esc cancellation behavior in shell documentation.

## [0.5.1] - 2026-06-28

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Tightened token context status labels and follow-up shell quality fixes after
  v0.5.

## [0.5.0] - 2026-06-28

### Added

- Reedline-based shell input editor with Shift+Enter multiline input, paste
  marker handling, recovery prompts, and real TTY smoke coverage.
- Token/status rendering for context size, model, cache hits, and
  current request token deltas.
- `/prof` runtime profiling for token totals, wait time, local execution time,
  and memory/audit storage size.
- Forced context shrink flow with prompt delta/slice ids and scratch context
  offload.
- Multi-CLI memory guard and durable memory conflict detection.
- Feature/test management documentation with core and UI quality axes.

### Fixed
- Tool job status routed through capmgr.
- Bash action results naturalized for model readability.
- Model-visible deltas simplified.
- Worker name used as assistant heading.
- Uncached response format trailer appended correctly.
- CI removed Microsoft apt repos returning 403.
- CI replaced private fixture data with safe fixtures.

- Repeated shell disconnect and timeout handling problems from earlier shell
  bridge iterations.
- Model-service truncation handling now explains output-token limits and can retry
  with a larger limit during the running shell process.
- Terminal input, cancellation, and paste paths received broad regression
  coverage and real pseudo-TTY smoke.

## [0.4.0] - 2026-06-23

### Added

- Initial public Timem Shell Agent release with local Bash action support,
  local structured memory, model transports, audit logs, install scripts, and
  README run instructions.
