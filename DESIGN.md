# Plumivox の設計

詳細は [docs/design/](docs/design/) に分割している。操作は [README.md](README.md)、設定は [docs/configuration.md](docs/configuration.md)、作業規約は [AGENTS.md](AGENTS.md) を参照する。

## 目的と境界

Plumivoxは、利用者のPCにある専用プロファイルのGoogle Chromeを、Rustから Chrome DevTools Protocol（CDP）で操作して、Xへの投稿と、投稿・検索・フォロー中タイムラインの読み取りを提供するローカルMCPサーバーである。Rust製のネイティブ実行ファイルをstdioで起動し（Windowsは Setup で導入した実行ファイル、macOSと従来の利用者はCodexプラグインの同梱実行ファイル）、Xの資格情報・TOTP・Cookieは持たない。ログインは利用者が専用プロファイルのChromeで手で行う。サードパーティのAPI（twitterapi.io）とVPSの管理プロキシは、Plumivoxは使わなくなった。詳細は [overview.md](docs/design/overview.md)。

## 主要コンポーネント

`server.rs`（MCP・ツール検証・全応答のアカウント表示）、`config.rs`（設定の再読込み・アカウント選択・重複検出）、`storage.rs`（状態ルートと本人限定の保存の作法）、`browser/`（CDP・Chromeの起動と寿命・プロファイルの排他・ページ内スクリプト・要素選択・通信の観測）、`x/`（URL・本人確認・投稿・結果判定・読み取り・cursor・AIの汎用操作）、`login_cli.rs`（`--login`）、`api_rejection.rs`（Xの拒否の分類と伏字）、`rejection_log.rs`（拒否文面の任意記録）、`post_guard*.rs`（投稿の冷却）、`setup*.rs`（初期設定）、`app_update*`・`connect.rs`（Setup）、`xtask/`（ビルド・検査）。一覧は [architecture.md](docs/design/architecture.md)、検証は [testing.md](docs/design/testing.md)（偽Chromeの場面は [fake-chrome-scenarios.md](docs/design/fake-chrome-scenarios.md)、Setupの隔離検証は [velopack-isolated-test.md](docs/design/velopack-isolated-test.md)）、配布CIと依存更新は [release-process.md](docs/design/release-process.md)。

## 初期設定とアカウント設定

設定ファイルは環境変数、明示パス、既存の`secrets.json`、標準保存先の順に選び、起動後は別ファイルへ切り替えない。アカウントは`x_accounts`（アカウントの設定名ごとのXユーザー名と既定アカウント）に持ち、`x_accounts`が無いときだけ旧`twitterapi_io`節のユーザー名と既定アカウントを読む（旧節の秘密値は読まず、消さない）。`--setup`は設定名・既定・Xユーザー名を保存し、専用プロファイルのフォルダーを作り、`--login`で利用者のログインへ進む。既存値を上書きせず、同じユーザー名・設定名の重複を拒否する。詳細は [configuration.md](docs/design/configuration.md)。

## ブラウザ操作

投稿・読み取りは、アカウントごとの専用プロファイルのChromeを、操作ごとに自分のタブで、ロックの下で行う。Chromeは自動化フラグなしで起動し、画面なしを既定にして、終われば閉じる。通常は固定の手順だけを使い、固定手順が想定外の画面で止まった後に限り、AIが`browser_snapshot`・`browser_action`で障害をどかして元のツールを呼び直せる。詳細は [browser.md](docs/design/browser.md)・[interactive-recovery.md](docs/design/interactive-recovery.md)。

## Setup（Velopack）

Windowsの既定配布。多プロセス型のため日中は適用せず、更新確認は背景、適用はログオン時の`--update-apply`だけが行い、他プロセスがあれば見送る。適用前に署名者を検証する。導入時には、Setup自身のプロセスでブラウザのプロファイルの親フォルダーを作る。詳細は [setup-velopack.md](docs/design/setup-velopack.md)。

## ローカライズ

人が読む文言は9言語の辞書から引く。AIが読む文言（ツール説明・MCPエラー）は英語のまま辞書を通さない。詳細は [conventions.md](docs/design/conventions.md)。

## データフロー

要求をスキーマで検証し、アカウントを明示名・環境変数・既定の順で通信前に解決する（設定に重複があれば拒否する）。読み取りは冷却ガードを通さず、本人確認の後にXの画面を開いて応答を観測する。投稿は文字数・画像を検証し、Xのユーザー名ごとの冷却ガードを通ってから、Chromeで投稿ボタンのクリックを1回だけ行う（冷却中はChromeも起動せず`POST_COOLDOWN`で断る）。成否は`CreateTweet`の応答で判定する。選んだアカウントの設定名とユーザー名は、全応答に付ける。詳細は [workflow.md](docs/design/workflow.md)。画像の添付・アップロード完了の判定と再試行しない扱いは [image-upload.md](docs/design/image-upload.md)。

## 不変条件と採用した設計判断

資格情報・Cookieを持たないこと、投稿を自動再送せず冷却ガードの下で1回だけ押すこと、`--login`でCDPを付けないこと、複数アカウントの取り違え防止、偽ChromeだけのE2Eなどの不変条件とその理由は [invariants.md](docs/design/invariants.md) にまとめた。関連する詳細は [security.md](docs/design/security.md)・[rejection-log.md](docs/design/rejection-log.md)・[post-cooldown-guard.md](docs/design/post-cooldown-guard.md)・[post-error-fields.md](docs/design/post-error-fields.md)・[rejection-classification.md](docs/design/rejection-classification.md)・[api-reference.md](docs/design/api-reference.md)。
