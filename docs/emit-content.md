# emit_content：原文交付

模型只指定来源与去向。Core 在单次独占调用内按顺序收集 UTF-8 文本，不自动插入分隔符，不把来源工具结果作为模型观察，也不建立跨轮结果池。适合展示或转交已知范围；需要分析正文时仍用普通工具。调用参数（包括 text 字面量）、回执和工具定义仍消耗 token。

Native 函数名为 `emit_content`。只显示到本地并结束本轮时，arguments 如下：

```json
{"parts":[{"readfile":{"path":"a.rs","starter":{"line_nr":20},"ender":{"line_nr":40}}}],"as_final_answer":true}
```

发送时只加一个同级目标，不能同时指定正文：

```json
{"parts":[{"readfile":{"path":"a.rs"}},{"text":"\n"},{"run_bash":{"cmd":"pwd"}}],"mailbox":{"action":"send","to":"id_abc123"}}
```

- 来源：readfile、mailbox 的 read + mail_id、当前平台 Shell 的 stdout、text。1–8 项，每项恰好一个来源。拒绝截断、NUL、非 UTF-8 输出、总量超过 64 KiB。单次文件读取受 readfile 上限约束。
- `as_final_answer` 是布尔值。省略和 `false` 都继续本轮（旧版隐式展示即结束的行为已变更）。没有目标时通过工作中消息展示，转交时不额外展示正文。Worker 通道接收只表示已提交给 Host，不代表浏览器已经渲染。无可用界面时非终态展示失败。
- 仅在全部工作完成时传 `true`。存在活动 memo 时，读取或投递前即拒绝，保留 memo、发出 `stops_finish` 提醒模型复核后重试，不自动执行。成功才结束；本地最终答复为原文代码块，若转交则另附目标和已确认状态。部分成功、未知或失败都不结束，不自动重发。`external_reply.final` 只控制外部请求。
- 运行时输入轮和直接恢复不允许隐式展示或 `true`，仍可显式普通转交。本地工作中消息对会话获准的 Web/Shell 用户可见，可留存于界面历史，不是仅当前浏览器可见。工作中消息不进入外部 HTTP 回复、流式预览或调用方的后续模型请求。最终答复遵循原有最终答案可见范围。接收 Agent 仍可能把邮件纳入上下文。
- 可选目标：mailbox 的 send（`to` 为单个 id、id 数组或 `"all"` 全队；旧名 send_multi/send_team 仍接受）、reply；external_reply 仅限有效 request_id，最多 8192 字节，Host 决定是否接受；本机 Shell 只接收 stdin，不把内容拼进命令，丢弃结果。Shell 仅支持预批准短命令，每条 10 秒，edit 使用绝对路径数组。
- 预检路由和参数，拒绝混批、递归及未适配的工具。运行错误或取消不回退到本地展示，不回滚已执行的命令；不要自动重发。新增来源或目标须在 `emit_content.rs` 明确投影 schema、校验能力和参数，并调用工具所属模块的受限接口；不从通用日志提取正文。

## 验收

`cargo test --locked -p agent_core --lib emit_content::tests`；构建 timem 后用 Node 22+ 在仅环回网络执行 `node scripts/tool_emit_content_smoke.mjs "$PWD/target/debug/timem"`。设置 `EMIT_BROWSER=1` 可在 Native 下额外用 Chrome 检查下一轮响应前正文可见。模拟服务覆盖 Native/XML/JSON 分片、同 Agent 后续请求、异常断流。另以获准的真实模型在空工作区对合成文件提问“把 sample.txt 第 2 到 3 行原样给我看”，不得提示工具名；检查首次调用、显示内容、后续请求及是否有正文复述。模拟服务不证明模型会自主选用。
