# Guide: switching the current Agent's endpoint

Read this only when the user asks which endpoints the current Agent can use or to switch it to another one. It is the detailed procedure the main `SKILL.md` only summarises; a switch affects only the current Agent and still goes through the built-in `self endpoint use` command.

## 切换当前 Agent 的接入点

用户说"把我切到 xx 接入点""当前有哪些接入点可以切"时，只改**当前 Agent** 绑定的接入点，不改任何共享接入点定义，不新建接入点。无需源码、安装或寻找端口。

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
"$TIMEM_CLI" self endpoint use <id> reasoning_effort default  # 切换并清除覆盖，跟随共享默认
"$TIMEM_CLI" self get                                          # 回读
```

- 确认卡会写明：当前接入点与**完整链**、目标 `id · model · revision`、目标当前覆盖、以及推理档意图（保留 / 清除 / 设为）。把这段原文给用户看，**等待确认**；拒绝即停止，不重试。
- 这是**单点切换**：新的链就是 `[<id>]`，会取代当前的故障转移链（含所有备用接入点）。用户要保留备用链时，请他在面板里调整链，不要用本命令反复拼。
- `reasoning_effort` 只接受目标 `allowed_reasoning` 中的值或 `default`；非法档位在确认前就被拒绝，不会出现确认卡。
- 成功后从**下一次模型请求**生效，已发出的请求不变；`self get` 的 `endpoint_id` / `model` / `reasoning_effort` 即为读回。重启 Host 后仍保持。
- 失败（目标不存在、目标被改、覆盖被改、档位非法）时不切换，当前接入点与链保持原样。
- 没有活动接入点时不要猜目标；`session_model_endpoint_not_bound` 表示当前 Agent 未绑定接入点，先让用户在面板绑定。
