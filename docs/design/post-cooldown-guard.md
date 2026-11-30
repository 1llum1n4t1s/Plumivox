# 投稿の冷却ガード

[security.md](security.md#投稿の冷却ガード) の詳細。Xが制限を返した（レート制限・自動化の疑い・1日の上限・ロック／凍結）あとは、次の投稿ができないと分かり切っており、直後の再送はさらに悪化させる。`src/post_guard.rs`はそのときだけXのユーザー名ごとに全プロセス共通の冷却をかける（通常の投稿間隔の制限・成否不明や中断・重複・状態の作り直しの冷却は無い）。別プロセスの送信中は冷却ではなく同時送信の排他（`post_in_progress`）で断る。冷却中の`post_tweet`はChromeを起動せず、Xへ何も送らず`POST_COOLDOWN`で断る。値は固定の定数で、設定項目は無い。

冷却の長さの表・時計・停止・解除の詳細は [post-cooldown-rules.md](../agents/post-cooldown-rules.md) を参照する。

## 順序と保存

- **順序**：`get_account`→`prepare_post`（本文・画像の検証）→`acquire`→`open_browser`（Chromeの起動・接続、ログインと本人確認、本文の入力と照合、画像の添付）→`submit`（クリック1回）→`finish`。`open_browser`の失敗（`postAttempted:false`）は記録せず`release`で放す。冷却ガードはChromeの起動より前に置くので、冷却中はChromeを起動せず、偽Chromeへの要求も0件。`browserSession`付きの再呼び出しも、最初から同じ順序をたどる。
- **保存**：`<状態ルート>/post-guard/<hash>.json`と同じフォルダーの`<hash>.lock`。`hash`は`post-guard\n`＋小文字のXユーザー名（設定名ではない）のSHA-256。本人限定・リンク拒否・64KiBまで。一時ファイル（`.post-guard-<hash>-<乱数>.tmp`）から置換し、途中で残った自分の分（同じ`hash`の通常ファイルだけ）はロック取得後に片付ける。排他は約500ms待ち、取れなければ`post_in_progress`（1分）で断る。
- **状態に入れるもの**：schema、設定名（Xのユーザー名と一致するか含むだけなら`<user>`。4文字未満は完全一致のときだけ）、更新時刻、最後の試行時刻、送信中印（`inFlight`）、冷却（理由・開始・期限）、strikesと最後のstrike時刻、履歴（最大32件。時刻・段階・エラーコード・分類・`xErrorCode`・`xHttpStatus`の短い固定語）。本文・Xの文面・ユーザー名・ユーザー名から導いたキー・資格情報は入れない。応答（`POST_COOLDOWN`など）には、設定名とユーザー名が付く（[複数アカウントの取り違え防止](security.md#複数アカウントの取り違え防止)）。状態ファイルとCLIの`status`には出ない。

## 汎用操作との関係

冷却中は`browser_snapshot`・`browser_action`も断り、Chromeに触れない。例外は、タブを閉じるだけでXへ何も送らない`action=close`と定期の片付けだけ。`browserSession`付きの`post_tweet`も通常と同じ冷却の確認を通る（[interactive-recovery.md](interactive-recovery.md#投稿の再開submitref)）。

## 限界と設計判断

シェルを使えるエージェントはCLIや状態ファイルの削除で解除できるため、強い防御ではなく、Xの制限の直後に誤って再送しないための仕組みである。冷却で止まったときはAIが自分の判断で`plumivox --post-guard clear`を実行して解除してよいので、冷却の`nextStep`（`post_in_progress`以外）にだけそのコマンド名を英語で書く（Xの拒否の理由には、送り直すと制限が重くなりうるという注意を添える）。MCPの解除ツールは作らない。常駐プロセス（daemon）に置かないのは、プロセスが終われば状態が消えるためで、ファイル＋ロックなら全プロセスで共通にできる。冷却中に待って後から送らないのは自動再送と同じになるためで、待ち時間は`retryAfter`で返し、再開は本人に委ねる。画像を送った後でも、投稿ボタンを押す前に止まっただけの試みには冷却を付けない。投稿は作られず二重投稿の恐れがないためで、呼び直しによる画像の再送は許容する。
