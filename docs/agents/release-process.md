# リリースと配布の規約

Plumivox のリリース・Windows 配布（Setup）・R2 への成果物保存に関する規約。

- Windowsの配布はSetup（Velopack）を既定にする（本人が2026-11-15に決定）。ユーザー単位・管理者不要・署名付きの`PlumivoxApp-win-Setup.exe`で導入し、更新は公開R2（`https://plumivox-updates.kagayoi.com/velopack/`）から取得して既定でログオン時に適用する。設計と境界は [Setup（Velopack）](setup-velopack.md) を参照する。GitHubの最新`main`を参照する既存プラグイン経路（`mcp.json`と同梱`dist/`）は、R2配信を確かめてから縮小するまで併存させ、今回の変更で削除しない。macOSは`osx`チャネルを配信するまでプラグイン経路を使う。
- Windows x64・macOS arm64本体のCI成果物（`windows-x64`・`macos-arm64`）は`distribution.yml`から非公開R2（`plumivox-artifacts`）へ保存する。CIのjobは`guard`・`unix`（`macos-latest`だけ）・`windows`・`velopack`。`distribution.yml`は`main`のコミットに付けた軽量タグ`v<版>`の push（同じタグでの手動再実行を含む）で起動し、Setupの配信は同じワークフローの`velopack` jobが`windows` jobの成功後に公開R2（`plumivox-updates`）の`velopack/`へ書く。`main`の手動起動はmacOSの非公開成果物だけを作る。`v<版>`タグの push は公開操作なので、`vava`（版の更新・公開の依頼）でだけ行う。CIの手順はRustで実行し、PowerShellスクリプトを使わない。プラグインの起動時ダウンロードへは切り替えない。設定・取得・保持は [distribution.md](../distribution.md) を参照する。R2の実操作・Setupの公開・CI起動は依頼に含まれる場合だけ行う。
- 配布CIは実Windowsと実macOSで各OSのE2E（偽Chrome）を実行する。検証後にfixture機能なしで正式配布物を再ビルドする。Keychain・SSH・Linuxの工程は無い。
- 実R2通信・配布CI起動はローカル検証とは別に報告する。
- macOSのプラグイン利用者は`main`の`dist/plumivox`をそのまま実行し、Windowsでの`cargo xtask build`も配布CIもこのファイルを更新しない。版を公開するときは、版のコミットからApple Silicon Macでビルドし直したものを`main`に反映して、完了とする（怠ると利用者が旧版のまま残る）。ビルドできない場合は未反映として報告する。

## Setup（Velopack）の梱包と公開

梱包は`cargo xtask velopack-pack`（`vpk pack`。`--sign`は Sigilune の署名テンプレートで署名し、Setup と nupkg 内の全 PE の署名者・発行者・タイムスタンプを検証する）、公開は`cargo xtask velopack-publish`（`PLUMIVOX_UPDATES_R2_*`。版付きの成果物は新規作成のみ（既存なら内容を照合し、違えば失敗）、固定名は置き換え、`releases.<channel>.json`は最後）。配信の全工程に成功した後に、公開バケットの旧版を最新と直前の1版だけ残して削除する（`xtask/src/velopack/prune.rs`。直近24時間のオブジェクト・ロールバック配信・一覧が指すファイル・固定名は消さず、失敗は警告で配信は成功のまま。詳細は [distribution.md](../distribution.md#旧版の清掃)）。CI は`.github/workflows/distribution.yml`の`velopack` job（`v<版>`タグの push で起動し、`windows` job の成功後に動く。版タグ上だけ、Environment `r2-velopack`）で、署名用 Secrets を渡す step では cargo を動かさず、先の step でビルドした xtask を直接実行する。Sigilune は同じ TOTP 時間枠の並行ログインを Certum が拒否するため、`windows`と`velopack`の署名は`needs`で直列にする（`workflow_run`は既定ブランチの ref で動き、版タグ限定の Environment に拒否されるので使わない）。公開済みの版を同じタグで再実行すると版付きの照合で失敗し、固定名と一覧は変わらない。公開済みより古い版（旧版のタグでの再実行・古い run の Re-run）は、清掃で旧版の nupkg が消えていると照合で止まらないため、`velopack-publish`が最初の PUT より前に公開済み一覧の最大版と比べて拒否する（初回配信の404は通し、一覧の解釈の失敗は警告つきで通す。取得の失敗は最初の PUT の前に中止し、`--allow-older`指定時だけ警告つきで進む）。意図したロールバックだけ、手動起動の入力`allow_older`（`--allow-older`）で許す。公開・CI 起動（`v<版>`タグの push）は明示の依頼があるときだけ行う。
