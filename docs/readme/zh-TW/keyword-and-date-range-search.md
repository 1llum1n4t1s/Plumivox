# 關鍵字與日期範圍搜尋

你可以說「在整個 X 中搜尋 10 月 1 日到 7 日關於語音辨識的貼文」，或「用同樣的條件搜尋我跟隨的帳號」。`search_tweets` 在已登入的專屬 Chrome 設定檔中使用 X 的搜尋頁面（「最新」分頁），並回傳每則貼文的內文、作者、日期與時間以及 URL。不執行語意搜尋。

`scope` 為 `all`（預設，整個 X 的貼文）或 `following`（X 搜尋中的「你跟隨的人」篩選）。`keyword` 為必填，並作為帶引號的詞組進行搜尋；其中包含 `OR` 或 `from:` 並不會讓它們成為搜尋運算子。

`startTime` 與 `endTime` 是選用的、帶時區的 ISO 8601 日期時間，精確度為秒。該期間包含起點而不包含終點。不要只指定日期；請把所要求的日期與時區換算成日期時間。例如，日本時間的 10 月 1 日到 7 日為：

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

一次呼叫會把結果捲動幾次，並回傳最多 `limit` 則貼文（預設 20，最多 50）以及 `coverage`，詳見[讀取「正在跟隨」動態](following-feed-coverage.md)。要繼續，請傳入相同的 `scope`、`keyword` 與期間，並把 `nextCursor` 作為 `cursor`；搜尋會針對該期間中更早的部分重新開啟。若要變更帳號、範圍、關鍵字或期間，請捨棄游標並開始新的搜尋。不保證涵蓋該期間內的每一則貼文。

`maxAccounts` 與 `followingCursor` 參數已不再存在。錯誤與讀取時相同：`SESSION_REQUIRED`、`ACCOUNT_MISMATCH`、`RATE_LIMITED` 與 `BROWSER_UNEXPECTED_SCREEN`。
