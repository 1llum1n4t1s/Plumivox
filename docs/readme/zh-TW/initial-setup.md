# 初始設定

Plumivox 透過一個為每個帳號設有專屬設定檔的 Chrome 來讀取與發文。設定分為兩部分：註冊帳號，以及由你自己在該 Chrome 中登入 X。任何機密資訊都不會經過對話。完整的操作流程請參閱[設定指南](../../setup.md)。

## 1. 註冊帳號

執行 `plumivox.exe --setup`（Setup 安裝版為 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`；外掛版為隨附的 `dist/plumivox.exe` 或 `dist/plumivox`）。你也可以請 Claude Code 或 Codex「設定 Plumivox」，隨附的 `setup-plumivox` 技能會引導你。它會依序詢問：

1. 帳號設定名稱（預設 `main`）。這是設定的名稱，不是你的 X 使用者名稱。
2. 預設帳號，僅在已有設定且沒有任何一個是預設帳號時詢問。第一個帳號會自動成為預設帳號。
3. 你的 X 使用者名稱（不含 `@`，1 到 15 個字母、數字或底線）。
4. 是否現在開啟 Chrome 登入（`--login` 不詢問直接開始，`--no-login` 只顯示方法）。

同一個 X 使用者名稱以第二個設定名稱註冊會被拒絕（`USER_DUPLICATE`），並且絕不會覆寫既有設定。之後若只想變更預設帳號，請執行 `--setup --set-default-account <名稱>`。

## 2. 登入 X

`plumivox --login [--account NAME]` 會用該帳號的專屬設定檔開啟一個 Chrome 視窗，並顯示 X 的登入頁面。你在該視窗中自己輸入使用者名稱、密碼與兩步驟驗證碼；在此期間 Plumivox 不會連線到瀏覽器，會不限時間地等待你關閉 Chrome 視窗，之後無介面地檢查一次已登入的帳號是否為設定的使用者。此 Chrome 不帶偵錯連接埠啟動，因為 X 在帶偵錯連接埠的瀏覽器中不通過手機號碼與密碼的身分驗證。在 macOS 上，關閉最後一個視窗並不會結束 Chrome，請改用 Cmd+Q 結束。如果其他 Chrome 正在使用該設定檔，請先關閉再重新執行。登入狀態保留在專屬設定檔中。

如果你登入的是其他帳號，`--login` 以結束碼 3 結束；請在該設定檔的 Chrome 中登出，再重新執行 `--login`。結束碼：0 表示已以設定的使用者登入，1 表示失敗或未登入，2 表示參數無效，3 表示登入的是其他帳號或無法驗證。如果之後工作階段過期，請再次執行 `--login`。

## 3. 不發文的檢查

`plumivox --setup --check` 會檢查設定檔案、帳號與使用者名稱、設定檔資料夾、Google Chrome 的位置以及檔案權限。它不會啟動 Chrome、不使用網路、不發文，也不登入。若要檢查登入本身，請重新啟動你的 MCP 用戶端，並請 AI 呼叫 `list_accounts`（`browserProfile` 應為 `present`）與 `check_session`，後者應回傳 `signedIn: true` 與 `userMatches: true`。`check_session` 只是在背景 Chrome 中開啟 X 首頁並隨後關閉，不會發佈任何內容。

## 設定的存放位置

只會儲存 `user_name` 與預設帳號。在 Windows 上，設定檔案是 `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`；在 macOS 上是 `~/Library/Application Support/Kagayoi/Plumivox/settings.json`。如果存在 `~/dev/Secret/secrets.json`，則會使用它，`PLUMIVOX_SECRETS_FILE` 可以選擇另一個檔案。優先順序規則請參閱[設定](../../configuration.md)。

如果存在早期版本的 `twitterapi_io` 區段而沒有 `x_accounts`，設定時只會從中複製設定名稱、使用者名稱與預設帳號。Plumivox 不再使用該區段，絕不會讀取其中的機密值，也絕不會刪除它或更舊的檔案；你不再需要的內容請自行刪除。

## 多個帳號

每個帳號都有自己的 X 使用者名稱與自己的 Chrome 設定檔（以使用者名稱命名），因此登入狀態不會混在一起。兩個設定使用同一個 X 使用者名稱會以 `ACCOUNT_DUPLICATE` 被拒絕，並且不會送出任何內容。如果某個設定檔登入的是其他 X 帳號，讀取與發文會以 `ACCOUNT_MISMATCH` 停止；請在 Chrome 中登出，並用 `--login` 以已設定的使用者登入。
