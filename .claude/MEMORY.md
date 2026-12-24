# MEMORY.md — TimemAi Index
<!-- Hard limit: 200 lines | Warning at 180 | Last updated: 2026-12-24 -->

这是仓库开发知识索引，路径和命令以仓库根为基准。先定位问题，再读相关章节，不整库加载。
规则以 [AGENTS.md](../AGENTS.md) 和目标 `module_boundary.md` 为准；实现现状用源码、行为测试和对应版本核实。

## §CRITICAL ACCESS
- 默认 `timem` 只在本机提供 Web；`timem attach` 连接既有 Web Host，独立 `--shell` 不能与其同时占用同一 MEM。
- 运行时 MEM 与 `.claude/` 无关。验证只用专用绝对目录 `--space`，不用真实会话、凭据或私有接入点做样本。
- `--public` 会向外监听，远程访问需要凭据。不要粘贴访问地址、密钥或原始快照。见 [hardware_ops.md §启动与访问]。

## §KNOWLEDGE MAP
<!-- 扫关键信息 → Grep "^## §章节名" → 按行范围读 → 沿 Related 跳转 -->
| 主题 | 文件 | 关键信息 |
|---|---|---|
| 仓库入口 | [project_structure.md](claude_docs/project_structure.md) | 8 个 Rust 包、一个 `timem`；`dispatch_mode` 分流 Web、Shell、attach、diagram；团队折叠与拖拽仅处理可见成员 |
| 构建与产物 | [build_system.md](claude_docs/build_system.md) | rustc 与 Cargo 均 ≥ 1.89.0；pnpm 生成受控 `dist`，Cargo 嵌入界面和绘图 worker |
| 运行与部署 | [hardware_ops.md](claude_docs/hardware_ops.md) | 单 MEM 独占、隔离启动、Shell 配置优先级、平台安装、作业树配额与升级 |
| 架构与所有权 | [architecture.md](claude_docs/architecture.md) | Core 掌管 Turn；已发 `PromptCut` 才证明消费，未消费任务转 Session FIFO；子任务不结束主轮；产品显示 Agent，内部保留 Session |
| API 与投递 | [api_overview.md](claude_docs/api_overview.md) | `/ws` 上 `hello` 定基线、语义事件有序、缺口重连；ACK 不替代投影；外部 Agent API 复用 WebUI 授权和 Host 准入 |
| 数据与恢复 | [data_model.md](claude_docs/data_model.md) | 会话元数据、历史、模型上下文分存；重启不自动重发，SQLite 图源按会话隔离 |
| Prompt 与能力 | [prompt_skills.md](claude_docs/prompt_skills.md) | 常驻索引不含正文；会话创建时快照 Skill，未定制的 MCP 选择跟随默认；简单图用 Mermaid，复杂表达可选相关 Skill；self-modify 是自我修改的按需 Skill 入口（原 make-ep，旧 URI 别名），以接入点 JSON 配置网关，不增 provider；会话 System 后缀在模板替换后追加 |
| 测试与验收 | [testing.md](claude_docs/testing.md) | Host 单测选 `--lib`，接入点跑 `endpoint_acceptance`，Vitest、真实 Chrome 和性能分开验证 |
| 排错经验 | [troubleshooting.md](claude_docs/troubleshooting.md) | 团队树测 SVG 笔画、实际交互高度与背景间隙；浮层检测用真实鼠标；Windows `cfg` 遮蔽触发 `-D warnings`；Windows `canonicalize()` 产生 verbatim 路径导致 Path 比较失败；PowerShell 管道 `$OutputEncoding` 叠加产生多个 BOM 泄入 `timem diagram draw` stdin（需循环剥）；macOS 高负载下后台 job 收敛 deadline 需按 job 数给预算；Web 帧事件队列 `shift()` 排空是 O(n²)（已改读游标）；macos-latest 无容量时被平台 cancelled 用 `gh run rerun --failed`；浏览器验收模拟“快速”操作不要逐 await CDP 往返或固定帧数（慢 runner 会超过产品宽限期/防抖）；column 容器加 `flex-wrap` 导致系统注入长正文横向多列溢出；Web 1px 边半像素四类根因（无单位 line-height 小数传导/collapse 平分/行内 em 内衬/文字按钮固有宽）与双前缀 `:root[data-theme="light"] :root[...]` 死选择器；Web 审批卡被 `workStreamVisible` 门控藏起来（外层放行内层再拦、半实现 state、脚本化 host 验收、`event_seq` 必须接 cursor）；OpenAI 原生 compaction 能力只能探测（200≠支持，trigger 走 `/responses`，`/responses/compact` 在 CLI 代理上游 404）、新 prompt slice kind 必须登记 `prompt_type_hint` 否则落盘丢类型、二次压缩继承 covered、按 E0063 定位批量补结构体字段；发布前核对远端 CI 历史 |

## §SEARCH STRATEGY
1. 已知主题：从上表选文件，`rg -n '^## §' .claude/claude_docs/architecture.md` 列标题；按匹配行读本节（通常 30–50 行以内）。
2. 只有关键词：`rg -n -F 'PromptCut' .claude/claude_docs/`。从命中处找到所属章节，先读本节，再看末尾 `Related:`。
3. 例：补充输入是否进入本轮？先读 [architecture.md §Turn 与输入]，再查 [data_model.md §恢复与保留]，验证走 [testing.md §专项门禁]。
4. 若记忆与当前行为不符，查主题中的源码符号、测试与 `git log -n 5 -- <path>`，更正旧结论，不保留相互矛盾的版本。

## §CURRENT WORK CONTEXT
<!-- Max 3 entries. Prepend new, delete oldest. -->
- 2026-12-24：外部 Agent API、可分发 Skill 与飞书长连接示例已通过模拟网关联调；租户实际收发待验。见 [api_overview.md §外部 Agent 与聊天网关]。
- 2026-12-24：最近列表的团队关系用一条 SVG 路径呈现。调整间距、图标或折叠操作时联跑 `team-e2e`、`team-mail` 和 `global-title-tip-scroll`，见 [troubleshooting.md §会话栏团队控件：菜单 16px 默认字号、折叠按钮两行换行]。
- 2026-12-23：OpenAI 原生 compaction（Core 执行策略 + Host 探测/持久化 + Web 端点开关）已实现、门禁绿、未提交待验收；要点见 [troubleshooting.md §OpenAI 原生 compaction]，契约见 `docs/model-endpoint-architecture.md §原生上下文压缩`。

## §WRITE RULES
1. 只记可复用、已核实且不容易从代码直接推导的结论。先查重，再补充前提、原因、操作和验证方式；不抄整篇文档或会话日志。
2. 已有主题 <400 行：原节更正或在尾注前追加。独立新主题超过 20 行才另建 `.claude/claude_docs/<topic>.md` 并登记上表，短内容并入最近主题。
3. 400–600 行：文件顶部加警告，下次新增时拆分低优先级章节；超过 600 行：先归档为 `.claude/claude_docs/archive/<topic>_YYYYMMDD.md`，再精简重建并修复引用。
4. 新文件沿用已有格式：Topic/Created/Updated、Size、5–10 行 `§Quick Reference`、`Related files:`、稳定的 `## §章节名`、`Related:` 与更新尾注。优先控制在 50–150 行。
5. 每次写后更新文件日期、行数、尾注原因和索引日期；核对 §KNOWLEDGE MAP，一主题一行，写核心事实，不罗列章节名。索引到 180 行就精简，绝不超过 200 行。
6. 新章节核对双向 `Related:`，引用格式示例 `[architecture.md §职责边界]`。改名前全局 `rg -n -F '§旧名' .claude/` 并同步所有引用；高频入口尽量不超过 3 跳。
7. 会话结束时更新 §CURRENT WORK CONTEXT，最新在前，最多 3 条。只留下一步仍有用的状态，不保留个人信息、对话、临时目录或无效历史。
8. 凭据只记安全配置入口或用户本机受保护的引用，不存任何真实值。禁止写入真实用户路径、私有事实、内部 URL、日志、访问令牌和会话数据。
