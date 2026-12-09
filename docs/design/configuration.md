# 設定ストアとセットアップ

[DESIGN.md](../../DESIGN.md#初期設定とアカウント設定) の設定・`--setup`・`--login`・既定アカウントの詳細。保存先と設定項目は [設定仕様](../configuration.md)、操作は [セットアップ手順](../setup.md) を参照する。

## 設定ストア

設定ストアは環境変数（`PLUMIVOX_SECRETS_FILE`）、内部の明示パス、現在の利用者の既存 `~/dev/Secret/secrets.json`、利用者別の標準保存先（Windowsは`%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`など）の順にファイルを選ぶ。Windows・macOSのセットアップも同じ順序を使う。既存利用者の設定を維持しつつ、特定利用者の絶対パスに依存しないためである。MCPは起動時に選んだファイルを各呼出しで読み直し、消失・不正時に別ファイルへ切り替えない。

読む欄は最上位の`x_accounts`（`default_account`と、設定名ごとの`{user_name}`）だけで、`x_accounts`が無いときに限って旧`twitterapi_io`節の`user_name`と`default_account`を読む。それ以外の欄（旧版の秘密値・旧proxy欄を含む）は、値を作らずに読み飛ばし、メモリに載せない。ファイルの書き換え・削除もしない。Xのパスワード・TOTP・Cookieの欄は、そもそも無い。

## `--setup`

`--setup`は、アカウントの設定名（既定`main`）→既定アカウント→Xのユーザー名の順に質問し、設定の保存、専用プロファイルのフォルダー作成、`--login`の実行（`--no-login`で省略、または質問）、通信を伴わないローカル確認（`--check`）を担当する。Windows・macOSともRust本体で対話入力を処理する。設定の保存先・本人所有を確認してOS別の利用者限定アクセス権を適用し、適用後にも検証する。所有者は変更せず、所有者の再設定に必要な権限を要求しない。保存先ごとにWindowsのMutexまたはmacOSのファイルロックで排他し、同名のアカウント（`SETTINGS_EXISTS`）・同じユーザー名（`USER_DUPLICATE`。`user_key`で比べる）は上書きせず、他の設定項目を保持し、保存直前に元の内容との一致を確認する。`x_accounts`が無いときは、旧`twitterapi_io`節の設定名・ユーザー名・既定アカウントだけを新しい表へ写す（秘密は写さず、旧節も消さない）。macOSでは本人所有・リンクでない保存先を検証し、ディレクトリ700・ファイル600を適用する。秘密を入力する質問は無い。初期設定の完了やローカル確認は、Xへのログインの成功を意味しない。

`--check`は、アカウントの選択とユーザー名、設定の重複（`USER_DUPLICATE_IN_SETTINGS`・`ACCOUNT_DUPLICATE`）、既定アカウント（`DEFAULT_ACCOUNT_INVALID`）、プロファイルの有無（`BROWSER_PROFILE_MISSING`）、Chromeの有無（`BROWSER_UNAVAILABLE`）を確かめる。

## `--login`

`plumivox --login [--account 設定名]`は、専用プロファイルの普通のChrome（ポートもCDPも付けない）を画面ありで開き、利用者が手でXにログインして窓を閉じるまで待つ（時間制限なし。待つ間は接続しない）。窓が閉じたら、画面なしで1回だけホームのプロフィールリンクのhrefと設定のユーザー名を照合する。別のアカウントなら終了コード3で、待ち続けず、再実行を案内する。AIは、コマンドの代わりにMCPの`login_account`で同じ窓を開ける（窓が閉じるのは待たない。本人確認は`check_session`）。終了コードと待ち方は [browser.md](browser.md#ログインcli)、取り違え防止は [security.md](security.md#複数アカウントの取り違え防止) を参照する。

## 既定アカウント

`default_account`は設定名を指すメタデータであり、アカウント一覧には含めない。`list_accounts`の`isDefault`は優先設定も含めた有効な省略先を示し、既定が不正でも一覧取得は許可する。セットアップは初回登録を既定に保存し、有効な既定は保持する。既定だけの変更では既存のアカウントを維持し、通信を要求しない。アカウント選択の順（明示した名前→`PLUMIVOX_DEFAULT_ACCOUNT`→埋込みprofile→`default_account`→唯一の登録先）と、設定の重複の扱いは [データフロー](workflow.md) を参照する。操作と詳細な優先順位は [設定](../configuration.md) を参照する。
