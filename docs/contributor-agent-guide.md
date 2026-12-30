# 给协作开发 Agent 的任务地图

在仓库根目录工作。先读 [AGENTS.md](../AGENTS.md)，再按问题选择下面的一行。用户只想安装或使用产品时，直接看[安装与配置](install-and-configuration.md)，不要让用户找源码、启动开发服务器或编译修复。

## 第一次接手

1. 用一句话说明用户能观察到的差异：在哪个入口、做什么、实际发生什么、应当怎样。确认需要兼容的旧配置、消息或客户端。先分清是产品行为还是复现环境的问题。
2. `git status --short` 确认已有工作，`git log -5 -- <路径>` 查相关修复。保留不属于本任务的改动。多项并行修改使用独立工作树，在同一基线交接。
3. 从下表找到状态所有者，读其 `module_boundary.md`，用 `rg -n` 沿符号查调用方和测试。不要把目录名当作 Cargo 包名。需要了解全局关系时再读[架构](architecture.md)和[目录与依赖](semantic-project-layout.md)。
4. 先让一个可观察的失败在公开边界复现，再修拥有该语义的最内层。改协议时同时检查生产端、解析、投影、重放和客户端。旧数据升级、取消和失败分支通常比成功路径更容易遗漏。

## 从问题定位到验证

| 用户观察 | 从哪里查 | 不能破坏的行为与验证入口 |
|---|---|---|
| 已选问题又出现在聊天底部 | [Web](../interfaces/web/module_boundary.md) 的 `choice_card.tsx`、`main.tsx`，对照 `command_id` 和 Host 提供的条目 | 区分待答、已有位置的答复、失去历史位置的反馈。看 `choice-stack-acceptance.mjs`，重放、切换和长任务都要测。不要删除历史来隐藏重复 UI。 |
| Stop 后仍在工作 | [Host](../applications/timem/module_boundary.md) 定位目标 Turn → [Session](../core/session/module_boundary.md) 的 `cancel_current_turn` → [状态投影](turn-state-projection-architecture.md) | 投递成功不是终态。旧目标不能取消新任务，已接受的取消不能被延迟事件复活。检查 `web_host_tests.rs` 与 `stop_acceptance.test.ts`。 |
| 一个客户端正常，另一个断线后显示错误 | [HTTP/WebSocket](../bridges/http_websocket/module_boundary.md)、[同进程桥](../bridges/in_process/module_boundary.md)、[UI 契约](../core/ui_contract/module_boundary.md) | 先比较同一权威快照和事件，再查排序、缺口和重连。不要让客户端重放命令或从字符串推断状态。终端显示看 [Shell](../interfaces/shell/module_boundary.md)。 |
| 模型能聊天，工具、用量或续轮异常 | [Agent](../core/agent/module_boundary.md) 内 `negotiation.rs`、`model_api.rs`、`model_transport.rs`；[接入点架构](model-endpoint-architecture.md) | 对照脱敏后的请求、流终态、调用 ID、下一请求和用量；普通聊天成功不代表原生工具可用。模型目录变动另走[接入验收](provider-model-descriptor.md)。 |
| 新工具、Skill 或命令在安装后不可用 | [能力契约](capability-system.md)、[Skill](session-skills.md)、[平台](../core/platform/module_boundary.md) | 区分资源未打包、权限不足和平台不可用。核对清单、实现、构建输入和安装路径；在仓库外用单个成品和全新用户空间验证。 |

## 最小复现示例

这些命令从仓库根目录执行，按任务选择，不是完整门禁。依赖见[开发验证](development.md)。

```bash
# Stop：先找实际发起方、消费者和回归用例，再跑 Host 与 Web 各一侧。
rg -n 'cancel_current_turn|targeted_cancel' applications/timem core/session
cargo test --locked -p timem --lib targeted_cancel -- --test-threads=1
pnpm --dir interfaces/web test tests/stop_acceptance.test.ts

# 模型输出截断：先验证协议边界，再验证同一 Agent 的恢复。
cargo test --locked -p agent_core --lib openai_compatible_sse_length
cargo test --locked -p agent_core --test core_tests truncated_repair_failure
```

检查测试输出中的实际用例数；匹配零项不算通过。对接外部系统先用隔离的本地服务，未经授权不要使用真实凭据、发起计费请求或改动运行中的实例。模拟上游通过不等于供应商兼容性认证。

## 提交前与交接

- 确认行为变化、文档和测试描述同一条契约。改 Web 源码要重建并提交 `interfaces/web/dist`，说明资源差异并重编宿主；不要手改生成文件。检查[测试策略](test-strategy.md)和[功能登记](feature-test-management.md)。
- 运行 `git diff --check`、受影响模块的测试及相应守卫，完整验证使用 `scripts/ci.sh`。不要为等价重构绑定行号、元素数量或偶然顺序；保留能区分正确与错误行为的断言。
- 交接时写清：**复现与预期 → 根因和归属 → 兼容性与改动范围 → 实际命令、版本和结果 → 未验项与风险**。不要把密钥、用户数据、机器路径或临时日志写入仓库。未经明确要求不推送或发布。
