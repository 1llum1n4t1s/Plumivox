# インストール

## Windows: Setupで導入する（推奨）

1. [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)をダウンロードして実行します。利用者単位の導入で、管理者権限は不要です。Setupは本人のコード署名（`Open Source Developer Yuichiro Shinozaki`）付きです。
2. `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`に導入され、PATH上に`claude`・`codex`のCLIがあれば、Claude Code（利用者単位）とCodexへMCPサーバー`plumivox`（引数`--stdio`）を自動で登録します。CLIが見つからなかった場合は、後でCLIを入れてから次のログオンかスタートメニューのPlumivoxを起動すると登録します。
3. 導入直後の画面の案内に従い、ターミナルで`"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`を実行して[初期設定](initial-setup.md)（ChromeでのXへのログインを含む）を行います。Claude Code・Codexは新しいセッションから使えます。

## プラグインで導入する（macOS・従来の方法）

macOS（Apple Silicon）はSetupの配信を始めるまでこの方法を使います。Windowsでも引き続き使えます。

GitHubリポジトリの`main`の最新コミットからインストールします。利用者の開発用クローンは参照せず、タグ・コミットSHAには固定しません。

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local`はマーケットプレイスの識別子です。Windows x64用の`dist/plumivox.exe`とApple Silicon Mac用の`dist/plumivox`（ARM64）を同梱しているため、利用者による依存インストールやMCP設定の手動追加は不要です。開発用CIは検証した成果物をCloudflare R2へ保存します。[成果物の保存・取得手順](../../distribution.md)は開発者向けで、プラグイン利用者にR2の設定は不要です。

更新するときは`main`の最新を取得し、Codexを再起動して読み込みます。一覧の`installed`の版を確認し、導入済みのプラグインに`add`をやり直さないでください。

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

GitHubからの登録・更新の方法は[Codexのプラグインの文書](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli)を参照してください。

## 更新とアンインストール（Windows Setup）

更新は自動です。MCPの起動中に新しい版をR2（`https://plumivox-updates.kagayoi.com/velopack/`）から取得し、パソコンへのログオン時に、Plumivoxが動いていないときだけ適用します。動いていれば次のログオンへ回し、強制終了しません。適用前に署名者を確かめます。自動更新を止めるには`%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json`を`{"auto_update": false}`にします。動作の記録は同じフォルダーの`app-update.log`にあります。

アンインストールは「設定」→「アプリ」の一覧からPlumivoxを選びます。自分を指すClaude Code・Codexの`plumivox`登録とログオン時の更新の登録だけを外します。設定とプロファイルのデータフォルダー（`%LOCALAPPDATA%\Kagayoi\Plumivox`。専用のChromeプロファイルを含む）は残り、Toolportの`plumivox`の項目も残るので、Toolportで自分で消してください。登録だけを先に外す場合は`plumivox.exe --uninstall-setup`で予定を確認し、`--uninstall-setup --apply`で実行します。

## プラグインからSetupへ移る

Setupは、旧プラグインの`dist`などを指す同名の`plumivox`登録を、導入先を指す登録へ置き換えます。プラグイン自体が持つMCP（`plumivox@plumivox-local`）は別の登録なので、Plumivoxが2経路で起動しないよう、無効にするかプラグインを外してください。Codexでは下記の`enabled = false`を追加する（またはプラグインを外す）、Claude Codeでは`/plugin`から無効化または削除します。Codexは同名の登録をプラグインのMCPより優先しますが、Claude Codeでは両方が起動し得ます。

SetupはCodex・Claude Codeの設定やToolportの登録を書き換えません。警告だけを出します（Plumivoxを起動したときの案内、`app-update.log`、`app-update\setup-registration.json`の`legacyPlugins`）。

## Toolport経由で使う

Toolportには、MCPサーバーだけを登録できます。PlumivoxはToolportの登録を書き換えないので、次のstdioサーバーを自分で追加してください。開発用クローンやバージョン付きの導入キャッシュは使いません。

- 名前: `plumivox`
- コマンド: Setup版は`%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`（実際のパスへ展開。`current`は更新しても変わりません。実行ファイルを別の場所へコピーしないでください。コピーは更新されません）。プラグイン版は`<取得したルート>/dist/plumivox.exe`（Windows）または`<取得したルート>/dist/plumivox`（macOS）。ルートは`codex plugin marketplace list`の`plumivox-local`に表示されます
- 引数: `--stdio`
- 作業ディレクトリ: ホームディレクトリ
- リクエストのタイムアウト: 300000ミリ秒（ブラウザでの読み取りは時間がかかることがあります）

Codexが使うToolportのプロファイルで有効にし、`toolport_search_tools`に`server="plumivox"`を指定して9個のツールを確認し、`list_accounts`を呼んでから、直接接続を無効にします。プラグイン版では、セットアップのスキルのためにプラグインは有効のまま、Codexの`config.toml`へ次を追加してCodexを再起動します。

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

プラグイン版を更新するときは、先にToolportの`plumivox`を無効にして実行ファイルのロックを外し、`codex plugin marketplace upgrade plumivox-local`を実行してから、有効に戻します。

### 直接登録を省く（Setup版）

Setupは、クライアントごと（Claude Codeの`~/.claude.json`、Codexの`~/.codex/config.toml`）に、Toolportのゲートウェイが登録済みで存在し、そのゲートウェイのプロファイルにある有効なサーバーの`command`のファイル名（大文字小文字を区別せず、`.exe`なし）が`plumivox`で、`--stdio`で起動する場合だけ、直接登録を省きます。判定できないときは直接登録します。Toolportで外したクライアントや無効にしたサーバーを再び足すことはなく、直接登録を消すこともしません。Toolportを後から足した場合は、`codex mcp remove plumivox`と`claude mcp remove plumivox --scope user`で自分で消してください。

そのToolportのサーバーがこのSetupとは別の実行ファイル（旧プラグインの`dist`、コピーなど）を起動する場合も、直接登録は省いたまま、起動時の案内と`app-update.log`で警告します。commandを`%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`へ向け直せば、次の起動で警告は消えます。Codexでは、直接登録が旧プラグインのMCPを抑えているため、Setupが直接登録を省いて旧プラグインが有効なままだと、Plumivoxが2回起動し得ます。プラグインを無効にするか外してください。

データフォルダーの`app-update\app-update.json`の`mcp_registration`で指定します。

| 値 | 動作 |
|---|---|
| `auto`（既定） | ToolportがPlumivoxを提供しているときは省く。 |
| `direct` | 常に直接登録する。 |
| `off` | 登録を自動では追加しない。アンインストールでの解除は行う。 |
