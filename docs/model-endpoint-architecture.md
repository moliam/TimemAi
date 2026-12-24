# 模型接入点与请求分层

## 契约

Core 是唯一语义权威。链路：接入点配置 → 能力与配置校验 → 本次需求解析 → payload 映射 → 最终请求校验 → HTTP。

- `model_catalog`：模型事实、默认建议、协议约束、描述文件加载；不生成 payload。
- `model_requirements`：供应商/模型/协议身份、用户声明、来源及有效需求；不出现供应商 wire 字段。
- `reasoning`：H0 日常强度与 H1 自适应策略；不根据 URL、模型名称猜能力。
- `model_payload`：显式注册的 OpenAI Chat/Responses、智谱 Chat 映射；现有其他协议仅保留兼容路径。
- `model_api`：消息、工具、图像及请求组装；`model_transport` 在 HTTP 前执行 Core 校验。
- Host 持久化并转交配置；Web 编辑草稿、显示 Core 投影，不决定执行策略。

## 模板与身份

模板是建议来源，不是不可编辑的绑定。使用模板/无为同一入口。用户显式字段优先；移除模板保留值；不因 URL 或同名模型自动绑定供应商。供应商、模型、API 协议决定能力匹配；普通 API 与 Coding Plan 不混同，首批仅普通 API。显式修改与已知模型约束冲突必须显示错误，不静默改值。

协议入口由 `profiles[].default_base_url` 可选覆盖 `connection.default_base_url`，Core 投影解析后的地址。Web 切换协议时仅更新模板来源的 Base URL；手动地址（即使等于模板）不覆盖，移除模板停止联动。恢复入口及其说明仅在当前值与当前模板/协议组合的默认地址不同时显示，与字段来源无关；无已知默认地址时不显示。恢复模板地址使用当前协议并重新标记为模板来源；保存/重新编辑保留来源，旧配置按用户来源处理。模板选择器采用标签与下拉框并排的紧凑布局，窄屏不得横向溢出。

允许推理集合与日常强度分离。集合顺序来自模型声明；用户只选择子集，不通过排列改变强弱。未知集合不推测排序。H0 每次实际采用；H1 在压缩与周期复核时，从非 none 且不低于 H0 的集合取第二高，只有一项取该项；不降级。默认随日常推理开启，显式关闭保留。只有实际升级时投影 old/new，不展示思维内容。

模型侧可通过内置工具 `reason_effort`（`op: boost|decrease`，可选 `reason`）在已声明的有序集合内一步步调整：每次请求的有效档位 = 日常档位 + 偏移（在非 none/disabled 的集合内 clamp）。偏移只属于当前 Turn，不写入 Agent 或接入点配置；每 Turn 最多调用 4 次。切换端点、修改日常档位或关闭自动调整时清除偏移，不补充次数。H1 与偏移叠加时取两者较高者，阈值压缩永不因 decrease 降级。可用档位就是用户为该接入点开启的 `allowed_reasoning` 子集（目录模型再与模型 efforts 取交），不假定存在名为 low 的最低档：decrease 在子集内往低走一步，到子集最低档即回 `cannot decrease, already at low limit`；boost 同理到子集最高档回 `cannot boost, already at high limit`。工具只返回 `applied` 或上述两种触界文案，不向模型暴露档位名或集合大小。

暴露条件还要求用户在"模型与上下文 → 推理"旁勾选 **允许自动调整**（会话级、按接入点持久化，默认开；存储只记录显式关闭的接入点）：未勾选时工具不进入 tool schema，模型即便猜到名字发出调整也返回 `reasoning_adjust_unavailable`；勾选时 Core 才在每 turn 开始投影可用性。一级面板和接入点列表的手选均持久化为该 Agent 在该接入点的默认档位，不修改共享接入点。一级面板额外显示 `ActiveTurnProjection.reasoning` 中与当前端点、手选版本匹配的实际请求档位；手选即使选回原默认也递增版本，旧请求不得遮盖新选择。下一请求重新解析，已发请求不变。正常结束、取消、失败均回到最新手选，无需写回旧值。档位变化（升或降）通过与 H1 相同的 `reasoning_upgrade` 事件投影，按同一 Turn 内上一次请求的实际档位比较，仅在变化时发出；模型侧 trailer 仍只在高于 H0 时注入。

协议下拉框按当前供应商/模型的 Core 能力投影筛选，不能把通用协议列表当作所有模型的能力。仅无能力声明的自定义服务保留通用列表；已有不兼容的显式协议保留为禁用项并标注不支持，阻止保存，不静默替换。OpenAI 供应商不提供 Anthropic Messages；网关协议转换不能推定为官方模型能力。

## Function calling 与能力探测

普通协议接入点公开 Function calling 开关；自定义接入点默认开启。目录中 `supported`/`conditional` 模板默认开启，`unsupported` 默认关闭，`unknown` 默认开启并进入探测。用户关闭后固定 Inline 且不探测；用户开启且模板的 catalog ID、供应商、模型、协议与解析后 Base URL 均精确匹配已知 `supported`/`conditional` 声明时直接 Native。自定义、任一身份字段偏离、目录为 `unknown`，或用户覆盖 `unsupported` 声明时均由 Core 探测。OpenAI Responses 不显示开关并强制开启，直接 Native。

Core 以 Host 稳定 endpoint ID、API 协议、去除凭据/查询/片段并规范化后的网关地址、模型和相关推理选项组成严格、无密钥身份。持久结果仅能被完全相同身份复用；Host 只负责按当前绑定注入和原子保存 Core 记录，不解释探测响应。只有供应商错误明确拒绝 native/function tools 时才形成持久负结果并切换 Inline；网络、取消、认证、限流、5xx、普通 4xx、随机错误，以及未按要求返回工具调用的成功响应都不确定，继续 Native 且不持久化。正式模型请求错误直接按原错误结束，不作为能力证据，也不触发回退。

持久负结果在当前 Turn 第 1 个正式轮次及之后每 10 轮（1、11、21……）前强制重探。再次明确不支持时更新负记录；不确定结果恢复 Native 并清除旧负记录。协商阶段通过 `core.model.capability_negotiation` 结构化 topic 暴露，界面不得从自然语言错误或请求时序重建策略。

## 原生上下文压缩（Responses `compaction_trigger`）

上下文压缩的触发状态机（阈值、硬超预算、手动请求）与压缩后验证（25% 目标、复核轮）对所有接入点相同；OpenAI Responses 接入点可把**执行策略**换成提供商原生 compaction。Core 用模型本会看到的窗口构造请求：去掉强制压缩 trailer、不带工具与图片、`store:false`、`stream:false`，以 `{"type":"compaction_trigger"}` 作为最后一个 input 项发往 `/responses`。只有 2xx 且 `output[]` 含非空 `encrypted_content` 的 `compaction` 项才算成功——网关返回 200 但正常作答不算支持。

失败分类：400/404/405/422、`status=incomplete`、200 但无 compaction 项为 `Unsupported`，按身份持久记忆，后续压缩不再询问该接入点；其他状态与传输错误为 `Transient`，仅本次回退。回退在同一轮完成模型驱动 `context_compress`，并通过 `core.context.compress` topic `phase=provider_fallback` + `reason` 投影，界面只显示结构化原因，不解析文本。

条目身份为 `协议|规范化网关|模型`。成功后可见历史被隐藏，上下文以一条记录（JSON 头：身份、覆盖的 delta→slice、`item_tokens`）+ 不透明条目 + 锚点与 `context_compressed` 提示落盘；记录渲染为固定 marker，条目永不作为文本进入提示词。Responses 输入仅在身份匹配时用条目替换记录块并跳过被覆盖历史及其工具交换；切到其他身份时恢复被覆盖历史并隐藏记录——切换接入点不丢历史，也不把新端点读不了的条目发给它。再次原生压缩继承前一条记录的覆盖范围；记录被整体丢弃时在同一个 shrink 内恢复其覆盖的历史。

能力只能靠探测，不得按协议名、模型名或供应商推断：OpenAI 官方网关、CLI 代理（上游 ChatGPT Codex 后端）、各类兼容网关对 `/responses/compact` 与 trigger 的支持互不相同。Host 在保存接入点（观测缺失、身份变更或曾不支持）和启动（观测缺失或身份变更）时后台探测：两条短事实 + trigger，`max_output_tokens` 512；结果按身份持久化在接入点上，经 `model_endpoints` 报告（身份不匹配的旧记录不投影）广播并刷新绑定 Session；仅 Responses 且有密钥的接入点探测，`Transient` 结果不改变观测。

接入点 `native_compaction` 为用户偏好，默认开启；Host 把它投影为 Core `InteractionConfig.native_compaction.enabled`（CLI/环境变量 `TIMEM_NATIVE_COMPACTION` 显式开启，默认关闭）。WebUI 只在观测为 `supported` 时显示「原生压缩」开关；取消勾选即沿用模型驱动压缩。

## 配置扩展

新模型只需新增版本化 JSON 描述，引用已实现适配器；不修改 Rust/TS 或编译。目录通过 `TIMEM_MODEL_CATALOG_DIR` 显式指定，在启动时读取；当前运行实例不热替换。限制文件大小、文件数与模型数，重复 ID、未知版本、未实现适配器或无效约束拒绝加载，不能声称支持。新增不在下述声明能力内的线协议行为必须实现并测试，不能执行脚本、命令或任意 JSON path 程序。

### 不增加厂商的接入点映射

未绑定目录模板和厂商的自定义 Chat Completions 接入点可使用 `requirements.version=1` 与 `requirements.wire`。`reasoning_by_effort` 用逻辑档位映射到完整字面 JSON 行（必须与 `allowed_reasoning` 完全一致）；空行不发送任何映射字段，`none` 为关闭档。每轮只选择一行，保留 Core 的日常/关键轮档位策略，且在出网边界再次检查该行。支持 `thinking`、`reasoning_effort`、`chat_template_kwargs` 等和有界自定义字段，不能覆盖消息、模型、工具等受管字段或与静态 `request_fields` 重名。`auth` 选择 bearer、api_key 或 x_api_key，实际密钥由接入点单独存储；`omit_stream_options`、`required_tool_choice` 和 `replay_reasoning_content` 分别控制对应的 Chat 行为。续轮回放只在同一端点、地址、模型和映射身份生效。

Web 高级设置可编辑映射 JSON；[内置 timem-aboutme](session-skills.md#内置-timem-aboutme) 的接入点指引也能根据部署文档生成并修改。Host 校验并复用接入点保存、`model_endpoints_updated` 广播与绑定刷新，毋须重启或热改全局目录。timem-aboutme 保存不触发原生压缩的保存时探测，不声称远端已验证。

## 可用性与顺序回切

有序链表达用户优先级。运行期限流只把当前选择降级到链中的下一个可用项，不删除链项，因此高优恢复后仍可回切。每次可用性探测结果都在落地后立即重选受影响 Session：高优恢复即切回，不等待同一批中更慢的探测；传输类探测错误不改变原有可用性判断。自动扫描对持续限流超过阈值的接入点复探，恢复后同样按链回切；探测返回传输类错误时保持原判断，并按同一有界节奏复探，不在每次扫描时重试。刷新失败不得静默丢弃，需保留已脱敏诊断。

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

## 兼容与验证

旧配置缺失新字段仍可读取；未知旧模板 ID 降级自定义；加载不改写历史。兼容协议路径与新需求路径显式区分。测试覆盖纯策略、描述加载、payload 映射/篡改拒绝、旧配置恢复、真实本地 HTTP 工具往返、Web 编辑与隔离宿主浏览器。不使用付费远端 API，不重启开发实例。

本文为实施契约；完成情况以测试记录为准。
