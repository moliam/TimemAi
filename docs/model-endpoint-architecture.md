# 模型接入点与请求分层

## 契约

Core 是唯一语义权威。链路：接入点配置 → 能力与配置校验 → 本次需求解析 → payload 映射 → 最终请求校验 → HTTP。

- `model_catalog`：模型事实、默认建议、协议约束、描述文件加载；不生成 payload。
- `model_requirements`：供应商/模型/协议身份、用户声明、来源及有效需求；不出现供应商 wire 字段。
- `reasoning`：H0 日常强度与 H1 自适应策略；不根据 URL、模型名称猜能力。
- `model_payload`：显式注册的 OpenAI Chat/Responses、智谱 Chat 映射；现有其他协议仅保留兼容路径。
- `model_api`：消息、工具、图像及请求组装；`model_transport` 在 HTTP 前执行 Core 校验。
- Host 持久化并转交配置；Web 编辑草稿、显示 Core 投影，不决定执行策略。
- 开发入口：[Host 接入点绑定与投影](../applications/timem/src/server.rs)、[Core 请求构造与响应解析](../core/agent/src/model_api.rs)、[Core 工具协商](../core/agent/src/negotiation.rs)。单个网关先用接入点配置；扩展公共目录才走 [Provider–Model 描述协议](provider-model-descriptor.md)。

## 模板与身份

模板是建议来源，不是不可编辑的绑定。使用模板/无为同一入口。用户显式字段优先；移除模板保留值；不因 URL 或同名模型自动绑定供应商。供应商、模型、API 协议决定能力匹配；普通 API 与 Coding Plan 不混同，首批仅普通 API。显式修改与已知模型约束冲突必须显示错误，不静默改值。

协议入口由 `profiles[].default_base_url` 可选覆盖 `connection.default_base_url`，Core 投影解析后的地址。Web 切换协议时仅更新模板来源的 Base URL；手动地址（即使等于模板）不覆盖，移除模板停止联动。恢复入口及其说明仅在当前值与当前模板/协议组合的默认地址不同时显示，与字段来源无关；无已知默认地址时不显示。恢复模板地址使用当前协议并重新标记为模板来源；保存/重新编辑保留来源，旧配置按用户来源处理。模板选择器采用标签与下拉框并排的紧凑布局，窄屏不得横向溢出。

### 日常档位的来源

| 入口 | 显示与写入范围 |
|---|---|
| 系统接入点、可选接入点列表 | 接入点的共享日常值；未填时只展示该策略版本实际会采用的目录默认。未指定不等于 `none`（关闭），也不取候选首项。 |
| Agent 的有序列表 | 每行独立解析该 Agent 在该接入点上的固定值或跟随来源。失效偏好可清除，不作为有效档位。 |
| 顶栏「模型与上下文」 | 编辑活动接入点在同一张偏好表中的值；本轮实发档位另行显示，不复制给其他行。 |

每次装配主备配置，都按 **可用的 Agent × 接入点固定值 → 可用的历史 Agent 级偏好 → 共享日常值 → 当前策略适用的目录默认** 解析。`requirements.version=0` 未配置时不注入目录日常值。可选范围取接入点、模型和协议能力交集，协议固定值不能由宽泛集合放宽。旧值不兼容时保留但跳过，显式清除后不再恢复。单独固定与当前默认相同的档位，仍是固定而非跟随。

输入上限独立解析。目录模型同时受最小输入、最大输入和总窗口扣除输出预留的约束；不合规的历史上限不生效。未改动不写入，清空回到共享值。已绑定时以 Host 的活动接入点配置为准，不能由 Worker 的旧生命周期快照覆盖。

允许推理集合与日常强度分离。集合顺序来自模型声明；用户只选择子集，不通过排列改变强弱。未知集合不推测排序。H0 每次实际采用；H1 在压缩与周期复核时，从非 none 且不低于 H0 的集合取第二高，只有一项取该项；不降级。默认随日常推理开启，显式关闭保留。只有实际升级时投影 old/new，不展示思维内容。

模型侧可通过内置工具 `reason_effort`（`op: boost|decrease`，可选 `reason`）在已声明的有序集合内一步步调整：每次请求的有效档位 = 日常档位 + 偏移（在非 none/disabled 的集合内 clamp）。偏移只属于当前 Turn，不写入 Agent 或接入点配置；每 Turn 最多调用 4 次。切换端点、修改日常档位或关闭自动调整时清除偏移，不补充次数。H1 与偏移叠加时取两者较高者，阈值压缩永不因 decrease 降级。可用档位就是用户为该接入点开启的 `allowed_reasoning` 子集（目录模型再与模型 efforts 取交），不假定存在名为 low 的最低档：decrease 在子集内往低走一步，到子集最低档即回 `cannot decrease, already at low limit`；boost 同理到子集最高档回 `cannot boost, already at high limit`。工具只返回 `applied` 或上述两种触界文案，不向模型暴露档位名或集合大小。

暴露条件还要求用户在"模型与上下文 → 推理"旁勾选 **允许自动调整**（会话级、按接入点持久化，默认开；存储只记录显式关闭的接入点）：未勾选时工具不进入 tool schema，模型即便猜到名字发出调整也返回 `reasoning_adjust_unavailable`；勾选时 Core 才在每 turn 开始投影可用性。一级面板和接入点列表的手选均持久化为该 Agent 在该接入点的默认档位，不修改共享接入点。一级面板额外显示 `ActiveTurnProjection.reasoning` 中与当前端点、手选版本匹配的实际请求档位；手选即使选回原默认也递增版本，旧请求不得遮盖新选择。下一请求重新解析，已发请求不变。正常结束、取消、失败均回到最新手选，无需写回旧值。档位变化（升或降）通过与 H1 相同的 `reasoning_upgrade` 事件投影，按同一 Turn 内上一次请求的实际档位比较，仅在变化时发出；模型侧 trailer 仍只在高于 H0 时注入。

协议下拉框按当前供应商/模型的 Core 能力投影筛选，不能把通用协议列表当作所有模型的能力。仅无能力声明的自定义服务保留通用列表；已有不兼容的显式协议保留为禁用项并标注不支持，阻止保存，不静默替换。OpenAI 供应商不提供 Anthropic Messages；网关协议转换不能推定为官方模型能力。

一级面板的档位和变色是两个事实。仅当同一接入点、同一手选版本的本次请求携带 `reasoning.model_adjusted=true`，且面板确实展示该档位时，才标出模型临时调档。Core 固定本次关键调度策略，与零偏移时比较；仅 H1 升档、偏移被 H1 覆盖、限流切换、旧版未携带标志都不亮色。已不受支持的历史选择仍是偏好，不是实发档位。

## Function calling 与能力探测

普通协议接入点公开 Function calling 开关；自定义接入点默认开启。目录中 `supported`/`conditional` 模板默认开启，`unsupported` 默认关闭，`unknown` 默认开启并进入探测。用户关闭后固定 Inline 且不探测；用户开启且模板的 catalog ID、供应商、模型、协议与解析后 Base URL 均精确匹配已知 `supported`/`conditional` 声明时直接 Native。自定义、任一身份字段偏离、目录为 `unknown`，或用户覆盖 `unsupported` 声明时均由 Core 探测。OpenAI Responses 不显示开关并强制开启，直接 Native。

Core 以 Host 稳定 endpoint ID、API 协议、去除凭据/查询/片段并规范化后的网关地址、模型和相关推理选项组成严格、无密钥身份。持久结果仅能被完全相同身份复用；Host 只负责按当前绑定注入和原子保存 Core 记录，不解释探测响应。Auto 在能力未知时用 `timem_capability_probe` 先发送单工具探测（`parallel_tool_calls:false`），成功后按配置尝试并行（`true`）；探测请求要求 `tool_choice:required`，但仍受线路 [required 支持约束](provider-model-descriptor.md#6-绑定与工具语义)。明确拒绝原生工具才记录负结果、切换 Inline；网络、取消、认证、限流、5xx、普通 4xx 或只返回文本等结果不确定，继续 Native 且不持久化该次结果。已知 Native 不发主动探测。

正式请求不因原生工具错误切换 Inline。若 Native + 并行 Auto 的供应商明确拒绝的是可选 `parallel_tool_calls` 字段，Core 只省略该字段、关闭并行并重发同一轮一次；成功后可按相同身份复用该限制。显式启用并行不做此降级。常规重试与端点切换另见下文。

持久负结果在当前 Turn 第 1 个正式轮次及之后每 10 轮（1、11、21……）前强制重探。再次明确不支持时更新负记录；不确定结果恢复 Native 并清除旧负记录。协商阶段通过 `core.model.capability_negotiation` 结构化 topic 暴露，界面不得从自然语言错误或请求时序重建策略。

## 原生上下文压缩（Responses `compaction_trigger`）

上下文压缩的触发状态机（阈值、硬超预算、手动请求）与压缩后验证（25% 目标、复核轮）对所有接入点相同；OpenAI Responses 接入点可把**执行策略**换成提供商原生 compaction。Core 用模型本会看到的窗口构造请求：去掉强制压缩 trailer、不带工具与图片、`store:false`、`stream:false`，以 `{"type":"compaction_trigger"}` 作为最后一个 input 项发往 `/responses`。只有 2xx 且 `output[]` 含非空 `encrypted_content` 的 `compaction` 项才算成功——网关返回 200 但正常作答不算支持。

失败分类：400/404/405/422、`status=incomplete`、200 但无 compaction 项为 `Unsupported`，按身份持久记忆，后续压缩不再询问该接入点；其他状态与传输错误为 `Transient`，仅本次回退。回退在同一轮完成模型驱动 `context_compress`，并通过 `core.context.compress` topic `phase=provider_fallback` + `reason` 投影，界面只显示结构化原因，不解析文本。

条目身份为 `协议|规范化网关|模型`。成功后可见历史被隐藏，上下文以一条记录（JSON 头：身份、覆盖的 delta→slice、`item_tokens`）+ 不透明条目 + 锚点与 `context_compressed` 提示落盘；记录渲染为固定 marker，条目永不作为文本进入提示词。Responses 输入仅在身份匹配时用条目替换记录块并跳过被覆盖历史及其工具交换；切到其他身份时恢复被覆盖历史并隐藏记录——切换接入点不丢历史，也不把新端点读不了的条目发给它。再次原生压缩继承前一条记录的覆盖范围；记录被整体丢弃时在同一个 shrink 内恢复其覆盖的历史。

能力只能靠探测，不得按协议名、模型名或供应商推断：OpenAI 官方网关、CLI 代理（上游 ChatGPT Codex 后端）、各类兼容网关对 `/responses/compact` 与 trigger 的支持互不相同。Host 在保存接入点（观测缺失、身份变更或曾不支持）和启动（观测缺失或身份变更）时后台探测：两条短事实 + trigger，`max_output_tokens` 512；结果按身份持久化在接入点上，经 `model_endpoints` 报告（身份不匹配的旧记录不投影）广播并刷新绑定 Session；仅 Responses 且有密钥的接入点探测，`Transient` 结果不改变观测。

接入点 `native_compaction` 默认关闭，使用 Timem 内置的模型驱动压缩。新建、套用模板或导入时，缺少该字段按 `false` 处理；已保存或分享中明确指定的 `true` / `false` 原样保留。能力探测不会替用户开启此选项。Host 把它投影为 Core `InteractionConfig.native_compaction.enabled`（CLI/环境变量 `TIMEM_NATIVE_COMPACTION` 显式开启，默认关闭）。WebUI 只在观测为 `supported` 时显示「原生压缩」开关；取消勾选即沿用模型驱动压缩。

## 用量与缓存透传

Responses 流读取终态 `response.usage` 的 `input_tokens`、`input_tokens_details.cached_tokens`；Chat 流在支持的线路发送 `stream_options.include_usage:true`，从 usage chunk 读取 `prompt_tokens`、`prompt_tokens_details.cached_tokens`。不为不接受该参数的线路强加参数（如智谱适配器）。Core 归一为 `UsageStats.prompt_tokens` / `cached_tokens`；上游未报告缓存数时内部计数为 0，不是实际缓存未命中的证据。网关应透传上游报告的字段，不补造用量或缓存命中，也不要把缓存数再加到总输入。

回归入口：[协议解析用例](../core/agent/tests/unit/model_api_tests.rs)、[Turn 用量投影用例](../core/agent/tests/unit/session_runtime_tests.rs)。本地用模拟上游非零值对照上游、代理输出和 Timem 统计，只验证透传与解析，不验证真实供应商缓存、计费或配额。

## 配置扩展

新模型只需新增版本化 JSON 描述，引用已实现适配器；不修改 Rust/TS 或编译。目录通过 `TIMEM_MODEL_CATALOG_DIR` 显式指定，在启动时读取；当前运行实例不热替换。限制文件大小、文件数与模型数，重复 ID、未知版本、未实现适配器或无效约束拒绝加载，不能声称支持。新增不在下述声明能力内的线协议行为必须实现并测试，不能执行脚本、命令或任意 JSON path 程序。

### 不增加厂商的接入点映射

未绑定目录模板和厂商的自定义 Chat Completions 接入点可使用 `requirements.version=1` 与 `requirements.wire`。`reasoning_by_effort` 用逻辑档位映射到完整字面 JSON 行（必须与 `allowed_reasoning` 完全一致）；空行不发送任何映射字段，`none` 为关闭档。每轮只选择一行，保留 Core 的日常/关键轮档位策略，且在出网边界再次检查该行。支持 `thinking`、`reasoning_effort`、`chat_template_kwargs` 等和有界自定义字段，不能覆盖消息、模型、工具等受管字段或与静态 `request_fields` 重名。`auth` 选择 bearer、api_key 或 x_api_key，实际密钥由接入点单独存储；`omit_stream_options`、`required_tool_choice` 和 `replay_reasoning_content` 分别控制对应的 Chat 行为。续轮回放只在同一端点、地址、模型和映射身份生效。

Web 高级设置可编辑映射 JSON；[内置 timem-aboutme](session-skills.md#内置-timem-aboutme) 的接入点指引也能根据部署文档生成并修改。Host 校验并复用接入点保存、`model_endpoints_updated` 广播与绑定刷新，毋须重启或热改全局目录。timem-aboutme 保存不触发原生压缩的保存时探测，不声称远端已验证。

## 可用性与顺序回切

有序链表达用户优先级。运行期限流只把当前选择降级到链中的下一个可用项，不删除链项，因此高优恢复后仍可回切。每次可用性探测结果都在落地后立即重选受影响 Session：高优恢复即切回，不等待同一批中更慢的探测；传输类探测错误不改变原有可用性判断。自动扫描对持续限流超过阈值的接入点复探，恢复后同样按链回切；探测返回传输类错误时保持原判断，并按同一有界节奏复探，不在每次扫描时重试。刷新失败不得静默丢弃，需保留已脱敏诊断。

每次发布整批路由时，Host 给主、备分配同一 `model_route_revision`，与手选版本独立，解绑再绑定也不得复用。只接纳当前批次主 Worker 发出的链内 `switched`。切换时 `runtime_profile` 与 `self get` 从同一份已发布配置的只读视图取当前模型、推理和输入窗口；共享定义只用于单列共享默认值，不覆盖当前视图。轮中追加图片也使用当前已发布路由的目录能力，不沿用首选模型。自动切换不改磁盘首选顺序。若同机邮件唤醒空闲 Agent 时所有绑定均已消失，立即向发送方报告 `model_endpoint_not_found`，不自动改绑、不保留待重放的信封。可用备用和临时交接失败仍按原路径处理。

## 错误分类与规范错误头

模型请求失败按「HTTP 状态 + 供应商官方业务码」分类，不读供应商消息文本推断类别。分类器在
`core/agent/src/model_error.rs`，Web 以 `interfaces/web/src/model_error.ts` 镜像同一张表。

规范错误头是 Core 产出的唯一格式：

- `model_http_<status>[<class>]`：只有状态可供分类；
- `model_http_<status>[<class>,<provider>/<code>]`：响应体带已声明供应商的业务码；
- 尾部 `: <reason>` 保留已脱敏原文，仅用于人读，不参与判定。

`class` 取 authentication / permission / billing / subscription / quota / rate_limited /
overloaded / timeout / server_error / transport / invalid_request / model_not_found /
input_too_large / content_policy / unknown。类语义固化在 `ModelErrorClass`：`retryable` =
{rate_limited, quota, overloaded, timeout, server_error, transport}；`endpoint_unavailable` =
{authentication, billing, subscription}，permission 属于密钥/模型权限配置错误，不触发换端点；
`quota_window` = {rate_limited, quota}，换端点前先累积 strikes；`terminal` = {authentication,
permission, billing, subscription, invalid_request, model_not_found, input_too_large,
content_policy}，不重试也不换端点。

错误码表跟着接入点的**模型厂商选择**切换，而不是跟着 URL 或同名模型：解析顺序为
「厂商业务码 → 厂商状态覆盖 → 公共状态表」。厂商身份取接入点显式
`requirements.provider`；选「通用 / 未声明」（或 requirements version ≥ 1 且未选厂商）时
没有任何厂商表，只走公共状态表；只有旧版接入点（requirements version 0）才按 `catalog_id`
反查内置目录。绝不按 URL 或模型名猜测厂商。

厂商表的语义各自按厂商发布的错误参考定义：智谱按业务码表（1000-1321，含 1113 欠费、
1220 权限、1261 输入超限、1301 内容策略、1302/1313 限流、1305 过载、1308/1310/1316-1321 额度、
1309/1311/1314 套餐）；OpenAI 按符号码表（`invalid_api_key`、`insufficient_quota` 归 quota
而非 billing、`rate_limit_exceeded`、`context_length_exceeded` 等）；Kimi / Kimi Code 把 403
归为套餐失败（其错误参考里模型调用的 403 全部是「当前订阅不包含该模型 / 当前套餐仅支持到
256K / 无法确认会员权益」），因此可以换端点重试；Kimi 429 保持限流（同一码还覆盖纯流量与
引擎过载）；DeepSeek 只发布状态，直接使用公共状态表（400/422 请求非法、401 认证、402 欠费、
403 权限、404 模型不存在、408/425/504 超时、413 输入超限、429 限流、409/500/502 服务错误、
503 过载）。未声明厂商或未收录码只按状态分类，业务码仍保留在头里供诊断。Responses 流失败
沿用 `model_responses_stream_failed: class=<class> event_type=... code=... message=...`，
并从中还原同一套分类。

消费点：Core 的 `retry_policy` 读取分类决定重试、换端点与限流窗口；Web 的
`model_service_ui`/`view_model` 按分类给出「欠费 / 套餐 / 额度 / 权限 / 内容策略 / 模型不存在 /
请求被拒 / 上下文超限」等文案，旧的无分类错误串按状态归类，仍兼容只发消息的供应商。

## 限流重试期间修改 Agent 接入点顺序

单独保存共享接入点不会把它绑定到任何 Agent。用户显式应用 Agent 接入点顺序后，Host 先保留
Worker 投递，再替换 Agent 元数据；成功后才发布完整顺序与配置。若替换前失败，Worker 不会看到
候选配置；若替换已可见但目录同步失败，Host 保持路由与当前磁盘一致，并提示检查存储、重启前重新应用。

普通限流自动重试仍只在实际模型请求被判定为限流后，利用既有退避取消检查点查阅最新已提交路由，
不中断正在成功响应的请求。不变的序列和无可用新增接入点的更新不会缩短退避；出现可用的新路由时，按用户
顺序避开本轮已耗尽及提交时处于冷却期的项，在同一 Turn、同一模型轮重新组装请求，不重复已执行的
工具。Stop 仍走普通取消路径，无需重启 Agent。

只更新配置、不改首选时，已发请求不变。正常重试到期或切入备用时核对已提交的配置和路由版本；需要时重新组装本轮请求，不重置原尝试次数、退避、连续失败或取消状态。编辑偏好不是切换操作：例如 A 限流后正在使用 B，修改 A 的档位不能把活动端切回 A，也不能把 B 写成持久首选。

用户显式改选 Agent 的首选（单点应用，或链改序后第一项变化）时，Host 为该次选择生成只随首个
路由配置下发的一次性“优先尝试”意图，不写回持久偏好，也不下发给备用项。自动探测、共享定义
编辑、后台刷新和仅调整备用顺序既不产生也不更新这个意图；同一首选的多次刷新及未消费前的连续
改选只保留最后一次。下一次正式模型请求优先尝试已提交的首选，即使它处于冷却或本轮已记为耗尽；
不会为切换取消正在正常输出的请求、另发探测或重放已执行的工具。请求发出前若又有新提交（含
同首选配置更新、改选其他首选或解绑/删除该接入点），采用最新已提交路由，未发出的旧选择不算失败。
实际派发才消费该意图；Stop、取消的装配、能力探测和自动刷新都不消费它。Core 仅在真实限流时
自动过滤本轮耗尽及提交时处于冷却期的项；503 等临时系统错误保留完整备用链，达到原阈值才回退，
不因重新发布同一首选或仅改备用顺序而缩短退避。后台探测或目录同步须携带提交时的路由代次，
若已有更新的提交则放弃旧刷新，不能把已改选的首选顺序写回。

## 传输挂起：`llm_error` 与 `model_watchdog`

模型传输在 `core/agent/src/model_transport.rs` 用 current-thread tokio runtime 单次 `block_on`，
每个阶段（`response_headers` / `response_body`）都包了 inactivity 超时（`effective_model_timeout_secs`，
基线 + 每 20K 输入 token 10s，上限 300s）。该超时依赖 runtime 被 poll；若传输线程在 `block_on`
内被某段同步代码占住、不再回到 poll 点，超时永远不会触发，请求永不终态化，Stop 也无法中断
（`should_cancel` 同样依赖 poll）。

审计口径（`api_audit.jsonl.segments`，按 `audit_request_id` 配对；事件**不带** session/turn 字段，
多 Agent 共用一个审计文件时禁止按时间邻近归因）：

| 事件 | 写入时机 | 关键字段 |
|---|---|---|
| `llm_request` | 请求体就绪、`block_on` 之前 | `timeout_secs` `estimated_input_tokens` `endpoint` `model` |
| `llm_response` | 收到完整 HTTP 响应（含 4xx/5xx） | `status` `error_kind` `transport.elapsed_ms` `transport.ttfb_ms` |
| `llm_error` | 传输失败、无 HTTP 响应（超时/网络/TLS/取消） | `error_kind`（timeout/transport/…）`error`（仅分类前缀，不含 URL）`elapsed_ms` `timeout_secs`；`audit_request_id` 是**最后一次实际派发**的请求（图片撤销重准备会换 id，错误配新请求而非被废弃的那条） |
| `model_retry` | 重试循环决定重试 | `attempt` `max_attempts` `delay_ms` `error` |
| `model_watchdog` | 看门狗判定传输线程 wedge（整个 inactivity 预算 + 10s grace 内无任何进展，且 `execute` 仍未返回）；记录由 **execute 所在线程**在下一 poll 点或返回前写入（见下「落点与所有权」） | `stage` `transport_tid` `thread_states[]`（≤64 行，传输线程行必留）`thread_states_truncated` `elapsed_ms` `timeout_secs` `inactivity_budget_ms` `audit_request_id`（最后一次派发）`time_ms`（owner 写入时刻） |
| `model_watchdog_spawn_failed` | 诊断线程创建失败；请求照常运行，仅无看门狗 | `audit_request_id` `error` |

**inactivity，不是总耗时**：每次 chunk 到达、`should_cancel`/`on_content` 回调被调用都刷新
`last_progress`；看门狗从最后一次进展起算预算。持续有数据的长流无论跑多久都不会被判 wedge，更不会毒化客户端。

### 看门狗触发后的落点与所有权（选型 A+B：看门狗线程不写审计）

看门狗在 `execute` 内派生的独立线程上运行，它可能比 `execute` 活得更久（execute 的线程可能
已返回、同一客户端的下一次请求已开始、worker 已退出、同路径 MEM 已换代），所以**它不持有任何
路径身份，不碰审计文件，也不共享任何跨请求状态**。

**每次 execute 一个观察对象 + 一个原子仲裁点**：stage / tid / last_progress / 报告都属于本次调用；
`verdict`（`Open → Completed | Fired`）由 owner 返回时的 `swap(Completed)` 与看门狗到期的
`compare_exchange(Open→Fired)` 竞争，**只有一个能赢**。看门狗先把报告存入再 CAS；CAS 失败
（请求已完成）则**完全静默**：不 stderr、不 sink、不毒化、不写审计——迟到的观察者既不能让
同一客户端的下一次请求失败，也不能把它标成 `stage=watchdog`，更不能把旧 id 的记录写进它的审计。
客户端毒化是独立 latch，只由赢了自己那次仲裁的看门狗置位。赢的一方（看门狗）做：发布类型化报告
`ModelWatchdogReport`、两行自包含 stderr、尽力投递会话事件。审计记录由 **owner 自己**写：

| 落点 | 谁写 | 何时 | 纪律 |
|---|---|---|---|
| 审计 `model_watchdog` | **execute 所在线程**（owner） | `execute` 下一个 poll 点（`should_cancel` 看到 `fired` 即停止轮询）或 `block_on` 返回后、`done_tx` drop 之前 | 与它自己的 `llm_request`/`llm_error` 同路径身份，同一把 MemGuard；本条写完后调用以 `model_timeout: stage=watchdog` 终态化，`llm_error` 与之配对。**线程永不返回（真卡死）⇒ 审计无此记录**，排障步骤 1 的「有 request 无 response/error 且 retry=0」仍是挂起判据 |
| debug runtime.log | Host（`runtime_log.record("model_watchdog", …)`） | 经 thread-local sink → `CoreSessionWorkerEvent::ModelWatchdog` → Host `handle_scoped_worker_event` | **尽力送达**：通道无界、发送不阻塞；接收端是 worker 的 receiver，随 `CoreSessionWorker` 移除而 drop。可能丢失的交错：看门狗检查后、发送前被挂起 → worker 退出 → Host drain 到 `WorkerStopped` → **直接移除** receiver。直接移除只有 `shutdown_worker` 的 4 个调用点：`ClientCommand::SessionDelete`（删 Agent，含组内 peer）、`discard_persisted_session` 与 `discard_unpersisted_session`（创建回滚）、`revive_session_primary_worker`（复活/替换 primary worker）。`remove_stopped` 要等 Host 先 drain 到 `WorkerStopped`，而看门狗只在 `execute` 未返回时触发，`WorkerStopped` 尚未入队，所以普通 stop 不会先于已入队的事件移除 receiver。**丢失不算产品日志通过**，质安单列 |
| stderr | 看门狗线程 | 触发后立即 | 两行自包含（第二行完整事件 JSON），给外部进程管理器/终端。**stderr ≠ 产品 runtime.log**：`RuntimeLog` 只由 debug Host 创建且是显式 `record`，不是 stderr 重定向 |

为什么不选「看门狗线程写审计 + 锁/目录身份校验」：`done_rx` 连接检查只约束检查瞬间，检查后挂起
再恢复仍可能落到新 MEM；inode 校验跨平台不一致、也不覆盖原地替换。把写审计收回 owner 线程后，
问题从「证明两个线程的时序」变成「只有持有路径身份的线程写」，无需第二套生命周期。

排障步骤：

1. 找「发出后永不返回」的请求：`llm_request` 有、同 `audit_request_id` 无 `llm_response`/`llm_error`。
   此时 `model_retry` 必为 0（线程没从传输返回，到不了重试循环）——这是「挂起」而非「超时」的判据。
2. 看 `model_watchdog`（或 debug runtime.log 的 `model_watchdog` 记录）：`stage` 指出线程最后进入的
   同步段（`client_for` / `request_body` / `block_on:response_headers` / `block_on:response_body` /
   `should_cancel` / `on_content`）；`thread_states[]` 里 `is_transport_thread=true` 的那行是传输线程的
   内核等待状态（`wchan` 如 `epoll_wait`/`futex_wait_queue`/`hrtimer_nanosleep`，`syscall` 编号，
   `running` 表示在用户态）。两者合起来区分「parked 但没被唤醒」和「卡在同步段」。
   `thread_states_truncated=true` 表示行数被截到 64，但传输线程行一定保留。
3. 看门狗赢了自己那次调用的仲裁后，该调用以 `model_timeout: stage=watchdog` 终态化（owner 写完
   记录后返回），客户端被毒化：同进程内该线程的**下一次**模型请求直接返回
   `model_timeout: stage=transport_poisoned`（`llm_error.error_kind=timeout`），走正常重试/终态路径。
   已卡死的那一轮无法从外部中断（current-thread runtime 只能由持有者关闭；同步段占住的线程
   不会回到 poll 点），由 Host 侧 Stop 强制终结。
4. 用户取消的 turn 保留已累计的 `stats`/`latest_usage`（`turn_final.stats.llm_calls` 反映取消前
   已完成的模型调用次数），不再归零。

诊断文案约定：看门狗触发 = 传输线程曾不 park；报告问题时附 `model_watchdog` 事件的
`stage` + `thread_states`，不需要源码或重新编译。

## 兼容与验证

旧配置缺失新字段仍可读取；未知旧模板 ID 降级自定义；加载不改写历史。兼容协议路径与新需求路径显式区分。测试覆盖纯策略、描述加载、payload 映射/篡改拒绝、旧配置恢复、真实本地 HTTP 工具往返、Web 编辑与隔离宿主浏览器。不使用付费远端 API，不重启开发实例。

本文为实施契约；完成情况以测试记录为准。
