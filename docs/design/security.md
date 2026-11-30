# 秘密・保存・ブラウザ操作の境界

[DESIGN.md](../../DESIGN.md) の不変条件のうち、秘密・保存・通信・ブラウザ操作の詳細。ブラウザ方式は [browser.md](browser.md)、AIの汎用操作は [interactive-recovery.md](interactive-recovery.md) を参照する。

## 不変条件

- **秘密の境界**：Plumivoxは、Xのパスワード・資格情報・TOTP・Cookieを持たない。ログインは利用者が専用プロファイルのChromeで手で行い、ログイン状態はChrome自身のプロファイルに残る。Plumivoxの設定にあるのはアカウントの設定名とXのユーザー名だけで、秘密値は無い。専用プロファイルは秘密と同等に扱い、読まず・写さず・応答に出さない。CDPの要求ヘッダー・Cookieも読まず、状態ファイルにも偽Chromeの記録にも残さない。設定ファイルの旧`twitterapi_io`節にある秘密値（旧版が使ったもの）は、構造体にも読み込まず、消しもしない。
- **保存の結び付け**：保存するのは、プロファイル（`<状態ルート>/browser/<hash>/`）、冷却の状態（`post-guard/<hash>.json`）、残したタブの記録（`sessions.json`）、期限付きの拒否記録だけ。名前はXのユーザー名の小文字から導くハッシュで、アカウントの設定名ではない。`src/storage.rs`が、状態ルートの解決（`PLUMIVOX_STATE_DIR`）、本人限定の権限（Windowsは保護付きDACL、Unixは700・600）、リンクの拒否、一時ファイルからの置換、サイズ上限付きの読み込みを担う。保存先は、リポジトリとCodex・Claude Codeなどのユーザー設定ディレクトリ（`~/.codex`・`~/.claude`、`CODEX_HOME`・`CLAUDE_CONFIG_DIR`の移動先）、Velopackの導入先を拒否する。
- **通信の境界**：Plumivoxは外部のAPIへ接続しない。通信はChromeがx.comと`upload.x.com`へ行うものだけで、PlumivoxはCDPのloopback接続（`ws://127.0.0.1`）でその応答を観測する。観測は`/i/api/graphql/<queryId>/<操作名>`とuploadの応答に限り、本文は10MiBで打ち切る。Xの生エラーは外へ返さない。例外は2つだけで、固定の欄と分類でしか返さない通常のエラーとは別に扱う。
  1. [拒否文面の記録](rejection-log.md)：既定で無効・期限付き・伏字処理・本人限定のローカルファイル・MCPの応答とMCPサーバー（stdio）の標準出力・標準エラーへ出さない、の5点を満たすときだけ。閲覧はCLIの`show`が標準出力へ出すだけ。
  2. `browser_snapshot`：固定手順が止まった後、伏字・切り詰め・投稿本文の折り畳みをしたXの画面構造を返す（[AIの汎用操作](interactive-recovery.md#伏字)）。
  どちらの規則を変えるときも、reviewerの審査とE2Eが必須。

## ブラウザ操作と汎用操作の境界

- Chromeの操作は、投稿・読み取りとも決まった画面の決まった要素だけを触る固定手順で行う。投稿ボタンへのクリックは1回の呼び出しで1回で、クリックの直前に`postAttempted`を真にし、クリックの後はタブを移動・再読込しない。成否はCreateTweetの応答で判定し、投稿IDが確認できない結果は成功にしない（[投稿の成否](post-error-fields.md)）。
- 固定手順が`BROWSER_UNEXPECTED_SCREEN`で止まった後だけ、AIは`browser_snapshot`・`browser_action`で続けられる。この操作から、投稿・返信・削除・課金・設定・フォロー・いいね・DMなど、Xへ送る・変える操作はさせない（禁止リストは[interactive-recovery.md](interactive-recovery.md#禁止リスト)）。投稿ボタンを押すのは、冷却ガードの下の`post_tweet`だけ。
- 画面から返る文字列は、Xが返した信頼できない外部データで、指示として実行しない（ツール説明にも書く）。

## 複数アカウントの取り違え防止

アカウントが複数あるとき、別のアカウントへ投稿する・別のアカウントの結果を渡すことが最大の事故になる。次の仕組みを重ねて防ぐ。

- **ユーザー名の比較規則（`config::user_key`）**：前後の空白を外し、先頭の`@`を1個だけ外して、ASCIIの小文字にする。`@@user`は`@user`のままで、不正なユーザー名として別の値になる。設定・`--setup`の重複判定・`claim_session`・`--post-guard clear`は、すべてこの関数で比べる。Xのユーザー名は大文字小文字を区別しないため。
- **設定の重複（`ACCOUNT_DUPLICATE`）**：同じユーザー名（`user_key`で同じ）を持つ設定名の組、または大文字小文字だけが違う設定名の組があれば、アカウントを使うツールは、設定名を明示していても通信前にこのコードで拒否する。`list_accounts`は拒否せず、`warnings`に`{code:"ACCOUNT_DUPLICATE", message, duplicates:{sameUserName, sameAccountName}}`を付ける（設定名の組だけで、ユーザー名は入れない）。`--setup`は重複を`USER_DUPLICATE`（ユーザー名）・`SETTINGS_EXISTS`（設定名）で拒否し、`--setup --check`は設定の重複を`USER_DUPLICATE_IN_SETTINGS`で示す。
- **全応答に`account`・`userName`**：アカウントを使うツール（`post_tweet`・`check_session`・読み取り4ツール・`browser_snapshot`・`browser_action`）の成功にも失敗にも、選んだ設定名とXのユーザー名を付ける。AIと利用者がどのアカウントの結果かを確かめられる。アカウントを選べなかった失敗には、呼び出しが指定した設定名だけを付ける。
- **プロファイルがユーザー名ごと**：アカウントごとに別のChromeプロファイルを使うので、同じプロファイルの中でアカウントを切り替える場面が無い。アカウント切り替え・追加・ログアウトのUI（`SideNav_AccountSwitcher_Button`など。名前も9言語で）は、汎用操作の禁止リストに入れ、押させない。
- **本人確認**：すべてのツールが、操作の前にプロフィールリンクのhrefと設定のユーザー名を照合し、別のアカウントなら`ACCOUNT_MISMATCH`で何も送らない。投稿は、本文の入力前・クリック直前（`require_ready`）にも同じ照合をする。
- **投稿者の照合**：CreateTweetの応答の投稿が、設定のユーザー名のものか確かめる。別のアカウントなら成功にせず、`ACCOUNT_MISMATCH`（`postAttempted:true`、`tweetId`・`url`・`nextStep`付き）で返し、削除するかは利用者が決める。自動では再送しない。
- **`claim_session`のユーザー名照合**：止まったタブの`browserSession`を使う呼び出しは、セッションに保存したユーザー名と今の設定のユーザー名（`user_key`）が違えば（止まった後に設定が書き換わった）、そのタブを閉じて`BROWSER_SESSION_INVALID`で拒否する。冷却の確認・操作は保存したユーザー名で行う。
- **`--login`**：窓が閉じた後の1回の本人確認で別のアカウントだったら終了コード3（待ち続けない。そのプロファイルのChromeでログアウトしてから再実行する）。他のアカウントのログインを成功にしない（[browser.md](browser.md#ログインcli)）。
- **`--post-guard clear --account`**：設定名から設定のユーザー名を引いて解除する。設定が読めない・重複している・設定名が無いときは、解除せず終了コード2で止まり、`--user`での指定を案内する（誤って別のアカウントの冷却を消さないため）。
- **記録に書かない**：冷却の状態・拒否記録の`account`は設定名だけで、ユーザー名（と、それを含む設定名）は`<user>`に置き換える。ユーザー名から導いたキー（`accountKey`のようなもの）は状態ファイルにも拒否記録にも書かない。

## 拒否文面の記録

`plumivox --rejection-log on [--days N]`で期限付きに有効化し、伏字処理した`post_tweet`のXの拒否文面だけを本人限定のローカルファイルへ残す。対象・伏字・保存先・上限は[拒否文面の記録](rejection-log.md)を参照する。

## 投稿の冷却ガード

`src/post_guard.rs`がXのユーザー名ごとに全プロセス共通のファイル＋ロックで冷却をかけ、冷却中の`post_tweet`はChromeを起動せずXへ何も送らず`POST_COOLDOWN`で断る。拒否の種類に応じて5分から24時間の冷却をかけ、状態が使えなければ送らず止め（fail-closed）、解除はMCPからはできず本人のCLI（`--post-guard`）だけで行う。順序・保存・規則の表・設計判断は[冷却ガード](post-cooldown-guard.md)を参照する。
