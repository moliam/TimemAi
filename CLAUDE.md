# CLAUDE.md — TimemAi

## 项目概述
TimemAi 是本地优先的 AI Agent。Rust 工作区只交付一个 `timem`，默认运行内嵌的 React Web 界面，`--shell` 选择终端，`attach` 连接已有 Web Host。

先读仓库契约 [AGENTS.md](AGENTS.md)，进入模块再读该目录 `module_boundary.md`。本文件是导航和工作习惯，不替代契约。
## 文档导航
- 外部协作从[开发 Agent 任务地图](docs/contributor-agent-guide.md)进入；不要求具备维护者的本地记忆或历史对话。
- 从[文档总览](docs/README.md)定位现行文档。用户操作看[安装与配置](docs/install-and-configuration.md)，开发与验收看[开发验证](docs/development.md)和[测试策略](docs/test-strategy.md)。
- 归属和依赖看[项目布局](docs/semantic-project-layout.md)；状态与交互看[架构](docs/architecture.md)和[Core/UI 协议](docs/core-ui-topic-protocol.md)。
- 接入点看[模型接入点架构](docs/model-endpoint-architecture.md)，内置指引与用户 Skill 看[Skill 说明](docs/session-skills.md)。产品操作不能依赖源码或本地知识库。

`.claude/MEMORY.md` 是开发知识索引，不代替现行产品契约。各主题按需读取：

@.claude/MEMORY.md

## 开发与验证
- 动手前检查 `git status --short`、相关历史和调用方；保留已有修改，先明确归属、兼容边界和测试，再做最小完整改动。
- `Interface ↔ Bridge ↔ Core`：Core 掌管准入、取消、终态；Bridge 管投递；客户端按 Host 权威投影展示。ACK 不等于状态，不做跨重连重发队列。
- 应用入口 `applications/timem/src/main.rs`，Host 组装看 `applications/timem/src/server.rs`。先按符号定位，避免通读大文件。
- Rust：`cargo build --locked -p timem --bin timem`。先跑相关模块测试，全量 `cargo test --workspace --locked -- --test-threads=1`。
- Web：`pnpm --dir interfaces/web install --frozen-lockfile` → `pnpm --dir interfaces/web test` → `pnpm --dir interfaces/web build` → 重编 Host。源码变更须同步受控 `dist` 并说明差异。
- 行为变化同步测试、文档、相关守卫及生成资产；断言关键行为与不变量，不捆绑无关实现。模型目录改动必跑 `cargo test -p agent_core --lib endpoint_acceptance`。
- 检查 `git diff --check`，按改动运行格式和专项门禁。完整门禁 `scripts/ci.sh`，未跑或失败要说明原因和风险。未经要求不推送、打 tag 或发布。

## 行为准则
### 省Token
- 说话直接，精简而不丢信息。禁止用 `cat` 读取超过 100 行的文件；用 `rg -n`、`grep -C` 或 `tail` 定位，按行精读。
- 先查 `.claude/MEMORY.md` 的 §KNOWLEDGE MAP → Grep `§章节名` → Read 指定范围，再沿 `Related:` 跳转。不全量加载知识库。
- 深度思考仅用于复杂逻辑分析、代码重构。长问题解决后沉淀可复用经验，提醒用户“建议运行 /compact 省Token”。

### 卡住时（连续3次失败且没有有效进展）
1. 停下并告知用户“我卡住了，需要你介入”。
2. 等用户操作并回复“搞定了”或“Fixed”后继续。
3. 询问“关键操作和原理是什么？”，将有效经验写入对应主题。

## 记忆系统更新原则
有新且经验证的知识就主动更新，不重复记流水账，不写入密钥、私有信息或真实用户路径。

| 触发时机 | 更新内容 | 目标文件 |
|---|---|---|
| 修复 bug 或踩坑 | 根因、修复边界、回归方式 | `troubleshooting.md` |
| 确认新架构模式或约定 | 所有者、适用场景、不变量 | `architecture.md` |
| 构建或部署成功 | 新验证的命令、前置条件和差异 | `build_system.md` / `hardware_ops.md` |
| 用户纠正认知 | 用正确结论替换旧说法 | 对应主题 |
| 新功能或模块落地 | 入口、接口、依赖与测试 | `project_structure.md` 及相关主题 |
| 发现隐性依赖或配置 | 触发条件、优先级和配置位置 | 对应主题 |

按 `.claude/MEMORY.md` 的 §WRITE RULES 操作：查索引 → 定位章节精读 → 更正或追加 → 更新 `Updated`、关联引用和索引关键事实。
