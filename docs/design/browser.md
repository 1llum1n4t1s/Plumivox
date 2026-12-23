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

### data-testidの無い画面

Xは一部のアカウントに、`data-testid`がほとんど無い新しい画面を出す（2026-12-23に実際の画面で確認）。固定手順に要る要素だけを`page_script.js`が構造で見分け、従来の画面のtestidを付けて返す。Rust側の照合・禁止リスト・「ちょうど1つ」の条件はそのまま効く。従来のtestidがページにあれば、その要素については構造での判定をしない。

- **本人のリンク**（`AppTabBar_Profile_Link`）：`/home`・`/explore`・`/notifications`へのリンクをすべて持つナビゲーションがちょうど1つあり、その中でパスがユーザー名だけの形のリンクがちょうど1つのとき。表示名（言語で変わる）は使わず、メニューの外のリンクは見ない。0個・複数なら付けない。
- **投稿欄**（`tweetTextarea_0`・`tweetButtonInline`）：`[data-composer]`の中の`textarea`と、`aria-label`も`aria-haspopup`も無く文字の名前を持つボタン。複数あれば全部に付け、Rust側が止まる（クリック前の確認は、窓の外・非表示も含むページ全体の数`postButtons`でも確かめる）。改行はEnterキーでなく文字として入れる（Enterが送信に割り当てられているかは未確認のため）。
- **添付**：投稿欄の中の`blob:`の画像と`video`だけを添付と数え、頼んでいないものがあれば投稿しない（ほかの形で表示される添付は検出できない）。画像つき投稿は、添付後の構造が未確認なので対応せず、本文の入力前に`BROWSER_UNEXPECTED_SCREEN`で止まる。
- **読み取り**：最初の1ページ分の結果は通信ではなくHTMLの`<script>`に埋め込まれるので、本人確認の後に開いたページのHTMLから、許可した操作名の結果だけを取り出す。続きは`api.x.com`の応答で届く。操作名と応答の欄名（`entry_id`・`cursor_type`・`details`など）も従来と違い、両方を読む。予備のDOM方式は、投稿者を`/<user>`のリンク、本文を`lang`つきの欄で読む（引用など入れ子の投稿のものは使わない）。返信を含む一覧（`/with_replies`）の操作名は未確認で、この画面では失敗しうる。
- **投稿の結果**：`api.x.com`の`CreateTweet`、長文（加重280文字超）は`createTweetNoteTweetMutation`（応答の欄は`notetweet_create`）で判定する。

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

投稿欄のクリック後・入力後に`SETTLE_BEFORE_CLICK`（8秒）待っても投稿欄が整わないと、段階`composerStep`（`afterClick`・`afterTyping`）と画面の区分`pageArea`（`urls::page_area`の固定語）を付ける。生のパス・本文は出さない。画面が人間チェック（`/account/access`。`pageArea`の`humanCheck`）なら、投稿欄の段階に限らず、本人確認（投稿・読み取り4ツール・`check_session`の`observe_session`・`require_ready`）でも待たずに`HUMAN_CHECK_REQUIRED`にし、記録・冷却・タブ保持をせず、AIが`login_account`で窓を開き、本人が解く案内を返す。画像を送った後は、`stage`・`uploadAttempts`・記録を保つ。検知を避ける偽装はしない。

投稿欄と投稿ボタンは、押す直前に押す点の当たり判定を確かめる。投稿欄は窓の中の部分から選んだ点が外れていれば中心を使い、その中心も確かめ直して、外れていれば止める。どちらも、移動と待ちの間にずれていれば押さない（移動もクリックも繰り返さず、`BROWSER_UNEXPECTED_SCREEN`）。欄の中の子要素に当たる点は、`hitTargetAt`が操作できる祖先（欄そのもの）の情報を返すので、同じ対象とみなす。
