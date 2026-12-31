# Core/UI topic protocol

Timem core emits topic events as the cross-language protocol between the
runtime and host UIs. A host UI may be Rust shell, Swift app, web UI, or another
process. Therefore the protocol has two layers:

- Wire contract: `CoreTopicEvent` serialized as structured JSON-like data.
  This is the stable cross-language boundary.
- Host binding: language-specific helpers such as Rust `as_action()` or
  `as_host_decision_request()`. These are convenience bindings over the same
  wire contract, not a replacement for it.

## Event envelope

Every topic event has the same envelope:

```text
session_id: string
context_id?: string
worker_id?: string
topic:
  name: string
  attributes: object
state:
  name: running | waiting_model | waiting_user | waiting_user_with_timeout | paused | stopped | finished | error
  timeout_ms?: integer
payload: object
```

`session_id` is required so a host can multiplex multiple agent sessions.
Worker-originated topics also carry `context_id` and `worker_id`; Session-level
runtime topics may omit them. These ids are routing scope, not instructions to
create another user-visible chat.
`topic.name` identifies the semantic payload shape. `state` tells the host what
the session is doing when the topic is emitted. `payload` is typed by
`topic.name`.

Core-originated communication is topic-based. Non-blocking notifications and
blocking host-decision requests use the same envelope. A request topic is
distinguished by:

- `topic.attributes.expects_reply: true`
- `state.name: waiting_user` or `waiting_user_with_timeout`
- a payload containing the request kind, safe default, optional timeout, and
  request body

The host renders the request, collects or defaults the decision, then sends the
decision back through the matching core entry point. Until then, the session is
logically suspended.

Host bindings may expose helpers such as `expects_reply()` and
`is_blocking_request()`, but those helpers must derive from the same wire fields
above. A topic is a blocking request only when it both expects a reply and the
session state is waiting.

Topic callback lifetime is synchronous. Core owns the emitted event batch while
calling registered callbacks. If a host wants to render, queue, or forward a
topic asynchronously after the callback returns, it must copy or clone the
needed `CoreTopicEvent` or field values. Core may release its local event batch
after all callbacks return.

## Topic replies

When a host answers a blocking request topic, it should use a single reply shape
instead of inventing per-request response channels:

```text
session_id: string
worker_id?: string
topic_name: string
request_id?: string
decision: accept | decline
payload: object
```

`session_id` selects the owning Session. `worker_id` is the requesting worker's
return address; when absent, the reply targets the primary worker. `topic_name`
identifies the request topic being answered. `request_id` correlates multiple
outstanding requests in the same session. `decision` carries the
high-level accept/decline answer. `payload` carries topic-specific details when
a future request needs more than a boolean decision.

After receiving the reply, core decides how to resume the session: continue the
same turn, apply a safe default, append a prompt slice to a later delta, or stop
the turn. The UI should not duplicate that runtime policy.

Core validates a reply against the pending request topic before applying it. A
reply with the wrong `session_id`, `topic_name`, or `request_id` must not resume
the session. Replying to a non-blocking notification topic is also invalid.

Only the primary worker owns the user-facing conversation. A child-worker
request is rendered in that primary turn, and the host relays the resulting
reply to the child using `worker_id`. Child workers do not receive independent
chat surfaces.

## Current topics

### `core.lifecycle`

Core lifecycle events for a session. The current lifecycle event is
`initialized`, emitted after a core/session worker has been initialized and is
ready to receive turns.

```text
payload:
  event: initialized
  version: string
  profile:
    name: string
    model service: string
    model: string
  response_protocol: string
  max_llm_input_tokens: number
  max_rounds: number
  capabilities:
    tools: number
    skills: number
  worker?: null | object
    session_id: string
    context_id: string
    worker_id: string
    display_name: string
    ordinal: number
    parent_worker_id?: null | string
  workspace?: null | object
    current_dir?: null | string
    data_dir: string
    audit_file: string
    runtime: string
    run_bash_target: string
    env: object
    workspace_dirs: string[]
  context?: null | object
    visible_delta_count: number
    visible_slice_count: number
    estimated_tokens: number
```

This topic is non-blocking. Hosts may render it as startup status, logs, or
web/socket state. Hosts should not infer reusable core lifecycle state solely
from host-local control flow.

Worker identity is the cross-host display identity for a logical session worker.
Default names are `ID0`, `ID1`, ... by ordinal, and hosts may allow users or
parent workers to rename them. Core redacts secret-looking workspace env values
before publishing lifecycle payloads; hosts should still avoid sending API keys
or other secrets as worker metadata.

Hosts that need multiple concurrent sessions should prefer
`CoreSessionWorkerManager` or an equivalent adapter preserving the same protocol:
the default worker is `ID0`, additional unnamed workers are `ID1`, `ID2`, ...
and all workers created by one manager share the global working-worker counter.

### `core.model.response`

Structured model response metadata from core after a model response is parsed
and accepted by the response protocol. Core must not emit this topic for a
malformed response that is being repaired.

```text
payload:
  status: working | finished
  free_talk: string
  final_answer: string
  continue_work: boolean
  global:
    working_worker_count: number
```

`free_talk` is lightweight model context that a host may render as a status
note only while `continue_work` is true. A finished response's `final_answer`
belongs to the host's separate final-delivery surface and must not be duplicated
in a Thought / Action panel. `global` carries cross-session state; hosts can keep
a global thinking indicator visible while `working_worker_count > 0` and stop it
when the count reaches zero. Direct single-turn shells use `1` while the current
turn continues and `0` when it is finished. Session-worker hosts override this
with the shared atomic worker runtime count.

### Agent endpoint preferences

`runtime_profile.reasoning_effort` describes the active configuration, never a
default for other rows. The optional `reasoning_effort_override` is a legacy
Agent-wide preference; `endpoint_reasoning_efforts` holds endpoint-specific
pins. Unsupported pins remain removable. `session_endpoint_reasoning_effort_update`
uses `reasoning_effort: ""` to remove the identified pin; `none` means off,
not removal. A missing field is not an instruction to clear. The profile and
`turn_projection.reasoning` remain separate even when their labels coincide.

### `core.model.endpoint_failover`

`switching` describes a failed attempt, not an active-route commit. `switched`
echoes the applied endpoint ID and `model_route_revision` from the exact Host
route batch, including quota-driven and retry switches. A Host changes the
live view only on its primary worker's current nonzero revision and a member
of that batch. Missing, old and unrelated events cannot change a binding.
This revision is not `reasoning.selection_revision`. Active Turn reasoning
may set `model_adjusted: true` only for a model offset that actually changed
the resolved request level under the same critical policy. Absent means false;
clients never infer this from a label change or a failover.

### `core.action`

Action metadata from core.

```text
payload:
  action: string
  input: object
  kind: object
  active: boolean
  memory_activity: none | read | write
```

Host UIs may render this as a Thought / Action panel, timeline item, log row, or
ignore it. They should not reparse model text to recover this information.
`action == "external_reply"` rows carry the reply body and request key; the
Host does not broadcast them to the WebUI and the Web view model drops them,
because the sanitized `core.external.reply.recorded` notice below represents
the same fact without the private content.

### `core.user.*.request`

Core is asking the host for a user/host decision.

Current names:

- `core.user.round_limit.request`
- `core.user.stale_context.request`

Common payload:

```text
topic.attributes:
  name: string
  kind: string
  expects_reply: true
state:
  name: waiting_user | waiting_user_with_timeout
  timeout_ms?: integer
payload:
  kind: round_limit_continue | stale_context_continue
  safe_default: accept | decline
  timeout_ms?: integer
  request: object
```

`safe_default` is core-owned policy. Hosts own the interaction style and may use
menus, buttons, touch UI, timeouts, or default callbacks. If a host does not
implement a decision UI, it should apply the safe default. Local command
execution and truncated-output repair do not emit these requests. Endpoint
confirmation is a separate private `core.user.endpoint.request` exchange; do
not treat it as a local command gate or use a generic decision fallback.

### `core.choice`

A non-blocking question from a primary worker in an active Turn. This topic has
worker scope, state `Running`, and payload `{choice_id, question, options,
timeout_secs}`. It has no `expects_reply` and must not use
`topic_reply`. Web receives authoritative `choice_updated` events (with a
`choice` projection) and restores cards from the snapshot `choices` array.
The `choice_confirm` command names the Agent and card and supplies exactly one
of `option_index` (zero-based) and `custom_text`. The accepted answer enters
normal user input admission; a timeout enters system input admission. The
Host first tries the open originating Turn, otherwise starts a Turn when idle;
it never appends a Choice response to a different active Turn.

The `choice` projection (in `choice_updated` events and the snapshot `choices`
array) carries `{id, session_id, turn_id, question, options, placement,
deadline_ms, state, answer?}`. `state` is one of `pending | answered |
timed_out | cancelled`. `answer` is present once the user has confirmed and is
exactly one of `{option_index, custom_text}` (the other is null) — it records
what the user picked, not the model-visible text. Clients render the chosen
option on an `answered` card from `answer`, never by reconstructing it from
event order or streamed text.

- `answered` + `answer`: the Host accepted the selection. This projection may
  arrive before the corresponding input has been admitted; the timeline entry,
  not the card status alone, proves admission.
- `cancelled` + `answer`: the Host retained the selection but delivery failed.
  Where the receipt is shown, distinguish this from plain cancellation.
- `cancelled` / `timed_out` without `answer`: no user confirmation was applied.

`placement` is compatibility data on the projection (`working`), not a model
argument. The Host correlates admitted entries with `choice:<turn_id>:<card_id>`.
A matching visible entry anchors the receipt. Without one, Web only shows
brief feedback for a pending-to-settled change witnessed in the same mounted
working Turn. Later Turn activity, a matching reply, a new snapshot baseline,
or Turn end removes the feedback. It is not recreated from a snapshot or when
a reply entry is evicted. Pending cards stay actionable.

### `core.external.reply.recorded`

Host-emitted notice (not a Core topic): the WebUI-facing fact that an
`external_reply` for this Turn was successfully registered by the Host. The
private `core.external.reply` topic (payload `{request_id, reply, final}`) is
never broadcast. The payload is exactly:

```text
payload:
  channel: "feishu" | "http"   # which external surface the reply goes to
  phase: "progress" | "final"   # whether the reply closed the request
```

It carries neither the request key nor the reply body, is appended to the Turn
timeline (so a fresh snapshot restores it), and is emitted only when the Host
reply status is `recorded`. Registration is not delivery: the notice must not
claim the external side has received the reply. Failed, closed, unknown or
invalid replies emit no notice. UIs render it as a system notice row in the
same visual language as other system notices (mark + readable title), outside
the tool fold.

## Binding rule

Core should keep tests for both layers:

- Wire-shape tests check the JSON payload field names and values that Swift,
  web, or process IPC consumers rely on.
- Binding tests check Rust typed accessors round-trip the same event into typed
  structures.

Do not remove wire-shape tests merely because a Rust typed accessor exists.
