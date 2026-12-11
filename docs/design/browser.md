# ブラウザ方式（CDP）

[DESIGN.md](../../DESIGN.md#ブラウザ操作) の詳細。Xの投稿・読み取りは、Rustから Chrome DevTools Protocol（CDP）を直接話して、アカウントごとの専用プロファイルのChromeに行わせる。Node.js・npm・Bun・playwright-cli・ブラウザ操作用のクレートは同梱せず、要求もしない。AIの汎用操作は [interactive-recovery.md](interactive-recovery.md) を参照する。

## 構成

| 場所 | 責務 |
| --- | --- |
| `src/browser/cdp.rs` / `page.rs` / `cancel.rs` | 同期WebSocket（`tungstenite`）と入出力スレッド1本のCDPクライアント。接続先は`ws://`のloopbackだけ、既定の待ちは30秒。`CdpPage`はページ単位の操作。MCPの取消は`CancelSignal`へ橋渡しする |
| `src/browser/chrome.rs` / `launcher.rs` / `host.rs` | Chromeの特定、起動・接続、プロファイルの排他、タブの寿命、`sessions.json` |
| `src/browser/page_script.js` / `script.rs` / `select.rs` / `snapshot.rs` / `network.rs` | ページ内スクリプト、要素選択と禁止判定、画面構造の伏字、通信の観測 |
| `src/x/` | X固有の手順（URL・本人確認・投稿・結果判定・読み取り・cursor・汎用操作） |
| `src/login_cli.rs` | `plumivox --login`（MCPの`login_account`は`server.rs`と`host.rs`の`open_login_window_in_background`） |

## Chromeの場所と起動・プロファイルと排他

対応はGoogle Chromeだけで、自動化フラグなしに`--remote-debugging-port=0`で起動する。プロファイルはXのユーザー名ごと。`plumivox-profile.lock`で起動・接続・操作・閉じる判断を直列化し、常駐プロセスは置かない。詳細は [chrome-profile-tabs.md](../agents/chrome-profile-tabs.md) を参照する。

## タブの寿命

操作ごとに自分のタブを作って閉じ、残りが無ければ画面なしのChromeも終える。止まった固定手順のタブだけ`sessions.json`に残し、期限が来たら閉じる。詳細は [chrome-profile-tabs.md](../agents/chrome-profile-tabs.md#タブの寿命)。

## ページ内スクリプトと要素選択

`page_script.js`は手書きの素のJS（ES2020）を`include_str!`で埋め込み、ビルド工程を持たない。画面の候補を集めてJSONで返すだけで、操作はしない（例外は、`post_tweet`の確認が`scrollPostButton`を真にしたときの、投稿欄の投稿ボタンを窓の端から余白（160px）を空けて寄せる最小限のスクロールだけ。窓の外の要素は集めないので、欄が縦に伸びて窓の外へ出たボタンを候補に戻すため。押しはしない。ボタンを寄せると長い本文と画像のプレビューで本文の欄が窓の外へ出るので、このときだけ本文の欄（`tweetTextarea_*`）は窓の外でも照合用に候補へ残し、押す対象にはしない）。利用者の入力値はJS文字列に埋め込まず、引数は`Runtime.callFunctionOn`、文字入力は`Input.insertText`で渡す。article内の名前はaria-labelだけで、投稿本文は持ち出さない。`select.rs`は、候補がちょうど1つでなければ止める（0件・複数・非表示・無効・覆われている場合は押さない）。押す点は矩形の中心で、直前にもう一度確かめる。

## 通信の観測

`x.com`のGraphQLと`upload.x.com`の応答だけを許可リストの操作名で観測し、要求ヘッダー・Cookie・認可の値は読まず残さない。[詳細](../agents/read-and-network.md#通信の観測)。

## 本人確認

どのツールでも最初にログイン状態と本人を確かめる。ログイン前は`SESSION_REQUIRED`、別のユーザー名なら`ACCOUNT_MISMATCH`で、何も送らない。[詳細](../agents/login-and-identity.md#本人確認)。

## 読み取り

ネットワーク方式が主で、本文が取れないときだけDOM方式を予備にする。1回20件・最大8回スクロール・45秒で、取得範囲を`coverage`で返す。cursorはv3で、429は`RATE_LIMITED`にして自動では再試行しない。冷却ガードの対象外。[詳細](../agents/read-and-network.md#読み取り)。

## ログインCLI

`plumivox --login`は、専用プロファイルの普通のChromeをCDPなしで画面ありで開き、利用者が窓を閉じるまで接続せずに待つ。閉じた後に1回だけ本人確認する（終了コード0〜3）。ログインの入力は代行も保存もしない。コマンドを使わずに済むよう、MCPの`login_account`が同じ窓を開き、窓が閉じるのは待たずに返す（本人確認は利用者が閉じた後に`check_session`）。[詳細](../agents/login-and-identity.md#ログインcli)。

## 設計判断

- **CDPを直接話す**：自動化フレームワークはNode.jsなどを要求し、自動化の印も増える。必要な分のCDPだけをRustで持てば、同梱物が増えず、通信・入力・取消を自分で制御できる。
- **固定手順を先にする**：決まった画面の決まった要素だけを触れば、動作が予測でき、偽ChromeのE2Eで確かめられる。想定外の画面は別の仕組みに切り出す。
- **ロックで直列化し、常駐しない**：共有daemonは状態を持つ分だけ境界が増える。操作が終われば閉じるほうが、Chromeの残骸と取り違えの余地が少ない。
- **未確認**：Xの実際のDOM（9言語の表示名・`data-testid`・パス）は変わりうる。E2Eは偽Chromeなので、実際のXでの動作を証明しない。

## 投稿欄で止まったときの追加欄

投稿欄のクリック後・入力後に`SETTLE_BEFORE_CLICK`（8秒）待っても投稿欄が整わないと、段階`composerStep`（`afterClick`・`afterTyping`）と画面の区分`pageArea`（`urls::page_area`の固定語）を付ける。生のパス・本文は出さない。`pageArea`が`humanCheck`（`/account/access`）なら`HUMAN_CHECK_REQUIRED`にし、記録・冷却・タブ保持をせず、AIが`login_account`で窓を開き、本人が解く案内を返す。検知を避ける偽装はしない。
