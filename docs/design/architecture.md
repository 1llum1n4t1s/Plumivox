# 主要コンポーネント（詳細）

[DESIGN.md](../../DESIGN.md) の「主要コンポーネント」の一覧。

| コンポーネント | 責務 |
| --- | --- |
| `src/main.rs` / `src/lib.rs` | 同期の`main`で最初にVelopackの起動時処理を行ってからtokioのランタイムを作る。引数なし／`--stdio`で本体を起動し、`--setup`・`--login`・Setup版の`--update-apply`・`--uninstall-setup`・`--rejection-log`・`--post-guard`・`--version`・`--help`を同じネイティブ実行ファイルへ接続する |
| `src/locale.rs` / `src/locales/<タグ>.json` | 人が読む文言の言語判定と9言語の辞書（[ローカライズ](conventions.md)）。辞書の整合テストも持つ |
| `src/app_update.rs` / `src/app_update/` / `src/connect.rs` / `src/toolport.rs` | Setup（Velopack）導入版のフック、背景の更新確認・取得、ログオン時の適用（他プロセスの検出・署名者検証）、Run値、登録状態、Claude Code・Codexへの`plumivox`登録、Toolport提供中の判定、導入時の`browser`フォルダー作成。管理外のビルドでは何もしない |
| `src/server.rs` / `src/tool-definitions.json` | stdioのMCP JSON-RPC、9ツールの入力スキーマと検証、MCP注釈、アカウント選択、全応答への`account`・`userName`の付与、残したタブのセッション表、定型エラー応答 |
| `src/config.rs` | 呼出し時の設定再読込み、`x_accounts`（と旧`twitterapi_io`節のユーザー名・既定アカウントだけ）の読み取り、アカウント選択、ユーザー名の比較規則`user_key`・重複の検出（`ACCOUNT_DUPLICATE`）。秘密値は構造体に載せない |
| `src/storage.rs` | 状態ルートの解決・保存先の検証（リンク・ユーザー設定ディレクトリ・Velopack導入先の拒否）・本人限定の権限・一時ファイルからの置換・サイズ上限付きの読み込み。冷却・拒否記録・プロファイルが共有する |
| `src/browser/cdp.rs` / `page.rs` / `cancel.rs` | 同期WebSocketのCDPクライアント（`tungstenite`）、ページ操作（評価・クリック・入力・移動・ファイル指定・応答本文）、MCPの取消の橋渡し |
| `src/browser/chrome.rs` / `launcher.rs` / `host.rs` | Google Chromeの場所、起動・接続、プロファイルの排他、タブの寿命、`sessions.json`（[browser.md](browser.md)） |
| `src/browser/page_script.js` / `script.rs` / `select.rs` / `snapshot.rs` / `network.rs` | ページ内スクリプト（手書きJS）、要素選択と汎用操作の禁止判定、画面構造の伏字、`x.com`の`GraphQL`・`upload.x.com`応答の観測 |
| `src/x/urls.rs` / `account_check.rs` / `compose.rs` / `post.rs` / `outcome.rs` / `client_emoji.txt` | URLと禁止パスの正本、ログイン状態と本人確認、本文・画像の検証（加重文字数・Unicode 17絵文字）、投稿手順、`CreateTweet`の結果判定 |
| `src/x/read.rs` / `timeline.rs` / `dom_timeline.rs` / `cursor.rs` | 読み取り4ツールの手順、`GraphQL`応答とDOMの投稿への正規化、cursor v3 |
| `src/x/interactive.rs` | AIの汎用操作（`browser_snapshot`・`browser_action`）と、止まったタブのセッション（[interactive-recovery.md](interactive-recovery.md)） |
| `src/login_cli.rs` | `plumivox --login [--account 設定名]`。CDPなしの普通のChromeで利用者のログインと窓を閉じるのを待ち、閉じた後に1回だけ本人確認する |
| `src/api_rejection.rs` / `src/rejection_log.rs` | Xの拒否の固定分類（数字のコード表と`nextStep`）と、拒否文面の伏字（[分類](rejection-classification.md)）。既定で無効の拒否文面のローカル記録。`--rejection-log`（on/off/status/show/clear）の期限付き有効化、`diagnostics\provider-rejections.jsonl`・`rejection-log.json`の本人限定保存、排他・件数と容量の上限。閲覧はCLIだけ |
| `src/post_guard.rs` / `src/post_guard_cli.rs` | Xのユーザー名ごとの投稿の冷却ガード。`post-guard\<hash>.json`とファイルロック、冷却の規則・時計のずれ・fail-closed（`POST_COOLDOWN`・`POST_GUARD_UNAVAILABLE`）。CLI`--post-guard`（status・clear）は本人が端末で確認・解除する。MCPからは解除できない |
| `src/setup.rs` / `src/setup_windows.rs` / `src/setup_windows_acl.rs` / `src/windows_identity.rs` | Windows・macOSのネイティブ設定ウィザード（アカウント設定名・既定・Xユーザー名・プロファイルのフォルダー作成・`--login`）と`--check`、Windowsの保存先・ACL・排他制御。通常の投稿処理から独立する |
| `skills/setup-plumivox/SKILL.md` | 同梱資材を使う初期設定の案内。通常の投稿前条件を増やさない |
| `Cargo.toml` / `Cargo.lock` / `rust-toolchain.toml` / `.cargo/config.toml` / `xtask/` | 本体と開発ツールの依存・toolchain固定、Windows x64とmacOS ARM64のビルド、ライセンス生成、検査・E2E実行。Node.jsを使わない |
| `dist/plumivox.exe` / `dist/plumivox` | 正式なネイティブ実行ファイル |
| `.github/workflows/distribution.yml` / `xtask/src/ci.rs` / `xtask/src/r2.rs` / `xtask/src/velopack.rs` | 配布CI（[配布と依存更新](release-process.md)）。利用者のMCP実行から独立する |
| `tests/` 配下のE2E・`tests/fake-chrome.rs` | 偽Chromeを使うE2E。[検証の構成](testing.md)を参照 |
