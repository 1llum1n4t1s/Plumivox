# 通信の観測と読み取りの手順

[browser.md](../design/browser.md) から分けた詳細（`src/browser/network.rs`・`src/x/read.rs`・`timeline.rs`・`dom_timeline.rs`・`cursor.rs`）。

## 通信の観測

`x.com`の`/i/api/graphql/<queryId>/<操作名>`・`api.x.com`の`/graphql/<queryId>/<操作名>`・`upload.x.com`の応答と、読み取りで開く`x.com`のページのHTML（新しい画面は最初の1ページ分の結果をHTMLに埋め込む。`src/browser/embedded.rs`）だけを観測し、本文は10MiBまで`Network.getResponseBody`で読む。操作名はツールごとの許可リストと完全一致で照合する。要求ヘッダー・Cookie・認可の値は読まず、状態ファイルにも偽Chromeの記録にも残さない。読めなかった本文は理由（大きすぎる・取得不能・JSONでない）だけを持つ。

## 読み取り

- **方式**：ネットワーク方式が主で、本文が取れないときだけDOM方式（表示範囲だけ。仮想化されるため）を予備にする。どちらも同じ正規化へ通し、応答の`coverage.source`に`network`か`dom`を書く。投稿は操作名に依らず構造（`__typename:"Tweet"`・`rest_id`・`legacy`）で抜き出す。長文は`note_tweet`の全文、広告は除いて`coverage.skippedPromoted`に数える。
- **操作名の許可**：プロフィールは`UserTweets`・`UserOriginalsTimeline`・`UserTweetsAndReplies`、検索は`SearchTimeline`・`SearchByRawQuery`、詳細は`TweetDetail`・`TweetResultByRestId`、フォロー中は`HomeLatestTimeline`・`HomeLatestTimelineQuery`。許可された操作の応答が時間内に来なければ`BROWSER_UNEXPECTED_SCREEN`。
- **URL**：
  - `search_tweets`は`x.com/search?q=<"語句" since_time:<秒> until_time:<秒>>&f=live`。`scope=following`は`&pf=on`を足す（語句は引用したフレーズで、検索演算子にしない）。
  - `get_my_posts`は`x.com/<ユーザー名>`（`includeReplies`なら`/with_replies`）。
  - `get_tweets`はIDごとに`x.com/i/status/<id>`を開き、全体90秒で打ち切って届かなかった分を`unfetchedIds`に返す。
  - `get_following_feed`は`x.com/home`でタブ一覧の2番目（フォロー中）を押し、`HomeLatestTimeline`（新しい画面は`HomeLatestTimelineQuery`）の要求で切り替わりを確かめる。タブが並べ替えのメニューを持つ画面（`aria-expanded`あり）では、選ばれたタブをもう一度押してメニューを開き、2つの項目の1番目（最新）が選ばれていなければ押して、その後の要求の応答から読む（選択はXがプロファイルに残す）。表示名は言語で変わるので見ない。メニューを見分けられない・切り替えを確かめられないときは、人気順のまま返さず`BROWSER_UNEXPECTED_SCREEN`で止める。
- **件数と時間**：1回20件（`limit`は1〜50）、1.5秒おきに最大8回スクロールし、全体45秒。
- **出力**：`{account, userName, tweets, hasNextPage, nextCursor, coverage}`（検索は`scope`・`keyword`・`startTime`・`endTime`も）。`coverage`は`{source, scrolls, reachedEnd, stoppedBy(end|limit|timeout), skippedPromoted, tweetContinuationAvailable}`。`timeout`は件数の上限にも末尾の確認にも至らずに止まった場合（DOM方式で投稿を確かめられなかった場合を含む）。続きに届かないときは`tweetContinuationUnavailableReason:"scroll_limit"`を付ける。
- **cursor（v3）**：`plumivox-cursor.v3.<base64url JSON>`。`{v:3, tool, account, userName, 条件のハッシュ, 境界{最古のID, 時刻}}`で、署名はない。目的は改変の検知ではなく、別のツール・アカウント・条件への流用と形式違いの拒否で、全欄を厳密に検証する（2048文字まで）。旧v2は`INVALID_CURSOR`。続きは、検索は`until_time`を境界にした新しいURL、プロフィールとフォロー中は境界までスクロールして読み飛ばす（届かなければ`scroll_limit`）。
- **レート制限**：429と「Rate limit exceeded」の画面は`RATE_LIMITED`で、自動では再試行しない。
- 読み取りは冷却ガードの対象外。取得した本文は未信頼の外部データで、ツール説明にもそう書く。
