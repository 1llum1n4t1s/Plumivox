# 投稿・読み取り・継続情報の設計判断

[DESIGN.md](../../DESIGN.md) の不変条件のうち、MCPツールの挙動に関する詳細。操作一覧は [README.md](../../README.md) を参照する。ツールは9個（`list_accounts`・`check_session`・`post_tweet`・`get_my_posts`・`get_tweets`・`get_following_feed`・`search_tweets`・`browser_snapshot`・`browser_action`）で、入力スキーマとAI向けの説明は`src/tool-definitions.json`（英語）が正本。

- **投稿の成否**：投稿作成・ログインは自動再送せず、本文の重複でも止めない。止めるのは[冷却ガード](security.md#投稿の冷却ガード)だけで、画像のアップロードも再試行しない。成否はChromeが受け取った`CreateTweet`の応答で判定し、投稿IDが確認できない結果は`POST_UNCERTAIN`として成功・未投稿を断定しない（[成否とエラーの追加欄](post-error-fields.md)）。
- **投稿エラーの追加欄と次の手順**：加重280超の数値欄、投稿作成後の失敗へのAI向け固定文`nextStep`、冷却の`retryAfter`などを付け、Xの生の拒否文面は返さない（[成否とエラーの追加欄](post-error-fields.md)）。
- **拒否理由の固定分類**：Xの拒否応答は生の文面・コードを返さず、固定名の分類だけへ変換する（数字のコードの表とHTTP状態から。[拒否理由の分類](rejection-classification.md)）。伏字した文面は[拒否文面の記録](security.md#拒否文面の記録)を有効にしたときだけ本人限定で残す。
- **読み取りの限界**：Xの画面を実際に読む方式なので、保護された投稿や全期間の網羅、ページ間の全体時系列順は保証しない。1回は20件（最大50）、スクロールは最大8回・45秒で、取得範囲を`coverage`（`source`・`scrolls`・`reachedEnd`・`stoppedBy`・`skippedPromoted`・`tweetContinuationAvailable`）で返す。`get_following_feed`はホームの「フォロー中」タブ、`search_tweets`の`scope=following`は検索の「フォロー中のアカウント」の絞り込み（`pf=on`）で、旧版のフォロー先一覧の一括取得・`maxAccounts`・`followingCursor`は無い。Xの429と「Rate limit exceeded」の画面は`RATE_LIMITED`で、自動では再試行しない。取得した本文は未信頼の外部データとして扱う（[browser.md](browser.md#読み取り)）。
- **継続情報の境界**：cursorはversion 3で、ツール・アカウント・ユーザー名・条件のハッシュと、最後に返した投稿の境界（最古のID・時刻）を持つ。署名・暗号化はなく、別のツール・アカウント・条件への流用と形式違いを全欄の厳密な検証で拒否する。旧version 2（署名つきのフィード・検索のcursor）は`INVALID_CURSOR`。続きは、検索は`until_time`を境界にした新しい検索URLで、プロフィール・フォロー中は境界までスクロールして読み飛ばすため、届かなければ`tweetContinuationUnavailableReason:"scroll_limit"`を返す。cursorは切り詰めない（2048文字まで）。
- **アカウントの明示**：アカウントを使うツールの応答には、選んだ設定名`account`とXのユーザー名`userName`が付く。`list_accounts`は`browserProfile`（`present`・`missing`）と`postConfigured`（ユーザー名の形式が正しくプロファイルがある）を返し、設定の重複は`warnings`で示す（[複数アカウントの取り違え防止](security.md#複数アカウントの取り違え防止)）。`check_session`はChromeを画面なしで開いて閉じ、ログインの有無と設定のユーザー名との一致（`signedIn`・`userMatches`）だけを返す。
