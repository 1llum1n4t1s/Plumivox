# 关键词和日期范围搜索

你可以说“在整个 X 中搜索 10 月 1 日到 7 日关于语音识别的帖子”，或“用同样的条件搜索我关注的账号”。`search_tweets` 在已登录的专用 Chrome 配置文件中使用 X 的搜索页面（“最新”标签页），并返回每条帖子的正文、作者、日期和时间以及 URL。不执行语义搜索。

`scope` 为 `all`（默认，整个 X 的帖子）或 `following`（X 搜索中的“你关注的人”筛选）。`keyword` 为必填，并作为带引号的短语进行搜索；其中包含 `OR` 或 `from:` 并不会让它们成为搜索运算符。

`startTime` 和 `endTime` 是可选的、带时区的 ISO 8601 日期时间，精度为秒。该时间段包含起点而不包含终点。不要只指定日期；请把所要求的日期和时区换算成日期时间。例如，日本时间的 10 月 1 日到 7 日为：

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

一次调用会把结果滚动几次，并返回最多 `limit` 条帖子（默认 20，最多 50）以及 `coverage`，详见[读取“正在关注”信息流](following-feed-coverage.md)。要继续，请传入相同的 `scope`、`keyword` 和时间段，并把 `nextCursor` 作为 `cursor`；搜索会针对该时间段中更早的部分重新打开。若要更改账号、范围、关键词或时间段，请丢弃游标并开始新的搜索。不保证覆盖该时间段内的每一条帖子。

`maxAccounts` 和 `followingCursor` 参数已不再存在。错误与读取时相同：`SESSION_REQUIRED`、`ACCOUNT_MISMATCH`、`RATE_LIMITED` 和 `BROWSER_UNEXPECTED_SCREEN`。
