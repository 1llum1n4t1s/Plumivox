# 命令列選項

`plumivox.exe`（macOS 上為 `plumivox`）的選項。不帶選項時，在終端機中啟動 Setup 安裝版會顯示入門指南；否則執行 stdio MCP 伺服器。

| 選項 | 用途 |
| --- | --- |
| `--stdio` | 執行 stdio MCP 伺服器（供 Claude Code 與 Codex 使用） |
| `--setup [options]` | 以互動方式註冊 X 帳號（設定名稱、預設帳號、X 使用者名稱） |
| `--login [--account NAME]` | 用該帳號的專屬設定檔開啟 Chrome，以便你手動登入 X（等待到你關閉視窗；在 macOS 上為按 Cmd+Q 結束 Chrome） |
| `--post-guard status` 或 `clear [--account NAME \| --user NAME]` | 查看並解除發文暫停 |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | 限時的本機記錄，記錄經過遮蔽處理的 X 拒絕文字（預設關閉） |
| `--update-apply` | 在沒有其他 Plumivox 程序執行時套用已下載的更新（登入時執行） |
| `--uninstall-setup [--apply]` | 移除 Setup 安裝版的註冊（先查看計畫，再加上 `--apply`） |
| `--version` | 顯示版本 |
| `--help` | 以你的語言顯示用法 |

`--setup` 的選項：

| 選項 | 用途 |
| --- | --- |
| `--check` | 在本機檢查設定、設定檔資料夾與 Chrome 的位置。不啟動 Chrome，也不存取網路 |
| `--login` / `--no-login` | 在新增帳號後立即登入，或只顯示方法（預設：詢問） |
| `--settings-path <path>` | 使用此設定檔案（不含連結的絕對路徑；Setup 安裝資料夾會被拒絕） |
| `--account <name>` | 要新增的設定名稱（預設 `main`） |
| `--default-account <name>` | 新增時記錄的預設帳號 |
| `--set-default-account <name>` | 僅變更預設帳號 |

結束碼：`--login` 回傳 0（已以設定的使用者登入）、1（失敗或未登入）、2（參數無效）、3（登入的是其他帳號，或無法驗證）。`--post-guard clear` 需要一個互動式終端機，你要在其中輸入顯示的名稱（或 `all`）：0 表示成功，1 表示儲存錯誤或有貼文正在傳送，2 表示參數無效、不是終端機或輸入不一致。名稱中包含 X 使用者名稱的設定會儲存為 `<user>`，必須用 `--user` 解除。`plumivox --post-guard`、`--rejection-log` 與 MCP 伺服器必須共用同一個 `PLUMIVOX_STATE_DIR`。顯示語言依序遵循 `PLUMIVOX_LANGUAGE` 與你的作業系統（九種語言；MCP 工具文字維持英文）。

Plumivox 不再有受管理代理伺服器選項（`--proxy-daemon`、`--relay-log`、`--prepare-key`、`--private-key-path`、`--api-key`）；它們會被當作未知參數而拒絕。
