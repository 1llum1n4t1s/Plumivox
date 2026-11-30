# 必要なもの

- Windows x64またはApple Silicon Mac（macOS ARM64）。MCPサーバー本体はRust製のネイティブ実行ファイルなので、Node.jsやRustの導入は不要です。
- Google Chrome。対応するブラウザはChromeだけです（無いと`BROWSER_UNAVAILABLE`で失敗します）。Plumivoxはアカウントごとに別のフォルダー（専用プロファイル）を使うため、普段使いのChromeのログインや拡張機能には触れません。
- MCPクライアントとしてClaude CodeまたはCodex。
- ログインできるXアカウント。ログインは、`plumivox --login`で開くChromeの画面で、利用者が自分で行います。
- WindowsとmacOSの初期設定は同梱の実行ファイルで行います。PowerShell 7（`pwsh`）は不要です。

PlumivoxはXのパスワード・認証コード・Cookieを必要とせず、保持も要求もしません。APIキー、外部APIの契約、サーバー、プロキシも要りません。読み取りと投稿は、画面なし（ウィンドウを出さない）のChromeを裏で起動して行い、終わると閉じます。
