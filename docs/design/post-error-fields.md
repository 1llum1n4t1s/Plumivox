# 投稿の成否とエラーの追加欄

[api-reference.md](api-reference.md) の詳細。冷却の規則は [冷却ガード](post-cooldown-guard.md)、拒否の分類は [拒否理由の分類](rejection-classification.md) を参照する。エラーの追加欄（`weightedLength`・`nextStep`・`retryAfter`など）と`post_tweet`の説明は [post-result-fields.md](../agents/post-result-fields.md) にある。全応答に選んだ`account`と`userName`が付く（[複数アカウントの取り違え防止](security.md#複数アカウントの取り違え防止)）。

## 結果の判定

- 投稿の成否は、画面の見た目ではなく、Chromeが受け取った`CreateTweet`の応答（`Network.getResponseBody`）で判定する。画面は、ログイン状態・想定外の画面の検出と、本文が取れないときのID確認に使うだけ。
- **成功**：HTTP 2xxで`data.create_tweet.tweet_results.result.rest_id`が数字のとき（`confirmedBy:"response"`）。本文が読めない2xxだけは、クリックの後に、自分のユーザー名の`/status/<数字>`を含むトーストが出たら成功にする（`confirmedBy:"toast"`）。結果は`tweetId`・`url`・`weightedLength`・`confirmedBy`で、`account`・`userName`が付く。応答の投稿者が設定のユーザー名と違えば成功にせず`ACCOUNT_MISMATCH`（`postAttempted:true`、`tweetId`・`url`付き）。
- **拒否**：2xxで`errors[]`があれば`API_REJECTED`、4xxは`API_HTTP_ERROR`。どちらもXの拒否として`xRejected:true`・`xHttpStatus`・分類（`rejectionReasons`）を付ける。
- **成否不明（`POST_UNCERTAIN`）**：5xx、通信の失敗（`loadingFailed`）、クリックの後30秒応答がない、2xxで`rest_id`も`errors`もない、`CreateTweet`の要求自体が見えない、の場合。投稿IDが確認できない結果は成功にしない（冷却は付けないが、自動再送もしない）。

## 送信と再試行

- 投稿作成・ログインは自動再送せず、本文の重複でも止めない（投稿履歴は持たない）。止めるのは冷却ガードだけで、冷却中でなければ明示的な再呼出しは同文も送り、受理・拒否はXに任せる。
- **クリックは1回の呼び出しで1回**。クリックの直前（`mousePressed`を送る直前）に`postAttempted`を真にし、それより前の失敗は`postAttempted:false`で、クリックの後はタブの移動・再読込もしない。クリックの後の失敗は、どんな原因でも`POST_UNCERTAIN`として扱う。
- 画像は`DOM.setFileInputFiles`で添付し、枠の数・`FINALIZE`の成功・投稿ボタンの状態で完了を確かめる。アップロードは再試行せず、失敗は`IMAGE_UPLOAD_FAILED`（`postAttempted:false`）、時間切れと、添付の枠は出たのに`upload.x.com`への要求が見えない早期失敗は`uploadWait`を返す（`reason`は`timeout`か`noUploadRequest`、`uploadRequestsSeen`は見た要求の数でURLは出さない）。詳細は [画像の添付とアップロード](image-upload.md)。
- 既知のエラーには固定の`stage`（`input_validation`・`post_guard`・`browser_prepare`・`image_upload`・`post_creation`）・`postAttempted`・`uploadAttempts`を残す。未知の内部エラーでは未送信と断定せず、成否不明は`POST_UNCERTAIN`とする。取消（`BROWSER_CANCELLED`）はクリックの前なら何も送らず、後なら成否不明。
- ブラウザの準備の失敗（`SESSION_REQUIRED`・`ACCOUNT_MISMATCH`・`BROWSER_UNAVAILABLE`・`BROWSER_PROFILE_IN_USE`・`BROWSER_BUSY`・`BROWSER_UNEXPECTED_SCREEN`など）は、stage `browser_prepare`・`postAttempted:false`で、記録も冷却もしない。固定手順が想定外の画面で止まったときは、タブを残して`browserSession`と`submitRef`を返し、AIが[汎用操作](interactive-recovery.md)で続けられる。投稿ボタンが押せずにクリック前で止まったエラーには、押せない理由の固定語`postButton`と候補が開いていたかの`typeaheadOpen`が付く（[画像の添付とアップロード](image-upload.md)）。投稿欄のクリック後・本文の入力後に、投稿欄が1つ見つからない・focusedにならない・本文が一致しないまま`SETTLE_BEFORE_CLICK`（8秒）待っても満たせず止まったエラーには、段階の固定語`composerStep`（`afterClick`・`afterTyping`）と、画面の区分の固定語`pageArea`（`home`・`compose`・`humanCheck`（`/account/access`）・`account`・`flow`・`premium`・`otherForbidden`・`otherAllowed`・`otherHost`。`urls::page_area`）が付く。生のパス・ホスト・本文は出さない。クリック直後も入力後と同じく`poll_view`で待つので、短い画面の乱れでは止まらない（覆いは待たずに止める）。この段階で`pageArea`が`humanCheck`（Xが`/account/access`の人間チェックを求めている）なら、失敗は`BROWSER_UNEXPECTED_SCREEN`ではなく固有の`HUMAN_CHECK_REQUIRED`にする。準備段階の失敗なので`postAttempted:false`で記録も冷却もせず、タブは残さず（`browserSession`なし）、`nextStep`は本人が`plumivox --login`（設定名入り）で解いてから呼び直す案内で、AIには通り抜けさせない。検知を避ける操作（遅延・マウス移動の偽装など）は入れない。投稿欄が消えたときの文面は段階ごとの固有の英語（`disappeared after it was clicked`／`after the text was typed`）。
