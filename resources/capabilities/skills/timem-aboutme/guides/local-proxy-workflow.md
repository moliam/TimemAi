# Codex → resident API proxy → Timem

Use shipped software, no development. Read to EOF. In Timem keep the guide URI, step and non-secret evidence in a memo; after compaction reopen and recheck state. Clear on completion.

## 1. Inspect first; ask only what changes the plan

- Read-only: locate Codex, proxy, Timem Host and browser (including WSL/containers). Check OS/CPU, service user, versions, login status and listeners. Loopback must work from the Host, not just the browser. Wrong machine? Redirect the user, don't expose a port.
- In the user's language recommend the smallest change. Ask one unresolved question at a time; wait. Example: “发现可复用的本机代理。先验证，不重装，可以吗？” For diagnosis only, report findings and stop. On resume check before repeating writes.
- Reuse healthy services without disrupting existing clients. Otherwise agree on separate instance or replacement, downtime and rollback. Confirm expected concurrency.
- Confirm one exact model ID or all authorized Codex models plus initial ID. Enforce scope including aliases/fallbacks; stop if impossible. Default `127.0.0.1`. Non-loopback requires agreed clients/address/port, restricted ingress, authentication and valid TLS. Keep management local. Never give clients `0.0.0.0`.
- Confirm downloads, installs and service changes first. For each off-machine or potentially billable request explain destination, data and cost; obtain explicit permission, including automatic probes. Keep diagnostics free of secrets and raw logs.

## 2. Configure only what is missing

- Check PATH and service identity before installing. Offer official Codex with private interactive login or an approved existing gateway. Use a trusted OS/CPU-matched proxy binary (e.g. CLIProxyAPI); verify publisher/checksum. Offline or corporate: use approved packages, egress and CA per hop. Never bypass TLS or policy. If blocked, give the next user/admin action and defer affected steps.
- Keep Codex intact. Never access login, upstream or management secrets. For a new proxy, generate a random, revocable client key locally and register it for Timem. For reuse, ask before provisioning a dedicated client key; never extract stored keys or rotate other clients. No supported issuance? Request admin provisioning; report blocked, not ready.
- Keep the proxy running as a resident service in a way suited to this machine and the user's needs.
- For migration, stage separately with a free port, distinct config and credentials, and a private backup. Verify replacement before approved cutover; on failure stop only your instance and restore prior settings.
- Prefer streaming Responses with native tools. Confirm tradeoffs before changing protocol/model. 401/403: identify failing hop and check access. 404: check base path, protocol and model. 429: respect `Retry-After`; never rotate accounts to evade limits.

**Efficiency**
- KV cache: keep one working account or use supported per-conversation affinity. Continue the same conversation instead of starting a fresh CLI thread per request. Keep model, protocol, static prefix and tool order stable; append deltas, not timestamps in the prefix. Preserve real tool changes. Timem sends no `prompt_cache_key` by default. Preserve supported scoped keys only; never share or force a global key. Leave `prompt_cache_retention` at provider default.
- Concurrency: one service, overlapping independent requests; no CLI per call or global serialization. Bound queues and in-flight work within quota where supported. Report configured limits separately from observed peak in-flight requests, not total POSTs or parallel tools. Never load-test user accounts.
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

## 4. Finish: ask to save, paste the share code, show the settings

Use the owner's language. If the route failed or required values are missing, explain how to unblock it; don't save or issue a broken code. Otherwise **only the write is optional**. Use two turns in the owner's private conversation. **First reply: ask only the save question and end the turn. No code or table yet.** After the answer, report the write result and deliver 2 and 3 together, even if saving was declined or blocked.

### 1. Ask once, then write on approval

- Confirm the Host MEM (`server.mem` or `self_tool` path: `space_dir`, store under `memory_dir`). Offline use the confirmed absolute `--space` / `TIMEM_SPACE` or Host user's expanded `~/.timem/mem`. Never infer from the guide location. Resolve uncertainty first.
- Inspect names locally without printing the store. Default `Codex_CLI`; on exact collision append Host-local `_YYYYMMDD`, then `_2`, `_3` until free. Substitute the actual name and path: “要把「<名称>」和代理访问密钥写入「<绝对路径>/model_endpoints.json」吗？此 MEM 内共享，如有运行中的 Timem Host，请先停好再确认，写完再启动，启动可能触发探测。不写也会给你分享码和配置。” Wait for explicit consent. Reconfirm changes; never restart or switch bindings yourself.
- Yes → first verify no Host is running on this MEM (check Host status and local processes). An active Host can overwrite external edits during background probes. If running or uncertain, skip writing, explain why and still deliver 2 and 3. Otherwise read the current UTF-8 JSON array (missing file only → `[]`). Append one **flat** object: fresh unique `id` (`endpoint_` + random UUID), `name`, and all fields of `basic` and `personal` below at top level. Preserve every other entry and unknown field. Never write the share envelope to disk.
- Require a private owner-controlled directory and no concurrent writers. Reject links, malformed stores or changed inputs. Write an exclusive same-directory temporary file (0600 or owner-only ACL), flush and sync, recheck original and name, atomically replace, reread and verify. Clean up temporary files. On uncertainty check before retrying; never duplicate.
- Report saved vs not saved. After success: “请现在重新启动一次 Timem Host，加载新接入点。” The Host loads the file at startup, not on external edits. Don't wait for restart before delivering 2 and 3.

### 2. Paste the complete 分享码

Replace the example with the same effective settings. Include verified daily `basic.reasoning_effort` or omit it and mark pending.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false},"personal":{"api_key":"<NEW_PROXY_CLIENT_KEY>","http_headers":{},"private_ca_pem":""}}
```

Insert only the dedicated registered proxy client key in `personal.api_key`. Encode UTF-8 JSON as standard padded Base64 without prefix. Decode locally to verify all fields. **Paste the exact full single line in a code block**, never a path, placeholder or shortened text. Base64 is reversible: warn the owner to treat it as a password. Use private output only; never print the raw key separately or send credentials to logs, command arguments, group chats or third parties. Revoke on exposure.

If not saved, paste once in 设置 → 模型接入点 → 导入分享; no second key needed. If saved, don't import again. Loopback works only on the proxy host.

### 3. Show readable connection details

**Setting | Effective value | Verification**: show name, full `base_url` link, bind/port, API and response protocols, model scope/ID, input/output budgets, reasoning, streaming, tools, cache policy, concurrency, timeouts, retries/cooldown/heartbeat, persistence and key configured (yes/no only). Separate measured, configured and pending. Give stop/rollback steps. After restart or import verify the actual entry; distinguish saved from loaded and tested. Obtain permission for probes and live chat/tool checks.

Optional cache check after successful load or import: with consent per call compare two synthetic suffixes once on a verified long common prefix, tools and account. Compare cached/input tokens upstream → proxy → Timem, separating first request from follow-ups. Positive counts show hits, not cause; missing is unknown even if displayed as zero. For zero check prefix, length, routing and expiry. No padding or retries for hits.
