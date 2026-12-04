# 検証とテストの規約

Plumivox の検証コマンド、E2E、出力先、OS 別の確認、文書のみの変更の検証に関する規約。

開発には`rust-toolchain.toml`で固定したRust/Cargo 1.100.1を使う。利用者のMCP実行にはNode.js・Rustを要求せず、開発・検証にもNode.jsやnpmパッケージを要求しない。`xtask/`と`tests/`が起動する子プロセスは、Windowsでコンソール窓を出さない（`CREATE_NO_WINDOW`）。WindowsのACL・ネイティブセットアップの検証にはWindows、macOSのUnix側の起動・ロック・ネイティブセットアップの検証には実macOSが必要で、Windowsでの成功を代用しない。E2Eは偽Chromeだけを使うので、検証にGoogle Chromeは要らない。

```powershell
cargo test --locked --lib
cargo xtask build
cargo xtask check
cargo xtask test-e2e
cargo xtask test-setup-velopack-e2e
```

- 実装・依存関係・ビルド設定を変更した場合は上記で検証し、Rustソースと再生成した対象OSの実行ファイルを一緒に更新する（プラグイン経路の`dist/`が残る間）。macOSの正式配布物はARM64 Rustターゲットを導入して`cargo xtask build`で作り、arm64単独であることを確認する。`cargo xtask check`はCargoの形式・型検査、配布資材の存在、JSON設定、`xtask`のテストを確認する（文書の検査は含まない）。
- 時間短縮のため、`cargo xtask build`の後は`cargo xtask test-e2e`（最も長い）の実行中に`cargo xtask check`と`cargo xtask test-setup-velopack-e2e`を並行して流す。Cargoはビルドフォルダーをロックして並行実行を直列にするので、並行するコマンドごとに`CARGO_TARGET_DIR`を別の、リポジトリ外の絶対パスにする。`cargo test --locked --lib`は`test-e2e`の中でも流れるため、全件検証で`test-e2e`を流すときは単独実行を省いてよい。
- **`cargo xtask test-e2e`はSetup（Velopack）のE2Eを含まない**。必須コマンドの最後の`cargo xtask test-setup-velopack-e2e`は、Windowsで別に実行する（配布CIの`velopack` jobも同じ）。`test-e2e`は`cargo test --lib`のほか、`native_e2e`・`browser_cdp_loopback`・`browser_e2e`・`browser_host`・`browser_post_flow`・`setup_e2e`を順に実行する。
- `cargo xtask test-e2e`は、偽Chrome（`plumivox-fake-chrome`）と別プロセスのMCPで、ブラウザ方式の投稿・読み取り・汎用操作・`--login`・冷却ガード・拒否記録・複数アカウントの取り違え防止と、PCセットアップの検証を行う。本物のChrome・本物のプロファイル・x.comには触れない。OS条件を理由に未実行の系統（Windows・macOS以外での`setup_e2e`など）は明示し、全件成功へ数えない。全件検証ではケース絞込み用`PLUMIVOX_E2E_CASE`を未設定にし、個別再実行の成功を全件成功として扱わない。失敗条件を先に確認し、挙動の検証は対応する既存E2Eへ追加する。
- `cargo test --locked --lib`はChromeを起動しない（純粋関数だけ）。唯一の任意検証は`cargo test --locked --lib real_chrome_page_script -- --ignored`で、本物のChromeで手元のHTMLだけを開いて`page_script.js`を確かめる。x.comに触れず、必須の5コマンドには含めない。
- E2Eの出力先は系統ごとに別の、リポジトリとユーザー設定の外のフォルダーにし、全件実行では`PLUMIVOX_SETUP_E2E_OUTPUT_DIR`を指定しない。出力先の一覧・結果ファイル・試験用の環境変数は [e2e-environment.md](e2e-environment.md) を参照する。
- 文書だけの変更では、リンク・コマンド・設定名・記載した挙動を対応する実装へ照合する。
- R2関連の実装変更では`cargo test --locked --package xtask`も実行し、実R2通信とローカル検証を区別する。配布CIの検証は [release-process.md](release-process.md) を参照する。
- 禁止リスト・伏字・セッション・冷却規則・取り違え防止を変えたときは、対応するE2E（禁止リストがすべて拒否されること、snapshotに本文・passwordの値・クエリが出ないこと、冷却中に偽ChromeへのCDP要求が0件であること、`ACCOUNT_DUPLICATE`・`account`・`userName`）を更新する。偽Chromeの成功は実際のXでの動作を証明しないので、そのように報告する。

## Setup（Velopack）の隔離検証

検証は本物の導入に触れずに行う: テスト用 packId`PlumivoxVelopackTest`（`PlumivoxApp`を使わない）、`--installto`は外部の作業フォルダー配下、子プロセスの`LOCALAPPDATA`・`APPDATA`・`USERPROFILE`・`HOME`・`CODEX_HOME`・`CLAUDE_CONFIG_DIR`・`TEMP`/`TMP`・`PLUMIVOX_SECRETS_FILE`をその配下へ、`PATH`はスタブ（`tests/cli-stub.rs`の`plumivox-cli-stub`）と System32 だけにする。`cargo xtask test-setup-velopack-e2e`がこれを行い、テスト用の Run 値・Uninstall の項目・導入先を本物のアンインストーラーで外して、本番の値と本物の`plumivox`登録の不変を確かめる。長く動く子プロセスは導入先の`plumivox.exe --stdio`を使う。Run キーの単体テストは非公開の app hive（`RegLoadAppKeyW`）で行い、本物の Run キーを使わない。本物の Setup・`~/.claude`・`~/.codex`・Toolport の登録・HKCU Run には触れない。
