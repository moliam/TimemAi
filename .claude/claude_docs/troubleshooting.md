# 排错记录：症状、证据与回归边界
<!-- Topic: troubleshooting | Created: 2026-12-21 | Updated: 2027-01-01 -->
<!-- Size: ~242 lines | Archive at: 600 lines -->

## §Quick Reference
- 先记录失败目标、实际命中数、二进制来源及复现条件；只保留脱敏证据。历史案例按提交定位，不预设当前仍有同一缺陷。
- 页面没变先查 Web → dist → Host 构建顺序；Host 测试没跑先区分 `--lib` 与 `--bin`。
- `artifact_store_failure` 查 SQLite 路径分量，不要为了兼容祖先链接放开数据库文件链接。
- 滚动跳动同时看 `scrollHeight` 与 `LayoutDuration`，不只看 FPS 或绘图耗时。
- TTFT 曲线窗口与统计样本不同；先验数值，再看 i18n 与断言是否错位。
- 实例占用、进程归属或能力不明时停止危险操作，不删活动锁、不同步重用旧 PID。
- 侧栏弹出层/菜单若渲染在带字号的按钮之外，`font: inherit` 会落到 16px 浏览器默认值：弹出层必须自带 `font-size/line-height`；只看几何与颜色的验收拦不住字号回归，用脚本化 host 读 `getComputedStyle().fontSize` 核对。

Related files: [testing.md §专项门禁] [build_system.md §构建顺序] [hardware_ops.md §作业治理]

## §构建与验收
- **固定提示超页**：静态快照脚本通过只证明包含所需指引；`fixed_prompt_guidance_fits_one_page_in_every_mode` 另按三种模式检查 4096 字节。新增 Guide 说明要同时过两道检查，不要放宽预算。
- **`turn_history_record_too_large`**：先按 Turn 内 offset 检查原始行字节数与 `edits` / `turn_edits` 合计，不要把单文件上限当成整页上限。Core 只在详情读取时为单条超页记录省略放不下的 diff；不可投影时 Host 返回定向失败，Web 保留预览。回归用 `session_store_tests turn_detail` 和 `RESTORE_BENCH=1`，确认后一页可达、无自动重试且原文件不变。
- **备用端显示了首选的推理档**：先按 ID 对照共享定义、`endpoint_reasoning_efforts`、历史 `reasoning_effort_override`，再看活动端与本轮投影。`runtime_profile.reasoning_effort` 仅代表活动配置，不是 Agent 全局默认；旧偏好可能已失效。用仓库外 `model_route_retry_loopback.mjs` 的 `defaults` 场景核对清除覆盖、同端重试、备用 HTTP 请求体和重连，不能只看 UI 标签。列表档位应按 ID 原样显示，Chrome 回归要精确比较可见档位段，不能转小写或用 `includes`：前者掩盖 `Xhigh`，后者会把 `xhigh` 误判为 `high`。
- **页面仍是旧版本**：`build.rs` 读取的是已有 `dist`，不是 TS 源码。先核实 `git status --short -- interfaces/web/dist` 和实际运行路径，再重建前端、Host，使用隔离实例验证。
- **找不到图示程序或发现多份**：定位 `applications/timem/build.rs` 的 `diagram_program`。确认正式构建中只有一个 `mermaid.worker-*.js`，不要靠手工删除受控块消除报错。
- **Host 行为没测到**：`--bin timem` 不含 `server::tests`。用 `cargo test -p timem --lib --locked -- --list` 确认实际名称，再指定过滤器。
- **产品浏览器场景无法启动**：区分二进制缺失、18987 端口冲突、浏览器不可用与断言失败；检查 `TIMEM_STREAM_TEST_BINARY` 是否仍指向另一份构建。
- **macOS 贴底脱钩**：输入区变高会单独缩小视口，时间线高度不一定变。`stay-follow-scroll-acceptance.mjs` 在改完布局的同一任务内派发迟到的 `scroll`，先验收无新消息时的贴底，再验证用户上翻后的保位。只观察内容或只扣除内容增长都不够。
- **飞书验收时序**：409 的冲突提示早于重新 GET 结束，切标签前等待加载完成；保存新探测的机器人时 `disabled` 可能只是 PUT 在途，按回执核对状态和重连操作（`external-access-acceptance.mjs`）。
- **静态快照绿但 Markdown 不符**：静态展开默认不走指定 Markdown 分支。对照 `prompt_render_tests.rs` 的格式组合和产品首请求，不用索引名称的全文出现次数判断重复注入。

Related: [build_system.md §构建顺序] [testing.md §Rust 定位] [testing.md §协议验收]
- **测试二进制 0 CPU、全线程 futex、无子进程、`--test-threads=1` 永不结束**：是 std Mutex 自死锁，不是在等子进程。`ptrace_scope=1` 下 gdb 不能附加非子进程，改用 `ps --ppid <cargo>` 找测试进程、`cat /proc/<pid>/task/*/comm` 看线程名定位模块，再 `<test-bin> <name> --test-threads=1` 配 `timeout 45` 逐测试定位。实例：`claim_recovery` 持 `bindings.lock()` 时在 `retain` 闭包调 `known()`，后者再次 `bindings.lock()`。规则：Runtime 表的每个方法都自己加锁，外层调用者不得跨调用持同表 guard；`retire`/`binding_failure` 一律先 `drop(bindings)` 再调。
- **Python 脚本 `include_str!` 编进二进制**：改了 `docs/agent-api/feishu_gateway.py` 必须 `cargo build -p timem --bin timem` 重建，否则 smoke 跑的是旧脚本（本轮 `main()` 缺 `import queue` 的 NameError 只在真实 managed 网关暴露）。`runpy` 加载的单元测试不跑 `main()`，入口函数的 NameError 要靠一个把 `main()` 驱动到主循环的测试（patch `consume`/`wait_for_binding`/`sys.stdin` token 帧）来抓，并临时删 import 验证该测试确实变红。
- **设置 PUT 的 `Option<bool>` 字段**：省略 = 不改（`update.general.or(saved)`），绝不能把 `None` 当值写入；上一版 `Requested::Unchanged => saved.clone()` 整体忽略顶层 flag、`List` 分支又把省略写成 `None`，两处同源。回归要双向（开/关）+ 省略 + 真实 PUT→GET→授权端点，单看函数返回值抓不到授权不生效。
- **"撤销释放 key" 与 supplement drain 竞态**：Core 只 `retain` 已登记 key 时，还在队列里的 supplement 之后会再登记占位。解法：Core 记住 Host 关闭的 key（有界、Turn 结束清空），`register` 命中拒绝；Host 只发给 owner worker（`ScopedRequest.worker`），不广播。
- **Python 测试时序依赖**：满队列测试要用"无限流 + 慢 handler"，有限流会被消费完永不触发；主循环在 stall 标志后可能只再处理极少事件，断言应为"连续前缀 + main 退出码"，不是"处理了 N 个"。
- **可空布尔字段的"继承"语义**：`Option<bool>` + `.or(saved)` 只能区分"省略/有值"，Web 的"继承"（显式 `null`）需要 `Option<Option<bool>>` + `present_option` 三态（省略=保留、null=写 None、bool=显式），否则 `.or` 会把 null 当省略吞掉。回归必须含 null 与省略两种对照，并走真实 PUT→GET→授权端点。
- **"关闭集合"绝不能淘汰**：用有界 Vec 记录 Host 关闭的 key 以阻止队列里的 supplement 之后登记，若满时淘汰最旧，被淘汰的 key 恰好可能在 drain 时复活。正确做法：满则 overflow，本 Turn 内拒绝一切新登记（fail-closed），Turn 结束重置。
- **串行 Turn 循环下 mock 模型的 hold**：模型 handler 对某个 key `await gate` 会挡住同一 Turn 的后续轮次，要让"稍后到达但立即可答"的请求先回，mock 必须在同一次调用里优先选可答的 key，再考虑 hold 的。Python 侧同理：制造"前 N 条永不终态"用每 slice 返回 pending，而非手工放行某一条。
- **队列字节预算的记账**：入队/出队必须用**同一份原始字节长度**（reader 读到的 `len(line.strip())`，随元素一起携带），绝不能一边加原始字节、一边减 `json.dumps` 重序列化长度（中文/紧凑分隔符会虚增或缩水，队列空也能假满）；两个线程改同一计数要加锁。满退出前先把已排队项处理完再退出，不遗弃已受理项。
- **"关闭标记"要消费而非累计**：阻止队列里 supplement 事后登记的 closed 集合，若只增不减会撞上界；撞上界后"全拒新登记"会让已受理的新请求不可答（评审人叫停）。正确做法：drain 命中标记即 `remove`（该 key 不会再登记），集合只含待 drain 的 key，天然有界。
- **Host 只在模型轮次间 drain supplement**：所以"N 条请求同轮全部待答"在当前架构下不可达（第一轮 hold 会让后面的堆在队列）。要证明同一 Turn，用累积 prompt（最后一轮含全部 N 条请求文本）+ 每轮 key 数单调不减；要证明乱序，mock 模型必须按预定义序列选 key，"第一个未答"实际就是受理序。
- **"转发撤销"要有分批硬界，不能单条 truncate 也不能无界 Vec**：Session 侧转发给 worker 的 Release 列表，单条 truncate 会丢不同 key（Host 撤销归还容量后累计可超一批）；无界 Vec 违反硬界原则。正确做法：每批 ≤ 受理上界（去重），最多 N 批（16×256=4096 可证上限），超则淘汰最旧批（极端情况 Core 仍拒绝回复）；无新 key 不发通知。
- **关闭标记只给"还会 drain"的 key**：已登记（已 drain）的 key 关闭时只移除、不入 closed 集，否则它永远占一个标记位、挤出真正待 drain 的 key。测试要用"多批交错（已登记/未登记混合）"而非"每次 close 立即 seen"。
- **队列字节预留顺序**：reader 必须**先锁内预留再加**、put 失败回滚；若 put 后才加，消费者可先扣成负数。
- **不要堆 waiter**：等后台 job 用单个前台 `while ps -p <pid>; do sleep 5; done`，不要再起第二个轮询（本轮又犯一次，被 signal 15 杀）。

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
- **发布教训（2026-12-21）**：此断裂曾让 `8a7f8863` 之后的每一次 push 在 ubuntu/macos 生产门禁失败，但本地未跑 `test:browser` 看不到。发布前先 `gh run list --branch 3.0 --limit 5` 看历史结论，再 `gh run view <id> --log-failed | grep -E 'FAIL|error'`。

Related: [api_overview.md §有序事件] [testing.md §Web 验收]

## §跨平台测试编译
- **症状**：GitHub `windows-latest` 的 `Rust check and tests` 报 `error: unused variable`，而 Linux 本地全绿。
- **根因**：`#[cfg(unix)]` 之后用 `#[cfg(windows)] let x = ...` 重新绑定同名变量时，首个 `let x` 在 Windows 目标上没有任何使用者；CI 以 `-D warnings` 编译测试，`rustc` 直接报错而非警告。
- **修复边界**：把仅 Unix 使用的绑定整体放进 `#[cfg(unix)]` 块表达式里（`let link = { ...; link };`），不改测试语义。
- **预防**：写平台分支测试时，让每个平台的 `let` 都在同一 `cfg` 下声明；本地 `cargo check --tests --target x86_64-pc-windows-msvc` 只能粗筛纯 Rust crate——工作区含 `ring`/`libsqlite3-sys`/`rquickjs-sys` 等 C 构建脚本，会因缺 MSVC `lib.exe` 失败，Windows 最终仍以远端 CI 为准。
- 案例：`9b831a7b`，`core/agent/tests/unit/lib_tests.rs` 的 `diagram_store_rejects_nothing_*`。
- **症状 2**：Windows 上 `assert_eq!(Path::new(&path), installed)` 失败，left 为 `\\?\C:\...\resources\skills\...\SKILL.md`，right 为 `C:\.../resources/skills/.../SKILL.md`。
- **根因 2**：测试夹具对临时目录 `canonicalize()`，Windows 返回带 `\\?\` 前缀的 verbatim 路径；经 `TIMEM_RESOURCES_DIR` 传给子进程后库侧 `to_str()` 原样输出，而测试用 `current_dir()` 拼出的普通路径比较，`Path::eq` 对 verbatim 前缀不相等。
- **修复边界 2**：夹具 `Fixture::new()` 仍 `canonicalize()`（macOS 临时目录在 `/var`→`/private/var` 符号链接后，`add_directory`/`remove_directory` 以 canonical 路径存取自定义根，不 canonical 会 `skill_directory_invalid`），但用 std 剥掉 `\\?\` verbatim 前缀；不引入 `dunce`、不改生产路径渲染。
- **预防 2**：跨平台测试夹具路径 = canonical 去 verbatim；生产对 Custom 根的 `path == canonicalize(path)` 严格比较是防符号链接替换的安全设计，不得为测试放宽。
- **症状 3 / 根因 3**：同一文件 `remove_directory(extra.parent())` 在 Windows 仍 `skill_directory_invalid`：`add_directory` 存入 `config.custom` 的是 `canonicalize()` 原值（Windows 含 `\\?\`），测试用自拼路径匹配不上。**修法**：用 catalog 回显的 `directory.path` 作为删除入参（UI 真实行为），不自拼；按目录名在多个 Custom 根里定位而非取第一个。案例 3：`823095b5`，同文件。
- **症状 4**：`windows-latest` 上 `diagram_cli_uses_current_session_for_parallel_approved_commands` 断言 `published_diagram.source == svg` 失败，left 开头多一个 `\u{feff}`（UTF-8 BOM）；Linux 本地全绿，上一次 run 同用例通过。
- **根因 4**：测试用 `'{svg}' | & 'timem' diagram draw svg` 经 PowerShell 管道喂 stdin；Windows PowerShell 按 `$OutputEncoding` 给原生子进程编码，runner 上为带 BOM 的 UTF8Encoding → BOM 进入产品 stdin 被当成内容存下。同一泄漏也会打到真实用户（Timem shell 走 `powershell.exe -Command`）。
- **修复边界 4**：产品侧 `cli.rs` 读入后 **循环** 剥离所有前导 BOM（第一版只剥一个，Windows 仍剩一个：命令级 `$OutputEncoding = UTF8Encoding($true)` 叠加 runner profile 自身的 BOM 编码 → stdin 两个 BOM）；测试侧 Unix 用 `printf '\xef\xbb\xbf\xef\xbb\xbf%s'` 注入两个 BOM 复现叠加场景（改回只剥一个即精确复现 CI 失败），Windows 把 `$OutputEncoding` 钉为 `UTF8Encoding($false)` 消除 runner 差异。
- **预防 4**：凡“经 shell 管道传文本给原生进程”的跨平台测试，不要把管道编码当受控输入；PowerShell `$OutputEncoding` 会随 profile/命令级设置叠加产生多个 BOM，产品侧对“传输层字符”要按类剥离而不是按计数。案例 4：`75ee16a2`（单剥，不足）→ `26387525`（循环剥，验证通过）。
- **症状 5**：`macos-15` 上 `shell_exec::tests::many_consumed_background_jobs_leave_no_index_growth` 报 `short background jobs did not drain`（32 个 `printf` 后台 job 5 秒内未收敛）；本地 0.6 秒、单核 `taskset -c 0` 也 0.6 秒。
- **根因 5**：每个后台 job = 一次 shell fork/exec + supervisor + 两个 drain 线程，且 supervisor 要等内核报告进程组为空才发布退出；高负载 macOS runner 上 32 个串行 spawn 超过固定 5 秒。不是产品缺陷（不变量“消费后索引不增长”未被触发），是测试时序假设过紧。
- **修复边界 5**：两个多 job 收敛测试的 deadline 改为 `5s + 250ms × job_count`（`convergence_budget`），不变量与快速失败语义不变。
- **预防 5**：多进程/多线程收敛类测试的 deadline 按 job 数量给预算，不要用固定秒数；本地用 `taskset -c 0` 可粗略模拟负载但无法替代远端 runner 的 fork 延迟。案例 5：`f0c6fd95`。
- **症状 6**：`ubuntu-latest` 性能守卫 `web_frame_queue_50000_events exceeded 1500ms: expected 2604ms`，同文件其它基准均 2–14ms（排除整体负载慢）；本地修复前 160ms、修复后 8ms。
- **根因 6**：`interfaces/web/src/frame_event_queue.ts` 的 `flush()` 用 `queue.shift()` 逐项出队，50k 元素按 24/批排空要搬移 ~n²/2 个元素（O(n²)），快机器上离预算仅 10 倍余量，慢 runner 必爆。生产里重流式事件突发时同样占用主线程。
- **修复边界 6**：改读游标 `head` + 已消费前缀超过存活尾部时一次 `splice` 摊还压缩；顺序、maxBatch、budgetMs、flush 调度、重入 enqueue 语义均不变。dist 需重建，JS 差异只有该函数（其余是 minifier 标识符重编号，CSS 不变）。
- **预防 6**：性能守卫“单个基准爆、其余正常”先怀疑算法复杂度而非负载；对比本地修复前后数值可定量确认。队列类热路径不要在循环里 `shift()`。案例 6：`7780b5fc`。
- **症状 7**：`macos-latest` job `conclusion=cancelled`、`runner_name` 空、`steps` 空、queued 15 分钟后取消——GitHub macOS runner 池无容量，平台取消，与代码无关。
- **处理 7**：其它 job 全绿时用 `gh run rerun <id> --failed` 只重跑该 job，不要重推。
- **症状 8**：`macos-15` 浏览器验收 `memo-tooltip-copy-acceptance` 报 `portal tooltip survives the gap crossing and the grace period`；计数 `bLeave:1, tEnter:0`，最后命中 composer。
- **根因 8**：`glide` 对每个 CDP `Input.dispatchMouseEvent` 逐个 `await` 再 `sleep(25)`；慢 runner 每次往返 50–100ms，4 步穿越超过产品 200ms deferred-hide 宽限期，tooltip 在指针到达前已隐藏。产品宽限期是真实设计（真实鼠标几毫秒穿越 8px），不应放宽。
- **修复边界 8**：移动连发、末尾 `Promise.all`（Chrome 保序处理，pointerenter/leave 序列不变，更接近真实鼠标）；需要停顿的 glide-out 保留 `stepMs`。本地计数从 `tEnter:0` → `tEnter:1`。案例 8：`464136ea`。
- **症状 9**：`macos-15`/`macos-latest` 的 `diagram-viewport` 报 `rapid scroll through unique sources: expected 1 worker requests, got 3`（多出 `History19/20/21`，即 `scrollIntoView(cards()[20])` 后真实可见的卡片）。
- **根因 9**：测试在两次 `scrollIntoView` 之间等 **2 个 rAF**；慢 runner 一帧 50–100ms，穿越时间 > 产品 80ms 可见性防抖 → IO 已报告可见、防抖合法启动渲染，然后才跳到底部。
- **修复边界 9**：产品侧 `e3b9df3f` 防抖到期时一次 rect 复查仍在视口才激活（净改善，但定时器触发时第二次滚动尚未应用，单独不够）；测试侧 `49428825` 两次滚动放进同一任务 + 单帧等待，穿越 ≈0ms 与 runner 速度无关。案例 9：`e3b9df3f` + `49428825`。
- **预防 8/9**：浏览器验收里凡“产品有时限（宽限期/防抖）”的用例，不要用逐 await 的 CDP 往返或固定帧数去模拟“快速”操作——它们在慢 runner 上会把“快速”变成“慢速”。连发或同任务内完成才是速度无关的。
- 案例 2：`66006d28`，`core/agent/tests/skill_library.rs::skill_locations_resolve_host_home_and_tool_overrides`。
- **症状 10**：`windows-latest` 的 `skill_library` 两测试失败（`an_external_skill_merely_named_like_the_former_guide_keeps_its_own_selection`、`public_plugin_trees_are_walked_to_a_bounded_depth_and_listed_once`），panic 于 `.expect("the user skill is listed")` 与 `contains` 断言；Linux/ubuntu 全绿。
- **根因 10**：`SkillEntry.path` / `SkillDirectory.path` 是 `ui_contract` 的 **wire `String`**，测试用 `ends_with("old-name/SKILL.md")`、`contains("/.claude/plugins/")` 做**纯字符串**匹配，Windows 分隔符为 `\`，永不命中。注意 `Path::ends_with` 按组件比较本可跨平台，但这里调用的是 `String::ends_with`。
- **修复边界 10**：测试内加 `ends_with_components` / `contains_components`，用 `Path::components()` 做组件比较（随 OS 语义切分）；断言语义不变。
- **预防 10**：凡比较 wire `String` 路径，一律用 `Path` 组件比较或 `canonicalize`，禁止 `/` 字面 `ends_with`/`contains`；Linux 上 `\` 不被当分隔符，这类错误**只能在 Windows 暴露**。排查命令：`rg -n 'ends_with\("[^"]*/|contains\("[^"]*/[^"]*/'`。案例 10：`aaf878f6`。
- **症状 11**：`macos-latest` 的 `diagram_cli_tests::timem_aboutme_cli_is_scoped_and_requires_fresh_confirmation` 断言 `expected["cwd"]` 失败：left `/private/var/folders/…`，right `/var/folders/…`。
- **根因 11**：CLI 侧 cwd 经 `canonicalize()`（macOS `/var` → `/private/var`），测试期望值用 `temp_dir()` 原始路径；与症状 2 的 Windows verbatim 同源，都是「比较双方规范化来源不一致」。
- **修复边界 11**：期望值改 `self.cwd.canonicalize().unwrap()`；语义不变。案例 11：`a4454326`（Windows 同型 `d5652406`）。
- **症状 12**：远端 stable 升至 rustc/clippy 1.101 后，本地 1.96 全绿但远端 `-D warnings` 连续三类编译失败：`AtomicU64::fetch_update` deprecated（改 `try_update`）；`try_update` 在 MSRV 1.89 又是 unstable（`E0658`）；clippy 新 lint `items_after_test_module`、`unnecessary_lazy_evaluations`。
- **根因 12**：工具链三方（MSRV 1.89 / 本地 1.96 / 远端 1.101）对同一 API 的稳定性与 lint 集合不同，任一单版本通过都不代表远端通过。
- **修复边界 12**：有界并发计数器改 `try_acquire_slot`（`fetch_add` + 超限 `fetch_sub` 回退），三方通用且语义不变；`mod tests` 移到文件末尾；`then(|| a/b)` 保留惰性求值（`then_some` 会在 latency=0 时做除法）并 `#[allow(clippy::unnecessary_lazy_evaluations)]` 注明理由。案例 12：`1f422c38`、`cf630f78`、`89e32dcd`。
- **预防 12**：本地装齐 `1.89.0`（MSRV）与 `1.101.0`（远端 stable，含 clippy/rustfmt），用 `RUSTUP_TOOLCHAIN=1.101.0 RUSTFLAGS="-D warnings" CARGO_INCREMENTAL=0 scripts/ci.sh` 跑完整门禁一次性暴露，比逐轮远端试错快一个量级。
- **症状 12b（叠加补丁后旧门禁结果作废）**：在 worktree 对某基线验证过 clippy 干净，合入主树叠加他人改动后未重跑 clippy，完整 `ci.sh` 才在 `rust clippy warnings` 阶段报 `unnecessary_lazy_evaluations`（`then(|| id)` 应为 `then_some`）。**根因**：`scripts/clippy_check.sh` 之前「通过」时该代码尚未在主树上，验证结果只对当时的树有效。**修法**：每次向主树应用补丁/rebase/合并后，fmt、clippy、守卫必须对**叠加态**重跑；CI 失败后先 `grep -n '^error\|^== '` 定位阶段再判断是代码还是环境。案例 `72fbf651`。
- **CI 单测时序抖动判别**：`direct_resume_host_constructs_hidden_turn_and_shared_model_input` 在 `ci.sh` 紧接 `cargo doc` 全仓编译后单跑超时（`prompts=0 state=working`，5.29s），用 CI 完全相同命令（`--exact --test-threads=1`）单跑 6 次全过、下一轮 `ci.sh` 全绿。**判别链**：同一命令重跑稳定通过 + 失败时机器刚经历重编译/高负载 + 断言是「等待超时」而非「值不匹配」→ 环境负载抖动，不要改代码或放宽断言；若同命令可复现失败才是缺陷。
- **症状 13**：`ubuntu-latest` 的 `sensitive_scan --current` 报私有域名命中（Kivy llm-gateway 示例），但本地门禁此前「通过」。
- **根因 13**：`sensitive_scan` 用 `git ls-files` 只扫**已跟踪**文件；本地在提交前跑时新文件未入索引，扫描范围不含它们，形成假阴性。
- **修复边界 13**：示例改中性占位域名（`llm-gateway.internal.example.com`），校验脚本与 Rust 断言同步。案例 13：`c00426e5`。
- **预防 13**：`sensitive_scan --current` 必须在**提交后**复跑才算数；提交前的「ok」不可信。历史提交中的私有域名需另行决定是否清理。

- **症状 14**：旧 Skill allowlist 迁移回归仅在 Windows 报 `skill_settings_read`；测试 JSON 把 `/home/...` 当绝对路径，Windows `Path::is_absolute()` 需要盘符或 UNC 根。用临时夹具生成原生绝对路径，由 JSON 序列化处理反斜杠；保留生产校验和原回归断言。
- 浏览器验收在 macOS 找不到 Chrome 时，先核对该脚本自己的候选列表（`CHROME_BIN` 以及 macOS App bundle），而不是假设 runner 没装 Chrome。相邻脚本通过并不能证明本脚本查过同一路径。

## §Web 布局溢出
- **症状**：工作流里（`.turn-stream-tools`）系统注入条目（mailbox/timer 的 `[x] 发来 mail:` 卡片）正文一长就横向撑出页面，省略号不出现；手输 supplement 正常。
- **根因**：`.user-supplement-line` 是 `flex-direction: column`，却叠加了 `flex-wrap: wrap`。子项 `.system-entry-text-body` 默认 `white-space: nowrap`，固有宽度=全文；column 容器一旦 wrap 就把子项排成**并排多列**，卡片 `scrollWidth` 变成视口的数倍。`text-overflow: ellipsis` 依赖被撑满的错误宽度，永不触发。
- **修复边界**：只删该 `flex-wrap`（文本换行靠 `white-space`，与 flex-wrap 无关），不动 grid/minmax 与 system-entry 样式。案例：`a8f1b764`。
- **症状 2**：`global-title-tip-scroll-acceptance` 在 ubuntu CI 报 `reduced motion changes view without animation`，本地从不复现。
- **根因 2**：点击切换视图启动了 `.session-view-icon svg` 的 rotateY transition（.22s），紧随其后的 `Emulation.setEmulatedMedia(prefers-reduced-motion: reduce)` **不会取消已在运行的 transition**；2 核 runner 上断言 `getAnimations({subtree}).length === 0` 时它仍在飞行。
- **修复边界 2**：模拟 reduce 之前先 `waitFor` 子树动画归零（不依赖固定 sleep），再断言键盘切换本身不产生动画。案例：`00473474`。
- **复现手法**：CDP `Animation.enable` + `Animation.setPlaybackRate({playbackRate: 0.05})` 把动画放慢 20 倍即可在本地稳定复现 CI 慢机时序。
- **预防**：column 方向的 flex 容器不要加 `flex-wrap`；浏览器验收用几何断言（`scrollWidth - clientWidth <= 1`、`getBoundingClientRect().right <= innerWidth`、`getComputedStyle().whiteSpace`）而非只断言元素存在。复现手法：把 `tests/browser/timer-ui-acceptance.mjs` 的 harness 复制为探针脚本，`root` 指向 `interfaces/web`，`browser-startup.mjs` 用绝对路径 import。

## §Web 半像素与对比度审计
- `session-robot-mark-acceptance.mjs` 的团队图标呼吸动画：Chrome 可把动画阴影色序列化成 `oklab()`，同色的 `color-mix()` 却返回 `color(srgb …)`。不能用字符串包含判断颜色；在透明 Canvas 比较 RGBA，保留前景、背景和动画变化断言。把峰值蓝色 30% 改成 20% 应失败。
- **症状**：headless Chrome DOM 审计（暗/浅 × 1440/390 × 11 视图）报 326 处 1px 边半像素、280 处 WCAG<4.5；用户要求 1px 线必须整数像素。
- **根因**（四类，均已实测验证）：① 无单位 `line-height: 1.x` × 字号产生小数行高（16.5/15.6/15.225）向下传导，让后续所有带边控件落 .19/.25/.5；② `border-collapse: collapse` 让相邻表格行平分 1px（36.5/37）；③ 行内 code `vertical-align: .02em`/em 内衬撑大行盒；④ 右锚 flex 组里带文字按钮的固有宽度小数（"Stop" 63.64）把左侧 attach 拖到 .36。
- **修复边界**：正文链改 px 行高变量 `--content-lh*`；表格 `border-collapse: separate; border-spacing: 0`；有文字的按钮用 `min-width` 取整（图标圆钮不动，移动端显式 `min-width:0`）；弱化文本按实际字号加深到 ≥4.5:1。案例见工作文件（2026-12-23 UI 精致化轮）。
- **死选择器陷阱**：`:root[data-theme="light"] :root[data-theme="light"] .x` 双前缀永不匹配（:root 无祖先），浅色覆盖静默失效——grep `light"\] :root\[data-theme="light"\]` 可查。
- **固有、不要追**：文字固有宽度（内容宽按钮/芯片 91.17/92.63/46.02）、表格 974/4 列宽、modal 奇数高居中于偶数视口的 .5、文字居中奇偶差 .5；CSS 无法对小数取整，Blink 对边框自带像素吸附，这些不作为回归门槛。
- **测量手法**：只列"父级整数、自身小数"的元素即根因点；滚动容器 scrollHeight 带小数会让"滚到底"整屏半像素，必须按内容空间逐元素查；headless Chrome 默认 `(hover:none)`，测 hover 几何必须加 `--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4`（`Emulation.setEmulatedMedia` hover 无效）。

Related: [testing.md §Rust 定位] [build_system.md §工具链]

## §实例与作业
- **MEM 被占用**：先分辨是要 `attach` 还是新开独立实例。前者连接已有 Web，后者换绝对 `--space`；禁止删除活动锁或把项目根当 MEM。
- **Linux 程序能跑但 CI 预检失败**：产品可报告降级，`scripts/ci.sh` 明确要求可写的委派子树。核对当前进程的实际 cgroup，不按固定机器目录推断。
- **历史 PID 仍存在**：重启后不据旧 PID 恢复作业。Job 成员关系、进程退出码所有权、系统回收是三件事；聚合域不能证明单一作业的身份。

## §飞书检测通过但保存报 feishu_cli_incompatible
- 探测只验证本机配置；保存首次启动前才查询 `lark-cli event status --json --current`。实测 1.0.101 对未启动的应用返回 `status: not_running`、`running: false`，省略 `active_consumers`，不是 CLI 版本不兼容。
- Host 要先核对 App ID；只有明确未启动才允许缺计数。已有消费者仍报冲突，其他缺失或无效计数仍拒绝。回归用真实 Host + 返回这一结构的假 CLI，不修改真实租户配置。
- **第二种省略计数的情形（2026-12-25，重启后恢复报错）**：lark-cli event bus 在最后一个消费者断开后**空闲 30 秒才退出**（`~/.lark-cli/events/<app>/bus.log`：`Consumer disconnected (remaining=0)` → `Bus shutting down (idle 30s)`）。这 30 秒内 `event status` 报 `running: true` 且省略 `active_consumers`（字段是 `omitempty`，0 即省略）。旧判定只接受「`not_running` + `running:false`」冷 bus 与显式 0，把运行中无计数判为 `feishu_cli_incompatible`。`event consume` 本身是 `start_or_reuse_local_bus`，复用该 bus 是预期路径，所以 `running:true` 无计数也应放行；`null`、`status:starting`、`not_running` 无 `running` 字段仍 fail closed。**Host 侧没有恢复请求日志**（audit 只记模型请求），这类问题的权威证据是 lark-cli 的 bus.log。案例 `c97a2967`。

## §飞书面板「未就绪」：lark-cli 只在真实用户态调用时刷新 token
- **症状**：外部接入面板列出本机飞书配置但不可选、只写「未就绪」；`lark-cli profile list` 显示 `tokenStatus: needs_refresh`，`auth status --json` 显示 user `needs_refresh` 且 refreshExpiresAt 未到。
- **根因**：lark-cli 只在真实用户态 API 调用时刷新过期的 access token；`profile list` / `auth status` / `whoami` 只报告状态、不触发刷新。Host `profiles()` 以 `tokenStatus == "valid"` 作唯一就绪条件 → 闲置两小时后永久「未就绪」，面板成死胡同。
- **修法**：`profiles()` 对 `needs_refresh` 各做一次 `api GET /open-apis/authen/v1/user_info --as user --json`（`--profile X` 全局开关在前，真实 CLI 验证 `ok:true` 并翻转状态），每次列表最多 `REFRESH_BUDGET`=4 次；投影 `token_status`，Web 分「刷新未成功」/「未登录或失效」两种文案并指向 `lark-cli auth login`。`resolve()`/保存/探测共用同一路径。
- **顺带门禁修复**：`drive_worker_until_session_ready` 用「prompt 非空 + state ready」退出，提交新轮后 `TurnStarted` 到达前就成立 → 间歇误判「没到模型」；等待谓词必须以「进入时计数」为基线看增长，不能用全局非空。另：本环境 `> file 2>&1` 会丢 cargo 输出（只剩 ld.so 行），要捕获就用管道 `| tee`；后台 `&` 被扫描器拦，用 `background=true`。
- **验证坑**：token 有效时复现不了 `needs_refresh`，用假 CLI 单测覆盖（`applications/timem/tests/unit/feishu_process_tests.rs`，去掉刷新块突变全红）。假 CLI 脚本 `#!` 必须首行——`Command::spawn` 的 execvp 对 ENOEXEC 不回退 sh（bash 会），否则只看到 `feishu_cli_unavailable`。env 钩子 `TIMEM_FEISHU_CLI_PATH` 用 `tokio::sync::Mutex` 跨 await 串行（std `MutexGuard` 会触发 clippy `await_holding_lock`）。

## §飞书回复里 Markdown 粗体/标题不渲染（网关固定 `--text`）
- **症状**：`external_reply` 写的 `**粗体**`、`# 标题`、`- 列表` 在飞书 App 里原样显示星号/井号。
- **根因**：飞书 `text` 类型消息是纯文本，不解析任何 Markdown；粗体只存在于 `post`（富文本）或卡片 `lark_md`。网关 `docs/agent-api/feishu_gateway.py` 的 `reply()` 固定 `lark-cli im +messages-reply --text -`（`msg_type=text`），所有回复（含进度/错误提示）都经它发出。
- **修法选项**：`--text` 换 `--markdown`（lark-cli 自动转 `post`，粗体/标题/列表/链接可渲染；但非完整 CommonMark：`#`→`####`、多空行压缩、不支持本地图片路径，代码里的下划线/星号可能被当语法）；日志/代码等缩进敏感内容仍应走 `--text`，可按 `send_reply` 调用点区分。零改动方案：飞书回复只用纯文本强调（「」、emoji）。
- **验证**：`lark-cli im +messages-reply --help` 列出 `--markdown`/`--text`/`--content` 三档。实测 `--markdown`：`--dry-run` 显示全文被包成 `post` 的单个 `{"tag":"md"}` 元素，`#`→`####`，粗体/删除线/表格/代码围栏/分隔线原样保留；真实发送（`--as bot --profile <app_id>`）读回 `msg_type=post`。App 内实际渲染效果需用户目视确认。网关 `reply()` 仍为 `--text`，未改。

## §Web 审批卡在默认布局下不可见（半实现状态 + 门控嵌套）
- **症状**：stream 布局（默认开）下 Agent 请求审批，页面只多出一个折叠的「working」标签，`.inline-decision` 不在 DOM 里；手动点开标签才出现，再折叠又消失。自 `d8980b09`（2026-09）起存在，无测试覆盖。
- **根因**：frame 门控 `showWorkFrame && (... || decisions.length > 0)` 本意是让决策可见，但 `InlineDecision` 唯一渲染点在 `{workStreamVisible && (<div className="turn-work-panel">…)}` 内；stream 模式 `showWorkStream` 初始 `!streamUiMode && isWorking` = false 且决策到达不自动展开 → 卡片随面板一起被隐藏。同一提交里两段逻辑各自合理、合起来失效——审查门控时要沿「外层放行 → 内层是否再拦一次」逐层走到底。
- **半实现状态**：`pendingDecisionKeys` state 只会被整体清空、从不 add，`pending` prop 永远 false（"写了 state 却没人读对"的典型）。修法：ref 去重 + state add 同步，失败路径释放，effect 清旧 key。
- **修复边界**：`TurnInteraction` 只构造一次 `decisionCards`，展开态留 `.turn-work-content` 末尾（不动既有布局），折叠态渲染到 frame 内独立 `.turn-decision-panel`，互斥不重复；折叠 frame 加 `decision-open` 取消 `collapsed-work` 的 `-10px` 下边距防压叠；`turn_finished` 同时丢弃该 turn 的 decisions 与快照路径 `decisionsFromSessions`（只留 working）对齐。不采用"决策到达自动展开"——会在 stream 模式下同时出现工作面板流与 `TurnAnswerDelivery` 流。
- **探针注意**：客户端要求 `event_seq` 紧接 hello `event_cursor`，跳号（如 100）会被静默丢弃并触发重连——注入必须从 cursor+1 连续编号；验收测试 `tests/browser/decision-card-acceptance.mjs` 用进程内脚本化 host（仓库已有 19 个同模式测试），突变验证（去掉折叠分支）在「卡片可见」处超时证明测试有效。
- **顺带发现（待产品决策）**：`RuntimeSettingsPanel` 从未渲染 → per-session API key 链在 Web 侧死代码但 Host 仍实现 `SessionApiKeyReveal`；英文硬编码不在 i18n 守卫范围（守卫只拦 CJK），中文用户看到英文。

## §OpenAI 原生 compaction：能力探测、200≠支持、落盘类型丢失、二次压缩继承
- **能力只能探测**：`/responses/compact` 在官方网关 200，在 CLI 代理（上游 ChatGPT Codex 后端）与部分兼容网关 404（代理已路由、升级无收益）；`{"type":"compaction_trigger"}` 作为 `/responses` 末项在官方网关与 CLI 代理均返回带 `encrypted_content` 的 `compaction` 项；某 GLM 网关 200 但正常作答（约 1k 输出 token）→ **200 不是支持证据**，必须校验 `output[]` 含非空 `encrypted_content` 的 `compaction` 项；403 订阅限制属不确定。结论见 `docs/model-endpoint-architecture.md §原生上下文压缩`。
- **探测请求封顶** `max_output_tokens: 512`：忽略 trigger 的网关把窗口当普通请求作答，不封顶就白烧 token；`status=incomplete` 视为不支持。
- **落盘类型丢失（真实缺陷）**：`PromptComponent::prompt_type()` = `role.prompt_type_hint(kind)`，未登记的 kind 在 System 角色落成 `result_of_llm_action`、User 落 `user_question`、Assistant 落 `llm_response`。新增 prompt slice 类型必须在 `prompt_components.rs::prompt_type_hint` 登记，否则按类型查找返回 None、原文被当普通文本渲染进提示词。编译不会报错，只有跑行为测试才暴露。
- **二次压缩必须继承覆盖**：记录只记"当时可见切片"会让前一条记录隐藏的切片在记录退役后永久隐藏且不可恢复；新记录继承旧 `covered`（仅记录本身隐藏过的切片可恢复，其它机制隐藏的不恢复），并移除退役记录的 delta。
- **Rust 结构体字面量批量补字段**：花括号匹配脚本不可靠（format 字符串 `{}`、闭包 `|x| Struct {`、raw string 会把配对算错并插错位置）。可靠做法：循环 `cargo test --no-run`，解析每个 E0063 的 `--> file:line:col`，在该行 `{` 之后把新字段插成**第一个字段**，自底向上处理保持行号有效；直到无 E0063。
- **回退设计**：`Unsupported` 按身份 `协议|规范化网关|模型` 持久记忆（Host 落盘、保存接入点重探、成功清除），`Transient` 仅本次回退；回退在**同一轮**走模型驱动 `context_compress`，经 `core.context.compress` topic `phase=provider_fallback` + `reason` 投影，界面不解析文本。

## §会话栏团队控件：菜单 16px 默认字号、折叠按钮两行换行
- **症状**（用户截图，浅色）：团队菜单选项字远大于会话名、提示行与选项字号不一致；展开团队块的「收起，只显示最近 N 个」折成两行、"个"孤立。
- **根因**：`.session-team-menu` 是 `.session` 按钮的兄弟节点，`font: inherit` 继承链上无人设置字号 → 16px 默认值；折叠文案过长且按钮允许换行，`{count}` 传的是成员总数而折叠后只显示预览数 3。
- **修法**：菜单自带 `font-size: 12px; line-height: 16px`；文案改短对称（zh「只留最近 N 个」/ en "Latest N only"）、完整句进 `title`、count 用预览数、按钮 `nowrap + ellipsis` 兜底。复现探针：`uiaudit/teammenu.mjs`（读菜单子元素 fontSize/lineHeight/height）、`uiaudit/teamfold.mjs`（折叠按钮行数/溢出）。
- **团队树的断点与错位**：把短横画在带 `overflow: hidden` 的折叠按钮上会裁掉伸出部分，末行补偿也依赖行高。改为独立线槽里的单个 SVG 路径，等高网格映射 `viewBox`，图标列宽固定。Chrome 回归用 `createSVGPoint()` 和逆 `getScreenCTM()` 把实测图标中心转为路径坐标再调用 `isPointInStroke()`；部分 Chrome 不接受 `DOMPoint`。侧栏密度调整应在同一验收测量实际成员按钮与折叠按钮的点击高度（不得低于 24 CSS px），而不是只读 CSS 变量；行背景相贴时，在等高轨道内给成员和折叠控件对称的块轴外边距；直接在轨道之间加 `row-gap` 会破坏 SVG 对等距中心的映射。验收用真实鼠标复现相邻的悬停和选中态，同时检查点击高度、行间留白和 SVG 对齐。预览从 3 人变成 4 人时要同时等总数 4 和可见数 3。
- **团队菜单可见却点穿**：禁用命中测试的外层会把 `pointer-events: none` 传到浮层。打开时菜单显式恢复 `auto`，定位限制在滚动列表内；隐藏态只检查按钮实际区域。`team-mail-acceptance.mjs` 用 CDP 鼠标点击，不能靠 DOM `.click()` 证明没有遮挡。

Related: [hardware_ops.md §作业治理] [hardware_ops.md §升级与诊断] [data_model.md §空间与配置] `docs/model-endpoint-architecture.md §原生上下文压缩`

## §Agent 群邮：部分失败、共享正文和唤醒

- 群邮测试里事件队列暂空不代表模型已收到请求。先核对被点名者的 Turn，再用 `wait_until_session_idle` 有界驱动 Host 事件至终态并检查各自的模型捕获，避免对共享锁内的空结果断言导致次生 `PoisonError`。
- 验证群邮不能只看一张已读回执：Host 接受、收件方接手、全员确认是不同事实。混合可达/不可达收件人和发送结果未确认都必须单测，避免误导模型整组重发。
- 共享正文的 `to` 可随接收封套变化，存储幂等应校验其他正文和名单一致；出件索引的 `peer` 可能是展示摘要，不是合法回信地址。测试覆盖团队首次发信（邮箱未建立）、补投、陌生回执和显式提及边界。

Related: [群发验收登记](../../docs/feature-test-management.md)

## §Web `choice` 编入二进制但没进入 tools

- 先核对目标 Host 实际普通请求的模式和 schema；二进制包含工具只证明编译进去了。Web 创建 Worker 时的能力覆盖和空 MCP 初始化均可能重建注册表。Core 安装新注册表时必须重用 Interface 的 `choice_support`，首次内联渲染也须先注册工具。回归：`choice_schema_follows_interface_across_registry_replacements`。

Related: [能力契约](../../docs/capability-system.md)

## §跨实例邮件：投递发布和回执并发

- 两个独立 MEM 的 Host 通过同一 HOME 的 spool 交换邮件。发布使用独立临时文件和不覆盖的原子操作；同 ID 同信幂等，内容不同则明确冲突。
- 同一 Host 的发件、扫描回执和清空操作不能各自读旧索引再整表覆盖。等待快回执时释放索引锁，持锁完成通知标记与 watch 移除。真实双 Host 回归入口是 `scripts/mailbox_cross_host_smoke.mjs`。

## §思维链开关已关，上下文仍有 `ASSISTANT (thinking)`：会话缓存 env 压过全局开关

- 现象：系统设置「思维链加入上下文」为关（`mem_settings.json` 里 `include_reasoning_in_context: false`），Session 上下文仍回放 `## ASSISTANT (thinking)`。
- 链路：thinking 只有一个来源——Provider `reasoning`（`session_runtime.rs` `set_model_reasoning`）经 Core `take_reasoning_slice` 写成 `model_reasoning` 切片，受 Core 标志 `context_include_reasoning` 门控。该标志不随 Session 持久化：Host 建/恢复 Core 时先取全局模板 `RuntimeSettings`，再用会话 `env`/`env_overrides` 逐键覆盖（`session_settings_with_transport_cache`）。
- 根因：任何会话级运行参数修改都会把全部有效设置快照进 `session.json` 的 `env`（`session_cached_env_values`），其中含 `TIMEM_INCLUDE_REASONING_IN_CONTEXT`；恢复时该缓存值压过全局开关。主实例 32 个 Session 里 11 个缓存为 `on`。全局开关只推送活 Worker 并改模板，不清会话缓存。
- 修法：把 `TIMEM_INCLUDE_REASONING_IN_CONTEXT` 加入 `DERIVED_INTERACTION_ENV_KEYS`（与 `TIMEM_TOOL_CALL_MODE`/`TIMEM_PARALLEL_TOOL_CALLS` 同类）：恢复时丢弃缓存副本、继承当前全局开关，只有显式 `env_overrides` 才保留。回归 `restored_session_inherits_system_reasoning_context_switch`（去掉该键即红）。
- 语义：运行选项「CONTEXT REASONING」与「模型与上下文 → 加入思考链」都写显式 `env_overrides`；「默认」删除该键。系统切换必须一起更新未覆盖的 Worker 和投影；只跳过设置写入会造成勾选状态与实际行为不符。
- 坑：`self_tool params` 只报白名单参数，不含该开关，直接看 `session.json` 的 `env`/`env_overrides`。开关只管新写入的切片，不回溯清理早已在上下文里的 thinking（压缩后消失）。

## §原生压缩项很小，但旧工具结果又出现在下一请求

- 原生交换由 delta 边界持有，文字切片可以为空。`record_native_compaction` 的 covered 需要保留空列表条目；不能按切片数量判断是否有工具历史。覆盖表 JSON 要整体读取，不能只解析被截断的首片。
- `prompt_cache` 防止正文伪造 resident 边界，会把压缩后的 resident 和摘要放在同一块。Responses 替换原生记录时必须保留常驻后缀；验收看实际 input 的旧 call_id、输出、压缩项和常驻内容，不只看本地估算。

## §测试改进程 cwd 后整个测试进程 `current_dir()` 失效（单跑不复现，串行全跑才现）

- 症状：某测试单独 `--exact` 通过；`server::tests:: --test-threads=1` 时字母序靠后的无关测试（如 `web_startup_can_bootstrap_model_service_config_from_latest_session_cache`）在 `std::env::current_dir()?` 处 panic。
- 根因：测试里 `std::env::set_current_dir(&tmp)` 之后才构造恢复 guard `RestoreCwd(current_dir())`，保存的是临时目录内的路径；结尾 `remove_dir_all(root)` 删掉了它，guard drop 的 `set_current_dir` 必然失败且被 `let _ =` 吞掉 → 进程 cwd 丢失，所有后续 `current_dir()` 返回 Err。受害者不是肇事者，按失败栈找会定位错文件。
- 修法：guard **先存后切**——`let _restore = RestoreCwd(current_dir())` 放在 `set_current_dir` 之前；恢复失败不要静默（`eprintln!`/`debug_assert!`），早暴露。Linux 允许删除 cwd 所在目录后再 `set_current_dir` 到外部路径，所以先删后 drop 没问题，前提是保存的是外部原始路径。
- 定位提示：集成门禁出现"唯一失败且是 cwd/env 相关的 unwrap panic"时，先 `rg -n "set_current_dir" tests/` 核对每个 guard 的捕获顺序，而不是先怀疑阈值。

## §共享工作树下 `git checkout -- <file>` 抹掉队友未提交的改动

- 症状：回退自己的实现后，队友的 `lib.rs` 突然 E0433 找不到他刚写的类型（`PromptComposition`/`CharCounts`）——它们和他未提交的实现一起在被 checkout 的文件里。
- 根因：同一工作树多人并行编辑，文件级 checkout 不分 hunk 所有者。HEAD 里没有的东西一旦 checkout 就彻底消失（未提交、未 stash），只能从编辑器缓冲或按规格重写恢复。
- 修法：回退自己的改动只用两种方式——① 先 `git diff -- <file> > /tmp/x.patch` 备份，再 checkout，然后把队友的 hunk 从 patch 手工套回；② `git checkout -p` 逐 hunk 只回退自己的。发现误删立刻通知原作者，**先让他另存编辑器缓冲，再跑任何 cargo**。

---
*Updated: 2027-01-01 | Reason: 补充接入点档位大小写精确验收、串档与实发回归；飞书 `feishu_cli_incompatible` 第二根因——event bus 空闲 30 秒窗口内 `running:true` 且省略 `active_consumers`，bus.log 为权威证据；补充叠加补丁后旧门禁结果作废（clippy 需对叠加态重跑）与 CI 单测时序抖动判别链；记录动画色空间序列化差异；补充固定提示预算和多文件 diff 与历史详情页预算错配；记录贴底、飞书和团队群邮的异步验收边界；补充 Windows Skill 旧格式夹具和 macOS Chrome 路径定位；新增共享工作树下文件级 checkout 抹掉队友未提交改动的根因与两种安全回退方式；新增测试改进程 cwd 后 guard 先存后切的隔离缺陷（单跑不复现、串行全跑才现）；新增飞书回复 Markdown 不渲染（网关固定 `--text`，`text` 类型不解析 Markdown，需 `--markdown`→`post`）；增补飞书冷启动状态缺计数的根因与回归；新增思维链开关被会话缓存 env 压过的根因与修法；增补群邮部分失败与补投回归；团队树几何、紧凑行留白、点击高度与菜单命中回归；新增会话栏团队控件排版（弹出层 16px 默认字号、折叠按钮换行与 count 语义）；新增 OpenAI 原生 compaction（能力探测、200≠支持、`prompt_type_hint` 落盘类型丢失、二次压缩继承 covered、E0063 定位批量补字段）；新增 Web 审批卡折叠态不可见（门控嵌套、半实现 state、脚本化 host 验收与 event_seq 连续性）；新增 Web 半像素与对比度审计（四类根因、双前缀死选择器、固有类别、测量手法）；此前补充跨平台 cfg 遮蔽、Windows verbatim 路径夹具、PowerShell 管道多 BOM、macOS 后台 job 收敛预算、Web 帧队列 O(n²)、macOS runner 容量 cancelled、浏览器验收 CDP/帧时序、工作流长正文溢出与发布前远端 CI 核对*
