# 検証の構成と設計判断

[DESIGN.md](../../DESIGN.md) の検証に関する詳細。失敗条件とE2Eの方針は [docs/verification.md](../verification.md)、コマンドは [AGENTS.md](../../AGENTS.md) を参照する。

## テスト部品と偽Chromeの場面

E2Eは偽Chrome（`plumivox-fake-chrome`、`test-fixture`ビルドに限定）と別プロセスのMCPだけを使い、本物のChrome・プロファイル・x.comに触れない。偽Chromeは`DevToolsActivePort`とloopbackのCDPでXの画面を最小限に模倣し、場面を環境変数で選び、受けたCDPのメソッドを記録する（要求ヘッダー・Cookie類は残さない）。単体テスト（`cargo test --locked --lib`）はChromeを起動せず、外部通信と本物の利用者データを使わない。Setup（Velopack）のE2Eは`cargo xtask test-e2e`に含まれず、別に流す。テスト部品の一覧と場面名は [fake-chrome-scenarios.md](../agents/fake-chrome-scenarios.md#テスト部品) を参照する。試験用の環境変数は [e2e-environment.md](../agents/e2e-environment.md) にある。

唯一の例外は任意検証`cargo test --locked --lib real_chrome_ -- --ignored`（3件）で、本物のChromeで手元のHTMLだけを開いて`page_script.js`などを確かめる。必須の5コマンドには含めない。

## 冷却ガードと診断記録の検証

偽Chromeの記録を使い、次を確かめる。項目は [fake-chrome-scenarios.md](../agents/fake-chrome-scenarios.md#検証項目) にある。

- **冷却ガード**：プロセス間の共有、送信中・中断の扱い、拒否後に次の投稿が送られないこと、状態とCLIに秘密・Xの文面が出ないこと。**冷却中は偽ChromeへのCDP要求が0件**。
- **投稿の結果**：1回の呼び出しでクリックは1回、投稿IDが確認できない結果は成功にならない。
- **汎用操作**：禁止リストの拒否、`browser_snapshot`の伏字、セッションの寿命と`submitRef`の条件。
- **複数アカウント**：重複の拒否、応答の`account`・`userName`、設定が変わった後のセッションの拒否。
- **拒否記録**：無効・期限切れで記録しないこと、伏字と上限。
- **試験用の切替**：冷却ガードの時間は`test-fixture`ビルドだけの`PLUMIVOX_POST_GUARD_TEST`で縮める。本番ビルドは読まず常に有効。

## 設計判断

- **配布と検証**：ネイティブ実行ファイルを同梱し、利用者側のNode.js・Rust・`node_modules`を不要にする。Rustソース変更時は対象OSの配布物を再ビルドする。E2EとRustテストは、実際のXへの副作用を避けつつMCP・CDPの手順・OS別の保存を偽Chromeで検証するが、実際のXの画面（9言語の表示名・`data-testid`・パス）での動作や、ログインの有効性・投稿の成功は証明しない。
- **偽Chromeを使う理由**：本物のXとChromeに触れずに、成功・拒否・不明・想定外の画面を再現でき、CDPの要求を記録して「クリックは1回」「冷却中は0件」を数えられる。
- **OSごとの未実行**：macOS（Unixの起動・ロック・`setup_macos`）はWindowsで未コンパイル・未実行の部分があり、実macOSで確かめるまで全件成功に数えない。
