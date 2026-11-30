# 系统要求

- Windows x64 或 Apple Silicon Mac（macOS ARM64）。MCP 服务器本身是用 Rust 编写的原生可执行文件，因此无需安装 Node.js 或 Rust。
- Google Chrome。它是唯一受支持的浏览器（没有它，调用会以 `BROWSER_UNAVAILABLE` 失败）。Plumivox 为每个账号使用单独的文件夹（专用配置文件），因此不会触及你日常使用的 Chrome 登录状态和扩展程序。
- Claude Code 或 Codex，作为 MCP 客户端。
- 一个可以登录的 X 账号。登录由你自己在 `plumivox --login` 打开的 Chrome 窗口中完成。
- Windows 和 macOS 上的初始设置使用随附的可执行文件。不需要 PowerShell 7（`pwsh`）。

Plumivox 不需要、不保存、也不会索取你的 X 密码、验证码或 Cookie，也不需要 API 密钥、第三方 API 合同、服务器或代理。读取和发帖在后台的 Chrome（无窗口）中运行，完成后即关闭。
