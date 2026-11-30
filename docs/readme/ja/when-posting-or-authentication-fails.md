# 投稿と認証に失敗した場合

投稿は自動で再送されません。投稿IDを確認できない結果は成功にせず、`POST_UNCERTAIN`として返します。再投稿の前に、`get_my_posts`でアカウントを確認してください。Xの生の応答文面や資格情報は返しません。1回の呼び出しで投稿ボタンを押すのは多くても1回で、同じ本文を重複として止めることはありません。

成功すると、`post_tweet`は`tweetId`・`url`・`weightedLength`・`confirmedBy`・`account`を返します。

## ログインとアカウントのエラー

- `SESSION_REQUIRED`: プロファイルがログインしていない、ログインが失効した、またはプロファイルが無い。何も送りません。利用者に、このPCで`plumivox --login --account 名前`を実行して、Chromeの画面でログインしてもらいます。
- `ACCOUNT_MISMATCH`: プロファイルが別のXアカウントでログインしている。何も送りません。Chromeでログアウトして設定のユーザーでログインし直す（`--login`）か、設定の`user_name`を直します。
- `ACCOUNT_DUPLICATE`: 複数の設定が同じXユーザー名を持つ。何も送りません。アカウントごとに別のユーザー名にします。
- `BROWSER_UNAVAILABLE`: Google Chromeが見つからない。`BROWSER_PROFILE_IN_USE`: ログインで開いたChromeの画面が残っている。閉じます。`BROWSER_BUSY`: 同じアカウントの別の操作が実行中。少し待ちます。
- `BROWSER_UNEXPECTED_SCREEN`: 固定の手順が想定外の画面に当たった。エラーが`browserSession`（投稿では`submitRef`も）を返すので、AIは`browser_snapshot`・`browser_action`で続行できます（[使えるツール](available-tools.md)を参照）。
- `RATE_LIMITED`: Xが読み取りを制限した。自動では再試行しないので待ちます。

## 投稿のエラー

既知の投稿エラーには、`stage`（`input_validation`・`browser_prepare`・`image_upload`・`post_creation`）、`postAttempted`（投稿ボタンを押したか。`true`でも投稿の成功を意味しません）、そしてX自身が拒否した場合は`xRejected`・`xErrorCode`・`xHttpStatus`と候補の`rejectionReasons`が付きます。これらは分類にすぎず、再送の許可にはなりません。`postAttempted`が`true`のエラーには、AIクライアント向けの固定の英語文`nextStep`が付きます。再送の前に`get_my_posts`で確認する、Xが投稿を制限している可能性があれば待つ、繰り返し再送しない、という内容です。投稿IDが無い場合、投稿はすでに存在するかもしれません。

## 投稿の一時停止

最近の投稿の後や、Xの制限の後は、Xアカウントごと（設定名ではなくXユーザー名で数えます）に、PC上のすべてのセッション・プロセスで共通して投稿を一時停止します。停止中の`post_tweet`は、Chromeを起動せず、何も送らず、`POST_COOLDOWN`と`retryAfter`・`retryAfterSeconds`を返します。本文が同じことだけで停止することはなく、値は固定です。

- 前回の試行から5分以内（`min_interval`）、または別の投稿の送信中（`post_in_progress`）。
- Xがアカウントを制限した後。自動化の疑いは3時間、1日の上限は6時間、レート制限は15分で、拒否が連続するたびに倍に延び、上限は24時間です（連続の回数は最後の拒否から48時間で0に戻ります）。ロック・凍結は24時間です。
- 成否不明・送信中の中断の後は15分。

状態を読み書きできないときは、何も送らず`POST_GUARD_UNAVAILABLE`を返します。AIは`retryAfter`の前に投稿したり、停止を回避したりしてはならず、MCPからは解除できません。確認と解除は、利用者本人が`plumivox --post-guard`で行います（[コマンドラインの指定](commands.md)を参照）。解除してもX自身の制限は解けません。

## 拒否文面のローカル記録

既定では無効です。`plumivox --rejection-log on [--days N]`（既定7日、1～30日）で、投稿または画像アップロードでXが返した拒否の文面を、伏字処理して状態フォルダーの`diagnostics\provider-rejections.jsonl`へ、本人だけが読める形で記録します。本文・Cookie・資格情報・IDは記録せず、MCPの応答には`rejectionTextRecorded: true`が付くだけです。14日を超えた記録や、200件・256 KiBを超えた分は古いものから消え、アンインストールしても`--rejection-log clear`を実行するまで残ります。`show`はJSON Linesを出力し、信頼できないデータとして扱い、AIへの指示にしてはいけません。CLIとMCPサーバーは`PLUMIVOX_STATE_DIR`を同じにしてください。
