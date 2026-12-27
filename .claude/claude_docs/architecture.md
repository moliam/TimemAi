# 权威状态、Turn 与跨层职责
<!-- Topic: architecture | Created: 2026-12-21 | Updated: 2026-12-27 -->
<!-- Size: ~67 lines | Archive at: 600 lines -->

## §Quick Reference
- 按无 Timem 源码环境交付：工具、资源、诊断恢复只依赖交付物与明示前置条件；仓库外用全新空间实测，见 AGENTS.md §5–6。
- 语义链路 `Interface ↔ Bridge ↔ Core`；Application 选模式、注入依赖、把领域状态对接到客户端。
- 判断谁决定事实：Core 决定准入和终态，Host 发布权威投影，客户端只展示。
- `TurnToken` 标识本轮；`command_id` 去重；`enqueue_seq` 排队；`event_seq` 排序事件。四者不可互换。
- 活跃时普通发送是下一轮；显式补充才可能入当前轮，消费证据是已经发送的 `PromptCut`。
- `command_ack` 不是“正在执行”或“已完成”；断线不取消已受理的工作。
- 核对 `core/agent/module_boundary.md`、`applications/timem/module_boundary.md` 和 `docs/core-ui-topic-protocol.md`。

Related files: [project_structure.md §目录与包] [api_overview.md §有序事件] [data_model.md §恢复与保留]

## §职责边界
| 要决定的事 | 所有者与落点 |
|---|---|
| 哪些输入可进模型、是否完成或取消 | `core/agent/src/turn_state.rs`、`session_runtime.rs` |
| 谁运行、何时调度、后续消息队列如何变更 | `core/session/src/lib.rs`、`message_queue.rs` |
| 共享命令与投影形状 | `core/ui_contract/src/commands/`、`projections/`、`message_fifo.rs` |
| 子进程身份、平台能力 | `core/platform`，不反向依赖领域或 UI |
| 如何调用、传输和排序 | 同进程用类型化 `in_process`，浏览器用 `http_websocket`；Host 负责产品接线 |
| 如何布局、渲染、交互 | `interfaces/web` 与 `interfaces/shell` 各自实现，不相互依赖 |
| 产品实体怎么称呼 | Interface 文案中一个 Session 就是一个 Agent；内部类型和字段不改，见 `AGENTS.md` |

依赖向内。不要因 Host 能看到更多数据就在那里再建一套 Turn 状态机。
共享协议保留最终答案、进度、意图、证据、诊断和状态的区别；不要压成一段 `text` 再解析。

Related: [project_structure.md §按改动定位] [api_overview.md §命令与限额] [hardware_ops.md §作业治理]

## §Turn 与输入
1. Core 分配 `TurnId` 与单调 `TurnEpoch`，按精确 `TurnToken` 校验；延迟到达的旧轮事件不能改新轮。
2. 活跃期普通 Send 进入 Session 的后续意图；显式 supplement 才指向当前 token。用户决策、工具指导和设置有独立类型。
3. Core 受理补充只表示进入待处理区。每次模型请求前封存 `PromptCut`，已发出的请求覆盖到的输入才算本轮消费。
4. 终态提交时，已受理但未消费的任务连同附件交回 Host，按原命令所有权原子接入下一轮队列。不让 UI 重发，不拼在最终答案之后。
5. `SessionMessageQueue` 有容量硬限，按 `enqueue_seq` 排序、`command_id` 去重，只派发队首。每次派发新 token、从首个模型回合开始。
6. 模型 `reason_effort` 只改本 Turn 偏移；一级面板与接入点列表的手选都持久化为 Agent×接入点默认。手选回原值也递增版本，否则仍在途的旧请求会遮盖手选。自动调档的英文系统指令跟随 `reason_effort` 实际可用性，MCP/overlay 重建注册表时必须保留该投影。详见 `docs/model-endpoint-architecture.md`。

`TicketCommandLane` 只串行化 Host 投递，并非上述领域队列；进程重启边界见 [data_model.md §恢复与保留]。
测试时至少覆盖“受理后、发出请求前恰好终态”和“已发出后终态”两侧。

Related: [api_overview.md §命令与限额] [data_model.md §恢复与保留] [testing.md §专项门禁] [prompt_skills.md §上下文装配]

## §Worker 与决策
- 事件路由保留 `session_id/context_id/worker_id` 作用域及适用的 `TurnToken`；只有主 Worker 有面向用户的聊天通道。
- 子 Worker 的进度、动作和请求挂在主会话里。创建子任务不创建侧栏 Session；子任务结束也不结束主 Turn。
- 判断需回复的请求看 `topic.attributes.expects_reply`、`state.name` 等契约字段，不匹配提示文本。安全默认值由 Core 决定。
- 记录用户决定后，按原请求的 `worker_id` 回送 `TopicReply`。不能总是回主 Worker，也不能广播给所有 Worker。
- Stop 覆盖当前 Session 全部 Worker；下一次用户任务只送主 Worker。不要把“全部取消”误实现成“全部接收下一轮”。
- Core topic 回调的借用只在同步调用期间有效；跨异步边界只复制所需字段。

Related: [api_overview.md §有序事件] [testing.md §Rust 定位]

`choice` 是非阻塞提问而非审批：Web 声明支持后才向模型发布工具。Core Session 仲裁期限与一次性答复，Host 通过现有 Turn 准入投递；`working`/`final` 只决定展示位置，确认时立即补入仍开放的提问原轮，原轮已结束则空闲时开新轮。客户端以快照和事件渲染，不把点击或 ACK 当成回答成功。详见 `docs/capability-system.md`。

## §客户端状态
- 客户端快速发命令，等 Host 的类型化结果。禁止根据可见输出、Worker 数量、到达顺序、ACK 推测生命周期。
- 草稿、折叠、拖拽预览可留在 UI；不得持久化并跨重连重放 outbox，或维护可调度任务的影子队列。
- `interfaces/web/src/command_outbox.ts` 现只判断一次性命令是否需关联 ID，文件名不代表可重试队列。
- 乐观展示必须有显式协议类型、可辨别且能回滚。刷新、关页、断线或锁屏不能使已受理工作失去所有者。
- 重连按 Host 快照和其后的有序事件恢复；缺口处理见 [api_overview.md §有序事件]。

Related: [api_overview.md §有序事件] [testing.md §Web 验收]

---
*Updated: 2026-12-27 | Reason: 明确无源码交付与验收边界*
