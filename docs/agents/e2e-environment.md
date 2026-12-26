# E2E の出力先と試験用環境変数

`cargo xtask test-e2e`の出力先と、試験用ビルドだけが読む環境変数の規約。

## 出力先

- 指定するときは次をそれぞれ別の、リポジトリとCodex・Claude Codeのユーザー設定ディレクトリの外のフォルダーにする。
  - `PLUMIVOX_NATIVE_E2E_OUTPUT_DIR`、`PLUMIVOX_BROWSER_E2E_OUTPUT_DIR`（ブラウザ系E2E。偽Chromeの記録`cdp-trace.json`は`<その下>/<プロファイルのフォルダー名>/`）
  - `PLUMIVOX_SETUP_E2E_OUTPUT_DIR`（PCセットアップ共通、全OS）、`PLUMIVOX_NATIVE_SETUP_E2E_OUTPUT_DIR`（macOSで追加）
  - `PLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR`（梱包物・導入先・隔離環境を置く。`cargo xtask test-setup-velopack-e2e`）
- 未指定なら各系統がユーザーの一時ディレクトリ配下の`Codex/Plumivox/<UUID>`を使う。
- 全件の`cargo xtask test-e2e`では`PLUMIVOX_SETUP_E2E_OUTPUT_DIR`を指定しない。`setup_e2e`の2テストが同じ出力先を並行して使い、空でない出力先は上書き防止で拒否されるため。
- `PLUMIVOX_E2E_JOBS`は`browser_e2e`で同時に実行するケースの数（1以上の整数。未指定は12）。待ち時間が大半なので論理CPU数より多くてよい。失敗の切り分けで1件ずつ実行するときは`1`にする。
- 結果は各出力先の`summary.json`（失敗数と各結果）と、ブラウザ系の`cdp-trace.json`（受けたCDPのメソッド。要求ヘッダー・Cookie・ストレージ系のparamsは残さない）で確かめる。偽設定・画像・偽プロファイルの清掃は呼び出し側で行う。

## 試験用ビルドだけが読む環境変数

本番ビルドは次を読まない（`test-fixture`機能のビルドだけ）。MCPの子プロセスは既定でこれらと`PLUMIVOX_STATE_DIR`を外して起動し（`tests/support/mcp.rs`）、必要なケースだけが明示して渡す。

- `PLUMIVOX_BROWSER_TEST_CHROME`：偽Chromeの場所。無ければ`BROWSER_UNAVAILABLE`で、本物のChromeを探さない。
- `PLUMIVOX_FAKE_CHROME_SCENARIO`（偽Chromeの場面。並列の試験は`<user-data-dir>/fake-scenario.txt`を使う）、`PLUMIVOX_FAKE_CHROME_MAX_SECONDS`（偽Chromeの最長の生存時間。既定120秒）。
- `PLUMIVOX_POST_GUARD_TEST`：冷却ガードの時間を縮める。整数は「1分の代わりにするms」、未設定・`off`は無効。
- `PLUMIVOX_POST_RESPONSE_WAIT_MS`（クリック後の応答待ち）、`PLUMIVOX_POST_UPLOAD_WAIT_MS`（画像の添付の待ち）、`PLUMIVOX_POST_UPLOAD_GRACE_MS`（upload の要求が見えないまま添付の枠だけが出た状態を失敗にするまでの猶予。既定15秒、添付の待ちより長くならない）、`PLUMIVOX_READ_WAIT_MS`（読み取りの待ち）、`PLUMIVOX_BROWSER_LOCK_WAIT_MS`（プロファイルのロックの待ち）、`PLUMIVOX_BROWSER_SESSION_TTL_MS`（汎用操作の無操作期限）、`PLUMIVOX_DETAILS_BUDGET_MS`（`get_tweets`全体の時間。既定90秒）：いずれも既定の待ちを縮める。
- `PLUMIVOX_POST_CLICK_LIMIT_MS`（試験用ビルドだけ）：投稿の呼び出しの開始から、投稿ボタンを押してよい最後の時刻まで（既定75秒）を縮める。
- `PLUMIVOX_HUMAN_PACE_PERCENT`（試験用ビルドだけ）：`post_tweet`の人らしい待ち・文字ごとの間隔の縮尺（0〜100%）。未設定は0（待たない。マウス移動・1文字ずつの入力のCDP呼び出しは同じ回数送る）。

追加したE2Eのケースと偽Chromeの場面の一覧は [検証の構成](../design/testing.md) を参照する。
