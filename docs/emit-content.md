# emit_content：原文交付

模型只指定来源与去向。Core 在单次独占调用内按顺序收集 UTF-8 文本，不自动插入分隔符，不把来源工具结果作为模型观察，也不建立跨轮结果池。适合展示或转交已知范围；需要分析正文时仍用普通工具。调用参数（包括 text 字面量）、回执和工具定义仍消耗 token。

Native 函数名为 `emit_content`。只显示到本地时，arguments 如下：

```json
{"parts":[{"readfile":{"path":"a.rs","starter":{"line_nr":20},"ender":{"line_nr":40}}}]}
```

发送时只加一个同级目标，不能同时指定正文：

```json
{"parts":[{"readfile":{"path":"a.rs"}},{"text":"\n"},{"run_bash":{"cmd":"pwd"}}],"mailbox":{"action":"send","to":"id_abc123"}}
```

- 来源：readfile、mailbox 的 read + mail_id、当前平台 Shell 的 stdout、text。1–8 项，每项恰好一个来源。拒绝截断、NUL、非 UTF-8 输出、总量超过 64 KiB。单次文件读取受 readfile 上限约束。
- 未指定目标：本地用户轮以带代码围栏的最终答案展示，需先解除 memo。运行时输入轮及直接恢复不允许隐式展示。UI 和聊天记录可以保存正文；调用方后续模型历史只记录交付回执。这不是保密存储，接收 Agent 可能把邮件纳入上下文。
- 可选目标：mailbox 的 send、send_multi、send_team、reply；external_reply 仅限有效 request_id，最多 8192 字节，Host 决定是否接受；本机 Shell 只接收 stdin，不把内容拼进命令，丢弃结果。Shell 仅支持预批准短命令，每条 10 秒，edit 使用绝对路径数组。
- 预检路由和参数，拒绝混批、递归及未适配的工具。运行错误或取消不回退到本地展示，不回滚已执行的命令；不要自动重发。新增来源或目标须在 `emit_content.rs` 明确投影 schema、校验能力和参数，并调用工具所属模块的受限接口；不从通用日志提取正文。

## 验收

`cargo test --locked -p agent_core --lib emit_content::tests`；构建 timem 后用 Node 22+ 在仅环回网络执行 `node scripts/tool_emit_content_smoke.mjs "$PWD/target/debug/timem"`。模拟服务覆盖 Native/XML/JSON 分片、同 Agent 后续请求、异常断流。另以获准的真实模型在空工作区对合成文件提问“把 sample.txt 第 2 到 3 行原样给我看”，不得提示工具名；检查首次调用、显示内容、后续请求及是否有正文复述。模拟服务不证明模型会自主选用。
