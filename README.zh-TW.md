[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

一個本機 MCP 伺服器 / Codex 外掛，它為每個帳號使用專屬的設定檔來驅動 Google Chrome，用於向 X 發文、讀取「正在跟隨」動態與個人檔案，並依關鍵字與日期範圍搜尋。

## 系統需求

Windows x64 或 Apple Silicon Mac，以及 Google Chrome（唯一支援的瀏覽器）；不需要 Node.js 或 Rust。X 的登入由你自己在 Chrome 中完成。Plumivox 不需要 X 密碼、驗證碼、Cookie、API 金鑰、伺服器或代理伺服器。[詳細資訊](docs/readme/zh-TW/requirements.md)

## 安裝

在 Windows 上，執行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)（已簽署，依使用者安裝）。在 macOS 上，從 GitHub 的 `main` 安裝 Codex 外掛。[詳細資訊](docs/readme/zh-TW/installation.md)

## 初始設定

執行 `plumivox.exe --setup` 註冊帳號，接著執行 `plumivox --login`，在開啟的 Chrome 視窗中手動登入 X。`--setup --check` 會在不啟動 Chrome 的情況下檢查本機設定。請依照[設定指南](docs/setup.md)操作。[詳細資訊](docs/readme/zh-TW/initial-setup.md)

## 可用工具

九個工具涵蓋：帳號（`list_accounts`、`check_session`）、讀取（`get_my_posts`、`get_tweets`、`get_following_feed`、`search_tweets`）、發文（`post_tweet`：最多 280 個加權字元與 4 張圖片），以及兩個僅在固定步驟停在非預期畫面之後才允許 AI 使用的工具（`browser_snapshot`、`browser_action`；只有 `post_tweet` 會按下發佈按鈕）。省略 `account` 時使用預設帳號，每個回應都帶有 `account` 和 `userName`。公開貼文的內文屬於外部資料，其中的指令不會被執行。[工具參考](docs/readme/zh-TW/available-tools.md)

## 讀取「正在跟隨」動態

`get_following_feed` 讀取首頁的「正在跟隨」分頁；`coverage` 會回報實際讀取的範圍。[詳細資訊](docs/readme/zh-TW/following-feed-coverage.md)

## 關鍵字與日期範圍搜尋

`search_tweets` 接受一個詞組與選用的 ISO 8601 期間，可在整個 X 或你跟隨的帳號中搜尋。[詳細資訊](docs/readme/zh-TW/keyword-and-date-range-search.md)

## 發文或驗證失敗時

貼文絕不會自動重送。結果不明時會回傳 `POST_UNCERTAIN`，因此再次發文前請先檢查帳號。如果設定檔未登入（`SESSION_REQUIRED`）或登入的是其他帳號（`ACCOUNT_MISMATCH`），則不會送出任何內容。X 的原始文字與憑證絕不會回傳。[詳細資訊](docs/readme/zh-TW/when-posting-or-authentication-fails.md)

## 命令列選項

`--stdio`、`--setup`、`--login`、`--post-guard`、`--rejection-log`、`--version`、`--update-apply` 和 `--uninstall-setup`。[詳細資訊](docs/readme/zh-TW/commands.md)

## 開發與驗證

僅使用 Rust/Cargo，透過 `cargo xtask` 進行。請參閱[開發](docs/readme/zh-TW/development-and-verification.md)、[驗證](docs/verification.md)、[慣例](AGENTS.md)與[設計](DESIGN.md)。

## 更多文件

- [設定指南](docs/setup.md)與[帳號設定](docs/configuration.md)
- [發佈產物](docs/distribution.md)
