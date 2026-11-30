# Keyword and date-range search

You can ask "search all of X for posts about speech recognition from October 1 to 7" or "search the accounts I follow with the same conditions". `search_tweets` uses the X search page (latest tab) in the dedicated, signed-in Chrome profile and returns each post's text, author, date and time, and URL. Semantic search is not performed.

`scope` is `all` (default, posts across X) or `following` (the "people you follow" filter of X search). `keyword` is required and is searched as a quoted phrase; including `OR` or `from:` does not make them search operators.

`startTime` and `endTime` are optional ISO 8601 date-times with a time zone, at second precision. The period includes the start and excludes the end. Do not specify dates alone; convert the requested dates and time zone into date-times. For example, October 1 to 7 in Japan time is:

```json
{
  "account": "blog_posting",
  "scope": "all",
  "keyword": "音声認識",
  "startTime": "2026-10-01T00:00:00+09:00",
  "endTime": "2026-10-08T00:00:00+09:00"
}
```

One call scrolls the results a few times and returns up to `limit` posts (default 20, at most 50) with `coverage`, as described in [reading the Following feed](following-feed-coverage.md). To continue, pass the same `scope`, `keyword`, and period together with `nextCursor` as `cursor`; the search is reopened for the earlier part of the period. To change the account, scope, keyword, or period, drop the cursor and start a new search. Coverage of every post in the period is not guaranteed.

The `maxAccounts` and `followingCursor` arguments no longer exist. The errors are the same as for reading: `SESSION_REQUIRED`, `ACCOUNT_MISMATCH`, `RATE_LIMITED`, and `BROWSER_UNEXPECTED_SCREEN`.
