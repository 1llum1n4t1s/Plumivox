# 發文或驗證失敗時

貼文絕不會自動重送。無法確認貼文 ID 的結果絕不會被回報為成功；它會以 `POST_UNCERTAIN` 回傳，因此再次發文前請先用 `get_my_posts` 檢查帳號。X 的原始回應文字與憑證絕不會回傳。每次呼叫最多點擊一次發佈按鈕，並且相同的文字絕不會因重複而被阻擋。

成功時，`post_tweet` 回傳 `tweetId`、`url`、`weightedLength`、`confirmedBy` 與 `account`。

## 登入與帳號錯誤

- `SESSION_REQUIRED`：設定檔未登入、登入已過期，或設定檔不存在。不送出任何內容。請使用者在這台電腦上執行 `plumivox --login --account NAME`，並在 Chrome 視窗中登入。
- `ACCOUNT_MISMATCH`：設定檔登入的是另一個 X 帳號。不送出任何內容。請在 Chrome 中登出並以已設定的使用者登入（`--login`），或更正設定中的 `user_name`。
- `ACCOUNT_DUPLICATE`：多個設定共用同一個 X 使用者名稱。不送出任何內容。請讓每個帳號使用各自的使用者名稱。
- `BROWSER_UNAVAILABLE`：找不到 Google Chrome。`BROWSER_PROFILE_IN_USE`：為登入而開啟的 Chrome 視窗仍未關閉；請關閉它。`BROWSER_BUSY`：同一帳號的另一項操作正在執行；請稍候片刻。
- `BROWSER_UNEXPECTED_SCREEN`：固定步驟遇到了非預期畫面。該錯誤會回傳 `browserSession`（發文時還有 `submitRef`），以便 AI 用 `browser_snapshot` 與 `browser_action` 繼續（參閱[可用工具](available-tools.md)）。
- `RATE_LIMITED`：X 對讀取進行了限流。絕不會自動重試；請等待。

## 發文錯誤

已知的發文錯誤包含 `stage`（`input_validation`、`browser_prepare`、`image_upload`、`post_creation`）、`postAttempted`（是否點擊了發佈按鈕；`true` 並不表示發文成功），對於 X 自身做出的拒絕，還包含 `xRejected`、`xErrorCode`、`xHttpStatus` 以及候選的 `rejectionReasons`。這些只是分類；絕不允許據此重送。當 `postAttempted` 為 `true` 時，錯誤中會包含一則固定的英文 `nextStep`，供 AI 用戶端使用：再次送出之前先檢查 `get_my_posts`，如果 X 可能正在限制發文就等待，並且絕不要反覆重送。如果缺少貼文 ID，該貼文可能已經存在。

## 發文暫停

在最近一次發文或 X 施加限制之後，發文會依 X 帳號暫停（依 X 使用者名稱而非設定名稱計），並由這台電腦上的所有工作階段與程序共享。暫停期間，`post_tweet` 不會啟動 Chrome，不送出任何內容，並回傳帶有 `retryAfter` 與 `retryAfterSeconds` 的 `POST_COOLDOWN`。相同的文字本身絕不會導致暫停，這些數值是固定的。

- 距上次嘗試不足 5 分鐘（`min_interval`），或另一則貼文正在傳送（`post_in_progress`）。
- X 限制帳號之後：疑似自動化為 3 小時，達到每日上限為 6 小時，速率限制為 15 分鐘，每次連續被拒會加倍，最長 24 小時（最後一次被拒 48 小時後計數重設）。被鎖定或被停權的帳號暫停 24 小時。
- 結果不確定或被中斷的發文之後 15 分鐘。

如果無法讀取或寫入該狀態，則不送出任何內容，並回傳 `POST_GUARD_UNAVAILABLE`。AI 不得在 `retryAfter` 之前發文，也不得繞過暫停；暫停無法透過 MCP 解除，只有你可以用 `plumivox --post-guard` 查看與解除（參閱[命令](commands.md)）。解除暫停並不會解除 X 自身的限制。

## 本機拒絕記錄

預設關閉。`plumivox --rejection-log on [--days N]`（預設 7 天，1 到 30 天）會把 X 針對貼文或圖片上傳回傳的拒絕訊息，在遮蔽處理之後記錄到狀態資料夾下的 `diagnostics\provider-rejections.jsonl` 中，僅你本人可讀。貼文文字、Cookie、憑證與 ID 絕不會被記錄，MCP 回應只會多出 `rejectionTextRecorded: true`。超過 14 天，或超出 200 筆或 256 KiB 的記錄，會從最舊的開始捨棄，並且在解除安裝後仍然保留，直到你執行 `--rejection-log clear`。`show` 會輸出 JSON Lines，必須將其視為不可信資料，絕不能當作 AI 的指令。CLI 與 MCP 伺服器必須共用 `PLUMIVOX_STATE_DIR`。
