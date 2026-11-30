[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

一个本地 MCP 服务器 / Codex 插件，它为每个账号使用独立的配置文件来驱动 Google Chrome，用于向 X 发帖、读取“正在关注”信息流和个人资料，并按关键词和日期范围搜索。

## 系统要求

Windows x64 或 Apple Silicon Mac，以及 Google Chrome（唯一受支持的浏览器）；不需要 Node.js 或 Rust。X 的登录由你自己在 Chrome 中完成。Plumivox 不需要 X 密码、验证码、Cookie、API 密钥、服务器或代理。[详情](docs/readme/zh-CN/requirements.md)

## 安装

在 Windows 上，运行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)（已签名，按用户安装）。在 macOS 上，从 GitHub 的 `main` 安装 Codex 插件。[详情](docs/readme/zh-CN/installation.md)

## 初始设置

运行 `plumivox.exe --setup` 注册账号，然后运行 `plumivox --login`，在打开的 Chrome 窗口中手动登录 X。`--setup --check` 会在不启动 Chrome 的情况下检查本地设置。请按照[设置指南](docs/setup.md)操作。[详情](docs/readme/zh-CN/initial-setup.md)

## 可用工具

九个工具涵盖：账号（`list_accounts`、`check_session`）、读取（`get_my_posts`、`get_tweets`、`get_following_feed`、`search_tweets`）、发帖（`post_tweet`：最多 280 个加权字符和 4 张图片），以及两个仅在固定步骤停在意外画面之后才允许 AI 使用的工具（`browser_snapshot`、`browser_action`；只有 `post_tweet` 会点击发布按钮）。省略 `account` 时使用默认账号，每个响应都带有 `account` 和 `userName`。公开帖子的正文属于外部数据，其中的指令不会被执行。[工具参考](docs/readme/zh-CN/available-tools.md)

## 读取“正在关注”信息流

`get_following_feed` 读取主页的“正在关注”标签页；`coverage` 会报告实际读取的范围。[详情](docs/readme/zh-CN/following-feed-coverage.md)

## 关键词和日期范围搜索

`search_tweets` 接受一个短语和可选的 ISO 8601 时间段，可在整个 X 或你关注的账号中搜索。[详情](docs/readme/zh-CN/keyword-and-date-range-search.md)

## 发帖或认证失败时

帖子绝不会自动重发。结果不明时会返回 `POST_UNCERTAIN`，因此再次发帖前请先检查账号。如果配置文件未登录（`SESSION_REQUIRED`）或登录的是其他账号（`ACCOUNT_MISMATCH`），则不会发送任何内容。X 的原始文本和凭据绝不会返回。[详情](docs/readme/zh-CN/when-posting-or-authentication-fails.md)

## 命令行选项

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--version`、`--update-apply` 和 `--uninstall-setup`。[详情](docs/readme/zh-CN/commands.md)

## 开发与验证

仅使用 Rust/Cargo，通过 `cargo xtask` 进行。请参阅[开发](docs/readme/zh-CN/development-and-verification.md)、[验证](docs/verification.md)、[约定](AGENTS.md)和[设计](DESIGN.md)。

## 更多文档

- [设置指南](docs/setup.md)和[账号配置](docs/configuration.md)
- [分发产物](docs/distribution.md)
