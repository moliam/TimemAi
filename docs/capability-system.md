# Capability System

Timem's model-facing prompt and executor-facing action parser must share one
capability contract. The goal is to avoid three drifting copies of the same
protocol: static prompt prose, action validation code, and executor dispatch.

## Concepts

```text
Capability Registry
├─ Tools      executable actions the runtime can dispatch
├─ Skills     self-contained natural-language capability packages
└─ Resources  loadable files, notes, or skill sub-documents
```

### Tool

A tool is executable. The model can request it through the active response
protocol's action block, and the runtime must have a matching executor binding.

Current first-step implementation:

```text
builtin resources/capabilities/tools/{tool}.yaml + {tool}.rs
optional TIMEM_CAPABILITIES_DIR overlay
        ↓ load at runtime
CapabilityRegistry
        ↓ render by interaction mode
inline: builtin/overlay catalog in Static + current MCP request section
native: builtin/overlay descriptions in Static; builtin schemas plus current MCP
        descriptions/schemas in API tools
        ↓ generic parse
parse model next_actions action/intent/args
        ↓ resolve binding
ExecutorTarget
        ↓ dispatch
paired builtin tool callback or overlay command
```

MCP tools are deliberately excluded from the inline Static catalog: a Session
can enable, disable, or reconnect an MCP server between requests. In Inline mode,
each request renders one authoritative current MCP section directly from the
capability registry, including the active protocol-specific tool definitions and
server-wide instructions. This section is outside conversation deltas, has no
delta id, and cannot be removed by context compression. Native mode sends the
same current registry state through provider API tools instead, with each MCP
description, schema, and server instruction kept together there. Switching from
Native to Inline therefore exposes current MCP state even when no historical
catalog delta exists. Legacy stored `mcp_capability_catalog` slices are hidden in
all modes to prevent stale duplication.

Builtin API tool entries carry names, full descriptions, and input schemas;
the static system prompt carries only a one-line summary per builtin tool, so
the provider payload remains the single carrier for the full description,
parameter schema, and examples. MCP tools stay out of that static prefix so
enabling, disabling, or updating an MCP server never invalidates it: native
mode appends a per-request `## Current MCP Tools` section with one summary line
per connected MCP tool. MCP definitions expose no summary field of their own,
so that line is the first sentence of the advertised description; the full
text still travels only with the API tool definition. MCP enablement and
model-visible definition/instruction changes may append concise historical
change notices, but those notices never duplicate full schemas or instruction
bodies. Native mode hides those notices because the provider API tools already
carry current state. Disabling MCP removes definitions from the next request.
Prompt updates are keyed to model-visible definitions rather than raw server
configuration. Runtime-only changes such as transport, timeout, endpoint,
headers, credentials, or display metadata do not consume prompt context when the
callable names, descriptions, input schemas, and server instructions are unchanged.

The manifest is the human-maintained source for:

- action id
- builtin binding
- model-facing prompt description
- JSON Schema style input IDL
- JSON Schema style output IDL
- required input fields derived from the input IDL for registry/contract tests
- any-of required groups from the `x-required-any` IDL extension
- conditional required fields from the `x-required-when` IDL extension
- conditional any-of required groups from the `x-required-any-when` IDL
  extension
- enum field constraints derived from property `enum` values
- examples

The standard JSON Schema document is retained for native provider
requests, including nested property-level `oneOf`, numeric and collection
bounds, patterns, and `additionalProperties`. Builtin manifests deliberately
carry no root-level `oneOf`/`allOf` decoration: mode exclusivity and
conditional requirements live in `x-required-*` execution rules, which are
removed from the provider payload and translated into synthesized standard
conditional schema clauses. Provider generation still avoids emitting an
additional any-of clause when every branch of an existing sibling `oneOf`
(dynamics such as MCP tools) already requires a member of the same
`x-required-any` group. The optimization pass is recursive, so the same
rule applies to nested object schemas. This keeps runtime validation metadata
as the single manifest source without sending duplicate or unenforced
constraints to the model.
MCP schemas follow the same lossless path instead of being reduced to only
top-level properties. Native builtin API tool entries include the full
description with valid argument-object examples (without the inline tool-name
wrapper) together with the input schema, because the static prompt names the
tools without repeating their documentation. Dynamic MCP API tool entries
follow the same rule. Usage text must never refer to an example that is absent
from the API tool definition.
Builtin manifests close their input objects when the paired runtime rejects
unknown fields, and tool-specific schemas must encode the same mutually
exclusive modes, required combinations, and numeric limits enforced by the
paired Rust callback.

Timer scheduling is split into four narrow tools rather than one `op`/`mode`
surface: `timer_after` (one-shot after `delay_ms` or at an absolute `at`),
`timer_every` (repeat every `interval_ms`), `timer_on` (fire on `event` =
`session_idle` or `after_compression`), and `timer_cancel` (delete by `name`).
Each manifest accepts only its own fields, so a periodic timer cannot carry an
event and an event timer cannot carry a schedule. `timer_after` requires exactly
one of `delay_ms`/`at`; the manifest expresses at-least-one with
`x-required-any`, and the paired callback rejects both. The four tools share
`TimerSpec`, host scheduling, persistence, and the timer topic, so the split
changes the model-facing interface only. The same focused example must remain
visible in inline JSON/XML and native API tool arguments. Registry rendering
tests and real action-execution tests protect this contract without changing
timer scheduling semantics. A user-created timer carries
`allow_agent_edit` (default true); when the user turns it off, the delete tool
fails closed and the Host refuses to drop the timer even if a stray deletion
event arrives.

Normal/background execution is part of the capability interface:

- Built-in tools can own specialized lifecycle semantics when needed. `run_bash`
  keeps a dedicated path because it includes approval policy and local shell
  safety checks. Its manifest declares both `cmd` and its alias `command`;
  either name is accepted, and supplying both with different values is rejected
  as invalid input instead of silently choosing one.
- Command-bound registered tools run in normal mode by default. If their
  YAML declares `background` in `input_schema`, core may
  start the command as a background `tool_job`, persist its status under the
  runtime memory directory, and return a `job_id`.
- Background command-bound tools are checked or cancelled through
  `capmgr op=job_status|job_cancel`. Background and timed-out `run_bash` jobs
  are tracked by pid in a process-local session running-job set. Their child
  handles, lifecycle state, and stdout/stderr are held only in memory; each
  stream is continuously drained into a bounded 1 MiB head-or-tail buffer.
  Core emits natural-language action evidence when a job starts or times out,
  one-time `RUNNING_JOB_UPDATE` prompt components when a tracked job exits, and
  a `RUNNING JOB LIST` snapshot after large context compression. A runtime
  restart invalidates this tracking state: historical jobs are never recovered,
  adopted, or signalled from disk. The model can inspect or stop current jobs
  with ordinary `run_bash` commands such as `ps -p <pid>` or `kill <pid>`. The
  shell UI does not manage those jobs. See
  [`run-bash-job-supervision.md`](run-bash-job-supervision.md) for the complete
  ownership and state-machine contract.
- External or remote status waiting is a plain `run_bash` command: the model
  writes `while` loops with short sleeps (or uses `background=true` for long
  local work). There is no dedicated polling or repeat mode; a blocking
  `sleep >= 30s` in normal mode is rejected with that guidance, and
  `loop_cmd`/`repeat`/`interval_ms`/`until` are undefined parameters.
- The built-in `run_bash` manifest contains a host-environment placeholder.
  During capability registration, core replaces it with the OS and `/bin/bash`
  versions reported by the centralized `agent_core::os` interface. Detection is
  cached for the process lifetime and degrades to `unknown` without leaving
  template syntax in the model prompt.
- Normal `run_bash` uses a positive model-provided `timeout_ms`. Core still owns
  the process and emits a structured host decision request after the
  long-command threshold, so a UI can render elapsed/remaining time and let the
  user keep waiting or stop waiting. Stopping waiting becomes a
  `cancelled_by_user` action result plus a `user_supplement` for the next model
  response.
- A model cannot opt a registered command tool into background execution unless
  that field is declared in the tool manifest. Manifest validation rejects the
  undeclared field before execution.

The Rust executor still owns side-effect behavior, storage access, permissions,
and complex cross-field validation. The top-level parser must not know concrete
tool options such as `command`, `query`, or `expected_version`; it only accepts
the model's `args` JSON object, ensures the action is registered, and applies
manifest-derived generic validation such as required fields, any-of groups,
conditional required fields, and enum values. Those manifest-level argument
errors become protocol repair before execution. Tool executors return natural
language action results for runtime semantics such as storage conflicts, SQL
safety failures, shell approval, missing files, timeouts, or invalid prompt
references. A manifest can expose only capabilities with an existing binding.
The `input_schema` is intentionally data, not Rust code: it drives generic
model-action validation and is exposed by `capmgr op=load kind=tool`. Tool
results remain executor-owned evidence: result semantics that the result
text itself cannot convey live in `description`, not a separate manifest
section; manifests do not declare an unused output contract. The static prompt receives a shorter
Markdown capability guide derived from the manifests, not a full schema dump.

Built-in tools live as capability packages under
`resources/capabilities/tools/`. Each package has a `{tool}.yaml` manifest and,
for compiled built-ins, a paired `{tool}.rs` callback implementation. The YAML
defines the action id, model-facing manual, executor binding, and manifest-level
input validation. The Rust callback owns concrete argument extraction,
execution, evidence shaping, and tool-specific runtime safety checks. The
`resources/capabilities/tools/registry.rs` file is the compiled builtin
callback registry. The top-level `AgentCore` turn loop should only resolve the
action through the manifest registry, call the builtin callback registry by
binding name, and handle shared audit/approval plumbing. It should not duplicate
concrete tool option parsing such as `command`, `query`, `expected_version`, or
`delta_ids`.

Executor binding resolution is centralized in `agent_core::executor`:

- manifest-backed `binding_type: builtin` becomes `ExecutorTarget::Builtin`
- manifest-backed `binding_type: command` becomes `ExecutorTarget::Command`
- actions outside the manifest are rejected as unsupported actions

Command-bound executor invocation also lives in `agent_core::executor`: it sends
the model action envelope to the overlay command as JSON stdin, applies the same
bounded timeout policy as other local command execution, and normalizes stdout,
stderr, exit status, and timeout into an action result.

There is no hidden compatibility action path. If the model asks for an action
that is not present in the manifest registry, the runtime emits a protocol repair
slice instead of executing it.

Supported tool bindings:

- `binding_type: builtin`: dispatches to a compiled executor binding such as
  `run_bash`, `memmgr`, `self_tool`, or `capmgr`.
- `binding_type: command`: dispatches to a command script inside the runtime
  overlay directory. `binding_name` must be a relative path such as
  `scripts/my_tool.sh`.

Runtime overlay directory layout:

```text
capabilities/
  tools/*.yaml
  skills/<skill_id>/skill.yaml
  skills/<skill_id>/<entry file>
```

Overlay manifests are loaded at process startup. They can update prompt/IDL
metadata without recompiling, but a restart is still required for the running
process to read changed files. Unknown builtin executor bindings fail startup.

Command binding protocol:

- Runtime starts `/bin/sh <binding_name>`.
- Runtime writes one JSON object to stdin:
  `{"tool_name": {"key": "value"}}`.
- Script stdout/stderr is captured as the action result and truncated to a
  bounded size.
- Execution timeout follows the action's positive `timeout_ms` without an upper
  clamp.
  Long-running work should still use a builtin/background executor.

### Skill

A skill is not directly executable. It is a self-contained method package that
teaches the model how to perform a class of work. Small skills may be one file;
large skills should be folders with a manifest and resources:

```text
skills/<skill_id>/
  skill.yaml
  instructions.md
  checklist.md
  templates/
  scripts/
```

Startup should load only skill headers. Full skill content should be loaded on
demand through `capmgr`.

### Resource

A resource is loadable context, such as a skill sub-document, scratch record,
workspace summary, or offloaded prompt context. Loading a resource does not imply
execution.

## `capmgr`

`capmgr` is the capability manager action. `load` is only one operation; do
not introduce a separate action just for loading.

Expected shape:

```json
{
  "capmgr": {
    "op": "load",
    "kind": "skill",
    "id": "skill_id"
  }
}
```

Current operations:

- `list`: list capability headers
- `load`: load a skill body or tool details into prompt context

Planned operations:

- `resource`: load skill sub-documents, scratch records, workspace summaries,
  and offloaded prompt context as first-class resources
- `unload`: remove loaded resource slices when supported
- `search`: search capability metadata

`capmgr` must not expose a capability id unless the backing executor or
loadable resource exists.

Concrete skills are loaded through overlays or examples, not compiled into
`agent_core` by default. For example, `examples/capabilities/skills` contains a
release-quality skill that can be loaded by pointing `TIMEM_CAPABILITIES_DIR` at
the example capability root.

## `reason_effort`

`reason_effort` lets the model move its own reasoning depth one step within the
endpoint's declared ordered subset. It is the only writer of the Core-owned
offset that `model_requirements::resolve_reasoning` applies on top of the daily
level, and it never learns level names or the size of the range.

Expected shape:

```json
{"reason_effort":{"op":"decrease","reason":"remaining steps are mechanical"}}
```

- `op`: `boost` or `decrease` (required). `reason` is optional, at most 200
  characters, shown to the user only. The tool description tells the model
  only when to call and what the result statuses mean; it never explains
  runtime mechanics (level names, range size, how the step is applied).
- Result `status`: `applied`, or `cannot boost, already at high limit` /
  `cannot decrease, already at low limit` when the step changes nothing. The
  boundary reported is the real position, not the requested direction.
- The steppable range is exactly the user-enabled `allowed_reasoning` subset
  for the active endpoint (intersected with catalog efforts when a catalog
  model is bound); no level name such as "low" is assumed to exist.
- The change applies to the model's next request and is capped at four
  adjustments per turn. A step that changes nothing (already at an end) does
  not move the counter. A threshold compaction never drops below H1.
- After a real step Core hands the new level to the Host
  (`ActionRuntime::apply_reasoning_level` → `CoreSessionWorkerEvent::ReasoningLevelApply`),
  which stores it as the session's own per-endpoint selection through the same
  path as a user pick; the Web picker therefore follows the level live and
  Core re-bases its offset on the stored level. A Host storage failure is
  reported as a tool error.
- Availability is fail closed: the user's "allow automatic adjustment" switch
  for the endpoint is off, requirements v0, disabled reasoning, protocol fixed
  effort, unknown ordering, or a single level hide the tool from the model and
  reject execution with `reasoning_adjust_unavailable`. A model step that
  arrives after the user turned the switch off is rejected by the Host
  (`reasoning_auto_adjust_disabled`).

## `self_tool`

`self_tool` exposes Timem runtime self-information and prompt-context cwd
control through three classes:

- `type=path`: use for questions about where Timem runtime resources are,
  including "which MEM/space/executable serves this session" identity
  questions (space_dir, memory_dir, sessions_dir, executable, process cwd).
  The result returns the relevant known file and directory locations; the
  model may then use normal `run_bash` policy if file contents are actually
  needed. Prefer this over `ps`/`readlink` probing: the tool output is the
  authoritative in-process answer.
- `type=cwd`: omit `new_path` to read the current prompt-context directory as
  `CWD: ...` without changing state. Set `new_path` to an absolute path or a
  path relative to the current prompt-context cwd to change it; on success the
  result contains `CWD changed to: ...`. Later `run_bash` and `readfile` actions
  use the canonical directory. Only a successful change adds
  `context_state.cwd` to the action finish event so hosts can synchronize their
  Session display.
- `type=params`: use for questions about how the current Timem runtime is
  configured. The result returns the relevant effective runtime values.

API keys, tokens, passwords, secrets, credentials, and similarly named env
values are excluded. `params` is an explicit allowlist and never dumps arbitrary
Session environment entries; Base URL userinfo, query, and fragment data are
redacted. `cwd` mutates prompt-context state only when `new_path` is supplied;
`cwd` without it, `path`, and `params` remain read-only.

Successful runtime configuration changes set one Core-side pending notice.
Regardless of how many fields the user changes before the next interaction,
the next model prompt receives exactly one SYSTEM component telling it to
retrieve runtime parameters again when needed.

Do not use `self_tool` for user memory, shell commands, project file edits, or
model service model calls. Those remain owned by `memmgr`, `run_bash`, and the
session runtime respectively. Future additions should stay within Timem runtime
self-state. New inspection information belongs under `path` or `params`; cwd
changes remain under `cwd` with `new_path`.

## Iteration Rule

Move one capability family at a time:

1. Add or update manifest.
2. Generate prompt text from the manifest.
3. Validate model actions through the registry for IDL constraints such as
   required fields, any-of required groups, conditional required fields, and
   enum fields.
4. Resolve the manifest binding through `agent_core::executor`.
5. Dispatch only to an implemented binding.
6. Add unit tests for manifest loading, prompt generation, and executor target
   resolution.
7. Add integration tests for model output, action execution, and UI rendering
   when user-visible behavior changes.
