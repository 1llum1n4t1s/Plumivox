# 安裝

## Windows：使用 Setup 安裝（建議）

1. 下載並執行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)。它依使用者安裝，不需要系統管理員權限。Setup 由作者進行了程式碼簽署（`Open Source Developer Yuichiro Shinozaki`）。
2. 它會安裝到 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`，如果 PATH 中有 `claude` 與 `codex` CLI，它會自動向 Claude Code（依使用者）與 Codex 註冊 MCP 伺服器 `plumivox`（參數 `--stdio`）。如果找不到這些 CLI，請稍後再安裝；註冊會在你下次登入時，或從開始功能表啟動 Plumivox 時進行。
3. 依照安裝完成後立即顯示的畫面指引，在終端機中執行 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` 以完成[初始設定](initial-setup.md)，其中包含在 Chrome 中登入 X。Claude Code 與 Codex 可從新的工作階段開始使用 Plumivox。

## 以外掛安裝（macOS / 舊方式）

在 Setup 發佈開始之前，macOS（Apple Silicon）請使用此方式；它在 Windows 上也仍然可用。

從 GitHub 儲存庫 `main` 的最新提交安裝。它不會參照你的開發用複本，也不會固定到標籤或提交 SHA。

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` 是市集的識別碼。由於外掛隨附了適用於 Windows x64 的 `dist/plumivox.exe` 與適用於 Apple Silicon Mac 的 `dist/plumivox`（ARM64），你不需要安裝相依套件，也不需要手動新增 MCP 設定。開發用 CI 會把驗證過的產物儲存到 Cloudflare R2；[產物的儲存與取得程序](../../distribution.md)是給開發者看的，外掛使用者不需要任何 R2 設定。

要更新，請取得 `main` 的最新狀態，然後重新啟動 Codex 以載入它。請在清單的 `installed` 下確認版本；對已安裝的外掛不要再次執行 `add`。

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

關於如何從 GitHub 註冊與更新，請參閱 [Codex 外掛文件](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli)。

## 更新與解除安裝（Windows Setup）

更新是自動的。MCP 伺服器執行期間，它會從 R2（`https://plumivox-updates.kagayoi.com/velopack/`）下載新版本，並在電腦登入時、且僅在 Plumivox 未執行時套用；如果正在執行，更新會等到下次登入，不會強制終止任何程序。套用之前會驗證簽署者。若要停用自動更新，請將 `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` 設為 `{"auto_update": false}`。活動記錄在同一資料夾的 `app-update.log` 中。

若要解除安裝，請在「設定」>「應用程式」下選取 Plumivox。這只會移除指向此次安裝的 Claude Code 與 Codex 的 `plumivox` 註冊，以及登入時更新的註冊。設定與設定檔的資料資料夾（`%LOCALAPPDATA%\Kagayoi\Plumivox`，其中包含專屬的 Chrome 設定檔）會保留，Toolport 中的 `plumivox` 伺服器也會保留，需要你自己移除。如果只想事先移除這些註冊，請用 `plumivox.exe --uninstall-setup` 查看計畫，並用 `--uninstall-setup --apply` 執行。

## 從外掛遷移到 Setup

Setup 會把指向舊外掛 `dist` 之類位置的同名 `plumivox` 註冊，取代為指向安裝位置的註冊。外掛本身提供的 MCP 伺服器（`plumivox@plumivox-local`）是獨立的註冊，因此為避免透過兩條路徑啟動 Plumivox，請將其關閉或移除外掛：在 Codex 中依下方所示加入 `enabled = false`（或移除外掛）；在 Claude Code 中，從 `/plugin` 停用或解除安裝它。Codex 會優先使用同名註冊而非外掛的 MCP，但 Claude Code 可能會同時啟動兩者。

Setup 絕不會修改 Codex 或 Claude Code 的設定，也不會修改 Toolport 的註冊；它只會發出警告（在啟動 Plumivox 時顯示的指引中、在 `app-update.log` 中，以及作為 `app-update\setup-registration.json` 中的 `legacyPlugins`）。

## 透過 Toolport 使用 Plumivox

你可以只把 MCP 伺服器註冊到 Toolport。Plumivox 不會修改 Toolport 的註冊，因此請自行新增這個 stdio 伺服器。不要使用開發用複本或帶版本號的安裝快取。

- 名稱：`plumivox`
- 命令：Setup 版為 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`（展開後的路徑；`current` 在更新後保持不變；不要把執行檔複製到別處，因為複本不會被更新）。外掛版為 `<取得的根目錄>/dist/plumivox.exe`（Windows）或 `<取得的根目錄>/dist/plumivox`（macOS），其中根目錄由 `codex plugin marketplace list` 針對 `plumivox-local` 顯示
- 參數：`--stdio`
- 工作目錄：你的主目錄
- 要求逾時：300000 毫秒（瀏覽器讀取可能需要一些時間）

在 Codex 使用的 Toolport 設定檔中啟用它，用 `server="plumivox"` 的 `toolport_search_tools` 確認 9 個工具，呼叫 `list_accounts`，然後停用直接連線。對於外掛版，請保持外掛啟用以使用其設定技能，並把下面的內容加入 Codex 的 `config.toml`，然後重新啟動 Codex：

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

要更新外掛版，請先在 Toolport 中停用 `plumivox`，以免執行檔被鎖定，然後執行 `codex plugin marketplace upgrade plumivox-local`，再重新啟用它。

### 略過直接註冊（Setup 版）

針對每個用戶端（Claude Code 的 `~/.claude.json`、Codex 的 `~/.codex/config.toml`），只有在 Toolport 閘道已註冊且存在，並且 Toolport 登錄在該閘道的設定檔中有一個已啟用的伺服器，其 `command` 的檔名（不區分大小寫，不含 `.exe`）為 `plumivox` 且以 `--stdio` 啟動時，Setup 才會略過直接註冊。無法判斷時，Setup 會直接註冊。Setup 絕不會重新加入你已移除的用戶端，或你在 Toolport 中停用的伺服器，也絕不會移除直接註冊：如果你是之後才加入 Toolport 的，請用 `codex mcp remove plumivox` 與 `claude mcp remove plumivox --scope user` 移除它們。

如果該 Toolport 伺服器啟動的執行檔與此 Setup 的不同（舊外掛的 `dist`、複本等），Setup 仍會略過直接註冊，但會在啟動指引與 `app-update.log` 中發出警告。請把 command 指向 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`；下次啟動時警告就會消失。對於 Codex，抑制舊外掛 MCP 的正是直接註冊，所以如果 Setup 略過了它而舊外掛仍處於啟用狀態，Plumivox 可能會啟動兩次；請停用或移除該外掛。

請在資料資料夾的 `app-update\app-update.json` 中設定 `mcp_registration`：

| 值 | 行為 |
|---|---|
| `auto`（預設） | 當 Toolport 提供 Plumivox 時略過。 |
| `direct` | 一律直接註冊。 |
| `off` | 從不自動新增註冊；解除安裝時仍會移除它們。 |
