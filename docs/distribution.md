# 配布成果物の保存と取得

開発用の配布CIはWindows x64とmacOS ARM64（Apple Silicon）の実行ファイルをCloudflare R2へ保存します。OSごとのビルド・検証結果を配布準備へ渡すための保管先です。WindowsのSetup版は別の公開バケットから配信し（[Setup（Velopack）の配信](#setupvelopackの配信)）、プラグイン版はGitHubの最新`main`に同梱した`dist`から起動します。R2の資格情報、Rust、Node.js、Wrangler、起動時ダウンロードは要求しません。

配布物は`plumivox`の実行ファイル（Windowsは`plumivox.exe`）とライセンス文書だけです。VPS用のインストーラー（`plumivox-vps-setup-*`・`setup/vps/`）は無くなりました。Plumivoxは、VPS・プロキシ・TwitterAPI.io・APIキーを使わなくなり、PCのChromeだけで動くためです。以前の版が保存したR2上の成果物や、利用者のPCにある旧設定・旧ファイルには触れません。今の`cargo xtask artifact-download`は`vps-linux-*`を受け付けないので、非公開R2に残る旧VPS成果物を取り出すときは、VPS撤去前のコミットのxtaskを使います。

## 管理者の設定

専用の非公開バケット`plumivox-artifacts`を使用し、そのバケットに限定したObject Read & Write権限のアクセスキーを発行します。公開URLは不要です。GitHubリポジトリのSettings → Secrets and variables → Actionsへ次を設定します。

| 種別 | 名前 | 値 |
| --- | --- | --- |
| Variable | `PLUMIVOX_R2_ACCOUNT_ID` | CloudflareアカウントID（32桁） |
| Variable | `PLUMIVOX_R2_BUCKET` | バケット名 |
| Secret | `PLUMIVOX_R2_ACCESS_KEY_ID` | R2アクセスキーID |
| Secret | `PLUMIVOX_R2_SECRET_ACCESS_KEY` | R2シークレットアクセスキー |
| Environment `release`のSecret | `SIGILUNE_EMAIL`・`SIGILUNE_TOTP_URI` | Windows署名用のCertumアカウントとTOTP登録URI（承認者なし・版タグ`v[0-9]*.[0-9]*.[0-9]*`限定のEnvironmentに置く） |

キーをリポジトリ、コマンド引数、ログへ書かないでください。CIでは資格情報の実値をアップロードstepにだけ渡します。ビルド開始前はVariablesの形式とSecretsが設定済みかという真偽だけを確認し、実際の認証・権限はアップロード時に検証します。取得専用の端末には、同じバケットに限定したObject Read権限の別キーを推奨します。

## CIで保存する

GitHub Actionsの「Distribution」（`distribution.yml`）は、`main`のコミットに付けた軽量タグ`v<版>`のpush（同じタグでの手動再実行を含む。`gh workflow run distribution.yml --ref v<版>`）で起動します。元リポジトリ`1llum1n4t1s/Plumivox`だけが対象で、PRやforkからR2へ書き込みません。`v<版>`タグのpushは公開操作なので、`vava`（版の更新・公開の依頼）でだけ行います。ワークフローは7つのjobで構成します。
- `guard`：版タグの実行だけで動き、Environmentも署名用Secretsも持ちません。タグであること・厳密な`v<x.y.z>`の形・軽量タグでSHAが一致すること・既定ブランチ（`main`）の祖先であること・Cargo.tomlの版との一致を確かめ、`windows`と`velopack`の前提になります。
- `verify-macos`・`verify-windows`・`verify-setup`：検証だけを行うjobです。Environmentも署名用・R2のSecretsも持ちません。
- `unix`：macOS（GitHub提供のApple Siliconランナー）のビルドと保存。Environmentを付けず、署名用Secretsは届きません。
- `windows`：Windows x64のビルド・署名・保存。Environment `release`（版タグ`v[0-9]*.[0-9]*.[0-9]*`限定、承認待ちなし）で実行し、署名用Secretsはこのjobの署名stepだけへ渡します。
- `velopack`：`windows`と検証の成功後に、Environment `r2-velopack`（版タグ限定）でWindowsのSetupを梱包・署名して公開R2へ配信します（[Setup（Velopack）の配信](#setupvelopackの配信)）。

`main`の手動起動で動くのは`unix`のmacOSだけで、非公開R2へ成果物を保存します（`guard`・`windows`・`velopack`は版タグ以外では動きません）。CIは固定Git URLから対象のcommit SHAを取得・照合し、各runnerでRust/Cargo 1.101.0を使って次を実行します。Node製Actionは使いません（Windowsの署名に使うSigiluneのactionはPowerShellのcomposite actionです）。

1. 依存の固定取得、`cargo xtask check`、`cargo xtask test-e2e`（Windowsは`cargo xtask test-setup-velopack-e2e`も）。`verify-macos`・`verify-windows`・`verify-setup`のjobが、2のビルドと並行して1つずつ別のrunnerで実行する。
2. fixture機能なしで準備用成果物を再ビルド。Windowsは続くstepでSigiluneが署名し、`cargo xtask ci-windows-verify-signature`が本人の署名・発行者・タイムスタンプを確認してから保存する（[コード署名](#windows配布物のコード署名)）。macOSはaarch64-apple-darwinを明示してビルドし、ARM64単独を確認。
3. `cargo xtask artifact-upload`で成果物をR2へ保存。

ビルドしたjobは、署名（Windows）と保存（macOS）の直前に`cargo xtask ci-wait-jobs`で同じ実行の検証jobの成功を待ちます。1つでも成功以外で終わると、そのjobは失敗して署名・保存・配信へ進みません。

CIのE2Eは偽Chromeを使い、本物のChromeにもx.comにも触れません（[検証方針](verification.md)）。

保存先は`plumivox/ci/{commit}/{run}/{attempt}/{target}/`です。各targetの実行ファイルと`THIRD-PARTY-LICENSES.txt`の2件を保存し、identity・サイズ・SHA256を含む`manifest.json`を最後に保存します。

| target | 実行ファイル | 同梱先 |
| --- | --- | --- |
| `windows-x64` | `plumivox.exe` | `dist` |
| `macos-arm64` | `plumivox` | `dist` |

ライセンスの入力・同梱先は全targetで`dist`です。ファイル名と入力先は固定し、manifestに任意の相対パスを許可しません。条件付きPUTで既存オブジェクトへの再書込みを拒否します。途中で失敗した場合は同じidentityへ追記して直さず、GitHubの再実行で増えるattemptを使います。

## 検証して取得する

開発端末にはRust/Cargo 1.101.0とcurl（AWS SigV4対応）が必要です。上の4変数をプロセスの環境変数へ設定します。値は秘密ストアから取り込み、シェル履歴に直接書かないでください。

成功したジョブのSummaryに表示されるコマンドの`<new-directory>`を新しい出力先に置き換えます。次はPowerShellの例です。`<commit>`は40桁の小文字SHA、`<run>`と`<attempt>`はその実行の正整数です。

```powershell
cargo xtask artifact-download --commit <commit> --run <run> --attempt <attempt> --target windows-x64 --output D:\Artifacts\Plumivox\<run>-<attempt>-windows
cargo xtask artifact-download --commit <commit> --run <run> --attempt <attempt> --target macos-arm64 --output D:\Artifacts\Plumivox\<run>-<attempt>-macos
```

取得先は未存在のディレクトリにし、その親フォルダーは先に用意します。取得時はmanifestのidentity・ファイル名・サイズ・SHA256を検証します。SHA256は保存内容との一致確認で、独立したコード署名ではありません。失敗時は出力を配布に使わず、原因を確認してください。macOS上の取得では実行権限も設定します。

保存先には本人が管理する信頼できる階層を使います。Windowsは出力先とファイルを本人限定の権限で作り、ディレクトリハンドルを保持します。Unixは親の所有者・書込み権限・リンクを検査し、出力先を700で作成して、開いた同じファイルハンドルで実行権限を設定します。Unixの拡張ACLと、同一ユーザーによる悪意ある並行変更までは検査・防止しません。

`main`の手動起動で取得できるのは`macos-arm64`だけです。`windows-x64`は`v<版>`タグのpushで起動したCIだけが保存するため、`main`の配布準備ではWindowsの実行ファイルを手元で署名して作ります（`cargo xtask build`）。

取得成功だけではプラグインへ反映されません。配布準備では対象commitと各OS・CPUのCI結果を確認し、取得した実行ファイルとライセンスを`dist`へ反映してレビューします。同じcommitのライセンス内容が全targetで一致することも確認します。コミット・pushは別の明示依頼に従い、利用者はGitHub mainの更新後に通常のプラグイン更新を行います。バージョン更新やリリース告知はこのCIに含めません。

## Windows配布物のコード署名

署名は[Sigilune](https://github.com/1llum1n4t1s/Sigilune)で行います。SigiluneはCertum SimplySignのクラウド鍵をsigntoolの`/dlib`として使うCLIで、SimplySign Desktopと手入力のワンタイムコードは不要です。本人のCertum証明書でAuthenticode署名とSHA256タイムスタンプを付け、Sigiluneの検証（有効性・署名者・タイムスタンプ）に加えて、xtaskが信頼チェーン・本人の共通名・Certumの発行者・タイムスタンプを独立に確認します。Sigiluneがない場合や認証・署名・検証の失敗はエラーとし、未署名へ自動で切り替えません。

**配布CI**：「Distribution」の`windows` jobは（署名を`unix` jobから別jobに分け、macOS・Linuxのrunnerへ署名用Secretsを届けません）、ビルド後に署名stepだけへEnvironment `release`のSecrets `SIGILUNE_EMAIL`・`SIGILUNE_TOTP_URI`を渡してSigiluneで`dist/plumivox.exe`へ署名し、Secretsを渡さないstepの`cargo xtask ci-windows-verify-signature`で確認してからR2へ保存します。SigiluneはCertumが同じTOTP時間枠の並行ログインを拒否するため、Setupの署名を行う`velopack` jobは、`windows` jobの成功を待ち、時間枠（30秒）より長く間を置いてから署名します。R2のmanifestは署名後の内容を示します。Cargoのビルド（依存crateのbuild script）には署名用Secretsを渡しません。署名の失敗を自動で再実行しません。

**開発端末**：`cargo xtask build`はreleaseビルド後にSigiluneでCargoの出力物へ署名・検証し、成功した場合だけ`dist/plumivox.exe`へ反映します。失敗時は既存の`dist/plumivox.exe`を保持します。事前にSigiluneを導入し、`sigilune setup --email <Certumアカウント>`で資格情報マネージャーへ登録します。実行ファイルは環境変数`SIGILUNE_EXE`→PATH→`%USERPROFILE%\.local\Sigilune\bin\sigilune.exe`の順に探します。Windows SDK（signtool）とPowerShell 7.4以降も必要です。利用者側には追加の依存関係を要求しません。

`cargo xtask build-unsigned`はWindows署名を明示的に省くコマンドで、依存検証CIなどの検証用です。macOSは従来どおりARM64実行物へadhoc署名します。R2から取得したWindows成果物は署名済みです。配布前に`sigilune verify --signer "Open Source Developer Yuichiro Shinozaki" <実行ファイルの絶対パス>`でも確認できます。

失敗した場合は配布へ進みません。Defenderは定義を更新し、`MpCmdRun.exe -Scan -ScanType 3 -File <実行ファイルの絶対パス> -DisableRemediation`で検査します。この個別検査は除外設定を無視し、検出ファイルの自動削除・隔離を行いません。署名は発行元と改変有無の確認に役立ちますが、将来の誤検出を防ぐ保証ではありません。検出が残る場合は保護設定を弱めず、本人の外部送信許可を得てMicrosoftの[ファイル提出窓口](https://www.microsoft.com/en-us/wdsi/filesubmission)へ再判定を依頼します。

## 保持と検証範囲

非公開バケット`plumivox-artifacts`の成果物について、CIはlatestを更新せず、古い成果物を自動削除しません（公開バケット`plumivox-updates`の旧版は[旧版の清掃](#旧版の清掃)で自動的に削除します）。管理者が必要なcommit・run・attemptを確認して保持し、不要と判断したprefixだけを手動で削除します。失敗したattemptの不完全なprefixも対象を照合してから清掃します。バケットのライフサイクルルールを追加する場合は、必要な配布候補を消さない保持期間を別途決めてください。

ローカルでは`cargo test --locked --package xtask`で入力・manifest・サイズ・ハッシュと、偽HTTPサーバーを使うcurl転送の条件を確認できます。実R2への認証・保存・取得とGitHub Actionsの全工程は実行結果で確認する必要があります。この構成の追加だけでは実クラウド・CIの実行確認は完了していません。

過去の`macos-universal` identityは既存成果物のダウンロードにのみ対応します。新規アップロードは`macos-arm64`を使用し、旧identityへのアップロードは拒否します。

## Setup（Velopack）の配信

WindowsのSetupは、上記の非公開成果物とは別の公開バケット`plumivox-updates`の`velopack/`から配信します（`https://plumivox-updates.kagayoi.com/velopack/`）。アプリはこの`releases.win.json`と`*-full.nupkg`を読んで自動更新します。macOS用の`releases.osx.json`はまだ配信しません。

### 管理者が用意するもの

| 項目 | 値 |
| --- | --- |
| R2バケット | `plumivox-updates`（公開。カスタムドメイン`plumivox-updates.kagayoi.com`を割り当てる） |
| アクセスキー | `plumivox-updates`だけに限定したObject Read & Write権限。成果物用`plumivox-artifacts`のキーと分ける |
| GitHub Environment | `r2-velopack`。Deployment branches and tagsは版タグ`v[0-9]*.[0-9]*.[0-9]*`だけ（Selected branches and tags、type: tag）。承認者なし |
| `r2-velopack`のVariables | `PLUMIVOX_UPDATES_R2_ACCOUNT_ID`（32桁）、`PLUMIVOX_UPDATES_R2_BUCKET`（`plumivox-updates`） |
| `r2-velopack`のSecrets | `PLUMIVOX_UPDATES_R2_ACCESS_KEY_ID`、`PLUMIVOX_UPDATES_R2_SECRET_ACCESS_KEY`、`SIGILUNE_EMAIL`、`SIGILUNE_TOTP_URI` |

署名はWindows配布物と同じSigilune（本人のCertum証明書`Open Source Developer Yuichiro Shinozaki`）です。アプリは取得の直後と適用前の2回、nupkg内の全PEの署名者をこのCNで照合するため、未署名・別の署名者の一式を配信すると、利用者の更新は取得の時点で拒否されます。

### CIで梱包・公開する

`v<版>`タグ（Cargo.tomlの版と一致する、`main`の祖先の軽量タグ）のpushで、「Distribution」の`velopack` jobが起動します。ビルドは`windows`と並行して進め、署名と配信は`windows`・`verify-windows`・`verify-setup`の成功を`cargo xtask ci-wait-jobs`で待ってから行うため、どれかが失敗すると配信されません（`workflow_run`は既定ブランチのrefで動き、版タグ限定のEnvironmentに拒否されるため使いません）。公開済みの版を同じ`v<版>`で再実行すると、再梱包で内容が変わるため版付きの成果物の照合で失敗し、固定名と`releases.win.json`は変わりません。公開済みより**古い**版のタグでの再実行（古いrunのRe-runを含む）は、旧版の成果物が[旧版の清掃](#旧版の清掃)で消えていると版付きの照合で止まらないため、`velopack-publish`が最初のPUTより前に公開済みの`releases.win.json`の最大版と比べて拒否し、何も置きません。意図したロールバックだけ、版タグからの手動起動（`gh workflow run distribution.yml --ref v<版> -f allow_older=true`）で許可します（`velopack-publish --allow-older`）。公開済みの一覧が無い（初回配信、404）ときは通し、一覧を解釈できないときは新版での修復を妨げないよう警告つきで通します。一覧の取得が通信エラーなどで失敗したときは、古い版でないことを確かめられないため最初のPUTより前に中止します（`--allow-older`指定時は警告つきで進みます）。ジョブは次を順に行います。

1. 固定Git URLから対象commitを取得・照合し、Rust 1.101.0とVelopack CLI（NuGetの最新安定版を解決して`dotnet tool install --global vpk --version <版>`で導入する。Cargo.tomlのvelopack crateの版と違えば`cargo xtask`が止まる。ローカルでも`cargo xtask`が同じ方法で入れ直す）を用意する。
2. `cargo xtask ci-velopack-tag`でタグ（`GITHUB_REF_TYPE=tag`）名`v<版>`とCargo.tomlの版の一致を確かめる。`cargo xtask check`は`verify-windows`、`cargo xtask test-setup-velopack-e2e`（未署名のテスト用packIdで隔離E2E）は`verify-setup`が並行して実行する。
3. 既定の機能だけで`plumivox.exe`をreleaseビルドし、`cargo xtask licenses`も済ませる。その後、`windows`・`verify-windows`・`verify-setup`の成功を待ち、31秒置く。
4. 署名用Secretsを渡すstepでは**cargoを動かさず**、先にビルドしたxtaskを直接実行して`velopack-pack --sign --binary <plumivox.exe>`を行う（Sigiluneの署名テンプレートで全PEとSetupに署名し、Setupとnupkg内の全PEの署名者・Certumの発行者・タイムスタンプを検証する）。
5. Sigiluneからサインアウトし、R2のSecretsだけを渡すstepで`velopack-publish`を実行する。版付きの成果物（nupkg・版付きSetup）は`If-None-Match: *`の新規作成のみで、既存なら内容を照合して違えば失敗する。固定名（`PlumivoxApp-win-Setup.exe`・`assets.win.json`・`RELEASES`）は置き換え、`releases.win.json`を最後に置く。置いた全オブジェクトを読み直してSHA256を照合する。PUT・読み直しは、接続・転送の失敗とHTTP 5xxだけを短い間隔を空けて合計3回まで試す（4xxは試し直さない）。
6. 配信の全工程に成功した後にだけ、旧版を清掃する（[旧版の清掃](#旧版の清掃)）。

### 旧版の清掃

`plumivox-updates`の保存量を無料枠に収めるため、`velopack-publish`は配信後に、版付きの成果物（`velopack/PlumivoxApp-<x.y.z>-full.nupkg`・`velopack/PlumivoxApp-<x.y.z>-win-Setup.exe`）のうち**最新と直前の1版**だけを残して古い版を削除します。更新確認が読む`releases.win.json`・`RELEASES`・`assets.win.json`と固定名の`PlumivoxApp-win-Setup.exe`、既知の形式でないキーは消しません。

- 清掃は補助です。失敗（一覧・`releases.win.json`の取得、形式不正、一覧の切り詰め、参照先がバケットに無い、削除の失敗、List・Delete権限の不足）は何も消さないか途中で止め、警告を出すだけで配信は成功のままにします。資格情報は配信と同じ`PLUMIVOX_UPDATES_R2_*`で、増やしません。
- 削除の前に、公開済みの`releases.win.json`が今回の版を指し、その参照先が全てバケットにあることと、今回の版がバケットの最新の版であることを確かめます。古い版の再配信（ロールバック）のときは何も消しません。
- 版は数値で比べます（`1.0.10`は`1.0.9`より新しい）。
- 直近24時間以内に書かれたオブジェクトと、書込み時刻を読めないオブジェクトは消しません（別の版の配信と並行しても、一覧に未配置の新しい成果物を消さないため）。
- 選別は副作用のない関数（`xtask/src/velopack/prune.rs`の`plan_prune`）で行い、単体テストで保持・削除・数値比較・直近保護・ロールバック時の中止を確かめます。実R2へのDELETEを使うテストはありません。実R2でのList・Deleteの認証は、次の配信のログ（`旧版の清掃:`の行）で確かめます。

手動で清掃したい場合も、この方針（最新と直前の1版、一覧が指すファイルと固定名は残す）に従います。

### 手元で確認する

```powershell
cargo xtask velopack-pack --work $env:TEMP\plumivox-pack            # 未署名の本番packId（配信には使えない）
cargo xtask velopack-pack --work $env:TEMP\plumivox-pack --sign     # Sigilune で署名・検証
cargo xtask velopack-publish --packages $env:TEMP\plumivox-pack\packages --dry-run
cargo xtask test-setup-velopack-e2e
```

`--work`は空の既存フォルダー（リポジトリの外、リンクを含まない）にします。`--sign`は`--pack-id`・`--version`（隔離検証用）と併用できず、`update-feed-test`機能付きのビルドを`--binary`に渡すと拒否します。`velopack-publish`は`--dry-run`以外では`PLUMIVOX_UPDATES_R2_*`の4つの環境変数を要求し、バケット名が`plumivox-updates`でなければ書き込みません。実際の公開は明示の依頼があるときだけ行います。

`cargo xtask test-setup-velopack-e2e`はテスト用packId`PlumivoxVelopackTest`の9.0.0・9.0.1を未署名で梱包し、本物の`Setup.exe --silent --installto`で`PLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR`（未指定時は一時フォルダーの`Codex/Plumivox/velopack-*`）の配下へ導入して、登録・更新の取得と適用・busy・未署名の拒否・アンインストールを確かめます。隔離の方法と項目は[検証方針](verification.md#setupvelopackの隔離e2e)を参照してください。ローカルの合格は、署名済みパッケージ・R2からの実取得・実際のClaude Code／Codex CLIでの動作を確かめたことになりません。
