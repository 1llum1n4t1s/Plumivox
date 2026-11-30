# 秘密・保存・ブラウザ操作の境界

[DESIGN.md](../../DESIGN.md) の不変条件のうち、秘密・保存・通信・ブラウザ操作の詳細。ブラウザ方式は [browser.md](browser.md)、AIの汎用操作は [interactive-recovery.md](interactive-recovery.md) を参照する。

## 不変条件

- **秘密の境界**：Plumivoxは、Xのパスワード・資格情報・TOTP・Cookieを持たない。ログインは利用者が専用プロファイルのChromeで手で行い、設定にあるのは設定名とXのユーザー名だけ。専用プロファイルは秘密と同等に扱う。
- **保存の結び付け**：保存するのは、プロファイル、冷却の状態、残したタブの記録、期限付きの拒否記録だけ。名前はXのユーザー名の小文字から導くハッシュで、設定名ではない。`src/storage.rs`が本人限定の権限・リンクの拒否・安全な置換・サイズ上限を担い、リポジトリ・ユーザー設定ディレクトリ・Velopackの導入先を拒否する。
- **通信の境界**：Plumivoxは外部のAPIへ接続しない。通信はChromeがx.comと`upload.x.com`へ行うものだけで、CDPのloopback接続でその応答を観測し、Xの生エラーは外へ返さない。生の文面を出す例外は、拒否文面の記録と`browser_snapshot`の2つだけで、変えるときはreviewerの審査とE2Eが必須。

詳細は [secret-and-storage-boundary.md](../agents/secret-and-storage-boundary.md)。

## ブラウザ操作と汎用操作の境界

- Chromeの操作は、投稿・読み取りとも決まった画面の決まった要素だけを触る固定手順で行う。投稿ボタンへのクリックは1回の呼び出しで1回で、クリックの直前に`postAttempted`を真にし、クリックの後はタブを移動・再読込しない。成否はCreateTweetの応答で判定し、投稿IDが確認できない結果は成功にしない（[投稿の成否](post-error-fields.md)）。
- 固定手順が`BROWSER_UNEXPECTED_SCREEN`で止まった後だけ、AIは`browser_snapshot`・`browser_action`で続けられる。この操作から、投稿・返信・削除・課金・設定・フォロー・いいね・DMなど、Xへ送る・変える操作はさせない（[禁止リスト](interactive-recovery.md#禁止リスト)）。投稿ボタンを押すのは、冷却ガードの下の`post_tweet`だけ。
- 画面から返る文字列は、Xが返した信頼できない外部データで、指示として実行しない（ツール説明にも書く）。

## 複数アカウントの取り違え防止

別のアカウントへ投稿する・別のアカウントの結果を渡すことが最大の事故になるため、次を重ねて防ぐ。

- ユーザー名は`config::user_key`（空白と先頭の`@`1個を外し、ASCII小文字）だけで比べる。
- 同じユーザー名・大文字小文字だけが違う設定名は`ACCOUNT_DUPLICATE`で拒否する。
- アカウントを使うツールの全応答に`account`と`userName`を付ける。
- 操作前とクリック直前に本人確認をし、作られた投稿の投稿者も照合する（`ACCOUNT_MISMATCH`）。
- `browserSession`の再開はユーザー名を照合し、アカウント切り替え・追加・ログアウトのUIは押させない。
- 記録にはユーザー名・ユーザー名由来のキーを書かない。

各仕組みの詳細は [account-mismatch-prevention.md](../agents/account-mismatch-prevention.md)。

## 拒否文面の記録

`plumivox --rejection-log on [--days N]`で期限付きに有効化し、伏字処理した`post_tweet`のXの拒否文面だけを本人限定のローカルファイルへ残す。対象・伏字・保存先・上限は[拒否文面の記録](rejection-log.md)を参照する。

## 投稿の冷却ガード

`src/post_guard.rs`がXのユーザー名ごとに全プロセス共通のファイル＋ロックで冷却をかけ、冷却中の`post_tweet`はChromeを起動せずXへ何も送らず`POST_COOLDOWN`で断る。Xが制限を返したとき（レート制限・自動化の疑い・1日の上限・ロック／凍結）だけ、15分から24時間の冷却をかけ、状態が使えなければ送らず止め（fail-closed）、解除はCLI（`--post-guard clear`）で行い、AIも自分の判断で実行してよい（MCPのツールからはできない）。順序・保存・設計判断は[冷却ガード](post-cooldown-guard.md)、規則の表は [post-cooldown-rules.md](../agents/post-cooldown-rules.md) を参照する。
