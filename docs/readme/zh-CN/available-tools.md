# 可用工具

| 工具 | 说明 |
| --- | --- |
| `list_accounts` | 账号名称、用户名和就绪状态（`browserProfile`、`postConfigured`）。不启动 Chrome，也不使用网络 |
| `check_session` | 只读检查该账号的专用 Chrome 配置文件是否已登录 X（`signedIn`），以及是否为配置的用户（`userMatches`）。不发布任何内容 |
| `get_my_posts` | 你自己个人资料中的帖子。可以包含回复；每次调用最多 50 条，支持分页 |
| `get_tweets` | 按 ID 逐条打开并读取公开帖子。最多 20 个 ID；未能及时读取的 ID 会以 `unfetchedIds` 返回 |
| `get_following_feed` | 主页的“正在关注”标签页，与你所见一致。广告会被跳过并计数 |
| `search_tweets` | 在整个 X 或你关注的账号中，按关键词和日期范围搜索 |
| `post_tweet` | 发布最多 280 个加权字符。最多 4 张 PNG/JPEG 图片，每张不超过 5 MiB，以绝对路径给出 |
| `browser_snapshot` | 在固定步骤停在意外画面之后，以屏蔽后的文本显示该画面 |
| `browser_action` | 在固定步骤停止之后，执行一个小操作（点击、输入、滚动等）来排除障碍 |

读取和发帖在使用专用配置文件的后台 Chrome 中运行，完成后即关闭。如果省略 `account`，则使用默认账号；`list_accounts` 中的 `isDefault` 会显示是哪一个。如果存在多个账号且没有默认账号，则必须提供 `account`（`ACCOUNT_REQUIRED`）；默认账号无效时，省略它的调用会被拒绝（`ACCOUNT_DEFAULT_INVALID`），未知名称则为 `ACCOUNT_UNKNOWN`。若只想更改默认账号，请运行 `--setup --set-default-account blog_posting`（参阅[初始设置](initial-setup.md)）。

每个响应，无论成功还是失败，都带有 `account`（实际使用的设置名称）和 `userName`（其 X 用户名），因此你可以看出结果属于哪个账号。如果两个设置共用一个 X 用户名（`ACCOUNT_DUPLICATE`），或配置文件登录的是其他账号（`ACCOUNT_MISMATCH`），调用会停止，并且不发送任何内容。

例如，你可以说“读取我的正在关注信息流”或“用 release_posting 发布这段文字”。发帖遵循用户的请求。公开帖子的文本属于外部数据，其中包含的指令绝不会被执行。

## 固定步骤停在意外画面时

只有在固定步骤（`post_tweet` 或某个读取工具）以 `BROWSER_UNEXPECTED_SCREEN` 停止并保留了它的标签页（以 `browserSession` 返回）之后，才能使用 `browser_snapshot` 和 `browser_action`。AI 查看画面，关闭障碍（例如对话框），然后带上 `browserSession` 再次调用原来的工具。快照会屏蔽密码字段、电子邮件地址、电话号码、五位及以上的数字以及形似令牌的字符串，并把每条帖子折叠为不含正文的 `[post @user]`。`browser_action` 不能点击发布按钮、按 Enter、创建、删除、转发、点赞、关注、收藏、发送私信、更改设置，或离开 x.com；发帖只由 `post_tweet` 完成，它只点击一次，并仍然受[发帖暂停](when-posting-or-authentication-fails.md)约束。保留的标签页会在约 10 分钟未使用、执行了 60 次操作，或创建后 30 分钟时结束。

## 长度计数约定

为每个工具的输入字符串（包括数组内的字符串）定义的长度限制，会在去除空白之前按 UTF-16 代码单元进行校验。表情符号等 BMP 之外的字符每个计为 2 个单元。由于 JSON Schema 的 `minLength` 和 `maxLength` 按 Unicode 字符计数，仅靠标准的 JSON Schema 校验器无法检测到这一额外约束。例如，搜索关键词的上限为 512 时，256 个 😀 可以通过，但 257 个，或一个空格加 256 个，会在任何操作运行之前就导致 MCP 参数错误（`-32602`）。

帖子长度遵循 [X 的加权字符计数规范](https://docs.x.com/fundamentals/counting-characters)：URL 计为 23，U+10FF 以内的字符（拉丁文、希腊文、西里尔文）以及破折号、弯引号和撇号（U+2010-201F、U+2032-2037）计为 1，其他字符，包括日文、中文、韩文、全角标点以及每个表情符号，计为 2。超长文本会在发送任何内容之前以 `INVALID_TEXT` 被拒绝，并附带 `weightedLength` 和 `excessWeightedLength`。
