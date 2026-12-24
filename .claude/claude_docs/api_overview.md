# Host HTTP、WebSocket 与客户端协议
<!-- Topic: api_overview | Created: 2026-12-21 | Updated: 2026-12-24 -->
<!-- Size: ~71 lines | Archive at: 600 lines -->

## §Quick Reference
- 路径查 `bridges/http_websocket/src/routes.rs` 的 `build_browser_router`，HTTP 方法查 `applications/timem/src/server.rs` 的 `build_router`。
- WebSocket 是 `GET /ws` 升级；`GET /api/snapshot` 取快照，`GET /api/attach/sessions` 供终端选会话。
- 对照 Rust `ClientCommand` / `WireEvent` 与 `interfaces/web/src/protocol.ts`；领域契约另看 `core/ui_contract`。
- `hello.event_cursor` 建基线，`semantic_event.event_seq` 排序；`command_ack` 等直回不推进游标。
- 重点查 `applications/timem/src/server/websocket_delivery.rs` 与 `interfaces/web/src/wire_delivery.ts`。
- 默认只供本机；跨机使用要求与敏感字段约束见下方访问边界。

Related files: [architecture.md §客户端状态] [hardware_ops.md §启动与访问] [testing.md §Web 验收]

## §HTTP 路由
下表均相对 Host 根路径，`/api` 已写出。Bridge 组装路由，Host 通过 `BrowserRouteHandlers` 提供具体处理器。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/health`、`/api/snapshot`、`/api/attach/sessions` | 探活、快照、附接列表 |
| GET | `/api/artifact` | 读取已发布图件 |
| POST | `/api/upload`、`/api/file-preview-links` | 上传、申请文件预览链接 |
| GET | `/api/file-preview/:ticket` | 使用签发的预览票据 |
| GET | `/api/debug-browse`、`/api/debug/stats-version` | 调试浏览和统计版本 |
| POST | `/api/debug/reset`、`/api/performance-trace` | 重置调试统计、提交性能追踪 |
| GET | `/api/upgrade/status` | 查询升级状态 |
| POST | `/api/upgrade/check`、`/api/upgrade/apply`、`/api/upgrade/restart` | 检查、应用、重启是不同操作 |
| GET | `/ws`、`/`、`/*path` | WS 升级、静态资源与兜底 |

预览票据不等于文件路径授权；修改此处须同时读 `docs/file-preview-architecture.md`，不要用静态资源兜底提供任意本地文件。

Related: [project_structure.md §启动路径] [data_model.md §图件存储]

## §命令与限额
- 从 `websocket_session` 追踪输入大小、队列、预留去重和投递，再到 `handle_command_with_id`。区分连接级失败、拒绝受理与领域结果。
- `server.rs` 当前常量：`MAX_BROWSER_COMMAND_BYTES` 1 MiB，`BROWSER_COMMAND_QUEUE_CAPACITY` 32；后者不是 Session 任务容量。
- `MAX_UPLOAD_BYTES` 20 MiB 是文件内容检查；HTTP 请求体另含封装余量。历史分页查 `SESSION_HISTORY_PAGE_LIMIT`（30）。
- `server/command_dedup.rs` 限制记录数及单份可缓存结果大小；`server/command_lane.rs` 的票号只给同一变更作用域排序。
- 不为每条命令写永久日志。容量耗尽需显式拒绝；关联 ID 不承诺客户端重发，ACK 语义见 [architecture.md §客户端状态]。

Related: [architecture.md §Turn 与输入] [architecture.md §客户端状态]

## §有序事件
1. `applications/timem/src/semantic_delivery.rs` 的 `OrderedEventDelivery` 在一个临界区分配序号并广播，`publish_semantic` 负责语义封装。
2. `hello` 快照建立游标基线。检测到带游标的 `hello` 或 `semantic_event` 后，Web 不再直接接收裸的同类权威变更，避免双应用。
3. `interfaces/web/src/event_cursor.ts` 区分 `duplicate`、`next`、`gap`；`main.tsx` 忽略重复，顺序处理后推进游标，缺口报错并重连。
4. Host 广播落后时可重新下发 `hello` 快照。当前没有永久事件重放日志，别把 `event_replay_floor` 当成任意历史可回读保证。
5. 旧 Host 无游标时兼容裸事件；连接直回类型看 `wire_delivery.ts` 的 `DIRECT_EVENT_TYPES`，例如 `skill_result`、`history_page`、`session_resource_usage`。

增加消息先判断是共享状态还是单连接响应。更新 Rust 生产者、TS 类型、消费端和重连测试，不能只加枚举。

Related: [architecture.md §客户端状态] [testing.md §Web 验收] [troubleshooting.md §指标断言] [prompt_skills.md §Skill 与 MCP]

## §访问边界
- `authorized_api_request` 同时检查凭据与请求来源。公开模式的免令牌例外要求对端 IP 与请求 Host 都是回环，不能只信其一。
- 模型 API Key 与 Host 访问令牌用途不同。快照仅传是否已配置等脱敏信息，Session 密钥变更须遵守空闲条件。
- 显式查看密钥只直回发起请求的已授权连接；不进广播、回放、历史、Prompt 或审计。编辑关闭、切会话或重连后清除明文。
- 调试优先隔离 MEM、用测试数据。不得在仓库中记录真实 URL、令牌、会话快照或含密钥的请求。

Related: [hardware_ops.md §启动与访问] [data_model.md §空间与配置]

## §外部 Agent 与聊天网关
- `--agent-api` 启用 `/api/agent/v1`；授权复用 WebUI，Session ID 只是路径选择器，不是权限边界。网关与 Host 同机时无需 `--public`。
- HTTP 复用 Host 命令准入。忙时拒绝、不排队；按 `request_id` 关联保留的 Turn，HTTP 断开不应释放仍在运行的准入任务额度。已受理的 Turn 不依赖 HTTP 连接存活。
- 飞书网关只负责长连接、私聊发送者 allow-list 和回复，不接管 Session 调度。验证先用 `/status`，再用专用 Session 验证真实问答；mock 不能证明租户配置正确。

Related: [External Agent API](../../docs/agent-api.md) [architecture.md §Turn 与输入]

---
*Updated: 2026-12-24 | Reason: Record external Agent admission and Feishu verification boundaries*
