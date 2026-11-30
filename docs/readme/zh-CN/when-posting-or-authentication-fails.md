# 发帖或认证失败时

帖子绝不会自动重发。无法确认帖子 ID 的结果绝不会被报告为成功；它会以 `POST_UNCERTAIN` 返回，因此再次发帖前请先用 `get_my_posts` 检查账号。X 的原始响应文本和凭据绝不会返回。每次调用最多点击一次发布按钮，并且相同的文本绝不会因重复而被阻止。

成功时，`post_tweet` 返回 `tweetId`、`url`、`weightedLength`、`confirmedBy` 和 `account`。

## 登录与账号错误

- `SESSION_REQUIRED`：配置文件未登录、登录已过期，或配置文件不存在。不发送任何内容。请用户在这台电脑上运行 `plumivox --login --account NAME`，并在 Chrome 窗口中登录。
- `ACCOUNT_MISMATCH`：配置文件登录的是另一个 X 账号。不发送任何内容。请在 Chrome 中退出登录并以已配置的用户登录（`--login`），或更正设置中的 `user_name`。
- `ACCOUNT_DUPLICATE`：多个设置共用同一个 X 用户名。不发送任何内容。请让每个账号使用各自的用户名。
- `BROWSER_UNAVAILABLE`：未找到 Google Chrome。`BROWSER_PROFILE_IN_USE`：为登录而打开的 Chrome 窗口仍未关闭；请关闭它。`BROWSER_BUSY`：同一账号的另一项操作正在运行；请稍等片刻。
- `BROWSER_UNEXPECTED_SCREEN`：固定步骤遇到了意外画面。该错误会返回 `browserSession`（发帖时还有 `submitRef`），以便 AI 用 `browser_snapshot` 和 `browser_action` 继续（参阅[可用工具](available-tools.md)）。
- `RATE_LIMITED`：X 对读取进行了限流。绝不会自动重试；请等待。

## 发帖错误

已知的发帖错误包含 `stage`（`input_validation`、`browser_prepare`、`image_upload`、`post_creation`）、`postAttempted`（是否点击了发布按钮；`true` 并不表示发帖成功），对于 X 自身做出的拒绝，还包含 `xRejected`、`xErrorCode`、`xHttpStatus` 以及候选的 `rejectionReasons`。这些只是分类；绝不允许据此重发。当 `postAttempted` 为 `true` 时，错误中会包含一条固定的英文 `nextStep`，供 AI 客户端使用：再次发送之前先检查 `get_my_posts`，如果 X 可能正在限制发帖就等待，并且绝不要反复重发。如果缺少帖子 ID，该帖子可能已经存在。

## 发帖暂停

在最近一次发帖或 X 施加限制之后，发帖会按 X 账号暂停（按 X 用户名而不是设置名称计），并由这台电脑上的所有会话和进程共享。暂停期间，`post_tweet` 不会启动 Chrome，不发送任何内容，并返回带有 `retryAfter` 和 `retryAfterSeconds` 的 `POST_COOLDOWN`。相同的文本本身绝不会导致暂停，这些数值是固定的。

- 距上次尝试不足 5 分钟（`min_interval`），或另一条帖子正在发送（`post_in_progress`）。
- X 限制账号之后：疑似自动化为 3 小时，达到每日上限为 6 小时，速率限制为 15 分钟，每次连续被拒会翻倍，最长 24 小时（最后一次被拒 48 小时后计数重置）。被锁定或被封禁的账号暂停 24 小时。
- 结果不确定或被中断的发帖之后 15 分钟。

如果无法读取或写入该状态，则不发送任何内容，并返回 `POST_GUARD_UNAVAILABLE`。AI 不得在 `retryAfter` 之前发帖，也不得绕过暂停；暂停无法通过 MCP 解除，只有你可以用 `plumivox --post-guard` 查看和解除（参阅[命令](commands.md)）。解除暂停并不会解除 X 自身的限制。

## 本地拒绝日志

默认关闭。`plumivox --rejection-log on [--days N]`（默认 7 天，1 到 30 天）会把 X 针对帖子或图片上传返回的拒绝消息，在脱敏之后记录到状态文件夹下的 `diagnostics\provider-rejections.jsonl` 中，仅你本人可读。帖子文本、Cookie、凭据和 ID 绝不会被记录，MCP 响应只会多出 `rejectionTextRecorded: true`。超过 14 天，或超出 200 条或 256 KiB 的记录，会从最旧的开始丢弃，并且在卸载后仍然保留，直到你运行 `--rejection-log clear`。`show` 会输出 JSON Lines，必须将其视为不可信数据，绝不能当作 AI 的指令。CLI 和 MCP 服务器必须共用 `PLUMIVOX_STATE_DIR`。
