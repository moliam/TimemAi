# Host HTTP、WebSocket 与客户端协议
<!-- Topic: api_overview | Created: 2026-12-21 | Updated: 2026-12-25 -->
<!-- Size: ~74 lines | Archive at: 600 lines -->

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
| POST | `/api/external-access-recovery` | 领取重启恢复清单，按票据和 MEM 代次恢复选中绑定 |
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
6. `turn_history_page` 的定向失败需 Hello 能力 `supports_turn_history_page_failure` 和请求 `scoped_failure` 双向确认；旧 Host 无请求坐标，Web 串行查询，避免影响其他轮次。

增加消息先判断是共享状态还是单连接响应。更新 Rust 生产者、TS 类型、消费端和重连测试，不能只加枚举。

Related: [architecture.md §客户端状态] [testing.md §Web 验收] [troubleshooting.md §指标断言] [prompt_skills.md §Skill 与 MCP]

## §访问边界
- `authorized_api_request` 同时检查凭据与请求来源。公开模式的免令牌例外要求对端 IP 与请求 Host 都是回环，不能只信其一。
- 模型 API Key 与 Host 访问令牌用途不同。快照仅传是否已配置等脱敏信息，Session 密钥变更须遵守空闲条件。
- 显式查看密钥只直回发起请求的已授权连接；不进广播、回放、历史、Prompt 或审计。编辑关闭、切会话或重连后清除明文。
- 调试优先隔离 MEM、用测试数据。不得在仓库中记录真实 URL、令牌、会话快照或含密钥的请求。

Related: [hardware_ops.md §启动与访问] [data_model.md §空间与配置]

## §外部 Agent 与聊天网关
- 日常配置首选 Agent 菜单「接受外部请求」；`--agent-api` 保留给兼容、脚本及无 UI 部署，只决定普通 `/api/agent/v1` 的继承默认，Agent 可单独覆盖。普通调用复用 WebUI 授权，Session ID 只是路径选择器；面板不改变监听范围。
- HTTP 复用 Host 命令准入。仅继承 CLI 开关时仍忙时拒绝；WebUI 显式开启后，忙时请求使用既有补充输入超时和交接路径，回复只走 Host 作用域键与 `after_reply_seq`，不回退到整轮输出。Host 收录回复不等于飞书已送达；HTTP 断开不改变已受理工作的归属。
- 侧栏 `globe-check` 取自 Host `accepts_external_input` 和 `session_external_input_changed`：通用 API 实际允许或托管飞书在监听；保存配置不代表监听，网关退出须撤掉标记。验收见 `scripts/agent_api_smoke.mjs`。
- 托管飞书从本机 `lark-cli` profile 或唯一 App ID 绑定，不开启普通 API。仅允许 CLI 已验证用户的私聊，响应只关联该绑定提交的请求。绑定设置持久化，重启恢复完成后首个领取清单的 Web 客户端可选恢复（默认不选，最多 16 个）；跳过后仍可在面板手动重连；监听中不代表实收，先用 `/status` 再发问验证租户。
- `lark-cli api GET /open-apis/bot/v3/info --as bot` 实测返回 `data.app_name` 和 `data.open_id`；`whoami --as bot` 只提供 profile/App ID 等，不提供机器人名称和 open ID。飞书转发把已验证机器人、发送者、会话及消息位置作为 JSON 前缀，回复定位仍使用原始事件。

Related: [External Agent API](../../docs/agent-api.md) [architecture.md §Turn 与输入]

---
*Updated: 2026-12-25 | Reason: 同步飞书重启恢复和历史详情定向失败的兼容边界*
