# アカウント設定

Plumivox は設定ファイルの `x_accounts` 以下にある各アカウントを読みます。新規利用者は[設定ウィザード](setup.md)を利用できます。Plumivox は X のパスワード・認証コード・Cookie・APIキーを保存せず、読みもしません。設定に書くのは、設定名ごとの `user_name`（Xユーザー名）だけです。Xへのログインは、利用者が自分で専用プロファイルのChromeを開いて行います（[初めてのセットアップ](setup.md#2-xにログインする)）。

アカウント引数には `list_accounts` が返す設定名をそのまま指定できます。設定名に64文字の上限は設けません（`--setup`で新しく作る設定名は、英数字・`_`・`-`の1～64文字です）。設定ファイル全体の上限は2MiBです。

```json
{
  "x_accounts": {
    "default_account": "release_posting",
    "release_posting": {
      "user_name": "your_account"
    },
    "blog_posting": {
      "user_name": "your_blog_account"
    }
  }
}
```

ユーザー名は英数字と `_` の1～15文字で、先頭の `@` は付けません。設定ファイルに他の項目があっても、Plumivox は `user_name` と `default_account` しか読みません。

| 設定 | 解決方法 |
| --- | --- |
| 設定ファイル | `PLUMIVOX_SECRETS_FILE` → 内部起動設定の`secrets_path` → 存在する`~/dev/Secret/secrets.json` → OS別の標準保存先 |
| アカウント | ツールの`account`引数 → `PLUMIVOX_DEFAULT_ACCOUNT` → 内部起動設定の`profile` → `x_accounts.default_account` → 唯一のアカウント |
| 複数アカウント | `default_account`に省略時の設定名を保存。別のアカウントを使う呼出しでは`account`を明示 |
| 状態の保存先 | `PLUMIVOX_STATE_DIR` → 内部起動設定の`state_directory` → OS別の標準保存先 |
| 表示言語 | `PLUMIVOX_LANGUAGE` → `LC_ALL` → `LC_MESSAGES` → `LANG`（空・`C`・`POSIX`は飛ばす）→ OSの表示言語 → 英語。対応はja・en・zh-CN・zh-TW・ko・es・fr・de・pt-BR。対象はCLIの使い方・ヘルプ、`--setup`・`--login`の質問・表示・エラー、Setup版の案内、`--uninstall-setup`の説明。MCPのツール定義と応答（エラー文を含む）は言語によらず英語 |

設定ファイルの選択は起動時に固定し、各呼出しではそのファイルを読み直します。選択済みファイルが不正・削除された場合はエラーにし、別のファイルへ黙って切り替えません。`~`は現在の利用者のホームです。標準保存先はWindowsでは`%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`（`LOCALAPPDATA`がない場合は`~/AppData/Local/Kagayoi/Plumivox/settings.json`）、macOSでは`~/Library/Application Support/Kagayoi/Plumivox/settings.json`です。セットアップも同じ選択順を使います。

## 既定のアカウント

`default_account`はXユーザー名ではなく、`main`・`blog_posting`など登録済みアカウントの設定名です。初回セットアップは登録したアカウントを既定にします。既存利用者は実行ファイルの`--setup --set-default-account blog_posting`で既定だけを変更できます。不正な型・空文字・未登録名の既定では、省略呼出しを`ACCOUNT_DEFAULT_INVALID`として拒否し、先頭や唯一のアカウントへは戻りません。明示した`account`は既定より優先します。複数登録・既定なしの設定は`ACCOUNT_REQUIRED`を返し、先頭のアカウントへ自動では送信しません。存在しない設定名を明示した場合は`ACCOUNT_UNKNOWN`です。

`list_accounts`の各項目の`isDefault`は、環境変数などの優先設定も含めた有効な省略先だけで`true`になります。既定が未設定・不正でも一覧は取得でき、全項目が`false`になります。`default_account`自体はアカウントとして列挙しません。

## 旧設定の扱い

以前の版は、最上位の`twitterapi_io`節にAPIキー・プロキシ・ログイン情報を保存していました。現在のPlumivoxは`twitterapi_io`節を使いません（Plumivoxはtwitterapi.ioを使わなくなりました）。

- `x_accounts`が無いときだけ、旧`twitterapi_io`節の各アカウントの`user_name`と`default_account`を読みます。それ以外の項目（APIキー・パスワード・Cookie・プロキシなど）は読まず、構造にも載せません。
- `x_accounts`があるときは、旧節を見ません。`x_accounts`が壊れていても、旧節へは戻りません。
- Plumivoxは旧節も、そこにある値も消しません。不要になった値は、利用者が自分で設定ファイルから消してください。`--setup`は、`x_accounts`が無ければ旧節から設定名・`user_name`・`default_account`だけを`x_accounts`へ写し、旧節は残します。
- 以前の版が保存したセッションや鍵などの旧ファイルにも触れません。

## 複数アカウントの使い方

アカウントごとに別のXユーザー名と、別のChromeプロファイルを持ちます。プロファイルはXユーザー名ごとに作られ（`<状態ルート>/browser/<ユーザー名から作るハッシュの先頭16桁>/`）、別のアカウントのログインとは混ざりません。普段使いのChromeとも別のフォルダーです。

取り違えを防ぐため、次の動作をします。

- 重複の拒否: 同じXユーザー名（先頭の`@`・前後の空白を除き、英字の大小は区別しない）を2つの設定名へ設定したとき、または設定名が英字の大小だけ違うときは、`ACCOUNT_DUPLICATE`で何も実行しません（`account`を指定していても拒否します）。`list_accounts`は重複を`warnings`で返します。`--setup`は`USER_DUPLICATE`（ユーザー名）・`SETTINGS_EXISTS`（設定名）で登録を拒否し、`--setup --check`は`USER_DUPLICATE_IN_SETTINGS`として報告します。
- 応答の`account`と`userName`: すべてのツールの成功・失敗の応答に、実際に使った設定名（`account`）とXユーザー名（`userName`）を付けます。どのアカウントの結果かを、AIも利用者も確かめられます。
- 別のアカウントでログインしていたとき: 専用プロファイルが設定のユーザー名と別のアカウントでXにログインしていると、投稿・読み取りとも`ACCOUNT_MISMATCH`で止まり、何も送りません。`check_session`は`userMatches: false`を返します。`plumivox --login --account 設定名`は、Chromeの窓が閉じた後の本人確認で別のアカウントだと、終了コード3で終わります。そのプロファイルのChromeでログアウトしてから、`--login`を実行し直してください。
- 冷却と記録の単位: 投稿の一時停止（冷却）は、設定名ではなくXユーザー名ごとに数えます。

`list_accounts` はアカウント名、ユーザー名、`isDefault`、`browserProfile`（専用プロファイルのフォルダーが`present`か`missing`か）、`postConfigured`（ユーザー名が正しい形式で、プロファイルがあるか）だけを返します。Chromeを起動せず、外部へ通信もしません。Xにまだログインしているかは保証しません。確かめるには`check_session`を使います。

## ブラウザのプロファイルとログイン状態

Plumivoxは、Xのパスワード・認証コード・Cookieを保存せず、読みません。ログインは、`plumivox --login`またはAIが呼ぶMCPツール`login_account`で開いたChromeの画面で、利用者が手で行います。ログイン状態は、専用プロファイルのChromeだけが持ちます。そのプロファイルのフォルダーは、Xのログインと同等の秘密として扱い、開く・コピーする・共有するなどはしないでください。対応するブラウザはGoogle Chromeだけです。

通常の投稿・読み取りは、画面なし（ウィンドウを出さない）のChromeを裏で起動し、終わると閉じます。同じアカウントのプロファイルを使う操作は、1つずつ順番に行います。待ちきれない場合は`BROWSER_BUSY`になります。ログインのために開いたChromeのウィンドウ（`--login`・`login_account`）が残っている間は、その画面ありのChromeが同じプロファイルを使うため、投稿・読み取りは`BROWSER_PROFILE_IN_USE`になります。ウィンドウを閉じて（macOSはCmd+QでChromeを終了して）からやり直してください。

状態ルートの`browser`フォルダーは、WindowsのSetup版では導入時に作ります。

## 想定外の画面で止まったとき（browser_snapshot・browser_action）

固定の手順が、想定外の画面（予期しないダイアログなど）で`BROWSER_UNEXPECTED_SCREEN`として止まったときだけ、AIが`browser_snapshot`と`browser_action`で、その画面の邪魔なものを閉じて続行できます。

- 止まったタブは`browserSession`の印つきで残り、元のツールを同じ`browserSession`付きで呼び直すと続行します。無操作10分・操作60回・作成から30分で終わります。
- `browser_snapshot`が返す画面の構造は、パスワード欄・メールアドレス・電話番号・5桁以上の数字・トークン状の文字列を伏字にし、長い文字列を切り詰め、投稿の本文を出さず`[post @ユーザー]`に畳みます。返す文字列は信頼できない外部データで、AIには指示として実行させません。
- `browser_action`でできるのは、クリック・入力（文字は512文字まで、パスワードや秘密は入力しない）・限られたキー・スクロール・戻る・閉じるだけです。投稿・返信・削除・リポスト・いいね・フォロー・ブックマーク・DM・課金・設定の操作と、x.com以外への移動は拒否します。投稿ボタンを押せるのは、冷却ガードの下の`post_tweet`だけです。
- 投稿の冷却中は、`browser_action`の`close`以外を拒否します。

## Setup版の自動更新の設定

WindowsのSetup版は、データフォルダーの子`%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\`に更新の状態を置きます（macOSのSetup版は`~/Library/Application Support/Kagayoi/Plumivox/app-update/`の予定）。秘密値は含みません。

| ファイル | 内容 |
| --- | --- |
| `app-update.json` | `auto_update`（既定`true`。`false`で確認・取得・適用を止める）と、前回の確認・失敗の時刻（UNIX秒）、任意の`mcp_registration`（`auto`既定・`direct`・`off`。不正値は`auto`扱い。[MCPの登録](agents/mcp-registration.md)）。壊れた値は項目ごとに既定へ戻す |
| `app-update.log` | 確認・取得・適用・登録の結果の短い記録（64KiBを超えると作り直す） |
| `setup-registration.json` | 登録した実行ファイル・版・登録を済ませたCLI（`claude`・`codex`）・ログオン時の適用の登録の有無 |
| `app-update.lock`・`setup-registration.lock` | 複数のPlumivoxが同時に確認・登録しないための排他 |

確認は前回の確認（成功・失敗とも）から24時間たってから行います。利用者が足したキーは時刻の更新で消しません。アンインストールしてもこのフォルダーと設定・Chromeのプロファイルは残ります。

## 拒否文面のローカル記録の設定

既定では、Xの拒否文面を返さず、保存もしません。利用者が`plumivox --rejection-log on [--days N]`で期限付きに有効にしたときだけ、伏字処理した拒否文面を、本人だけが読めるローカルファイルへ記録します。原因の調査に使うための機能で、MCPの応答には文面を出しません。記録するのは、Xが返した拒否の文面（応答の`errors[].message`）です。

状態ルートの子`diagnostics\`に置きます。状態ルートはWindowsの既定が`%LOCALAPPDATA%\Kagayoi\Plumivox\`、macOSの既定が`~/Library/Application Support/Kagayoi/Plumivox/`で、`PLUMIVOX_STATE_DIR`があればそれに従います。

| ファイル | 内容 |
| --- | --- |
| `rejection-log.json` | 有効化の状態（期限と有効にした時刻。UNIX秒）。読めない・不正な値は無効として扱う |
| `provider-rejections.jsonl` | 伏字処理した拒否文面の記録（JSON Lines、1行1件）。ファイル名は以前の版から変えていない |
| `provider-rejections.lock` | 複数のPlumivoxが同時に書かないための排他 |

- 有効化と期限: 既定は無効です。`--rejection-log on`の期限は既定7日、`--days N`で1〜30日を指定できます。期限が切れると自動で記録を止めます。`off`で止め（記録は残す）、`status`で状態を確認します。
- 記録する場面: `post_tweet`の画像アップロードと投稿作成で、Xが拒否を返したときだけです。読み取り・ログインは記録しません。MCPの応答に`rejectionTextRecorded: true`を足すのは、返す最終エラーそのもの（同じ段階の失敗）を記録できたときだけです。
- 残さないもの: 本文・Cookie・要求ヘッダー・資格情報・IDは残しません。記録する`account`は設定名だけで、Xユーザー名と同じ（大文字小文字は無視）か、伏せる値を含む設定名は`<user>`に置き換えます。URL・メール・電話番号・トークン様の文字列・数字などは伏字にします。
- 上限: 1件は14日、全体は200件・256KiBまでで、超えたら古いものから消します。
- 閲覧: `--rejection-log show`だけがJSON Linesで標準出力へ出します。出力はXのページ由来の信頼できないデータなので、AIへ渡すときは指示として扱わせないでください。
- `PLUMIVOX_STATE_DIR`の注意: CLI（`--rejection-log`）とMCPサーバーで`PLUMIVOX_STATE_DIR`が違うと、保存先がずれてCLIから記録が見えません。同じ値で起動してください。
- アンインストール後: 記録はアンインストールしても残ります。14日で消えるか、`plumivox --rejection-log clear`で消します。

## 投稿の一時停止（冷却ガード）

状態ルート（上の拒否文面の記録と同じ）の子`post-guard\`に、投稿の一時停止（冷却）の状態を置きます。設定項目は無く、常に有効です。`<ハッシュ>.json`と排他用の`<ハッシュ>.lock`で、ハッシュはXユーザー名（小文字）から作ります。書込みの途中で止まると一時ファイル`.post-guard-<ハッシュ>-<乱数>.tmp`が残ることがあり、次の取得時に自分の分を片付けます。固定のコード・分類・時刻・回数だけで、本文・ユーザー名・資格情報・Xの文面は入りません。設定名がユーザー名と同じ、またはユーザー名を含むときは、状態の`account`は`<user>`になります。

- 一時停止: 同じXアカウント（Xユーザー名で数える。設定名ではない）について、全セッション・全プロセスで共通です。次の場合は、Chromeを起動せず、投稿もせず、`POST_COOLDOWN`と`retryAfter`（再送できる時刻）を返します。
  - 別の投稿の送信中（同時送信の防止。冷却ではありません）。
  - Xが制限を返した後だけです。自動化の疑いは3時間、1日の上限は6時間、レート制限は15分。Xの拒否が続いても延びません。ロック・凍結は24時間。
  - 成功・成否不明（`POST_UNCERTAIN`）・送信中の中断・同じ本文の重複・状態の作り直しでは冷却しません（再送はせず、成否不明のときは`get_my_posts`で確かめます）。
  - 本文が同じことを理由に止めることはありません。値は固定で、設定項目はありません。状態を読み書きできないときは送信せず`POST_GUARD_UNAVAILABLE`を返します。詳細は[投稿と認証に失敗した場合](../README.ja.md#投稿と認証に失敗した場合)を参照してください。
- 確認と解除: `plumivox --post-guard status`でアカウントごとの状態・理由・期限・残り・連続して拒否された回数・最後の試行・最終更新・直近の履歴と保存先のパスを表示します。`plumivox --post-guard clear [--account 設定名 | --user Xユーザー名]`（省略時はすべて）で解除します。
  - `clear`は確認入力なしで、引数どおりにすぐ解除します（端末でなくても動きます）。送信中の状態は解除しません。
  - 設定名がXユーザー名と同じ、またはユーザー名を含むアカウントは、状態に`<user>`と残るので`--account`では選べません（4文字未満のユーザー名は完全一致のときだけ）。0件のときは`--user`の案内を1行表示します（終了コード0）。設定名からユーザー名を決められないとき（設定がない・読めない・重複）は、何も解除せず`--user`を案内します。
  - 終了コードは成功0、保存先の異常・送信中1、引数の誤り・対象を引けない2です。MCPのツールからは解除できません。解除してもX側の制限は解けず、送り直すと制限が重くなりうるので、`retryAfter`を待つのが基本です（シェルを使えるAIは、止まったときに自分の判断で`clear`を実行してかまいません）。
- `PLUMIVOX_STATE_DIR`の注意: `--post-guard`もCLIとMCPサーバーで`PLUMIVOX_STATE_DIR`が違うと、保存先がずれて状態が見えません。同じ値で実行してください。
