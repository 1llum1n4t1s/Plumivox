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
- Chrome自体：`no-debug-port`・`slow-release`・`closing`
