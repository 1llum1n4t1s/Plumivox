# 目的と境界（詳細）

[DESIGN.md](../../DESIGN.md) の「目的と境界」の詳細。

Plumivoxは、利用者のPCにある専用プロファイルのGoogle Chromeを、Rustから Chrome DevTools Protocol（CDP）で操作して、Xへの投稿と、投稿・検索・フォロー中タイムラインの読み取りを提供するローカルMCPサーバーである。WindowsではSetup（Velopack）で導入した実行ファイルを、macOSと従来の利用者はCodexプラグインの同梱実行ファイルを、いずれもstdioで起動する。Xの資格情報・TOTP・Cookieは持たず、ログインは利用者が専用プロファイルのChromeで手で行う。固定の手順が想定外の画面で止まった後だけ、AIが画面を読んで小さな操作をして続けられる。操作一覧と取得範囲は [README.md](../../README.md)、設定・保存形式は [docs/configuration.md](../configuration.md)、開発時の作業手順は [AGENTS.md](../../AGENTS.md)、ブラウザ方式は [browser.md](browser.md) を参照する。

以前の版は、投稿・認証更新・読み取りをサードパーティのAPI（twitterapi.io）とVPSの管理プロキシ経由で行っていた。Plumivoxはそれらを使わなくなった（このリポジトリからコード・ツール・CIを撤去済み）。旧設定ファイルの旧節・利用者のPCに残った旧データ・稼働中の外部資源には触れず、消さない（`x_accounts`が無いときだけ、旧節のユーザー名と既定アカウントを読む）。

## プラグイン経路

`mcp.json`は作業ディレクトリを`${PLUGIN_ROOT}`として`./dist/plumivox --stdio`を起動する。Windowsは`.exe`を解決し、macOSはApple Silicon向けARM64実行ファイルを使う。本体と開発ツール・E2EはRustで、Node.jsのインストールや起動時のコード取得を必要としない。ブラウザの操作に使うページ内スクリプトは手書きのJS（`src/browser/page_script.js`）で、ビルド工程を持たず`include_str!`で実行ファイルに埋め込む。旧Nodeランチャーは廃止し、旧登録はネイティブ実行ファイルへ変更する。マーケットプレイスは`.agents/plugins/marketplace.json`、プラグイン情報は`plugin.json`に置く。
