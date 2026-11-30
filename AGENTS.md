# Plumivox の作業規約

常に適用する規則だけを置く。主題ごとの詳細は `docs/agents/` に分けてある。該当する作業の前に読む。

## 常に守る規則

- `v<版>`タグの push は公開操作なので、`vava`（版の更新・公開の依頼）でだけ行う。R2の実操作・Setupの公開・CI起動は依頼に含まれる場合だけ行う。
- 標準出力はMCP通信専用。Xの資格情報・パスワード・TOTP・Cookieを持たず、読まず・保存せず・応答や診断へ出さない（ログインは利用者が専用プロファイルのChromeで手で行う）。アカウントごとの専用プロファイルは秘密と同等で、読まず・写さず・返さない。設定ファイルの内容、Xの生エラーも応答や診断へ出さず、既定では保存しない。例外は次の2つだけで、規則を変えるときはreviewerの審査とE2Eが必須（`docs/agents/security.md`参照）。
  1. 利用者がCLIで期限付きに有効にしたときだけ記録する、伏字処理した本人限定のローカルの拒否文面。
  2. `browser_snapshot`が返す、伏字・切り詰めをした画面構造。
- 投稿作成・ログインを自動再試行しない。投稿ボタンのクリックは1回の呼び出しで1回。投稿IDが確認できない結果を成功にしない。本文の重複では止めず、止めるのは時刻に基づく冷却ガードだけで、MCPからは解除できない（利用者本人がCLIの`--post-guard`で確認・解除する。`docs/agents/security.md`参照）。複数アカウントの取り違え防止（`user_key`の比較・`ACCOUNT_DUPLICATE`・全応答の`account`と`userName`・投稿者の照合）を弱めない。
- 本物の Setup・`~/.claude`・`~/.codex`・Toolport の登録・HKCU Run・本物のChromeのプロファイルには触れない。検証は隔離した環境で、偽Chromeだけを使って行う（手元のHTMLだけを開く任意検証`real_chrome_page_script`は例外。x.comには触れない）。
- 開発・検証にもNode.jsやnpmパッケージを要求しない。`xtask/`と`tests/`が起動する子プロセスは、Windowsでコンソール窓を出さない（`CREATE_NO_WINDOW`）。
- 人が読む文言は9言語の辞書（`src/locales/`）を同時に更新する。AIが読む文言は英語のままにする。`README.md`を変えたら各言語版も直す。

## 必須コマンド

開発にはRust/Cargo 1.100.1（`rust-toolchain.toml`で固定）を使う。実装・依存関係・ビルド設定を変更した場合は次で検証し、再生成した実行ファイルも一緒に更新する。

```powershell
cargo test --locked --lib
cargo xtask build
cargo xtask check
cargo xtask test-e2e
cargo xtask test-setup-velopack-e2e
```

`cargo xtask test-e2e`はSetup（Velopack）のE2Eを含まないので、`test-setup-velopack-e2e`は別に流す。OS条件を理由に未実行の系統は明示し、全件成功へ数えない。

## 主題別の詳細

- 文書の置き場所・ソース構成・配布物・プラグイン登録を変えるときは [architecture.md](docs/agents/architecture.md) を読む。設計は [DESIGN.md](DESIGN.md) を参照する。
- 検証・E2E・出力先・OS別の確認は [testing.md](docs/agents/testing.md) を読む。
- E2Eの出力先・試験用環境変数を変えるときは [e2e-environment.md](docs/agents/e2e-environment.md) を読む。
- リリース・配布・R2・CIは [release-process.md](docs/agents/release-process.md) を読む。
- Setup（Velopack）の起動時処理・更新・登録・梱包を変えるときは [setup-velopack.md](docs/agents/setup-velopack.md) を読む（[設計](DESIGN.md#setupvelopack)）。
- 資格情報・保存先・Cookie・投稿の再試行・冷却ガード・アカウントの取り違え防止を変えるときは [security.md](docs/agents/security.md) を読む（[データフロー](DESIGN.md#データフロー)、[不変条件](DESIGN.md#不変条件と採用した設計判断)）。
- ブラウザ操作（CDP・Chromeの起動・プロファイル・ページ内スクリプト・汎用操作）を変えるときは [browser-constraints.md](docs/agents/browser-constraints.md) を読む（[設計](DESIGN.md#ブラウザ操作)）。
- アカウント選択を変えるときは [configuration.md](docs/agents/configuration.md) を読む。
- MCPサーバーの登録を変えるときは [mcp-registration.md](docs/agents/mcp-registration.md) を読む。
- フィード・検索を変えるときは [api-reference.md](docs/agents/api-reference.md) を読む。
- 複数アカウントの取り違え防止を変えるときは [account-mismatch-prevention.md](docs/agents/account-mismatch-prevention.md) を読む。
- 秘密・保存先・通信の境界を変えるときは [secret-and-storage-boundary.md](docs/agents/secret-and-storage-boundary.md) を読む。
- 冷却の規則・解除を変えるときは [post-cooldown-rules.md](docs/agents/post-cooldown-rules.md) を読む。
- 投稿結果の追加欄・`post_tweet`の説明を変えるときは [post-result-fields.md](docs/agents/post-result-fields.md) を読む。
- Chromeの起動・プロファイル・タブの寿命を変えるときは [chrome-profile-tabs.md](docs/agents/chrome-profile-tabs.md) を読む。
- ログインCLI・本人確認を変えるときは [login-and-identity.md](docs/agents/login-and-identity.md) を読む。
- 通信の観測・読み取りの手順を変えるときは [read-and-network.md](docs/agents/read-and-network.md) を読む。
- 汎用操作の禁止リスト・伏字・投稿の再開条件を変えるときは [interactive-action-limits.md](docs/agents/interactive-action-limits.md) を読む。
- 偽Chrome・テスト部品・検証項目を変えるときは [fake-chrome-scenarios.md](docs/agents/fake-chrome-scenarios.md) を読む。
- ローカライズ・READMEの多言語同期は [conventions.md](docs/agents/conventions.md) を読む（[設計](DESIGN.md#ローカライズ)）。
