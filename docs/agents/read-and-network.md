# 通信の観測と読み取りの手順

[browser.md](../design/browser.md) から分けた詳細（`src/browser/network.rs`・`src/x/read.rs`・`timeline.rs`・`dom_timeline.rs`・`cursor.rs`）。

## 通信の観測

`x.com`の`/i/api/graphql/<queryId>/<操作名>`・`api.x.com`の`/graphql/<queryId>/<操作名>`・`upload.x.com`の応答と、読み取りで開く`x.com`のページのHTML（新しい画面は最初の1ページ分の結果をHTMLに埋め込む。`src/browser/embedded.rs`）だけを観測し、本文は10MiBまで`Network.getResponseBody`で読む。操作名はツールごとの許可リストと完全一致で照合する。要求ヘッダー・Cookie・認可の値は読まず、状態ファイルにも偽Chromeの記録にも残さない。読めなかった本文は理由（大きすぎる・取得不能・JSONでない）だけを持つ。読み取りは`Page.navigate`が返す`loaderId`と要求の`loaderId`を照合し、遷移前の文書が出した要求を観測から除く（`loaderId`が無ければ絞らない）。

## 読み取り

- **方式**：ネットワーク方式が主で、本文が取れないときだけDOM方式（表示範囲だけ。仮想化されるため）を予備にする。どちらも同じ正規化へ通し、応答の`coverage.source`に`network`か`dom`を書く。投稿は操作名に依らず構造（`__typename:"Tweet"`・`rest_id`・`legacy`）で抜き出す。長文は`note_tweet`の全文、広告は除いて`coverage.skippedPromoted`に数える。
- **操作名の許可**：プロフィールは`UserTweets`・`UserOriginalsTimeline`・`UserTweetsAndReplies`、検索は`SearchTimeline`・`SearchByRawQuery`、詳細は`TweetDetail`・`TweetResultByRestId`、フォロー中は`HomeLatestTimeline`・`HomeLatestTimelineQuery`。許可された操作の応答が時間内に来なければ`BROWSER_UNEXPECTED_SCREEN`（そのとき人間チェックの画面なら`HUMAN_CHECK_REQUIRED`）。
- **URL**：
  - `search_tweets`は`x.com/search?q=<"語句" since_time:<秒> until_time:<秒>>&f=live`。`scope=following`は`&pf=on`を足す（語句は引用したフレーズで、検索演算子にしない）。
  - `get_my_posts`は`x.com/<ユーザー名>`（`includeReplies`なら`/with_replies`）。
  - `get_tweets`はIDごとに`x.com/i/status/<id>`を開き、全体90秒で打ち切って届かなかった分を`unfetchedIds`に返す。読み込みと応答の待ちが期限で切れたIDも「見つからない」にせず`unfetchedIds`に入れる（打ち切る前に届いているイベントは処理する。読み込みが期限で切れても、届いた応答に目的の投稿があれば返し、429は`RATE_LIMITED`。期限で短くなった待ちの後のレート制限の確認・DOMの読み取りの時間切れも`unfetchedIds`にする。期限に余裕があるのに応答が無ければ`BROWSER_UNEXPECTED_SCREEN`）。
  - `get_following_feed`は`x.com/home`でタブ一覧の2番目（フォロー中）を押し、`HomeLatestTimeline`（新しい画面は`HomeLatestTimelineQuery`）の要求で切り替わりを確かめる。タブが並べ替えのメニューを持つ画面（`aria-expanded`あり）では、選ばれたタブをもう一度押してメニューを開き、2つの項目の1番目（最新）が選ばれていなければ押して、その後の要求の応答から読む（選択はXがプロファイルに残す）。表示名は言語で変わるので見ない。メニューを見分けられない・切り替えを確かめられないときは、人気順のまま返さず`BROWSER_UNEXPECTED_SCREEN`で止める。以降の読み取りは最後に切り替えた時点より後の要求だけを使い、切り替え前から通信中の要求は混ぜない。応答は描画より先に届きうるので、DOM方式では、切り替える直前の画面の`article`の並びと比べ、変わるまで待ってから読む（5秒で変わらなければ`BROWSER_UNEXPECTED_SCREEN`）。続けて並べ替えも切り替えるときは、タブの切り替えが画面へ出てから比べる並びを取る。
- **件数と時間**：1回20件（`limit`は1〜50）、1.5秒おきに最大8回スクロールし、全体45秒。動きが無くても次のページの要求が通信中なら全体の時間の中で待ち、来なければ末尾とせず`timeout`にする（DOM方式でも同じで、応答が来たら画面を読み直す）。
- **描画の遅れ**：「フォロー中」のタブは2つ揃うまで、並べ替えのメニューの印（`aria-expanded`）は1.5秒以内で読み直す。詳細のDOM方式も短い間読み直す。
- **DOM方式の突き合わせ**：本文は画面の外の`article`も読まれるので、順番ではなくstatusのIDで投稿へ付ける。合うものが無ければ本文は空。本文は`article`自身のものだけで、入れ子の`article`と引用の枠（`role="link"`）の中は除く。
- **出力**：`{account, userName, tweets, hasNextPage, nextCursor, coverage}`（検索は`scope`・`keyword`・`startTime`・`endTime`も）。`coverage`は`{source, scrolls, reachedEnd, stoppedBy(end|limit|timeout), skippedPromoted, tweetContinuationAvailable}`。`timeout`は件数の上限にも末尾の確認にも至らずに止まった場合（DOM方式で投稿を確かめられなかった場合を含む）。続きに届かないときは`tweetContinuationUnavailableReason:"scroll_limit"`を付ける。
- **cursor（v3）**：`plumivox-cursor.v3.<base64url JSON>`。`{v:3, tool, account, userName, 条件のハッシュ, 境界{最古のID, 時刻, 組の並び順（任意）}}`で、署名はない。目的は改変の検知ではなく、別のツール・アカウント・条件への流用と形式違いの拒否で、全欄を厳密に検証する（2048文字まで）。旧v2は`INVALID_CURSOR`。続きは、検索は`until_time`を境界にした新しいURL、プロフィールとフォロー中は境界までスクロールして読み飛ばす（届かなければ`scroll_limit`。境界より新しい側を読んだうえで末尾まで来たのなら、残りは無いので`end`）。一覧は項目（会話の組）の中の最大のIDの降順で、組の中は古い親が先に並ぶので、境界の投稿そのものを見るか、項目の最大のIDが境界より小さくなったら通過とする。DOM方式は組が分からないので、その`article`以降に見える最大のID（引用の入れ子とリポストらしいものは除く）を並び順にする。DOM方式でリポストらしい投稿（IDが元の投稿のもの）は通過の判定に使わず、返す最後の投稿がそれなら`nextCursor`を作らない（`cursor_unavailable`）。cursorの組の並び順は応答から読めたときだけ付け、境界の投稿が消えた組の残りを落とさないことと、新しい返信で上へ動いた組を境界の位置と取り違えないことに使う。動いた組から返した投稿の並び順は、動く前のものへ戻してcursorへ入れる（無い旧版のcursorも受け付ける）。DOM方式で境界を待つ間は、画面の末尾2件は会話の親だけが見えていることがあるので、続きが見えるか末尾と分かるまで判定しない。途中から応答の本文を読めたときは、画面に残る前のページの末尾を先に取り込み、以後は本文を読めないページが来るまで画面を読まない。
- **レート制限**：429と「Rate limit exceeded」の画面は`RATE_LIMITED`で、自動では再試行しない。
- 読み取りは冷却ガードの対象外。取得した本文は未信頼の外部データで、ツール説明にもそう書く。
