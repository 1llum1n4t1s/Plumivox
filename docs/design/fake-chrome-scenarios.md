# 偽Chromeの場面一覧

[fake-chrome-scenarios.md](../agents/fake-chrome-scenarios.md) から分けた、偽Chrome（`plumivox-fake-chrome`）の場面名の一覧。

`handle_command`の分岐に足して増やす。

- 投稿：`post-ok`・`post-226`・`post-344`・`post-429`・`post-5xx`・`post-noresponse`・`post-norequest`・`post-no-id`・`post-toast-only`・`post-hold`
- ログインと本人確認：`login-wall`・`account-mismatch`・`login-flow`・`login-closed`（MCPの`login_account`の試験も、普通のChromeのふりの`plain-exit`・`slow-mark`・`handoff`を使う）
- 画像：`upload-fail`・`upload-429`・`upload-226`・`upload-stall`・`network-noise`（upload の前に無関係な要求のイベントを5000要求×3件溜める）・`upload-unobserved`（添付の枠だけが増え、upload のイベントは出ない）
- `data-testid`の無い画面：`untagged-ui`（投稿欄が`textarea`で、`CreateTweet`は`api.x.com`へ出る）・`post-note`（`untagged-ui`と併せる。長文の投稿の操作名と応答の欄になる）・`untagged-preview`（頼んでいない画像のプレビューが付いている）・`two-post-buttons`（候補は1つだが、窓の外にもう1つ投稿ボタンがある）
- 投稿欄が消える：`composer-vanish`（`/home`のまま）・`composer-to-compose`（`/compose/post`へ移る）・`composer-to-account`（`/account/access`へ移る）。いずれも`composerStep:afterClick`・`pageArea`・`postAttempted:false`で記録されず、`browserSession`が返るのは`/home`のときだけ。`composer-to-account`の`code`は`HUMAN_CHECK_REQUIRED`（`pageArea:humanCheck`）、ほかは`BROWSER_UNEXPECTED_SCREEN`
- 覆い：`boost-sheet`・`unexpected-dialog`・`dialog-once`・`sheet-after-upload`
- 読み取り：`read-zero`・`read-promoted`・`read-429`・`read-silent`・`read-rate-screen`・`detail-missing`・`following-stale`・`read-relay`（新しい画面の形。最初の1ページはHTMLに埋め込まれ、続きは`api.x.com`の新しい操作名で届く）・`following-selected`（`read-relay`と併せる。「フォロー中」が最初から選ばれ、最初の1ページがホームのHTMLに入る）・`following-sort-popular`（「フォロー中」のタブが並べ替えのメニューを持ち、最初は人気順）・`following-sort-latest`（同じメニューで最初から最新順）・`following-sort-stuck`（人気順のままメニューが開かない）・`detail-late`（`read-relay`と併せる。詳細のHTMLの後に、無関係な要求60件とerrorsだけの`TweetDetail`が続く）
- 読み取りの遅れ・期限：`detail-silent-503`（投稿503の詳細は応答が来ない）・`detail-partial-503`（投稿503には別の投稿の応答だけが来る）・`detail-noload-503`（投稿503のページは読み込みが終わらない）・`read-stuck-next`（次のページは要求だけが出て終わらない）・`read-stale-loader`（`Page.navigate`が`loaderId`を返し、遷移前の`loaderId`の要求が先に混ざる）・`following-tabs-late`（ホームのタブは2回目の収集から出る）・`following-sort-late`（`following-sort-popular`と併せる。メニューの印は3回目の収集から付く）・`read-dom`（本文を取れず、DOM方式で投稿700を読む。画面の外の`article`が先頭にある）・`read-dom-stale`（`read-dom`と併せる。ホームの画面は「おすすめ」600・人気順650・最新700で、切り替えの応答の後も2回読まれるまで前の投稿のまま）・`read-dom-stuck`（同じく、最後まで前の投稿のまま）・`read-dom-mixed`（`read-dom`と併せる。最初のページの本文だけが読めず、次のページからは応答を読める。画面の投稿は990、次の応答の時点で980、その後も前のページの970が残る）・`detail-dom-late`（詳細の本文を取れず、投稿は3回目の収集から描画される）・`following-inflight`（ホームを開いた時の`HomeLatestTimeline`が通信中のまま、タブの切り替え後の応答より後に終わる）・`following-sort-inflight`（`following-sort-popular`と併せる。人気順の要求が通信中のまま、最新への切り替え後の応答より後に終わる）・`detail-probe-silent`（「Rate limit exceeded」の画面の確認に応答しない）
- Chrome自体：`no-debug-port`・`slow-release`・`closing`・`close-lingers`（閉じたタブが次の`Target.getTargets`に1回だけ残る）
- 改行と押す直前の確認：Enterの`keyDown`はフォーカスのある投稿欄へ改行を入れる（`untagged-ui`では入れない）。`human-check`（どのページも`/account/access`で候補が無い）・`post-button-shifts`（投稿ボタンの当たり判定の取り直しで別の要素が返る）・`composer-covered`・`composer-shifts-late`（投稿欄の当たり判定の取り直しで別の要素が返る。前者は常に、後者はマウスを欄へ運んだ後）。途中で人間チェックへ移る場面：`human-check-on-upload`（画像を選んだ後）・`human-check-after-home`（ホームの後の、ほかのページへの移動）・`human-check-on-tab`（「フォロー中」のタブを押した後）・`human-check-on-scroll`（一覧を送った後）
