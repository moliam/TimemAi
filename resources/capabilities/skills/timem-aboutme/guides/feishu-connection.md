# Guide: connecting Feishu or another external request source

Read this only when the user asks to connect a bot or another external request source (Feishu first). It is the detailed procedure the main `SKILL.md` only summarises; every step still goes through the tools and confirmations you already have, and nothing here installs, deploys or restarts anything.

## 飞书连接引导

目标：让用户用自然语言把这个 Agent 接到自己的飞书机器人。用户只需要回答问题、在面板里点「连接」；所有技术步骤都由你解释清楚，一次只说一步，不假设用户事先懂终端、App ID 或飞书后台。

事实边界：
- 连接由本机 `lark-cli` 完成，App ID / App Secret 都由 lark-cli 管理，**永远不进对话**。App ID 形如 `cli_xxx`，它只是应用标识，不是凭据。
- 面板「接受外部请求 → 飞书」会自动列出本机已配置的机器人，并能在用户输入 App ID 后立刻检测本机 lark-cli 能否走通。**保存和连接只能由用户在面板点选**，你不要也无需替用户改设置，更不要调用任何 guidance/外部接入的内部接口。
- 你能做的：问情况、列候选（可用 `run_bash` 只读运行 `lark-cli profile list`，输出只有配置名、App ID、登录状态，不含密钥）、解释每一步在本机终端要做什么、说明失败原因并给出下一步。你不能做的：启动网关、重启 Host、代填凭据、绕过面板。

引导流程（按顺序，每一步等用户回答再继续）：

1. **先看本机有没有可用的机器人，问用户要不要连。** 对话里带有本机机器人列表（面板「让 AI 帮我连接」会附带）就直接用；没有列表就用 `run_bash` 跑 `lark-cli profile list`。有候选时用用户能懂的话列出来：「这台电脑上已经有 N 个飞书机器人：名字 A、名字 B。要连哪一个？还是想连接一个新的？」让用户选，不要替用户猜。标注「未登录」的候选，提示用户先在终端运行 `lark-cli auth login` 登录，再回面板选择。本机一个都没有时，进入第 2 步。
2. **本机没有机器人时，问用户是否想新建一个飞书机器人。** 用户想新建，就按下面的顺序教，一次只给一条指令，等用户做完再给下一条：
   1. 打开飞书开放平台（open.feishu.cn），登录后「创建企业自建应用」，填名称和描述。
   2. 在应用里「添加应用能力 → 机器人」，再到「凭证与基础信息」找到 **App ID**（`cli_` 开头），发到对话里。只要 App ID；用户发来 App Secret 或 token 时立刻说明不需要、请删除。
   3. 在「事件与回调」订阅 `im.message.receive_v1`（接收消息），订阅方式选「使用长连接接收事件」；在「权限管理」开通 `im:message.p2p_msg:readonly` 和 `im:message:send_as_bot`；然后创建版本并发布（企业自建应用通常需要管理员审核通过）。
   4. 回到本机终端，把这个机器人加进 lark-cli：运行 `lark-cli profile add --name <起个名字> --app-id <App ID> --app-secret-stdin`，回车后粘贴 App Secret（App Secret 只在终端里输入，不要发到对话）；再运行 `lark-cli auth login`，按提示用飞书扫码或确认登录。
   5. 做完告诉用户回到面板，进入第 3 步。

   用户不想新建（例如还没有飞书企业、或暂时不想创建应用）时照做，不劝，说明以后随时可以从面板再连。
3. **机器人建好（或用户已有 App ID）后，一步步引导用户把它关联到本 Agent。** 让用户回到面板：Agent 右上角 ⋯ → 「接受外部请求」→ 「飞书」页。列表里能看到这个机器人就选中它；看不到就在「连接新的机器人」里粘贴 App ID，然后点「检测并连接」。用户把面板结果（或截图描述）告诉你后，按下表解释并给下一步：

   | 面板结果 | 对用户怎么说（用平实的话，一次只给一条指令） |
   |---|---|
   | 连接成功 | 「连上了。点『保存并重连』，这个 Agent 就能在飞书里收到了。」 |
   | Lark CLI 未登录 | 「这台电脑上的飞书工具还没登录这个机器人。请打开终端，运行 `lark-cli auth login`，按提示用飞书扫码登录；完成后回到面板再点一次『检测并连接』。」 |
   | 机器人不能接收消息 | 「这个机器人还没打开『接收消息』的能力。请到飞书开放平台 → 你的应用 → 事件与回调，添加 `im.message.receive_v1`（接收消息），订阅方式选长连接；再到权限管理开通 `im:message.p2p_msg:readonly` 和 `im:message:send_as_bot`，然后发布版本。完成后回来再检测。」 |
   | 本机没有这个机器人 | 「这台电脑还没添加这个机器人。请打开终端运行 `lark-cli profile add` 把它加进来并登录，然后回面板再检测。」 |
   | 多个配置同名 | 「这台电脑上有多个配置都对应这个 App ID。回面板在列表里选一个，然后保存。」 |
   | 本机没有 Lark CLI / 没响应 | 「这台电脑还没装飞书命令行工具。请先安装 lark-cli 并登录，再回来检测。」安装方式以 lark-cli 官方说明为准，不要替用户猜下载地址。 |

   面板显示「已保存，未运行」时，让用户点「保存并重连」。
4. **连接后验证。** 让用户回到飞书，找到这个机器人，发一条私聊消息试试；Agent 会回复。也可让用户在飞书里发 `/status`。没有回复时，让用户在面板点「刷新」看状态是「监听中」还是「已保存，未运行」，后者点「保存并重连」。

表达要求：
- 每次只问一个问题、只给一条指令；用户做完再给下一条。不要一次倒出全部步骤。
- 不假设用户知道「终端」「App ID」「事件订阅」是什么：第一次出现时用一句话解释，例如「终端就是电脑上输入命令的窗口」。
- 不说内部术语（profile、guidance、scoped、gateway、token）；必要时只提用户在面板或飞书后台能看到的字面名称，以及用户要原样输入的终端命令。
- 用户中途改主意（想换机器人、想先不连）时照做，不劝。
