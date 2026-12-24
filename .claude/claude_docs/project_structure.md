# TimemAi 仓库与代码入口
<!-- Topic: project_structure | Created: 2026-12-21 | Updated: 2026-12-24 -->
<!-- Size: ~60 lines | Archive at: 600 lines -->

## §Quick Reference
- 工作区根 `Cargo.toml` 列 8 个 Rust 包；`interfaces/web` 另用 pnpm 管理。
- 唯一产品包和可执行文件都叫 `timem`，入口 `applications/timem/src/main.rs`。
- 查归属先读 `AGENTS.md` 与目标目录 `module_boundary.md`；布局图见 `docs/semantic-project-layout.md`。
- 找服务端分支：`rg -n 'enum (ClientCommand|WireEvent)|fn handle_command_with_id' applications/timem/src/server.rs`。
- 找浏览器消费端：`rg -n 'receiveWireEvent|classifyEventSequence' interfaces/web/src/main.tsx`。
- 查实际依赖：`cargo tree --locked -p timem --depth 1`；包名不等于历史目录名。

Related files: [architecture.md §职责边界] [build_system.md §构建顺序] [api_overview.md §命令与限额]

## §目录与包
| 路径 | Cargo 包 | 优先查找 |
|---|---|---|
| `core/agent` | `agent_core` | 模型循环、Prompt、能力执行、Turn、落盘规则 |
| `core/session` | `timem_session` | Context、Worker 运行和 Session 用例 |
| `core/ui_contract` | `timem_ui_contract` | 中立命令、投影、偏好、消息 FIFO 类型 |
| `core/platform` | `timem_platform` | 进程、文件及各 OS 实现 |
| `bridges/in_process` | `timem_in_process` | 同进程的类型化调用与回调 |
| `bridges/http_websocket` | `timem_http_websocket` | 浏览器路由与传输适配 |
| `interfaces/shell` | `timem_shell` | TTY、流式展示、终端附接 |
| `applications/timem` | `timem` | 模式选择、产品装配、Web Host |

Web 的 TypeScript/React 源码在 `interfaces/web/src`，受版本控制的 `dist` 由产品内嵌。
不另建 `timem_web` 包；`core/platform` 不是 `core/agent` 的子目录。

Related: [architecture.md §职责边界] [build_system.md §交付物]

## §启动路径
- `main.rs` → `applications/timem/src/lib.rs` 的 `dispatch_mode`。先看首参数 `attach` / `diagram`，再区分 `--shell` 与默认 Web。
- 默认 Web：`applications/timem/src/server.rs` 查 `build_router`、`WebSession`、`restore_stored_session`。按符号读，不要整文件加载。
- `--shell`：`interfaces/shell/src/app.rs`、`stream_ui.rs` 和 `observation.rs`；同进程调用从 `bridges/in_process/src/lib.rs` 追踪。
- `attach`：`interfaces/shell/src/attach.rs` 发现既有 Web Host，通过只读列表与 WS 附接；不会把 Session 转交给终端。
- `diagram`：命令行绘图入口与 Markdown 内联渲染是不同路径，见 [prompt_skills.md §绘图]。

Related: [hardware_ops.md §启动与访问] [api_overview.md §HTTP 路由] [prompt_skills.md §绘图]

## §按改动定位
- 输入或停止：`core/agent/src/turn_state.rs`、`session_runtime.rs` → `core/session/src/message_queue.rs`；再看 Host 投影与 UI 消费。
- 模型请求：在 `core/agent/src` 依次区分 `model_catalog.rs`、`model_payload.rs`、`model_transport.rs`、`model_stream.rs` 和 `model_api.rs`。
- 工具：先找 `resources/capabilities/tools/registry.rs` 与同名清单/实现；不要把参数处理塞进模型循环。
- Host 子功能：在 `applications/timem/src/server/` 查 `skills.rs`、`file_preview/`、`work_diagrams.rs`、`mem_maintenance.rs`、`self_upgrade.rs`。
- 浏览器：`protocol.ts` 定义线类型，`view_model.ts` 组织展示，`markdown_render.tsx` 渲染正文，`i18n/` 管文案。
- 团队侧栏：`session_navigation.ts` 根据 Host 投影组织顺序；`main.tsx` 分别保存整组折叠与成员预览，仅影响界面。成员渲染与拖拽共用可见成员选择逻辑；折叠不改变选中 Agent 或团队关系。验收入口是 `team-e2e-acceptance.mjs`。
- OS 差异：`core/platform/src/api.rs` 对照 `linux.rs`、`macos.rs`、`windows/`；进程作业看 `process_job.rs`。

Related: [architecture.md §Turn 与输入] [prompt_skills.md §模型与工具] [data_model.md §会话落盘]

## §资料优先级
- `AGENTS.md` 是全仓合同；模块边界说明归属，`docs/README.md` 索引专题，`docs/development.md` 给出开发流程。
- 设计稿与现状分开读：例如 `docs/turn-state-projection-architecture.md` 里的迁移方案要对照实现和行为测试，不据此推断已全部落地。
- `docs/feature-test-management.md` 查功能登记；实体测试通常在对应 crate 的 `tests/` 与 `interfaces/web/tests/`，不要仅搜根 `tests/`。
- 改动前查 `git status --short` 和 `git log -n 5 -- <path>`；路径未变不代表契约未变。

Related: [testing.md §Rust 定位] [testing.md §Web 验收]

---
*Updated: 2026-12-24 | Reason: 增补团队侧栏折叠与拖拽的展示边界*
