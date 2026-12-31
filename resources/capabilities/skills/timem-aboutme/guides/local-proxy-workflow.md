# Connect Codex to Timem through a local proxy

Act only on the user's request, using installed tools. In Timem, keep this guide's URI, current step and non-secret evidence in a memo; reopen it and check live state after compaction, then delete the memo when done. If limited, continue reading through EOF. Give the share code and table first; a Timem write is optional and last.

## 1. Inspect locally and agree on scope

Identify Codex/proxy versions, processes, listeners, configs, service manager and running Timem instances (read-only; no target MEM needed yet). Do not print credentials or raw logs. Ask in the user's language and wait for answers:

- **Existing proxy:** reuse if suitable, replace with confirmed downtime and rollback, or run separately with distinct ports, service names, configs and credentials. Never stop unidentified services or delete logins.
- **Models:** one exact user-supplied ID or all Codex models available to the account. Enforce the allowlist at the proxy, including aliases/fallbacks; test denial outside scope. If enforcement is unsupported, stop rather than broaden access. For all-model access also ask which exact model to use first.
- **Network:** prefer `127.0.0.1`. For public access agree on address, port and permitted clients; require authenticated TLS with a valid certificate and restricted ingress before exposure. Keep management local. `0.0.0.0` is a bind address, not a client URL. Verify remote access from an authorized client or mark it unverified.
- **Capacity:** agree on simultaneous Agents and whether the service must survive logout.

Confirm downloads, installation, and service changes before doing them. Connecting Codex does not authorize a Timem write. For **each** off-machine request or potentially quota-consuming operation, explain destination, data and cost, then obtain explicit permission. This includes automatic probes on save (see below). Use local fixtures first; do not load-test by default.

## 2. Configure and start

Keep Codex intact; the user signs in through its supported interactive flow. Create a distinct random proxy token in an owner-only file (private directory, mode 0600 or equivalent); protect configs containing it too. Never read the user's login credentials or expose the proxy token in output, arguments or share codes.

Run one supervised service for many requests, not one CLI per request. Verify startup and the listener in the foreground. For a resident proxy, use a service manager with an explicit config path, bounded logs, restart backoff/rate limit and no duplicate instances. Check restart and logout separately; stage a replacement before stopping the old service when possible, and restore the old service if replacement fails.

For compatible Codex models prefer OpenAI Responses with streaming and native tools. Use the routes and capabilities below to choose and validate the endpoint.

**Improve prompt cache hits (缓存命中).** If supported, enable per-conversation sticky routing: keep account, model and protocol stable instead of rotating per call. Preserve system prefix and tool order; keep volatile data at the end. Where both hops support `prompt_cache_key`, preserve a stable, user/conversation-scoped key. Never share it, force a global key or invent endpoint fields. Leave `prompt_cache_retention` at provider default.

### Tune only for a diagnosed failure

For CLIProxyAPI v7.2.109, test `streaming.keepalive-seconds: 15` if idle disconnects warrant it. In the loopback control, it let a 135 s quiet stream finish with one Timem request and one upstream POST; with heartbeat off Timem reissued the request. A heartbeat is not model progress. Check buffering, idle/total deadlines and upstream errors per hop.

Tune retry and cooldown separately. With the tested `transient-error-cooldown-seconds: 30` and `max-retry-interval: 30` (wait at least as long as cooldown), one pre-output 503 recovered in about 30 s (1 Timem request, 2 upstream POSTs). A lean `request-retry: 1` / `streaming.bootstrap-retries: 0` trial with version-default cooldown took about 60 s (7 Timem requests, 2 upstream POSTs). During 155 s of persistent 503s it made fewer upstream POSTs (3 vs 6) but more Timem requests (16 vs 2); neither run measured retry exhaustion. Do not adopt the lean profile with unaligned defaults or treat the older retry count as a recommendation. Start from an aligned 30 s cooldown/wait on this version; test a small retry budget against both recovery latency and request counts before adopting it. Check installed-version settings; these are loopback results, not provider guarantees.

Budget Timem and proxy retries together: retry loops can multiply attempts. `max-retry-interval` bounds credential cooldown waiting, not stream duration; `max-retry-credentials` caps distinct credentials tried, not concurrency. Do not blindly replay partial streams or side-effecting tools. Reduce load under saturation before adding retries.

## 3. Verify without changing Timem

**Private key rule for every route, including share recipients:** A Web save with a key for Responses may trigger an automatic upstream probe even with `native_compaction: false`. Obtain upstream consent **before** the user enters the token privately and saves. Without upstream consent, leave the key and live verification pending. Even a keyless save requires separate permission in Output 3. Do not read or transfer the token yourself. Give other users separate access.

### Preserve native-tool negotiation

Forward native `tools`, `tool_choice` and `parallel_tool_calls` unchanged, and relay structured calls, arguments, IDs, results and errors. When Timem negotiates an unknown Auto endpoint, it can send the harmless `timem_capability_probe` function with `tool_choice: required` (or `auto` where the catalog requires it), first with `parallel_tool_calls: false`, then `true` if parallel negotiation is not disabled and the first probe succeeds. Anthropic uses `tool_choice.type: any` (required) and inverted `disable_parallel_tool_use`. Do not special-case the probe or fabricate its replies.

Timem normally skips this tool probe for known-native paths, including Responses: skipped is not failed or verified. A timeout, auth/server error or text-only response is inconclusive, not proof of unsupported tools. An explicit field rejection can affect Auto negotiation; a rejection of parallel control does not by itself rule out native tools. Check the resolved mode and the actual wire; unexpected Inline fails native acceptance. The separate native-compaction probe on keyed Responses saves is not a tool-negotiation result.

### Proxy acceptance checks

Verify ordinary chat and native tool use through the proxy with authorized tests; report unverified checks explicitly. Use isolated fixtures first. Defer checks needing a saved endpoint until after an approved save. Never save or import just to test. Live checks require the separate approval above. Compare sanitized upstream and downstream evidence. Mark each applicable row passed, failed or unverified; identify unsupported features explicitly rather than advertising them. The local fixture does not establish live production readiness.

| Contract | Verify |
|---|---|
| Protocol, routes and model scope | With a `/v1` base URL, Responses POSTs to `/v1/responses`, Chat Completions to `/v1/chat/completions`, and Anthropic Messages (only if offered) to `/v1/messages` (Timem adds `/v1/messages` to an Anthropic base without `/v1`). Do not append the action to the configured base URL. Check the request model ID and proxy allowlist, including alias/fallback denial. If the proxy offers `GET /v1/models`, verify its authorized listing; a list is not a successful model request. |
| Authentication and isolation | Verify correct auth succeeds and missing/invalid proxy credentials are refused; OpenAI defaults to Bearer, supported endpoint mappings may specify `api-key` or `x-api-key`, and Anthropic uses `x-api-key` plus `anthropic-version`. Keep upstream credentials separate; never disclose either side's secrets in logs, status or share codes. Verify TLS/restricted ingress before any public use. |
| Negotiation and native tools (required) | Apply the rules above and verify resolved Native and actual native wire. Send one harmless read-only call, then two independent calls in one turn. For Responses, preserve `function_call`, complete arguments and unique `call_id`s; the next request must carry both matching `function_call_output`s and finish using both results. Plain JSON text is not a substitute. Never execute partial arguments or duplicate a side-effecting call. |
| Streaming and terminal status | Verify incrementally delivered events, first-event latency, longest quiet gap and completion beyond the usual idle window. Require Responses `response.completed` with completed status or the matching Chat terminal framing and finish reason. Test Responses `response.incomplete`/`response.failed`/`error`, Chat length truncation, and missing terminals or disconnects separately. Never turn truncation, failure or HTTP 200 alone into success. |
| Rate limits and retry | Preserve HTTP status, meaningful sanitized errors and `Retry-After` when provided. Check 429/quotas, one transient pre-output failure and persistent failure; bound queues/retries, give explicit overload feedback, count actual requests per hop and avoid replaying partial streams. |
| Context, reasoning and images | Verify documented or measured input/output budgets, boundary and over-limit behavior, and supported reasoning levels on the configured wire; do not silently replace or drop requested settings. Where image input is supported, test a small safe image and verify the protocol's image item survives without exposing private media. Otherwise record unsupported. |
| Usage and cache | Preserve final Responses `response.usage` including `input_tokens`, `input_tokens_details.cached_tokens`, `output_tokens`, and reported `output_tokens_details.reasoning_tokens`. For Chat, forward `stream_options.include_usage` when supported and preserve final `usage` including `prompt_tokens`, `prompt_tokens_details.cached_tokens`, `completion_tokens` and reported `completion_tokens_details.reasoning_tokens`. Compare both hops with nonzero fixtures; preserve real zeroes and leave missing values unknown. |
| Native compaction (when advertised) | Timem ends the normal `/v1/responses` input with `compaction_trigger`, sends `store: false` and `stream: false`, and omits tools and images. `/responses/compact` is not required. Verify the returned opaque `compaction` item with nonempty `encrypted_content` survives unchanged and is replayed for the same protocol/gateway/model identity; verify a different identity does not reuse it. Never synthesize a successful observation or treat this as a native-tools probe. |
| Mixed Agents and cancellation (local engineering test only) | Do not load-test each user's installation. In the local CLIProxyAPI v7.2.109 fixture, eight Timem Agents overlapped on one proxy: seven finished, one was cancelled, nine upstream POSTs including one native continuation. This is not an account capacity guarantee. For regressions use loopback fixtures: verify short calls and tool follow-ups finish during long streams, cancellation frees capacity, and count extra attempts. For serialization check locks, queues, connection pools and buffering. |

## 4. Deliver first, then offer to save

### Output 1: A paste-ready 分享码

Deliver this and Output 2 in the user's language **before** asking to write. No running Timem, MEM selection, login to Timem or endpoint save is required. Use `Codex_CLI` unless the user supplied a name.

Use one confirmed set of public values. Replace the example values below with the installed service's values. Keep the share object basic-only: no credentials, URL query, custom headers, `personal` or `advanced`.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false}}
```

Encode the UTF-8 JSON as standard padded Base64, no prefix. Decode locally and compare to the public values. Give the actual code in a single-line code block. Base64 is not encryption. For manual import: 设置 → 模型接入点 → 导入分享. Import creates an entry; do not both import and save. Follow the private key rule above. Loopback addresses work only on the proxy host.

### Output 2: A readable configuration table

Use **Setting | Effective value | Verification**. Include proposed endpoint name, original client base URL, bind/port, protocol, model scope and selected ID, budgets, streaming/native tools, observed concurrency, per-hop idle/total timeouts, retries/cooldown/heartbeat/bootstrap retries, persistence and **token file path only**. Mark defaults, measured values and unknowns. Stop temporary jobs, remove test files, leave the requested service available, and give stop/rollback instructions.

Match share code (QR if used) and save: URL, protocol, model, tools. Report cache policy and evidence. After either route, with consent per call, vary only the suffix of two nearby requests with a long identical prefix. Compare cached/input tokens upstream → proxy → Timem. Positive upstream counts prove hits; missing is unknown even if shown as zero. For zero check length, prefix, route, expiry.

### Output 3: Optional write to one confirmed MEM

1. Show the **absolute target on the Timem Host**. MEM stores settings shared by Agents in that space. Use the intended running Host's Memory display (`server.mem.space_dir`) or Timem `self_tool` type `path` → `space_dir`. If `memory_dir` differs, show it separately as the configuration storage directory. Never infer the space from the guide path, project or install directory. Without a running Host, propose the confirmed `--space`/`TIMEM_SPACE` directory itself, otherwise the Host user's expanded `~/.timem/mem`. If uncertain, ask which absolute path; never guess or append `mem` to a custom path.
2. Ask in the user's language **after both outputs**, substituting actual values: “是否将接入点「Codex_CLI」添加到 Timem 的 MEM「<绝对路径>」？这是该空间共享的配置。可确认写入、不写入、换 MEM 或改名。重名时会加当天日期。” Wait. Decline or silence means **no write**. Changing name or path is not consent. Never switch a busy Host's MEM.
3. Verify the chosen Host and list **all** names there (follow pagination). Use the trimmed user name or `Codex_CLI`. On an exact collision append the Host's local date `_YYYYMMDD`, e.g. `Codex_CLI_20261231`; for further collisions try `_2`, `_3`, … on that dated base, first free. Confirm the final path and name again if either changed; refresh the share code and table if renamed. Recheck immediately before saving. On conflict or space change stop and reconfirm; never edit or reuse a namesake. If already imported by the user, do not duplicate it.
4. **Create only** on the authorized Host. Inside Timem follow [endpoint authoring](timem://skills/timem-aboutme/guides/endpoint-authoring.md): validate `name` plus flattened `basic` without an existing ID, then save with product confirmation. External Codex: use Timem Web → 设置 → 模型接入点 → 新增接入点. If the form requires daily reasoning, select only a verified level and include it in `basic.reasoning_effort` and the table. Unset is not Off. If no equivalent exists, defer and offer manual import. Manual import has different numeric suffixes. For another MEM use its own Host. Starting a Host may initialize files and probe keyed endpoints: require explicit startup and network approval before using the installed executable with `--no-open --space "<absolute MEM>"`. Never edit `model_endpoints.json`, restart a busy Host, change bindings or bypass confirmation. If unavailable, leave unsaved and offer manual import.
5. Read back the actual MEM, name, public fields and key status. Check uncertain outcomes before retrying. Report saved, skipped or pending and any unverified checks. Never expose tokens.
