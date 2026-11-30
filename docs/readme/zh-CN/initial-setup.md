# 初始设置

Plumivox 通过一个为每个账号设有专用配置文件的 Chrome 来读取和发帖。设置分为两部分：注册账号，以及由你自己在该 Chrome 中登录 X。任何机密信息都不会经过对话。完整的操作流程请参阅[设置指南](../../setup.md)。

## 1. 注册账号

运行 `plumivox.exe --setup`（Setup 安装版为 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`；插件版为随附的 `dist/plumivox.exe` 或 `dist/plumivox`）。你也可以让 Claude Code 或 Codex“设置 Plumivox”，随附的 `setup-plumivox` 技能会引导你。它会按顺序询问：

1. 账号设置名称（默认 `main`）。这是设置的名称，不是你的 X 用户名。
2. 默认账号，仅在已有设置且没有任何一个是默认账号时询问。第一个账号会自动成为默认账号。
3. 你的 X 用户名（不带 `@`，1 到 15 个字母、数字或下划线）。
4. 是否现在打开 Chrome 登录（`--login` 不询问直接开始，`--no-login` 只显示方法）。

同一个 X 用户名用第二个设置名称注册会被拒绝（`USER_DUPLICATE`），并且绝不会覆盖已有设置。之后若只想更改默认账号，请运行 `--setup --set-default-account <名称>`。

## 2. 登录 X

`plumivox --login [--account NAME]` 会用该账号的专用配置文件打开一个 Chrome 窗口，并显示 X 的登录页面。你在该窗口中自己输入用户名、密码和两步验证码；在此期间 Plumivox 不会连接浏览器，会不限时间地等待你关闭 Chrome 窗口，之后无界面地检查一次已登录的账号是否为配置的用户。该 Chrome 不带调试端口启动，因为 X 在带调试端口的浏览器中不通过手机号和密码的身份验证。在 macOS 上，关闭最后一个窗口并不会结束 Chrome，请改用 Cmd+Q 退出。如果其他 Chrome 正在使用该配置文件，请先关闭它再重新运行。登录状态保留在专用配置文件中。

如果你登录的是其他账号，`--login` 以退出码 3 结束；请在该配置文件的 Chrome 中退出登录，再重新运行 `--login`。退出码：0 表示已以配置的用户登录，1 表示失败或未登录，2 表示参数无效，3 表示登录的是其他账号或无法验证。如果之后会话过期，请再次运行 `--login`。

## 3. 不发帖的检查

`plumivox --setup --check` 会检查设置文件、账号和用户名、配置文件夹、Google Chrome 的位置以及文件权限。它不会启动 Chrome、不使用网络、不发帖，也不登录。要检查登录本身，请重启你的 MCP 客户端，并让 AI 调用 `list_accounts`（`browserProfile` 应为 `present`）和 `check_session`，后者应返回 `signedIn: true` 和 `userMatches: true`。`check_session` 只是在后台 Chrome 中打开 X 主页并随后关闭，不会发布任何内容。

## 设置的存放位置

只保存 `user_name` 和默认账号。在 Windows 上，设置文件是 `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`；在 macOS 上是 `~/Library/Application Support/Kagayoi/Plumivox/settings.json`。如果存在 `~/dev/Secret/secrets.json`，则会使用它，`PLUMIVOX_SECRETS_FILE` 可以选择另一个文件。优先级规则请参阅[配置](../../configuration.md)。

如果存在早期版本的 `twitterapi_io` 节而没有 `x_accounts`，设置时只会从中复制设置名称、用户名和默认账号。Plumivox 不再使用该节，绝不会读取其中的机密值，也绝不会删除它或更旧的文件；你不再需要的内容请自行删除。

## 多个账号

每个账号都有自己的 X 用户名和自己的 Chrome 配置文件（以用户名命名），因此登录状态不会混在一起。两个设置使用同一个 X 用户名会以 `ACCOUNT_DUPLICATE` 被拒绝，并且不会发送任何内容。如果某个配置文件登录的是其他 X 账号，读取和发帖会以 `ACCOUNT_MISMATCH` 停止；请在 Chrome 中退出登录，并用 `--login` 以已配置的用户登录。
