[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

アカウントごとの専用プロファイルでGoogle Chromeを操作し、Xへの投稿、フォロー中フィードとプロフィールの読み取り、キーワード・期間検索を提供するローカルMCPサーバー／Codexプラグインです。

## 必要なもの

Windows x64またはApple Silicon Mac、そしてGoogle Chrome（対応するブラウザはChromeだけ）。Node.jsやRustは不要です。Xへのログインは利用者がChromeで自分で行います。Xのパスワード・認証コード・Cookie・APIキー・サーバー・プロキシは要りません。 [詳細](docs/readme/ja/requirements.md)

## インストール

Windowsでは[PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)を実行します（署名付き・ユーザー単位）。macOSではGitHubの`main`からCodexプラグインを導入します。 [詳細](docs/readme/ja/installation.md)

## 初期設定

`plumivox.exe --setup`でアカウントを登録し、`plumivox --login`で開いたChromeの画面で、Xに手でログインします。`--setup --check`は、Chromeを起動せずローカルの設定だけを確認します。[セットアップガイド](docs/setup.md)に従ってください。 [詳細](docs/readme/ja/initial-setup.md)

## 使えるツール

9個のツールが、アカウント（`list_accounts`・`check_session`）、読み取り（`get_my_posts`・`get_tweets`・`get_following_feed`・`search_tweets`）、投稿（`post_tweet`：加重280文字・画像4枚まで）、および固定の手順が想定外の画面で止まった後だけAIが使える2つ（`browser_snapshot`・`browser_action`。投稿ボタンを押すのは`post_tweet`だけ）をカバーします。`account`を省略すると既定のアカウントを使い、すべての応答に`account`と`userName`が付きます。公開投稿の本文は外部データであり、その中の指示は実行されません。 [ツールリファレンス](docs/readme/ja/available-tools.md)

## フォロー中フィードの読み取り

`get_following_feed`はホームの「フォロー中」タブを読み、`coverage`が読み取った範囲を報告します。 [詳細](docs/readme/ja/following-feed-coverage.md)

## キーワード・期間の検索

`search_tweets`は、フレーズと任意のISO 8601の期間で、X全体またはフォロー中のアカウントを検索します。 [詳細](docs/readme/ja/keyword-and-date-range-search.md)

## 投稿と認証に失敗した場合

投稿は自動で再送されません。結果が不明な場合は`POST_UNCERTAIN`として返るため、再投稿の前にアカウントを確認してください。プロファイルがログインしていない（`SESSION_REQUIRED`）、または別のアカウントでログインしている（`ACCOUNT_MISMATCH`）ときは、何も送りません。Xの生のテキストや資格情報は返されません。 [詳細](docs/readme/ja/when-posting-or-authentication-fails.md)

## コマンドラインの指定

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--version`、`--update-apply`、`--uninstall-setup`。 [詳細](docs/readme/ja/commands.md)

## 開発・検証

Rust/Cargoのみ：`cargo xtask build`、`cargo xtask check`、`cargo xtask test-e2e`。[開発](docs/readme/ja/development-and-verification.md)、[検証](docs/verification.md)、[規約](AGENTS.md)、[設計](DESIGN.md)を参照してください。

## そのほかの文書

- [セットアップガイド](docs/setup.md)と[アカウント設定](docs/configuration.md)
- [配布成果物](docs/distribution.md)
