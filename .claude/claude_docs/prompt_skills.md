# Prompt 协议、模型能力与会话 Skill
<!-- Topic: prompt_skills | Created: 2026-12-21 | Updated: 2026-12-25 -->
<!-- Size: 63 lines | Archive at: 600 lines -->

## §Quick Reference
- 静态模板 `resources/system_prompt/system_prompt.md`；实际拼装查 `core/agent/src/prompt_render.rs`，不能只看模板。
- 查工作指导 `work_instructions.rs`，Skill 扫描与内置版本 `core/agent/src/skills/`，会话操作 `core/session/src/skills.rs`。
- `resident_skills` 只列已启用且有效的元数据；匹配后读 `SKILL.md`，发现不等于授权或自动执行。
- Skill 默认值是新建时的快照，MCP 的默认启用列表可被未定制的新会话持续跟随。
- 工具注册表 `resources/capabilities/tools/registry.rs`；响应协议 `resources/protocol/` 与 `core/agent/src/response_protocol/`。
- 详见 `docs/session-skills.md`、`docs/skill-mcp-layers.md`、`docs/provider-model-descriptor.md` 第 11 节。

Related files: [data_model.md §会话落盘] [testing.md §协议验收] [architecture.md §Turn 与输入]

## §上下文装配
- 从 `core/agent/src/prompt_spec.rs`、`prompt_components.rs`、`prompt_render.rs` 区分静态规格、动态组件与最终格式；缓存看 `prompt_cache.rs`。
- System 后的常驻顺序：`resident_work`（选中的工作规则）→ `resident_skills`（有效索引）→ `resident_work_file`（会话工作笔记），空项省略。
- 动态 `pd_*` 构成可压缩历史，常驻区按键替换或清空，恢复时按当前会话重建，不把它当历史重放。常驻内容仍占窗口、影响后缀缓存。
- 会话自定义 System 文本在模板替换及原生响应附录之后、System 结束符之前按字面追加，不进入动态历史。Web 的新私有回包须在 `wire_delivery.ts` 登记，否则有序连接会过滤它；用真实 Host + Chrome 验证回包和发往模型的 System 消息。
- 请求级 `temp_runtime` 只对当次生效。更新待发组件沿用 `build_next_prompt()`，按时间线保留重复角色，不按角色合并。
- 变更压缩策略同时看 `context_policy.rs`、`compaction_recovery.rs`。验证一次正常请求与一次压缩后请求，确认常驻项不重、不丢。
- `AGENTS.md`、`CLAUDE.md` 属工作指导候选；本知识索引用路径按需读取，不假设各宿主都能递归展开导入语法。
- 上下文组成（展示用旁路估算）：Core `AgentCore::prompt_composition()` 在 `session_runtime.rs` 的 `waiting_model` 投影后、经 `TurnUi::on_prompt_composition` 自测，按 ASCII≈4 字符/token、CJK≈1 计价；Host `server/context_composition.rs::anchor()` 用最大余数法归一到本次响应的精确 `prompt_tokens`（无测量 → `None`，不编造）。**压缩阈值只读供应商精确 `prompt_tokens`，绝不读估算**（守卫 `prompt_composition_never_feeds_the_compaction_threshold`）。`model_reasoning` 只有在 Assistant 角色下才是 thinking，System 角色会归 runtime_note。
- 接入点 chip 临时态：`ActiveTurnProjection.reasoning.effort`（实际请求档）≠ 用户保存档即琥珀；chip 用 `data-transient`，悬停有说明。浏览器验收基线 `reasoning_selection_revision` 必须为 0（`withEndpointReasoningEffort` 会 +1）。

Related: [data_model.md §会话落盘] [architecture.md §Turn 与输入] [testing.md §协议验收]

## §模型与工具
- 区分供应商 API 线协议、模型响应协议、用户可见答案格式。改一项不等于其他两项也改变。
- JSON/XML 说明分别在 `resources/protocol/json/response_protocol.md` 和 `resources/protocol/xml/response_protocol.md`；同步对应解析、校验、修复、样例与测试。
- 工具在 `resources/capabilities/tools/` 配对 `.yaml` 与 `.rs`；命令工具的平台清单在 `platform/unix/run_bash.yaml` 和 `platform/windows/run_powershell.yaml`。
- 只接受当前 schema 声明的参数，不按用户自然语言关键词调度；执行查 `executor.rs`，结果预算查 `tool_result_gate.rs`。
- `resources/*_model_catalog.json` 及配套 `.sources.json` 存可核对的能力证据，形状查 `resources/provider_model_catalog.schema.json`。不同于私有接入点 [data_model.md §空间与配置]。
- 新 profile 明示 `required_tool_choice`，注册表与可用目录对称；新推理映射要一起更新 `model_payload.rs`、`model_catalog.rs` 和接入点矩阵。

Related: [testing.md §协议验收] [data_model.md §空间与配置] [hardware_ops.md §配置来源] [project_structure.md §按改动定位]

## §Skill 与 MCP
- 第三方 Skill 搜索是固定 Guide 的建议，不授予权限，也没有独立 Beta 开关。旧 MEM 的 `claude_codex_tool_discovery` 读时忽略、下次保存时移除，不影响 Skills/MCP 配置。回归见 `retired_discovery_setting_is_ignored_and_not_projected_or_saved`。
- Agent 菜单「接受外部请求」只打开 Host 配置面板，不提交聊天任务；外部接入属于用户配置，不由 `timem-aboutme` 代开。手动 `timem feishu` 仍内置，见 `docs/agent-api.md`。
- 内置 `timem-aboutme`（原 `self-modify`，更早 `make-ep`；旧 URI 是同一文档的只读别名，旧名下已保存的选择在加载时迁移，只有当前 URI 进目录；重键只接受**改名前发行版实际签发的 id**——`former_aboutme_id()` = `identity(ROOT, self-modify URI, 同, "builtin-v1")`，HEAD 对 `make-ep` 行也映射到同一 id，其他 id 的旧行在旧版本本就不启用、原样留在旧键下不升级，文件不被重写；见 `skill_library::a_saved_selection_of_the_former_make_ep_uri…` / `…under_the_former_self_modify_name…`）。**系统开关迁移**：旧格式 MEM（无 `builtin_off`）只保存用户显式开过的行（`enabled:false` 非法、关闭=删行），所以「缺失=关」只对**当时已存在**的内置成立——`builtin::legacy_missing_means_off(uri)` 仅对 `timem_diagram` 为真；`timem-aboutme` 在旧格式文件中缺失视为「从未决定」→ 默认开，且迁移结果绝不把它写进 `builtin_off`、不改写文件；显式关闭的唯一权威来源是新格式 `builtin_off`。见 `a_legacy_allowlist_without_the_guide_keeps_it_on_and_never_rewrites_the_file` / `a_file_that_already_carries_builtin_off_is_never_rewritten_by_migration`（2026-12-25 用户反馈：升级后 aboutme 被误判为关闭，根因即此）是 Agent 改自身配置的按需入口：正文不常驻，选中且 Web Host 提供私有通道时才多出 `endpoint` 工具；Skill 开关与系统提示词仍只能用户在面板改，Skill 明确要求不绕过。发行版新增运行参数优先用 `timem-aboutme/cli.rs` → `skill_cli.rs` → Host 现有 UI 更新路径，不新增 schema。按当前活动接入点设置而非改共享默认值，独立确认后检查下一请求（`stream-preview-product.mjs` 场景 `timem-aboutme`）。它只在支持私有工具通道的 Web Host 且系统启用时注入；使用现有接入点保存/广播，不热改目录。自定义 Chat 的 `requirements.wire` 优先于为单一网关新增 provider。验收要跑未入目录的模型，验证关闭档删字段和续轮身份隔离；见 `docs/model-endpoint-architecture.md`。
- Skill 索引每行一个 `[名称, 简介, 路径]` JSON 数组，简介前 160 字符，普通索引最多 12 KiB，另外附固定内置条目。正文按需 `readfile`，后续引用相对 Skill 定位。
- Skill 管理和分享只保存配置，新 Turn 才刷新已启用索引；同 Turn 续跑不因此刷新，显式换 CWD 另行校验。旧预览 ID 拒绝改动或删除的外部文件，但普通 `readfile` 不锁定已预览版本。见 `skill_library::skill_changes_follow_turn_boundaries_and_require_review_of_changed_files`。
- 内置 Skill 默认对所有 Agent 启用，只跟随 MEM 的系统设置；旧 Agent 单独开关忽略，旧系统关闭状态保留。创建 Agent 只冻结普通 Skill 模板。
- 普通模板修改不追改已建会话。显式 `apply_all` 按模板 revision 校验，Host 选目标，只覆盖普通用户级选择并保留项目与自定义项。
- MCP 服务定义由 MEM 共享，定义是否可用、默认是否开启、是否连接是三个不同维度。新 Web 会话 `mcp_selection_customized=false` 时跟随默认。
- 首次实际修改 MCP（包括关完）保存独立选择；旧记录缺少标记按独立处理。只查看不改变跟随状态，默认服务连接失败不阻塞发问。
- 同组分享是一次合并、不持续同步；Skill 保留已有同名决定，MCP 只补可用缺项。操作结果直回和变更通知分开，见 [api_overview.md §有序事件]。

Related: [data_model.md §空间与配置] [api_overview.md §有序事件] [testing.md §Web 验收]

## §绘图
- Markdown 的静态提示建议按需用图表帮助理解：简单图直接用闭合的 `mermaid` 围栏，复杂表达可选用 `resident_skills` 中列出的相关 Skill（如有）。纯文本和未指定格式不加此提示。
- 提示提及索引不等于已注入索引。不开 Skill 也能直接展示 Mermaid；不要在 System 写死启用状态、Skill 正文或 CLI 用法。
- 内置原文 `resources/capabilities/skills/timem_diagram/SKILL.md`；启用时按 `timem://skills/timem_diagram/SKILL.md` 加载，详见 `core/agent/src/skills/builtin.rs`。
- 直接围栏不生成产物 ID。需要验证或选择版本时，按 Skill 的 `diagram draw` → 检查草稿 → `diagram publish` 操作；重复发布会再次展示，回执不明先读状态。
- `readfile` 读 `timem://artifacts/<id>` 返回本会话的 Mermaid/SVG 文本与状态，只有已发布项有 `reference`。读取旧图件不依赖当前是否启用 Skill。
- 工作图示汇总是产品行为，定位 `applications/timem/src/server/work_diagrams.rs` 与 `interfaces/web/src/turn_diagrams.tsx`；不把汇总规则塞进提示或工具。

Related: [data_model.md §图件存储] [testing.md §协议验收] [troubleshooting.md §图示滚动] [project_structure.md §启动路径]

---
*Updated: 2026-12-25 | Reason: 区分固定搜索建议与 Skills/MCP 配置；补充内置 Skill 旧格式迁移规则（缺失≠关闭，仅对当时已存在的内置成立）；补充 timem-aboutme 重键规则；补充上下文组成旁路估算归属与压缩阈值隔离、chip 临时态判定*
