# Codex → resident API proxy → Timem

Use shipped software, no development. Read to EOF. In Timem keep the guide URI, step and non-secret evidence in a memo; after compaction reopen and recheck state. Clear on completion.

## 1. Inspect first; ask only what changes the plan

- Read-only: locate Codex, proxy, Timem Host and browser (including WSL/containers). Check OS/CPU, service user, versions, login status, listeners and supervisor. Loopback must work from the Host, not just the browser. Wrong machine? Redirect the user, don't expose a port.
- In the user's language recommend the smallest change. Ask one unresolved question at a time; wait. Example: “发现可复用的本机代理。先验证，不重装，可以吗？” For diagnosis only, report findings and stop. On resume check before repeating writes.
- Reuse healthy services unchanged. Otherwise agree on separate instance or replacement, downtime and rollback. Confirm simultaneous Agents and whether service must survive logout.
- Confirm one exact model ID or all authorized Codex models plus initial ID. Enforce scope including aliases/fallbacks; stop if impossible. Default `127.0.0.1`. Non-loopback requires agreed clients/address/port, restricted ingress, authentication and valid TLS. Keep management local. Never give clients `0.0.0.0`.
- Confirm downloads, installs and service changes first. For each off-machine or potentially billable request explain destination, data and cost; obtain explicit permission, including automatic probes. Never expose secrets or raw logs.

## 2. Configure only what is missing

- Check PATH and service identity before installing. Offer official Codex with private interactive login or an approved existing gateway. Use a trusted OS/CPU-matched proxy binary (e.g. CLIProxyAPI); verify publisher/checksum. Offline or corporate: use approved packages, egress and CA per hop. Never bypass TLS or policy. If blocked, give the next user/admin action and defer affected steps.
- Keep Codex intact. Never access login, upstream or management secrets. For a new proxy, generate a random, revocable client key locally and register it for Timem. For reuse, ask before provisioning a dedicated client key; never extract stored keys or rotate other clients. No supported issuance? Request admin provisioning; report blocked, not ready.
- Stage separately: free port, distinct service/config/credentials, private backup. Verify foreground, then supervise with absolute paths, bounded logs and restart backoff. Prefer macOS LaunchAgent, Linux systemd user unit or Windows per-user scheduled task. Without a supervisor report temporary mode. Verify restart/logout separately; ask before privilege changes. Verify replacement before approved cutover; on failure stop only your instance and restore prior settings.
- Prefer streaming Responses with native tools. Confirm tradeoffs before changing protocol/model. 401/403: identify failing hop and check access. 404: check base path, protocol and model. 429: respect `Retry-After`; never rotate accounts to evade limits.

**Efficiency**
- KV cache: keep one working account or use supported per-conversation affinity. Continue the same conversation instead of starting a fresh CLI thread per request. Keep model, protocol, static prefix and tool order stable; append deltas, not timestamps in the prefix. Preserve real tool changes. Timem sends no `prompt_cache_key` by default. Preserve supported scoped keys only; never share or force a global key. Leave `prompt_cache_retention` at provider default.
- Concurrency: one resident service, overlapping independent requests; no CLI per call or global serialization. Bound queues and in-flight work within quota where supported. Report configured limits separately from observed peak in-flight requests, not total POSTs or parallel tools. Never load-test user accounts.
- Reliability only: for idle drops on CLIProxyAPI v7.2.109 try `streaming.keepalive-seconds: 15`; for transient failures align `transient-error-cooldown-seconds: 30` and `max-retry-interval: 30`. Check version support. Heartbeats aren't progress. `max-retry-credentials` isn't concurrency. Bound combined retries; never replay partial streams or side effects.

## 3. Verify without writing Timem

Start with isolated fixtures. Prioritize authorized chat, streaming and a harmless tool round trip. Compare sanitized evidence per hop. Report passed, failed, unsupported or pending; fixtures don't prove live readiness. Defer checks requiring enrollment. Never save just to test.

- Routes: POST `/v1/responses`, `/v1/chat/completions` or `/v1/messages` as supported. Omit action suffixes from base URL. Timem adds `/v1/messages` to Anthropic bases without `/v1`. Verify model scope and denial outside it; a model listing proves no inference.
- Auth: verify valid access and rejection of missing/invalid credentials. OpenAI defaults to Bearer; check mapped headers. Anthropic needs `x-api-key` and `anthropic-version`. Verify TLS/ingress before remote use.
- Native: preserve `tools`, `tool_choice`, `parallel_tool_calls`, IDs, arguments, results and errors. Auto may send `timem_capability_probe` with required/auto choice, parallel false then true. Anthropic uses `any` and inverted `disable_parallel_tool_use`. Responses usually skips the probe. Never fake it. Skips, timeouts and text alone are inconclusive; parallel rejection alone doesn't rule out native tools.
- Verify actual Native, not Inline or JSON text. Test one read-only call then two independent calls. Responses: complete `function_call` arguments, unique `call_id`s, matching `function_call_output`s next request and final answer using both. Never execute fragments.
- Stream: check incremental events, first latency, quiet gaps and terminal status (`response.completed` with completed status or Chat finish reason). HTTP 200 alone, truncation, incomplete, failure and disconnect are not success.
- Usage: preserve Responses `response.usage` input/output tokens, `input_tokens_details.cached_tokens` and reported reasoning tokens. For supported Chat request `stream_options.include_usage`, retain final prompt/completion counts, `prompt_tokens_details.cached_tokens` and reasoning counts. Compare nonzero fixtures across hops; preserve zeros, never invent missing counts.
- Only if advertised: verify budgets, reasoning levels and safe image input on wire. Native compaction: normal Responses input ends with `compaction_trigger`, `store:false`, `stream:false`, no tools/images. Preserve opaque `compaction.encrypted_content` only for matching protocol/gateway/model. No separate compact route required.
- Faults/limits/concurrency: isolated fixtures only. Check overload, pre-output and persistent errors, status/backoff and per-hop attempts. During long streams verify short calls and tool continuations complete; cancellation frees capacity.

## 4. Share first, offer to save last

If the route failed or required fields are unknown, report blockers and next action instead of issuing a broken code or saving. Otherwise use the user's language in this exact order: share code first, settings table second, optional MEM question last. Never put the table before the code. Mark untested values.

1. **私密分享码**: deliver a complete one-line code, not a keyless template. Replace example values; default name `Codex_CLI`. Use the same verified daily level in `basic.reasoning_effort` and the table; otherwise omit it and mark pending, not Off.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false},"personal":{"api_key":"<NEW_PROXY_CLIENT_KEY>","http_headers":{},"private_ca_pem":""}}
```

Generate locally in one private operation: insert the dedicated client key in `personal.api_key`, not `basic`. No blank/example key, URL secrets or unrelated headers. Encode UTF-8 JSON as standard padded Base64 without prefix; decode locally and check the key matches the registered one. Never expose the key, code or QR in chat, model/tool output, arguments, logs or history. Write only a new owner-only file in a private local directory (0600 or equivalent); report its path first. Base64 is reversible: treat the file as a password. If secure delivery is unavailable, stop.

2. **Setting | Effective value | Verification**: name, client base URL, bind/port, protocol, model scope/ID, budgets, streaming/tools, cache policy, concurrency, per-hop timeouts, retries/cooldown/heartbeat, persistence and client key configured (yes/no only). Separate defaults, measurements and unknowns. Use the approved CA chain if needed; never include a private key. Clean up tests; leave the service and give stop/rollback steps.

Optional cache check after either route: with consent per call compare two synthetic suffixes once on a verified long common prefix, tools and account. Compare cached/input tokens upstream → proxy → Timem, separating first request from follow-ups. Positive counts show hits, not cause; missing is unknown even if displayed as zero. For zero check prefix, length, routing and expiry. No padding or retries for hits.

3. **Optional create only**
- Show Host Memory `server.mem.space_dir` or Timem `self_tool` path → `space_dir`, plus `memory_dir` if different. Without Host use confirmed `--space`/`TIMEM_SPACE` itself or expanded Host-user `~/.timem/mem`. Never infer from guide path or append `mem` to custom paths. If uncertain ask.
- Substitute actual values: “是否将接入点「Codex_CLI」添加到 Timem 的 MEM「<绝对路径>」？含代理访问密钥，该空间内共享。可确认写入、不写入、换 MEM 或改名。重名时会加当天日期。” Wait. Silence, refusal or edits aren't consent.
- Check all name pages on the chosen Host. Exact collision: append Host-local `_YYYYMMDD`, e.g. `Codex_CLI_20261231`, then `_2`, `_3` until free. Recheck before saving. If name, MEM, fields or method change, refresh both outputs and reconfirm. Never overwrite or duplicate an import.
- Use 设置 → 模型接入点 → 导入分享 once on the confirmed Host. Paste the full line privately; no second key entry. For assisted import use only a supported private local handoff that keeps the code out of model context; otherwise let the owner paste. Never send secrets to endpoint authoring tools. Manual import uses numeric suffixes. Loopback works only on the proxy host.
- For another MEM use its own Host. Startup may initialize files and probe keyed endpoints: require startup and network approval before `--no-open --space "<absolute MEM>"`. Never edit `model_endpoints.json`, switch/restart a busy Host or change bindings.
- Before import obtain consent for any automatic upstream probes. Verify actual MEM/name, public fields and key-configured status. Check uncertain outcomes before retrying. With permission verify chat and tool continuation on the **imported** entry, not a lookalike. Report imported vs tested separately. Clear private clipboard and remove the transfer file when no longer needed; revoke the client key on exposure.
