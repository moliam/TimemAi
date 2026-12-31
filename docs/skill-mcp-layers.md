# Skill / MCP 三层配置

系统默认和逐 Agent 选择是持久配置；分享到组是一次性操作，不是第三份长期覆盖配置。Host 确定 MEM 与目标 Agent，Core 应用选择和合并规则，Web 按权威结果更新。在代码中从 [Session Skill 命令](../core/session/src/skills.rs) 和 [Host 命令处理](../applications/timem/src/server.rs) 进入。变更时同步 [Skill 操作指南](session-skills.md)、[Web 测试矩阵](web-ui-feature-test-matrix.md) 和 [功能测试登记](feature-test-management.md)。

## 三层

| 层 | 作用范围 | Skill | MCP |
| --- | --- | --- | --- |
| 系统默认 | 当前 MEM | `default_skills.json` 中已选版本的引用 | `mcp_servers.json` 中每个定义的“默认启用”标记 |
| 会话 | 单个 Session | `skills.json`：目录与启停选择 | `mcp_server_ids`：本会话启用的服务 |
| 分享到组 | 同组其他 Session | 一次性合并目录与选择 | 一次性合并启用列表 |

MCP 的服务定义（命令、URL、密钥）一直是 MEM 级、所有会话共用的；分层只针对“是否启用”。
“默认启用”标记与定义自身的 `enabled` 是两个字段：后者表示该定义可被使用，关掉会让所有
已启用它的会话一起断开，因此不能拿它表示默认值。

[在对话中启用并使用](session-skills.md#在对话中启用并使用)也遵循这三层：在对话中新增的 MCP 定义可用但不默认启用，只选给发起操作的 Agent；开关已有服务不改定义，首次自行改动会建立独立选择。普通 Skill 开关只改当前 Agent 的对应选择。保存后的同轮更新不等于向同组分享。

## 默认值的生效范围

**Skill**：内置项（`timem-aboutme`、`timem_diagram`）对所有 Agent 始终启用，产品规则，没有系统开关；旧 MEM 模板里的 `builtin_off` 与 Agent 文件里的 `enabled:false` 读取时忽略、不改写。普通用户 Skill 在创建或首次旧 Agent 恢复时保存模板快照；仅显式批量应用更新现有 Agent 的普通用户选择。详见 [系统默认 Skill](session-skills.md#系统默认-skill)。

**MCP** 仍按以下规则跟随：

- 会话没有自己的配置（从未保存过）时，实时跟随系统默认。修改默认值会反映到这类会话。
- 会话第一次做出任何修改（启用、关闭、被分享且确实新增了内容）时，以当时的
  有效配置为起点保存一份副本，此后不再跟随默认。关闭全部也算一次修改。
- 仅查看不产生副本。
- 没有跟随标记的旧会话视为独立配置，保留原有启用列表（包括空列表）。
- 恢复仍在跟随的会话时，使用 MEM 当前默认值。修改默认选择不等于编辑服务定义；旧定义编辑表单不能覆盖较新的默认标记。
- 无法读取的会话配置不回退到默认，按空处理并报告。

## 分享到组

- 入口：会话 Skill 面板的“分享到会话”界面，以及会话 MCP 面板。两者各有“分享到同组所有会话”。
- 范围：仅当前会话所在分组的其他会话。未分组的会话没有可分享对象，界面提示未做修改。
- 合并：Skill 保留已有同名选择（含明确关闭）；MCP 对启用列表取并集，只补充可用的缺失项。重复分享不改写目标，也不解除其跟随关系。
- 时效：一次性拷贝。之后任一会话的修改都不联动其他会话，也不会回写系统默认。
- 目标因分享而确实新增内容时，MCP 保存为独立副本；Skill 更新已有的会话副本。
- 执行期间持有与“分享到单个会话”相同的全局互斥，避免与其他会话的写入交叉。
- MCP 仅向发起者返回带请求号的 `mcp_group_share_result` 数量（含 0）。各客户端根据 `mcp_updated` 更新启用列表和跟随状态。不广播文件路径、目录名或提问内容。

## 系统设置

一级菜单 **Skills / MCP**，两个子页：

- **默认 Skill**：内置 Skill 在此只显示「系统常开」标记、没有开关；此处管理普通用户 Skill 模板。
- **默认 MCP**：列出当前 MEM 的全部 MCP 定义，每项一个“默认启用”开关，并显示连接状态和
  工具数。会话的 MCP 面板可增删改共享定义；在对话中只能新增符合条件的服务，不能改写或删除已有定义。

## 明确改变的产品规则

原规则“新会话不启用任何 MCP，且不继承 MEM 级启用状态”由本文取代：新会话跟随系统默认。
`mcp_default_is_followed_by_new_sessions_and_only_by_them` 固定了这条规则和旧会话保留原选择的行为。

## 已确认的边界

1. 旧会话不变：`mcp_selection_customized` 在旧文件中不存在，反序列化时按“已独立配置”处理，
   因此后续默认变更不会改写旧会话；新建 Web 会话显式保存 `false`。
2. 默认 MCP 连接失败不影响会话启动、恢复或发问，只在 MCP 按钮上显示失败标记。
3. 关闭最后一个 MCP 也是一次独立配置：会话从“跟随默认”变成“已独立”，之后再改默认不会把它
   重新打开。
4. MCP 按钮在选中服务时与 Skill 一致：只显示数量角标，底色不变；失败标记独立显示。

## 相关测试

- [Host](../applications/timem/tests/unit/web_host_tests.rs)：`mcp_default_is_followed_by_new_sessions_and_only_by_them`、
  `mcp_group_share_adds_missing_servers_to_group_peers_only`、
  `mcp_group_share_without_a_group_or_servers_changes_nothing`、
  `builtin_skills_stay_on_for_every_agent_and_cannot_be_switched_at_any_level`、
  `skill_share_group_merges_into_every_group_peer_once_and_leaves_others_alone`。
- Core：`bundled_skills_are_always_on_and_ignore_every_saved_opt_out`（内置 Skill 常开：所有已存 opt-out 读取时忽略、不写盘）、`legacy_session_without_mcp_selection_field_keeps_its_own_selection`（旧文件兼容）。
