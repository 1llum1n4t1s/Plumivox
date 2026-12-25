# 主要コンポーネント（詳細）

[DESIGN.md](../../DESIGN.md) の「主要コンポーネント」の一覧。

| コンポーネント | 責務 |
| --- | --- |
| `src/main.rs` / `src/lib.rs` | 同期の`main`で最初にVelopackの起動時処理を行ってからtokioのランタイムを作る。引数なし／`--stdio`で本体を起動し、`--setup`・`--login`・`--update-apply`・`--uninstall-setup`・`--rejection-log`・`--post-guard`・`--version`・`--help`を同じ実行ファイルへ接続する |
| `src/locale.rs` / `src/locales/<タグ>.json` | 人が読む文言の言語判定と9言語の辞書（[ローカライズ](conventions.md)）。整合テストも持つ |
| `src/app_update.rs` / `src/app_update/` / `src/connect.rs` / `src/toolport.rs` | Setup（Velopack）導入版のフック、背景の更新確認・取得、ログオン時の適用、Run値、Claude Code・Codexへの`plumivox`登録、Toolport提供中の判定、導入時の`browser`フォルダー作成。管理外のビルドでは何もしない |
| `src/server.rs` / `src/tool-definitions.json` | stdioのMCP JSON-RPC、10ツールの入力スキーマと検証、MCP注釈、アカウント選択、全応答への`account`・`userName`の付与、残したタブのセッション表、定型エラー応答 |
| `src/config.rs` | 呼出し時の設定再読込み、`x_accounts`（と旧`twitterapi_io`節のユーザー名・既定アカウントだけ）の読み取り、アカウント選択、`user_key`・重複検出（`ACCOUNT_DUPLICATE`）。秘密値は構造体に載せない |
| `src/storage.rs` | 状態ルートの解決・保存先の検証・本人限定の権限・一時ファイルからの置換・サイズ上限付きの読み込み。冷却・拒否記録・プロファイルが共有する |
| `src/browser/` | CDPクライアント、Chromeの起動・排他・タブの寿命、ページ内スクリプト（手書きJS）、要素選択と禁止判定、画面構造の伏字、通信の観測（[browser.md](browser.md)） |
| `src/x/urls.rs` / `account_check.rs` / `compose.rs` / `post.rs` / `outcome.rs` / `client_emoji.txt` | URLと禁止パスの正本、本人確認、本文・画像の検証（加重文字数・Unicode 17絵文字）、投稿手順、`CreateTweet`の結果判定 |
| `src/x/read.rs` / `timeline.rs` / `dom_timeline.rs` / `listing.rs` / `cursor.rs` | 読み取り4ツールの手順、GraphQL応答とDOMの投稿への正規化、一覧の並びから返す投稿と次のcursorの計算（[続きの読み方](../agents/api-reference.md#cursorと続きの読み方)）、cursor v3 |
| `src/x/interactive.rs` | AIの汎用操作と、止まったタブのセッション（[interactive-recovery.md](interactive-recovery.md)） |
| `src/login_cli.rs` | `plumivox --login`。CDPなしの普通のChromeで利用者のログインを待ち、閉じた後に1回だけ本人確認する。MCPの`login_account`は`LOGIN_URL`だけを共有し、窓を開いたら返す |
| `src/api_rejection.rs` / `src/rejection_log.rs` | Xの拒否の固定分類と拒否文面の伏字（[分類](rejection-classification.md)）、既定で無効の拒否文面のローカル記録。`--rejection-log`で期限付きに有効化し、閲覧はCLIだけ |
| `src/post_guard.rs` / `src/post_guard_cli.rs` | ユーザー名ごとの投稿の冷却ガード。ファイルロック、冷却の規則・時計のずれ・fail-closed（`POST_COOLDOWN`・`POST_GUARD_UNAVAILABLE`）。`--post-guard`（status・clear）で確認・解除する（AIも自分の判断で実行してよい）。MCPのツールは無い |
| `src/setup.rs` / `src/setup_windows.rs` / `src/setup_windows_acl.rs` / `src/windows_identity.rs` | Windows・macOSの設定ウィザードと`--check`、Windowsの保存先・ACL・排他制御。通常の投稿処理から独立する |
| `skills/setup-plumivox/SKILL.md` | 同梱資材を使う初期設定の案内。通常の投稿前条件を増やさない |
| `Cargo.toml` / `rust-toolchain.toml` / `.cargo/config.toml` / `xtask/` | 依存・toolchain固定、Windows x64とmacOS ARM64のビルド、ライセンス生成、検査・E2E。Node.jsを使わない |
| `dist/plumivox.exe` / `dist/plumivox` | 正式なネイティブ実行ファイル |
| `.github/workflows/distribution.yml` / `xtask/src/{ci,r2,velopack}.rs` | 配布CI（[配布と依存更新](release-process.md)）。利用者のMCP実行から独立する |
| `tests/` | 偽Chromeを使うE2E（[検証の構成](testing.md)） |
