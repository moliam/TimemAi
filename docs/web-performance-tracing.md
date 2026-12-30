# Web Performance Tracing

Timem Web records structured runtime diagnostics for send/supplement latency and
Session-switch rendering whenever the Web Host runs with `--debug`. It observes
existing behavior; it does not apply a performance optimization.

For an incorrect label, duplicate receipt or misplaced control, start with the
[focused Web cases](../interfaces/web/README.md#focused-checks). Use tracing
when the question is *where time was spent*. The CPU benchmarks below are
not prerequisites for reproducing a rendering defect.

## Enable and reproduce

Start the Web Host with its existing debug switch:

```bash
cargo run --bin timem -- --debug --space .perf-investigation
```

`--debug` is the only enablement control. Without it, no PID diagnostic directory
or `runtime.log` is created. With it, the existing debug artifacts and
`runtime.log` share one PID diagnostic directory.

The startup output prints the exact file, for example:

```text
Timem Web runtime log: /tmp/timem-debug-12345-0/runtime.log
```

On macOS the temporary root remains `/tmp` to match the existing Web debug
layout. Each process gets one `timem-debug-<pid>-<sequence>` diagnostic directory.
`runtime.log` is the shared structured runtime-log surface: performance stages
are its first event family, and other bounded runtime log families may use the
same file later. Each line is one JSON object. The file is capped at 20 MiB and
is truncated/reused in place when the next record would exceed the cap. A
`log_wrapped` record marks a wrap when the marker and triggering record fit
together.

The diagnostic directory is temporary and follows the existing DebugStore
lifecycle. Copy `runtime.log` while the Host is still running, after completing
the reproduction. Normal Host shutdown removes the PID directory.

Use one controlled scenario per run:

1. Open one Session and submit an initial task.
2. While that task is active, send one explicit immediate supplement.
3. Wait until its updated turn is visible.
4. Switch to another Session and back once.
5. While the Host is still running, copy the printed `runtime.log` file.

Do not compare an instrumented run directly with an uninstrumented run as if the
trace had zero overhead. Use repeated instrumented runs for relative diagnosis.

## Correlation and stages

Every task/supplement measurement must be grouped by `fields.command_id`.
Session-switch measurements use their generated `session-switch-*` command ID.
Timestamp order alone is not evidence that one stage caused the next stage.
Browser reports use a separate HTTP request and can be written after a later
WebSocket stage. A remote browser clock can also differ from the Host clock.
Therefore, never subtract `timestamp_ms` across browser and server records. Use
browser `elapsed_ms` for browser end-to-end duration and the named server duration
fields for server-local segments.

For a default Skill batch apply, filter Host events by `kind=default_skills_apply_all`
and group by `command_id`. `queue_ms` measures admission to worker start;
`wait_ms` measures worker start to handler entry (including FIFO and barrier waits)
and is **part of** `execute_ms`, not an additional duration. These are Host-only
measurements. To check the round trip, time the browser send, accepted ACK and
private `applied_all` report on one browser clock. Never use file modification
times or another command's timing as the click-to-result duration.

Command stages:

| Stage | Meaning |
|---|---|
| `browser_send` | Browser prepared the command immediately before WebSocket send. |
| `server_received` | Host parsed the WebSocket command. |
| `server_execute_start` | Ordered command worker began execution; `queue_ms` measures accepted-to-start delay. |
| `turn_core_enqueue_start` / `turn_core_enqueue_finish` | Host began and completed admission of a newly published Web Turn into the primary Core worker; the finish record includes Host-local `elapsed_ms`. |
| `core_turn_started_consumed` | Host consumed Core's typed `TurnStarted` event and can activate/publish the authoritative Turn. |
| `core_model_request_consumed` | Host consumed a Core `ModelRequest`; includes producer-to-consumer `event_delay_ms` and prompt/API payload sizes. |
| `debug_prompt_persisted` | Debug prompt artifacts were persisted; includes state, render/write, total persistence, and emitted-to-persisted durations. |
| `debug_prompt_persist_failed` | Debug prompt persistence failed; includes the bounded failure reason. |
| `supplement_handle_start` | Host entered supplement handling. |
| `supplement_active_turn_observed` / `supplement_no_active_turn` | Host's active-turn branch decision. |
| `supplement_core_accepted` / `supplement_core_rejected_closed_turn` | Core accepted the supplement or reported that the turn had closed. |
| `closed_turn_settle_*` | Closed-turn recovery drained pending worker events, finished, or timed out. `closed_turn_settle_skipped_finished_turn` means the Host already projects that Turn as finished/interrupted, so it skips the settle wait and does not let the late Core event reopen anything. |
| `host_terminal_turn_retired` | A fresh Turn may start while Core is still winding down a Turn the Host already projects as finished/interrupted; carries the retired `turn_id`. Nothing is remembered for it: the late `TurnFinished` is attributed by the Core turn id it names, not by retirement order. |
| `turn_finished_unmatched` | A Core `TurnFinished` named a Core turn id no Turn of this Agent carries (already settled, or a zero-work cancellation the Host registered without an id); carries `session_id`, `worker_id`, `core_turn_id`. The Host claims before any side effect: no worker/session state change, no history or metadata write, no wire event, no dispatch. |
| `manual_supplement_closed_turn_refused` | A manual `turn_supplement` aimed at a Turn the Host already projects as finished/interrupted is refused with `supplement_turn_closed`; no new Turn is started and nothing is retried. |
| `supplement_published` | Updated turn was persisted/published; includes append, publish, total, event, and user-entry measurements. |
| `server_execute_handled` | Command handler returned; includes execution duration and success. |
| `browser_turn_updated` | Matching command ID reached the browser's first authoritative `turn_updated`. |
| `browser_painted` | First animation frame after that matching update. |

Session-switch stages are `browser_session_selected` and
`browser_session_painted` with the same generated command ID.

### Initial capability negotiation

For a Session/model combination whose native tool-call capability is not yet
resolved, Core may perform a capability probe after `core_turn_started_consumed`
and before the first formal `core_model_request_consumed`. A large interval in
that sequence does not prove that Turn activation, Web delivery, or debug prompt
persistence caused the delay. Correlate provider audit evidence and compare a
subsequent request after the capability result is cached.

Likewise, `debug_prompt_persisted.record_total_ms` measures only the synchronous
debug persistence segment after the ModelRequest reaches the Host.
`emitted_to_persisted_ms` also includes event-queue delay. Neither field includes
time spent before Core emits that ModelRequest.

## Evidence-based interpretation

Prefer repeated examples with the same pattern. These deductions isolate
segments; they do not claim causality from sequence alone.

- Large `queue_ms` while handler/publish/browser deltas stay small predicts that
  command-worker contention or an earlier ordered command is the dominant segment.
- Small queue time but large `supplement_published.fields.append_ms`, reproduced
  with larger active turns, predicts that supplement append/core synchronization
  is the segment to profile next.
- Large `publish_ms` predicts semantic-envelope construction or in-memory broadcast cost.
  Confirm with host CPU/lock profiling and receiver lag; this path no longer reads or writes
  a semantic-event journal.
- Small server-local segments but large browser `browser_turn_updated.elapsed_ms`
  leaves delivery/event-queue/state reduction as a hypothesis. Confirm it with a
  browser Performance/WebSocket profile; do not derive the gap by subtracting
  cross-clock timestamps.
- A small update elapsed time but large `browser_painted.elapsed_ms -
  browser_turn_updated.elapsed_ms` predicts browser main-thread/render delay.
  Confirm with the browser Performance panel at the same action.
- `supplement_core_rejected_closed_turn` followed by large
  `closed_turn_settle_finish.elapsed_ms` predicts a completion-race recovery path,
  not ordinary active-turn supplement handling.
- A large Session selected-to-painted duration predicts Session projection/render
  work only; it says nothing about command execution. Compare a cold first open
  with repeated A/B/A switching: after both timelines have been visited, a large
  remaining duration disproves remounting as the sole cause and points to reveal
  layout, scroll restoration, or synchronous geometry work. A substantially
  faster warm return is the expected signature of the two-pane timeline cache.

Absence of a later stage is also evidence to classify: check authorization or
connection failure for missing browser records, command rejection for missing
execution records, and command-ID propagation for missing matching update/paint.

## Privacy and limits

The current performance events in `runtime.log` record IDs, stage names,
durations, counts, process ID, and timestamps. They do not record user message text, model output, API keys, tokens, attachment
contents, environment values, or endpoint URLs. Treat Session/turn/command IDs as
local diagnostic metadata and review the file before sharing it.

## Repeatable microbenchmarks

Run all performance guards:

```bash
scripts/performance_guard.sh
```

Run only the Web browser hot-path experiments:

```bash
TIMEM_PERF_GUARD=1 pnpm --dir interfaces/web exec vitest run tests/performance_guard.test.ts
```

The Web experiments print elapsed time for 20,000 action lifecycle events, a
50,000-event frame queue burst, 50,000 combined scroll-invalidation/warm-A/B
cache cycles, and a 5,000-keystroke composer write-through burst. The last guard also asserts that scroll invalidation requests no
geometry or floating-layout work while both warm Session panes remain cached.
These thresholds are intentionally broad CI regression alarms, not product
latency targets and not proof of browser rendering smoothness. Compare repeated
runs on the same machine/build. Use command-correlated JSONL stages and a browser
Performance profile to isolate render, reveal-layout, scroll-listener, or
synchronous-geometry work; timestamp order alone does not establish causality.

## Composer keystroke write-through

High-frequency composer typing stays local to the memoized `ComposerField`
component: a keystroke updates local component state and a live-text ref only.
A 300ms throttled write-through (`src/composer_input.ts`) commits the newest
text into Thread-level draft state; the pending timer is deliberately not reset
by newer keystrokes, so the committed copy lags the visible text by at most one
window under continuous typing. Submit paths read the live-text ref, so Enter
inside the throttle window still sends exactly the visible text. Session
switches and fullscreen-editor commit/discard adopt authoritative text and drop
any pending timer first.

Regression commands:

```bash
TIMEM_PERF_GUARD=1 pnpm --dir interfaces/web exec vitest run tests/performance_guard.test.ts
node interfaces/web/tests/browser/composer-input-acceptance.mjs
```

The guard experiment drives 5,000 keystrokes on a virtual clock and asserts the
commit count stays bounded by the interval windows (plus the final flush). The
Chrome acceptance loads a deliberately heavy history (20 archived turns with
8KB markdown final answers), types 120 keystrokes one by one, and asserts the
median next-frame latency after each input event stays fast, heavy (>=150ms)
frames stay rare, and an immediate submit inside the throttle window sends the
complete live text. As with the other experiments, these are broad CI
regression alarms on one machine/build, not product smoothness proof.

## Low-cost streaming presentation

Provisional Markdown reveal uses one 40ms timer (at most 25 scheduled ticks/s
per growing text component), rather than a callback on every display frame.
Each tick retains the existing bounded character credit and memoized blocks;
retractions, reduced motion and hidden-document updates show the delivered text
without replaying a backlog. No semantic event is throttled or discarded.

Worker/sidebar duplicate running markers are static; the main working cue
and short status/count feedback remain. Markdown blocks do not each fade in.
Tool entry lasts 160ms without a retained animation fill layer. Sticky/floating
conversation navigation no longer blurs moving content behind it. This reduces
unnecessary animation/compositing work without changing scrolling or tool state.

Regression commands:

```bash
pnpm --dir interfaces/web test
pnpm --dir interfaces/web build
STREAM_CPU_BENCH=1 TIMEM_PERF_GUARD=1 node interfaces/web/tests/browser/stream-preview-acceptance.mjs
node interfaces/web/tests/browser/stream-preview-acceptance.mjs
```

### Content-gated markdown enhancement

The heavy enhancement chunk (highlight.js + KaTeX: `markdown_plugins-*.js`
~183 KB before gzip) and its vendor CSS only download when the
normalized markdown actually contains a code fence or a math delimiter
(`markdownNeedsHeavyEnhancement` in `src/markdown_heavy.ts`, wired through
`MarkdownContent`); plain-prose sessions never request it. Two build rules keep
that gate effective: `remark-math` rides with the statically loaded markdown
chunk instead of the lazy group (statically reachable chunks must not drag the
lazy group in), and `modulePreload.resolveDependencies` drops the gated lazy
chunk from the static preload list, which would otherwise download the whole
chunk on every first paint. The enhancement packages deliberately have no
`manualChunks` entries: forcing them into separate manual chunks while
`markdown_plugins.ts` imports them dynamically split the shared
unified-ecosystem modules across static and lazy chunks and produced a circular
chunk dependency whose execution order crashed page load with
`ReferenceError: Cannot access 'Ta' before initialization` (the app stayed on
the loading screen). Rollup's default grouping keeps the whole dynamic subtree
in one acyclic chunk. The highlight theme and KaTeX CSS ship inside the lazy
chunk, removing ~30 KB from the first-paint stylesheet. The loading shell in
`index.html` is themed inline (system-preference fallback, `prefers-reduced-motion`
safe) so the first paint matches the user's theme. Contracts:
`tests/markdown_heavy.test.ts` (gate function), `tests/markdown_lazy.test.ts`
(source/build contracts).

The CPU scenario publishes 120 provisional updates, 40ms apart, and reports CDP
main-thread/style/layout work. It is a synthetic fixed-window test, not a full
text-drain benchmark or macOS WindowServer/thermal measurement. Compare repeated
runs under the same conditions; a process-list CPU snapshot cannot identify a
specific Chrome tab or prove a WindowServer reduction.

### Running tool breathing indicator

Running and background-running tool dots breathe from scale .65 to 1 over a
1.2s cycle using only transform and opacity. Their 8px layout size and status
slot stay fixed; terminal tools use result markers instead. Reduced motion
disables breathing. Tool absorption remains free of height animation. Chrome
coverage seeks animation time to verify changing dot size with a stable slot
for bash/readfile and both running states, plus reduced-motion behavior.
