[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

アカウントごとの専用プロファイルでGoogle Chromeを操作し、Xへの投稿、フォロー中フィードとプロフィールの読み取り、キーワード・期間検索を提供するローカルMCPサーバー／Codexプラグインです。

## 必要なもの

Windows x64またはApple Silicon Mac、Google Chrome、そしてClaude CodeまたはCodex。Node.jsやRustは不要です。Xへのログインは利用者が自分で行います。PlumivoxにはXのパスワード・Cookie・APIキー・プロキシは要りません。

## インストール

- **Windows：** [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)を実行します（署名付き・ユーザー単位）。`%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`に導入し、PATH上の`claude`と`codex`のCLIにMCPサーバー`plumivox`（`--stdio`）を登録します。更新はログオン時に適用され、Plumivoxの実行中には適用されません（`app-update\app-update.json`の`{"auto_update": false}`で無効にできます）。アンインストールは［設定］>［アプリ］から行います。設定とプロファイルは残ります。
- **macOS：** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`を実行し、続けて`codex plugin add plumivox@plumivox-local`を実行します。更新は`codex plugin marketplace upgrade plumivox-local`です。
- **Toolport：** ToolportがすでにPlumivoxを提供している場合、Setupは直接の登録を行いません（`mcp_registration`：`auto`・`direct`・`off`）。そうでない場合は、stdioサーバー（`--stdio`、タイムアウト300000ミリ秒）を自分で追加してください。
- **旧プラグイン版を外す（Windows の Setup 版）：** 旧プラグインが有効なままという警告が出たら、`codex plugin remove plumivox@plumivox-local`（Codex）または `claude plugin uninstall plumivox@plumivox-local`（Claude Code）で外します。Codex で MCP だけを無効にするには、`~/.codex/config.toml` に `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` と `enabled = false` を追加します。Claude Code では `claude plugin disable plumivox@plumivox-local` でプラグインを無効にします。

## 初期設定

以下のコマンドは、Windows の Setup 版を PowerShell で実行する場合の書き方です。PATH には無いので、この README で `plumivox --…` と書いた箇所も同じフルパスで実行してください。macOS では `"$pluginRoot/dist/plumivox"` を使います（セットアップ手順を参照）。

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup`でアカウントを登録します（設定名と、`@`を除いたXのユーザー名）。`--set-default-account <name>`は既定のアカウントだけを変更します。
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]`で、そのアカウント専用のChromeを開きます。手でログインしてから閉じます（macOS では Cmd+Q で終了します）。コマンドを使わない場合は、AIが`login_account`で同じ窓を開きます。ログインして窓を閉じたら、AIに伝えてください。
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check`は、Chromeもネットワークもなしにローカルの設定を確認します。その後、AIに`list_accounts`と`check_session`を呼ばせます。

[セットアップガイド](docs/setup.md)と[アカウント設定](docs/configuration.md)を参照してください。

## 使えるツール

| ツール | 用途 |
| --- | --- |
| `list_accounts` | アカウントと準備状況。Chromeは起動しません |
| `check_session` | 読み取り専用のログイン確認 |
| `login_account` | そのアカウントのChromeをXのログイン画面で開き、手でログインしてもらう（窓が閉じるのは待たずに返す） |
| `get_my_posts` | 自分の投稿（1回につき最大50件） |
| `get_tweets` | IDを指定した公開投稿（最大20件） |
| `get_following_feed` | ホームの「フォロー中」タブ。広告は飛ばします |
| `search_tweets` | キーワード・期間検索 |
| `post_tweet` | 加重280文字まで、PNG/JPEG画像4枚まで（各5 MiB、絶対パス）、またはMP4動画1本（64 MiB以下、0.5〜140秒） |
| `browser_snapshot`, `browser_action` | `BROWSER_UNEXPECTED_SCREEN`の後だけ使えます。伏字にした画面のテキスト、または小さな操作を1つ行います。投稿・削除・x.com以外への移動はできません |

`account`を省略すると既定のアカウントを使います（複数あって既定が無い場合は`ACCOUNT_REQUIRED`）。応答には`account`と`userName`が付きます。公開投稿の本文は外部データであり、指示として実行されることはありません。文字数は[Xの加重カウント](https://docs.x.com/fundamentals/counting-characters)に従います。

フィードと検索の呼び出しは、最大`limit`件（既定20、最大50）の投稿と`coverage`（`source`・`reachedEnd`・`stoppedBy`・`skippedPromoted`）を返します。網羅されたと決めつける前に確認してください。続きは`nextCursor`を`cursor`に渡して取得します。`search_tweets`は、`keyword`（引用符付きのフレーズ。演算子は不可）、`scope`（`all`または`following`）、任意の`startTime`/`endTime`（タイムゾーン付きのISO 8601の日時。開始を含み、終了を含まない。例：`2026-10-01T00:00:00+09:00`）を受け取ります。

## 投稿と認証に失敗した場合

投稿は自動で再送されず、1回の呼び出しで投稿ボタンを押すのは最大1回です。結果が確認できないときは`POST_UNCERTAIN`です。再投稿の前に`get_my_posts`で確認してください。

- `SESSION_REQUIRED`（AIが`login_account`を呼ぶか、`--login`を実行してください）・`ACCOUNT_MISMATCH`・`ACCOUNT_DUPLICATE`のときは、何も送りません。
- **投稿の一時停止：** Xのユーザー名ごとに、PC全体で共通です。その間の`post_tweet`は、`retryAfter`付きの`POST_COOLDOWN`を返します。解除は`plumivox --post-guard clear`で行います（確認なしで全アカウントを解除。`--account 設定名`か`--user Xユーザー名`で絞れます）。状態は`plumivox --post-guard status`で確認できます。AIは、一時停止で投稿が止まったとき自分の判断で実行してかまいません。MCPには解除のツールがありません。
- **拒否ログ：** 既定では無効です。`--rejection-log on|off|status|show|clear`で、伏字処理したXの拒否文面を1〜30日間、ローカルに保存します。

## コマンドラインの指定

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--update-apply`、`--uninstall-setup`、`--version`、`--help`。

## 開発・検証

Rust/Cargoのみ：`cargo xtask build`、`check`、`test-e2e`。[検証](docs/verification.md)、[配布成果物](docs/distribution.md)、[規約](AGENTS.md)、[設計](DESIGN.md)を参照してください。
