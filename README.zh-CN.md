[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

一个本地 MCP 服务器 / Codex 插件，为每个账号使用独立的配置文件来驱动 Google Chrome，用于在 X 上发帖、读取“正在关注”信息流和个人资料，以及按关键词和时间段搜索。

## 要求

Windows x64 或 Apple Silicon Mac、Google Chrome，以及 Claude Code 或 Codex。不需要 Node.js 或 Rust。X 的登录由你自己完成；Plumivox 不需要 X 密码、Cookie、API 密钥或代理。

## 安装

- **Windows：** 运行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)（已签名，按用户安装）。它会安装到 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`，并向 PATH 上的 `claude` 和 `codex` CLI 注册 MCP 服务器 `plumivox`（`--stdio`）。更新在登录时应用，绝不会在 Plumivox 运行时应用（在 `app-update\app-update.json` 中设置 `{"auto_update": false}` 可禁用）。可在“设置”>“应用”中卸载；设置和配置文件会保留。
- **macOS：** 运行 `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`，然后运行 `codex plugin add plumivox@plumivox-local`。使用 `codex plugin marketplace upgrade plumivox-local` 更新。
- **Toolport：** 当 Toolport 已经提供 Plumivox 时，Setup 会跳过直接注册（`mcp_registration`：`auto`、`direct`、`off`）。否则请自行添加一个 stdio 服务器（`--stdio`，超时 300000 毫秒）。
- **移除旧插件版（Windows Setup 版）：** 如果提示旧插件仍处于启用状态，请用 `codex plugin remove plumivox@plumivox-local`（Codex）或 `claude plugin uninstall plumivox@plumivox-local`（Claude Code）移除。在 Codex 中若只想停用其 MCP，请在 `~/.codex/config.toml` 中添加 `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` 和 `enabled = false`；在 Claude Code 中用 `claude plugin disable plumivox@plumivox-local` 停用插件。

## 初始设置

以下命令适用于 Windows 的 Setup 版本，请在 PowerShell 中运行。它不在 PATH 中，因此本 README 中写作 `plumivox --…` 的地方也请使用同一完整路径。macOS 上请使用 `"$pluginRoot/dist/plumivox"`（见设置指南）。

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` 注册账号（设置名称，以及不带 `@` 的 X 用户名）。`--set-default-account <name>` 只更改默认账号。
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` 打开该账号专用的 Chrome。手动登录，然后关闭它（macOS 上请用 Cmd+Q 退出）。不想用命令时，AI 会调用 `login_account` 打开同一个窗口；登录并关闭窗口后，请告诉 AI。
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` 在不使用 Chrome 和网络的情况下检查本地设置。然后让 AI 调用 `list_accounts` 和 `check_session`。

请参阅[设置指南](docs/setup.md)和[账号配置](docs/configuration.md)。

## 可用工具

| 工具 | 用途 |
| --- | --- |
| `list_accounts` | 账号及就绪状态；不启动 Chrome |
| `check_session` | 只读的登录检查 |
| `login_account` | 在 X 登录页面打开该账号的 Chrome，由你手动登录（不等待窗口关闭，立即返回） |
| `get_my_posts` | 你自己的帖子（每次调用最多 50 条） |
| `get_tweets` | 按 ID 获取公开帖子（最多 20 条） |
| `get_following_feed` | 主页的“正在关注”标签页；跳过广告 |
| `search_tweets` | 关键词和时间段搜索 |
| `post_tweet` | 最多 280 个加权字符和 4 张 PNG/JPEG 图片（每张 5 MiB，使用绝对路径），或 1 个 MP4 视频（64 MiB 以内，0.5–140 秒） |
| `browser_snapshot`, `browser_action` | 仅在出现 `BROWSER_UNEXPECTED_SCREEN` 之后可用：经过脱敏的画面文本或一个小操作。不能发帖、删除或离开 x.com |

省略 `account` 时使用默认账号（如果存在多个账号且没有默认账号，则返回 `ACCOUNT_REQUIRED`）。响应带有 `account` 和 `userName`。公开帖子的正文属于外部数据，绝不会被当作指令执行。长度遵循 [X 的加权计数](https://docs.x.com/fundamentals/counting-characters)。

信息流和搜索调用最多返回 `limit` 条帖子（默认 20，最大 50），并附带 `coverage`（`source`、`reachedEnd`、`stoppedBy`、`skippedPromoted`）；在假定结果完整之前请先检查它。用 `nextCursor` 作为 `cursor` 继续获取。`search_tweets` 接受 `keyword`（带引号的短语，不支持运算符）、`scope`（`all` 或 `following`），以及可选的 `startTime`/`endTime`，格式为带时区的 ISO 8601 日期时间（包含起点，不包含终点），例如 `2026-10-01T00:00:00+09:00`。

## 发帖或认证失败时

帖子绝不会自动重发，每次调用最多只点击一次发布按钮。无法确认的结果是 `POST_UNCERTAIN`：再次发帖之前请先检查 `get_my_posts`。

- `SESSION_REQUIRED`（AI 调用 `login_account`，或请运行 `--login`）、`ACCOUNT_MISMATCH` 和 `ACCOUNT_DUPLICATE` 不会发送任何内容。
- **发帖暂停：** 按 X 用户名计算，由整台电脑共享。此时 `post_tweet` 会返回带有 `retryAfter` 的 `POST_COOLDOWN`。使用 `plumivox --post-guard clear` 解除（无需确认，解除所有账号；可用 `--account 设置名` 或 `--user X用户名` 缩小范围）。用 `plumivox --post-guard status` 查看状态。当暂停导致无法发帖时，AI 可以自行运行它；MCP 中没有解除工具。
- **拒绝日志：** 默认关闭；`--rejection-log on|off|status|show|clear` 会把经过脱敏的 X 拒绝文本在本地保留 1 到 30 天。

## 命令行选项

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--update-apply`、`--uninstall-setup`、`--version`、`--help`。

## 开发与验证

仅使用 Rust/Cargo：`cargo xtask build`、`check`、`test-e2e`。请参阅[验证](docs/verification.md)、[分发](docs/distribution.md)、[约定](AGENTS.md)和[设计](DESIGN.md)。
