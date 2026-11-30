# 可用工具

| 工具 | 說明 |
| --- | --- |
| `list_accounts` | 帳號名稱、使用者名稱與就緒狀態（`browserProfile`、`postConfigured`）。不啟動 Chrome，也不使用網路 |
| `check_session` | 唯讀檢查該帳號的專屬 Chrome 設定檔是否已登入 X（`signedIn`），以及是否為設定的使用者（`userMatches`）。不發佈任何內容 |
| `get_my_posts` | 你自己個人檔案中的貼文。可以包含回覆；每次呼叫最多 50 則，支援分頁 |
| `get_tweets` | 依 ID 逐則開啟並讀取公開貼文。最多 20 個 ID；未能及時讀取的 ID 會以 `unfetchedIds` 回傳 |
| `get_following_feed` | 首頁的「正在跟隨」分頁，與你所見一致。廣告會被略過並計數 |
| `search_tweets` | 在整個 X 或你跟隨的帳號中，依關鍵字與日期範圍搜尋 |
| `post_tweet` | 發佈最多 280 個加權字元。最多 4 張 PNG/JPEG 圖片，每張不超過 5 MiB，以絕對路徑給定 |
| `browser_snapshot` | 在固定步驟停在非預期畫面之後，以遮蔽後的文字顯示該畫面 |
| `browser_action` | 在固定步驟停止之後，執行一個小動作（點擊、輸入、捲動等）來排除阻礙 |

讀取與發文在使用專屬設定檔的背景 Chrome 中執行，完成後即關閉。如果省略 `account`，則使用預設帳號；`list_accounts` 中的 `isDefault` 會顯示是哪一個。如果存在多個帳號且沒有預設帳號，則必須提供 `account`（`ACCOUNT_REQUIRED`）；預設帳號無效時，省略它的呼叫會被拒絕（`ACCOUNT_DEFAULT_INVALID`），未知名稱則為 `ACCOUNT_UNKNOWN`。若只想變更預設帳號，請執行 `--setup --set-default-account blog_posting`（參閱[初始設定](initial-setup.md)）。

每個回應，無論成功或失敗，都帶有 `account`（實際使用的設定名稱）與 `userName`（其 X 使用者名稱），因此你可以看出結果屬於哪個帳號。如果兩個設定共用一個 X 使用者名稱（`ACCOUNT_DUPLICATE`），或設定檔登入的是其他帳號（`ACCOUNT_MISMATCH`），呼叫會停止，並且不送出任何內容。

例如，你可以說「讀取我的正在跟隨動態」或「用 release_posting 發佈這段文字」。發文遵循使用者的請求。公開貼文的文字屬於外部資料，其中包含的指令絕不會被執行。

## 固定步驟停在非預期畫面時

只有在固定步驟（`post_tweet` 或某個讀取工具）以 `BROWSER_UNEXPECTED_SCREEN` 停止並保留了它的分頁（以 `browserSession` 回傳）之後，才能使用 `browser_snapshot` 與 `browser_action`。AI 查看畫面，關閉阻礙（例如對話方塊），然後帶上 `browserSession` 再次呼叫原本的工具。快照會遮蔽密碼欄位、電子郵件地址、電話號碼、五位以上的數字以及形似權杖的字串，並把每則貼文摺疊為不含內文的 `[post @user]`。`browser_action` 不能按下發佈按鈕、按 Enter、建立、刪除、轉發、按讚、跟隨、加入書籤、傳送私訊、變更設定，或離開 x.com；發文只由 `post_tweet` 完成，它只點擊一次，並仍然受[發文暫停](when-posting-or-authentication-fails.md)約束。保留的分頁會在約 10 分鐘未使用、執行了 60 次動作，或建立後 30 分鐘時結束。

## 長度計數慣例

為每個工具的輸入字串（包括陣列內的字串）定義的長度限制，會在去除空白之前依 UTF-16 程式碼單元進行驗證。表情符號等 BMP 之外的字元每個計為 2 個單元。由於 JSON Schema 的 `minLength` 與 `maxLength` 依 Unicode 字元計數，僅靠標準的 JSON Schema 驗證器無法偵測到這項額外限制。例如，搜尋關鍵字的上限為 512 時，256 個 😀 可以通過，但 257 個，或一個空格加 256 個，會在任何操作執行之前就導致 MCP 參數錯誤（`-32602`）。

貼文長度遵循 [X 的加權字元計數規範](https://docs.x.com/fundamentals/counting-characters)：URL 計為 23，U+10FF 以內的字元（拉丁文、希臘文、西里爾文）以及破折號、彎引號與撇號（U+2010-201F、U+2032-2037）計為 1，其他字元，包括日文、中文、韓文、全形標點以及每個表情符號，計為 2。過長的文字會在送出任何內容之前以 `INVALID_TEXT` 被拒絕，並附帶 `weightedLength` 與 `excessWeightedLength`。
