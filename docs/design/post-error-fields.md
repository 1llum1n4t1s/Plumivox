# 投稿の成否とエラーの追加欄

[api-reference.md](api-reference.md) の詳細。冷却の規則は [冷却ガード](post-cooldown-guard.md)、拒否の分類は [拒否理由の分類](rejection-classification.md) を参照する。

## 結果の判定

- 投稿の成否は、画面の見た目ではなく、Chromeが受け取った`CreateTweet`の応答（`Network.getResponseBody`）で判定する。画面は、ログイン状態・想定外の画面の検出と、本文が取れないときのID確認に使うだけ。
- **成功**：HTTP 2xxで`data.create_tweet.tweet_results.result.rest_id`が数字のとき（`confirmedBy:"response"`）。本文が読めない2xxだけは、クリックの後に、自分のユーザー名の`/status/<数字>`を含むトーストが出たら成功にする（`confirmedBy:"toast"`）。結果は`tweetId`・`url`・`weightedLength`・`confirmedBy`で、`account`・`userName`が付く。応答の投稿者が設定のユーザー名と違えば成功にせず`ACCOUNT_MISMATCH`（`postAttempted:true`、`tweetId`・`url`付き）。
- **拒否**：2xxで`errors[]`があれば`API_REJECTED`、4xxは`API_HTTP_ERROR`。どちらもXの拒否として`xRejected:true`・`xHttpStatus`・分類（`rejectionReasons`）を付ける。
- **成否不明（`POST_UNCERTAIN`）**：5xx、通信の失敗（`loadingFailed`）、クリックの後30秒応答がない、2xxで`rest_id`も`errors`もない、`CreateTweet`の要求自体が見えない、の場合。投稿IDが確認できない結果は成功にしない。

## 送信と再試行

- 投稿作成・ログインは自動再送せず、本文の重複でも止めない（投稿履歴は持たない）。止めるのは冷却ガードだけで、冷却中でなければ明示的な再呼出しは同文も送り、受理・拒否はXに任せる。
- **クリックは1回の呼び出しで1回**。クリックの直前（`mousePressed`を送る直前）に`postAttempted`を真にし、それより前の失敗は`postAttempted:false`で、クリックの後はタブの移動・再読込もしない。クリックの後の失敗は、どんな原因でも`POST_UNCERTAIN`として扱う。
- 画像は、検証済みのバイト列（PNG・JPEG、1枚5MiBまで、4枚まで）を状態ルートの一時フォルダー（`uploads`）へ写し、`DOM.setFileInputFiles`で添付する。添付の完了は、`removeMedia`の枚数と`upload.x.com`の応答で確かめる（待ちは90秒まで）。**画像のアップロードは再試行しない**。失敗は`IMAGE_UPLOAD_FAILED`（stage `image_upload`、`postAttempted:false`）で、Xが拒否した応答は`x_details`で分類して冷却に数える。`uploadAttempts`はXへ実際に送れた枚数で、ローカルの失敗は0。
- 既知のエラーには固定の`stage`（`input_validation`・`post_guard`・`browser_prepare`・`image_upload`・`post_creation`）・`postAttempted`・`uploadAttempts`を残す。未知の内部エラーでは未送信と断定せず、成否不明は`POST_UNCERTAIN`とする。取消（`BROWSER_CANCELLED`）はクリックの前なら何も送らず、後なら成否不明。
- ブラウザの準備の失敗（`SESSION_REQUIRED`・`ACCOUNT_MISMATCH`・`BROWSER_UNAVAILABLE`・`BROWSER_PROFILE_IN_USE`・`BROWSER_BUSY`・`BROWSER_UNEXPECTED_SCREEN`など）は、stage `browser_prepare`・`postAttempted:false`で、記録も冷却もしない。固定手順が想定外の画面で止まったときは、タブを残して`browserSession`と`submitRef`を返し、AIが[汎用操作](interactive-recovery.md)で続けられる。

## 追加欄

- 加重280超の`INVALID_TEXT`（stage `input_validation`）だけに`weightedLength`・`maxWeightedLength`・`excessWeightedLength`を付ける。
- postAttemptedが真の`API_REJECTED`・`API_HTTP_ERROR`・`POST_UNCERTAIN`には英語の固定文`nextStep`を付ける。`POST_UNCERTAIN`は「投稿済みかもしれないので数分待ってget_my_postsで確認」、`automation_suspected`・`rate_limit`・`daily_limit`・`account_locked`・`account_suspended`は「Xが制限している可能性があるので本人に伝え、数分以上待って確認」、それ以外は「再送前に確認し、繰り返し再送しない」。画像アップロード・読取り・ログインのエラーには付けない。ログイン・本人確認のエラーの`nextStep`は、本人にこのPCでPlumivoxのサインインを実行してもらう、という固定文で、CLIのコマンド名は書かない。
- 冷却中・保存先が使えないときは`POST_COOLDOWN`・`POST_GUARD_UNAVAILABLE`（stage `post_guard`、postAttempted false、uploadAttempts 0）。`POST_COOLDOWN`と、拒否で冷却が始まった・延びたエラーには`cooldownReason`・`retryAfter`（RFC 3339 UTC）・`retryAfterSeconds`を付ける。`nextStep`は、`min_interval`・`post_in_progress`なら何も送っていないこと、必要なら`retryAfter`の後に同じ内容で1回だけ呼んでよいこと（5分以上空ける）、他の理由なら本人に伝えて`retryAfter`まで呼ばないことを伝える。`NEXT_STEP_UNCERTAIN`は`retryAfter`があれば再送をその後にするよう伝える。
- 全応答（成功・失敗）に、選んだ`account`（設定名）と`userName`が付く（[複数アカウントの取り違え防止](security.md#複数アカウントの取り違え防止)）。

## ツール説明

`post_tweet`の説明には、加重文字数の数え方（URL 23、U+10FFまでとU+2010-201F・U+2032-2037は1、それ以外の句読点・CJK・全角・絵文字は2）、連投は数分空けること、冷却ガード（直前の試行から5分以内・送信中・Xの制限後は何も送らずChromeも起動せず`POST_COOLDOWN`を返す、`retryAfter`を本人へ伝える、MCPから解除できない。期間はXの制限後15分から数時間、成否不明・中断後15分）、クリックは1回の呼び出しで最大1回であること、`browserSession`・`submitRef`による再開を載せる。AIが読む文言にCLIのコマンド名は書かない。
