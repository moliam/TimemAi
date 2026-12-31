# Guide: switching an Agent's endpoint

Read this only when the user asks which endpoints the current Agent can use, to switch it to another one, or to switch **another Agent** (any relation) to another endpoint. It is the detailed procedure the main `SKILL.md` only summarises; every switch still goes through the built-in `self endpoint use` command, and only the caller's own switch or a verified same-team admin→member switch is performed directly — anything else needs the user's explicit one-time approval in the conversation, and nothing else about writes is relaxed.

## 切换当前 Agent 的接入点

用户说"把我切到 xx 接入点""当前有哪些接入点可以切"时，只改**当前 Agent** 绑定的接入点，不改任何共享接入点定义，不新建接入点；切自己不需要确认卡。无需源码、安装或寻找端口。

候选按页读取，不要试图一次列完：

```bash
"$TIMEM_CLI" self endpoint list          # 第一页
"$TIMEM_CLI" self endpoint list 20       # next_offset 为 20 时继续
```

每行含 `id`、`name`、`model`、`api_protocol`、`api_key_configured`、`revision`、`allowed_reasoning`（合法档位）和 `reasoning_shared_default`（该接入点的共享默认档）；**不含** URL、密钥或请求头。按 `id` 选，不按显示名猜。

切换（写入时 `timeout_ms: 160000`，前台、不要后台或并行）：

```bash
"$TIMEM_CLI" self endpoint use <id>                            # 保留目标已有的覆盖
"$TIMEM_CLI" self endpoint use <id> reasoning_effort high     # 切换并固定为 high
"$TIMEM_CLI" self endpoint use <id> reasoning_effort default  # 切换并清除该接入点覆盖，继承默认
"$TIMEM_CLI" self get                                          # 回读
```

- 切**自己**不需要确认卡：把要切到的接入点和推理档意图（保留 / 清除 / 设为）告诉用户后直接执行，以命令返回的结果为准据实报告；结果不明时用 `self get` 回读**自己**，不自动重试。切别的 Agent 是否需要批准只看关系：已确认的同团队管理员→成员同样直接执行，其它有效关系才要用户批准（见下节）。
- 这是**单点切换**：新的链就是 `[<id>]`，会取代当前的故障转移链（含所有备用接入点）。用户要保留备用链时，请他在面板里调整链，不要用本命令反复拼。
- 先用目标 Agent 在该接入点的合法手选档 `reasoning_override`，再用兼容的历史 Agent 全局默认 `reasoning_effort_override`，最后用共享默认 `reasoning_shared_default`（接入点保存档或适用的目录默认）。不兼容的偏好保留但不生效。没有默认时为未指定，不猜第一档。`self get` 的 `reasoning_effort` 是有效日常档，不是本轮临时调档。
- `reasoning_effort` 只接受目标 `allowed_reasoning` 中的值或 `default`；非法档位在写入前就被拒绝，不会出现批准卡。
- 成功后从**下一次模型请求**生效，已发出的请求不变；`self get` 的 `endpoint_id` / `model` / `reasoning_effort` 即为读回。重启 Host 后仍保持。
- 失败（目标不存在、目标被改、覆盖被改、档位非法）时不切换，当前接入点与链保持原样。
- 没有活动接入点时不要猜目标；`session_model_endpoint_not_bound` 表示当前 Agent 未绑定接入点，先让用户在面板绑定。

## 给另一个 Agent 切换接入点（`--agent`）

`--agent <成员>` 把同样的单点切换作用在**目标 Agent** 上，调用者自己的接入点和链不变；能否直接执行只看 Host 权威名单里的关系：

- **已确认的同团队管理员 → 成员**：直接执行，不需要额外批准；目标当前**未绑定接入点**也可以切（切的是目标自己的绑定，目标不在线、没有活动接入点都无所谓）。本命令不给目标发消息、不唤醒目标；是否告知目标由用户决定。
- **其它任何有效关系**（成员改管理员、同团队非管理员成员之间、跨团队、调用者或目标不属于任何团队、团队还在等待角色映射但双方仍经 Host 核验为活动身份）：都必须由用户在对话中**明确一次性批准**后才写入；批准绑定在当次关系与快照上，提交前再核对一次，拒绝即停止。
- **无效目标**（名单里没有这个 id、已移除或归档、身份不唯一、身份读不出或已冻结）：直接拒绝；调用者自己的身份读不出或已冻结时同样拒绝。按错误码原样告诉用户，不要换 id 重试、不要按显示名猜。

```bash
"$TIMEM_CLI" self endpoint use <id> --agent <成员>                       # 切目标，保留目标已有覆盖
"$TIMEM_CLI" self endpoint use <id> reasoning_effort high --agent <成员>  # 切目标并固定为 high
```

- `<成员>` 只接受 mailbox id：带 `id_` 前缀或不带都可以（例如 `id_abc123` 与 `abc123` 是同一个成员），与本 Host/MEM 里**活动的**身份按规范 id 精确匹配，不限于调用者所在的团队；不以 Session id 或显示名查找。`--agent` 只能放在最后、用空格分隔：`--agent=x`、放在 `reasoning_effort` 之前、写两次、不带值都返回 `invalid_self_arguments`。`--agent` 等于调用者自己就按切自己处理，不需要确认。
- 推理档与链的语义和切自己完全一致，只是落在目标上：新的链是 `[<id>]`，取代目标当前的故障转移链（含备用接入点）；不写 `reasoning_effort` 保留目标已有覆盖，`default` 只清除目标在该接入点的覆盖，按上述顺序继承默认，指定档位必须在目标 `allowed_reasoning` 内。成功后从**目标**的下一次模型请求生效，已发出的请求不变。
- 管理员→成员直接执行，没有确认卡：把目标成员、要切到的接入点和推理档意图告诉用户后执行，以命令返回的结果为准据实报告；`self get` 只读自己，不要用它去核对目标。其它有效关系用的是现成的**一次性批准卡**：卡片写明调用者、目标、目标的旧链、接入点、revision 和意图，默认是拒绝；批准绑定在当次关系与快照上，提交前在 Host 内再核对一次。
- 常见失败按返回的错误码原样转述：`agent_not_found`（找不到目标）、`agent_ambiguous`（目标身份不唯一）、`agent_unavailable`（调用者或目标身份无法核验，例如读不出或已冻结）、`agent_relation_changed`（批准后提交前关系变了）、`endpoint_not_approved`（未获得批准，例如拒绝或超时）；其余与切自己相同。结果不明时不要重试，先按返回码判断。
