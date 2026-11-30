# 投稿の成否とエラーの追加欄

[api-reference.md](api-reference.md) の詳細。冷却の規則は [冷却ガード](post-cooldown-guard.md)、拒否の分類は [拒否理由の分類](rejection-classification.md) を参照する。エラーの追加欄（`weightedLength`・`nextStep`・`retryAfter`など）と`post_tweet`の説明は [post-result-fields.md](../agents/post-result-fields.md) にある。全応答に選んだ`account`と`userName`が付く（[複数アカウントの取り違え防止](security.md#複数アカウントの取り違え防止)）。

## 結果の判定

- 投稿の成否は、画面の見た目ではなく、Chromeが受け取った`CreateTweet`の応答（`Network.getResponseBody`）で判定する。画面は、ログイン状態・想定外の画面の検出と、本文が取れないときのID確認に使うだけ。
- **成功**：HTTP 2xxで`data.create_tweet.tweet_results.result.rest_id`が数字のとき（`confirmedBy:"response"`）。本文が読めない2xxだけは、クリックの後に、自分のユーザー名の`/status/<数字>`を含むトーストが出たら成功にする（`confirmedBy:"toast"`）。結果は`tweetId`・`url`・`weightedLength`・`confirmedBy`で、`account`・`userName`が付く。応答の投稿者が設定のユーザー名と違えば成功にせず`ACCOUNT_MISMATCH`（`postAttempted:true`、`tweetId`・`url`付き）。
- **拒否**：2xxで`errors[]`があれば`API_REJECTED`、4xxは`API_HTTP_ERROR`。どちらもXの拒否として`xRejected:true`・`xHttpStatus`・分類（`rejectionReasons`）を付ける。
- **成否不明（`POST_UNCERTAIN`）**：5xx、通信の失敗（`loadingFailed`）、クリックの後30秒応答がない、2xxで`rest_id`も`errors`もない、`CreateTweet`の要求自体が見えない、の場合。投稿IDが確認できない結果は成功にしない。

## 送信と再試行

- 投稿作成・ログインは自動再送せず、本文の重複でも止めない（投稿履歴は持たない）。止めるのは冷却ガードだけで、冷却中でなければ明示的な再呼出しは同文も送り、受理・拒否はXに任せる。
- **クリックは1回の呼び出しで1回**。クリックの直前（`mousePressed`を送る直前）に`postAttempted`を真にし、それより前の失敗は`postAttempted:false`で、クリックの後はタブの移動・再読込もしない。クリックの後の失敗は、どんな原因でも`POST_UNCERTAIN`として扱う。
- 画像は、検証済みのバイト列（PNG・JPEG、1枚5MiBまで、4枚まで）を状態ルートの一時フォルダー（`uploads`）へ写し、`DOM.setFileInputFiles`で添付する。画像の入力欄は、投稿欄の中の`fileInput`がちょうど1つのときだけ使い、そうでなければ何も選ばずに止まる。添付の完了は、投稿欄の中の添付の入れ物（`data-testid="attachments"`）の中にある画像ごとの`role="group"`の枠の数（取り消しボタンは testid が無く名前が言語で変わるので使わない）が画像の数と等しく、画像ごとの`upload.x.com`の`command=FINALIZE`が成功し（`INIT`→`APPEND`→`FINALIZE`の順に2xxで終わる）、通信中の要求が残っておらず、投稿ボタンが押せることで確かめる（待ちは90秒まで）。**画像のアップロードは再試行しない**。失敗は`IMAGE_UPLOAD_FAILED`（stage `image_upload`、`postAttempted:false`）で、Xが拒否した応答は`x_details`で分類して冷却に数える。`uploadAttempts`はXへ実際に送れた画像の枚数（終わった`INIT`と通信中の`INIT`の数）で、ローカルの失敗は0。時間切れのときは、どの条件が足りないかを切り分けるため`uploadWait`（`expected`・`attached`・`finalizedUploads`・`pendingRequests`の数と、`postButtonReady`の真偽、投稿ボタンが押せない理由の固定語`postButton`、窓の高さ`windowHeight`、投稿ボタンが1つ見つかったときだけその上端・下端の`postButtonTop`・`postButtonBottom`（スクロール後のビューポート座標）だけ。URL・本文・応答の中身は入れない）を返す。`postButton`は`none`（投稿欄に投稿ボタンが無い）・`multiple`（2つ以上）・`notVisible`（見えていない。窓の外を含む。`postButtonTop`が`windowHeight`以上なら窓の下に外れ、`postButtonBottom`が0以下なら窓の上に外れている）・`disabled`（無効）・`covered`（中心が別の要素に覆われている）・`ready`（押せる）のどれか。画像のプレビューと長い本文で投稿欄が縦に伸びると投稿ボタンが窓（窓の高さ`innerHeight`）の外へ出て、`page_script.js`の候補から消える（窓の外の要素は集めない）ので、添付の完了の判定と、クリック前の確認（準備の最後・送信の直前・再開）では、集める前に投稿欄の投稿ボタン（ちょうど1つのとき）を窓の中へスクロールする（`block: "nearest"`。窓の外にあるときだけ最小限動かし、窓の中なら動かさない。本文欄を窓の外へ押し出さないため）。スクロールは押す操作ではなく、クリックは1回の呼び出しで1回のまま。汎用操作（`browser_action`）はこのスクロールを使わず、投稿ボタンを押せない制限も変えない。
- 既知のエラーには固定の`stage`（`input_validation`・`post_guard`・`browser_prepare`・`image_upload`・`post_creation`）・`postAttempted`・`uploadAttempts`を残す。未知の内部エラーでは未送信と断定せず、成否不明は`POST_UNCERTAIN`とする。取消（`BROWSER_CANCELLED`）はクリックの前なら何も送らず、後なら成否不明。
- ブラウザの準備の失敗（`SESSION_REQUIRED`・`ACCOUNT_MISMATCH`・`BROWSER_UNAVAILABLE`・`BROWSER_PROFILE_IN_USE`・`BROWSER_BUSY`・`BROWSER_UNEXPECTED_SCREEN`など）は、stage `browser_prepare`・`postAttempted:false`で、記録も冷却もしない。固定手順が想定外の画面で止まったときは、タブを残して`browserSession`と`submitRef`を返し、AIが[汎用操作](interactive-recovery.md)で続けられる。
