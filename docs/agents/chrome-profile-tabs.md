# Chromeの起動・プロファイル・タブの寿命

[browser.md](../design/browser.md) から分けた詳細（`src/browser/chrome.rs`・`launcher.rs`・`host.rs`）。

## 場所と起動

- 対応はGoogle Chromeだけ。Windowsは標準の導入先、macOSは`/Applications/Google Chrome.app/…`、なければ`~/Applications/…`を探す。本番ビルドに場所の上書きは無い。`test-fixture`ビルドだけは環境変数`PLUMIVOX_BROWSER_TEST_CHROME`の偽Chromeを使い、無ければ`BROWSER_UNAVAILABLE`で本物を探さない。
- 自動化フラグは付けない。`--user-data-dir`に専用プロファイル、`--remote-debugging-port=0`で起動し、プロファイル直下の`DevToolsActivePort`から実際のポートを読む（起動前に`seed_local_state`でローカル状態を整える）。
- 画面なしは`--headless=new`と`--window-size=1280,900`に加え、ユーザーエージェントの`Headless`の印を通常のChromeの値へ書き換える。Windowsは`CREATE_NO_WINDOW`で窓を出さない。
- `--user-data-dir`が普段のChromeと別なので、普段のChromeの更新や`app_update`の他プロセス検出とは干渉しない。

## プロファイル

Xのユーザー名ごと。`<状態ルート>/browser/<sha256("browser\n" + 小文字のユーザー名)の先頭16桁>/`で、状態ルートは`PLUMIVOX_STATE_DIR`に従い、本人限定の権限・リンク拒否で作る。中のログインの印（Cookieなど）はChrome自身のもので、Plumivoxは読まず、写さず、応答にも出さない。秘密と同等に扱う。

作るのは`--login`・MCPの`login_account`と、Setupの導入時の`browser`フォルダー作成（MSIXの仮想化を避けるため）だけ。投稿・読み取りはプロファイルが無ければChromeを起動せず`SESSION_REQUIRED`で止める。

## 排他

- 同フォルダーの`plumivox-profile.lock`（OSの排他ロック）で、起動・接続・1回の操作・閉じる判断を直列化する。待ちは読み取り20秒・投稿30秒で、超えたら`BROWSER_BUSY`。共有の常駐プロセス（daemon）は置かない。
- `--login`と`login_account`は、Chromeの起動後に使用中の印が付くか起動したプロセスが終わるまでロックを持ち（印が付くまでは、ほかの操作は`BROWSER_BUSY`の待ち。`login_account`ではこの待ちを背景スレッドが持つ）、以後は手放す。ログイン中のほかの操作は待たずに`BROWSER_PROFILE_IN_USE`になる。窓が閉じた後の本人確認は`with_page`がロックを取り直す。

## 起動と接続

ロックの下で、`DevToolsActivePort`で既存のChromeへの接続を試し、無ければ画面なしで起動する。デバッグポートなしで同じプロファイルが開いている（利用者が普通に開いている）なら、何もせず`BROWSER_PROFILE_IN_USE`にする。`--login`・`login_account`の窓のChromeもここで止まり、タブを開かず、閉じない。

## タブの寿命

- 操作ごとに自分のタブを作り（`Target.createTarget`）、終わったら閉じる。画面なしのChromeは、残りのページタブ（期限内の汎用操作セッションのタブを含む）が無くなったら`Browser.close`で終える。
- 止まった固定手順のタブだけは、`with_page_kept`で`sessions.json`に記録して残す。`sessions.json`は`targetId`・プロセスID・期限だけを持ち、期限切れ・プロセス消滅・実体の無いタブは他のプロセスが閉じる（起動時の`reap_stale`と定期の片付け）。
- stdioが終わるときは、終わり方によらず自分の残りタブを閉じる。`--login`・`login_account`の画面ありの窓は、この寿命の対象外。
