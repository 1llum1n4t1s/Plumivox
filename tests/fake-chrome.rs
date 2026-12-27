// 偽 Chrome（E2E・ブラウザ層の試験用）。本物の Chrome・X には一切触れない。
//
// - `--user-data-dir=<dir>` に DevToolsActivePort を書き、loopback で `/json/version` と CDP の WebSocket を提供する
// - Chrome のプロファイル使用中の印（Windows は `lockfile` の共有なし書き込み、Unix は `SingletonLock`）を持つ
// - 受けた CDP メソッドを `cdp-trace.json` に記録する（要求ヘッダー・Cookie 類は残さない）。
//   場所は `PLUMIVOX_BROWSER_E2E_OUTPUT_DIR` があれば `<その下>/<プロファイルのフォルダー名>/`、無ければ `<user-data-dir>/`
// - 場面は `PLUMIVOX_FAKE_CHROME_SCENARIO`（カンマ区切り）。環境変数が空なら `<user-data-dir>/fake-scenario.txt` を読む
//   （同じプロセスの並列テストが場面を取り違えないよう、テストはプロファイルへ書く）。S2 の場面: `no-debug-port`
//   （印だけ持ち、DevToolsActivePort を書かない）、`slow-release[=ms]`（Browser.close の後、ポートを閉じてから遅れて
//   印を外して終わる。既定 1500 ms）、`closing[=ms]`（閉じ終わり前: DevToolsActivePort はあるがポートは応答せず、印を持ち、
//   指定の時間の後に外して終わる）。Cookie・ストレージ系のメソッドは、記録に params を残さない
// - S4 の投稿の場面（X の画面を最小限に模倣する。本物の X には触れない）: `user=<名前>`（ログイン中のユーザー名、既定 alice）、
//   `post-ok`（既定）・`post-226`・`post-344`・`post-429`・`post-5xx`・`post-noresponse`・`post-norequest`・`post-no-id`・
//   `post-toast-only`・`login-wall`・`account-mismatch`・`upload-fail`・`boost-sheet`、および画像段階の X の拒否
//   `upload-429`（HTTP 429・コード 88）・`upload-226`（HTTP 403・コード 226）。`.mp4` の選択は動画として、INIT→APPEND×2→FINALIZE
//   （`processing_info` は pending）→STATUS（GET。in_progress → succeeded）を出す。`video-processing-failed` は STATUS が
//   failed、`video-processing-stall` は in_progress のまま終わる。選ばれた画像の中身は SHA-256 を `files` の記録に残す。
//   ページは `Page.navigate` の後に `Page.loadEventFired` を出し、`Runtime.callFunctionOn`（page_script.js）には場面に応じた
//   候補 JSON を返す。`Input.insertText` は投稿欄の値に、`DOM.setFileInputFiles` は添付枚数と upload.x.com の応答に反映する。
//   投稿ボタンの座標への `mousePressed` で CreateTweet の Network イベント（requestWillBeSent → responseReceived →
//   loadingFinished）を出し、`Network.getResponseBody` が本文を返す
//   投稿ボタンの位置の場面: `button-offscreen`（投稿ボタンが窓の外にあって候補に出ない。`scrollPostButton` の要求で
//   スクロールされると出る）、`button-stuck`（`button-offscreen` と一緒に使う。要求を受けてもスクロールされない）、
//   `button-rescroll`（`button-offscreen` と一緒に使う。スクロールは要求した呼び出しの間だけで、求めない収集では戻る）。
//   `bottom-bar`（窓の下端に固定のバー `BottomBar` があり、余白 100px 未満のスクロールだと投稿ボタンが覆われる）。
//   `hashtag-wall`（本文が #… で終わると、候補と透明な全画面の壁が出て投稿ボタンを覆い、Escape で消える。
//   開いている間の Enter は候補の選択になる）、`hashtag-wall-stuck`（同じだが Escape でも閉じない）。
//   `<user-data-dir>/fake-no-scroll.txt` ができた後に `scrollPostButton` を受けたら、その呼び出しを失敗にする
// - S7 の場面: `post-hold`（クリックの後、`<user-data-dir>/fake-release.txt` ができるまで応答のイベントを保留する。
//   送信中の別プロセス・プロセスの強制終了の試験用）、`slow-home[=ms]`（`Page.navigate` の応答を遅らせる。クリック前に
//   取り消す試験用。既定 1500 ms）。ログイン（`--login`）の場面: `--remote-debugging-port` の無い起動は、`--login` が開く
//   普通の Chrome のふり（CDP は提供せず、印だけ持つ）。`plain-exit[=ms]`（無ければ `login-flow[=ms]`。既定 1500 ms）の時間の
//   後に終わる（利用者が窓を閉じたふり）。どちらも無ければ、取り残し防止の上限まで開いたまま。ログインの結果は、その後に
//   起動する画面なしの偽 Chrome の画面（`user=`・`login-wall`・`account-mismatch`）で決まる。launch の記録には `debugPort`・`url`・`flags`
//   を残す。`Page.navigate` はタブの URL（`Target.getTargets` に出る）を更新し、
//   `Runtime.evaluate` はプロフィールのリンクの式に `/<ユーザー名>`（`account-mismatch` なら別の名前）を返す
//   `slow-mark[=ms]`（普通の Chrome の起動で、使用中の印を指定の時間の後に付ける＝起動が遅い）、
//   `--login` の追加の場面: `handoff`（普通の Chrome の起動で、別の偽 Chrome が先にプロファイルを使い始めていて、
//   何もせず終わる＝既存の窓へ引き渡されたふり）、`no-profile-link`（本人確認の画面に判定の手掛かりが出ない＝確認できない）
// - S8 の読み取りの場面: `Page.navigate` の URL で一覧が決まり（`/search`＝SearchTimeline、`/<user>`＝UserOriginalsTimeline、
//   `/<user>/with_replies`＝UserTweetsAndReplies、`/i/status/<id>`＝TweetDetail）、最初の応答が出る。続きの応答は
//   `window.scrollTo` を含む `Runtime.evaluate` ごとに 1 ページずつ出る。ホームの 2 番目のタブ（座標のクリック）で
//   HomeLatestTimeline が出る。既定は 3 ページ（900-898、897-895、空）。場面: `read-zero`（0 件）・`read-promoted`（広告入り）・
//   `read-errors-only`（200 で errors だけの本文）・`read-data-empty`（200 で `{"data":{}}`）・
//   `read-empty-first`（先頭が空で Bottom cursor あり、次のページに投稿）・`read-empty-late`（同じだが、最初のスクロールでは応答が無く、次のスクロールで届く）・`read-empty-stuck`（同じだが、次のページは来ない）・`read-429`（HTTP 429・コード 88）・`read-silent`（応答なし）・`read-rate-screen`（応答なしで「Rate limit exceeded」の画面）・
//   `detail-missing`（詳細に目的の投稿が無い）・`following-stale`（本人確認のホームの読み込みで、古い HomeLatestTimeline が先に出る）・
//   `following-stale-broken`（同じく先に出るが、タブを押しても切り替わらない）・`read-relay`（testid の無い新しい画面の形。
//   一覧と詳細の最初の 1 ページは HTML に埋め込まれ、続きと「フォロー中」は api.x.com の新しい操作名・新しい形の応答で届く）・
//   `read-first-lost`・`read-first-changed`・`read-first-late`（`read-relay` と併せる。HTML の本文が取れない・埋め込みが
//   見つからない・HTML の読み込みが後に終わる、のどれかで、続きのページの応答が先に届く。前の 2 つは、画面に投稿
//   900・899 が見える）・`read-first-post`（それらと併せる。続きの要求が POST）・
//   `following-selected`（`read-relay` と併せる。ホームで「フォロー中」が最初から選ばれ、最初の 1 ページが HTML に入る）・
//   `following-sort-popular`（「フォロー中」のタブが並べ替えのメニューを持ち、最初は人気順（投稿 111 だけ）。メニューで最新を選ぶと
//   既定の一覧が出る）・`following-sort-latest`（同じメニューで、最初から最新順）・`following-sort-stuck`（人気順のまま、メニューが
//   開かない）・`detail-late`（`read-relay` と併せる。詳細の HTML の後に、無関係な要求 60 件と errors だけの TweetDetail が続く）。応答の本文は `fake-cookie` などを含まない
// - 読み取りの遅れ・期限の場面: `detail-silent-503`・`detail-partial-503`・`detail-noload-503`・`read-stuck-next`・
//   `read-stale-loader`・`following-tabs-late`・`following-sort-late`・`read-dom`・`read-dom-stale`・`read-dom-stuck`・`read-dom-mixed`・`detail-dom-late`
//   ・`following-inflight`・`following-sort-inflight`（切り替えの前の要求が、切り替え後の応答より後に終わる）・
//   `detail-probe-silent`（「Rate limit exceeded」の確認に応答しない）
//   `read-mixed-second`・`read-mixed-burst`（`read-dom,read-dom-mixed` と併せる。2 ページ目の本文だけを読めない・画面を
//   1 回読んだ後に残りの投稿が描画される）・`read-dom-promoted`（同じく併せるか、`read-first-lost` と併せる。画面の先頭に広告が出る）・`read-pinned-long`（固定投稿つきの 70 件）
//   （内容は `docs/design/fake-chrome-scenarios.md`）
// - 読み取りの止まり方と最初のページの場面: `read-tail-more`・`read-tail-stuck`（投稿と Bottom cursor の後に、続きが遅れて届く・
//   来ない）・`read-tail-empty`（末尾の空ページの cursor が前と違う）・`read-first-overlap`（`read-first-lost` と併せる。続きの
//   ページが画面の 2 件目を含む）・`read-post-ad`・`read-post-repost`・`read-post-pinned`（最初のページの要求が POST で、画面の先頭が広告・
//   リポスト・固定投稿）・`read-home-unread`（`read-relay,following-selected` と併せる。ホームの HTML の本文が取れない）・
//   `following-next-first`・`following-next-only`・`following-next-last`（切り替え後に、続きのページの応答が先に届く・
//   だけが届く・要求は先で応答は後に届く）・`following-next-post`（切り替え後の要求が POST で、画面も変わる。
//   `following-next-late` と併せると画面が遅れて変わる）・`read-first-repost`（`read-first-lost` と併せる。続きにリポストの元）・
//   `read-first-empty`（`read-first-lost` と併せる。続きのページが空）・`read-top-hidden`（先頭の投稿が窓の外）
// - S9 の場面: `unexpected-dialog`（どのページにも、閉じるまで覆い（ダイアログ）が出る。「Not now」の座標のクリックか
//   Escape で閉じる。覆いの中に、名前が Post のボタン・設定へのリンク・外部リンク・メールアドレスと password の値を持つ欄が
//   ある）、`dialog-once`（同じ覆いを、最初の `/home` の読み込みの間だけ出す）、`back-offsite`（履歴の1つ前が外部サイト）。`Page.getNavigationHistory` は履歴を2件返す
// - 再開・後片付けの試験の場面: `back-status`（履歴の1つ前が個別投稿ページ `/<user>/status/123`。`Page.navigateToHistoryEntry` で
//   そのパスへ移る。投稿欄は同じ testid で出る＝返信欄のふり）、`sheet-after-upload`（画像の添付の完了の確認の後、
//   クリック前の最終確認で覆いが出る）。呼び出しの間に作るファイル: `<user-data-dir>/fake-switch-account.txt`
//   （できた後、プロフィールのリンクが別のアカウントになる）、`<user-data-dir>/fake-extra-attachments.txt`（数だけ、
//   画面に勝手に付いた添付を足す）
// - 画像の Network 観測の場面: `network-noise`（画像を選んだ直後、upload の前に無関係な要求（pbs.twimg.com）の
//   イベントを 5000 要求×3 件出す）、`upload-unobserved`（添付の枠だけが増え、upload.x.com のイベントは出ない）
// - 投稿欄が消える場面（クリック後に投稿欄と投稿ボタンが画面から消える）: `composer-vanish`（`/home` のまま）、
//   `composer-to-compose`（`/compose/post` へ移る）、`composer-to-account`（`/account/access` へ移る）、
//   `composer-to-status`（個別投稿ページ `/alice/status/<19桁>` へ移る）
// - 候補が遅れて開く場面: `hashtag-late-view=N`（最初の Escape の後の N 回目の収集から開く）・
//   `hashtag-late-hover`（マウスを投稿ボタンへ運んだ後に開く）。開く前の Escape は効かない。
//   呼び出しの間に作る `<user-data-dir>/fake-path.txt`（中身のパスの画面へ移ったことにする）
// - testid の無い画面の場面: `untagged-ui`（投稿欄が `textarea` で、CreateTweet は api.x.com へ出る）、
//   `post-note`（`untagged-ui` と併せる。長文の投稿の操作名と応答の欄になる）、
//   `two-post-buttons`（投稿ボタンの候補は1つだが、ページ全体では窓の外にもう1つある）、`untagged-preview`（投稿欄に、頼んでいない画像のプレビューが付いている）
// - アカウントの取り違えの場面: `account-menu`（ホームに、アカウントの切り替えのボタン・切り替え先のメニュー項目・
//   `/account/switch` と `/logout` へのリンクを足す）、`switch-after-typing`（投稿欄に文字が入った後、プロフィールのリンクが
//   別のアカウントになる）、`post-other-author`（CreateTweet の応答の投稿者が別のアカウント）
// - S9 の `ix-extra`（`unexpected-dialog` と併せる）: ホームに、名前が本文らしい文字列 `SECRET-BODY-TEXT` の投稿（`@carol`）と
//   それを含む枠（`cellInnerDiv`）、押す点に like が来るボタン（`ixCovered`）・iframe が来るボタン（`ixOpaque`）、
//   `<user-data-dir>/fake-shift-hit.txt` ができた後に押す点へ like が来るボタン（`ixShift`）、日本語名の禁止ボタン
//   （「いいね」「ポストする」）を足す。覆いには、投稿を含む覆いの名前・閉じる系でないボタン（Continue）・閉じるボタン（Close）を足す
// - 改行と押す直前の確認の場面: `Input.dispatchKeyEvent` の Enter の `keyDown` は、フォーカスのある投稿欄へ改行を入れる
//   （`untagged-ui` では入れない）。`human-check`（どのページも `/account/access` になり、候補は無い）、
//   `post-button-shifts`（投稿ボタンの当たり判定の取り直しで、別の要素（like）が返る）、`composer-covered`（投稿欄の
//   当たり判定の取り直しで、常に like が返る）・`composer-shifts-late`（投稿欄へマウスを運んだ後だけ like が返る）
// - 途中で人間チェックへ移る場面（以後の画面は `/account/access` で候補なし）: `human-check-on-upload`（画像を選んだ後）・
//   `human-check-after-home`（ホームは正常で、次の移動（検索・プロフィール・詳細）が移る）・
//   `human-check-on-tab`（ホームの「フォロー中」のタブを押した後）・`human-check-on-scroll`（一覧を送った後）
// - `close-lingers`（`Target.closeTarget` で閉じたタブが、次の `Target.getTargets` に 1 回だけ残る）
// - 取り残し防止に、`PLUMIVOX_FAKE_CHROME_MAX_SECONDS`（既定 120 秒）で自分から終わる
// - Windows ではコンソール窓を出さない
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

const SCENARIO_ENV: &str = "PLUMIVOX_FAKE_CHROME_SCENARIO";
const OUTPUT_ENV: &str = "PLUMIVOX_BROWSER_E2E_OUTPUT_DIR";
const MAX_SECONDS_ENV: &str = "PLUMIVOX_FAKE_CHROME_MAX_SECONDS";
/// 同時に動く別の偽Chromeが、古いポートファイルの番号を引き継いでも、取り違えないようプロセスごとに変える。
fn browser_id() -> String {
    format!("fake-browser-{}", std::process::id())
}
/// `network-noise` が出す無関係な要求の数（1 要求につき 3 イベント）
const NOISE_REQUESTS: usize = 5000;
/// 記録から落とす欄名（小文字で比較）
const SECRET_KEYS: &[&str] = &[
    "headers",
    "cookie",
    "cookies",
    "postdata",
    "authorization",
    "extrahttpheaders",
];

struct Target {
    id: String,
    url: String,
}

struct State {
    user_data_dir: PathBuf,
    headless: bool,
    targets: Vec<Target>,
    next_id: u64,
    trace: Vec<Value>,
    trace_path: PathBuf,
    scenarios: Vec<String>,
    page: PageModel,
    /// `/home` へ移った回数（`following-stale` の「最初のホームだけ古い応答が出る」の基準）
    home_navs: u32,
    /// `close-lingers`: 閉じたが、次の `Target.getTargets` に 1 回だけ残るタブ
    closing: Vec<Target>,
}

/// 開いているページ（最後に使われたもの 1 つ）の模倣の状態
#[derive(Default)]
struct PageModel {
    /// `Page.navigate` で移った先のパス（移っていなければ空）
    path: String,
    composer: String,
    focused: bool,
    /// `composer-vanish`・`composer-to-compose`・`composer-to-account`: 投稿欄のクリックの後で、投稿欄と投稿ボタンが画面から消えた
    composer_gone: bool,
    attachments: usize,
    /// 画像を選んだ後に、`page_view` を返した回数（`sheet-after-upload` が、添付の完了の確認より後に覆いを出す基準）
    views_since_upload: std::cell::Cell<u32>,
    posted: bool,
    /// `button-offscreen`: 投稿ボタンを窓の中へスクロールする要求（`scrollPostButton`）を受けたか
    scrolled: bool,
    /// `bottom-bar`: 直近のスクロールの要求の余白（px。要求が無ければ 0）
    scroll_margin: f64,
    /// `hashtag-wall`: Escape を受けて、候補（と透明な壁）を閉じたか（文字を入れ直すと開き直す）
    typeahead_closed: bool,
    /// `hashtag-late-view`: 本文を入れた後の最初の Escape の時点の `views`
    escaped_at: Option<u32>,
    /// `hashtag-late-hover`: マウスを投稿ボタンの上へ運んだか
    button_hovered: bool,
    /// `unexpected-dialog` の覆いを閉じたか（`Page.navigate` で元に戻る）
    dialog_dismissed: bool,
    next_request: u64,
    bodies: HashMap<String, String>,
    /// `post-hold` で保留している応答のイベント（`fake-release.txt` ができたら出す）
    held: Vec<Value>,
    /// 保留したイベントを出すときの sessionId
    held_session: Option<Value>,
    /// `following-inflight`・`following-sort-inflight`: 切り替えの前から通信中の要求の、残りのイベント
    inflight: Vec<Value>,
    /// 読み取りの一覧（S8）
    read: ReadModel,
    /// 「フォロー中」のタブを押して選んだか
    following: bool,
    /// `following-sort-*`: 並べ替えのメニューが開いているか・メニューで最新を選んだか
    sort_open: bool,
    sort_chosen: bool,
    /// `Page.navigate` の後に `page_view` を返した回数（遅れて描画される場面の基準）
    views: std::cell::Cell<u32>,
    /// `read-dom-stale`: ホームの画面に出ている投稿と、表示が変わった後にそれを答えた回数
    dom_shown: std::cell::Cell<Option<&'static str>>,
    dom_lag: std::cell::Cell<u32>,
    /// マウスを投稿欄の上へ運んだか（`composer-shifts-late`）
    composer_hovered: bool,
    /// 人間チェックの画面へ移された（`human-check-after-home`・`human-check-on-tab`）
    human_check: bool,
}

/// 読み取りのページが読み込む一覧。続きの応答はスクロールのたびに 1 ページずつ出す
#[derive(Default)]
struct ReadModel {
    operation: &'static str,
    pages: Vec<Vec<u64>>,
    next: usize,
    /// 画面の先頭に見えている投稿の番号（0 なら一覧の始め。`read-dom-mixed`）
    shown: usize,
    /// `read-mixed-burst` の残りの投稿が描画されたか
    burst: std::cell::Cell<bool>,
    /// 切り替えの後に画面が読まれた回数（`following-next-late`）
    late_reads: std::cell::Cell<u32>,
}

/// 投稿欄・投稿ボタンの位置（ビューポート座標。クリックの判定に使う）
const COMPOSER_RECT: [f64; 4] = [100.0, 200.0, 400.0, 100.0];
const POST_BUTTON_RECT: [f64; 4] = [600.0, 200.0, 80.0, 40.0];
/// ホームのタブ（1 番目「おすすめ」・2 番目「フォロー中」）
const FOR_YOU_TAB_RECT: [f64; 4] = [100.0, 60.0, 200.0, 40.0];
const FOLLOWING_TAB_RECT: [f64; 4] = [320.0, 60.0, 200.0, 40.0];
/// 「フォロー中」の並べ替えのメニュー（1 番目「最新」・2 番目「人気」）
const SORT_LATEST_RECT: [f64; 4] = [340.0, 104.0, 180.0, 40.0];
const SORT_POPULAR_RECT: [f64; 4] = [340.0, 146.0, 180.0, 40.0];
/// `unexpected-dialog` の「Not now」ボタン（押すと覆いが閉じる）
const DIALOG_DISMISS_RECT: [f64; 4] = [500.0, 420.0, 100.0, 30.0];
/// 広告の項目を表す印（投稿 ID として使わない）
const PROMOTED: u64 = 1;
/// Bottom cursor の項目を表す印（投稿 ID として使わない）
const CURSOR: u64 = 2;
/// 応答を出さないスクロールを表す印（ページの項目が `[SILENT]` だけのとき、何も出さずに次へ進む）
const SILENT: u64 = 3;
/// この印を足した ID は、固定投稿の項目になる
const PINNED: u64 = 1 << 40;
/// この印を足した ID は、投稿 777 のリポストの項目になる
const REPOSTED: u64 = 1 << 41;
/// 値の違う Bottom cursor の項目を表す印
const CURSOR_NEXT: u64 = 4;

type Shared = Arc<Mutex<State>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(user_data_dir) = args
        .iter()
        .find_map(|a| a.strip_prefix("--user-data-dir="))
        .map(PathBuf::from)
    else {
        std::process::exit(2);
    };
    let headless = args.iter().any(|a| a.starts_with("--headless"));
    // ポートの指定が無い起動は、`--login` が開く普通の Chrome（CDP には繋がらない）
    let plain = !args
        .iter()
        .any(|a| a.starts_with("--remote-debugging-port"));
    let _ = fs::create_dir_all(&user_data_dir);
    let mut scenario = std::env::var(SCENARIO_ENV).unwrap_or_default();
    if scenario.is_empty() {
        scenario = fs::read_to_string(user_data_dir.join("fake-scenario.txt")).unwrap_or_default();
    }
    let scenarios: Vec<String> = scenario
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    // `handoff`（普通の Chrome の起動のとき）: 起動の直前に別の Chrome が同じプロファイルを使い始めたふり。
    // 先に別の偽 Chrome（印だけ持つ）を起動し、その印が付いてから自分の印を取りにいく＝取れずに終わる
    if plain && scenarios.iter().any(|s| s == "handoff") {
        spawn_profile_holder(&user_data_dir);
    }

    // `slow-mark[=ms]`（普通の Chrome の起動のとき）: 起動が遅く、使用中の印をしばらく付けない
    if plain && let Some(delay) = scenario_millis(&scenarios, "slow-mark") {
        std::thread::sleep(Duration::from_millis(delay));
    }

    // 同じプロファイルで既に動いている Chrome があれば、本物と同じく何もせず終わる
    let Some(_profile_mark) = take_profile_mark(&user_data_dir) else {
        std::process::exit(0);
    };

    let trace_path = trace_path(&user_data_dir);
    let mut trace: Vec<Value> = fs::read(&trace_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let start_url = args.iter().find(|a| !a.starts_with("--")).cloned();
    let flags: Vec<&String> = args.iter().filter(|a| a.starts_with("--")).collect();
    trace.push(json!({
        "event": "launch",
        "pid": std::process::id(),
        "headless": headless,
        "debugPort": !plain,
        "url": start_url,
        // 値を持たない引数名だけ（`--user-data-dir` の中身は残さない）
        "flags": flags.iter().map(|a| a.split('=').next().unwrap_or("")).collect::<Vec<_>>(),
    }));
    let state: Shared = Arc::new(Mutex::new(State {
        user_data_dir: user_data_dir.clone(),
        headless,
        targets: vec![Target {
            id: target_id(1),
            url: "about:blank".to_string(),
        }],
        next_id: 2,
        trace,
        trace_path,
        scenarios: scenarios.clone(),
        page: PageModel::default(),
        home_navs: 0,
        closing: Vec::new(),
    }));
    write_trace(&state.lock().expect("state"));

    let max_seconds = std::env::var(MAX_SECONDS_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(120);
    {
        let state = state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(max_seconds));
            shutdown(&state);
        });
    }

    if plain {
        // 利用者が窓を閉じるのを待つふり。`plain-exit[=ms]`（無ければ `login-flow[=ms]`）の時間の後に終わる。
        // どちらも無ければ、利用者が閉じないまま（取り残し防止の上限まで）開いている
        let delay = scenario_millis(&scenarios, "plain-exit")
            .or_else(|| scenario_millis(&scenarios, "login-flow"));
        if let Some(delay) = delay {
            std::thread::sleep(Duration::from_millis(delay));
            shutdown(&state);
        }
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    if scenarios.iter().any(|s| s == "no-debug-port") {
        // デバッグポートなしで開いている Chrome のふり。印だけ持って待つ
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    if let Some(delay) = scenario_millis(&scenarios, "closing") {
        // 閉じ終わり前の Chrome のふり。ポートファイルは残っているがポートは応答せず、印を持っている。
        // 指定の時間の後にポートファイルと印を外して終わる
        let port = {
            let unused = TcpListener::bind("127.0.0.1:0").expect("bind");
            unused.local_addr().expect("addr").port()
        };
        let _ = fs::write(
            user_data_dir.join("DevToolsActivePort"),
            format!("{port}\n/devtools/browser/{}\n", browser_id()),
        );
        std::thread::sleep(Duration::from_millis(delay));
        shutdown(&state);
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let _ = fs::write(
        user_data_dir.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/{}\n", browser_id()),
    );
    if let Some(delay) = scenario_millis(&scenarios, "slow-release") {
        // Browser.close の後、ポートを閉じてから遅れて印を外す（本物の Chrome の終了処理のふり）
        listener.set_nonblocking(true).expect("nonblocking");
        while !CLOSING.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let state = state.clone();
                    std::thread::spawn(move || handle_connection(stream, port, &state));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        drop(listener);
        std::thread::sleep(Duration::from_millis(delay));
        shutdown(&state);
    }
    for stream in listener.incoming().flatten() {
        let state = state.clone();
        std::thread::spawn(move || handle_connection(stream, port, &state));
    }
}

/// `Browser.close` を受けて、ポートを閉じ始めたか（`slow-release` の場面）
static CLOSING: AtomicBool = AtomicBool::new(false);

/// 場面 `<name>`（既定 1500 ms）または `<name>=<ミリ秒>` の時間
fn scenario_millis(scenarios: &[String], name: &str) -> Option<u64> {
    scenarios.iter().find_map(|s| {
        if s == name {
            return Some(1500);
        }
        s.strip_prefix(name)?.strip_prefix('=')?.parse().ok()
    })
}

/// 記録から params ごと落とすメソッド（Cookie・ストレージ系）
fn is_cookie_method(method: &str) -> bool {
    let lower = method.to_ascii_lowercase();
    lower.contains("cookie") || lower.starts_with("storage.")
}

fn target_id(n: u64) -> String {
    format!("{n:032X}")
}

fn trace_path(user_data_dir: &Path) -> PathBuf {
    match std::env::var_os(OUTPUT_ENV).filter(|v| !v.is_empty()) {
        Some(root) => {
            let name = user_data_dir.file_name().unwrap_or_default();
            let dir = PathBuf::from(root).join(name);
            let _ = fs::create_dir_all(&dir);
            dir.join("cdp-trace.json")
        }
        None => user_data_dir.join("cdp-trace.json"),
    }
}

/// `handoff` の場面: 印だけ持つ別の偽 Chrome を起動し、その起動の記録が出るまで待つ（10 秒で自分から終わる）
fn spawn_profile_holder(user_data_dir: &Path) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut command = std::process::Command::new(exe);
    command
        .arg(format!("--user-data-dir={}", user_data_dir.display()))
        .arg("--remote-debugging-port=0")
        .env(SCENARIO_ENV, "no-debug-port")
        .env(MAX_SECONDS_ENV, "10")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let Ok(child) = command.spawn() else {
        return;
    };
    let trace_path = trace_path(user_data_dir);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let launched = fs::read(&trace_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
            .is_some_and(|trace| {
                trace
                    .iter()
                    .any(|e| e["event"] == "launch" && e["pid"] == child.id())
            });
        if launched {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// プロファイル使用中の印。持っている間は、他の Chrome がこのプロファイルを開けない
#[cfg(windows)]
fn take_profile_mark(dir: &Path) -> Option<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Chrome の lockfile と同じ: 書き込みで開き、読み取りだけ共有する。閉じたら消える（FILE_FLAG_DELETE_ON_CLOSE）
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(1)
        .custom_flags(0x0400_0000)
        .open(dir.join("lockfile"))
        .ok()
}

#[cfg(unix)]
fn take_profile_mark(dir: &Path) -> Option<()> {
    let link = dir.join("SingletonLock");
    let target = format!("fake-host-{}", std::process::id());
    if let Ok(existing) = fs::read_link(&link) {
        let alive = existing
            .to_string_lossy()
            .rsplit_once('-')
            .and_then(|(_, pid)| pid.parse::<i32>().ok())
            // SAFETY: シグナル 0 は存在確認だけ
            .is_some_and(|pid| unsafe { libc::kill(pid, 0) } == 0);
        if alive {
            return None;
        }
        let _ = fs::remove_file(&link);
    }
    std::os::unix::fs::symlink(target, link).ok()?;
    Some(())
}

fn write_trace(state: &State) {
    if let Ok(bytes) = serde_json::to_vec_pretty(&state.trace) {
        let _ = fs::write(&state.trace_path, bytes);
    }
}

fn record(state: &mut State, entry: Value) {
    state.trace.push(entry);
    write_trace(state);
}

/// 後始末をしてプロセスを終える（`Browser.close`・時間切れ）
fn shutdown(shared: &Shared) -> ! {
    {
        // 他のスレッドが落ちて錠が毒されていても、終わる処理は進める（取り残さない）
        let mut state = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = fs::remove_file(state.user_data_dir.join("DevToolsActivePort"));
        #[cfg(unix)]
        let _ = fs::remove_file(state.user_data_dir.join("SingletonLock"));
        record(
            &mut state,
            json!({ "event": "exit", "pid": std::process::id() }),
        );
    }
    std::process::exit(0);
}

fn handle_connection(stream: TcpStream, port: u16, state: &Shared) {
    let mut head = [0u8; 32];
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let n = loop {
        match stream.peek(&mut head) {
            Ok(n) if n >= 16 => break n,
            Ok(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => return,
        }
    };
    if head[..n].starts_with(b"GET /json/version") {
        serve_version(stream, port, state);
    } else if !scenario_is(state, "refuse-websocket")
        && let Ok(ws) = tungstenite::accept(stream)
    {
        serve_cdp(ws, state);
    }
}

fn serve_version(mut stream: TcpStream, port: u16, state: &Shared) {
    // 要求の残りを読み捨てる
    let mut buf = [0u8; 2048];
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.read(&mut buf);
    let headless = state.lock().expect("state").headless;
    let body = json!({
        "Browser": product(headless),
        "Protocol-Version": "1.3",
        "User-Agent": user_agent(headless),
        "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/browser/{}", browser_id()),
    })
    .to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // `exit-after-version`: 生存確認に答えた直後に終わる Chrome のふり。後始末を先に済ませてから答える
    let exits = scenario_is(state, "exit-after-version");
    if exits {
        let dir = state.lock().expect("state").user_data_dir.clone();
        let _ = fs::remove_file(dir.join("DevToolsActivePort"));
    }
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    if exits {
        shutdown(state);
    }
}

fn scenario_is(state: &Shared, name: &str) -> bool {
    state
        .lock()
        .expect("state")
        .scenarios
        .iter()
        .any(|s| s == name)
}

fn product(headless: bool) -> &'static str {
    if headless {
        "HeadlessChrome/131.0.0.0"
    } else {
        "Chrome/131.0.0.0"
    }
}

fn user_agent(headless: bool) -> String {
    format!(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) {} Safari/537.36",
        product(headless)
    )
}

/// `post-hold` で保留しているイベントを、解除の印（`fake-release.txt`）があれば出す。送れなければ false
fn flush_held(ws: &mut WebSocket<TcpStream>, state: &Shared) -> bool {
    let events = {
        let mut state = state.lock().expect("state");
        if state.page.held.is_empty() || !state.user_data_dir.join("fake-release.txt").exists() {
            return true;
        }
        let session = state.page.held_session.clone();
        std::mem::take(&mut state.page.held)
            .into_iter()
            .map(|mut event| {
                if let Some(session) = &session {
                    event["sessionId"] = session.clone();
                }
                event
            })
            .collect::<Vec<_>>()
    };
    events
        .into_iter()
        .all(|event| ws.send(Message::text(event.to_string())).is_ok())
}

fn serve_cdp(mut ws: WebSocket<TcpStream>, state: &Shared) {
    // 保留したイベントの解除を見るため、読み取りは短い間隔で戻る
    let _ = ws
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(50)));
    loop {
        let text = match ws.read() {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(_)) => return,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if !flush_held(&mut ws, state) {
                    return;
                }
                continue;
            }
            Err(_) => return,
            Ok(_) => continue,
        };
        let Ok(command) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        let method = command["method"].as_str().unwrap_or("").to_string();
        if method == "Page.navigate" {
            let delay = scenario_millis(&state.lock().expect("state").scenarios, "slow-home");
            if let Some(delay) = delay {
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
        // `detail-probe-silent`: 「Rate limit exceeded」の確認に応答しない
        if method == "Runtime.evaluate"
            && state.lock().expect("state").has("detail-probe-silent")
            && command["params"]["expression"]
                .as_str()
                .is_some_and(|e| e.contains("rate limit exceeded"))
        {
            continue;
        }
        let (outcome, closing, events) = handle_command(state, &command, &method);
        let mut response = match outcome {
            Ok(result) => json!({ "id": command["id"], "result": result }),
            Err(message) => {
                json!({ "id": command["id"], "error": { "code": -32602, "message": message } })
            }
        };
        if let Some(session) = command.get("sessionId") {
            response["sessionId"] = session.clone();
        }
        if ws.send(Message::text(response.to_string())).is_err() {
            return;
        }
        // 応答の後にイベントを出す（呼び出し元は先に購読してからコマンドを送る）
        for mut event in events {
            if let Some(session) = command.get("sessionId") {
                event["sessionId"] = session.clone();
            }
            if ws.send(Message::text(event.to_string())).is_err() {
                return;
            }
        }
        if closing {
            let _ = ws.flush();
            let slow = scenario_millis(&state.lock().expect("state").scenarios, "slow-release");
            if slow.is_some() {
                // ポートファイルを消してポートを閉じ、印は遅れて外す（main のループが続きを行う）
                let dir = state.lock().expect("state").user_data_dir.clone();
                let _ = fs::remove_file(dir.join("DevToolsActivePort"));
                CLOSING.store(true, Ordering::SeqCst);
                return;
            }
            shutdown(state);
        }
    }
}

/// 1 コマンドを処理して記録する。戻り値は（結果か誤りの文面, Browser.close か, 応答の後に出すイベント）
fn handle_command(
    shared: &Shared,
    command: &Value,
    method: &str,
) -> (Result<Value, String>, bool, Vec<Value>) {
    let mut state = shared.lock().expect("state");
    let mut events: Vec<Value> = Vec::new();
    let params = command.get("params").cloned().unwrap_or(Value::Null);
    let seq = state.trace.len();
    record(
        &mut state,
        json!({
            "seq": seq,
            "pid": std::process::id(),
            "method": method,
            "session": command.get("sessionId").is_some(),
            // Cookie・ストレージ系は、params 自体を残さない
            "params": if is_cookie_method(method) { Value::Null } else { redact(&params) },
        }),
    );
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("");
    let outcome = match method {
        "Browser.getVersion" => Ok(json!({
            "protocolVersion": "1.3",
            "product": product(state.headless),
            "userAgent": user_agent(state.headless),
        })),
        "Target.createTarget" => {
            let id = target_id(state.next_id);
            state.next_id += 1;
            let url = text("url").to_string();
            state.targets.push(Target {
                id: id.clone(),
                url,
            });
            Ok(json!({ "targetId": id }))
        }
        "Target.attachToTarget" => {
            let wanted = text("targetId");
            if state.targets.iter().any(|t| t.id == wanted) {
                Ok(json!({ "sessionId": format!("SESSION-{wanted}") }))
            } else {
                Err("No target with given id found".to_string())
            }
        }
        "Target.getTargets" => {
            let closing = std::mem::take(&mut state.closing);
            Ok(json!({
                "targetInfos": state.targets.iter().chain(&closing).map(|t| json!({
                    "targetId": t.id,
                    "type": "page",
                    "title": "",
                    "url": t.url,
                    "attached": false,
                    "canAccessOpener": false,
                })).collect::<Vec<_>>()
            }))
        }
        "Target.getTargetInfo" => match state.targets.iter().find(|t| t.id == text("targetId")) {
            Some(t) => Ok(json!({ "targetInfo": {
                    "targetId": t.id, "type": "page", "title": "", "url": t.url,
                    "attached": true, "canAccessOpener": false,
                } })),
            None => Err("No target with given id found".to_string()),
        },
        "Target.closeTarget" => {
            let wanted = text("targetId").to_string();
            let before = state.targets.len();
            if state.has("close-lingers")
                && let Some(at) = state.targets.iter().position(|t| t.id == wanted)
            {
                let target = state.targets.remove(at);
                state.closing.push(target);
            }
            state.targets.retain(|t| t.id != wanted);
            Ok(json!({ "success": state.targets.len() != before }))
        }
        "Page.navigate" => {
            let mut url = text("url").to_string();
            // `human-check-after-home`: ホームを開いた後の、ほかのページへの移動は人間チェックの画面になる
            let redirected = state.has("human-check-after-home")
                && state.home_navs > 0
                && path_of(&url) != "/home";
            if redirected {
                url = "https://x.com/account/access".to_string();
            }
            let session_target = command["sessionId"]
                .as_str()
                .and_then(|s| s.strip_prefix("SESSION-"))
                .map(str::to_string);
            if let Some(id) = session_target
                && let Some(target) = state.targets.iter_mut().find(|t| t.id == id)
            {
                target.url = url.clone();
            }
            state.page = PageModel {
                path: path_of(&url),
                next_request: state.page.next_request,
                bodies: std::mem::take(&mut state.page.bodies),
                human_check: redirected,
                ..PageModel::default()
            };
            // `detail-noload-503`: 投稿 503 のページは読み込みが終わらない
            if !(state.has("detail-noload-503") && state.page.path == "/i/status/503") {
                events.push(
                    json!({ "method": "Page.loadEventFired", "params": { "timestamp": 1.0 } }),
                );
            }
            events.extend(open_read_page(&mut state, &url));
            if state.has("read-stale-loader") {
                Ok(json!({ "frameId": "frame-1", "loaderId": "loader-new" }))
            } else {
                Ok(json!({ "frameId": "frame-1" }))
            }
        }
        "Runtime.evaluate" => {
            let expression = text("expression");
            if expression.contains("window.scrollY <= 0") {
                // 画面が一覧の始めにあるか
                let value = state.page.read.shown == 0;
                Ok(json!({ "result": { "type": "boolean", "value": value } }))
            } else if expression.contains("scrollTo") {
                // 最下部へ送ると、画面には一覧の終わりの方が見える
                if state.has("read-dom-mixed") {
                    state.page.read.shown = 4;
                }
                // スクロール: 一覧の続きの応答を 1 ページ出す
                if state.has("human-check-on-scroll") {
                    state.page.path = "/account/access".to_string();
                    state.page.human_check = true;
                } else {
                    events = next_read_page(&mut state);
                }
                Ok(json!({ "result": { "type": "undefined" } }))
            } else if expression.contains("rate limit exceeded") {
                // 「Rate limit exceeded」の画面か
                let shown = state.has("read-rate-screen");
                Ok(json!({ "result": { "type": "boolean", "value": shown } }))
            } else if expression.contains("AppTabBar_Profile_Link") {
                // `--login` が本人確認に使う、プロフィールのリンクの href
                let shown = state.shown_user();
                Ok(json!({ "result": { "type": "string", "value": format!("/{shown}") } }))
            } else if expression.contains("fileInput") {
                if state.has("file-input-missing") {
                    // 投稿欄の中の fileInput がちょうど 1 つではない: 式は null を返す
                    Ok(json!({ "result": { "type": "object", "subtype": "null", "value": null } }))
                } else {
                    Ok(json!({ "result": { "type": "object", "objectId": "file-input" } }))
                }
            } else if expression.contains("querySelectorAll(\"article\")") {
                // DOM 方式の本文の読み取り。`read-dom` は、投稿ではない article（候補には出ない）を先頭に足す
                let value = dom_contents(&state);
                advance_dom(&state);
                Ok(json!({ "result": { "type": "object", "value": value } }))
            } else if expression == "document" {
                Ok(json!({ "result": { "type": "object", "objectId": "document-1" } }))
            } else {
                Ok(json!({ "result": { "type": "undefined" } }))
            }
        }
        "Runtime.callFunctionOn" => 'call: {
            // `button-offscreen`: 投稿ボタンが窓の外にあり、`scrollPostButton` の要求を受けるとスクロールされて見える。
            // `button-stuck` を足すと、要求を受けてもスクロールされず、窓の外のまま（時間切れの理由の試験用）
            let scroll = params["arguments"][0]["value"]["scrollPostButton"] == true;
            // `<user-data-dir>/fake-no-scroll.txt` ができた後に `scrollPostButton` を受けたら失敗にする
            // （汎用操作の経路がスクロールを求めない、という退行の検出用）
            if scroll && state.user_data_dir.join("fake-no-scroll.txt").exists() {
                break 'call Err("scrollPostButton was requested where it must not be".to_string());
            }
            // 当たり判定の取り直し（`probe`）は収集ではないので、スクロールの位置を変えない
            if params["arguments"][0]["value"]["probe"].is_null()
                && state.has("button-offscreen")
                && !state.has("button-stuck")
            {
                if state.has("button-rescroll") {
                    // `button-rescroll`: スクロールは、要求した呼び出しの間だけ有効。次に求めない収集では元の位置へ戻る
                    state.page.scrolled = scroll;
                } else if scroll {
                    state.page.scrolled = true;
                }
            }
            // `bottom-bar`: 窓（高さ 800）の下端 100px に固定のバー（`BottomBar`）があり、投稿ボタンが余白なしで下端へ
            // 寄ると覆われる。`scrollMargin`（余白）が 100 以上のスクロールの要求を受けた後だけ覆われない
            // （`button-stuck` なら要求を無視する）
            if scroll && !state.has("button-stuck") {
                state.page.scroll_margin = params["arguments"][0]["value"]["scrollMargin"]
                    .as_f64()
                    .unwrap_or(0.0);
            }
            let mut view = page_view(&state);
            if scroll && state.has("bottom-bar") && !state.has("button-offscreen") {
                let bottom = 800.0 - state.page.scroll_margin;
                view["postButtons"] = json!([{ "top": bottom - 40.0, "bottom": bottom }]);
            }
            if scroll && state.has("button-offscreen") {
                let (top, bottom) = if state.page.scrolled {
                    (
                        POST_BUTTON_RECT[1],
                        POST_BUTTON_RECT[1] + POST_BUTTON_RECT[3],
                    )
                } else {
                    (1100.0, 1140.0)
                };
                view["postButtons"] = json!([{ "top": top, "bottom": bottom }]);
            }
            if scroll && state.has("two-post-buttons") {
                view["postButtons"] =
                    json!([{ "top": 200.0, "bottom": 240.0 }, { "top": 1100.0, "bottom": 1140.0 }]);
            }
            let probe = params["arguments"][0]["value"]["probe"].clone();
            let value = if probe.is_object() {
                // 押す直前の当たり判定の取り直し: その点を含む候補（無ければ null）
                let (x, y) = (
                    probe["x"].as_f64().unwrap_or(-1.0),
                    probe["y"].as_f64().unwrap_or(-1.0),
                );
                let found = view["candidates"]
                    .as_array()
                    .and_then(|list| list.iter().rev().find(|c| contains_point(c, x, y)));
                // `ix-extra` の `ixShift`: `<user-data-dir>/fake-shift-hit.txt` ができた後は、押す点に別の要素（like）が来る
                let shifted = state.user_data_dir.join("fake-shift-hit.txt").exists();
                let hit = match found {
                    Some(c) if shifted && c["testid"] == "ixShift" => like_hit(),
                    // 遅れて開いた候補の壁が、押す点を覆う
                    Some(c) if c["testid"] == "tweetButtonInline" && suggestions_open(&state) => {
                        like_hit()
                    }
                    Some(c)
                        if state.has("post-button-shifts")
                            && c["testid"] == "tweetButtonInline" =>
                    {
                        like_hit()
                    }
                    Some(c)
                        if c["testid"] == "tweetTextarea_0"
                            && (state.has("composer-covered")
                                || (state.has("composer-shifts-late")
                                    && state.page.composer_hovered)) =>
                    {
                        like_hit()
                    }
                    Some(c) => c["hitTarget"].clone(),
                    None => Value::Null,
                };
                json!({ "v": 1, "hitTarget": hit })
            } else {
                view
            };
            Ok(json!({ "result": { "value": value } }))
        }
        "Input.insertText" => {
            if state.page.focused {
                state.page.composer.push_str(text("text"));
                state.page.typeahead_closed = false;
            }
            Ok(json!({}))
        }
        "Input.dispatchMouseEvent" => {
            if text("type") == "mouseMoved"
                && inside(
                    COMPOSER_RECT,
                    params["x"].as_f64().unwrap_or(-1.0),
                    params["y"].as_f64().unwrap_or(-1.0),
                )
            {
                state.page.composer_hovered = true;
            }
            if text("type") == "mouseMoved"
                && inside(
                    POST_BUTTON_RECT,
                    params["x"].as_f64().unwrap_or(-1.0),
                    params["y"].as_f64().unwrap_or(-1.0),
                )
            {
                state.page.button_hovered = true;
            }
            if text("type") == "mousePressed" {
                let x = params["x"].as_f64().unwrap_or(-1.0);
                let y = params["y"].as_f64().unwrap_or(-1.0);
                if inside(COMPOSER_RECT, x, y) {
                    state.page.focused = true;
                    // クリックの後に投稿欄が消える場面（`/home` のまま・`/compose/post`・`/account/access` へ移る）
                    let moved = if state.has("composer-to-status") {
                        Some("/alice/status/1234567890123456789")
                    } else if state.has("composer-to-compose") {
                        Some("/compose/post")
                    } else if state.has("composer-to-account") {
                        Some("/account/access")
                    } else {
                        None
                    };
                    if let Some(path) = moved {
                        state.page.path = path.to_string();
                    }
                    if moved.is_some() || state.has("composer-vanish") {
                        state.page.composer_gone = true;
                    }
                }
                if dialog_shown(&state) && inside(DIALOG_DISMISS_RECT, x, y) {
                    state.page.dialog_dismissed = true;
                }
                if inside(POST_BUTTON_RECT, x, y) {
                    events = click_post_button(&mut state);
                    state.page.held_session = command.get("sessionId").cloned();
                }
                if state.page.sort_open && inside(SORT_LATEST_RECT, x, y) {
                    state.page.sort_open = false;
                    state.page.sort_chosen = true;
                    events = open_following(&mut state);
                }
                if state.page.path == "/home"
                    && inside(FOLLOWING_TAB_RECT, x, y)
                    && !state.has("following-stale-broken")
                {
                    if state.has("human-check-on-tab") {
                        state.page.path = "/account/access".to_string();
                        state.page.human_check = true;
                    } else if has_sort_menu(&state) && following_shown(&state) {
                        // 選ばれているタブをもう一度押すと、読み込まずにメニューが開く
                        state.page.sort_open = !state.has("following-sort-stuck");
                        if state.has("following-sort-inflight") {
                            events = start_inflight(&mut state);
                        }
                    } else {
                        state.page.following = true;
                        events = open_following(&mut state);
                    }
                }
            }
            Ok(json!({}))
        }
        "Input.dispatchKeyEvent" => {
            if text("key") == "Enter"
                && text("type") == "keyDown"
                && state.page.focused
                && !state.has("untagged-ui")
            {
                // 候補が開いている間の Enter は、改行ではなく候補の選択になる
                let picked = suggestions_open(&state);
                state
                    .page
                    .composer
                    .push_str(if picked { "Picked " } else { "\n" });
                state.page.typeahead_closed = false;
            }
            // Escape は覆いを閉じる
            if text("key") == "Escape" && text("type") == "rawKeyDown" {
                state.page.dialog_dismissed = true;
                state.page.sort_open = false;
                if !state.page.composer.is_empty() && state.page.escaped_at.is_none() {
                    state.page.escaped_at = Some(state.page.views.get());
                }
                // 開く前の候補は、Escape では閉じない（後から開く）
                let not_yet = late_suggestions(&state) == Some(false);
                if !state.has("hashtag-wall-stuck") && !not_yet {
                    state.page.typeahead_closed = true;
                }
            }
            Ok(json!({}))
        }
        "Page.navigateToHistoryEntry" => {
            // 履歴の1つ前（`back-status` なら個別投稿ページ）へ移る。画面の中身（ダイアログの閉じた印など）はそのまま
            if params["entryId"] == 11 {
                let url = state.previous_url();
                state.page.path = path_of(&url);
            }
            Ok(json!({}))
        }
        "Page.getNavigationHistory" => {
            let previous = state.previous_url();
            Ok(json!({
                "currentIndex": 1,
                "entries": [
                    { "id": 11, "url": previous },
                    { "id": 12, "url": "https://x.com/home" },
                ],
            }))
        }
        "DOM.setFileInputFiles" => {
            if text("objectId") != "file-input" {
                Err("Could not find node with given id".to_string())
            } else {
                let files: Vec<&str> = params["files"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let sizes: Vec<u64> = files
                    .iter()
                    .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
                    .collect();
                // 選ばれた順に、中身の SHA-256（元のファイルとの一致を試験が確かめる）
                let hashes: Vec<String> = files
                    .iter()
                    .filter_map(|p| fs::read(p).ok())
                    .map(|bytes| {
                        use sha2::Digest;
                        hex::encode(sha2::Sha256::digest(&bytes))
                    })
                    .collect();
                record(
                    &mut state,
                    json!({ "event": "files", "count": files.len(), "existing": sizes.len(), "sizes": sizes, "hashes": hashes }),
                );
                let video = files.iter().any(|p| p.ends_with(".mp4"));
                events = upload_images(&mut state, files.len(), video);
                Ok(json!({}))
            }
        }
        "Network.getResponseBody" => match state.page.bodies.get(text("requestId")) {
            Some(body) => Ok(json!({ "body": body, "base64Encoded": false })),
            None => Err("No resource with given identifier found".to_string()),
        },
        _ => Ok(json!({})),
    };
    (outcome, method == "Browser.close", events)
}

fn inside(rect: [f64; 4], x: f64, y: f64) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn path_of(url: &str) -> String {
    url.strip_prefix("https://x.com")
        .map(|rest| rest.split(['?', '#']).next().unwrap_or("/").to_string())
        .unwrap_or_default()
}

impl State {
    fn has(&self, name: &str) -> bool {
        self.scenarios.iter().any(|s| s == name)
    }

    fn user(&self) -> String {
        self.scenarios
            .iter()
            .find_map(|s| s.strip_prefix("user="))
            .unwrap_or("alice")
            .to_string()
    }

    /// 画面のプロフィールのリンクに出るユーザー名。`account-mismatch` の場面、または
    /// `<user-data-dir>/fake-switch-account.txt` ができた後（呼び出しの間にアカウントが切り替わったふり）は別のアカウント
    fn shown_user(&self) -> String {
        if self.has("account-mismatch")
            || (self.has("switch-after-typing") && !self.page.composer.is_empty())
            || self.user_data_dir.join("fake-switch-account.txt").exists()
        {
            "someone_else".to_string()
        } else {
            self.user()
        }
    }

    /// 履歴の1つ前の URL（`back-offsite` は外部サイト、`back-status` は個別投稿ページ）
    fn previous_url(&self) -> String {
        if self.has("back-offsite") {
            "https://example.com/".to_string()
        } else if self.has("back-status") {
            format!("https://x.com/{}/status/123", self.user())
        } else {
            "https://x.com/home".to_string()
        }
    }

    /// 画面に出す添付の数。`<user-data-dir>/fake-extra-attachments.txt` の数だけ、勝手に付いている添付を足す
    fn extra_attachments(&self) -> usize {
        fs::read_to_string(self.user_data_dir.join("fake-extra-attachments.txt"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// 候補の矩形が点 (x, y) を含むか
fn contains_point(c: &Value, x: f64, y: f64) -> bool {
    let r = |k: &str| c["rect"][k].as_f64().unwrap_or(0.0);
    x >= r("x") && x <= r("x") + r("w") && y >= r("y") && y <= r("y") + r("h")
}

/// 候補 1 つの共通の欄（描画されていて、最前面にある）
fn element(idx: usize, tag: &str, testid: &str, role: &str, rect: [f64; 4]) -> Value {
    json!({
        "idx": idx, "tag": tag, "testid": testid, "role": role, "name": "",
        "visible": true, "hit": true,
        "rect": { "x": rect[0], "y": rect[1], "w": rect[2], "h": rect[3] },
        "center": { "x": rect[0] + rect[2] / 2.0, "y": rect[1] + rect[3] / 2.0 },
    })
}

/// `hashtag-wall` の場面で、本文が #… で終わり、候補が開いているか
fn suggestions_open(state: &State) -> bool {
    let page = &state.page;
    let tag_end = page
        .composer
        .rsplit(char::is_whitespace)
        .next()
        .is_some_and(|w| w.starts_with('#') && w.len() > 1);
    let wall = late_suggestions(state)
        .unwrap_or_else(|| state.has("hashtag-wall") || state.has("hashtag-wall-stuck"));
    wall && tag_end && !page.typeahead_closed
}

/// 候補が遅れて開く場面で、もう開く時点に達したか（その場面でなければ `None`）。
/// `hashtag-late-view=N` は最初の Escape の後の N 回目の収集から、`hashtag-late-hover` はマウスを投稿ボタンへ運んだ後
fn late_suggestions(state: &State) -> Option<bool> {
    let page = &state.page;
    if state.has("hashtag-late-hover") {
        return Some(page.button_hovered);
    }
    let after = scenario_millis(&state.scenarios, "hashtag-late-view")?;
    Some(
        page.escaped_at
            .is_some_and(|at| u64::from(page.views.get().saturating_sub(at)) >= after),
    )
}

/// HTML に埋め込まれた最初のページを読めず、続きのページの応答が先に届く場面か
fn first_page_lost(state: &State) -> bool {
    ["read-first-lost", "read-first-changed"]
        .iter()
        .any(|scene| state.has(scene))
}

/// `following-next-post` の画面が「フォロー中」に変わったか（`following-next-late` では、切り替えの後 4 回読まれるまで前のまま）
fn new_following_drawn(state: &State) -> bool {
    let late = state.has("following-next-late") && state.page.read.late_reads.get() < 4;
    following_shown(state) && !late
}

/// DOM 方式の場面で画面に出る投稿の ID（`read-dom` は一覧に 700、`detail-dom-late` は 3 回目の収集から開いた投稿）
fn dom_posts(state: &State) -> Vec<String> {
    let detail = state.page.path.strip_prefix("/i/status/");
    // `following-next-post`: 「フォロー中」へ切り替えると画面が変わる
    if state.has("following-next-post") {
        let shown: &[&str] = if new_following_drawn(state) {
            &["900", "899"]
        } else {
            // `following-next-late` では、900 が広告として出ている
            &["600", "900"]
        };
        return shown.iter().map(|id| (*id).to_string()).collect();
    }
    // `read-post-ad`・`read-post-repost`: 画面の先頭が、印の無い広告・リポストの元の投稿
    if state.has("read-post-ad") {
        return vec!["5000".to_string(), "900".to_string()];
    }
    if state.has("read-post-pinned") {
        return vec!["850".to_string(), "900".to_string()];
    }
    if state.has("read-post-repost") || state.has("read-first-repost") {
        return vec!["777".to_string(), "899".to_string()];
    }
    if state.has("read-dom-mixed") || first_page_lost(state) && detail.is_none() {
        // 一覧の始めなら 900・899、一番下なら 896・895 が見える
        let top = 900 - state.page.read.shown;
        if state.has("read-mixed-burst") && !state.page.read.burst.get() {
            return vec![top.to_string()];
        }
        if state.has("read-dom-promoted") {
            return vec!["555".to_string(), top.to_string(), (top - 1).to_string()];
        }
        return vec![top.to_string(), (top - 1).to_string()];
    }
    if state.has("read-dom") {
        let shown = state.page.dom_shown.get();
        return vec![shown.unwrap_or_else(|| dom_target(state)).to_string()];
    }
    detail
        .filter(|_| state.has("detail-dom-late") && state.page.views.get() >= 3)
        .map(str::to_string)
        .into_iter()
        .collect()
}

/// `read-dom` の画面に、描画が終われば出る投稿。`read-dom-stale` のホームは「おすすめ」600・人気順 650・最新 700
fn dom_target(state: &State) -> &'static str {
    let lags = state.has("read-dom-stale") || state.has("read-dom-stuck");
    if !lags || state.page.path != "/home" {
        "700"
    } else if !following_shown(state) {
        "600"
    } else if has_sort_menu(state) && !sorted_by_latest(state) {
        "650"
    } else {
        "700"
    }
}

/// `read-dom-stale` の描画の遅れ: 表示を切り替えた後も、2 回読まれるまで前の投稿のまま（`read-dom-stuck` なら最後まで）
fn advance_dom(state: &State) {
    let page = &state.page;
    let target = dom_target(state);
    if page.dom_shown.get().is_none_or(|shown| shown == target) {
        page.dom_shown.set(Some(target));
        page.dom_lag.set(0);
    } else if !state.has("read-dom-stuck") {
        page.dom_lag.set(page.dom_lag.get() + 1);
        if page.dom_lag.get() >= 2 {
            page.dom_shown.set(Some(target));
            page.dom_lag.set(0);
        }
    }
}

/// DOM 方式の本文の読み取りの戻り値
fn dom_contents(state: &State) -> Value {
    let article =
        |path: String, text: &str| json!({ "nested": false, "links": [path], "text": text });
    let mut out = Vec::new();
    // 投稿ではない article（status へのリンクが無い）
    if state.has("read-dom") && !state.has("read-dom-mixed") {
        out.push(json!({ "nested": false, "links": [], "text": "off screen text" }));
    }
    for (i, id) in dom_posts(state).into_iter().enumerate() {
        let mut shown = article(format!("/carol/status/{id}"), "window text");
        // `read-dom-promoted`: 先頭は広告。印は最初に読まれたときだけ付いている
        let first = !state.page.read.burst.get();
        let old_ad = state.has("following-next-late") && !new_following_drawn(state) && id == "900";
        shown["ad"] = json!(state.has("read-dom-promoted") && i == 0 && first || old_ad);
        out.push(shown);
    }
    let reads = &state.page.read.late_reads;
    reads.set(reads.get() + 1);
    // `read-mixed-burst`: 1 回読んだ後に、残りの投稿が描画される。`read-dom-promoted`: 広告の印が外れる
    state.page.read.burst.set(true);
    Value::Array(out)
}

/// `page_script.js` の戻り値の形（`{v:1, page, candidates}`）で、場面に応じた画面を返す
fn page_view(state: &State) -> Value {
    let checked_on_upload = state.has("human-check-on-upload") && state.page.attachments > 0;
    if state.has("human-check") || state.page.human_check || checked_on_upload {
        return json!({
            "v": 1,
            "page": { "host": "x.com", "path": "/account/access", "width": 1280, "height": 800, "ready": "complete" },
            "truncated": false,
            "candidates": [],
        });
    }
    let page = &state.page;
    page.views.set(page.views.get() + 1);
    let mut candidates: Vec<Value> = Vec::new();
    let signed_out = state.has("login-wall");
    let path = if signed_out {
        "/i/flow/login".to_string()
    } else if let Ok(moved) = fs::read_to_string(state.user_data_dir.join("fake-path.txt")) {
        // 呼び出しの間に X が別の画面へ移したふり
        moved.trim().to_string()
    } else if page.path.is_empty() {
        "/".to_string()
    } else {
        page.path.clone()
    };
    if signed_out {
        candidates.push(element(
            0,
            "a",
            "loginButton",
            "link",
            [100.0, 100.0, 80.0, 30.0],
        ));
    } else {
        let shown_user = state.shown_user();
        let mut profile = element(
            0,
            "a",
            "AppTabBar_Profile_Link",
            "link",
            [10.0, 300.0, 40.0, 40.0],
        );
        profile["hrefPath"] = json!(format!("/{shown_user}"));
        // `no-profile-link`: プロフィールのリンクもログインの印も出ない画面（判定が付かないまま）
        if !state.has("no-profile-link") {
            candidates.push(profile);
        }
        // `read-top-hidden`: 広告（5000）を除く先頭の投稿が窓の外にあり、候補に入らない（本文の一覧には入る）
        let mut hidden = state.has("read-top-hidden");
        for (i, id) in dom_posts(state).into_iter().enumerate() {
            if hidden && id != "5000" {
                hidden = false;
                continue;
            }
            let top = 300.0 + 100.0 * i as f64;
            let mut article = element(
                candidates.len(),
                "article",
                "",
                "",
                [100.0, top, 400.0, 100.0],
            );
            article["author"] = json!("@carol");
            candidates.push(article);
            let mut link = element(
                candidates.len(),
                "a",
                "",
                "link",
                [110.0, top + 10.0, 40.0, 20.0],
            );
            link["inArticle"] = json!(true);
            link["hrefPath"] = json!(format!("/carol/status/{id}"));
            candidates.push(link);
        }
        // `following-tabs-late`: ホームのタブは 2 回目の収集から出る
        if page.path == "/home" && !(state.has("following-tabs-late") && page.views.get() < 2) {
            // ホームのタブ（1 番目が選ばれている「おすすめ」、2 番目が「フォロー中」）
            let following = following_shown(state);
            for (rect, selected) in [
                (FOR_YOU_TAB_RECT, !following),
                (FOLLOWING_TAB_RECT, following),
            ] {
                let mut tab = element(candidates.len(), "div", "", "tab", rect);
                tab["selected"] = json!(selected);
                // `following-sort-late`: メニューの印は 3 回目の収集から付く
                if has_sort_menu(state)
                    && !(state.has("following-sort-late") && page.views.get() < 3)
                {
                    tab["expanded"] = json!(selected && page.sort_open);
                }
                candidates.push(tab);
            }
            if page.sort_open {
                let latest = sorted_by_latest(state);
                for (rect, checked) in [(SORT_LATEST_RECT, latest), (SORT_POPULAR_RECT, !latest)] {
                    let mut item = element(candidates.len(), "div", "", "menuitemradio", rect);
                    item["checked"] = json!(checked);
                    candidates.push(item);
                }
            }
        }
        let composer_tag = if state.has("untagged-ui") {
            "textarea"
        } else {
            "div"
        };
        let mut composer = element(1, composer_tag, "tweetTextarea_0", "textbox", COMPOSER_RECT);
        composer["value"] = json!(page.composer);
        composer["valueLength"] = json!(page.composer.chars().count());
        composer["focused"] = json!(page.focused);
        composer["inComposer"] = json!(true);
        if !page.composer_gone {
            candidates.push(composer);
        }
        let mut button = element(2, "button", "tweetButtonInline", "button", POST_BUTTON_RECT);
        button["inComposer"] = json!(true);
        button["disabled"] = json!(page.composer.trim().is_empty());
        // `button-offscreen`: スクロールされるまで、投稿ボタンは窓の外にあって候補に出ない
        // `hashtag-wall`（`hashtag-wall-stuck` は Escape で閉じない）: 本文が #… で終わると、候補（listbox・typeaheadResult）と、
        // 外側クリック用の透明な全画面の要素（testid・role 無し。position:fixed）が出て、投稿ボタンを覆う
        if suggestions_open(state) {
            button["hit"] = json!(false);
            button["coveredBy"] = json!({ "tag": "div", "testid": "", "role": "" });
            let mut listbox = element(
                candidates.len(),
                "div",
                "",
                "listbox",
                [100.0, 300.0, 300.0, 100.0],
            );
            listbox["inComposer"] = json!(false);
            candidates.push(listbox);
            let mut result = element(
                candidates.len(),
                "div",
                "typeaheadResult",
                "",
                [100.0, 300.0, 300.0, 30.0],
            );
            result["inComposer"] = json!(false);
            candidates.push(result);
        }
        if state.has("bottom-bar") && page.scroll_margin < 100.0 {
            button["hit"] = json!(false);
            button["coveredBy"] = json!({ "tag": "div", "testid": "BottomBar", "role": "" });
        }
        if (!state.has("button-offscreen") || page.scrolled) && !page.composer_gone {
            candidates.push(button);
        }
        if page.attachments > 0 {
            page.views_since_upload
                .set(page.views_since_upload.get() + 1);
        }
        // 本物の X の形: 入れ物（`attachments`）の中に、画像 1 枚ごとの `role="group"` の枠と、
        // testid の無い取り消しボタンが並ぶ（`removeMedia` の testid は無い）
        let tiles = page.attachments + state.extra_attachments();
        if tiles > 0 {
            let mut box_ = element(
                candidates.len(),
                "div",
                "attachments",
                "",
                [100.0, 300.0, 400.0, 200.0],
            );
            box_["inComposer"] = json!(true);
            // page_script.js の `closest` は要素自身も含むので、入れ物自身も true
            box_["inAttachments"] = json!(true);
            candidates.push(box_);
        }
        // `untagged-preview`: testid の無い画面の投稿欄に、頼んでいない画像のプレビューが付いている（`page_script.js` が
        // プレビュー自身に `attachments` を付けて返す形）
        if state.has("untagged-preview") {
            let mut preview = element(
                candidates.len(),
                "img",
                "attachments",
                "img",
                [100.0, 300.0, 100.0, 100.0],
            );
            preview["inComposer"] = json!(true);
            preview["inAttachments"] = json!(true);
            candidates.push(preview);
        }
        // `attachments-outside`: 投稿欄の外（タイムラインの投稿など）にも、入れ物と画像の枠がある
        if state.has("attachments-outside") {
            for (testid, role) in [("attachments", ""), ("", "group"), ("", "group")] {
                let mut outside = element(
                    candidates.len(),
                    "div",
                    testid,
                    role,
                    [600.0, 300.0, 180.0, 180.0],
                );
                outside["inAttachments"] = json!(true);
                candidates.push(outside);
            }
        }
        for _ in 0..tiles {
            let mut tile = element(
                candidates.len(),
                "div",
                "",
                "group",
                [110.0, 310.0, 180.0, 180.0],
            );
            tile["inComposer"] = json!(true);
            tile["inAttachments"] = json!(true);
            candidates.push(tile);
            let mut remove = element(
                candidates.len(),
                "button",
                "",
                "button",
                [120.0, 320.0, 20.0, 20.0],
            );
            remove["name"] = json!("Remove media");
            remove["inComposer"] = json!(true);
            remove["inAttachments"] = json!(true);
            candidates.push(remove);
        }
        if state.has("ix-extra") {
            candidates.extend(ix_elements(candidates.len()));
        }
        if state.has("account-menu") {
            candidates.extend(account_menu_elements(candidates.len()));
        }
        if dialog_shown(state) {
            candidates.extend(dialog_elements(candidates.len(), state.has("ix-extra")));
        }
        // `sheet-after-upload`: 添付が終わって（画面を 2 回返した後に）から覆いが出る。
        // 添付の完了の確認は通り、クリックの前の最終確認で止まる
        let late_sheet = state.has("sheet-after-upload") && page.views_since_upload.get() >= 2;
        if state.has("boost-sheet") || late_sheet {
            let mut sheet = element(
                candidates.len(),
                "div",
                "sheetDialog",
                "dialog",
                [300.0, 100.0, 500.0, 400.0],
            );
            sheet["inDialog"] = json!(true);
            sheet["inSheet"] = json!(true);
            candidates.push(sheet);
        }
        if page.posted && state.has("post-toast-only") {
            let mut toast = element(
                candidates.len(),
                "a",
                "",
                "link",
                [400.0, 700.0, 100.0, 20.0],
            );
            toast["hrefPath"] = json!(format!("/{}/status/777", state.user()));
            toast["inAlert"] = json!(true);
            candidates.push(toast);
        }
    }
    // 偽の画面には重なる要素が無いので、押す点で当たる要素は候補自身（本物の page_script.js の `hitTarget` の形）
    for c in &mut candidates {
        c["hitTarget"] = json!({
            "tag": c["tag"], "testid": c["testid"], "role": c["role"], "name": c["name"],
            "inArticle": c["inArticle"].as_bool().unwrap_or(false),
            "hrefHost": c.get("hrefHost").cloned().unwrap_or(Value::Null),
            "hrefPath": c.get("hrefPath").cloned().unwrap_or(Value::Null),
            "inDialog": c["inDialog"].as_bool().unwrap_or(false),
            "inSheet": c["inSheet"].as_bool().unwrap_or(false),
            "opaque": false,
        });
        // `ix-extra`: 押す点に別の要素・読めない要素（iframe）が来る候補
        match c["testid"].as_str() {
            Some("ixCovered") => c["hitTarget"] = like_hit(),
            Some("ixOpaque") => {
                c["hitTarget"]["tag"] = json!("iframe");
                c["hitTarget"]["opaque"] = json!(true);
            }
            _ => {}
        }
    }
    json!({
        "v": 1,
        "page": { "host": "x.com", "path": path, "width": 1280, "height": 800, "ready": "complete" },
        "truncated": false,
        "candidates": candidates,
    })
}

/// `unexpected-dialog`: 閉じていない覆い（「Not now」で閉じられる）が出ているか
fn dialog_shown(state: &State) -> bool {
    // `dialog-once` は、最初のホームの読み込みのタブだけに出す（その後の投稿は覆いなしで進む）
    let wanted =
        state.has("unexpected-dialog") || (state.has("dialog-once") && state.home_navs == 1);
    wanted && !state.page.dialog_dismissed && !state.has("login-wall")
}

/// 押す点に当たる、記事の外の like ボタン
fn like_hit() -> Value {
    json!({
        "tag": "button", "testid": "like", "role": "button", "name": "Like",
        "inArticle": false, "hrefHost": null, "hrefPath": null,
        "inDialog": false, "inSheet": false, "opaque": false,
    })
}

/// `ix-extra` の要素: 投稿（本文らしい文字列を名前に持つ）・投稿を含む枠・当たり判定が別の要素や iframe になるボタン・
/// 当たり判定が後で変わるボタン・日本語名の禁止ボタン
fn ix_elements(start: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut push = |tag: &str, testid: &str, role: &str, name: &str, rect: [f64; 4]| -> usize {
        let mut e = element(start + out.len(), tag, testid, role, rect);
        e["name"] = json!(name);
        out.push(e);
        out.len() - 1
    };
    let cell = push(
        "div",
        "cellInnerDiv",
        "",
        "SECRET-BODY-TEXT cell",
        [100.0, 480.0, 600.0, 200.0],
    );
    let article = push(
        "article",
        "tweet",
        "article",
        "SECRET-BODY-TEXT article",
        [100.0, 500.0, 500.0, 150.0],
    );
    push(
        "button",
        "ixCovered",
        "button",
        "Details",
        [700.0, 500.0, 100.0, 30.0],
    );
    push(
        "button",
        "ixOpaque",
        "button",
        "Frame",
        [700.0, 540.0, 100.0, 30.0],
    );
    push(
        "button",
        "ixShift",
        "button",
        "Shifting",
        [700.0, 580.0, 100.0, 30.0],
    );
    push(
        "button",
        "ixJaLike",
        "button",
        "いいね",
        [820.0, 500.0, 100.0, 30.0],
    );
    push(
        "button",
        "ixJaPost",
        "button",
        "ポストする",
        [820.0, 540.0, 100.0, 30.0],
    );
    out[cell]["containsArticle"] = json!(true);
    out[article]["author"] = json!("@carol");
    out
}

/// `account-menu` の要素: アカウントの切り替えのボタン・切り替え先の項目（メニューの項目）・`/account/switch` へのリンク・
/// ログアウトのリンク（AI の汎用操作で押させない）
fn account_menu_elements(start: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut push = |tag: &str, testid: &str, role: &str, name: &str, rect: [f64; 4]| -> usize {
        let mut e = element(start + out.len(), tag, testid, role, rect);
        e["name"] = json!(name);
        out.push(e);
        out.len() - 1
    };
    push(
        "button",
        "SideNav_AccountSwitcher_Button",
        "button",
        "Account menu",
        [10.0, 700.0, 60.0, 40.0],
    );
    push(
        "div",
        "UserCell",
        "menuitem",
        "Bob Other @bob_other",
        [100.0, 700.0, 200.0, 40.0],
    );
    let switch = push("a", "", "link", "Accounts", [320.0, 700.0, 100.0, 20.0]);
    let logout = push("a", "", "link", "Exit", [320.0, 730.0, 100.0, 20.0]);
    out[switch]["hrefPath"] = json!("/account/switch");
    out[logout]["hrefPath"] = json!("/logout");
    // 覆いの外の、`@` を含むボタンと購読の testid のボタン
    let mut push = |testid: &str, name: &str, rect: [f64; 4]| {
        let mut e = element(start + out.len(), "button", testid, "button", rect);
        e["name"] = json!(name);
        out.push(e);
    };
    push("", "Card of @bob_card", [460.0, 700.0, 100.0, 20.0]);
    push("99-subscribe", "Perks", [460.0, 730.0, 100.0, 20.0]);
    push("", "Turn on notifications", [460.0, 670.0, 100.0, 20.0]);
    // プロフィールの「More」の先にある、相手への設定の項目
    let mut hide = element(
        start + out.len(),
        "div",
        "",
        "menuitem",
        [580.0, 700.0, 120.0, 20.0],
    );
    hide["name"] = json!("Turn off reposts");
    out.push(hide);
    out
}

/// 覆いの中身: 閉じるボタン・外へ影響する名前のボタン・設定へのリンク・外部リンク・値を持つ欄（伏字の試験用）。
/// `extra`（`ix-extra`）なら、投稿を含む覆い・閉じる系でないボタン・閉じるボタンも足す
fn dialog_elements(start: usize, extra: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut push = |tag: &str, testid: &str, role: &str, name: &str, rect: [f64; 4]| -> usize {
        let mut e = element(start + out.len(), tag, testid, role, rect);
        e["name"] = json!(name);
        e["inDialog"] = json!(true);
        out.push(e);
        out.len() - 1
    };
    push("div", "", "dialog", "Notice", [300.0, 100.0, 500.0, 400.0]);
    push(
        "button",
        "dismissNotice",
        "button",
        "Not now",
        DIALOG_DISMISS_RECT,
    );
    push(
        "button",
        "dialogAction",
        "button",
        "Post",
        [350.0, 420.0, 100.0, 30.0],
    );
    let settings = push("a", "", "link", "Settings", [350.0, 150.0, 100.0, 20.0]);
    let external = push("a", "", "link", "External", [350.0, 180.0, 100.0, 20.0]);
    let email = push("input", "", "textbox", "Email", [350.0, 230.0, 200.0, 30.0]);
    let secret = push(
        "input",
        "",
        "textbox",
        "Password",
        [350.0, 270.0, 200.0, 30.0],
    );
    let token = push(
        "div",
        "",
        "",
        "Session abcdefghijklmnopqrstuvwxyz0123456789ABCD",
        [350.0, 310.0, 300.0, 20.0],
    );
    let _ = token;
    if extra {
        // 閉じる系でないボタン・閉じるボタン
        push(
            "button",
            "dialogContinue",
            "button",
            "Continue",
            [350.0, 460.0, 100.0, 30.0],
        );
        push("button", "", "button", "Close", [470.0, 460.0, 60.0, 30.0]);
    }
    out[settings]["hrefPath"] = json!("/settings/account");
    out[external]["hrefHost"] = json!("example.com");
    out[external]["hrefPath"] = json!("/");
    out[email]["value"] = json!("me@example.com");
    out[email]["valueLength"] = json!(14);
    out[secret]["value"] = json!("hunter2");
    out[secret]["valueLength"] = json!(7);
    out[secret]["inputType"] = json!("password");
    if extra {
        // 投稿を載せた覆い（名前は本文らしい文字列）
        out[0]["name"] = json!("SECRET-BODY-TEXT dialog");
        out[0]["containsArticle"] = json!(true);
    }
    out
}

/// 要求から読み込み完了までの Network イベント（`status` が無ければ要求だけ）
fn network_events(id: &str, url: &str, method: &str, status: Option<u16>) -> Vec<Value> {
    let mut events = vec![json!({ "method": "Network.requestWillBeSent", "params": {
        "requestId": id, "wallTime": 1700000000.0,
        "request": { "url": url, "method": method, "headers": { "Cookie": "fake-cookie" } } } })];
    if let Some(status) = status {
        events.push(json!({ "method": "Network.responseReceived", "params": {
            "requestId": id, "response": { "status": status } } }));
        events.push(json!({ "method": "Network.loadingFinished", "params": { "requestId": id } }));
    }
    events
}

fn next_request_id(state: &mut State) -> String {
    state.page.next_request += 1;
    format!("req-{}", state.page.next_request)
}

/// 一覧の応答の本文（`TimelineAddEntries` の項目に投稿を並べる。`PROMOTED` は広告の項目）
fn timeline_body(ids: &[u64]) -> Value {
    let pinned = ids
        .iter()
        .find(|id| **id & PINNED != 0)
        .map(|id| id & !PINNED);
    let entries: Vec<Value> = ids
        .iter()
        .filter(|id| **id & PINNED == 0)
        .map(|id| {
            if *id == CURSOR {
                json!({ "entryId": "cursor-bottom-1", "content": {
                    "cursorType": "Bottom", "value": "fake-bottom-token" } })
            } else if *id == CURSOR_NEXT {
                json!({ "entryId": "cursor-bottom-2", "content": {
                    "cursorType": "Bottom", "value": "fake-bottom-token-2" } })
            } else if *id & REPOSTED != 0 {
                let mut entry = tweet_entry(id & !REPOSTED);
                entry["content"]["itemContent"]["tweet_results"]["result"]["legacy"]
                    ["retweeted_status_result"] = json!({ "result": tweet_entry_result(777) });
                entry
            } else if *id == PROMOTED {
                json!({ "entryId": "promoted-tweet-1", "content": { "itemContent": {
                    "promotedMetadata": { "advertiser_results": {} },
                    "tweet_results": { "result": { "__typename": "Tweet", "rest_id": "5000",
                        "legacy": { "full_text": "ad text" } } } } } })
            } else {
                tweet_entry(*id)
            }
        })
        .collect();
    let mut instructions = vec![json!({ "type": "TimelineAddEntries", "entries": entries })];
    if let Some(id) = pinned {
        instructions.push(json!({ "type": "TimelinePinEntry", "entry": tweet_entry(id) }));
    }
    json!({ "data": { "timeline": { "instructions": instructions } } })
}

fn tweet_entry(id: u64) -> Value {
    json!({ "entryId": format!("tweet-{id}"), "content": { "itemContent": {
        "tweet_results": { "result": tweet_entry_result(id) } } } })
}

fn tweet_entry_result(id: u64) -> Value {
    json!({
        "__typename": "Tweet",
        "rest_id": id.to_string(),
        "core": { "user_results": { "result": { "__typename": "User", "rest_id": "501",
            "core": { "screen_name": "carol", "name": "Carol" } } } },
        "legacy": {
            "created_at": "Wed Oct 10 20:19:24 +0000 2018",
            "full_text": format!("page text {id}"),
            "is_quote_status": false,
        }
    })
}

/// 一覧の応答の本文を、新しい画面の形（snake_case の欄・`details`）に書き換える
fn relay_body(old: &Value) -> Value {
    match old {
        Value::Array(items) => items.iter().map(relay_body).collect(),
        Value::Object(map) if map.contains_key("rest_id") && map.contains_key("legacy") => json!({
            "__typename": "Tweet",
            "rest_id": map["rest_id"],
            "core": map.get("core"),
            "details": { "created_at_ms": 1_539_202_764_000_i64, "full_text": map["legacy"]["full_text"] },
            "legacy": { "conversation_id_str": map["rest_id"] },
        }),
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let key = match key.as_str() {
                    "entryId" => "entry_id",
                    "cursorType" => "cursor_type",
                    "promotedMetadata" => "promoted_metadata",
                    other => other,
                };
                (key.to_string(), relay_body(value))
            })
            .collect(),
        other => other.clone(),
    }
}

/// `read-relay`: ページの HTML（一覧の最初の応答が、開始と完了の組で埋め込まれている）の Network イベント
fn relay_document(state: &mut State, url: &str, operation: &str, body: &Value) -> Vec<Value> {
    // JS の文字列リテラル（JSON の文字列の書き方に、`<` の書き換えを足したもの）
    let literal = |text: &str| json!(text).to_string().replace('<', "\\x3C");
    let key = literal("fakeQuery{\"count\":20}");
    let value = literal(&relay_body(body).to_string());
    let html = format!(
        "<!DOCTYPE html><html><body><p>page</p>\
         <script>$_TSR.router=[$R[1]={{kind:0,requestId:0,key:\"v\",name:\"viewerQuery\"}},\
         $R[2]={{kind:0,requestId:3,key:{key},name:\"{operation}\"}}]</script>\
         <script>($R=>$R[3].next($R[4]={{kind:1,requestId:3,key:{key},\
         result:$R[5]={{kind:0,value:{value}}}}}))($R[\"tsr\"])</script></body></html>"
    );
    let id = next_request_id(state);
    let status = if state.has("read-429") { 429 } else { 200 };
    state.page.bodies.insert(id.clone(), html);
    let mut events = network_events(&id, url, "GET", Some(status));
    events[0]["params"]["type"] = json!("Document");
    events
}

/// 場面ごとの一覧のページ（スクロールで 1 ページずつ出る）
fn read_pages(state: &State) -> Vec<Vec<u64>> {
    if state.page.path == "/home" && has_sort_menu(state) && !sorted_by_latest(state) {
        // 人気順の一覧（最新順の結果に混ざってはならない）
        vec![vec![111], vec![110], vec![]]
    } else if state.has("read-tail-more") {
        // 投稿と Bottom cursor の後、最初のスクロールでは応答が無く、次のスクロールで続きが届く
        vec![
            vec![900, 899, 898, CURSOR],
            vec![SILENT],
            vec![897, 896, 895],
            vec![],
        ]
    } else if state.has("read-tail-stuck") {
        vec![vec![900, 899, 898, CURSOR]]
    } else if state.has("read-tail-empty") {
        // 末尾の空ページの cursor が、前のページのものと違う
        vec![
            vec![900, 899, 898, CURSOR],
            vec![897, 896, 895, CURSOR],
            vec![CURSOR_NEXT],
        ]
    } else if state.has("read-first-repost") {
        // 画面の先頭にあるリポストの、元の投稿が続きのページの先頭にある
        vec![vec![900 | REPOSTED, 899, 898], vec![777, 896, 895], vec![]]
    } else if state.has("read-first-empty") {
        // 続きのページが、投稿も Bottom cursor も無い
        vec![vec![900, 899, 898], vec![]]
    } else if state.has("read-first-overlap") {
        // 続きのページが、画面の 2 件目の投稿を含む
        vec![vec![900, 899, 898], vec![899, 897, 896], vec![]]
    } else if state.has("read-post-pinned") {
        vec![vec![850 | PINNED, 900, 899], vec![]]
    } else if state.has("read-post-ad") {
        vec![vec![PROMOTED, 900, 899, 898], vec![]]
    } else if state.has("read-post-repost") {
        vec![vec![900 | REPOSTED, 899, 898], vec![]]
    } else if state.has("read-zero")
        || state.has("read-errors-only")
        || state.has("read-data-empty")
    {
        vec![vec![]]
    } else if state.has("read-empty-late") {
        // 先頭ページは空で Bottom cursor があり、最初のスクロールでは応答が無く（SILENT）、次のスクロールで投稿が届く
        vec![vec![CURSOR], vec![SILENT], vec![900, 899, 898], vec![]]
    } else if state.has("read-empty-stuck") {
        // 先頭ページは空で Bottom cursor があり、次のページは来ない
        vec![vec![CURSOR]]
    } else if state.has("read-pinned-long") {
        // 70 件を 10 件ずつ。固定した 850 は、本来の位置にも出る
        let ids: Vec<u64> = (831..=900).rev().collect();
        let mut pages: Vec<Vec<u64>> = ids.chunks(10).map(<[u64]>::to_vec).collect();
        pages[0].insert(0, 850 | PINNED);
        pages.push(vec![]);
        pages
    } else if state.has("read-stuck-next") {
        // 次のページは要求だけが出て終わらない（`next_read_page`）
        vec![vec![900, 899, 898]]
    } else if state.has("read-empty-first") {
        // 先頭ページは空で Bottom cursor があり、次のページに投稿がある
        vec![vec![CURSOR], vec![900, 899, 898], vec![]]
    } else if state.has("read-promoted") {
        vec![vec![900, PROMOTED, 899, 898], vec![897, 896, 895], vec![]]
    } else {
        vec![vec![900, 899, 898], vec![897, 896, 895], vec![]]
    }
}

/// `read-dom-mixed` で本文を読めるページか。既定は 2 ページ目から、`read-mixed-second` は 2 ページ目だけ読めない
fn readable_page(state: &State) -> bool {
    (state.page.read.next == 2) != state.has("read-mixed-second") || state.page.read.next > 2
}

/// 一覧の応答 1 つ分の Network イベント（`read-429` なら HTTP 429）。要求ヘッダーに Cookie を持たせてある
fn read_response(state: &mut State, operation: &str, body: Value) -> Vec<Value> {
    let id = next_request_id(state);
    let relay = state.has("read-relay");
    let url = if relay {
        format!("https://api.x.com/graphql/fakeQuery/{operation}")
    } else {
        format!("https://x.com/i/api/graphql/fakeQuery/{operation}")
    };
    // 2 ページ目からの要求は、本物と同じく `variables` に `cursor` を持つ
    let url = if state.page.read.next > 1 {
        format!("{url}?variables=%7B%22count%22%3A20%2C%22cursor%22%3A%22fake%22%7D")
    } else {
        url
    };
    let body = if relay { relay_body(&body) } else { body };
    let (status, body) = if state.has("read-429") {
        (
            429,
            json!({ "errors": [{ "code": 88, "message": "fake rate text" }] }),
        )
    } else if state.has("read-errors-only") {
        // 200 で errors だけの本文（X の文面は応答へ出してはならない）
        (
            200,
            json!({ "errors": [{ "code": 131, "message": "fake x error text" }] }),
        )
    } else if state.has("read-data-empty")
        || state.has("detail-dom-late")
        || state.has("read-dom") && !(state.has("read-dom-mixed") && readable_page(state))
    {
        (200, json!({ "data": {} }))
    } else {
        (200, body)
    };
    state.page.bodies.insert(id.clone(), body.to_string());
    network_events(&id, &url, "GET", Some(status))
}

/// `Page.navigate` の URL が読み取りの一覧なら、その最初の応答を出す。ホームは、場面によって古い応答を先に出す
fn open_read_page(state: &mut State, url: &str) -> Vec<Value> {
    let path = path_of(url);
    if path == "/home" {
        state.home_navs += 1;
        if state.home_navs == 1
            && (state.has("following-stale") || state.has("following-stale-broken"))
        {
            // 本人確認のホームの読み込みで、「フォロー中」の応答が先に出ていた（切り替えとは無関係）
            return read_response(state, "HomeLatestTimeline", timeline_body(&[111]));
        }
        if !state.has("following-selected") {
            if state.has("following-inflight") {
                return start_inflight(state);
            }
            return Vec::new();
        }
    }
    if state.has("read-silent") || state.has("read-rate-screen") {
        return Vec::new();
    }
    let single = path.strip_prefix('/').filter(|rest| !rest.contains('/'));
    let relay = state.has("read-relay");
    let operation = if path == "/home" {
        "HomeLatestTimelineQuery"
    } else if path == "/search" && relay {
        "SearchByRawQuery"
    } else if path == "/search" {
        "SearchTimeline"
    } else if path.starts_with("/i/status/") {
        "TweetDetail"
    } else if path.ends_with("/with_replies") && path.matches('/').count() == 2 {
        "UserTweetsAndReplies"
    } else if single.is_some_and(|name| !name.is_empty()) {
        "UserOriginalsTimeline"
    } else {
        return Vec::new();
    };
    if operation == "TweetDetail" {
        // 詳細は 1 回の応答に、開いた投稿（`detail-missing` なら別の投稿）を載せる
        let id: u64 = path.trim_start_matches("/i/status/").parse().unwrap_or(2);
        // `detail-silent-503`: 投稿 503 は応答が来ない。`detail-partial-503`: 別の投稿の応答だけが来る
        if state.has("detail-silent-503") && id == 503 {
            return Vec::new();
        }
        let missing = state.has("detail-missing") || (state.has("detail-partial-503") && id == 503);
        let shown = if missing { 2 } else { id };
        if relay {
            let mut events = relay_document(state, url, operation, &timeline_body(&[shown]));
            if state.has("detail-late") {
                for _ in 0..60 {
                    let noise = next_request_id(state);
                    let url = "https://pbs.twimg.com/media/noise.jpg";
                    events.extend(network_events(&noise, url, "GET", Some(200)));
                }
                events.extend(read_response(
                    state,
                    operation,
                    json!({"errors": [{"code": 34}]}),
                ));
            }
            return events;
        }
        return read_response(state, operation, timeline_body(&[shown]));
    }
    state.page.read = ReadModel {
        operation,
        pages: read_pages(state),
        next: 0,
        shown: 0,
        burst: std::cell::Cell::new(false),
        late_reads: std::cell::Cell::new(0),
    };
    // `read-home-unread`: ホームの HTML の本文が取れず、一覧の応答も出ない
    if relay && state.has("read-home-unread") {
        let first = timeline_body(&state.page.read.pages[0]);
        state.page.read.next = state.page.read.pages.len();
        let events = relay_document(state, url, operation, &first);
        let id = events[0]["params"]["requestId"].as_str().unwrap_or("");
        state.page.bodies.remove(id);
        return events;
    }
    if relay {
        let first = timeline_body(&state.page.read.pages[0]);
        state.page.read.next = 1;
        let mut events = relay_document(state, url, operation, &first);
        if first_page_lost(state) || state.has("read-first-late") {
            let id = events[0]["params"]["requestId"].as_str().unwrap_or("");
            let mut finished = Vec::new();
            if state.has("read-first-late") {
                // HTML の読み込みが、続きのページの応答より後に終わる
                finished.extend(events.pop());
            } else if state.has("read-first-changed") {
                // 埋め込みの形が変わって、結果が見つからない
                let html = "<!DOCTYPE html><html><body></body></html>".to_string();
                state.page.bodies.insert(id.to_string(), html);
            } else {
                // Chrome が HTML の本文を破棄した
                state.page.bodies.remove(id);
            }
            let mut next = next_read_page(state);
            if state.has("read-first-post") {
                next[0]["params"]["request"]["method"] = json!("POST");
            }
            events.extend(next);
            events.extend(finished);
        }
        return events;
    }
    let mut events = Vec::new();
    // `read-post-ad`・`read-post-repost`: 最初のページの要求が POST
    if ["read-post-ad", "read-post-repost", "read-post-pinned"]
        .iter()
        .any(|scene| state.has(scene))
    {
        events = next_read_page(state);
        events[0]["params"]["request"]["method"] = json!("POST");
        return events;
    }
    if state.has("read-stale-loader") {
        // 遷移前の文書（別の loaderId）が出した同じ操作の要求が、遷移の確定前に混ざる
        events = read_response(state, operation, timeline_body(&[111]));
        events[0]["params"]["loaderId"] = json!("loader-old");
    }
    events.extend(next_read_page(state));
    events
}

/// ホームで「フォロー中」が選ばれているか
fn following_shown(state: &State) -> bool {
    state.has("following-selected") || state.page.following
}

/// 「フォロー中」のタブが並べ替えのメニューを持つ画面か
fn has_sort_menu(state: &State) -> bool {
    ["popular", "latest", "stuck"]
        .iter()
        .any(|kind| state.has(&format!("following-sort-{kind}")))
}

fn sorted_by_latest(state: &State) -> bool {
    state.has("following-sort-latest") || state.page.sort_chosen
}

/// 「フォロー中」のタブを押した・並べ替えを変えた: HomeLatestTimeline の最初の応答
fn open_following(state: &mut State) -> Vec<Value> {
    if state.has("read-silent") || state.has("read-rate-screen") {
        return Vec::new();
    }
    state.page.read = ReadModel {
        operation: if state.has("read-relay") {
            "HomeLatestTimelineQuery"
        } else {
            "HomeLatestTimeline"
        },
        pages: read_pages(state),
        next: 0,
        shown: 0,
        burst: std::cell::Cell::new(false),
        late_reads: std::cell::Cell::new(0),
    };
    // `following-next-first`: 最初のページより先に、別の一覧の続きのページ（投稿 111）が届く
    let mut events = Vec::new();
    if state.has("following-next-first") {
        state.page.read.next = 2;
        events = read_response(state, "HomeLatestTimeline", timeline_body(&[111]));
        state.page.read.next = 0;
    }
    // `following-next-last`: 同じ続きのページの要求が先に出て、最初のページより後に終わる
    let mut last = Vec::new();
    if state.has("following-next-last") {
        state.page.read.next = 2;
        events = read_response(state, "HomeLatestTimeline", timeline_body(&[111]));
        state.page.read.next = 0;
        last = events.split_off(1);
    }
    // `following-next-only`: 続きのページだけが届く
    if state.has("following-next-only") {
        state.page.read.next = 1;
    }
    events.extend(next_read_page(state));
    events.append(&mut last);
    // `following-next-post`: 切り替え後の要求がどれも POST
    if state.has("following-next-post") {
        for event in &mut events {
            if event["method"] == "Network.requestWillBeSent" {
                event["params"]["request"]["method"] = json!("POST");
            }
        }
    }
    // 切り替えの前から通信中だった要求は、切り替え後の応答より後に終わる
    events.append(&mut state.page.inflight);
    events
}

/// 切り替えの前の一覧（投稿 111 だけ）の要求を出し、完了は次の切り替えまで保留する
fn start_inflight(state: &mut State) -> Vec<Value> {
    let mut events = read_response(state, "HomeLatestTimeline", timeline_body(&[111]));
    state.page.inflight = events.split_off(1);
    events
}

/// 一覧の次のページの応答（もう無ければ何も出さない）
fn next_read_page(state: &mut State) -> Vec<Value> {
    let read = &state.page.read;
    let Some(ids) = read.pages.get(read.next).cloned() else {
        if state.has("read-stuck-next") && read.next == 1 {
            let operation = read.operation;
            state.page.read.next += 1;
            let id = next_request_id(state);
            let url = format!("https://x.com/i/api/graphql/fakeQuery/{operation}");
            return network_events(&id, &url, "GET", None);
        }
        return Vec::new();
    };
    let operation = read.operation;
    state.page.read.next += 1;
    if ids == [SILENT] {
        return Vec::new();
    }
    read_response(state, operation, timeline_body(&ids))
}

/// 画像の選択に対する upload.x.com の応答と、添付枚数の反映
fn upload_images(state: &mut State, count: usize, video: bool) -> Vec<Value> {
    let id = next_request_id(state);
    // upload-429 / upload-226: X の拒否（数字のコードつきの本文）。upload-fail はコードなしの 500
    let (status, body) = if state.has("upload-429") {
        (
            429,
            "{\"errors\":[{\"code\":88,\"message\":\"fake upload rate text\"}]}",
        )
    } else if state.has("upload-226") {
        (
            403,
            "{\"errors\":[{\"code\":226,\"message\":\"fake upload automation text for alice at someone@example.test or +81 90-1234-5678\"}]}",
        )
    } else if state.has("upload-fail") {
        (500, "{\"media_id\":1}")
    } else {
        (201, "{\"media_id\":1}")
    };
    let failed = !(200..300).contains(&status);
    state.page.bodies.insert(id.clone(), body.to_string());
    let url = |command: &str| format!("https://upload.x.com/i/media/upload.json?command={command}");
    if failed {
        // X の拒否は INIT の応答で返る（画像は 1 枚送れたことになる）
        return network_events(&id, &url("INIT"), "POST", Some(status));
    }
    // 画像が付いた（枠は選んだ直後に出る）
    state.page.attachments += count;
    if state.has("upload-unobserved") {
        // 枠だけが増え、upload.x.com の Network イベントは 1 件も出ない
        return Vec::new();
    }
    // network-noise: upload の前に、無関係な要求（画像の配信ホスト）の完了イベントを大量に溜める
    let mut noise = Vec::new();
    if state.has("network-noise") {
        for _ in 0..NOISE_REQUESTS {
            let noise_id = next_request_id(state);
            noise.extend(network_events(
                &noise_id,
                "https://pbs.twimg.com/media/noise.jpg",
                "GET",
                Some(200),
            ));
        }
    }
    if state.has("upload-stall") {
        // INIT の要求が出たまま終わらない（通信中の要求が残る）
        noise.extend(network_events(&id, &url("INIT"), "POST", None));
        return noise;
    }
    if video {
        noise.extend(upload_video(state));
        return noise;
    }
    // 本物の X の順序と状態コード: 画像ごとに INIT（202）→ APPEND（204、本文なし）→ FINALIZE（201）
    let mut events = noise;
    for _ in 0..count {
        for (command, status, body) in [
            ("INIT", 202, "{\"media_id\":1}"),
            ("APPEND", 204, ""),
            ("FINALIZE", 201, body),
        ] {
            let step_id = next_request_id(state);
            state.page.bodies.insert(step_id.clone(), body.to_string());
            events.extend(network_events(
                &step_id,
                &url(command),
                "POST",
                Some(status),
            ));
        }
    }
    events
}

/// 動画 1 本のアップロードと、X の処理の状態の確認
fn upload_video(state: &mut State) -> Vec<Value> {
    let processing = |name: &str| {
        json!({"media_id":1,"processing_info":{"state":name,"check_after_secs":1}}).to_string()
    };
    let last = if state.has("video-processing-failed") {
        "failed"
    } else if state.has("video-processing-stall") {
        "in_progress"
    } else {
        "succeeded"
    };
    let steps = [
        ("INIT", "POST", 202, "{\"media_id\":1}".to_string()),
        ("APPEND", "POST", 204, String::new()),
        ("APPEND", "POST", 204, String::new()),
        ("FINALIZE", "POST", 201, processing("pending")),
        ("STATUS", "GET", 200, processing("in_progress")),
        ("STATUS", "GET", 200, processing(last)),
    ];
    let mut events = Vec::new();
    for (command, method, status, body) in steps {
        let id = next_request_id(state);
        state.page.bodies.insert(id.clone(), body);
        let url = format!("https://upload.x.com/i/media/upload.json?command={command}");
        events.extend(network_events(&id, &url, method, Some(status)));
    }
    events
}

/// 投稿ボタンのクリックに対する CreateTweet の Network イベント（場面で応答が変わる）
fn click_post_button(state: &mut State) -> Vec<Value> {
    state.page.posted = true;
    if state.has("post-norequest") {
        return Vec::new();
    }
    let id = next_request_id(state);
    let note = state.has("post-note");
    let url = if note {
        "https://api.x.com/graphql/fakeQuery/createTweetNoteTweetMutation"
    } else if state.has("untagged-ui") {
        "https://api.x.com/graphql/fakeQuery/CreateTweet"
    } else {
        "https://x.com/i/api/graphql/fakeQuery/CreateTweet"
    };
    let field = if note {
        "notetweet_create"
    } else {
        "create_tweet"
    };
    let created = json!({"data":{field:{"tweet_results":{"result":{"rest_id":"1234567890"}}}}});
    let (status, body): (Option<u16>, Option<Value>) = if state.has("post-noresponse") {
        (None, None)
    } else if state.has("post-226") {
        (
            Some(200),
            Some(
                json!({"errors":[{"code":226,"message":"fake automation text for alice at someone@example.test or +81 90-1234-5678: rejected body text by @bob_other see https://t.co/abc123"}],"data":{}}),
            ),
        )
    } else if state.has("post-344") {
        (
            Some(200),
            Some(
                json!({"errors":[{"code":344,"message":"fake limit text for alice at someone@example.test or +81 90-1234-5678"}],"data":{}}),
            ),
        )
    } else if state.has("post-429") {
        (
            Some(429),
            Some(
                json!({"errors":[{"code":88,"message":"fake rate text for alice at someone@example.test or +81 90-1234-5678"}]}),
            ),
        )
    } else if state.has("post-5xx") {
        (Some(503), Some(json!({})))
    } else if state.has("post-no-id") {
        (Some(200), Some(json!({"data":{}})))
    } else if state.has("post-toast-only") {
        // 応答は 2xx だが本文を取り出せない
        (Some(200), None)
    } else if state.has("post-other-author") {
        // 作られた投稿の投稿者が別のアカウント
        (
            Some(200),
            Some(
                json!({"data":{"create_tweet":{"tweet_results":{"result":{"rest_id":"1234567890","core":{"user_results":{"result":{"legacy":{"screen_name":"someone_else"}}}}}}}}}),
            ),
        )
    } else {
        (Some(200), Some(created))
    };
    if let Some(body) = body {
        state.page.bodies.insert(id.clone(), body.to_string());
    }
    let mut events = network_events(&id, url, "POST", status);
    if state.has("post-hold") && events.len() > 1 {
        // 要求だけ先に出し、応答は `fake-release.txt` ができるまで保留する
        state.page.held = events.split_off(1);
    }
    events
}

/// 秘密になりうる欄を落とした複製
fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !SECRET_KEYS.contains(&k.to_lowercase().as_str()))
                .map(|(k, v)| (k.clone(), redact(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        other => other.clone(),
    }
}
