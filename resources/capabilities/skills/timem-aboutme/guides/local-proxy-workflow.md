# Set up a Codex proxy for Timem

This guide does not install, start or configure anything by itself. Act only on a local user's request. Use the installed tools, not a source tree. In Timem keep a memo with `timem://skills/timem-aboutme/guides/local-proxy-workflow.md`, step, non-secret paths, ports and acceptance checks. After compression reopen it and recheck live state; delete the memo at completion. Outside Timem use your own task notes; do not assume Timem-only tools or URIs work.

## Prepare — ask before changing anything

Inspect locally first: installed Codex and proxy versions, service manager, effective configs, ports and Timem's target data space. Match process, listener and config; never print secrets or raw logs. No network during discovery. Ask in the user's language and wait for actual answers:

1. **Existing proxy?** Show identified services and dependencies without secrets. Ask: stop the selected old instance and replace it, or keep it running and create a separate new one? Offer reuse if suitable. Never stop an unidentified service. For coexistence isolate ports, service names, credentials and config directories. For replacement confirm disruption, preserve rollback settings, stage the new service first where possible and restore the old one on failure. Never delete existing logins.
2. **Model scope?** All Codex models available to this account, or one only? For one, ask the user to type the exact model ID. Verify availability. Enforce restrictions at the proxy, including aliases and fallback routes, not just the Timem picker. Test denial of another model. If unsupported, stop and explain instead of silently widening access. For all, allow only Codex models actually available to this account; do not expose other upstreams. Ask which model to use for the first Timem endpoint; each endpoint names one model.
3. **Network?** Only this machine (`127.0.0.1`, recommended), or public access? For public access ask for the reachable address/domain, permitted clients and port. Require authenticated encrypted transport, a valid certificate and restricted ingress before exposure. Prefer loopback behind a secured reverse proxy. Keep management local. Never advertise `0.0.0.0` as a client address. Verify from an authorized client or mark remote reachability unverified.
4. Confirm expected simultaneous Agents, persistence after logout, and the target Timem instance. Get approval before downloads, installations, service changes and saving the endpoint. Before **each** request leaving the machine or potentially consuming quota, explain destination, data and possible cost and obtain explicit permission. Local checks are not upstream tests.

## Configure and start

- Keep Codex intact. Use supported interactive sign-in by the user; never extract login credentials. Generate a distinct random proxy client token locally in a new owner-only file (private directory, mode 0600 or platform equivalent). Protect any config containing it equally. Never print it, pass it in command arguments or put it in a share code.
- Prefer one resident service for many callers, not a CLI process per request. Start supervised in the foreground, check startup and actual listener. If persistence was requested, use a service manager with an explicit config path, bounded logs, restart delay (e.g. 5 seconds) and rate limit. Avoid duplicate processes. Verify restart and logout behavior separately.
- For compatible Codex models prefer OpenAI Responses, streaming and native tools. Verify final path `/v1/responses`; keep `/v1` but not `/responses` in the base URL. JSON text alone is not native tool support. Use measured or documented limits, never guess.

### Tune only after identifying the failure

Check the installed version's sample config before merging individual settings. These are CLIProxyAPI v7.2.109 examples, not a complete config or universal defaults:

```yaml
request-retry: 3
max-retry-interval: 30
transient-error-cooldown-seconds: 30
```

Bound retries across Timem and the proxy together. The interval limits waiting for a cooled credential, not stream lifetime. `max-retry-credentials` limits distinct credentials tried after failure, **not concurrency**; zero means try all available in this version. Do not increase retries to fix saturation. Compare time queued locally with upstream latency and rate limits; respect upstream limits and reduce parallel load when throttled.

For idle disconnects, distinguish first-byte delay, longest silent gap and total duration. Check client, intermediary buffering/idle deadlines and upstream independently. If the downstream path closes during silence, test this optional streaming block, not a blanket timeout increase:

```yaml
streaming:
  keepalive-seconds: 15
  bootstrap-retries: 1
```

A heartbeat can keep a downstream connection open; it is not model progress or a fix for upstream failure. Bootstrap retries apply before the first byte is sent. Never blindly replay partial streams or side-effecting tool calls.

### Acceptance from Timem (after saving the endpoint below)

Use local fixtures first. The approval requirement in Prepare applies to every live probe and follow-up; never load-test by default. If permission is missing, report unverified.

1. **Long stream:** verify incremental events and the final success event (`response.completed` for Responses), not just HTTP 200. Exercise a quiet gap and a total duration longer than the normal idle window. Record first-event latency, largest gap and finish reason. Distinguish output truncation from a dropped connection.
2. **Native tools:** use a harmless read-only tool, then two independent calls in one response. Verify structured `function_call` events, complete arguments and unique `call_id` values. Return each `function_call_output` with its matching ID and verify the next response uses both results. Incomplete arguments must not execute.
3. **Concurrent Agents:** start with one, then two, then the agreed target within budget. Use distinct test markers. Check overlapping progress, queue delay, completion, isolation and cancellation of one without affecting others. Parallel tools in one response do not prove multi-Agent concurrency. Report observed concurrency, not a promised maximum.

Use a mixed workload: keep one slow stream open while other Agents make short requests and tool follow-ups. Verify short replies arrive before that stream ends. If they serialize, check for a single-worker wrapper, a shared lock held for an entire stream, client connection-pool limits and intermediary buffering before tuning upstream retries. Size for simultaneous in-flight requests, not the number of Agents installed. Keep queues bounded with clear overload feedback and backoff; check that capacity returns after cancellation. Record the target, peak active streams, completions and errors per stage; never infer capacity from open sockets alone.

Separate simulated and live results. Report failures and untested cases.

## Finish — deliver ALL THREE, not alternatives

Use one confirmed set of values. Stop only temporary jobs, remove test files, leave the requested proxy available. Report status, stop and rollback instructions. If blocked, name the missing permission or input and resume there; never claim full delivery from a share code alone.

Build this **example** with the actual name, model, base URL, budgets and supported features. Keep the share basic-only. Never include credentials, query strings, custom headers, `personal` or `advanced`.

```json
{"format":"timem.endpoint","version":1,"name":"Local Codex","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false}}
```

**Private key entry (all routes, including share recipients).** A keyed Responses endpoint saved in the Web editor may trigger an automatic capability probe even with native compaction disabled. Before the user enters the proxy token privately and saves, explain the possible upstream request and quota and obtain explicit permission. If permission is not granted, save without a key and report that the credential and live verification are pending. Do not read or transfer the token yourself.

### 1. Save directly into Timem

Use the selected space's authorized Timem interface. Reuse a matching entry on repeat runs, never overwrite another endpoint or switch existing Agents. In Timem follow `timem://skills/timem-aboutme/guides/endpoint-authoring.md` with `name` plus flattened `basic`: validate, request save confirmation and read back. Timem's self tools cannot fill keys; follow the private key rule above for user entry in Settings.

External Codex: use the installed Timem Web interface (if needed and authorized, start the installed executable by its absolute path with `--no-open`; use the installer’s `Installed:` path even if `timem` is not on PATH). Verify the selected space in Settings → 模型接入点, then create a new endpoint or reuse the matching one. Enter the validated public fields directly, or import the basic-only share code below to create the entry once. Reopen the endpoint list and check that the saved entry matches the agreed settings and check the key indicator when the user has saved a key. An acknowledgment alone is not proof of a save. Do not edit the live store or restart a busy Host. Verify usability separately with approval.

### 2. Generate a paste-ready 分享码

Encode the non-secret object above locally: UTF-8 JSON → standard padded Base64, no prefix. Decode and compare to the validated public fields. Base64 is not encryption. Deliver the actual code in one single-line code block, never a placeholder. Explain 设置 → 模型接入点 → 导入分享 → paste → import → follow the private key rule above → select. Import creates another entry; not needed on the already configured machine. Loopback addresses only work on the proxy machine. Give other users separate access, never the owner's token.

### 3. Show a human-readable table

Use columns Setting | Effective value | Verification. Include original client base URL, bind address and port, protocol, model scope and selected ID, input/output budgets, streaming, native tools, concurrency tested, idle and total timeouts per hop, retry limits, cooldown, heartbeat, startup retries, service persistence and **token file path only**. Distinguish defaults, measured values and unknowns. Report all three outcomes separately.
