# Codex → resident API proxy (optional Timem setup)

**先遵守这两条交互规则，全程有效：**

1. 与用户的询问界面使用选项模式，言简意赅，方便用户选择，且允许输入其他内容。
2. **让用户知道你在忙什么、测什么。** 每个阶段开始时用一句话说明正在做的事和要验证的结果。耗时较长时简报进度，结束后说明结果和下一步。例如：“正在通过代理逐个测试 Codex 的 4 个模型，确认能否正常回复。” 不刷屏，不展示密钥或原始日志作为进度。

Use shipped software, no development. Read to EOF. In Timem keep the guide URI, step and non-secret evidence in a memo; after compaction reopen and recheck state. Clear on completion.

## 1. Inspect and ask only about decisions

- Inspect the target machine read-only. Check Codex and CLIProxyAPI installations separately from active services. Match service, executable and listener (including WSL/containers). A binary on PATH does not mean a proxy is running. For diagnosis only, report and stop.
- Use the user's language. Ask about decisions and permissions, not technical settings. On resume recheck before repeating writes.
- If an active proxy exists, show its address and status and ask below. Default to **new** but wait for confirmation. If several run, identify which to reuse. A new instance gets a separate port, config, client key and service; leave existing clients untouched. Reuse the installed program where compatible, not its running instance.

  > **发现正在运行的代理，怎么处理？**
  > 1. 新建一个，保留现有代理（默认）
  > 2. 复用现有代理
  > 3. 其他（自行输入）

## 2. Check versions and models before changing anything

- Locate the actual CLIProxyAPI executable and version, including the running service path. Check OS/CPU and Codex login status, not credentials. If absent, offer a trusted install. Ask before downloads, installs, upgrades, service changes or network calls.
- Identify the **four newest visible models in this user's Codex**, using its picker and current account metadata (`models_cache.json` under `CODEX_HOME`, normally `~/.codex`; read only model metadata). Prefer reliable release dates; if uncertain, label the ordering provisional. Use fewer if fewer exist. Do not invent models, filter by the proxy catalog or treat `/v1/models` as a capability test.
- Compare these models against the installed release and known routing support. If the proxy significantly predates them, ask **先更新 CLIProxyAPI / 先试当前版本**. A stale list alone is not a rejection. For upgrades check for a newer trusted build, preserve settings, agree downtime and rollback, and obtain approval before changes.

## 3. Choose where to listen

Check a free local port and substitute its actual number. For reuse show the existing address instead; do not rebind without consent. Recheck at startup; if occupied, offer another port.

> **代理要在哪儿用？**
> 1. 仅本机：`127.0.0.1:<可用端口>`（推荐）
> 2. 公网访问（需配置安全连接和访问权限）
> 3. 自定义 IP 和端口

For public access confirm the intended clients and exposure first. Require authentication, valid TLS and restricted ingress before opening access. Keep management local. Use a reachable client URL, never `0.0.0.0`. If protections are unavailable, stop before exposure.

## 4. Set up the resident proxy

**The four Codex models are probe samples only, not an allowlist.** Do not add model-ID restrictions to the proxy, its routes or client keys. Preserve the requested model ID so other and future models can be used without editing a fixed list, subject to upstream support and existing access policy. The model chosen for a Timem endpoint applies only to that endpoint. Verify that setup added no model filters; a failed probe must not create a denylist either.

- Check PATH and service identity before installing. Offer official Codex with private interactive login or an approved existing gateway. Use a trusted OS/CPU-matched proxy binary (e.g. CLIProxyAPI); verify publisher/checksum. Offline or corporate: use approved packages, egress and CA per hop. Never bypass TLS or policy. If blocked, give the next user/admin action and defer affected steps.
- Keep Codex intact. Never access login, upstream or management secrets. For a new proxy, generate a random, revocable client key locally and register it for the intended client. For reuse, ask before provisioning a dedicated client key; never extract stored keys or rotate other clients. No supported issuance? Request admin provisioning; report blocked, not ready.
- Keep the proxy running as a supervised resident service suited to the OS. Verify it survives closing the setup terminal, starts at the agreed login/boot point and recovers from failure with bounded restart backoff. Check status and a local health request. Never disrupt a live service to test recovery.
- For migration, stage separately with a free port, distinct config and credentials, and a private backup. Verify replacement before approved cutover; on failure stop only your instance and restore prior settings.
- Prefer streaming Responses with native tools. Confirm tradeoffs before changing protocol/model. 401/403: identify failing hop and check access. 404: check base path, protocol and model. 429: respect `Retry-After`; never rotate accounts to evade limits.

**Efficiency**
- KV cache (sticky routing): with one account keep it stable. With multiple accounts enable the installed version’s documented per-conversation affinity so each conversation stays on its original healthy upstream. Verify the effective setting and consistent routing across follow-ups without exposing identifiers. If unsupported, report that limitation; do not invent a flag or claim a cache hit. Continue the same conversation instead of starting a fresh CLI thread per request. Keep model, protocol, static prefix and tool order stable; append deltas, not timestamps in the prefix. Preserve real tool changes. Timem sends no `prompt_cache_key` by default. Preserve supported scoped keys only; never share or force a global key. Leave `prompt_cache_retention` at provider default.
- Concurrency: **请在代理能力范围内把并发能力调整到最大。** Do not ask users to estimate simultaneous requests. Respect upstream quotas and local policy. If no maximum is documented, impose no extra cap. Use one service, overlapping independent requests; no CLI per call or global serialization. Bound queues and in-flight work within quota where supported. Report configured limits separately from observed peak in-flight requests, not total POSTs or parallel tools. Never load-test user accounts.

**Stable connections — CLIProxyAPI v7.2.109 reference.** Check installed version support. Merge the supported settings without replacing unrelated configuration. Preserve working overrides unless a change is approved.

```yaml
streaming:
  keepalive-seconds: 15
  bootstrap-retries: 0
transient-error-cooldown-seconds: 30
max-retry-interval: 30
request-retry: 1
```

The 15 s heartbeat protects quiet streams; avoid intermediary buffering and shorter idle timeouts. Align the retry wait with the 30 s cooldown. The retry counts are starting values, not a universal optimum. Bound total retries across hops; never replay a partial stream or side effect. `max-retry-credentials` is not concurrency. Verify effective values and overlap with isolated fixtures; report the actual settings and limitations.

## 5. Test those four models through the proxy, then resolve failures

- Show the model names, destination, harmless test input and potential cost. Get explicit permission for the batch (one minimal request per authorized model). Without consent, mark pending. Never exceed authorized scope, substitute models, test direct upstream instead, or claim success from a listing.
- For each, send the exact ID through the configured proxy, normally POST `/v1/responses`. Require a completed answer, check returned model identity where provided, and record success, failure or pending separately. Check the other authorized models even if one fails. Omit action suffixes from the client base URL.
- Locate failures by hop: service and port, API path and protocol, proxy version/routing, login, access, quota and upstream model availability. Fix within approval, then retest affected models with permission. For incompatibility offer **重新选择模型 / 升级 CLIProxyAPI 后重试**. Respect permission denials. Never silently downgrade. Clearly identify unresolved failures.
- Additional checks below are not four full suites. Use isolated fixtures or separate permission for live checks; fixtures do not prove live readiness.

- Auth: verify valid access and rejection of missing/invalid credentials. OpenAI defaults to Bearer; check mapped headers. Anthropic needs `x-api-key` and `anthropic-version`. Verify TLS/ingress before remote use.
- Native: preserve `tools`, `tool_choice`, `parallel_tool_calls`, IDs, arguments, results and errors. Auto may send `timem_capability_probe` with required/auto choice, parallel false then true. Anthropic uses `any` and inverted `disable_parallel_tool_use`. Responses usually skips the probe. Never fake it. Skips, timeouts and text alone are inconclusive; parallel rejection alone doesn't rule out native tools.
- Verify actual Native, not Inline or JSON text. Test one read-only call then two independent calls. Responses: complete `function_call` arguments, unique `call_id`s, matching `function_call_output`s next request and final answer using both. Never execute fragments.
- Stream: check incremental events, first latency, quiet gaps and terminal status (`response.completed` with completed status or Chat finish reason). HTTP 200 alone, truncation, incomplete, failure and disconnect are not success.
- Usage: preserve Responses `response.usage` input/output tokens, `input_tokens_details.cached_tokens` and reported reasoning tokens. For supported Chat request `stream_options.include_usage`, retain final prompt/completion counts, `prompt_tokens_details.cached_tokens` and reasoning counts. Compare nonzero fixtures across hops; preserve zeros, never invent missing counts.
- Only if advertised: verify budgets, reasoning levels and safe image input on wire. Native compaction: normal Responses input ends with `compaction_trigger`, `store:false`, `stream:false`, no tools/images. Preserve opaque `compaction.encrypted_content` only for matching protocol/gateway/model. No separate compact route required.
- Faults/limits/concurrency: isolated fixtures only. Check overload, pre-output and persistent errors, status/backoff and per-hop attempts. During long streams verify short calls and tool continuations complete; cancellation frees capacity.

## 6. Deliver the running proxy independently

Show the owner a short **Setting | Effective value | Verification** table: reachable Base URL, API Key (only the newly issued dedicated proxy client key in a verified private owner conversation), protocol, bind address, model results, streaming/tools, cache, concurrency, retry/heartbeat, service status and stop/start instructions. Never disclose Codex login, upstream, management or other clients’ secrets. Keep credentials out of arguments, logs, groups and third parties. If the channel is not private, use an owner-only local handoff. Leave the service running. No Timem installation is required.

## 7. Offer Timem and model choice

Ask **要为 Timem 配置哪个模型？** List the same four newest Codex models first, with test results, then **自定义模型** and **暂不配置 Timem**. On decline stop here without opening MEM. Test a custom or pending choice through the proxy with permission. If the chosen route fails, diagnose as above; never issue a broken code. Reuse valid test results.

## 8. Provide a complete private share code before asking about MEM

Build one complete endpoint for both delivery paths. Both must work from an empty MEM with no further endpoint setup. Include the registered dedicated proxy client key in both, never a blank, masked value or placeholder. In the Timem summary show only key status; do not repeat the key separately.

**Set these values directly in both the share code and MEM: `max_llm_input_tokens: 270000`, `max_llm_output_tokens: 10000`, `reasoning_effort: medium`.** Never ask the user to choose or confirm budgets. Do not recalculate them from Codex’s default window or effective percentage, reduce them, or switch models because of those figures. These are configured values, not measured capacity. If validation or a request actually fails, report the failure without silently changing the settings.

Set `requirements.provider` to `openai` for OpenAI Codex models. Include `requirements.allowed_reasoning` with the supported levels for the exact model and route, including the daily level. For `gpt-6.2-sol` and `gpt-6.3-astra` use `low`, `medium`, `high`, `xhigh`, `max` unless restricted. Don't copy this list to unrelated models. A daily level alone does not populate the Agent's selector.

Replace the example model, address and key with the real values. Keep the fixed budgets, `basic.reasoning_effort` and `basic.requirements` intact.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"gpt-6.3-astra","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":270000,"max_llm_output_tokens":10000,"stream":true,"reasoning_effort":"medium","requirements":{"version":1,"provider":"openai","allowed_reasoning":["low","medium","high","xhigh","max"]},"function_calling":true,"native_compaction":false},"advanced":{"request_fields":{},"allow_cross_origin_redirects":false},"personal":{"api_key":"<NEW_PROXY_CLIENT_KEY>","http_headers":{},"private_ca_pem":""}}
```

Use the approved route, streaming and native tools, with native compaction off by default. Include required headers and approved CA certificates only; never include a private key. Encode UTF-8 JSON as standard padded Base64 without prefix. Decode locally and verify every field including the registered key. Paste the entire single line in a code block in the owner's private conversation. No path-only, blank or truncated code. Treat it as a password; revoke on exposure.

Show the chosen name, URL, model, input/output budgets, daily and selectable reasoning, streaming and tool settings. Explain: **WebUI → 设置 → 模型接入点 → 导入分享**，粘贴整行并导入一次，再从候选区选择该接入点，无需补填密钥。若稍后选择代写，请勿重复导入。 Loopback works only on the proxy machine.

## 9. Offer direct MEM write last

Only after showing the code and instructions, ask the owner about saving. If the name changes, refresh the code and confirm the new name. Do not duplicate a completed import.

- Confirm the Host MEM (`server.mem` or `self_tool` path: `space_dir`, store under `memory_dir`). Offline use the confirmed absolute `--space` / `TIMEM_SPACE` or Host user's expanded `~/.timem/mem`. Never infer from the guide location. Resolve uncertainty first.
- Inspect names locally without printing the store. Default `Codex_CLI`; on exact collision append Host-local `_YYYYMMDD`, then `_2`, `_3` until free. Substitute the actual name, levels, budgets and path. Wait for explicit consent; reconfirm changes. Never restart or switch bindings yourself.

> **要写入 Timem 吗？**
>
> 接入点：`<名称>` · Medium · 270K/10K
>
> 位置：`<绝对路径>/model_endpoints.json`
>
> 此空间内共享代理密钥。重新启动后可能自动检查连接。
>
> 1. 已退出 Timem 服务，帮我写入，之后我再启动
> 2. 不用写入，我自己导入

- Yes → first verify no Host is running on this MEM (check Host status and local processes). An active Host can overwrite external edits during background probes. If running or uncertain, skip writing and explain how to use the code already provided. Otherwise read the current UTF-8 JSON array (missing file only → `[]`). Append one **flat** object: fresh unique `id` (`endpoint_` + random UUID), `name`, and all fields of `basic`, `advanced` and `personal` above at top level (including `api_key`). Preserve every other entry and unknown field. Never write the share envelope to disk.
- Require a private owner-controlled directory and no concurrent writers. Reject links, malformed stores or changed inputs. Write an exclusive same-directory temporary file (0600 or owner-only ACL), flush and sync, recheck original and name, atomically replace, reread and verify. Clean up temporary files. On uncertainty check before retrying; never duplicate.
- Report saved vs not saved. After success: “请现在重新启动一次 Timem Host，加载新接入点。” The Host loads the file at startup, not on external edits. Never import twice. After restart verify the actual entry, distinguishing saved, loaded and tested. Verify the reread fields against the decoded share, including the key, before reporting success.

Optional end-to-end cache check after successful load or import: with consent per call compare two synthetic suffixes once on a verified long common prefix, tools and account. Compare cached/input tokens upstream → proxy → Timem, separating first request from follow-ups. Positive counts show hits, not cause; missing is unknown even if displayed as zero. For zero check prefix, length, routing and expiry. No padding or retries for hits.
