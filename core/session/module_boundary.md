# Core Session Boundary

`core/session` owns Session/Context/Worker lifecycle, scheduling, and use-cases.
It coordinates Agent execution without moving model, capability, prompt, or tool
semantics out of `core/agent`.

**Start here:** [`src/lib.rs`](src/lib.rs) owns the worker and supplement
handoff; [`src/choice.rs`](src/choice.rs) owns interactive-question resolution.
For cancellation and late-input regressions, start with
`cargo test --locked -p timem_session --lib cancel_closes_the_supplement_mailbox_at_once_and_the_next_turn_reopens_it`.

## Current layout

- Worker UI forwards timem-aboutme (endpoint authoring) requests on a private one-shot Host channel. The worker owns the exact-request confirmation wait, timeout, cancellation and resolution topic; no endpoint command or reply is projected on the public stream.
- Worker UI routes diagram review replies on the scoped topic channel, observes cancellation and accepts only a render-health result, not a user decision.
- `wait_event` latches one body-free signal. `WaitEventRequest.expect_event` is the model's one plain-language line about what is awaited (validated by the tool: trimmed, 1..=120 chars, single line); the session runtime passes it to the Turn UI for display only — it never selects, filters or orders what wakes the wait. Admission serializes closed check, command-id reservation, durable callback, append and optional wake under mailbox → slot. Entry probes ordinary queued input (including revocation) at selection under the same order; resident preview runs before taking the slot. Settings are checked separately under their existing pending-owner lock through selection. Neither source lock encloses the other, a job probe or blocking receive. Settings/resident changes do not signal live waits. Coalescing, revocation and payload ownership stay on the ordinary drain or handoff. Closed admission never runs the old-Turn callback.
- Pending input is detected by queue membership, excluding compaction markers and revoked records. Live scoped external input signals after append (including attachment context/images); local images retain their existing live-signal exclusion. A revocation observed before signaling suppresses the signal; if it follows signaling, the existing application gates still suppress the payload. No Host restaging or alternate queue.
- The entry context and pending-job probes are read-only; the job probe shares harvest eligibility and publication synchronization, outside mailbox/slot locks. Stop/Shutdown notify the same latch through the authoritative cancel flag; the wait itself does not poll. Changes queued while blocked still use their ordinary application path and do not relabel another reason or a timeout. Job completion is recorded before its listener signals; the next request harvests the normal job update. Stop uses the existing cancellation flag.
- Worker mailbox accepts external requests (`try_add_external_request_with_command_id_after`, and the unified `..._with_images_context_command_id_and_revocation_after` that every Host admission path uses) under the same `accepting` gate, command-id dedup and dispatch deadline as user supplements; a closed mailbox answers `Ok(false)` so the Host resubmits as a new turn instead of claiming an append. Mail handed back at a turn boundary rides `UnconsumedSupplement.mail_card` (typed, optional, absent on every non-mail item and on older records) so the Host replays it as its own Turn with the same route; Core only carries the card and never derives it from the text.
- Revocation is a Host-owned one-way `ExternalRequestRevocation` token (Core-defined), one per request, bound by request key on the revocable entries (`run_external_request_turn_with_revocation_tokens`, `run_turn_batch_with_supplements_images_and_revocation_tokens`, the busy `..._and_revocation_after`; a revocable entry fails closed when an external request has no token). Session stores the token on the queue item and reads it only when the item leaves the queue (`accept_queued_supplements` drain, `close_supplements_for_host_handoff`): a revoked item is skipped, never acknowledged, its command-id reservation rolled back, and it never reaches the model; a drained item hands its token to Core through `UserSupplement.revoked`, which decides answerability at registration. The initial supplement batch (`run_turn_batch_with_supplements_*`, `run_external_request_turn_*`) keeps each `UserSupplement`'s `images` on the queue item exactly like a busy one, so an idle external request's validated attachments reach the model anchored to that request's own external runtime observation delta (Core's `ImageAnchorIntent::ExternalRuntime`), never to a user block; Session never re-validates or re-encodes them. There is no key-release batch channel, no closed-key history, no token table and no lock-order change; the legacy entries carry no token and never skip. Worker UI forwards `external_reply` drafts on the scoped topic channel and waits five seconds for a Host receipt that is binding-only (`recorded` is not delivery); the receipt payload repeats `request_id`.
- `run_external_request_turn` starts idle external admission as a runtime-observation turn whose initial supplements carry the keys; `update_external_reply_guidance` is a coalesced, runtime-only Host decision applied at the next request boundary and never persisted or projected.
- Worker UI forwards a posted `core.choice` question on the scoped topic channel without waiting for a reply (`post_choice` returns false only when no Host is attached); the Host immediately submits a confirmed pick to its open originating Turn regardless of where the Interface shows the card, never as a reply to that topic. After closure it starts a new Turn when idle, never supplementing an unrelated Turn.
- Worker UI forwards Core's active Turn reasoning projection, never a model request to persist a level. User changes arrive with the next model route snapshot.
- `src/skills.rs`: dispatches built-in and user-root MEM default actions independently of any Session, and Session-scoped Skill operations using authoritative cwd and local share-target lookups. `ApplyAll` alone requests an authoritative target snapshot for a one-shot, revision-checked template update. `ShareGroup` resolves every same-group target before the first write so a failed lookup cannot leave a partially merged group, sums the merge report and names no Session. `Refresh` re-pins enabled choices whose same source is proven and returns the authoritative post-save catalog plus `recovered`. `ReloadPreview` is read-only; explicit `ReloadApply` commits the reviewed source before iterating the authoritative Host-supplied recipients, reports counts and returns only actual changed IDs to the Host for invalidation. Failures are per recipient; no Skill is imported and no template is written. `Share`/`ShareGroup` carry an additive `repair_stale` (default false) and the merge report counts `repaired` separately from `choices_added`/`kept`.
- `src/lib.rs`: per-context worker runtime, handles, events, and multi-worker manager. A single pending resident work refresh is not a queued input and is never handed off after a final answer.
  It forwards Core capability-probe persistence records as typed worker events without classifying,
  keying, or storing them itself.
- `tests/unit/session_worker_tests.rs`: private white-box behavioral coverage for the worker runtime.

## Dependency direction

- This crate may depend inward on `agent_core`, `timem_ui_contract`, and platform contracts.
- `agent_core` and `timem_ui_contract` must not depend on this crate.
- Bridges and Interfaces may use this crate to coordinate Sessions, but transport and presentation
  policy do not belong here.

## Behavioral compatibility

A user System suffix update is scoped to a Session’s Workers. Each Worker
coalesces the latest value at the model request boundary; a save never creates a
Turn or changes a request already sent.

For an explicit Agent route edit, the Worker holds one latest committed model
route and at most one outstanding wake notification. A transaction reserves the
notification before saving, and publishes only the successfully replaced route.
Core picks the eligible ordered route; Session does not interpret quota errors.

A committed conversational MCP change can stage one validated snapshot for the
exact open Turn; a later successful stage replaces it. It only affects the next
model request, does not queue work or wake `wait_event`, and is discarded at
stop or closure. Durable configuration and ordinary Worker synchronization
remain the Host’s responsibility.

The extraction from `core/agent` is an ownership move. Worker command ordering, cancellation,
shutdown, status, event, ToolGen, and Agent execution behavior must remain unchanged.

Cancellation invariant: `cancel_requested` is a turn-scoped flag. Transport-level polling
predicates (`should_cancel`) must only observe it; it is consumed exactly once at the turn
loop boundary, where the authoritative `CancelledByUser` outcome is produced. A cancel observed
inside an in-flight model or provider-compaction request ends the turn; it is never reclassified
as a request failure that falls back to another path.

## Interactive questions

`src/choice.rs` owns bounded `choice` admission, deadline arbitration, and
single resolution. Host routes accepted responses through existing Turn
admission and projects the typed card; the Interface does not own deadlines
or submit a second chat command after confirmation.

## Projected prompts at the request boundary

`PendingRuntimeUpdate::UserSystemPrompt` and `TeamSystemPrompt` are the two
Host-projected prompt texts. Both are deferred past the field-by-field config
updater and consumed only by `apply_user_system_prompt_update` at the next
model request boundary, so a running request never sees a half-applied prompt
and neither update can start a Turn. Only the newest projection of each is
kept. Core validates the text; the Host owns persistence and membership.

For emit_content working notes, WorkerTurnUi reports whether its scoped topic channel accepted the event, not whether a browser rendered it.
