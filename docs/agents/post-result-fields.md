# 投稿結果の追加欄とツール説明

[投稿の成否](../design/post-error-fields.md) から分けた、エラーの追加欄と`post_tweet`の説明の詳細。冷却の`nextStep`（`post_in_progress`以外）には、シェルでこのサーバーの実行ファイル（MCPのコマンドに登録したパス）に`--post-guard clear`を付けて解除し、新しい呼び出しで送り直せると英語で書く（実パスは応答に出さない。`plumivox`はPATHに無い）（Xの拒否の理由には、送り直すとXの制限が重くなりうるという1文を添える）。AIが読む文言にCLIの操作を書くのは、この冷却の解除だけにする。サインインの案内は、コマンドではなくMCPツール`login_account`を書く。

## 追加欄

- `stage`は`input_validation`・`post_guard`・`browser_prepare`・`image_upload`・`video_upload`・`post_creation`・`pre_send`（アカウントの選択・設定の失敗）。本文・添付の検証、`browserSession`と`submitRef`の片方だけの指定、`BROWSER_SESSION_MISMATCH`は`input_validation`、セッションの無効・使用中とプロファイルの用意の失敗は`browser_prepare`。
- 添付に対応していない画面で止まった失敗は`attachmentsSupported:false`で、タブを残さない。
- 加重280超の`INVALID_TEXT`（stage `input_validation`）だけに`weightedLength`・`maxWeightedLength`・`excessWeightedLength`を付ける。
- postAttemptedが真の`API_REJECTED`・`API_HTTP_ERROR`・`POST_UNCERTAIN`には英語の固定文`nextStep`を付ける。
  - `POST_UNCERTAIN`：投稿済みかもしれないので数分待ってget_my_postsで確認する。
  - `automation_suspected`・`rate_limit`・`daily_limit`・`account_locked`・`account_suspended`：Xが制限している可能性があるので本人に伝え、数分以上待って確認する。
  - それ以外：再送前に確認し、繰り返し再送しない。
- 画像アップロード・読取り・ログインのエラーには、この`nextStep`を付けない。ログイン・本人確認のエラーの`nextStep`は、`login_account`（設定名が分かれば`account`つき）で窓を開き、利用者が手でサインインして窓を閉じるのを待ってからもう一度呼ぶ手順と、黙って諦めず必ず利用者へ伝える依頼を含む固定文にする（[login-and-identity.md](login-and-identity.md#本人確認)）。
- 冷却中・保存先が使えないときは`POST_COOLDOWN`・`POST_GUARD_UNAVAILABLE`（stage `post_guard`、postAttempted false、uploadAttempts 0）。`POST_COOLDOWN`と、拒否で冷却が始まった・延びたエラーには`cooldownReason`・`retryAfter`（RFC 3339 UTC）・`retryAfterSeconds`を付ける。
- `POST_COOLDOWN`の`nextStep`は、`post_in_progress`なら何も送っていないこと、必要なら`retryAfter`の後に同じ内容で1回だけ呼んでよいことを伝え、Xの制限の理由なら本人に`retryAfter`を伝え、シェルでこのサーバーの実行ファイルに`--post-guard clear`を付けて解除し新しい呼び出しで送り直してよい（ただし送り直すとXの制限が重くなりうる）ことを伝える。`NEXT_STEP_UNCERTAIN`は`retryAfter`があれば再送をその後にするよう伝える。
- 画像の添付が終わらなかった`IMAGE_UPLOAD_FAILED`は`uploadWait`を返す。`reason`は`timeout`（時間切れ）か`noUploadRequest`（添付の枠は出たが`upload.x.com`への要求が見えないまま猶予が過ぎ、クリックせずに止めた）で、`uploadRequestsSeen`（見た要求の数。URLは出さない）と、`expected`・`attached`・`finalizedUploads`・`pendingRequests`の数も返す。動画は`VIDEO_UPLOAD_FAILED`で、`reason`に`processingFailed`が加わり`processingSucceeded`が付く（[画像の添付とアップロード](../design/image-upload.md)）。
- 全応答（成功・失敗）に、選んだ`account`（設定名）と`userName`が付く（[複数アカウントの取り違え防止](account-mismatch-prevention.md)）。

## ツール説明

`post_tweet`の説明には次を載せる。

- 加重文字数の数え方：URLは23、U+10FFまでとU+2010-201F・U+2032-2037は1、それ以外の句読点・CJK・全角・絵文字は2。
- 投稿の間隔に固定の制限は無いが、利用者の求めがなければ連投しないこと（短い間隔の連投でXに自動化と判定されたことがある）。
- 冷却ガード：別の投稿の送信中と、Xが制限を返した後（レート制限15分・自動化の疑い3時間・1日の上限6時間・ロック／凍結24時間。連続しても延びない）は、何も送らずChromeも起動せず`POST_COOLDOWN`を返す。`retryAfter`を本人へ伝える。MCPから解除できない（シェルの`plumivox --post-guard clear`で解除できる）。成否不明・中断の後は冷却せず、再送はしないので`get_my_posts`で確かめる。
- クリックは1回の呼び出しで最大1回であること。
- `browserSession`・`submitRef`による再開。
