# 投稿結果の追加欄とツール説明

[投稿の成否](../design/post-error-fields.md) から分けた、エラーの追加欄と`post_tweet`の説明の詳細。AIが読む文言にCLIのコマンド名は書かない。

## 追加欄

- 加重280超の`INVALID_TEXT`（stage `input_validation`）だけに`weightedLength`・`maxWeightedLength`・`excessWeightedLength`を付ける。
- postAttemptedが真の`API_REJECTED`・`API_HTTP_ERROR`・`POST_UNCERTAIN`には英語の固定文`nextStep`を付ける。
  - `POST_UNCERTAIN`：投稿済みかもしれないので数分待ってget_my_postsで確認する。
  - `automation_suspected`・`rate_limit`・`daily_limit`・`account_locked`・`account_suspended`：Xが制限している可能性があるので本人に伝え、数分以上待って確認する。
  - それ以外：再送前に確認し、繰り返し再送しない。
- 画像アップロード・読取り・ログインのエラーには、この`nextStep`を付けない。ログイン・本人確認のエラーの`nextStep`は、本人にこのPCでPlumivoxのサインインを実行してもらう固定文にする。
- 冷却中・保存先が使えないときは`POST_COOLDOWN`・`POST_GUARD_UNAVAILABLE`（stage `post_guard`、postAttempted false、uploadAttempts 0）。`POST_COOLDOWN`と、拒否で冷却が始まった・延びたエラーには`cooldownReason`・`retryAfter`（RFC 3339 UTC）・`retryAfterSeconds`を付ける。
- `POST_COOLDOWN`の`nextStep`は、`min_interval`・`post_in_progress`なら何も送っていないこと、必要なら`retryAfter`の後に同じ内容で1回だけ呼んでよいこと（5分以上空ける）を伝え、他の理由なら本人に伝えて`retryAfter`まで呼ばないことを伝える。`NEXT_STEP_UNCERTAIN`は`retryAfter`があれば再送をその後にするよう伝える。
- 全応答（成功・失敗）に、選んだ`account`（設定名）と`userName`が付く（[複数アカウントの取り違え防止](account-mismatch-prevention.md)）。

## ツール説明

`post_tweet`の説明には次を載せる。

- 加重文字数の数え方：URLは23、U+10FFまでとU+2010-201F・U+2032-2037は1、それ以外の句読点・CJK・全角・絵文字は2。
- 連投は数分空けること。
- 冷却ガード：直前の試行から5分以内・送信中・Xの制限後は、何も送らずChromeも起動せず`POST_COOLDOWN`を返す。`retryAfter`を本人へ伝える。MCPから解除できない。期間はXの制限後15分から数時間、成否不明・中断後15分。
- クリックは1回の呼び出しで最大1回であること。
- `browserSession`・`submitRef`による再開。
