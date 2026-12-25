# 验证路径与测试选择
<!-- Topic: testing | Created: 2026-12-21 | Updated: 2026-12-21 -->
<!-- Size: ~60 lines | Archive at: 600 lines -->

## §Quick Reference
- 策略 `docs/test-strategy.md`；登记 `docs/feature-test-management.md`；浏览器矩阵 `docs/web-ui-feature-test-matrix.md`。
- 先按真实边界跑窄用例，核实命中数；再扩大到改动模块。`0 passed` 并不表示目标用例通过。
- Rust 全量 `cargo test --workspace --locked -- --test-threads=1`；Host 单测目标为 `-p timem --lib`。
- Web `pnpm --dir interfaces/web test`；真实 Chrome `pnpm --dir interfaces/web test:browser`；性能另跑。
- 格式 `cargo fmt --all -- --check`，静态检查 `scripts/clippy_check.sh`，差异 `git diff --check`。
- 权威完整门禁 `scripts/ci.sh`。如有缺项，报告未跑项、原因和剩余风险。

Related files: [build_system.md §构建顺序] [project_structure.md §资料优先级] [troubleshooting.md §构建与验收]

## §Rust 定位
- 测试主体通常在各包 `tests/`。`tests/unit` 中很多文件由 `src` 下 `#[path]` 作为库单测引入，不能按文件名一律猜 `--test`。
- 例如 `applications/timem/src/server.rs` 引入 `applications/timem/tests/unit/web_host_tests.rs`，先 `cargo test -p timem --lib --locked -- --list` 查完整名。
- `cargo test -p timem --lib --locked server::tests:: -- --test-threads=1` 覆盖 Host 分支；Worker 用 `cargo test -p timem_session --lib --locked -- --test-threads=1`。
- 契约变更同时验证 Core 与消费端，如命令路由对照 [api_overview.md §HTTP 路由]，决策回送对照 [architecture.md §Worker 与决策]。
- 断言可观察结果、拒绝边界、时序不变量和算法，不用源码字符串或用例命名代替行为。竞态覆盖正常、重复、延迟和取消路径。

Related: [architecture.md §Worker 与决策] [api_overview.md §HTTP 路由] [project_structure.md §资料优先级]

## §协议验收
| 改动 | 聚焦命令 |
|---|---|
| Prompt 组装与格式 | `cargo test -p agent_core --lib --locked prompt_render::tests` |
| 常驻区稳定性、压缩 | `cargo test -p agent_core --lib --locked resident_` |
| Skill 发现、默认、版本 | `cargo test -p agent_core --test skill_library --locked` |
| Provider、模型、profile | `cargo test -p agent_core --lib endpoint_acceptance` |
| 静态提示 | `scripts/update_static_prompt_snapshot.sh --check` |

- 静态展开按协议检查，不替代 Markdown / 纯文本 / 未指定格式的分支测试。`resident_skills` 静态说明可出现，但有效动态索引最多一份，空则省略。
- 接入点矩阵实现 `core/agent/tests/unit/endpoint_acceptance_tests.rs`。普通、流式、原生工具、并行、压缩关键请求、工具续轮及各推理档位都要过请求构造与校验。
- 离线请求矩阵不是供应商已在线响应的证明。核对对应 `scripts/validate_*_model_catalog.py` 与 `docs/provider-model-descriptor.md` 第 11 节，不加单厂商豁免。

Related: [prompt_skills.md §上下文装配] [prompt_skills.md §模型与工具] [prompt_skills.md §绘图]

## §Web 验收
- `pnpm --dir interfaces/web exec vitest run tests/event_cursor.test.ts tests/wire_delivery.test.ts` 检查事件分类和游标；连接缺口另做真实重连验证。
- `pnpm --dir interfaces/web test` 排除了性能用例。`test:browser` 编排见 `interfaces/web/package.json`；流式场景由 `interfaces/web/tests/browser/stream-preview-suite.mjs` 细分。
- 产品场景先按 [build_system.md §构建顺序] 生成 Host。`stream-preview-product.mjs` 默认 `target/debug/timem`，可用 `TIMEM_STREAM_TEST_BINARY` 显式选择。
- 正常场景：`STREAM_PREVIEW_PROTOCOL=native STREAM_PREVIEW_SCENARIO=normal pnpm --dir interfaces/web exec node tests/browser/stream-preview-product.mjs`。
- 绘图场景把 `normal` 改为 `diagram`。脚本使用隔离 MEM 和固定 18987 端口，串行执行，不与已有实例争端口；`skills-product.mjs` 是被调用的辅助模块。
- 验证组合考虑空配置、重启、关闭、断线和旧 Host 兼容性。文案变化同时核对各语言和语义值，参见 [troubleshooting.md §指标断言]。

Related: [api_overview.md §有序事件] [prompt_skills.md §Skill 与 MCP] [troubleshooting.md §指标断言] [architecture.md §客户端状态]

## §专项门禁
- 架构：`python3 scripts/architecture_guard.py --self-test`、`scripts/module_boundary_check.sh`。测试登记：`scripts/test_contract_check.sh`、`python3 scripts/web_ui_matrix_check.py`。
- 能力与身份：`scripts/self_capability_check.sh`。跨 Host 恢复和 Web 生命周期分别看 `scripts/cross_host_resume_smoke.sh`、`scripts/web_runtime_lifecycle_smoke.sh`。
- 并发：`scripts/turn_concurrency_stress.sh` 默认 300 次，记录 seed；聚焦 Core/Worker 的 PromptCut 与终态所有权，不替代 Host FIFO 或浏览器延迟测试。
- 热路径：`scripts/performance_guard.sh` 包含 Rust release、Web 性能、历史恢复、图示与多会话 CPU 场景。浏览器指标含义见 `docs/web-performance-tracing.md`。
- Linux 全门禁预检要求当前 cgroup v2 子树已委派且可写。产品可能降级运行不代表 CI 能通过；不要跳过预检伪造全绿。
- 非代码资料变更检查事实、相对路径、链接、未跟踪文件、隐私及差异；只通过守卫不能推断产品行为已验收。

Related: [architecture.md §Turn 与输入] [hardware_ops.md §作业治理] [troubleshooting.md §图示滚动] [data_model.md §恢复与保留]

---
*Updated: 2026-12-21 | Reason: Created by /init1*
