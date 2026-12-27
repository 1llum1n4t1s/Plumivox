# 初めてのセットアップ

Windows PCまたはMacで、専用プロファイルのChromeを使ってXへ投稿・読み取りができるようにします。外部サービスの契約・APIキー・サーバーの用意は要りません。

```text
Plumivox → 専用プロファイルのChrome（このPC、画面なし）→ X
```

Plumivoxは、ログイン済みのChromeをChrome DevTools Protocolで操作します。Xのパスワード・認証コード・Cookieは、Plumivoxが聞きも保存も読みもしません。ログインは、利用者が自分でChromeの画面から行います。

## 用意するもの

| 場所 | 必要なもの |
| --- | --- |
| Windows PC | Windows x64、Google Chrome、Claude CodeまたはCodex |
| Mac | Apple Silicon Mac（macOS ARM64）、Google Chrome、Claude CodeまたはCodex |
| X | 投稿先アカウントのユーザー名と、そのアカウントでログインできること（パスワード・2FAは、Chromeの画面で入力する） |

対応するブラウザはGoogle Chromeだけです（Chromeが無いと`BROWSER_UNAVAILABLE`になります）。Plumivoxは、普段使いのChromeとは別のフォルダー（専用プロファイル）を使うため、普段のChromeのログインや拡張機能には触れません。

## 1. 導入して、アカウントを設定する

WindowsでSetup（[README](../README.ja.md#インストール)）を使って導入した場合は、プラグインの追加は不要です。以下の手順の`dist/plumivox.exe`の代わりに`%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`を使います（PowerShellでは`& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup`）。設定・Chromeのプロファイルの保存先はプラグイン版と同じです。Setupの導入先は更新で中身が入れ替わるため、そこを`--settings-path`に指定すると拒否します。

プラグイン版の取得元はGitHubの最新`main`です。次のWindows向けコマンド例はPowerShellで実行します。

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
$pluginRoot = (codex plugin add plumivox@plumivox-local --json | ConvertFrom-Json).installedPath
& (Join-Path $pluginRoot 'dist/plumivox.exe') --setup
```

Apple Silicon Macではターミナルで実行します。同梱のmacOS実行ファイルはARM64専用です。

```bash
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local --json
# 上の結果のinstalledPathをそのまま指定する
pluginRoot='/取得結果のinstalledPath'
"$pluginRoot/dist/plumivox" --setup
```

`--setup`は、端末で次の順に質問します。秘密値の入力はありません。

| 順 | 質問 | 入力する値 |
| --- | --- | --- |
| 1 | アカウント設定名 | 通常は`main`（Enterだけで決まる）。Xユーザー名とは別の設定名で、英数字・`_`・`-`の1～64文字。`--account blog`のように先に指定すると、質問しない |
| 2 | 既定のアカウント | すでに設定が1つ以上あり、既定が決まっていないときだけ。設定名を答える。最初の1件は自動で既定になる（`--default-account 名前`でも指定できる） |
| 3 | Xユーザー名 | `@`なしで、英数字と`_`の1～15文字。先頭の`@`は1つだけ外す |
| 4 | Chromeを開いてXにログインするか | `y`で、すぐ`--login`を始める。`--login`（質問せず始める）・`--no-login`（始めず案内だけ）で、質問を省ける |

保存後に、そのアカウント用のChromeプロファイルのフォルダーを作ります（中身は、最初のログインで作られます）。同じXユーザー名（`@`・英字の大小を除く）を別の設定名で登録しようとすると`USER_DUPLICATE`、同じ設定名を再登録しようとすると`SETTINGS_EXISTS`で止まり、既存の設定は上書きしません。

保存先はWindowsでは`%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`、macOSでは`~/Library/Application Support/Kagayoi/Plumivox/settings.json`です。ディレクトリ・ファイルは本人だけが読める権限にし、所有者とリンクを検証します。既存の`~/dev/Secret/secrets.json`がある場合はそちらを使い、既存の項目を上書きしません。優先順位は[設定](configuration.md)を参照してください。別の設定ファイルを使う場合は`--settings-path <絶対パス>`を指定します。

以前の版の`twitterapi_io`節が設定ファイルにある場合、`x_accounts`が無ければ、そこから設定名・ユーザー名・既定だけを写します。旧節の値は消しません（[旧設定の扱い](configuration.md#旧設定の扱い)）。

初回登録したアカウントは、MCPの`account`を省略したときの既定としても保存します。既存の有効な既定は保持します。登録時に`--default-account blog_posting`のように明示することもできます。既存利用者は次のコマンドで、既定だけを変更できます。ほかの設定は変更せず、質問もしません。`blog_posting`は登録済みの設定名へ置き換えてください。

```powershell
& (Join-Path $pluginRoot 'dist/plumivox.exe') --setup --set-default-account blog_posting
```

macOSでは`"$pluginRoot/dist/plumivox" --setup --set-default-account blog_posting`を使います。`PLUMIVOX_DEFAULT_ACCOUNT`を環境変数へ設定している場合は、その値が保存済みの既定より優先されます。

## 2. Xにログインする

`--setup`の最後で`y`と答えるか`--login`を付けた場合、続けて始まります。後から行うときは、次のコマンドを実行します。`--setup`で`--settings-path`に既定と違う場所を指定した場合は、`--login`を実行する前に環境変数`PLUMIVOX_SECRETS_FILE`へ同じパスを設定してください。MCPサーバー（Claude Code・Codexの登録）にも同じ環境変数が必要です（`--login`とMCPは設定の場所を引数で受け取りません）。複数のアカウントがあって既定が無いときは`--account 設定名`を付けます。

```powershell
& (Join-Path $pluginRoot 'dist/plumivox.exe') --login --account main
```

macOSでは`"$pluginRoot/dist/plumivox" --login --account main`を使います。

コマンドを使いたくないときは、AIに頼めます。AIが`check_session`で未ログインを知ると、MCPツール`login_account`で同じChromeの窓を開き、利用者に伝えます。利用者が窓でログインして閉じたことをAIへ伝えると、AIが`check_session`で確かめます。`login_account`は窓を開くだけで、Xのユーザー名・パスワード・2FAの入力は代行も保存もしません。窓が開いている間は、ほかの操作が`BROWSER_PROFILE_IN_USE`になります。

1. 普通のChrome（そのアカウント専用のプロファイル。ポートもCDPも付けない）が開き、Xのログイン画面を表示します。
2. 利用者が、Chromeの画面でユーザー名・パスワード・2FAを入力してログインし、終わったらChromeの窓を閉じます（macOSは窓を閉じてもChromeが終わらないので、Cmd+Qで終了します）。Plumivoxはこの間、ブラウザに一切接続せず、窓が閉じられるまで待ちます（時間制限なし。Ctrl+Cで待つのをやめられ、Chromeは閉じません）。
3. 窓が閉じたら、画面なしで1回だけ、ログイン中のアカウントが設定の`user_name`と同じかを確かめ、同じなら「ログインしました」と表示します。ログイン状態は、専用プロファイルに残ります。

そのプロファイルを別のChromeが使っているときは、そのChromeを閉じてから実行し直してください。

| 終了コード | 意味 |
| --- | --- |
| 0 | ログインできて、設定のユーザーと一致した |
| 1 | 失敗（Chromeが見つからない、未ログインのまま窓を閉じた、同じプロファイルを別のChromeが使用中、設定が読めないなど） |
| 2 | 引数の誤り |
| 3 | 別のアカウントでログインした（不一致）、または照合できなかった |

別のアカウントでログインしてしまったときは、`--login`は待ち続けず終了コード3で終わります。そのプロファイルのChromeでログアウトしてから、`--login`を実行し直してください。`--setup`から呼んだ場合は、不一致を`LOGIN_MISMATCH`として報告し、そのアカウントはログイン済みとして扱いません（プロファイルは消しません）。

ログインが切れたとき（Xの都合でセッションが失効したときなど）も、同じ`--login`をやり直します（AIの`login_account`でも構いません）。AI側には`SESSION_REQUIRED`として返り、AIが`login_account`で窓を開いて、本人にサインインしてもらうよう案内します。

## 3. 投稿せずに確認する

ローカル設定とプロファイルを確認します。Chromeは起動せず、ネットワークにも接続せず、投稿・ログインも行いません。

```powershell
& (Join-Path $pluginRoot 'dist/plumivox.exe') --setup --check
```

macOSでは`"$pluginRoot/dist/plumivox" --setup --check`を使います。確認する項目は次のとおりです。

- 設定ファイルが読めて、形式が正しい。
- アカウントを選べる（複数登録で既定が無いとき、既定が不正なときはエラー）。
- Xユーザー名が正しい形式で、同じユーザー名が複数のアカウントに重複していない（`USER_DUPLICATE_IN_SETTINGS`・`ACCOUNT_DUPLICATE`）。
- そのアカウントのプロファイルのフォルダーがある（無いと`BROWSER_PROFILE_MISSING`。`--login`か`login_account`で作る）。
- Google Chromeの場所が分かる（無いと`BROWSER_UNAVAILABLE`）。
- 設定ファイルの所有者と権限。

ログインが有効かどうかは、このコマンドでは分かりません。Claude CodeまたはCodexを再起動し、新しいチャットで「Plumivoxのmainのログイン状態を確認して」と依頼します。`list_accounts`で設定が見え（`browserProfile`が`present`）、`check_session`が`signedIn: true`・`userMatches: true`を返せば、準備完了です。`check_session`は画面なしのChromeでXのホームを開いて閉じるだけで、何も投稿せず、何も変更しません。投稿は、投稿先と文面を指定して依頼します。ログイン確認のために投稿する必要はありません。

## 困ったとき

| 状況 | 確認する場所 |
| --- | --- |
| `BROWSER_UNAVAILABLE` | Google Chromeを入れる。別のブラウザ（Edge・Braveなど）は使えない |
| `SESSION_REQUIRED` | AIに`login_account`で窓を開いてもらい（または`plumivox --login --account 設定名`）、Chromeの画面からログインし直す |
| `ACCOUNT_MISMATCH` | プロファイルが別のXアカウントでログインしている。Chromeの画面でログアウトして、設定のユーザーでログインし直す（`login_account`または`--login`）。または設定の`user_name`を直す |
| `BROWSER_PROFILE_IN_USE` | ログインで開いたChromeの画面（`--login`または`login_account`）が残っている。そのウィンドウを閉じて（macOSはCmd+QでChromeを終了して）やり直す |
| `BROWSER_BUSY` | 同じアカウントの別の操作が使用中。少し待ってやり直す |
| `BROWSER_UNEXPECTED_SCREEN` | Xの画面が想定と違う。AIが`browser_snapshot`・`browser_action`で邪魔なものを閉じて、続行できる（[想定外の画面で止まったとき](configuration.md#想定外の画面で止まったときbrowser_snapshotbrowser_action)） |
| `RATE_LIMITED` | Xのレート制限。自動では再試行しない。時間をおく |
| `POST_COOLDOWN` | 投稿の一時停止中。`retryAfter`まで待つ。`plumivox --post-guard status`で確認でき、`clear`で解除できる（AIも自分の判断で実行してよい。MCPのツールは無い）（[設定](configuration.md#投稿の一時停止冷却ガード)） |
| `ACCOUNT_DUPLICATE` | 同じXユーザー名を持つ設定が複数ある。設定ファイルで、1アカウント1ユーザー名にする |
