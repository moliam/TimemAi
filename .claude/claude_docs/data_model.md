# 产品 MEM、会话与图件存储
<!-- Topic: data_model | Created: 2026-12-21 | Updated: 2026-12-25 -->
<!-- Size: ~63 lines | Archive at: 600 lines -->

## §Quick Reference
- `.claude/MEMORY.md` 是开发知识索引；产品运行时 MEM 是独立私有工作空间。二者不互相导入。
- 默认 MEM `~/.timem/mem`；`--space` 或 `TIMEM_SPACE` 指向绝对目录本身，不再拼 `memory/`。
- `core/agent/src/data_layout.rs` 定位根，`session_store.rs` 管会话存储，`artifacts.rs` 管单会话图源。
- 每个 MEM 同时只允许一个 Web 或独立 Shell Host；调试换隔离目录，不使用真实会话做夹具。
- 普通消息保留与临时事件清理是两套策略；恢复可见历史不等于恢复任务执行权。
- 文件清单与升级兼容见 `docs/install-and-configuration.md` 的 Runtime Data。

Related files: [hardware_ops.md §启动与访问] [architecture.md §Turn 与输入] [prompt_skills.md §上下文装配]

## §空间与配置
- `resolve_memory_dir` 拒绝空值和相对路径；看 `layout_for_space` 的直接目录模式，不套用旧构造器的嵌套路径。
- Unix 启动时将选中目录收紧到 `0700`，不修改父目录。不要把项目根目录或共享目录直接作为测试 MEM。
- Web Host 构造 `WebMemState` 可能早于实例交接，不能在构造时迁移。持有目标租约后用 `align_owned_settings` 重读并对齐 MEM 与收藏固定设置。`FixedSchema` 由完整默认值决定键集合，显式同值也要标记；动态注册表不可套用。回归过滤 `fixed_settings`。
- `workspace.json` 对应工作区配置，`mem_settings.json` 保存本空间保留设置；`web_instance.json` 用于实例发现和所有权协作。
- `model_endpoints.json` 属于当前 MEM 的私有接入点配置，可能有凭据；它不是 `resources/` 下可提交的模型目录。
- `session_groups.json`、`worker_roles.json` 独立于 Session 元数据；`default_skills.json` 是新建模板，详见 [prompt_skills.md §Skill 与 MCP]。
- `memory.jsonl` 与 `scratch_notes.jsonl` 是运行期存储，不能据文件名推断可直接编辑。测试应通过产品边界和隔离夹具读写。
- `memmgr` 的 durable 查询只读 `memories`，修改已有记录要携带已读 `expected_version`。遇到 `memory_conflict` 先重读；临时笔记与可见聊天分别用 scratch 和 raw_chat，不混成项目知识。

Related: [hardware_ops.md §配置来源] [prompt_skills.md §Skill 与 MCP] [api_overview.md §访问边界]

## §会话落盘
以下文件相对 `<MEM>/sessions/<id>/`，按需产生，并非都在创建时存在。

| 文件 | 含义 |
|---|---|
| `session.json` | 会话元数据及私有配置，不能直接作为浏览器快照 |
| `prompt_context.json` | 模型上下文恢复资料，不等价于聊天展示历史 |
| `raw_chat_history.jsonl` | 原始聊天事件；伴随 `raw_chat_history.index.json` 和 `raw_chat_history.retention.json` |
| `skills.json` | 会话选择的版本引用，不存 Skill 正文 |
| `Timem.md` | 当前会话工作笔记，装配前由运行时读取；不是仓库级规则 |
| `artifacts.sqlite` | 本会话草稿及已发布图件 |

单个 Session 的元数据和历史共用自己的锁域，分组、角色、作业和审计分开。不要为一次追加持有跨会话全局锁。
损坏或 ID 不匹配的 `session.json` 单独隔离，不阻止其他 Session 恢复。旧 `sessions/index.jsonl` 迁移后保留 `index.v1.jsonl`。

Related: [project_structure.md §按改动定位] [prompt_skills.md §上下文装配]

## §恢复与保留
- Host 在 `applications/timem/src/server.rs` 的 `restore_stored_session` 组装视图，`persist_message_queue` 持久化 Session 队列。
- 重启是执行边界：待发项和自动发送偏好仍可见，但在途派发预留和继续授权清除。不能根据旧记录自动重发，需新的权威授权或明确队列命令。
- Web 报 ready 后、切换 MEM 后及每小时执行后台保留维护，入口 `applications/timem/src/server/mem_maintenance.rs`；正常聊天追加不触发全局扫描。
- 临时数据按期限清理特定工具、压缩、修复事件、已结束作业和审计，不按此期限删用户/助手消息或运行中作业。会话容量淘汰最旧完整 Turn。
- `--debug` 会改变部分缺省容量，不覆盖已保存设置。API 审计大流按段管理，追加只触碰活动段；不可为每个事件增加一份落盘文件。
- 旧格式由带锁写入或低频维护升级；不保证原地降级。降级前备份，禁止新旧版本同时写同一 MEM，也不要外部改写活动审计。

Related: [architecture.md §Turn 与输入] [hardware_ops.md §升级与诊断] [testing.md §专项门禁]

## §图件存储
- `SessionStore::artifact_db` 校验 Session 与真实目录，不能因工具调用创建或复活会话；符号链接细节见 [troubleshooting.md §图件路径]。
- SQLite 表 `diagrams(id, session, format, source, published)`；`art_` 加 32 位十六进制标识符引用不可变图源。
- `save_diagram` 在同一个立即事务中检查条数和源字节：最多 2048 项、合计 16 MiB，满则明确返回 `artifact_store_full`。
- `read_artifact` 可按会话读草稿，`published_diagram` 是对外已发布读取边界。读回不发布，发布事件也不携带全量图源。

Related: [prompt_skills.md §绘图] [api_overview.md §HTTP 路由] [troubleshooting.md §图件路径]

---
*Updated: 2026-12-25 | Reason: 固定配置迁移的租约与来源边界*
