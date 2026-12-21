# MEMORY.md — TimemAi Index
<!-- Hard limit: 200 lines | Warning at 180 | Last updated: 2026-12-21 -->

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
| 仓库入口 | [project_structure.md](claude_docs/project_structure.md) | 8 个 Rust 包、一个 `timem`；`dispatch_mode` 分流 Web、Shell、attach、diagram |
| 构建与产物 | [build_system.md](claude_docs/build_system.md) | rustc 与 Cargo 均 ≥ 1.89.0；pnpm 生成受控 `dist`，Cargo 嵌入界面和绘图 worker |
| 运行与部署 | [hardware_ops.md](claude_docs/hardware_ops.md) | 单 MEM 独占、隔离启动、Shell 配置优先级、平台安装、作业树配额与升级 |
| 架构与所有权 | [architecture.md](claude_docs/architecture.md) | Core 掌管 Turn；已发 `PromptCut` 才证明消费，未消费任务转 Session FIFO；子任务不结束主轮 |
| API 与投递 | [api_overview.md](claude_docs/api_overview.md) | `/ws` 上 `hello` 定基线、语义事件有序、缺口重连；ACK 与请求直回不替代投影 |
| 数据与恢复 | [data_model.md](claude_docs/data_model.md) | 会话元数据、历史、模型上下文分存；重启不自动重发，SQLite 图源按会话隔离 |
| Prompt 与能力 | [prompt_skills.md](claude_docs/prompt_skills.md) | 常驻索引不含正文；会话创建时快照 Skill，未定制的 MCP 选择跟随默认；简单图用 Mermaid，复杂表达可选相关 Skill；工具与模型目录 |
| 测试与验收 | [testing.md](claude_docs/testing.md) | Host 单测选 `--lib`，接入点跑 `endpoint_acceptance`，Vitest、真实 Chrome 和性能分开验证 |
| 排错经验 | [troubleshooting.md](claude_docs/troubleshooting.md) | 按症状定位有版本依据的根因、修复边界与最小回归命令 |

## §SEARCH STRATEGY
1. 已知主题：从上表选文件，`rg -n '^## §' .claude/claude_docs/architecture.md` 列标题；按匹配行读本节（通常 30–50 行以内）。
2. 只有关键词：`rg -n -F 'PromptCut' .claude/claude_docs/`。从命中处找到所属章节，先读本节，再看末尾 `Related:`。
3. 例：补充输入是否进入本轮？先读 [architecture.md §Turn 与输入]，再查 [data_model.md §恢复与保留]，验证走 [testing.md §专项门禁]。
4. 若记忆与当前行为不符，查主题中的源码符号、测试与 `git log -n 5 -- <path>`，更正旧结论，不保留相互矛盾的版本。

## §CURRENT WORK CONTEXT
<!-- Max 3 entries. Prepend new, delete oldest. -->
- 2026-12-21：Markdown 绘图提示强调按需帮助理解，与动态 Skill 索引分开维护。调整时检查无 Skill、已启用、纯文本和未指定格式，见 [prompt_skills.md §绘图]。
- 2026-12-21：安装器按本次构建选用兼容工具链，不切换已有默认值。手动构建仍须检查当前版本，见 [build_system.md §工具链]。

## §WRITE RULES
1. 只记可复用、已核实且不容易从代码直接推导的结论。先查重，再补充前提、原因、操作和验证方式；不抄整篇文档或会话日志。
2. 已有主题 <400 行：原节更正或在尾注前追加。独立新主题超过 20 行才另建 `.claude/claude_docs/<topic>.md` 并登记上表，短内容并入最近主题。
3. 400–600 行：文件顶部加警告，下次新增时拆分低优先级章节；超过 600 行：先归档为 `.claude/claude_docs/archive/<topic>_YYYYMMDD.md`，再精简重建并修复引用。
4. 新文件沿用已有格式：Topic/Created/Updated、Size、5–10 行 `§Quick Reference`、`Related files:`、稳定的 `## §章节名`、`Related:` 与更新尾注。优先控制在 50–150 行。
5. 每次写后更新文件日期、行数、尾注原因和索引日期；核对 §KNOWLEDGE MAP，一主题一行，写核心事实，不罗列章节名。索引到 180 行就精简，绝不超过 200 行。
6. 新章节核对双向 `Related:`，引用格式示例 `[architecture.md §职责边界]`。改名前全局 `rg -n -F '§旧名' .claude/` 并同步所有引用；高频入口尽量不超过 3 跳。
7. 会话结束时更新 §CURRENT WORK CONTEXT，最新在前，最多 3 条。只留下一步仍有用的状态，不保留个人信息、对话、临时目录或无效历史。
8. 凭据只记安全配置入口或用户本机受保护的引用，不存任何真实值。禁止写入真实用户路径、私有事实、内部 URL、日志、访问令牌和会话数据。
