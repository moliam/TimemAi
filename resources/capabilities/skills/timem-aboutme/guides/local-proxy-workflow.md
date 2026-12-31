# Connect Codex to Timem through a local proxy

Use finished software only. In Timem, keep this guide's URI, current step and non-secret evidence in a memo; reopen it and check live state after compaction, then delete the memo when done. If limited, continue reading through EOF. Give the share code and table first; a Timem write is optional and last.

## 1. Inspect locally and agree on scope

First identify OS/architecture, service owner, Codex, proxy, Timem Host and browser locations (including WSL/containers). Inspect versions, login status, listeners and service manager read-only. Never print raw logs or secrets. Loopback means the Host's own network namespace, not the browser. If acting on the wrong machine, redirect the user to the correct one, not a public bind.

In the user's language summarize findings, recommend the smallest change and ask only the next unresolved decision. Respect prior answers; wait for consent before changes. Example: “发现可复用的本机代理。建议先验证，不重装、不改配置，可以吗？” For repair, diagnose first; on resume recheck state instead of repeating writes.

- **Existing proxy:** reuse if suitable, replace with confirmed downtime and rollback, or run separately with distinct ports, service names, configs and credentials. Never stop unidentified services or delete logins.
- **Models:** one exact user-supplied ID or all Codex models available to the account. Enforce the allowlist at the proxy, including aliases/fallbacks; test denial outside scope. If enforcement is unsupported, stop rather than broaden access. For all-model access also ask which exact model to use first.
- **Network:** prefer `127.0.0.1`. For any non-loopback access agree on address, port and permitted clients; require authenticated TLS with a valid certificate and restricted ingress before exposure. Keep management local. `0.0.0.0` is a bind address, not a client URL. Verify remote access from an authorized client or mark it unverified.
- **Capacity:** agree on simultaneous Agents and whether the service must survive logout.

Confirm downloads, installation, and service changes before doing them. Connecting Codex does not authorize a Timem write. For **each** off-machine request or potentially quota-consuming operation, explain destination, data and cost, then obtain explicit permission. This includes automatic probes on save (see below). Use local fixtures first; do not load-test by default.

## 2. Configure and start

Keep Codex intact; the user signs in through its supported interactive flow. For a new proxy only, create a distinct random proxy token in an owner-only file (private directory, mode 0600 or equivalent); protect configs containing it too. Do not rotate existing tokens on reuse. Never read the user's login credentials or expose the proxy token in output, arguments or share codes.

- Missing Codex? Check PATH and service identity first. For a new setup offer official installation and private login, or an existing authorized gateway. Missing proxy? Offer a trusted supported binary (e.g. CLIProxyAPI) matching OS/CPU; verify publisher/checksum. No supported package or permission: stop with the next user/admin action, never require coding.
- Offline or corporate network: use approved offline packages, egress proxy and CA per hop. Never bypass TLS or policy. Defer blocked login/live checks. Test reachability as the service user.
- Reuse healthy services unchanged. For migration preserve old settings privately, stage on a free port, verify before separately approved cutover. On failure stop only your new instance and restore prior settings; never kill an unknown listener.
- For new services test foreground first. Supervise one instance with absolute binary/config paths, bounded logs and restart backoff. Prefer macOS launchd LaunchAgent, Linux systemd user unit where available, Windows per-user scheduled task. Without a manager offer temporary foreground mode, not “resident”. Verify restart and logout separately; ask before changing boot privileges.
- For Codex prefer streaming Responses with native tools. Use Chat or Messages only if actually supported; confirm tradeoffs before switching. Never change models to fix auth. For 401/403 check which hop needs user login/access; 404 check base path/protocol/model; 429 honor backoff, don't rotate accounts to evade limits.

**Improve prompt cache hits (缓存命中).** Keep a working single-account route; for pools enable per-conversation affinity if supported. Avoid rotating account, model or protocol per call. Preserve Timem’s static prefix and appended deltas, tool definitions and order; keep timestamps/random IDs out of the prefix. Heartbeats and retries aid reliability, not caching. Timem sends no `prompt_cache_key` by default. Keep real tool changes. If proxy and upstream support one, preserve a stable user/conversation-scoped key. Never share it or set a global key. Leave `prompt_cache_retention` at provider default.

### Tune only for a diagnosed failure

On CLIProxyAPI v7.2.109, try `streaming.keepalive-seconds: 15` for idle disconnects; align `transient-error-cooldown-seconds: 30` with `max-retry-interval: 30` for transient failures. Check version support. Heartbeats are not progress; the interval limits credential waiting, not stream length. `max-retry-credentials` limits credentials tried, not concurrency. Bound combined retries; never replay partial streams or side effects.

## 3. Verify without changing Timem

**Private key rule for every route, including share recipients:** A Web save with a key for Responses may trigger an automatic upstream probe even with `native_compaction: false`. Obtain upstream consent **before** the user enters the token privately and saves. Without upstream consent, leave the key and live verification pending. Even a keyless save requires separate permission in Output 3. Do not read or transfer the token yourself. Give other users separate access.

### Preserve native-tool negotiation

Relay `tools`, `tool_choice`, `parallel_tool_calls`, IDs, arguments, results and errors unchanged. Auto may send `timem_capability_probe` with required/auto choice, parallel false then true. Anthropic uses `tool_choice.type: any` and inverted `disable_parallel_tool_use`. Never fake results. Known-native Responses normally skips this probe. Skips, timeouts, auth errors or plain text are inconclusive. Parallel rejection alone does not rule out native tools. Check actual wire; unexpected Inline fails native acceptance. Compaction is separate.

### Proxy acceptance checks

For normal setup prioritize authorized chat, stream completion and a harmless tool round trip. Report passed, failed, unsupported or pending. Use isolated fixtures for faults, limits and concurrency, not the user's account. Fixtures do not prove live readiness. Defer Timem-specific checks until authorized enrollment; never save just to test.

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
| Mixed Agents (engineering only) | On loopback verify short calls and tool follow-ups during long streams, cancellation releases capacity and attempts stay bounded. Never infer account capacity. |

## 4. Deliver first, then offer to save

### Output 1: A paste-ready 分享码

Deliver this and Output 2 in the user's language **before** asking to write. No running Timem, MEM selection, login to Timem or endpoint save is required. Use `Codex_CLI` unless the user supplied a name.

For diagnosis only, stop after findings unless asked to enroll. If the route failed or required values are unknown, report blockers and next action instead of issuing a broken code or saving. Label untested routes. Replace the example values below with the installed service's values. Keep the share object basic-only: no credentials, URL query, custom headers, `personal` or `advanced`.

```json
{"format":"timem.endpoint","version":1,"name":"Codex_CLI","basic":{"model":"example-model","api_protocol":"openai-responses","response_protocol":"json","base_url":"http://127.0.0.1:8317/v1","max_llm_input_tokens":32000,"max_llm_output_tokens":4096,"stream":true,"requirements":{"version":1},"function_calling":true,"native_compaction":false}}
```

Encode the UTF-8 JSON as standard padded Base64, no prefix. Decode locally and compare to the public values. Give the actual code in a single-line code block. Base64 is not encryption. For manual import: 设置 → 模型接入点 → 导入分享. Import creates an entry; do not both import and save. Follow the private key rule above. Loopback addresses work only on the proxy host.

### Output 2: A readable configuration table

For a reused proxy, never change it just to fill missing values. Use **Setting | Effective value | Verification**. Include proposed endpoint name, original client base URL, bind/port, protocol, model scope and selected ID, budgets, streaming/native tools, observed concurrency, per-hop idle/total timeouts, retries/cooldown/heartbeat/bootstrap retries, persistence and **token file path only**. Mark defaults, measured values and unknowns. Stop temporary jobs, remove test files, leave the requested service available, and give stop/rollback instructions.

Any later save must match the share code (QR if used): URL, protocol, model, tools. List private CA/auth steps separately. Report cache policy and evidence. Optional only: with consent per call, compare two synthetic suffixes once on a verified common prefix, tools and account. No padding or retries for hits. Compare cached/input tokens upstream → proxy → Timem. Positive counts show hits, not their cause; missing is unknown even if shown as zero. For zero check length, prefix, route, expiry.

### Output 3: Optional write to one confirmed MEM

1. Show the **absolute target on the Timem Host**. MEM stores settings shared by Agents in that space. Use the intended running Host's Memory display (`server.mem.space_dir`) or Timem `self_tool` type `path` → `space_dir`. If `memory_dir` differs, show it separately as the configuration storage directory. Never infer the space from the guide path, project or install directory. Without a running Host, propose the confirmed `--space`/`TIMEM_SPACE` directory itself, otherwise the Host user's expanded `~/.timem/mem`. If uncertain, ask which absolute path; never guess or append `mem` to a custom path.
2. Ask in the user's language **after both outputs**, substituting actual values: “是否将接入点「Codex_CLI」添加到 Timem 的 MEM「<绝对路径>」？这是该空间共享的配置。可确认写入、不写入、换 MEM 或改名。重名时会加当天日期。” Wait. Decline or silence means **no write**. Changing name or path is not consent. Never switch a busy Host's MEM.
3. Verify the chosen Host and list **all** names there (follow pagination). Use the trimmed user name or `Codex_CLI`. On an exact collision append the Host's local date `_YYYYMMDD`, e.g. `Codex_CLI_20261231`; for further collisions try `_2`, `_3`, … on that dated base, first free. Confirm the final path and name again if either changed; refresh the share code and table if renamed. Recheck immediately before saving. On conflict or space change stop and reconfirm; never edit or reuse a namesake. If already imported by the user, do not duplicate it.
4. **Create only** on the authorized Host. Inside Timem follow [endpoint authoring](timem://skills/timem-aboutme/guides/endpoint-authoring.md): validate `name` plus flattened `basic` without an existing ID, then save with product confirmation. External Codex: use Timem Web → 设置 → 模型接入点 → 新增接入点. If the form requires daily reasoning, select only a verified level and include it in `basic.reasoning_effort` and the table. Unset is not Off. If no equivalent exists, defer and offer manual import. For changed fields or method, reissue both outputs and reconfirm first. Manual import has different numeric suffixes. For another MEM use its own Host. Starting a Host may initialize files and probe keyed endpoints: require explicit startup and network approval before using the installed executable with `--no-open --space "<absolute MEM>"`. Never edit `model_endpoints.json`, restart a busy Host, change bindings or bypass confirmation. If unavailable, leave unsaved and offer manual import.
5. Read back the actual MEM, name, public fields and key status. Check uncertain outcomes before retrying. Report saved, skipped or pending and any unverified checks. Never expose tokens.
