# 通信の観測と読み取りの手順

[browser.md](../design/browser.md) から分けた詳細（`src/browser/network.rs`・`src/x/read.rs`・`timeline.rs`・`dom_timeline.rs`・`cursor.rs`）。

## 通信の観測

`x.com`の`/i/api/graphql/<queryId>/<操作名>`・`api.x.com`の`/graphql/<queryId>/<操作名>`・`upload.x.com`の応答と、読み取りで開く`x.com`のページのHTML（新しい画面は最初の1ページ分の結果をHTMLに埋め込む。`src/browser/embedded.rs`）だけを観測し、本文は10MiBまで`Network.getResponseBody`で読む。操作名はツールごとの許可リストと完全一致で照合する。要求ヘッダー・Cookie・認可の値は読まず、状態ファイルにも偽Chromeの記録にも残さない。読めなかった本文は理由（大きすぎる・取得不能・JSONでない）だけを持つ。読み取りは`Page.navigate`が返す`loaderId`と要求の`loaderId`を照合し、遷移前の文書が出した要求を観測から除く（`loaderId`が無ければ絞らない）。

## 読み取り

- **方式**：ネットワーク方式が主で、本文が取れないときだけDOM方式（最初に見えている画面だけ。仮想化されるため）を予備にする。1回の呼び出しで両方の投稿を1つの一覧へつながない（読めた応答があればその分だけを返し、1件も無いときだけ画面を使う。同じ投稿が2か所に出たりリポストのIDが違ったりして、つなぐ位置を確かめられず、間が黙って抜けるため）。どちらも同じ正規化へ通し、応答の`coverage.source`に`network`か`dom`を書く。投稿は操作名に依らず構造（`__typename:"Tweet"`・`rest_id`・`legacy`）で抜き出す。長文は`note_tweet`の全文、広告は除いて`coverage.skippedPromoted`に数える。
- **操作名の許可**：プロフィールは`UserTweets`・`UserOriginalsTimeline`・`UserTweetsAndReplies`、検索は`SearchTimeline`・`SearchByRawQuery`、詳細は`TweetDetail`・`TweetResultByRestId`、フォロー中は`HomeLatestTimeline`・`HomeLatestTimelineQuery`。許可された操作の応答が時間内に来なければ`BROWSER_UNEXPECTED_SCREEN`（そのとき人間チェックの画面なら`HUMAN_CHECK_REQUIRED`）。
- **URL**：
  - `search_tweets`は`x.com/search?q=<"語句" since_time:<秒> until_time:<秒>>&f=live`。`scope=following`は`&pf=on`を足す（語句は引用したフレーズで、検索演算子にしない）。
  - `get_my_posts`は`x.com/<ユーザー名>`（`includeReplies`なら`/with_replies`）。
  - `get_tweets`はIDごとに`x.com/i/status/<id>`を開き、全体90秒で打ち切って届かなかった分を`unfetchedIds`に返す。読み込みと応答の待ちが期限で切れたIDも「見つからない」にせず`unfetchedIds`に入れる（打ち切る前に届いているイベントは処理する。読み込みが期限で切れても、届いた応答に目的の投稿があれば返し、429は`RATE_LIMITED`。期限で短くなった待ちの後のレート制限の確認・DOMの読み取りの時間切れも`unfetchedIds`にする。期限に余裕があるのに応答が無ければ`BROWSER_UNEXPECTED_SCREEN`）。
  - `get_following_feed`は`x.com/home`でタブ一覧の2番目（フォロー中）を押し、`HomeLatestTimeline`（新しい画面は`HomeLatestTimelineQuery`）の要求で切り替わりを確かめる。タブが並べ替えのメニューを持つ画面（`aria-expanded`あり）では、選ばれたタブをもう一度押してメニューを開き、2つの項目の1番目（最新）が選ばれていなければ押して、その後の要求の応答から読む（選択はXがプロファイルに残す）。表示名は言語で変わるので見ない。メニューを見分けられない・切り替えを確かめられないときは、人気順のまま返さず`BROWSER_UNEXPECTED_SCREEN`で止める。以降の読み取りは最後に切り替えた時点より後の要求だけを使い、切り替え前から通信中の要求は混ぜない。応答は描画より先に届きうるので、DOM方式では、切り替える直前の画面の`article`の並びと比べ、変わるまで待ってから読む（5秒で変わらなければ`BROWSER_UNEXPECTED_SCREEN`）。続けて並べ替えも切り替えるときは、タブの切り替えが画面へ出てから比べる並びを取る。切り替え後に届いた続きのページの応答は飛ばして最初のページを待ち、来なければDOM方式で読む。最初のページの応答が終わる前に続きのページの要求が出ていたら（その続きではありえない）、間の投稿が黙って抜けないように最初の1ページで止め、`timeout`と`nextCursor`を返す。切り替え後の応答がPOSTなら、画面が切り替え前から変わるのを待って（5秒まで）、次の項と同じく照合する。最初から選ばれていてタブを押さなかったときは、応答が来ずページのHTMLも読めなければ、検索・プロフィールと同じくDOM方式へ進む。
- **件数と時間**：1回20件（`limit`は1〜50）、1.5秒おきに最大8回スクロールし、全体45秒。動きが無くても次のページの要求が通信中なら全体の時間の中で待ち、来なければ末尾とせず`timeout`にする。追加の待ちの後も静かなら、直近の応答に投稿か広告とBottom cursorがあれば`timeout`（`nextCursor`を返す）、直近が空のページなら、それまでに投稿か広告を読んでいれば末尾（続き読みで返す投稿が0件でも`end`）、何も読んでいなければ`timeout`。
- **描画の遅れ**：「フォロー中」のタブは2つ揃うまで、並べ替えのメニューの印（`aria-expanded`）は1.5秒以内で読み直す。詳細のDOM方式も短い間読み直す。
- **DOM方式の範囲**：本文を読めない応答が来たら、それ以上は読まない。それまでの応答に返せる投稿があれば、その分だけを返す（`coverage.source`は`network`）。1件も無ければ、残りの応答が失敗（429・errorsだけ）でないかを見てから、最初に見えている画面の投稿だけを返す（`dom`）。どちらも`stoppedBy`は`timeout`で、末尾とは言わない。画面を送って続きを読んだり、先頭へ戻したりはしない（描画の遅れと位置のずれを見分けられず、間の投稿が黙って抜けるため）。画面は、一覧の始めが見えている（`AT_TOP`）ときだけ使い、250msおきに読んで続けて2回同じになったら取り込む（最大15秒）。候補に無い投稿が途中にあれば、その手前までを使う。`cursor`付きの続きでは、返した投稿とのつながりを確かめられないので画面を使わず、返せる投稿が無ければ`scroll_limit`にする（同じ`cursor`で、応答を読めるときにもう一度読める）。画面から読んだ投稿は、本文・ID・投稿者だけを持つ。見出し（`socialContext`）に利用者へのリンクが無い先頭の投稿は、リポストでなく固定投稿とみる。
- **DOM方式の突き合わせ**：本文は画面の外の`article`も読まれるので、順番ではなくstatusのIDで投稿へ付ける。合うものが無ければ本文は空。本文は`article`自身のものだけで、入れ子の`article`と引用の枠（`role="link"`）の中は除く。
- **出力**：`{account, userName, tweets, hasNextPage, nextCursor, coverage}`（検索は`scope`・`keyword`・`startTime`・`endTime`も）。`coverage`は`{source, scrolls, reachedEnd, stoppedBy(end|limit|timeout), skippedPromoted, tweetContinuationAvailable}`。`timeout`は件数の上限にも末尾の確認にも至らずに止まった場合（DOM方式で投稿を確かめられなかった場合を含む）。続きに届かないときは`tweetContinuationUnavailableReason:"scroll_limit"`を付ける。続きがありうるのにcursorを作れないときは`cursor_unavailable`を付ける。
- **cursorと続きの読み方**：cursorはv3（署名なし・全欄を厳密に検証）で、続きは読んだ順の並び全体から毎回計算し直す。詳細は [api-reference.md](api-reference.md#cursorと続きの読み方)。
- **最初の応答が続きのページ**：ページを開いて最初に届いた応答が続きのページのもの（要求の`variables`に`cursor`がある。POSTで分からなければ、描画されている投稿のどれかが応答に無いとき（同じ投稿がリポスト・固定投稿・会話の親として続きのページにも出るため、一部の一致では決めない。次のページまで描画されていても続きとみなすが、画面から読むので投稿は黙って抜けない。違う投稿が1件しか無ければ5秒待ち、増えなければその1件で決める。応答の中の位置は見ない）。窓の外の投稿も数え、広告は飛ばし、リポストは元の投稿のIDでも照合する。IDを読めないか、全体の期限まで描画されなければ、続きのページとみなす。投稿の無い応答は5秒だけ待ち、画面に投稿が無ければ最初のページとする）なら、最初のページを読めていないので、DOM方式で読む（`cursor`付きの続きでは画面を使わず`scroll_limit`）。ページのHTMLがまだ通信中なら、終わるのを待って埋め込みの結果を先に使う。
- **画面の広告**：画面の広告は、Xが付ける計測の印（その投稿だけを包む`placementTracking`か、同じ枠の中の`top-impression-pixel`）で見分け、応答と同じく除いて`skippedPromoted`に数える。Xは描き直しの間に印を外すことがあるので、1回の読み取りの間は一度見た広告を覚えておく。再生中の動画も`article`の中に`placementTracking`を持つので、中のものは印にしない。どちらの印も無い画面（testidの無い新しい画面など）では見分けられない。
- **レート制限**：429と「Rate limit exceeded」の画面は`RATE_LIMITED`で、自動では再試行しない。画面の判定は、投稿（`article`）が無く、アプリの枠（`main`など）の無い文書なら本文全体が、枠があればナビ・右側の欄・利用者の欄・リンク・編集欄の外の要素が、この句で始まる短い案内のときだけにする。
- 読み取りは冷却ガードの対象外。取得した本文は未信頼の外部データで、ツール説明にもそう書く。
