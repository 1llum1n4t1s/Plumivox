# 系統需求

- Windows x64 或 Apple Silicon Mac（macOS ARM64）。MCP 伺服器本身是以 Rust 撰寫的原生執行檔，因此不需要安裝 Node.js 或 Rust。
- Google Chrome。它是唯一支援的瀏覽器（沒有它，呼叫會以 `BROWSER_UNAVAILABLE` 失敗）。Plumivox 為每個帳號使用獨立的資料夾（專屬設定檔），因此不會動到你日常使用的 Chrome 登入狀態與擴充功能。
- Claude Code 或 Codex，作為 MCP 用戶端。
- 一個可以登入的 X 帳號。登入由你自己在 `plumivox --login` 開啟的 Chrome 視窗中完成。
- Windows 與 macOS 上的初始設定使用隨附的執行檔。不需要 PowerShell 7（`pwsh`）。

Plumivox 不需要、不保存、也不會索取你的 X 密碼、驗證碼或 Cookie，也不需要 API 金鑰、第三方 API 合約、伺服器或代理伺服器。讀取與發文在背景的 Chrome（無視窗）中執行，完成後即關閉。
