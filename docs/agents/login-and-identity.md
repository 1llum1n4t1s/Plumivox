# ログインCLIと本人確認

[browser.md](../design/browser.md) から分けた詳細（`src/login_cli.rs`・`src/x/account_check.rs`）。

## ログインCLI

`plumivox --login [--account 設定名]`は、専用プロファイルの普通のChromeを画面ありで開く。引数は`--user-data-dir`・`--no-first-run`・`--no-default-browser-check`とログインURL`https://x.com/i/flow/login`だけで、デバッグポートもCDPも付けない。

- **待ち方**：ログイン中、Plumivoxはブラウザに接続せず、利用者が窓を閉じるまで時間制限なしで待つ。Ctrl+Cで待つのをやめられ、Chromeは強制終了しない（Unixは別のプロセスグループで起動し、端末のCtrl+C・切断がChromeへ届かないようにする）。macOSは最後の窓を閉じてもChromeが終わらないので、案内は「Cmd+Qで終了する」にする（`cli.login.waiting_macos`・`cli.login.verifying_macos`）。
- **開始時**：そのプロファイルの画面なしのChromeが残っていれば正常に閉じてから開く。期限内の汎用操作セッション（`browserSession`）に残したタブも、この時点で閉じられる。同じプロファイルを別のChromeが使っているときは、閉じてから再実行するようエラーで案内する。
- **窓が閉じた後**：画面なし（CDP）で1回だけホームのユーザー名を設定と照合する。終了コードは0が一致、1が未ログイン・失敗、2が引数の誤り、3が別のアカウント（そのプロファイルのChromeでログアウトしてから再実行する）・照合不可。不一致のまま待ち続けて再確認する動作は無い。
- `--setup`の最後からも呼べる。製品はログインの入力（ユーザー名・パスワード・TOTP）を代行も保存もしない。

**CDPを付けない理由**：XはCDP付きのChromeでは、電話番号・パスワードの本人確認を通さなかった（実機で確認）。そのためログイン中は自動操作の印になるものを付けず、本人確認は窓が閉じた後の1回だけにする。

## 本人確認

`x/account_check.rs`が、どのツールでも最初にログイン状態と本人を確かめる。

- ログイン前の画面（`/login`・`/i/flow/login`・入口）なら`SESSION_REQUIRED`。左のタブの`a[data-testid=AppTabBar_Profile_Link]`のhrefが設定のユーザー名と（大文字小文字を無視して）違えば`ACCOUNT_MISMATCH`。どちらも何も送らない。
- 描画が遅れるので、判定できるまで最大20秒、0.5秒おきに見る。
- `nextStep`は英語の固定文で、(1) 利用者が実行するコマンド（設定名が分かれば`plumivox --login --account <設定名>`、分からなければ`plumivox --login`。設定名以外の値は載せない）、(2) 手でサインインして Chrome を閉じ、もう一度そのツールを呼ぶこと、(3) AIはサインインできないので黙って諦めず、必ずこのコマンドを利用者へ伝えること（サブエージェントなら親へ報告）、を含む。設定名は`stamp_account`が`account_check::name_login_account`で入れる。`check_session`の`nextStep`も同じ文。
- `check_session`は同じ確認を読み取り専用で行い、`{signedIn, userMatches}`を返す（未ログインはエラーではない）。

複数アカウントの取り違え防止の全体は [security.md](../design/security.md#複数アカウントの取り違え防止) を参照する。
