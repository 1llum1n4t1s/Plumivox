# ログイン（CLIとMCP）と本人確認

[browser.md](../design/browser.md) から分けた詳細（`src/login_cli.rs`・`src/x/account_check.rs`・MCPの`login_account`は`src/server.rs`と`BrowserHost::open_login_window_in_background`）。

## ログインCLI

`plumivox --login [--account 設定名]`は、専用プロファイルの普通のChromeを画面ありで開く。引数は`--user-data-dir`・`--no-first-run`・`--no-default-browser-check`とログインURL`https://x.com/i/flow/login`だけで、デバッグポートもCDPも付けない。

- **待ち方**：ログイン中、Plumivoxはブラウザに接続せず、利用者が窓を閉じるまで時間制限なしで待つ。窓を閉じた後の本人確認中のCtrl+Cは、Chromeが開いたままとは案内せず、確認できていないと伝える（`cli.login.cancelled_verifying`）。待ちの間はCtrl+Cで待つのをやめられ、Chromeは強制終了しない（Unixは別のプロセスグループで起動し、端末のCtrl+C・切断がChromeへ届かないようにする）。macOSは最後の窓を閉じてもChromeが終わらないので、案内は「Cmd+Qで終了する」にする（`cli.login.waiting_macos`・`cli.login.verifying_macos`）。
- **開始時**：そのプロファイルの画面なしのChromeが残っていれば正常に閉じてから開く。期限内の汎用操作セッション（`browserSession`）に残したタブも、この時点で閉じられる。同じプロファイルを別のChromeが使っているときは、閉じてから再実行するようエラーで案内する。
- **窓が閉じた後**：画面なし（CDP）で1回だけホームのユーザー名を設定と照合する。終了コードは0が一致、1が未ログイン・失敗、2が引数の誤り、3が別のアカウント（そのプロファイルのChromeでログアウトしてから再実行する）・照合不可。不一致のまま待ち続けて再確認する動作は無い。
- `--setup`の最後からも呼べる。製品はログインの入力（ユーザー名・パスワード・TOTP）を代行も保存もしない。

## MCPの`login_account`

利用者がコマンドを打たなくて済むよう、AIが窓を開くMCPツール`login_account`（入力は`account`だけ）を持つ。`plumivox --login`と同じ窓（同じ引数・同じURL・CDPなし）を`BrowserHost::open_login_window`で開くが、違いは次の点。

- **待たずに返す**：窓が閉じるまでの待ち（ロックの保持・子プロセスの回収・閉じた後のプロファイルの解放待ち）は背景スレッドが`CancelSignal::never()`で最後まで行い、呼び出しは窓を開いたら返す。返すのは、使用中の印が付いて1.5秒たっても窓が残っているとき（印が付かないまま15秒たったときも返す。ロックは背景スレッドが印が付くまで持ち続ける）。先に終わったら失敗にする（既存の窓へ引き渡された＝`BROWSER_PROFILE_IN_USE`、すぐ閉じた＝`BROWSER_UNAVAILABLE`）。取消は待ちをやめるだけで、Chromeは止めない。
- **本人確認をしない**：利用者が窓を閉じたと言ってから、AIが`check_session`で確かめる。窓が開いている間のほかのツール・2回目の`login_account`は`BROWSER_PROFILE_IN_USE`になるだけ（追加の起動も接続もしない）。AIが待ちの間に繰り返し呼ぶと自動再試行と同じになるので、`nextStep`は「利用者が終わったと言うまで`check_session`も`login_account`も呼ばない」と書く。
- **標準出力へ書かない**：`login_cli`の`run_account`・`println!`・`tr`は使わない。使うのは`LOGIN_URL`と`BrowserHost`だけで、応答の文言は英語の固定文（`account_check::login_window_opened_next_step`）。応答は`{windowOpened:true, nextStep}`に`account`・`userName`が付く。
- **しないこと**：Xの資格情報の入力代行・保存、窓の自動再オープン、冷却ガード（投稿の冷却）の解除・確認。プロファイルが無ければ作る（`--login`と同じ）。macOSは最後の窓を閉じてもChromeが終わらないので、`nextStep`は「Cmd+Qで終了する」と書く。
- Chromeの起動は`login_account`の呼び出し1回につき1回で、自動で繰り返さない。MCPのプロセスが終わっても窓は止めない（Unixは別のプロセスグループで起動する。Windowsは未検証: 起動元がジョブオブジェクトで子プロセスをまとめて止める場合は窓も閉じうる。`CREATE_BREAKAWAY_FROM_JOB`は、禁止するジョブで起動が失敗するので付けていない）。ロックはプロセスとともに外れ、窓が開いている間の他の操作は`BROWSER_PROFILE_IN_USE`になる。

**CDPを付けない理由**：XはCDP付きのChromeでは、電話番号・パスワードの本人確認を通さなかった（実機で確認）。そのためログイン中は自動操作の印になるものを付けず、本人確認は窓が閉じた後の1回だけにする。

## 本人確認

`x/account_check.rs`が、どのツールでも最初にログイン状態と本人を確かめる。

- ログイン前の画面（`/login`・`/i/flow/login`・入口）なら`SESSION_REQUIRED`。左のタブの`a[data-testid=AppTabBar_Profile_Link]`のhrefが設定のユーザー名と（大文字小文字を無視して）違えば`ACCOUNT_MISMATCH`。どちらも何も送らない。人間チェックの画面（`/account/access`）なら、待たずに`HUMAN_CHECK_REQUIRED`（`login_account`で窓を開き、本人が解く案内つき）。`data-testid`の無い画面では、`page_script.js`が主メニューから本人のリンクを1つに決められたときだけ同じtestidを付けて返し、照合の規則は変えない（決め方は [browser.md](../design/browser.md#data-testidの無い画面)）。決められなければ判定保留のまま`BROWSER_UNEXPECTED_SCREEN`で止まる。
- 描画が遅れるので、判定できるまで最大20秒、0.5秒おきに見る。
- `nextStep`は英語の固定文で、(1) 呼ぶMCPツール`login_account`（設定名が分かれば`account`の引数つき。設定名以外の値は載せない）、(2) 利用者が窓で手でサインインして窓を閉じる（macOSはCmd+Q）こと、(3) 資格情報を入力・要求せず、利用者が終わったと言うまで`check_session`・`login_account`を呼ばず、その後にもう一度そのツールを呼ぶこと、(4) AIはサインインできないので黙って諦めず、呼べないとき（サブエージェントなど）は親へ報告すること、を含む。設定名は`stamp_account`が`account_check::name_login_account`で入れる。`check_session`の`nextStep`も同じ文。`BROWSER_PROFILE_IN_USE`にも（`nextStep`が無いときだけ）「窓を閉じてもらい、終わったと言うまで待ち、`login_account`を呼び直さず`check_session`で確かめ、投稿・読み取り中だったなら通ってからそのツールを呼び直す」の固定文（どのツールの失敗にも付くので、再試行の指示は呼んだツールによらない書き方にする）を付ける。CLIのコマンド名（`plumivox --login`）は`nextStep`に書かない。
- `check_session`は同じ確認を読み取り専用で行い、`{signedIn, userMatches}`を返す（未ログインはエラーではない）。

複数アカウントの取り違え防止の全体は [security.md](../design/security.md#複数アカウントの取り違え防止) を参照する。
