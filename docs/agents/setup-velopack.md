# Setup（Velopack）の規約

Windows の Setup（Velopack）の起動時処理・自動更新・登録・梱包・公開・検証に関する規約。DESIGN.md の [Setup（Velopack）](../../DESIGN.md#setupvelopack) も参照する。

packIdは`PlumivoxApp`（`Plumivox`は既存の`%LOCALAPPDATA%\Plumivox`と衝突する）、packTitleは`Plumivox`、mainExeは`plumivox.exe`、Velopack CLIと crate はともに crates.io・NuGet の最新安定版（プレリリースを除く。現在は1.2.161、`velopack = "=1.2.161"`）。vpk は NuGet から最新安定版を解決して`dotnet tool install --global vpk --version <版>`で入れる。`cargo xtask`の`require_vpk`が「解決した最新安定版」と「Cargo.tomlの crate の版」の一致を照合して違えば止め、導入済みの vpk の版が違う・未導入なら同じ方法で入れ直す（グローバルツールは PC で1つなので、他の版の vpk は置き換わる）。フィードは`https://plumivox-updates.kagayoi.com/velopack/`の`releases.win.json`（将来`releases.osx.json`）。Plumivoxは**多プロセス型**（複数の stdio MCP と、利用者が開く専用プロファイルの Chrome）で、Velopack の適用は導入先の他プロセスを強制終了するため、日中に適用しない。

- `main()`は tokio のランタイムを作る前の同期処理で、全サブコマンドの最初に`VelopackApp`を自動適用**オフ**で動かす。install・updated・uninstall のフックは必ず終了コード0で終え、インストール・更新・アンインストールを止めない。フック内の CLI 呼び出しは1回3秒（`src/app_update/process.rs`の Job 付き時間制限）、フック以外（`--update-apply`・`--uninstall-setup --apply`・引数なしの起動・stdio の背景スレッド）は30秒。引数なしの MCP 起動は登録を背景で行って応答を先に始め、終了前に登録の完了を待つ。
- 登録は全OSで`setup-registration.json`（データフォルダー`%LOCALAPPDATA%\Kagayoi\Plumivox`の子`app-update\`）に記録する。フックで終わらなかった登録はログオン時の`--update-apply`・引数なしの起動・stdio 起動でやり直す。MCP の登録が消えると Plumivox が起動されないため、この再試行を外さない。
- Claude Code・Codex への MCP 登録、Run 値、旧プラグインの検知、Toolport 提供中の直接登録の省略は [mcp-registration.md](mcp-registration.md) に従う。
- 確認・取得は stdio MCP の背景スレッドだけが行い、適用しない（フック・`--setup`・`--login`では行わない）。標準出力へ何も書かず、診断は`app-update\app-update.log`へ。24時間の間引きと`app-update.lock`の排他で、複数の MCP が同時に起動しても取得は1回。管理外のビルド（開発・プラグインの`dist`）は何もしない。
- Velopack は取得を終えると nupkg 内の`Squirrel.exe`で導入先の`Update.exe`を置き換えるため、更新元を包み（`VerifiedSource`）、取得の直後・展開の前に下の署名者の検証を通す。失敗すれば取得物を消して失敗にする。検証できない差分（delta）はフィードから除く。
- 検証は名前と中身を Velopack が展開に使う`velopack::bundle`で読み（自前の zip の読み方と一覧が違えば拒否）、名前が次のどれかならパッケージごと拒否する。要素が空（重なった`/`。ディレクトリ項目の末尾は可）・`.`・`..`・末尾が`.`か空白・制御文字を含むもの、`\`・`:`・`~`（NTFS の 8.3 短縮名で別の項目を上書きできる）・ASCII 以外の文字を含むもの。`lib/<要素>/`が先頭の`lib/app/`以外に現れるもの（Velopack は固定されていない式の最初の一致を取り除いて書き出す）。末尾が`__symlink`のもの（macOS は正規の`X.__symlink`だけ可）。ルート以外の`.nuspec`（`.nuspec`はちょうど1つ）。Windows では`lib/app/Squirrel.exe`以外の`Squirrel.exe`で終わる名前と、題名から名付けた正規の stub（`lib/app/Plumivox_ExecutionStub.exe`と、テスト用梱包の`lib/app/Plumivox Velopack Test_ExecutionStub.exe`）以外の`_ExecutionStub.exe`で終わる名前。梱包側（`xtask/src/velopack.rs`の`package_pe_names`）も Windows の規則を同じにする。
- nuspec と`sq.version`の`mainExe`は`plumivox.exe`（macOS は`plumivox`）でなければ拒否する。macOS は展開の前に、絶対パスか展開先の外へ出るリンク（`..`は先頭だけ可）と、別のリンクの配下に置かれる項目も拒否する。テスト用の未署名の許可が省くのは署名の検証だけで、名前と manifest の検査は行う。
- `--update-apply`（ログオン時）は保留が無ければすぐ終わり、導入先から他のプロセス（MCPなど）が1つでも動いていれば`busy`で適用しない（強制終了しない）。取得の直後と適用前の2回、nupkg 内の全 PE の Authenticode 署名者 CN `Open Source Developer Yuichiro Shinozaki`（主実行ファイル`lib/app/plumivox.exe`と`Squirrel.exe`がちょうど1つずつ）を確かめ、適用を依頼する直前にもう一度他のプロセスが無いことを確かめて、再起動せずに適用する。導入先はジャンクションなどを解決した実体のパスでも照合し、Windowsでは短い名前（8.3形式）で起動したプロセスのパスも実体に直して照合する（どちらかの表記違いで見落とすと、動作中のプロセスが適用で強制終了されるため）。
- `update-feed-test`機能（本番ビルド・署名梱包には入れない）だけが`PLUMIVOX_UPDATE_FEED_DIR`と`PLUMIVOX_UPDATE_ALLOW_UNSIGNED=1`を有効にする。`cargo xtask velopack-pack --sign`はテスト用の packId・版と併用できず、この機能付きのビルドを拒否する。
- 設定・ブラウザのプロファイル・冷却・拒否記録の保存先の禁止先に、Velopack の導入先（`agent_dirs::velopack_install_roots()`）を含める。プラグインルートの判定は変えない。
- 安定版の velopack 1.2.161 は zip 8.6.0（GHSA-m665-v7pm-7grj・GHSA-hjqx-j4rw-g7xv・GHSA-q7v9-x93c-xqv3・GHSA-9hj8-73fh-9963・GHSA-8hxf-qr8p-62x4）を含む。velopack crate は`by_index`と独自の展開・deflate だけを使うため到達しないと判断した（vpk 側の`Update.exe`は未確認）。zip 9系を使う安定版が出たら上げる。

検証は隔離した環境とテスト用packIdで行い、本物の導入に触れない。手順は [testing.md](testing.md#setupvelopackの隔離検証) を参照する。

梱包・公開・CIの規約は [release-process.md](release-process.md#setupvelopackの梱包と公開) を参照する。公開・CI起動は明示の依頼があるときだけ行う。
