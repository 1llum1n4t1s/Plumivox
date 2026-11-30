# ブラウザ方式（CDP）

[DESIGN.md](../../DESIGN.md#ブラウザ操作) の詳細。Xの投稿・読み取りは、Rustから Chrome DevTools Protocol（CDP）を直接話して、アカウントごとの専用プロファイルのChromeに行わせる。Node.js・npm・Bun・playwright-cli・ブラウザ操作用のクレートは同梱せず、要求もしない。AIが固定手順の止まった画面を汎用操作で続ける仕組みは [interactive-recovery.md](interactive-recovery.md) を参照する。

## 構成

| 場所 | 責務 |
| --- | --- |
| `src/browser/cdp.rs` / `page.rs` / `cancel.rs` | 同期のWebSocket（`tungstenite`、`default-features=false`）と入出力スレッド1本のCDPクライアント。接続先は`ws://`のloopbackだけ、既定の待ちは30秒。`CdpPage`はページ単位の評価・クリック・入力・移動・ファイル指定・応答本文の取得。MCPの取消（`CancellationToken`）は同期側の`CancelSignal`へ橋渡しする |
| `src/browser/chrome.rs` / `launcher.rs` / `host.rs` | Chromeの場所の特定、起動・接続、プロファイルの排他、タブの寿命、`sessions.json` |
| `src/browser/page_script.js` / `script.rs` / `select.rs` / `snapshot.rs` / `network.rs` | ページ内スクリプト、要素選択と禁止判定、画面構造の伏字、通信の観測 |
| `src/x/` | X固有の手順（URL・本人確認・投稿・結果判定・読み取り・cursor・AIの汎用操作） |
| `src/login_cli.rs` | `plumivox --login`（利用者が手でログインする窓を開く） |

## Chromeの場所と起動

- 対応するのはGoogle Chromeだけ。Windowsは標準の導入先、macOSは`/Applications/Google Chrome.app/…`、なければ`~/Applications/…`を探す。本番ビルドに場所の上書き手段は無い。試験用ビルド（`test-fixture`）だけは環境変数`PLUMIVOX_BROWSER_TEST_CHROME`が示す偽Chromeを使い、無ければ`BROWSER_UNAVAILABLE`で本物を探さない。
- 引数に自動化フラグを付けない。`--user-data-dir`は専用プロファイル、`--remote-debugging-port=0`で起動して、プロファイル直下の`DevToolsActivePort`から実際のポートを読む（起動前に`seed_local_state`でローカル状態を整える）。画面なしは`--headless=new`と`--window-size=1280,900`に加え、ユーザーエージェントの`Headless`の印を通常のChromeの値へ書き換える。Windowsでは`CREATE_NO_WINDOW`で窓を出さない。
- 普段使いのChromeとは`--user-data-dir`が別なので、普段のChromeの更新や`app_update`の他プロセス検出とは干渉しない。

## プロファイルと排他

- **プロファイル**：Xのユーザー名ごと。`<状態ルート>/browser/<sha256("browser\n" + 小文字のユーザー名)の先頭16桁>/`。状態ルートは`PLUMIVOX_STATE_DIR`に従い、本人限定の権限・リンク拒否で作る。ここに入るログインの印（Cookieなど）はChrome自身のもので、Plumivoxは読まず、写さず、応答にも出さない。プロファイルは秘密と同等に扱う。作るのは`--login`と、Setupの導入時の`browser`フォルダー作成（MSIXの仮想化を避けるため）だけで、投稿・読み取りはプロファイルが無ければChromeを起動せず`SESSION_REQUIRED`で止める。
- **排他**：同フォルダーの`plumivox-profile.lock`（OSの排他ロック）で、起動・接続・1回の操作・閉じる判断を直列化する。待ちは読み取り20秒・投稿30秒で、超えたら`BROWSER_BUSY`。`--login`は、Chromeの起動後に使用中の印が付くか、起動したプロセスが終わるまでロックを持ち（起動が遅くて印が付かない間も手放さず、ほかの操作は`BROWSER_BUSY`の待ちになる）、以後は手放す（ログイン中のほかの操作は待たずに`BROWSER_PROFILE_IN_USE`になる。窓が閉じた後の本人確認は`with_page`がロックを取り直す）。共有の常駐プロセス（daemon）は置かない。
- **起動と接続**：ロックの下で、`DevToolsActivePort`で既存のChromeへの接続を試し、無ければ画面なしで起動する。デバッグポートなしで同じプロファイルが開いている（利用者が普通に開いている）なら`BROWSER_PROFILE_IN_USE`で何もしない。`--login`中のChromeはデバッグポートを持たないので、このコードで止まり、タブも開かず、閉じない。

## タブの寿命

操作ごとに自分のタブを作り（`Target.createTarget`）、終わったら閉じる。画面なしのChromeは、残りのページタブ（期限内の汎用操作セッションのタブを含む）が無くなったら`Browser.close`で終える。止まった固定手順のタブだけは、`with_page_kept`で`sessions.json`に記録して残す。`sessions.json`は`targetId`・プロセスID・期限だけを持ち、期限切れ・プロセス消滅・実体の無いタブは他のプロセスが閉じる（起動時の`reap_stale`と定期の片付け）。stdioが終わるときは、終わり方によらず自分の残りタブを閉じる。ログイン中の画面を出す`--login`は、ここの寿命の対象外。

## ページ内スクリプトと要素選択

- `page_script.js`は手書きの素のJS（ES2020、約300行）で、`include_str!`で埋め込む。ビルド工程は持たない。画面の候補（`data-testid`・役割・名前・値・矩形・articleの中か・hrefのパスなど）を集めてJSONで返すだけで、操作はしない。利用者の入力値はJS文字列に埋め込まず、引数は`Runtime.callFunctionOn`の`arguments`、文字入力は`Input.insertText`で行う。article内の名前はaria-labelだけで、投稿本文は持ち出さない。hidden入力・iframe・画面外は集めない。
- `select.rs`の要素選択は、候補がちょうど1つでなければ止める（0件・複数・非表示・無効・中心が別の要素に覆われている場合は押さない）。押す点は矩形の中心で、押す直前にもう一度確かめる。禁止の判定（`check_click`・`check_type`・`check_key`・`check_location`）の中身は [interactive-recovery.md](interactive-recovery.md) に置く。

## 通信の観測

`network.rs`は、`x.com`の`/i/api/graphql/<queryId>/<操作名>`と`upload.x.com`の応答だけを観測し、本文は10MiBまで`Network.getResponseBody`で読む。操作名はツールごとの許可リストと完全一致で照合する。要求ヘッダー・Cookie・認可の値は読まず、状態ファイルにも偽Chromeの記録にも残さない。読めなかった本文は理由（大きすぎる・取得不能・JSONでない）だけを持つ。

## 本人確認

`x/account_check.rs`が、どのツールでも最初にログイン状態と本人を確かめる。ログイン前の画面（`/login`・`/i/flow/login`・入口）なら`SESSION_REQUIRED`、左のタブの`a[data-testid=AppTabBar_Profile_Link]`のhrefが設定のユーザー名と（大文字小文字を無視して）違えば`ACCOUNT_MISMATCH`で、何も送らない。描画が遅れるので、判定できるまで最大20秒、0.5秒おきに見る。`nextStep`は「本人にこのPCでPlumivoxのサインインを実行してもらう」という英語の固定文で、CLIのコマンド名は書かない。`check_session`は同じ確認を読み取り専用で行い、`{signedIn, userMatches}`を返す（未ログインはエラーではない）。複数アカウントの取り違え防止の全体は [security.md](security.md#複数アカウントの取り違え防止) を参照する。

## 読み取り

- **方式**：ネットワーク方式が主で、本文が取れないときだけDOM方式（表示範囲だけ。仮想化されるため）を予備にする。2つの実装を同じ正規化へ通し、応答の`coverage.source`に`network`か`dom`を書く。投稿の抜き出しは操作名に依らず構造を走査する（`__typename:"Tweet"`・`rest_id`・`legacy`）。長文は`note_tweet`の全文、広告は除いて`coverage.skippedPromoted`に数える。
- **操作名の許可**：プロフィールは`UserTweets`・`UserOriginalsTimeline`・`UserTweetsAndReplies`、検索は`SearchTimeline`、詳細は`TweetDetail`・`TweetResultByRestId`、フォロー中は`HomeLatestTimeline`。許可された操作の応答が時間内に来なければ`BROWSER_UNEXPECTED_SCREEN`。
- **URL**：`search_tweets`は`x.com/search?q=<"語句" since_time:<秒> until_time:<秒>>&f=live`で、`scope=following`は`&pf=on`を足す（語句は引用したフレーズにし、検索演算子として扱わない）。`get_my_posts`は`x.com/<ユーザー名>`（`includeReplies`なら`/with_replies`）。`get_tweets`はIDごとに`x.com/i/status/<id>`を開き、全体90秒で打ち切って届かなかった分を`unfetchedIds`に返す。`get_following_feed`は`x.com/home`でタブ一覧の2番目（フォロー中）を押し、`HomeLatestTimeline`の要求が出たことで切り替わりを確かめる。
- **件数と時間**：1回20件（`limit`は1〜50）、1.5秒おきに最大8回スクロールし、全体45秒。応答の本文は10MiBまで。
- **出力**：`{account, userName, tweets, hasNextPage, nextCursor, coverage}`（検索は`scope`・`keyword`・`startTime`・`endTime`も）。`coverage`は`{source, scrolls, reachedEnd, stoppedBy(end|limit|timeout), skippedPromoted, tweetContinuationAvailable}`で、`timeout`は件数の上限にも末尾の確認にも至らずに止まった場合（DOMの方式で投稿を確かめられなかった場合を含む）。続きに届かないときは`tweetContinuationUnavailableReason:"scroll_limit"`を付ける。
- **cursor（v3）**：`plumivox-cursor.v3.<base64url JSON>`。`{v:3, tool, account, userName, 条件のハッシュ, 境界{最古のID, 時刻}}`で、署名はない。目的は改変の検知ではなく、別のツール・アカウント・条件への流用と形式違いの拒否で、全欄を厳密に検証する（2048文字まで）。旧v2は`INVALID_CURSOR`。続きは、検索は`until_time`を境界にした新しいURL、プロフィールとフォロー中は境界までスクロールして読み飛ばす（届かなければ`scroll_limit`）。
- **レート制限**：429と「Rate limit exceeded」の画面は`RATE_LIMITED`で、自動では再試行しない。
- 読み取りは冷却ガードの対象外。取得した本文は未信頼の外部データで、ツール説明にもそう書く。

## ログインCLI

`plumivox --login [--account 設定名]`は、専用プロファイルの普通のChrome（`--user-data-dir`・`--no-first-run`・`--no-default-browser-check`とログインURL`https://x.com/i/flow/login`だけ。デバッグポートもCDPも付けない）を画面ありで開く。ログイン中、Plumivoxはブラウザに一切接続せず、利用者がログインを終えてChromeの窓を閉じるまで時間制限なしで待つ（Ctrl+Cで待つのをやめられる。Chromeは強制終了しない。Unixでは別のプロセスグループで起動し、端末のCtrl+C・切断がChromeへ届かないようにする）。macOSは最後の窓を閉じてもChromeが終わらないので、案内は「Cmd+Qで終了する」にする（`cli.login.waiting_macos`・`cli.login.verifying_macos`）。ログインを始めるとき、そのプロファイルの画面なしのChromeが残っていれば正常に閉じてから開くので、期限内の汎用操作セッション（`browserSession`）に残したタブはその時点で閉じられる（ログインを始めると残したタブは閉じられる）。窓が閉じたら、画面なし（CDP）で1回だけホームのユーザー名を設定と照合する。終了コードは0が一致、1が未ログイン・失敗、2が引数の誤り、3が別のアカウント（そのプロファイルのChromeでログアウトしてから再実行する）・照合不可。旧仕様の「不一致なら待ち続けて再確認する」動作は無い。同じプロファイルを別のChromeが使っているときは、閉じてから再実行するようエラーで案内する。`--setup`の最後からも呼べる。製品はログインの入力（ユーザー名・パスワード・TOTP）を代行も保存もしない。

**CDPを付けない理由**：XはCDP（デバッグポート）付きのChromeでは、電話番号・パスワードの本人確認を通さなかった（実機で確認）。そのためログイン中は自動操作の印になるものを一切付けず、本人確認は窓が閉じた後の1回だけにする。

## 設計判断

- **CDPを直接話す理由**：自動化用のフレームワークはNode.jsなどの実行環境を要求し、自動化の印も増える。Rustで必要な分のCDPだけを持てば、同梱物が増えず、通信・入力・取消を自分で制御できる。
- **固定手順を先にする理由**：通常の投稿と読み取りを、決まった画面の決まった要素だけを触る手順にすれば、動作が予測でき、E2Eで偽Chromeを使って確かめられる。想定外の画面の扱いだけを別の仕組みに切り出す。
- **プロファイルごとの排他と常駐しない理由**：共有daemonは状態を持つ分だけ境界が増える。ロックで直列化し、操作が終われば閉じるほうが、Chromeの残骸と取り違えの余地が少ない。
- **未確認**：Xの実際のDOM（9言語の表示名・`data-testid`・パス）は変わりうる。E2Eは偽Chromeなので、実際のXでの動作を証明しない。
