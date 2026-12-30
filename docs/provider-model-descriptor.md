# Provider–Model 描述协议 v2

## 1. 范围与权威文件

机器格式：`resources/provider_model_catalog.schema.json`（JSON Schema Draft 2020-12）。
内置目录：`resources/openai_model_catalog.json`、`resources/zhipu_model_catalog.json`、`resources/kimi_model_catalog.json`、`resources/kimi_code_model_catalog.json`、`resources/deepseek_model_catalog.json`。证据快照：同目录 `.sources.json`。
模型模板是配置，不是代码：模板 JSON 放到外部目录经 `TIMEM_MODEL_CATALOG_DIR` 加载即可，不改编译。
接入一个新端点前先核对它的 wire 是否已被现有 handler 覆盖：OpenAI 兼容 Chat Completions + 顶层
`reasoning_effort` 枚举 = 通用 `openai` provider + `enum_body_field`（内置 GPT Chat 模板同款），
这正是多数"OpenAI 格式网关"的形态，**无需新增 provider 或适配器**。随附示例见
`docs/examples/catalog/`（当前为一个 DeepSeek 模型网关）；证据快照放在 `docs/examples/catalog-sources/`，
因为加载目录只能放模型 `.json`。
`activation=runtime_supported` 表示 Core 已实现本文限定的加载、约束及映射，不代表远端 API 实测。
profile 的 `binding_status` 独立记录官方 API 文档审核状态，不能因本地回归通过而改成已审核。
接入点分层与来源优先级见 [模型接入点架构](model-endpoint-architecture.md)。用户部署的单个网关优先走内置 Skill `timem-aboutme` 和 [`requirements.wire`](model-endpoint-architecture.md#不增加厂商的接入点映射)，不必新增目录或 provider。

根 schema_version=2 是格式版本；目录和条目的 revision 是数据版本。v1 到 v2 是不兼容的
维护期迁移，旧应用不能直接消费；没有修改用户已有 endpoint store。
未知行为字段、未知类型、未知处理器必须拒绝激活。元数据不会自动变成业务行为。

## 2. 结构与字段消费者

| 字段 | 含义 | 预期消费者 |
|---|---|---|
| provider_id / model_id | 精确服务商–模型身份，不做前缀猜测 | 目录选择、请求模型 ID |
| connection.default_base_url | pair 的默认入口，实例可覆盖 | URL 解析器 |
| connection.auth_handler | 已注册鉴权处理器，不含 Key | 发送前的凭据注入 |
| dimensions | 该模型允许配置的维度白名单 | 表单投影、选择校验 |
| profiles[].default_base_url | 可选的协议入口，缺省继承 connection.default_base_url；Core 投影解析后的 base_url | URL 解析器 / 模板建议 |
| profiles | 协议 route、绑定、Function calling 能力 | 请求适配器 |
| limits | 模型硬边界；null 是未知而非无限 | Core 预算与上下文组合校验 |
| constraints | 维度间及上下文条件约束 | Core 约束处理器 |
| documented_facts | 页面注明的能力事实、快照信息 | 说明展示，不直接写请求 |
| source_refs | 来源快照键 | 审查和证据校验 |

有效地址是实例覆盖值优先，否则 pair 默认值。去掉 base 的末尾斜杠后追加 route；不得丢失
自定义路径前缀。改写地址不意味着代理已验证兼容；更换目标域名需确认凭据是否继续使用。
保存配置不需要 Key、联网或额度；调用前另行检查。

## 3. 维度与选项

v2 可执行契约的类型目前严格限定 enum，ID 限定 api.protocol 与 reasoning.effort，
handler 分别为 api_protocol 与 reasoning_effort。其他维度属于后续版本扩展，不能在 v2
随意塞入 JSON。

每个维度含 id、label、type、ordered、allow_unset、options、default_policy、handler、ui、
source_refs。options 是允许值列表，id 用于持久化，label 只展示。ID、协议、选项、规则 ID
必须唯一。协议选项必须与 profiles 一一对应，profile 的 dimension_ids 必须存在。

不支持或未核实的维度不进入 dimensions，不显示灰色占位项。被条件限制的已支持维度则按
规则禁用或固定。未知不等于不支持。

api.protocol 是用户可选维度，不再只作为隐含外部状态；tool_mode 是运行上下文：
- native_function_calling：API 原生函数调用。
- text_protocol：Timem 文本/XML 工具路径。
- none：不使用工具。
上下文由 Core 提供，客户端不能通过伪造上下文绕过实际调用检查。

## 4. 默认值算法与标记

用户显式值优先于模板建议，但不能突破能力约束；冲突拒绝保存/发送，不静默覆盖。
初始化时：官方默认优先；未注明则取 fallback.candidates 中间档，偶数取靠低的一项
（索引 floor((n-1)/2)）。候选顺序来自显式列表，关闭档 none 和服务默认状态不参与排序。
候选列表必须是 options 的有序子集，不得重复。官方默认必须在 options 内。

协议没有轻重顺序，按可用 profile 和产品建议选择。推理档位的默认值不等于最高档：例如 GPT-5.5 Pro 的目录默认是 `high`，不是 `xhigh`；GPT-6 Astra、GPT-6.2 Sol 和 GPT-6.3 Astra 未声明官方默认，按候选顺序选中间档 `high`。

Host 的 `model_catalog` 投影提供 `efforts`（有序档位）、`default_effort`、`middle_default` 和各协议的 `fixed_effort`。`middle_default: true` 表示 Timem 的建议，不是官方默认；固定档位是协议约束，也不是默认值。UI 标记不进入选项 ID 或请求字段。使用中间档时说明：

> 注：官方未注明默认值，已选择中间档

实际选中的初始化值显式发送。新需求版本中，“默认”由 Core 解析为已知模型日常默认值并参与允许集合校验；未知模型保留未指定语义，不猜测能力。
编辑不重新初始化；默认值更新不得静默覆盖旧选择。固定值不冒充默认值。

若后续规则限制选项，初始化必须在最终合法候选内计算；无合法候选即报错，不回填非法默认。
官方默认受限时不可仍标为当前可用默认。此类规则尚未包含在本批 v2 操作集合中。

## 5. 约束与确定性

本版仅接纳首批所需的两个效果，不假称已实现任意规则语言：

### fixed_selection

条件成立后，合法值限定为 value；草稿仍可编辑，冲突必须显式报错；
reason 是禁用原因；send_policy=explicit 要求最终请求显式写入，不能省略。
固定值必须属于目标 options。多个有效固定值必须一致，禁止最后写入者覆盖。

GPT-6 Sol、GPT-6 Luna：api.protocol=openai-compatible 且 tool_mode=native_function_calling
时，reasoning.effort 固定 none。限制不适用于 text_protocol/none。

### disable_option

条件成立后，维度指定选项不可选，并提供 reason；当前值命中禁用项则配置不合法，
保存/调用拒绝，不能静默切协议或工具模式。
GPT-6.1 Sol 在 native_function_calling 时禁用 Chat Completions。

v2 的 when.all 是有界条件合取；叶子只能比较已注册的协议维度或 tool_mode 上下文。
禁止未知引用、空条件、矛盾固定值、禁用后无剩余选项。规则按集合解释，不依赖文件顺序。
本版固定效果仅修改推理维度，条件只读协议/上下文，不存在自动修改循环。

UI 切换协议时立即展示限制原因，不重置显式值；冲突草稿不能保存或发送。
若提交仍有与固定值冲突的显式值，Core 报错，不保存 high 却发送 none。

## 6. 绑定与工具语义

profiles.bindings 由严格注册处理器执行，目前仅允许：
- OpenAI 的 `enum_body_field`，按以下协议路径写入。
- openai-responses：reasoning.effort → /reasoning/effort。
- openai-compatible：reasoning.effort → /reasoning_effort。

路径是 JSON Pointer，必须与所选协议的准许路径匹配；不能覆盖 model/messages/input/tools
或凭据。最终请求须再次检查，用户扩展字段不得覆盖受管值。
智谱使用 `zhipu_chat_reasoning`，仅支持 Chat：同时写入 `reasoning_effort` 和 `thinking.type`、`thinking.clear_thinking=true`；不发送 `enable_thinking`／`stream_options`。工具续轮中的不透明 `reasoning_content` 仅在相同能力身份下回传，不展示为正文。
Kimi 使用 `kimi_chat_reasoning`，仅支持 Chat：顶层写入 `reasoning_effort`（low/high/max，默认 max），
不发送 `thinking`／`enable_thinking`。K3 系列多轮对话与工具调用要求把上一轮 assistant message
（含 `reasoning_content`）原样回传；该语义与智谱一致，仅在同一能力身份下回传，不展示为正文。
`stream_options`（include_usage）按官方文档允许。Kimi Code（订阅制 Coding Plan，base `https://api.kimi.com/coding/v1`，海外 `https://api.kimi.ai/coding/v1`）单独为 provider `kimi_code`：Responses 优先、Chat 复用 `kimi_chat_reasoning`，档位 low/high/max，目录不含 none 档——关闭思考会被 K3.1 Pro 拒绝或静默路由到 K2.8 Preview 无思考版，因此 fail-closed；`kimi-for-coding-highspeed` 思考程度不可调，无法用现行绑定表达，不入目录。
Kimi 开放平台 K2 系列（kimi-k2.6/kimi-k2.7-code）经 `kimi_k2_thinking` 适配器入目录：kimi-k2.6 的档位映射 `thinking` 对象（none→disabled、high→{enabled,keep:all}），kimi-k2.7-code 恒思考不发送该字段；两者仅 Chat 协议，不支持 `reasoning_effort` 与 `tool_choice:required`（profile 标记 `required_tool_choice:false`，发送层降级为 auto，压缩语义由文本 trailer 承载）。Coding Plan 网关 Responses 实测同样拒绝 `required`（400 invalid_request），五模板 Responses profile 一并标记 false；其 Chat 协议与开放平台 K3 系遵循官方参数表保持默认支持。
上述映射已接入本地请求链路；文档审核状态与远端可用性仍独立。
Provider 准入以 `model_catalog::PROVIDERS` 为唯一注册表；requirements 校验不得复制 Provider 名称白名单。CI 遍历全部注册 Provider，并把全部目录模型按 Web 默认模板结构送入 Host 校验，保证新增 Provider/模型时不会出现“模板已展示但默认配置无法保存”。模板 token 默认值还必须同时满足各字段上限与 `input + output <= context_window`；当 `max_input` 等于完整上下文窗口时，输入建议需为输出建议预留空间。

Timem 原生工具（如 run_bash）对应 Function calling；网页内置 web_search、code_interpreter
等平台工具不等于 Timem 工具。本目录不据此开放本地工具。
function_calling=conditional 必须有对应规则；unsupported 在原生工具模式下必须有禁用规则。
profile 级 `required_tool_choice`（布尔，官方目录必须显式声明，schema 与契约测试双重约束）
记录该线路是否接受 `tool_choice:"required"`：只有文档或实测证据确认可接受才置 true（如 OpenAI、
开放平台 K3 系）；缺省一律读作 false——线路事实没有“默认支持”，缺省即没有证据，绝不发放 required。
发送层据此把 Required 降级为 auto 并依赖文本 trailer 保证压缩必调工具；`validate_request`
fail-closed 拒绝标记 false 的线路仍携带 required 出网。未纳入目录的自定义接入点没有目录事实，
保持标准契约（视为接受 required），不因缺少声明被降级。
新增或修改 profile 必须同时通过 [接入点验收矩阵](../core/agent/tests/unit/endpoint_acceptance_tests.rs)：
普通聊天、流式、原生工具（auto/并行）、压缩关键请求（required + 关键推理）、工具续轮、
逐个推理档位的字段落位，每个场景都要过 `validate_request`。目录能力、Auto 协商与正式工具请求是不同层次；参见 [Native / Inline 协商](model-endpoint-architecture.md#function-calling-与能力探测)与[用量透传](model-endpoint-architecture.md#用量与缓存透传)。

## 7. 输入输出与扩展边界

context_window_tokens、max_input_tokens、max_output_tokens 当前保存在 limits，有来源；
接入点输入/输出预算为独立字段，不把硬上限当默认预算。最大输入为 null 时仅使用上下文总窗口作为上界，而非声称已知官方独立输入上限。
Core 同时要求输入≥3000、输出≥512、各自不超上限、输入加输出不超上下文窗口。

若将预算进一步纳入任意动态维度协议，必须同时扩展：
1. Schema 的数值类型、范围与初始化规则。
2. Core 的输入预算处理器/输出请求映射。
3. 上下文与输出预留组合约束。
4. UI 数值投影和边界测试。
输入预算是本地行为，不能当作所有 API 都支持的请求字段。
温度、top-p、推理预算等也遵循相同流程；没有实现的 handler 不允许激活。
restrict_options、restrict_range、require_value、forbid_value 是后续候选效果，本版不接受。

## 8. 已实现的有限投影

parse_descriptor → 验证结构/引用/处理器 → resolve_constraints → 表单投影/有效配置。
新建、编辑、保存、发送共用 Core 语义；Web 不识别模型名，不另写厂商规则。
当前投影包含模型身份、协议、推理选项/默认、限制原因和预算范围；不声称支持任意动态表单语言。
数据合法不等于当前程序有能力执行：版本/处理器兼容检查是独立激活门禁。

## 9. 校验

```sh
python3 scripts/validate_openai_model_catalog.py --self-test
```

依赖 Python 3 与 jsonschema（Draft 2020-12）。schema 自校验、关闭未知字段、语义引用与映射、
原文哈希、精确选项/默认/限制及负例一并验证。该脚本针对内置目录的全部 OpenAI 模型，不是通用 Rust runtime。
独立执行 JSON Schema 只保证结构，不保证文档证据或业务语义。
模型页不列举推理档位时，校验器把档位集合钉在显式声明的推断清单上，并禁止该模型标为已审核；
推断的依据与撤销条件见 [OpenAI 模型白名单](openai-model-catalog.md)。

## 10. 新模型配置部署

1. 依据官方资料生成 v2 JSON：供应商、精确 model_id、协议/route、推理选项与有序关系、默认值、工具约束、token 上限及证据。
2. 选择已实现的适配器。不要只改旧模型名称而照搬其能力；未知事实不能伪装成已验证。
3. 将描述文件放入独立目录，通过 `TIMEM_MODEL_CATALOG_DIR=/absolute/path/to/catalog` 启动新实例；目录仅放模型描述 `.json`，schema 和 `.sources.json` 不放入该加载目录。

## 11. 新增厂商/模板的常规动作（缺一不可）

新增 Provider、模型或 profile 是数据改动，但验收不是“能聊天”就算通过。以下动作是常规流程，
且由测试自动看护，漏做会直接失败，而不是等到线上第一次压缩返回 400：

1. **证据先于字段**：`required_tool_choice`、`function_calling`、推理档位与 `bindings` 只能来自
   官方文档或实测；没有证据就写保守值（`required_tool_choice: false`、`function_calling: unknown`），
   并把出处写进 `source_refs` 与 `.sources.json` 的 excerpt。
2. **显式表态**：每个内置 profile 必须显式写 `required_tool_choice`，由
   `model_catalog_tests::bundled_profiles_declare_required_tool_choice` 逐个核对原始 JSON。
   schema 保持该字段可选，以免 v2 描述契约因新增必填项失效；运行时对缺省一律读作“不支持”
   （`absent_required_tool_choice_reads_as_unsupported`），外部目录漏写只会变保守，不会带病出网。
3. **注册表对称**：Provider 进 `PROVIDERS` 就必须有可用 profile，目录里的 `provider_id` 也必须在
   注册表中（`catalog_providers_are_registered_and_each_ships_usable_profiles`）。
4. **跑验收矩阵**：`cargo test -p agent_core --lib endpoint_acceptance` 会遍历目录里每个可用
   profile，逐个场景构造真实请求并过 fail-closed 校验：
   普通聊天 → 流式 → 原生工具 auto → 并行原生工具 → 压缩关键请求（`required` + 关键推理）
   → 工具续轮（含 `reasoning_content` 回传策略）→ 每个推理档位的字段落位。
   失败信息会直接指出 profile、场景与不合法的 body。此矩阵离线构造并检查请求，不会访问供应商，也不证明真实线路或缓存可用。
5. **禁止单厂商豁免**：矩阵必须保持数据驱动。厂商差异只能落成目录数据或 `ReasoningAdapter`
   分支；不得在测试里按厂商名写 if。
6. **新增 wire 风格**：同时补 `model_payload::apply_reasoning` 分支、`model_catalog` 的形状校验
   （如 `catalog_deepseek_reasoning_mismatch`）与矩阵里的字段断言，三者缺一都会留下静默缺口。
   `limits` 在 schema 里允许 `null`（未知），但内置目录的加载器要求 `context_window_tokens` 与
   `max_output_tokens` 必须有值：先用实测或官方页面取证（例如向网关探测上限并记录错误正文），
   再写进 `.sources.json` 的 excerpt，不得抄底层模型的数值代替网关的真实边界。
   模板的"默认上下文长度"通过 `max_input_tokens` 表达：UI 建议值与输入上限都取
   `min(建议值, max_input_tokens)`，`context_window_tokens` 仍是硬边界。
   **不要把只需配置就能表达的接入点编译进二进制**，也不要为它新增 provider。先按 handler
   对号：已有 handler 覆盖 → 放外部 JSON 即可；只有 wire 语义确实无人实现时才加 `ReasoningAdapter`，
   并优先挂到通用 `openai` provider 下，由 JSON 的 `bindings[].handler` 选择，不以厂商名做门控。

维护这条流程的理由：`required_tool_choice` 缺省曾被读成“支持”，DeepSeek 思考模式因此在实际压缩
请求上返回 `400 Thinking mode does not support this tool_choice`——目录少写一个字段，线上就是一次
硬失败。
4. 启动时合并内置与外部描述；新增模板自动投影到接入点编辑器，无需修改 Rust/TS 或重新编译。当前实例不热加载，需在合适时机重新启动以读取新快照。

每文件≤1 MiB、最多128个外部文件、合计≤512模型；按文件名排序。拒绝非普通文件、重复 ID/供应商–模型身份、未知行为字段、未实现 handler、无效默认或约束。启动失败须修正文件，不能静默忽略。

若厂商引入新 wire 字段、鉴权机制、响应/工具协议，必须先扩展适配器并测试；JSON 不执行代码，不开放任意路径变换。`core/agent/tests/model_catalog_tests.rs` 用两个虚构未来模型证明：独立进程只加载新增 JSON，便可产生对应 OpenAI/智谱 payload。
