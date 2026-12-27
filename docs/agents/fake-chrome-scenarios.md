# 偽Chromeとテスト部品・検証項目

[testing.md](../design/testing.md) から分けた詳細。E2Eは偽Chromeだけを使い、本物のChrome・プロファイル・x.comに触れない。試験用の環境変数は [e2e-environment.md](e2e-environment.md) を参照する。

## テスト部品

| テスト | 検証対象 |
| --- | --- |
| `tests/fake-chrome.rs` / `tests/support/fake_chrome.rs` | 偽Chrome（`plumivox-fake-chrome`）。`DevToolsActivePort`を書き、loopbackでCDPを提供してXの画面を最小限に模倣する。場面は`PLUMIVOX_FAKE_CHROME_SCENARIO`（または`<user-data-dir>/fake-scenario.txt`）で選び、受けたCDPのメソッドを`cdp-trace.json`に記録する（ヘッダー・Cookie類は残さない）。`test-fixture`ビルド限定 |
| `tests/browser_e2e.rs`と`browser_{post,read,interactive,account}_cases.rs` / `tests/support/` / `native-fixture.rs` | 偽Chromeと別プロセスのMCPで、投稿・`check_session`・`list_accounts`・読み取り・汎用操作・`--login`・冷却ガード・拒否記録・取り違え防止を検証 |
| `tests/browser_host.rs` / `browser_post_flow.rs` / `browser_cdp_loopback.rs` | Chromeの起動・排他・閉じる判断、`x::post::publish`の場面別の結果、CDPクライアントの単体 |
| `tests/native_e2e.rs` / `native_suite_cases.rs` | MCP・アカウント一覧、旧設定の秘密値が出ないこと、試験基盤の出力先 |
| `tests/setup_e2e.rs` | 設定ウィザード、保存先、`--check` |
| `tests/setup_velopack_e2e.rs` / `cli-stub.rs` | Setup（Velopack）の隔離E2E（[Setup](setup-velopack.md)）。`cargo xtask test-e2e`に含まれず、`test-setup-velopack-e2e`で別に流す |
| `src/`内の単体テスト | 要素選択・禁止判定・伏字・冷却の規則・cursor・加重文字数・設定の選択など。`cargo test --locked --lib`はChromeを起動せず、外部通信と本物の利用者データを使わない |

任意検証`cargo test --locked --lib real_chrome_ -- --ignored`（`real_chrome_page_script`と、画像のプレビューで高くなった投稿欄の`real_chrome_post_button_scroll_keeps_composer`、`data-testid`の無い画面の`real_chrome_untagged_screen_is_recognised`）だけは、本物のChromeで手元のHTMLを開いて`page_script.js`を確かめる（x.comには触れず、必須の5コマンドにも含めない）。

## 偽Chromeの場面

場面は`handle_command`の分岐に足して増やす。一覧（投稿・ログイン・画像・投稿欄の消失・覆い・読み取り・Chrome自体）は [fake-chrome-scenarios.md](../design/fake-chrome-scenarios.md) を参照する。

## 検証項目

- **冷却ガード**（`browser_post_cases.rs`の`guard_cases`）：複数のMCPプロセスで冷却を共有して期限で終わる。別プロセスの送信中は`post_in_progress`で止まり、送信中の終了は履歴（`interrupted`）に残すだけで冷却は付けない（次の投稿は送れる）。成功・成否不明・重複・投稿前の停止にも冷却は付かない。Xの拒否（429・226・344・326）だけが冷却を始め、次の投稿が送られない。状態ファイルとCLIの`status`に秘密・Xの文面・設定名中のユーザー名が出ない（`<user>`）。X自身のHTTP 429と画像段階のXの拒否は`xRejected`のstrikeに数え、ローカルの失敗は数えない。新しいschemaの状態は投稿を断り（`guard_state_reset`）ファイルを変えない。**冷却中は偽ChromeへのCDP要求が0件**。
- **投稿の結果**：クリックは1回、投稿IDが確認できない結果は成功にならず、クリックの後にタブを移動しない。応答・状態ファイル・標準エラーにCookie・要求ヘッダーが出ない。
- **汎用操作**：禁止リストがすべて拒否される。`browser_snapshot`に投稿本文・passwordの値・クエリ文字列が出ない。セッションの寿命と`submitRef`の再開条件。
- **複数アカウント**（`browser_account_cases.rs`）：同じユーザー名の設定名の拒否（`ACCOUNT_DUPLICATE`と`list_accounts`の`warnings`）、応答の`account`・`userName`、設定が書き換わった後のセッションの拒否、アカウント省略時の接続先。
- **拒否記録**：無効・期限切れなら記録しない。有効なときの伏字、`schema:2`・`xCodes`・上限、`accountKey`が無いこと。
- **`login_account`**（`browser_post_cases.rs`の`login_account_cases`、`browser_host.rs`）：普通のChrome（`debugPort:false`・ログインURL・既定のフラグ3つ）を開いて窓が閉じるのを待たずに返し、その窓へCDPが0件。窓が開いている間の`check_session`・2回目の`login_account`は`BROWSER_PROFILE_IN_USE`で、追加の起動が無い。窓が閉じた後の`check_session`は`signedIn:true`。プロファイルが無い状態から作る（選んだ設定名だけ）。`handoff`は失敗で画面なしの起動が無く、`plain-exit`がすぐなら`BROWSER_UNAVAILABLE`。偽Chromeは`plain-exit`で寿命を区切る（取り残さない）。
- **人らしい入力**：偽Chromeは`Input.insertText`を1文字ずつ受けて投稿欄へ足し、`mouseMoved`を複数段で受ける。`browser_post_flow`が、1文字ごとの呼び出しをつなぐと本文と同じこと・投稿欄と投稿ボタンへ複数段で動くことを確かめる。絵文字などの分け方は`src/browser/human.rs`の単体試験。
- **試験用の切替**：冷却の時間は`test-fixture`ビルドだけの`PLUMIVOX_POST_GUARD_TEST`（整数は「1分の代わりにするms」）で縮める。本番ビルドは読まない。
