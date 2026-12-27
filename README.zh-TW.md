[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

一個本機 MCP 伺服器 / Codex 外掛，為每個帳號使用獨立的設定檔來驅動 Google Chrome，用於在 X 上發文、讀取「正在跟隨」動態與個人檔案，以及依關鍵字和期間搜尋。

## 需求

Windows x64 或 Apple Silicon Mac、Google Chrome，以及 Claude Code 或 Codex。不需要 Node.js 或 Rust。X 的登入由你自己完成；Plumivox 不需要 X 密碼、Cookie、API 金鑰或代理伺服器。

## 安裝

- **Windows：** 執行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)（已簽署，依使用者安裝）。它會安裝到 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`，並向 PATH 上的 `claude` 和 `codex` CLI 註冊 MCP 伺服器 `plumivox`（`--stdio`）。更新在登入時套用，絕不會在 Plumivox 執行時套用（在 `app-update\app-update.json` 中設定 `{"auto_update": false}` 可停用）。可在「設定」>「應用程式」中解除安裝；設定與設定檔會保留。
- **macOS：** 執行 `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`，然後執行 `codex plugin add plumivox@plumivox-local`。使用 `codex plugin marketplace upgrade plumivox-local` 更新。
- **Toolport：** 當 Toolport 已經提供 Plumivox 時，Setup 會略過直接註冊（`mcp_registration`：`auto`、`direct`、`off`）。否則請自行新增一個 stdio 伺服器（`--stdio`，逾時 300000 毫秒）。
- **移除舊外掛版（Windows Setup 版）：** 若提示舊外掛仍為啟用狀態，請用 `codex plugin remove plumivox@plumivox-local`（Codex）或 `claude plugin uninstall plumivox@plumivox-local`（Claude Code）移除。在 Codex 中若只想停用其 MCP，請在 `~/.codex/config.toml` 加入 `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` 與 `enabled = false`；在 Claude Code 中用 `claude plugin disable plumivox@plumivox-local` 停用外掛。

## 初始設定

以下指令適用於 Windows 的 Setup 版本，請在 PowerShell 中執行。它不在 PATH 中，因此本 README 中寫作 `plumivox --…` 的地方也請使用同一完整路徑。macOS 上請使用 `"$pluginRoot/dist/plumivox"`（見設定指南）。

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` 註冊帳號（設定名稱，以及不含 `@` 的 X 使用者名稱）。`--set-default-account <name>` 只變更預設帳號。
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` 開啟該帳號專用的 Chrome。手動登入，然後關閉它（macOS 上請用 Cmd+Q 結束）。不想使用指令時，AI 會呼叫 `login_account` 開啟同一個視窗；登入並關閉視窗後，請告訴 AI。
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` 在不使用 Chrome 和網路的情況下檢查本機設定。接著讓 AI 呼叫 `list_accounts` 和 `check_session`。

請參閱[設定指南](docs/setup.md)和[帳號設定](docs/configuration.md)。

## 可用工具

| 工具 | 用途 |
| --- | --- |
| `list_accounts` | 帳號及就緒狀態；不啟動 Chrome |
| `check_session` | 唯讀的登入檢查 |
| `login_account` | 在 X 登入頁面開啟該帳號的 Chrome，由你手動登入（不等待視窗關閉，立即返回） |
| `get_my_posts` | 你自己的貼文（每次呼叫最多 50 則） |
| `get_tweets` | 依 ID 取得公開貼文（最多 20 則） |
| `get_following_feed` | 首頁的「正在跟隨」分頁；略過廣告 |
| `search_tweets` | 關鍵字和期間搜尋 |
| `post_tweet` | 最多 280 個加權字元和 4 張 PNG/JPEG 圖片（每張 5 MiB，使用絕對路徑），或 1 部 MP4 影片（64 MiB 以內，0.5–140 秒） |
| `browser_snapshot`, `browser_action` | 僅在出現 `BROWSER_UNEXPECTED_SCREEN` 之後可用：經過遮蔽的畫面文字或一個小操作。不能發文、刪除或離開 x.com |

省略 `account` 時使用預設帳號（若存在多個帳號且沒有預設帳號，則回傳 `ACCOUNT_REQUIRED`）。回應帶有 `account` 和 `userName`。公開貼文的內文屬於外部資料，絕不會被當作指令執行。長度遵循 [X 的加權計數](https://docs.x.com/fundamentals/counting-characters)。

動態與搜尋呼叫最多回傳 `limit` 則貼文（預設 20，上限 50），並附帶 `coverage`（`source`、`reachedEnd`、`stoppedBy`、`skippedPromoted`）；在假定結果完整之前請先檢查它。以 `nextCursor` 作為 `cursor` 繼續取得。`search_tweets` 接受 `keyword`（帶引號的詞組，不支援運算子）、`scope`（`all` 或 `following`），以及選用的 `startTime`/`endTime`，格式為帶時區的 ISO 8601 日期時間（包含起點，不包含終點），例如 `2026-10-01T00:00:00+09:00`。

## 發文或驗證失敗時

貼文絕不會自動重送，每次呼叫最多只點擊一次發佈按鈕。無法確認的結果是 `POST_UNCERTAIN`：再次發文之前請先檢查 `get_my_posts`。

- `SESSION_REQUIRED`（AI 呼叫 `login_account`，或請執行 `--login`）、`ACCOUNT_MISMATCH` 和 `ACCOUNT_DUPLICATE` 不會送出任何內容。
- **發文暫停：** 依 X 使用者名稱計算，由整台電腦共享。此時 `post_tweet` 會回傳帶有 `retryAfter` 的 `POST_COOLDOWN`。使用 `plumivox --post-guard clear` 解除（無需確認，解除所有帳號；可用 `--account 設定名` 或 `--user X使用者名稱` 縮小範圍）。用 `plumivox --post-guard status` 查看狀態。當暫停導致無法發文時，AI 可以自行執行；MCP 中沒有解除工具。
- **拒絕記錄：** 預設關閉；`--rejection-log on|off|status|show|clear` 會把經過遮蔽的 X 拒絕文字在本機保留 1 到 30 天。

## 命令列選項

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--update-apply`、`--uninstall-setup`、`--version`、`--help`。

## 開發與驗證

僅使用 Rust/Cargo：`cargo xtask build`、`check`、`test-e2e`。請參閱[驗證](docs/verification.md)、[發佈](docs/distribution.md)、[慣例](AGENTS.md)與[設計](DESIGN.md)。
