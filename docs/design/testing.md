# 検証の構成と設計判断

[DESIGN.md](../../DESIGN.md) の検証に関する詳細。失敗条件とE2Eの方針は [docs/verification.md](../verification.md)、コマンドは [AGENTS.md](../../AGENTS.md) を参照する。

## テスト部品

| テスト | 検証対象 |
| --- | --- |
| `tests/fake-chrome.rs`（`plumivox-fake-chrome`）/ `tests/support/fake_chrome.rs` | 偽Chrome。`--user-data-dir`に`DevToolsActivePort`を書き、loopbackで`/json/version`とCDPのWebSocketを提供し、Xの画面を最小限に模倣する。場面は`PLUMIVOX_FAKE_CHROME_SCENARIO`（または`<user-data-dir>/fake-scenario.txt`）で選び、受けたCDPのメソッドを`cdp-trace.json`に記録する（要求ヘッダー・Cookie類は残さない）。`test-fixture`ビルドに限定する |
| `tests/browser_e2e.rs` と`browser_post_cases.rs`・`browser_read_cases.rs`・`browser_interactive_cases.rs`・`browser_account_cases.rs` / `tests/support/` / `tests/native-fixture.rs` | 偽Chromeと別プロセスのMCPを使い、投稿・`check_session`・`list_accounts`・読み取り4ツール・`browser_snapshot`・`browser_action`・`--login`・冷却ガード・拒否記録・複数アカウントの取り違え防止を検証する |
| `tests/browser_host.rs` / `tests/browser_post_flow.rs` / `tests/browser_cdp_loopback.rs` | Chromeの起動・排他・閉じる判断、投稿手順（`x::post::publish`）の場面ごとの結果、CDPクライアント（loopbackの偽WebSocketサーバー）の単体の検証 |
| `tests/native_e2e.rs` / `tests/native_suite_cases.rs` | MCPの一覧・アカウント一覧と、旧設定の秘密値が読まれず応答・診断に出ないこと、試験基盤の出力先の検査 |
| `tests/setup_e2e.rs`（`setup_windows.rs`・`setup_macos.rs`） | Windows・macOSの設定ウィザード、保存先、`--check`の検証 |
| `tests/setup_velopack_e2e.rs` / `tests/cli-stub.rs` | Setup（Velopack）の隔離E2E（[Setup](setup-velopack.md)）。`cargo xtask test-e2e`には含まれず、`cargo xtask test-setup-velopack-e2e`で別に実行する |
| `src/`内の単体テスト | 純粋関数（要素選択・禁止判定・伏字・冷却の規則・cursor・加重文字数・設定の選択など）。`cargo test --locked --lib`はChromeを起動しない |

E2Eは偽Chromeだけを使い、本物のChrome・本物のプロファイル・x.comに触れない。唯一の例外は任意検証`cargo test --locked --lib real_chrome_page_script -- --ignored`で、本物のChromeで手元のHTMLだけを開いて`page_script.js`の動作を確かめる（x.comには触れず、必須の4コマンドにも含めない）。

## 偽Chromeの場面

投稿（`post-ok`・`post-226`・`post-344`・`post-429`・`post-5xx`・`post-noresponse`・`post-norequest`・`post-no-id`・`post-toast-only`・`post-hold`）、ログインと本人確認（`login-wall`・`account-mismatch`・`login-flow`・`login-closed`）、画像（`upload-fail`・`upload-429`・`upload-226`）、覆い（`boost-sheet`・`unexpected-dialog`・`dialog-once`・`sheet-after-upload`）、読み取り（`read-zero`・`read-promoted`・`read-429`・`read-silent`・`read-rate-screen`・`detail-missing`・`following-stale`）、Chrome自体（`no-debug-port`・`slow-release`・`closing`）などがあり、`handle_command`の分岐に足して増やす。試験用の環境変数（`test-fixture`だけが読む）は [e2e-environment.md](../agents/e2e-environment.md) を参照する。

## 冷却ガードと診断記録の検証

- **冷却ガード**（`tests/browser_post_cases.rs`の`guard_cases`）：複数のMCPプロセスで冷却を共有して期限で終わること、別プロセスの送信中は`post_in_progress`で止まること、送信中にプロセスを終了すると`interrupted`の冷却が残ること、拒否で冷却が始まり次の投稿が送られないこと、状態ファイルとCLIの`status`に秘密・Xの文面が出ないこと、X自身のHTTP 429が`xRejected`としてstrikeに数えられること、画像段階のXの拒否が冷却に数えられローカルの失敗は数えられないこと、設定名がユーザー名を含むだけでも状態とCLIの`status`に名前が出ず`<user>`になること、新しいschemaの状態は投稿を断り（`guard_state_reset`）ファイルを変えないこと。**冷却中は偽ChromeへのCDP要求が0件**であることも確かめる。
- **投稿の結果**：1回の呼び出しでクリックが1回、投稿IDが確認できない結果は成功にならないこと、クリックの後にタブを移動しないこと、応答・状態ファイル・標準エラーにCookie・要求ヘッダーが出ないことを偽Chromeの記録で確かめる。
- **汎用操作**：禁止リスト（押せない要素・キー・入力・場所）がすべて拒否されること、`browser_snapshot`に投稿本文・passwordの値・クエリ文字列が出ないこと、セッションの寿命（無操作・60操作）と`submitRef`の再開条件を確かめる。
- **複数アカウント**（`tests/browser_account_cases.rs`）：同じユーザー名・大文字小文字だけが違う設定名の拒否（`ACCOUNT_DUPLICATE`と`list_accounts`の`warnings`）、成功・失敗の応答の`account`・`userName`、設定が書き換わった後のセッションの拒否、アカウントを省略したときの接続先、拒否記録のアカウントごとの区別。
- **拒否記録**：記録が無効・期限切れのときは何も記録しないこと、有効なときの伏字（既知の値・本文・パターン）と`schema:2`・`xCodes`・上限、`accountKey`が無いこと。
- **試験用の切替**：冷却ガードの時間は試験用ビルド（`test-fixture`）だけの環境変数`PLUMIVOX_POST_GUARD_TEST`で縮める（未設定・`off`は無効、整数は「1分の代わりにするms」）。本番ビルドは環境変数を読まず常に有効。

## 設計判断

- **配布と検証**：ネイティブ実行ファイルを同梱し、利用者側のNode.js・Rust・`node_modules`を不要にする。Rustソース変更時は対象OSの配布物を再ビルドする。E2EとRustテストは実際のXへの副作用を避けつつ、MCP・CDPの手順・OS別の保存を偽Chromeで検証するが、実際のXの画面（9言語の表示名・`data-testid`・パス）での動作や、ログインの有効性・投稿の成功を証明するものではない。
- **偽Chromeを使う理由**：本物のXとChromeに触れずに、成功・拒否・不明・想定外の画面を再現でき、CDPの要求を記録して「クリックは1回」「冷却中は0件」を数えられる。
- **OSごとの未実行**：macOS（Unixの起動・ロック・`setup_macos`）はWindowsで未コンパイル・未実行の部分があり、実macOSで確かめるまで全件成功に数えない。
