# 排错记录：症状、证据与回归边界
<!-- Topic: troubleshooting | Created: 2026-12-21 | Updated: 2026-12-21 -->
<!-- Size: ~58 lines | Archive at: 600 lines -->

## §Quick Reference
- 先记录失败目标、实际命中数、二进制来源及复现条件；只保留脱敏证据。历史案例按提交定位，不预设当前仍有同一缺陷。
- 页面没变先查 Web → dist → Host 构建顺序；Host 测试没跑先区分 `--lib` 与 `--bin`。
- `artifact_store_failure` 查 SQLite 路径分量，不要为了兼容祖先链接放开数据库文件链接。
- 滚动跳动同时看 `scrollHeight` 与 `LayoutDuration`，不只看 FPS 或绘图耗时。
- TTFT 曲线窗口与统计样本不同；先验数值，再看 i18n 与断言是否错位。
- 实例占用、进程归属或能力不明时停止危险操作，不删活动锁、不同步重用旧 PID。

Related files: [testing.md §专项门禁] [build_system.md §构建顺序] [hardware_ops.md §作业治理]

## §构建与验收
- **页面仍是旧版本**：`build.rs` 读取的是已有 `dist`，不是 TS 源码。先核实 `git status --short -- interfaces/web/dist` 和实际运行路径，再重建前端、Host，使用隔离实例验证。
- **找不到图示程序或发现多份**：定位 `applications/timem/build.rs` 的 `diagram_program`。确认正式构建中只有一个 `mermaid.worker-*.js`，不要靠手工删除受控块消除报错。
- **Host 行为没测到**：`--bin timem` 不含 `server::tests`。用 `cargo test -p timem --lib --locked -- --list` 确认实际名称，再指定过滤器。
- **产品浏览器场景无法启动**：区分二进制缺失、18987 端口冲突、浏览器不可用与断言失败；检查 `TIMEM_STREAM_TEST_BINARY` 是否仍指向另一份构建。
- **静态快照绿但 Markdown 不符**：静态展开默认不走指定 Markdown 分支。对照 `prompt_render_tests.rs` 的格式组合和产品首请求，不用索引名称的全文出现次数判断重复注入。

Related: [build_system.md §构建顺序] [testing.md §Rust 定位] [testing.md §协议验收]

## §图件路径
- **案例 `07415c22`**：合法 MEM 通过链接祖先到达时无法打开 `artifacts.sqlite`。macOS 的临时目录是典型场景。
- **原因**：`SQLITE_OPEN_NOFOLLOW` 能因任一路径分量为软链接而拒绝打开，并不只检查文件末段。
- **保留的修复边界**：先检查 `sessions` 与具体会话是实际目录，规范化会话目录，再拼数据库文件名。检查文件类型并保留 `NOFOLLOW`，不直接解析数据库链接。
- **回归**：`cargo test -p agent_core --lib --locked diagram_store_rejects_nothing`；再检查 `diagram_drafts_readback_and_publications_are_session_scoped`。不要用真实用户 MEM 做链接实验。

Related: [data_model.md §图件存储] [prompt_skills.md §绘图]

## §图示滚动
- **案例 `d415bde4`**：图示进出可见区导致 DOM 替换，聊天高度改变或反复触发导航锚点测量，表现为滚动抖动。
- **布局**：`interfaces/web/src/styles.css` 的 `.diagram-slot` 预留尺寸并严格隔离布局，绘制内容在槽内绝对定位。懒加载与释放不应改变外部流高度。
- **失效条件**：`timeline_navigation_work.ts` 仅过滤全部属于图示槽内部的变更。正文变化、整个槽增删、混合批次和尺寸变化仍需响应。
- **时序**：检查 `diagram_visibility.ts` 与 `mermaid_diagram.tsx` 的短暂可见等待和延迟释放，不要用永久持有所有离屏 DOM 解决闪动。
- **复现**：`DIAGRAM_BENCH=1 pnpm --dir interfaces/web exec node tests/browser/stream-preview-acceptance.mjs`；对照 `tests/browser/diagram-viewport.mjs` 的滚动路径、聊天高度与布局成本。

Related: [testing.md §专项门禁] [prompt_skills.md §绘图]

## §指标断言
- **遥测迁移 `8a7f8863`**：`applications/timem/src/server/session_model_telemetry.rs` 从保留的完整 `worker_activity` 折叠统计，不只用页面里已加载的事件。
- TTFT 均值与总体标准差按有效历史样本算，曲线仅取近 15 个，当前值看最近样本。对照 `interfaces/web/src/session_insights.tsx` 的 `telemetry` 和 `pulse`。
- **在 `07415c22` 的对照**：16 样本夹具均值 0.27s、当前 0.42s、总体标准差 ±0.09s。仅取最后 15 个会误算均值为 0.28s。
- 当数值正确而验收仍失败，比较 `interfaces/web/tests/browser/session-insights-acceptance.mjs` 与 `interfaces/web/src/i18n/strings.{en,zh}.ts` 的 `ttftSummary`。该版本文案新增 `σ`，旧断言仍匹配不带 `σ` 的连续文本。
- 独立复核：`pnpm --dir interfaces/web exec node tests/browser/session-insights-acceptance.mjs`。同时保留样本范围、数值和双语事实约束，不靠删断言通过。

Related: [api_overview.md §有序事件] [testing.md §Web 验收]

## §实例与作业
- **MEM 被占用**：先分辨是要 `attach` 还是新开独立实例。前者连接已有 Web，后者换绝对 `--space`；禁止删除活动锁或把项目根当 MEM。
- **Linux 程序能跑但 CI 预检失败**：产品可报告降级，`scripts/ci.sh` 明确要求可写的委派子树。核对当前进程的实际 cgroup，不按固定机器目录推断。
- **历史 PID 仍存在**：重启后不据旧 PID 恢复作业。Job 成员关系、进程退出码所有权、系统回收是三件事；聚合域不能证明单一作业的身份。

Related: [hardware_ops.md §作业治理] [hardware_ops.md §升级与诊断] [data_model.md §空间与配置]

---
*Updated: 2026-12-21 | Reason: Created by /init1*
